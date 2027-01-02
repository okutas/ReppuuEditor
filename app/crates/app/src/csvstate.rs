//! CSV・TSV の読み方(区切り文字・囲み文字)の決定、レコード区切りテーブルの管理、列ごとの色分け。
//!
//! 読み方は「メニューでの指定(現在の文書のみ) → タイプ別設定の値 → 自動判定の結果」の順で決める。
//! 自動判定は、判定に必要な範囲(本文の先頭)がそろったとき(読み込み中を含む)・開き直したとき・
//! タイプが変わったとき・メニューで自動判定に戻したときに行い、編集時には行わない(入力途中で列の色が変わるのを防ぐため)。
//! レコード区切りテーブルは、列ごとに色分けする文書で囲み文字ありの読み方のときだけ保持する。
//! フォアグラウンド/バックグラウンドでの再走査の仕組みは、色分け状態の区切りテーブルと共通(`marktable.rs`)。

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::time::Instant;

use reppuu_core::{Document, LineChange, TextBuffer};
use reppuu_csv::{
    CsvScanner, CsvState, CsvTable, Delimiter, Format, Mode, Quote, SAMPLE_BYTES, SAMPLE_LINES,
    candidate_order, column_spans, detect, edit_table, sample,
};
use reppuu_platform::{ColorItem, Palette};
use reppuu_syntax::count;
use reppuu_view::{HighlightQuery, StyleSpan};

use crate::app::{PUMP_BUDGET, UserEvent, Win};
use crate::highlight::{BufSource, repaint_due};
use crate::marktable::{MarkState, Pumped};

/// 区切りから前向きに数えてよい量の上限(バイト)。これを超える所は、仮に「囲みの外・0 列目」とする
const COUNT_LIMIT: usize = 1024 * 1024;

/// レコード区切りテーブルと、その再走査ジョブ
pub(crate) type CsvMarks = MarkState<CsvScanner>;

/// 現在の文書の CSV 読み取り設定と判定状態
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CsvDoc {
    /// メニューで指定した区切り文字・囲み文字(今の文書だけ。None は指定なし)
    pub delimiter: Option<Delimiter>,
    pub quote: Option<Quote>,
    /// 判定の結果(まだ判定していなければ None)
    pub detected: Option<Format>,
    /// 判定を待っている(判定に使う範囲がそろったとき、または読み終えたときに判定する)
    pub detect_due: bool,
}

/// タイプ別設定の区切り文字・囲み文字(None は自動判定)
pub(crate) type TypedFormat = (Option<Delimiter>, Option<Quote>);

impl CsvDoc {
    /// 自動判定の値(判定していなければ候補の先頭と `"`)
    fn auto(self, extension: Option<&str>) -> Format {
        self.detected.unwrap_or_else(|| Format {
            delimiter: candidate_order(extension)[0],
            quote: Quote::Double,
        })
    }

    /// 読み方。メニューで指定した値 → タイプ別設定の値 → 判定の結果(まだなら候補の先頭)の順
    pub(crate) fn format(self, typed: TypedFormat, extension: Option<&str>) -> Format {
        let auto = self.auto(extension);
        Format {
            delimiter: self.delimiter.or(typed.0).unwrap_or(auto.delimiter),
            quote: self.quote.or(typed.1).unwrap_or(auto.quote),
        }
    }

    /// メニューの印と文言のための、今の読み方
    pub(crate) fn menu_facts(self, typed: TypedFormat, extension: Option<&str>) -> CsvMenuFacts {
        let auto = self.auto(extension);
        CsvMenuFacts {
            delimiter: self.delimiter.or(typed.0),
            quote: self.quote.or(typed.1),
            auto_delimiter: auto.delimiter,
            auto_quote: auto.quote,
        }
    }

    /// 本文の先頭から再判定する。読み方が変わったら true
    pub(crate) fn detect_now(
        &mut self,
        buf: &TextBuffer,
        typed: TypedFormat,
        extension: Option<&str>,
    ) -> bool {
        let before = self.format(typed, extension);
        self.detected = Some(detect(&sample(buf), extension));
        self.detect_due = false;
        before != self.format(typed, extension)
    }

    /// 文書を差し替えた際の処理。同じファイルの再読み込みならメニュー指定を維持し、別の文書ならリセットする。
    /// 判定は再判定待ちに戻す
    pub(crate) fn replaced(&mut self, same_file: bool) {
        if !same_file {
            self.delimiter = None;
            self.quote = None;
        }
        self.detected = None;
        self.detect_due = true;
    }
}

/// メニューの印と文言を決めるための、今の読み方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CsvMenuFacts {
    /// 今の文書に指定された(メニューかタイプ別設定で決まっている)区切り文字・囲み文字。判定で決まるときは None
    pub delimiter: Option<Delimiter>,
    pub quote: Option<Quote>,
    /// 判定の結果(まだ判定していなければ候補の先頭)。「自動判定(…)」に添える
    pub auto_delimiter: Delimiter,
    pub auto_quote: Quote,
}

impl Default for CsvMenuFacts {
    fn default() -> Self {
        Self {
            delimiter: None,
            quote: None,
            auto_delimiter: Delimiter::Comma,
            auto_quote: Quote::Double,
        }
    }
}

/// 位置 `pos` における読み取り状態を求める。
/// 区切りテーブルがあれば最寄りのマークから、無ければ `floor`(行頭など状態が既知の位置)の
/// 「囲みの外・0 列目」から前向きに走査する。走査量が上限を超える場合は None
fn state_near(
    scanner: CsvScanner,
    table: Option<&CsvTable>,
    buf: &TextBuffer,
    pos: usize,
    floor: usize,
) -> Option<CsvState> {
    let (mut at, mut st) = match table {
        Some(t) => {
            let m = t.nearest(pos);
            (m.pos, m.scan)
        }
        None => (floor.min(pos), CsvState::default()),
    };
    if pos - at > COUNT_LIMIT {
        return None;
    }
    count(
        &scanner,
        &BufSource(buf),
        &mut at,
        &mut st,
        pos,
        true,
        &mut |_, _| true,
    );
    Some(st)
}

/// 列ごとの色分けを提供するコンテキスト(再描画ごとに生成)。行(または長い行の部分範囲)ごとにフィールドの色範囲を返す
pub(crate) struct CsvColors<'a> {
    format: Format,
    scanner: CsvScanner,
    doc: &'a Document,
    table: Option<&'a CsvTable>,
    /// 列の色(列番号を 8 で割った余りの順)。文字色のみを使い、背景は本文のままにする
    items: [ColorItem; 8],
    /// 仮の状態を使った場合、正確に描画できるようになる検証済み位置(最も後ろのもの)
    provisional: &'a Cell<Option<usize>>,
    /// 直前に色分けした行の、次の行の行頭状態: (行, 状態)
    next: RefCell<Option<(usize, CsvState)>>,
}

impl<'a> CsvColors<'a> {
    pub(crate) fn new(
        doc: &'a Document,
        format: Format,
        table: Option<&'a CsvTable>,
        palette: &Palette,
        provisional: &'a Cell<Option<usize>>,
    ) -> Self {
        let items = std::array::from_fn(|n| ColorItem {
            fg: palette.csv_column(n).fg,
            bg: palette.text.bg,
            bold: false,
            underline: false,
        });
        Self {
            format,
            scanner: CsvScanner::new(format),
            doc,
            table,
            items,
            provisional,
            next: RefCell::new(None),
        }
    }

    /// 位置 `pos`(行頭または長い行の部分範囲の先頭)の状態。区切りが遠い場合は仮の状態(囲みの外・0 列目)を返す
    fn state_at(&self, pos: usize, floor: usize) -> CsvState {
        if let Some(st) = state_near(self.scanner, self.table, &self.doc.buffer, pos, floor) {
            st
        } else {
            let need = crate::highlight::provisional_need(pos);
            self.provisional
                .set(Some(self.provisional.get().map_or(need, |p| p.max(need))));
            CsvState::default()
        }
    }

    /// 問い合わせ対象の行(または部分範囲)における列ごとの色範囲
    pub(crate) fn spans(&self, q: &HighlightQuery) -> Vec<StyleSpan> {
        let start = if q.partial {
            self.state_at(q.start, q.line_start)
        } else {
            match *self.next.borrow() {
                Some((line, st)) if line == q.line => st,
                _ => self.state_at(q.start, q.start),
            }
        };
        let (spans, end) = column_spans(self.format, start, q.text);
        if !q.partial {
            // 行全体を読んだので、次の行の行頭の状態が分かる
            *self.next.borrow_mut() = Some((q.line + 1, end.after_eol()));
        }
        spans
            .into_iter()
            .map(|s| (s.range, self.items[s.col as usize % self.items.len()]))
            .collect()
    }
}

/// 列の色(下)の上に、タイプの色分け(上)を重ねる。どちらも範囲は重ならず、先頭に近い順。結果も同じ
pub(crate) fn overlay_spans(base: Vec<StyleSpan>, top: &[StyleSpan]) -> Vec<StyleSpan> {
    if top.is_empty() {
        return base;
    }
    let mut out = top.to_vec();
    for (range, item) in base {
        let mut at = range.start;
        let first = top.partition_point(|(t, _)| t.end <= range.start);
        for (t, _) in &top[first..] {
            if t.start >= range.end {
                break;
            }
            if t.start > at {
                out.push((at..t.start, item));
            }
            at = at.max(t.end);
        }
        if at < range.end {
            out.push((at..range.end, item));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

impl Win {
    /// 今の文書のファイル名の拡張子(ドットなし)
    fn csv_extension(&self) -> Option<String> {
        self.editor
            .doc
            .path
            .as_deref()?
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
    }

    /// タイプ別設定の区切り文字・囲み文字(None は自動判定)
    fn csv_typed(&self) -> TypedFormat {
        let tv = self.tview();
        (tv.csv_delimiter, tv.csv_quote)
    }

    /// 今の文書の CSV の読み方。メニューで指定した値 → タイプ別設定の値 → 判定の結果(まだなら候補の先頭)
    pub(crate) fn csv_format(&self) -> Format {
        let ext = self.csv_extension();
        self.csv.format(self.csv_typed(), ext.as_deref())
    }

    /// メニューの印と文言のための、今の読み方
    pub(crate) fn csv_menu_facts(&self) -> CsvMenuFacts {
        let ext = self.csv_extension();
        self.csv.menu_facts(self.csv_typed(), ext.as_deref())
    }

    /// 新規文書・再読み込み・タイプ変更後に再判定待ちへ設定し、対象範囲がそろっていれば判定する。
    /// 読み方が変わったら true(再描画が必要)
    pub(crate) fn csv_redetect(&mut self) -> bool {
        self.csv.detect_due = true;
        self.table_widths_due();
        self.csv_detect_if_due()
    }

    /// 判定を待っていて、列ごとの色分けを使う文書で、判定に使う範囲がそろっていれば判定する。
    /// 読み方が変わったら true
    pub(crate) fn csv_detect_if_due(&mut self) -> bool {
        if !self.csv.detect_due || !self.csv_state_wanted() || !self.sample_ready() {
            return false;
        }
        self.csv_detect_now()
    }

    /// 読み方の判定とレコードの区切りの表を使うか(列ごとに色分けする文書か、表形式表示のペインがあるとき)
    pub(crate) fn csv_state_wanted(&self) -> bool {
        crate::tablestate::state_wanted(self.tview().csv_column_colors, &self.panes.tables)
    }

    /// 判定や桁そろえの幅に使う範囲(本文の先頭)がそろっているか(読み終えたか、範囲より先まで読んだか)
    pub(crate) fn sample_ready(&self) -> bool {
        let doc = &self.editor.doc;
        !doc.is_loading()
            || doc.buffer.len_bytes() > SAMPLE_BYTES
            || doc.buffer.len_lines() > SAMPLE_LINES
    }

    /// 本文の先頭から、区切り文字と囲み文字を判定する。読み方が変わったら true
    pub(crate) fn csv_detect_now(&mut self) -> bool {
        let ext = self.csv_extension();
        let typed = self.csv_typed();
        let changed = self
            .csv
            .detect_now(&self.editor.doc.buffer, typed, ext.as_deref());
        // 読み方が変わったら、表の列幅をサンプルから再決定する
        if changed {
            self.table_widths_due();
        }
        changed
    }

    /// 文書を差し替えた際の処理。同じファイルの再読み込みならメニュー指定を維持し、別の文書ならリセットする。判定は待ち状態に戻す
    pub(crate) fn csv_doc_replaced(&mut self, same_file: bool) {
        self.csv.replaced(same_file);
        self.drop_csv_state();
    }

    /// メニューで区切り文字を選択した(None は自動判定に戻して再判定する)
    pub(crate) fn csv_set_delimiter(&mut self, delimiter: Option<Delimiter>) {
        self.csv.delimiter = delimiter;
        if delimiter.is_none() {
            self.csv_detect_now();
        }
        self.csv_format_changed();
    }

    /// メニューで囲み文字を選択した(None は自動判定に戻して再判定する)
    pub(crate) fn csv_set_quote(&mut self, quote: Option<Quote>) {
        self.csv.quote = quote;
        if quote.is_none() {
            self.csv_detect_now();
        }
        self.csv_format_changed();
    }

    /// 読み方が変わったので、テーブルを再構築して再描画する
    fn csv_format_changed(&mut self) {
        self.table_widths_due();
        self.sync_csv_state();
        self.paint_all();
        self.sync_menu();
    }

    // ---- レコード区切りテーブル ----

    /// テーブルを現在の読み方に合わせる(列ごとに色分けしない文書・囲み文字なしでは保持せず、読み方が変わった場合は再構築する)。
    /// 未走査の箇所があればバックグラウンド処理を開始する
    pub(crate) fn sync_csv_state(&mut self) {
        // 判定待ちで対象範囲がそろっていればここで判定する(読み込み途中は読み込み側が判定する)
        self.csv_detect_if_due();
        // 列ごとに色分けしない文書ではテーブルを持たず、読み方の計算もしない(他の文書の再描画を重くしない)
        let wanted = self.csv_state_wanted();
        if !wanted && self.csv_marks.is_none() {
            return;
        }
        let format = self.csv_format();
        let want = wanted && format.quote != Quote::None;
        let scanner = CsvScanner::new(format);
        match (want, self.csv_marks.as_ref()) {
            (false, None) => return,
            (false, Some(_)) => self.drop_csv_state(),
            (true, Some(st)) if st.scanner == scanner => {}
            (true, _) => {
                self.drop_csv_state();
                let mut marks = CsvMarks::new(scanner, edit_table);
                // 作った直後に、画面のスレッドで近くまで数える(小さい文書は、これで数え終える)
                marks.settle_near(&self.editor.doc.buffer);
                self.csv_marks = Some(marks);
            }
        }
        self.kick_csv_job();
    }

    /// テーブルを破棄する(実行中の処理は中止する)
    pub(crate) fn drop_csv_state(&mut self) {
        if let Some(mut st) = self.csv_marks.take() {
            st.cancel();
        }
        self.csv_provisional = None;
    }

    /// 本文編集時のテーブル更新(`hl_edited` から呼ぶ)
    pub(crate) fn csv_edited(
        &mut self,
        change: LineChange,
        bytes_before: usize,
        first_changed: Option<usize>,
    ) {
        let Some(st) = self.csv_marks.as_mut() else {
            return;
        };
        st.edited(&self.editor.doc.buffer, change, bytes_before, first_changed);
        self.kick_csv_job();
    }

    /// 未走査の箇所があり処理が停止中なら、バックグラウンド処理を開始する
    pub(crate) fn kick_csv_job(&mut self) {
        let Some(st) = self.csv_marks.as_mut() else {
            return;
        };
        let (proxy, flag, key) = (self.proxy.clone(), self.csv_wake_pending.clone(), self.key);
        st.kick(&self.editor.doc.buffer, move || {
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = proxy.send_event(UserEvent::CsvCount(key));
            }
        });
    }

    /// バックグラウンド再走査の結果を反映する(時間上限まで処理し、残りは次のイベントで継続)。
    /// 仮状態で描画した箇所があれば再描画する
    pub(crate) fn pump_csv(&mut self) {
        self.csv_wake_pending.store(false, Ordering::Release);
        let Pumped {
            changed,
            done,
            more,
        } = match self.csv_marks.as_mut() {
            Some(st) => st.pump(Instant::now(), PUMP_BUDGET),
            None => Pumped::default(),
        };
        if more && !self.csv_wake_pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::CsvCount(self.key));
        }
        if done {
            self.kick_csv_job();
            self.table_clamp_all();
        }
        if changed
            && let Some(st) = self.csv_marks.as_ref()
            && repaint_due(self.csv_provisional, st.table.verified_to())
        {
            self.csv_provisional = None;
            // ミニマップのキャッシュ行に仮状態で生成されたものが含まれるため再構築する
            self.minimap_invalidate();
            self.paint_all();
        } else if changed && self.any_table() {
            // 表ペインは走査に伴いレコード数(行番号欄の幅や縦スクロールバーのつまみ)が変わるため再描画する
            self.paint_all();
        }
    }

    /// 行 `line` の次行にある行頭の状態(その行の終わりの状態)。表が無い・区切りが遠いときは None。
    /// 編集のあと、その行より下の色が変わるかを調べるために使う
    pub(crate) fn csv_next_head(&self, line: usize) -> Option<(Mode, u32)> {
        let st = self.csv_marks.as_ref()?;
        let buf = &self.editor.doc.buffer;
        if line + 1 >= buf.len_lines() {
            return None;
        }
        let pos = buf.line_start(line + 1);
        state_near(st.scanner, Some(&st.table), buf, pos, 0).map(|s| (s.mode, s.col))
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/csvstate/tests.rs"]
mod tests;
