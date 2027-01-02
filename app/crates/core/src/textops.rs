//! 範囲の文字列の整形(タブと空白の変換、行頭・行末の空白)。純粋な関数。
//!
//! 桁は論理行の頭から、今の桁の数え方(`ColumnMetric`。全角は 2 桁、タブはタブ幅)で数える。
//! 文字列の途中の改行で桁は 0 に戻る。文字列の頭の桁は `start_col` で渡す。

use unicode_segmentation::UnicodeSegmentation;

use crate::columns::ColumnMetric;
use crate::eol::{self, EolMode};

/// 空白の削除の対象(半角空白・全角空白・タブ)か。
pub fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\u{3000}' | '\t')
}

/// 文字列の頭の、空白の並びのバイト数。
pub fn head_blank_len(s: &str) -> usize {
    s.len() - s.trim_start_matches(is_blank).len()
}

/// 文字列の終わりの、空白の並びのバイト数。
pub fn tail_blank_len(s: &str) -> usize {
    s.len() - s.trim_end_matches(is_blank).len()
}

/// タブを、次のタブの位置まで届く数の半角空白にする。
pub fn tabs_to_spaces(text: &str, start_col: u32, metric: &dyn ColumnMetric) -> String {
    tabs_to_spaces_with(text, start_col, metric, EolMode::Ascii)
}

/// `tabs_to_spaces` の、改行の範囲の指定つき(`Unicode` なら NEL・LS・PS でも桁が 0 に戻る)。
pub fn tabs_to_spaces_with(
    text: &str,
    start_col: u32,
    metric: &dyn ColumnMetric,
    mode: EolMode,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut col = start_col;
    for g in text.graphemes(true) {
        if eol::is_eol_with(g, mode) {
            out.push_str(g);
            col = 0;
            continue;
        }
        let (cols, _) = metric.measure(g, col);
        if g == "\t" {
            out.extend(std::iter::repeat_n(' ', cols as usize));
        } else {
            out.push_str(g);
        }
        col += cols;
    }
    out
}

/// 半角空白の連続(桁 `from` から `n` 個)を出力する。タブ位置に到達する区間はタブへ変換する(空白 1 つだけの区間はそのまま)。
fn push_blank_run(out: &mut String, from: u32, n: u32, tab_width: u32) {
    let end = from + n;
    let mut pos = from;
    while pos < end {
        let stop = (pos / tab_width + 1) * tab_width;
        if stop > end {
            out.extend(std::iter::repeat_n(' ', (end - pos) as usize));
            return;
        }
        if stop - pos >= 2 {
            out.push('\t');
        } else {
            out.push(' ');
        }
        pos = stop;
    }
}

/// 半角空白の並びのうち、タブの位置で終わる部分をタブにする。全角空白は変えない。
pub fn spaces_to_tabs(
    text: &str,
    start_col: u32,
    tab_width: u32,
    metric: &dyn ColumnMetric,
) -> String {
    spaces_to_tabs_with(text, start_col, tab_width, metric, EolMode::Ascii)
}

/// `spaces_to_tabs` の、改行の範囲の指定つき(`Unicode` なら NEL・LS・PS でも桁が 0 に戻る)。
pub fn spaces_to_tabs_with(
    text: &str,
    start_col: u32,
    tab_width: u32,
    metric: &dyn ColumnMetric,
    mode: EolMode,
) -> String {
    let tab_width = tab_width.max(1);
    let mut out = String::with_capacity(text.len());
    let mut col = start_col;
    // 続いている半角空白の、始まりの桁と数
    let mut run: Option<(u32, u32)> = None;
    for g in text.graphemes(true) {
        if g == " " {
            run = Some(match run {
                Some((from, n)) => (from, n + 1),
                None => (col, 1),
            });
            col += 1;
            continue;
        }
        if let Some((from, n)) = run.take() {
            push_blank_run(&mut out, from, n, tab_width);
        }
        out.push_str(g);
        if eol::is_eol_with(g, mode) {
            col = 0;
        } else {
            col += metric.measure(g, col).0;
        }
    }
    if let Some((from, n)) = run {
        push_blank_run(&mut out, from, n, tab_width);
    }
    out
}

#[cfg(test)]
#[path = "../../../test/core/unit/textops/tests.rs"]
mod tests;
