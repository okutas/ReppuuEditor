//! 桁の計算: 書記素ごとに、表示する桁数を決める

use std::sync::Arc;

use reppuu_csv::next_stop;
use reppuu_platform::Cell;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

use crate::ambiguous::{self, AmbiguousWidths};

/// 絵文字の書記素が占める桁数
const EMOJI_COLS: u32 = 2;
const MIN_COLS: u32 = 1;
/// 全角(東アジアの幅が W)の文字の桁数
const WIDE_COLS: u32 = 2;
/// 半角濁点・半角半濁点(書記素では前の文字に付くが、独立した半角1文字として1桁を持たせる)
const HALFWIDTH_VOICED_MARKS: std::ops::RangeInclusive<char> = '\u{FF9E}'..='\u{FF9F}';
const VARIATION_SELECTOR_16: char = '\u{FE0F}';
/// 地域指示記号(国旗は2つ組)
const REGIONAL_INDICATORS: std::ops::RangeInclusive<char> = '\u{1F1E6}'..='\u{1F1FF}';
/// 絵文字の主な範囲(Extended_Pictographic のうち SMP の部分)
const EMOJI_RANGE: std::ops::RangeInclusive<char> = '\u{1F300}'..='\u{1FAFF}';

/// 列の桁そろえで、幅を広げる区切りの字
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignKind {
    /// タブ(次の列の始まりまで進む。いちばん右の列より右は、タブ幅の倍数)
    Tab,
    /// カンマ(次の列の始まりまでの幅を持つ。いちばん右の列より右は、1 桁)
    Comma,
}

/// 桁をそろえるときに幅を広げるカンマ
const COMMA: &str = ",";
const COMMA_BYTE: u8 = b',';

/// 列の桁そろえ: 広げる字の種類と、列の始まりの桁の並び(昇順)。桁そろえをしない数え方も持つ
#[derive(Clone, Debug, PartialEq, Eq)]
struct Align {
    kind: AlignKind,
    starts: Vec<u32>,
    plain: Columns,
}

/// 桁の計算に使う設定。フォントごと(あいまい幅)・設定ごと(タブ幅)に作る。
/// 列の桁そろえ(`with_align`)があれば、区切りの字の幅が列の始まりの桁で決まる
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Columns {
    tab_width: u32,
    ambiguous: AmbiguousWidths,
    align: Option<Arc<Align>>,
    /// カンマを広げるか(ASCII の高速パスで `align` の中身を参照せず判定するためのキャッシュ)
    comma_stops: bool,
}

impl Columns {
    /// `tab_width` は桁数(0 は 1 として扱う)
    pub fn new(tab_width: u32, ambiguous: AmbiguousWidths) -> Self {
        Self {
            tab_width: tab_width.max(1),
            ambiguous,
            align: None,
            comma_stops: false,
        }
    }

    /// 桁揃えを追加した計測設定。`starts` は列の開始桁の配列(昇順)。空なら桁揃えなしの設定を返す
    pub fn with_align(&self, kind: AlignKind, starts: Vec<u32>) -> Self {
        let plain = self.plain().clone();
        if starts.is_empty() {
            return plain;
        }
        Self {
            tab_width: plain.tab_width,
            ambiguous: plain.ambiguous.clone(),
            comma_stops: kind == AlignKind::Comma,
            align: Some(Arc::new(Align {
                kind,
                starts,
                plain,
            })),
        }
    }

    /// 桁そろえをしない数え方(桁そろえが無ければ自分)。長い行や、入力欄など本文以外の文字に使う
    pub fn plain(&self) -> &Columns {
        self.align.as_ref().map_or(self, |a| &a.plain)
    }

    pub fn tab_width(&self) -> u32 {
        self.tab_width
    }

    /// 書記素1つの桁数と、タブかどうか。`col` はその開始桁(タブの計算に使う)
    pub fn measure(&self, grapheme: &str, col: u32) -> (u32, bool) {
        // ASCII の1文字の書記素(最も多い)は、タブと(広げるときの)カンマ以外はすべて1桁(制御文字も1桁として扱う)
        if let [b] = grapheme.as_bytes()
            && *b != b'\t'
            && !(self.comma_stops && *b == COMMA_BYTE)
            && b.is_ascii()
        {
            return (MIN_COLS, false);
        }
        let first = grapheme.chars().next().unwrap_or(' ');
        // 漢字・ひらがな・カタカナの1文字(最も多い。あいまい幅ではなく、絵文字でもない)は2桁
        if matches!(first, '\u{4E00}'..='\u{9FFF}' | '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}')
            && grapheme.len() == first.len_utf8()
        {
            return (WIDE_COLS, false);
        }
        self.measure_general(grapheme, col)
    }

    /// 桁 `col` から、次の列の始まりまでの幅。`kind` が桁そろえでないとき、いちばん右の列の始まり以降なら None
    fn stop_width(&self, kind: AlignKind, col: u32) -> Option<u32> {
        let a = self.align.as_deref().filter(|a| a.kind == kind)?;
        next_stop(&a.starts, col).map(|stop| stop - col)
    }

    /// `measure` の高速パスを通らない通常計算
    fn measure_general(&self, grapheme: &str, col: u32) -> (u32, bool) {
        let first = grapheme.chars().next().unwrap_or(' ');
        if first == '\t' {
            if let Some(w) = self.stop_width(AlignKind::Tab, col) {
                return (w, true);
            }
            return (self.tab_width - col % self.tab_width, true);
        }
        if grapheme == COMMA
            && self.comma_stops
            && let Some(w) = self.stop_width(AlignKind::Comma, col)
        {
            return (w, true);
        }
        // U+100000 以上: 退避した文字(1 バイトにつき 1 桁。「?」で描画)と、往復変換しない SJIS コードを表す文字(本来の文字と同じ桁)
        if first as u32 >= reppuu_encoding::HIGH_PUA_FIRST {
            if reppuu_encoding::is_escaped(first) {
                return (MIN_COLS, false);
            }
            let base = reppuu_encoding::base_char(first);
            if base != first {
                let mut s = String::with_capacity(grapheme.len());
                s.push(base);
                s.push_str(&grapheme[first.len_utf8()..]);
                return self.measure_general(&s, col);
            }
        }
        if grapheme.contains(VARIATION_SELECTOR_16)
            || REGIONAL_INDICATORS.contains(&first)
            || EMOJI_RANGE.contains(&first)
        {
            return (EMOJI_COLS, false);
        }
        let base = if ambiguous::is_ambiguous(first) {
            self.ambiguous.cols(first)
        } else {
            // 幅0(制御文字、先頭の結合文字など)は1桁として扱う
            first.width().map_or(MIN_COLS, |w| {
                u32::try_from(w).unwrap_or(u32::MAX).max(MIN_COLS)
            })
        };
        // 先頭以外の半角濁点・半角半濁点は 1 桁ずつ加算する
        let marks = u32::try_from(
            grapheme
                .chars()
                .skip(1)
                .filter(|c| HALFWIDTH_VOICED_MARKS.contains(c))
                .count(),
        )
        .unwrap_or(u32::MAX);
        (base + marks, false)
    }

    /// `text`(改行を含まない)を書記素に分け、桁を割り当てて順に返す
    pub fn cells<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Cell> + 'a {
        self.cells_from(text, 0)
    }

    /// `cells` の開始桁指定版(超長い行の区間途中から数える場合。タブ幅は開始桁で決まる)
    pub fn cells_from<'a>(
        &'a self,
        text: &'a str,
        start_col: u32,
    ) -> impl Iterator<Item = Cell> + 'a {
        let mut col = start_col;
        text.grapheme_indices(true).map(move |(start, g)| {
            let (cols, is_tab) = self.measure(g, col);
            let cell = Cell {
                start,
                end: start + g.len(),
                col,
                cols,
                is_tab,
            };
            col += cols;
            cell
        })
    }

    /// 開始桁が `stop_col` 未満の書記素だけを集める(画面の右にはみ出した先は処理しない)
    pub fn layout(&self, text: &str, stop_col: u32) -> Vec<Cell> {
        self.cells(text).take_while(|c| c.col < stop_col).collect()
    }

    /// `layout` の、開始桁を指定する版
    pub fn layout_from(&self, text: &str, start_col: u32, stop_col: u32) -> Vec<Cell> {
        self.cells_from(text, start_col)
            .take_while(|c| c.col < stop_col)
            .collect()
    }

    /// `text` 全体の桁数
    pub fn total_cols(&self, text: &str) -> u32 {
        self.cells(text).last().map_or(0, |c| c.col + c.cols)
    }

    /// バイト位置 `byte`(書記素境界)の桁。`text` の長さ以上なら末尾の桁
    pub fn col_at_byte(&self, text: &str, byte: usize) -> u32 {
        self.col_at_byte_from(text, 0, byte)
    }

    /// `col_at_byte` の `text` 先頭桁指定版(超長行のウィンドウ区間。タブ幅は開始桁で決まる)
    pub fn col_at_byte_from(&self, text: &str, start_col: u32, byte: usize) -> u32 {
        let mut end = start_col;
        for cell in self.cells_from(text, start_col) {
            if cell.start >= byte {
                return cell.col;
            }
            end = cell.col + cell.cols;
        }
        end
    }

    /// 桁 `col` にある書記素の先頭のバイト位置。全角文字の途中の桁は、その文字の先頭を返す。
    /// 行末より右なら `text` の長さ
    pub fn byte_at_col(&self, text: &str, col: u32) -> usize {
        for cell in self.cells(text) {
            if col < cell.col + cell.cols {
                return cell.start;
            }
        }
        text.len()
    }
}

impl reppuu_core::ColumnMetric for Columns {
    fn measure(&self, grapheme: &str, col: u32) -> (u32, bool) {
        Columns::measure(self, grapheme, col)
    }

    fn unaligned(&self) -> Option<&dyn reppuu_core::ColumnMetric> {
        self.align
            .as_ref()
            .map(|a| &a.plain as &dyn reppuu_core::ColumnMetric)
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/columns/tests.rs"]
mod tests;
