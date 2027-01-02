//! 表の編集操作を、本文への置換操作の列に変換する純粋関数群。
//!
//! いずれも本文を直接書き換えず、位置順で互いに重ならない「本文の範囲 → 置換文字列」を `PieceSink` に渡す。
//! 呼び出し側が、単一なら `Editor::replace_range`、複数なら `BulkBuilder` と `TextBuffer::replaced` へ渡す。
//! レコードは `record_start`(レコード先頭のバイト位置)で指定する。本文長と等しい位置は「空行」(未作成のレコード)を表し、
//! 値を入れると新規レコードを追加する。列操作や広範囲の操作は、本文スナップショットに対してバックグラウンドスレッドで呼べる。

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use reppuu_core::{EolKind, TextBuffer};

use crate::cell::TABLE_COLUMNS_MAX;
use crate::format::Format;
use crate::reader::{Field, Record};
use crate::span::{BufRecords, ends_with_eol, eol_len_before};
use crate::value::{buffer_field_value, encode_field};

/// キャンセルフラグの確認間隔(レコード数)
const CANCEL_CHECK_INTERVAL: usize = 256;

/// 置換操作の受け取り先。範囲は編集前の本文でのバイト位置
pub trait PieceSink {
    fn piece(&mut self, range: Range<usize>, text: &str);
}

impl<F: FnMut(Range<usize>, &str)> PieceSink for F {
    fn piece(&mut self, range: Range<usize>, text: &str) {
        self(range, text);
    }
}

/// 置換操作を配列として保持する受け取り先(少量時やテスト・検証用)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PieceList(pub Vec<(Range<usize>, String)>);

impl PieceSink for PieceList {
    fn piece(&mut self, range: Range<usize>, text: &str) {
        self.0.push((range, text.to_string()));
    }
}

/// 置換操作を通知する(全置換がここを通る)。無変化(空範囲に空文字列)は渡さない
pub(crate) fn emit(sink: &mut dyn PieceSink, range: Range<usize>, text: &str) {
    if !(range.is_empty() && text.is_empty()) {
        sink.piece(range, text);
    }
}

/// 編集が失敗した理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// 囲み文字なしモードで値に区切り文字または改行を含む(そのまま書くとフィールドが分割される)
    NeedsQuote,
    /// 列数の上限を超えた
    TooManyColumns,
    /// キャンセル要求を受けた
    Canceled,
}

/// 置換操作を生成するためのコンテキスト
#[derive(Clone, Copy)]
pub struct EditCtx<'a> {
    pub buf: &'a TextBuffer,
    /// 文書の CSV フォーマット
    pub format: Format,
    /// 追加する改行コード(文書の入力改行コード)
    pub eol: EolKind,
}

/// バックグラウンド実行時のキャンセルフラグと進捗(処理済みレコード数)
#[derive(Clone, Copy, Default)]
pub struct Control<'a> {
    pub cancel: Option<&'a AtomicBool>,
    pub progress: Option<&'a AtomicUsize>,
}

impl Control<'_> {
    /// `done` 件のレコードを処理した。進捗を更新し、一定間隔ごとにキャンセルフラグを確認する
    pub(crate) fn step(&self, done: usize) -> Result<(), EditError> {
        if let Some(p) = self.progress {
            p.store(done, Ordering::Relaxed);
        }
        let canceled = done.is_multiple_of(CANCEL_CHECK_INTERVAL)
            && self.cancel.is_some_and(|c| c.load(Ordering::Acquire));
        if canceled {
            Err(EditError::Canceled)
        } else {
            Ok(())
        }
    }

    /// キャンセルフラグが立っているか確認する
    pub(crate) fn check(&self) -> Result<(), EditError> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            Err(EditError::Canceled)
        } else {
            Ok(())
        }
    }
}

/// レコードの追加・終端に使う改行コード。入力改行コードが CRLF・LF・CR ならそれを採用する。
/// NEL・LS・PS は CSV のレコード区切りにならない(フィールド文字扱い)ため、
/// 先頭レコードの末尾改行(CRLF・LF・CR)、それも無ければ CRLF を使う
pub fn record_eol(ctx: &EditCtx) -> EolKind {
    match ctx.eol {
        EolKind::Crlf | EolKind::Lf | EolKind::Cr => ctx.eol,
        EolKind::Nel | EolKind::Ls | EolKind::Ps => BufRecords::new(ctx.buf, ctx.format, 0)
            .next()
            .and_then(|rec| {
                let end = rec.end();
                match ctx.buf.slice(end..rec.next).as_str() {
                    "\r\n" => Some(EolKind::Crlf),
                    "\n" => Some(EolKind::Lf),
                    "\r" => Some(EolKind::Cr),
                    _ => None,
                }
            })
            .unwrap_or(EolKind::Crlf),
    }
}

fn delimiter(ctx: &EditCtx) -> char {
    ctx.format.delimiter.byte() as char
}

/// 値を本文用のフィールド文字列にエンコードする。囲み文字なしモードで区切り文字・改行を含む場合はエラー
fn encode(ctx: &EditCtx, value: &str, was_quoted: bool) -> Result<String, EditError> {
    if ctx.format.quote.byte().is_none()
        && value
            .bytes()
            .any(|b| b == ctx.format.delimiter.byte() || b == b'\n' || b == b'\r')
    {
        return Err(EditError::NeedsQuote);
    }
    Ok(encode_field(value, ctx.format, was_quoted))
}

/// フィールドの現在値が `value` と一致するか判定する(まず長さで弾き、一致し得る場合だけ本文を読む)
fn value_equals(ctx: &EditCtx, f: &Field, value: &str) -> bool {
    // 本文上の長さは「値長」以上、「値長 × 2 + 2(全文字エスケープ + 前後の囲み)」以下
    if f.range.len() < value.len() || f.range.len() > value.len() * 2 + 2 {
        return false;
    }
    buffer_field_value(ctx.buf, f, ctx.format) == value
}

/// フィールド `f` の本文を `value` の表現に置換する。現在値と等しければ何もしない
fn replace_field(
    ctx: &EditCtx,
    f: &Field,
    value: &str,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    let text = encode(ctx, value, f.quoted)?;
    if !value_equals(ctx, f, value) {
        emit(sink, f.range.clone(), &text);
    }
    Ok(())
}

/// 本文末尾にレコードを追加する。本文が改行で終わっていれば追加レコードも改行で終える。
/// 終わっていなければ先に改行を挿入し、最後の追加レコードには改行を付けない(末尾の改行有無を維持する)
fn append_records(ctx: &EditCtx, texts: impl Iterator<Item = String>, sink: &mut dyn PieceSink) {
    let len = ctx.buf.len_bytes();
    let ends = ends_with_eol(ctx.buf);
    let eol = record_eol(ctx).as_str();
    let mut out = String::new();
    if len > 0 && !ends {
        out.push_str(eol);
    }
    let mut any = false;
    for t in texts {
        if any {
            out.push_str(eol);
        }
        out.push_str(&t);
        any = true;
    }
    if !any {
        return;
    }
    if ends {
        out.push_str(eol);
    }
    emit(sink, len..len, &out);
}

/// 列 `column` 以降に `values` を配置したレコード本文を作る(それより左は空フィールド)
fn new_record_text(ctx: &EditCtx, column: usize, values: impl Iterator<Item = String>) -> String {
    let d = delimiter(ctx);
    let mut s = String::new();
    s.extend(std::iter::repeat_n(d, column));
    for (i, v) in values.enumerate() {
        if i > 0 {
            s.push(d);
        }
        s.push_str(&v);
    }
    s
}

/// セルの確定: レコード `record_start` の列 `column` を `value` に設定する。
/// フィールドが足りないレコードは末尾に区切り文字を補う。空行の場合は新規レコードを追加する。
/// 現在値と同じなら何もしない(存在しないセルへ空文字を入れる場合も同様)
pub fn edit_cell(
    ctx: &EditCtx,
    record_start: usize,
    column: usize,
    value: &str,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    if column >= TABLE_COLUMNS_MAX {
        return Err(EditError::TooManyColumns);
    }
    let text = encode(ctx, value, false)?;
    let Some(rec) = BufRecords::new(ctx.buf, ctx.format, record_start).next() else {
        if !value.is_empty() {
            let record = new_record_text(ctx, column, std::iter::once(text));
            append_records(ctx, std::iter::once(record), sink);
        }
        return Ok(());
    };
    if let Some(f) = rec.fields.get(column) {
        return replace_field(ctx, f, value, sink);
    }
    if !value.is_empty() {
        // 最終フィールドの次の列から `column` まで区切り文字を補ってから値を書く
        let missing = column + 1 - rec.fields.len();
        let mut s = String::new();
        s.extend(std::iter::repeat_n(delimiter(ctx), missing));
        s.push_str(&text);
        emit(sink, rec.end()..rec.end(), &s);
    }
    Ok(())
}

/// セルの消去: `first_start` から `rows` 件のレコードについて、列 `cols` のフィールドを空にする。
/// フィールドが存在しないセルは何もしない
pub fn clear_cells(
    ctx: &EditCtx,
    first_start: usize,
    rows: usize,
    cols: Range<usize>,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    for (done, rec) in BufRecords::new(ctx.buf, ctx.format, first_start)
        .take(rows)
        .enumerate()
    {
        control.step(done + 1)?;
        for f in rec.fields.iter().skip(cols.start).take(cols.len()) {
            replace_field(ctx, f, "", sink)?;
        }
    }
    Ok(())
}

/// レコード `record_start` のフィールド数。レコードが無ければ 0
pub fn record_field_count(ctx: &EditCtx, record_start: usize) -> usize {
    BufRecords::new(ctx.buf, ctx.format, record_start)
        .next()
        .map_or(0, |r| r.fields.len())
}

/// 行の挿入: `at`(レコード先頭位置。空行の場合は本文長)の前に空レコードを `count` 件追加する。
/// 各空レコードは `field_count` 個のフィールド(区切り文字 `field_count - 1` 個)を持つ
pub fn insert_rows(
    ctx: &EditCtx,
    at: usize,
    field_count: usize,
    count: usize,
    sink: &mut dyn PieceSink,
) {
    let record: String =
        std::iter::repeat_n(delimiter(ctx), field_count.saturating_sub(1)).collect();
    if at >= ctx.buf.len_bytes() {
        append_records(ctx, std::iter::repeat_n(record, count), sink);
        return;
    }
    let one = format!("{record}{}", record_eol(ctx).as_str());
    emit(sink, at..at, &one.repeat(count));
}

/// 行の削除: `first_start` から `rows` 件のレコードを末尾の改行ごと削除する。
/// 本文末尾まで削除し、かつ末尾に改行が無かった場合は直前の改行も併せて削除する。
/// 処理済みレコード数を進捗へ書き込み、間隔ごとにキャンセルを確認する
pub fn delete_rows(
    ctx: &EditCtx,
    first_start: usize,
    rows: usize,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    let mut end = None;
    for (done, rec) in BufRecords::new(ctx.buf, ctx.format, first_start)
        .take(rows)
        .enumerate()
    {
        control.step(done + 1)?;
        end = Some(rec.next);
    }
    let Some(end) = end else { return Ok(()) };
    let mut start = first_start;
    if end >= ctx.buf.len_bytes() && !ends_with_eol(ctx.buf) {
        start -= eol_len_before(ctx.buf, start);
    }
    emit(sink, start..end, "");
    Ok(())
}

/// 列の挿入: 各レコードの列 `at` の前に区切り文字を `count` 個挿入する。
/// 列 `at` のフィールドが存在しないレコードは変更しない。本文先頭から全レコードを走査する
pub fn insert_columns(
    ctx: &EditCtx,
    at: usize,
    count: usize,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    if at + count > TABLE_COLUMNS_MAX {
        return Err(EditError::TooManyColumns);
    }
    let delims: String = std::iter::repeat_n(delimiter(ctx), count).collect();
    for (done, rec) in BufRecords::new(ctx.buf, ctx.format, 0).enumerate() {
        control.step(done + 1)?;
        // 改行のみの空行(空フィールド 1 つ)はそのままにする
        let blank = rec.fields.len() == 1 && rec.fields[0].range.is_empty();
        if let Some(f) = rec.fields.get(at).filter(|_| !blank) {
            emit(sink, f.range.start..f.range.start, &delims);
        }
    }
    Ok(())
}

/// 列の削除: 各レコードの列 `first..first + count` を削除する。
/// 後ろにフィールドが残るなら後ろの区切り文字を、残らないなら前の区切り文字を一緒に削除する。
/// 全フィールドを削除する場合は値を空にして 1 つ残す。本文先頭から全レコードを走査する
pub fn delete_columns(
    ctx: &EditCtx,
    first: usize,
    count: usize,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    for (done, rec) in BufRecords::new(ctx.buf, ctx.format, 0).enumerate() {
        control.step(done + 1)?;
        let n = rec.fields.len();
        let (lo, hi) = (first, (first + count).min(n));
        if lo >= hi {
            continue;
        }
        let range = if hi < n {
            rec.fields[lo].range.start..rec.fields[hi].range.start
        } else if lo > 0 {
            rec.fields[lo - 1].range.end..rec.fields[n - 1].range.end
        } else {
            rec.fields[0].range.start..rec.fields[n - 1].range.end
        };
        emit(sink, range, "");
    }
    Ok(())
}

/// 貼り付ける値のデータソース
pub enum PasteSource<'a> {
    /// 行ごとの値の表(各行の長さは不揃いでもよい)
    Table(&'a [Vec<String>]),
    /// 単一の値を `rows` × `cols` の全セルに設定する
    Fill {
        value: &'a str,
        rows: usize,
        cols: usize,
    },
}

impl PasteSource<'_> {
    fn rows(&self) -> usize {
        match self {
            PasteSource::Table(t) => t.len(),
            PasteSource::Fill { rows, .. } => *rows,
        }
    }

    fn row_cols(&self, row: usize) -> usize {
        match self {
            PasteSource::Table(t) => t[row].len(),
            PasteSource::Fill { cols, .. } => *cols,
        }
    }

    fn value(&self, row: usize, col: usize) -> &str {
        match self {
            PasteSource::Table(t) => &t[row][col],
            PasteSource::Fill { value, .. } => value,
        }
    }

    /// 貼り付ける値の最大列数
    fn max_cols(&self) -> usize {
        match self {
            PasteSource::Table(t) => t.iter().map(Vec::len).max().unwrap_or(0),
            PasteSource::Fill { cols, .. } => *cols,
        }
    }
}

/// 貼り付け: `first_start` のレコードの列 `column` から右下方向へ値を書き込む。
/// 不足フィールドは区切り文字を補い、不足レコードは本文末尾に追加する。
/// 元フィールドの囲み状態はエンコード時に引き継ぐ。現在値と同じセルは何もしない。
/// エンコードできない値(囲み文字なしモードで区切り文字・改行を含む)が 1 つでもあれば、一切出力せずにエラーを返す
pub fn paste(
    ctx: &EditCtx,
    first_start: usize,
    column: usize,
    source: &PasteSource,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    if column + source.max_cols() > TABLE_COLUMNS_MAX {
        return Err(EditError::TooManyColumns);
    }
    let rows = source.rows();
    // 途中で失敗して中途半端な置換列を出さないよう、全値のエンコード可否を先に検証する
    match source {
        // 同一値で埋める場合は 1 回だけ検証すればよい
        PasteSource::Fill { value, rows, cols } if *rows > 0 && *cols > 0 => {
            encode(ctx, value, false)?;
        }
        PasteSource::Fill { .. } => {}
        PasteSource::Table(_) => {
            for r in 0..rows {
                for c in 0..source.row_cols(r) {
                    encode(ctx, source.value(r, c), false)?;
                }
            }
        }
    }
    let mut it = BufRecords::new(ctx.buf, ctx.format, first_start);
    let mut done = 0;
    while done < rows {
        let Some(rec) = it.next() else { break };
        control.step(done + 1)?;
        paste_into_record(ctx, &rec, column, source, done, sink)?;
        done += 1;
    }
    if done < rows {
        let mut texts = Vec::with_capacity(rows - done);
        for r in done..rows {
            let values = (0..source.row_cols(r))
                .map(|c| encode(ctx, source.value(r, c), false))
                .collect::<Result<Vec<_>, _>>()?;
            texts.push(new_record_text(ctx, column, values.into_iter()));
        }
        append_records(ctx, texts.into_iter(), sink);
    }
    Ok(())
}

/// 貼り付けの 1 行分を既存レコードに反映する
fn paste_into_record(
    ctx: &EditCtx,
    rec: &Record,
    column: usize,
    source: &PasteSource,
    row: usize,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    let n = rec.fields.len();
    let cols = source.row_cols(row);
    for j in 0..cols {
        let Some(f) = rec.fields.get(column + j) else {
            break;
        };
        replace_field(ctx, f, source.value(row, j), sink)?;
    }
    let col_end = column + cols;
    if col_end > n {
        // 不足フィールドをレコード末尾に区切り文字ごと追加する(貼付先より左の不足分は空)
        let d = delimiter(ctx);
        let mut s = String::new();
        for col in n..col_end {
            s.push(d);
            if col >= column {
                s.push_str(&encode(ctx, source.value(row, col - column), false)?);
            }
        }
        emit(sink, rec.end()..rec.end(), &s);
    }
    Ok(())
}
