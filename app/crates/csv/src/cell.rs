//! セルに表示する文字列と列幅の算出。
//!
//! 値(囲みを外し、連続した囲み文字を 1 つに戻した文字列)を 1 行の描画用文字列へ変換する。
//! 値内の改行とタブは「記号」として 1 桁で数え、収まらない値は収まる位置までの後ろに「…」を付ける
//! (書記素の途中では切らない)。
//! 読み込み量は描画に必要な分だけ(列幅の桁数 × 4 バイト + 1KB)に制限するため、
//! 1MB のフィールドがあっても処理時間は増えない。

use std::ops::Range;

use reppuu_core::{ColumnMetric, EolMode, TextBuffer};
use unicode_segmentation::UnicodeSegmentation;

use crate::align::COLUMN_WIDTH_MAX;
use crate::detect::Sample;
use crate::format::Format;
use crate::reader::{Field, Record, records};
use crate::span::BufRecords;
use crate::value::raw_field_value;
use crate::visible::Visibility;

/// 表の列数の上限(超えたフィールドは表に出さない)
pub const TABLE_COLUMNS_MAX: usize = 16_384;
/// 自動列幅の下限(桁)
pub const TABLE_COLUMN_WIDTH_MIN: u32 = 4;
/// サンプルに存在しない列の既定幅(桁)
pub const TABLE_COLUMN_WIDTH_DEFAULT: u32 = 10;
/// 自動列幅に加える余白(左右 1 桁ずつ)
pub const TABLE_COLUMN_PAD: u32 = 2;
/// 値の読み込み量: 列幅 1 桁あたりに乗じるバイト数(最大 4 バイト/桁)
const CELL_READ_BYTES_PER_COL: usize = 4;
/// 値の読み込み量: 追加バイト数(エスケープされた囲み文字等で値が表示より短くなる分を見込む)
const CELL_READ_EXTRA: usize = 1024;
/// 値を切り詰めたことを示す記号
const ELLIPSIS: &str = "…";
/// 記号の位置に置くプレースホルダ文字(どの桁計測でも 1 桁)
const SYMBOL_PLACEHOLDER: char = ' ';

/// 値内の制御文字を表す記号の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellSymbolKind {
    /// 値内の改行 CRLF
    CrLf,
    /// 値内の改行 LF
    Lf,
    /// 値内の改行 CR
    Cr,
    /// 値内のタブ
    Tab,
}

/// 描画文字列内の記号。`at` は `CellText::text` 内のバイト位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSymbol {
    pub at: usize,
    pub kind: CellSymbolKind,
}

/// セルに描画する文字列
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellText {
    /// 描画文字列。記号は 1 桁文字(`SYMBOL_PLACEHOLDER`)に置換済み
    pub text: String,
    /// `text` の桁数
    pub cols: u32,
    /// 記号の位置一覧(昇順)。描画側で色を替えるために使う
    pub symbols: Vec<CellSymbol>,
    /// 値が収まらず末尾に「…」を付けたか(「…」自体も収まらない場合は空文字)
    pub truncated: bool,
}

/// 値を描画文字列に変換するため、フィールド本文から読み込むバイト数の上限
fn read_limit(max_cols: u32) -> usize {
    max_cols as usize * CELL_READ_BYTES_PER_COL + CELL_READ_EXTRA
}

/// 書記素 `g` が記号対象ならその種類を返す。NEL・LS・PS は `mode` が `Unicode` のとき LF と同じ扱い
fn symbol_kind(g: &str, mode: EolMode) -> Option<CellSymbolKind> {
    match g {
        "\r\n" => Some(CellSymbolKind::CrLf),
        "\n" => Some(CellSymbolKind::Lf),
        "\r" => Some(CellSymbolKind::Cr),
        "\t" => Some(CellSymbolKind::Tab),
        "\u{85}" | "\u{2028}" | "\u{2029}" if mode == EolMode::Unicode => Some(CellSymbolKind::Lf),
        _ => None,
    }
}

/// フィールド本文 `raw`(囲み文字込み。先頭から読んだ部分だけでも可)から、`max_cols` 桁に収まる描画文字列を作る。
/// `more` は `raw` の後ろに未読部分がある(読み込み量上限で切った)かどうか
pub fn cell_text(
    raw: &str,
    quoted: bool,
    more: bool,
    format: Format,
    max_cols: u32,
    metric: &dyn ColumnMetric,
) -> CellText {
    cell_text_with(raw, quoted, more, format, max_cols, metric, EolMode::Ascii)
}

/// `cell_text` に改行判定モード(`eol_mode`)の指定を加えた版。レコード区切りと引用符の扱いは変わらず、
/// 値内の NEL・LS・PS を記号にするかどうかの判定だけが変わる
pub fn cell_text_with(
    raw: &str,
    quoted: bool,
    more: bool,
    format: Format,
    max_cols: u32,
    metric: &dyn ColumnMetric,
    eol_mode: EolMode,
) -> CellText {
    let value = raw_field_value(raw, quoted, format);
    let ellipsis_cols = metric.measure(ELLIPSIS, 0).0;
    let mut text = String::new();
    let mut symbols: Vec<CellSymbol> = Vec::new();
    let mut col = 0u32;
    // 各書記素の手前までの (text 長, 桁数, 記号数)。「…」を付けて収まる位置を探すために記録する
    let mut marks: Vec<(usize, u32, usize)> = vec![(0, 0, 0)];
    let mut overflow = false;
    for g in value.graphemes(true) {
        let kind = symbol_kind(g, eol_mode);
        let cols = if let Some(k) = kind {
            symbols.push(CellSymbol {
                at: text.len(),
                kind: k,
            });
            text.push(SYMBOL_PLACEHOLDER);
            1
        } else {
            text.push_str(g);
            metric.measure(g, col).0
        };
        col += cols;
        marks.push((text.len(), col, symbols.len()));
        if col > max_cols {
            overflow = true;
            break;
        }
    }
    if !overflow && !more {
        return CellText {
            text,
            cols: col,
            symbols,
            truncated: false,
        };
    }
    // 「…」を付けて収まる最長の位置まで切り詰める
    match marks
        .iter()
        .rev()
        .find(|(_, c, _)| c.saturating_add(ellipsis_cols) <= max_cols)
    {
        Some(&(len, c, n)) => {
            text.truncate(len);
            symbols.truncate(n);
            text.push_str(ELLIPSIS);
            CellText {
                text,
                cols: c + ellipsis_cols,
                symbols,
                truncated: true,
            }
        }
        None => CellText {
            text: String::new(),
            cols: 0,
            symbols: Vec::new(),
            truncated: true,
        },
    }
}

/// 本文のフィールド `field` から `max_cols` 桁に収まる描画文字列を作る(読み込みは必要な分まで)
pub fn field_cell_text(
    buf: &TextBuffer,
    field: &Field,
    format: Format,
    max_cols: u32,
    metric: &dyn ColumnMetric,
) -> CellText {
    let want = field.range.start + read_limit(max_cols);
    let end = if want < field.range.end {
        buf.align_down(want)
    } else {
        field.range.end
    };
    let raw = buf.slice(field.range.start..end);
    // 記号の判定は本文の改行モードに従う
    cell_text_with(
        &raw,
        field.quoted,
        end < field.range.end,
        format,
        max_cols,
        metric,
        buf.eol_mode(),
    )
}

/// 描画文字列から求めた必要列幅(桁数 + 余白)。切り詰めた場合は上限値とし、最終的に下限・上限へ収める
fn needed_width(cell: &CellText) -> u32 {
    if cell.truncated {
        COLUMN_WIDTH_MAX
    } else {
        (cell.cols + TABLE_COLUMN_PAD).clamp(TABLE_COLUMN_WIDTH_MIN, COLUMN_WIDTH_MAX)
    }
}

/// サンプル内のレコードを返す。本文の途中で切れている場合、最後のレコードは不完全な可能性があるため除外する
fn sample_records(sample: &Sample, format: Format) -> impl Iterator<Item = Record> + '_ {
    let mut it = records(&sample.text, format).peekable();
    std::iter::from_fn(move || {
        let r = it.next()?;
        (!(sample.truncated && it.peek().is_none())).then_some(r)
    })
}

/// サンプル内のフィールド本文(読み込み上限で切る)から描画文字列を作る
fn sample_cell(
    sample: &Sample,
    range: &Range<usize>,
    quoted: bool,
    format: Format,
    metric: &dyn ColumnMetric,
    eol_mode: EolMode,
) -> CellText {
    let want = range.start + read_limit(COLUMN_WIDTH_MAX);
    let mut end = want.min(range.end);
    while !sample.text.is_char_boundary(end) {
        end -= 1;
    }
    cell_text_with(
        &sample.text[range.start..end],
        quoted,
        end < range.end,
        format,
        COLUMN_WIDTH_MAX,
        metric,
        eol_mode,
    )
}

/// サンプルから列ごとの幅(桁)を決める。各列の最大描画桁数に余白を加え、下限・上限へ収める。
/// 見出し行もサンプルに含む。サンプルに無い列は含まない(`column_width` で既定値になる)
pub fn column_widths(sample: &Sample, format: Format, metric: &dyn ColumnMetric) -> Vec<u32> {
    column_widths_with(sample, format, metric, EolMode::Ascii)
}

/// `column_widths` に改行判定モード(`eol_mode`)の指定を加えた版(値内の NEL・LS・PS を 1 桁記号で数えるかが変わる)
pub fn column_widths_with(
    sample: &Sample,
    format: Format,
    metric: &dyn ColumnMetric,
    eol_mode: EolMode,
) -> Vec<u32> {
    let mut widths: Vec<u32> = Vec::new();
    for rec in sample_records(sample, format) {
        for (c, f) in rec.fields.iter().enumerate().take(TABLE_COLUMNS_MAX) {
            let w = needed_width(&sample_cell(
                sample, &f.range, f.quoted, format, metric, eol_mode,
            ));
            if c >= widths.len() {
                widths.resize(c + 1, TABLE_COLUMN_WIDTH_MIN);
            }
            widths[c] = widths[c].max(w);
        }
    }
    widths
}

/// 列 `column` の幅。サンプルに無い列は既定値を返す
pub fn column_width(widths: &[u32], column: usize) -> u32 {
    widths
        .get(column)
        .copied()
        .unwrap_or(TABLE_COLUMN_WIDTH_DEFAULT)
}

/// 列 `cols` の幅を、サンプルおよび表示範囲 `visible` のレコード値に合わせて再計算する
/// (境界ダブルクリックや列幅自動調整で使用)。`visible` の開始位置はレコード先頭であること。
/// `visible` が None の場合はサンプルのみで算出する。値がどこにも無い列は既定値を返す
pub fn fitted_column_widths(
    sample: &Sample,
    buf: &TextBuffer,
    visible: Option<Range<usize>>,
    cols: Range<usize>,
    format: Format,
    metric: &dyn ColumnMetric,
) -> Vec<u32> {
    fitted_column_widths_marked(sample, buf, visible, None, cols, format, metric)
}

/// `fitted_column_widths` の絞り込み対応版。
/// `hidden` は (`visible` 先頭のレコード番号, 可視フラグ) で、非表示レコードは幅の算出から除外する
pub fn fitted_column_widths_marked(
    sample: &Sample,
    buf: &TextBuffer,
    visible: Option<Range<usize>>,
    hidden: Option<(usize, &Visibility)>,
    cols: Range<usize>,
    format: Format,
    metric: &dyn ColumnMetric,
) -> Vec<u32> {
    let eol_mode = buf.eol_mode();
    let mut widths: Vec<Option<u32>> = vec![None; cols.len()];
    // 1 レコード分の各フィールドのうち `cols` に該当する列の幅を反映する
    let mut note = |fields: &[Field], width_of: &mut dyn FnMut(&Field) -> u32| {
        for (slot, f) in widths.iter_mut().zip(fields.iter().skip(cols.start)) {
            let w = width_of(f);
            *slot = Some(slot.map_or(w, |v| v.max(w)));
        }
    };
    for rec in sample_records(sample, format) {
        note(&rec.fields, &mut |f| {
            needed_width(&sample_cell(
                sample, &f.range, f.quoted, format, metric, eol_mode,
            ))
        });
    }
    if let Some(visible) = visible {
        let mut it = BufRecords::new(buf, format, visible.start);
        let mut number = hidden.map_or(0, |(first, _)| first);
        while it.pos() < visible.end {
            let Some(rec) = it.next() else { break };
            let skip = hidden.is_some_and(|(_, marks)| !marks.is_visible(number));
            number += 1;
            if skip {
                continue;
            }
            note(&rec.fields, &mut |f| {
                needed_width(&field_cell_text(buf, f, format, COLUMN_WIDTH_MAX, metric))
            });
        }
    }
    widths
        .into_iter()
        .map(|w| w.unwrap_or(TABLE_COLUMN_WIDTH_DEFAULT))
        .collect()
}
