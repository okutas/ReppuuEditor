//! インデントスタイルの検出。本文先頭の行のインデントから、タブか半角空白か、および
//! 半角空白時の 1 段幅を判定する。行イテレータのみを受け取る純粋関数で、先頭付近だけを見るため大ファイルでも一定時間で完了する。

use crate::buffer::TextBuffer;

/// 調べる行数の上限
pub const INDENT_SAMPLE_LINES: usize = 1000;
/// 1 行から調べるバイト数の上限
pub const INDENT_LINE_BYTES: usize = 4096;
/// 字下げのある行がこれより少ないときは、決めない
const MIN_INDENTED_LINES: usize = 10;
/// 幅の候補(隣り合う行の字下げの差が、この中で最も多いものを 1 段の幅にする)
const WIDTHS: [usize; 4] = [2, 3, 4, 8];

/// 検出したインデントスタイル
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndentStyle {
    /// タブで字下げするか(false なら半角空白)
    pub use_tabs: bool,
    /// 半角空白のときの 1 段の幅。決められないとき(タブ文字がある・差の手がかりが無い・タブで字下げするとき)は None
    pub width: Option<u32>,
}

/// 行頭の半角空白の数。字下げが無い行・空白だけの行・コメントの続きの行(` * ...`)は None
fn leading_spaces(line: &str) -> Option<usize> {
    let n = line.bytes().take_while(|b| *b == b' ').count();
    let rest = &line[n..];
    if rest.is_empty() || rest.starts_with('\t') {
        return None;
    }
    // ` * ...`・` */` の形(行頭が `*` で、そのあとが空白か `/` か行末)は、コメントの続き
    let mut chars = rest.chars();
    let comment_cont =
        n > 0 && chars.next() == Some('*') && chars.next().is_none_or(|c| c == ' ' || c == '/');
    (n > 0 && !comment_cont).then_some(n)
}

/// `lines`(改行を除く行の並び。先頭から)のインデントスタイルを決める。
/// 数える行は、タブか半角空白で始まる、空白だけでない行(コメントの続きの行を除く)。
/// 数えた行が 10 に満たなければ None。タブで始まる行が半角空白で始まる行より多ければタブ。
/// 半角空白のときは、隣り合う字下げのある行の字下げの差(2〜8)を数え、2・3・4・8 のうち最も多いもの(同数なら小さい方)を幅にする。
/// 調べた行のどこにもタブ文字が無いときだけ幅を決める(タブがあると幅は表示に関わるため)
pub fn detect_indent_style<S: AsRef<str>>(
    lines: impl IntoIterator<Item = S>,
) -> Option<IndentStyle> {
    let (mut tabs, mut spaces) = (0usize, 0usize);
    let mut any_tab = false;
    let mut diffs = [0usize; 9];
    // 直前の行(字下げのある行)の字下げの数
    let mut prev: Option<usize> = None;
    for line in lines.into_iter().take(INDENT_SAMPLE_LINES) {
        let line = line.as_ref();
        any_tab |= line.contains('\t');
        if line.starts_with('\t') {
            if !line.trim_matches('\t').is_empty() {
                tabs += 1;
            }
            prev = None;
            continue;
        }
        match leading_spaces(line) {
            Some(n) => {
                spaces += 1;
                if let Some(p) = prev {
                    let d = n.abs_diff(p);
                    if (2..=8).contains(&d) {
                        diffs[d] += 1;
                    }
                }
                prev = Some(n);
            }
            None => prev = None,
        }
    }
    if tabs + spaces < MIN_INDENTED_LINES {
        return None;
    }
    let use_tabs = tabs > spaces;
    let width = if use_tabs || any_tab {
        None
    } else {
        // 同数のときは小さい方(昇順に見て、より多いときだけ入れ替える)
        let mut best: Option<usize> = None;
        for w in WIDTHS {
            if diffs[w] > 0 && best.is_none_or(|b| diffs[w] > diffs[b]) {
                best = Some(w);
            }
        }
        best.map(|w| w as u32)
    };
    Some(IndentStyle { use_tabs, width })
}

/// 本文の先頭の `INDENT_SAMPLE_LINES` 行から検出する(1 行は先頭 `INDENT_LINE_BYTES` バイトまで)
pub fn detect_indent_style_in(buf: &TextBuffer) -> Option<IndentStyle> {
    let lines = buf.lines_from(0, INDENT_SAMPLE_LINES, INDENT_LINE_BYTES);
    detect_indent_style(lines.iter().map(|l| l.text.as_str()))
}

#[cfg(test)]
#[path = "../../../test/core/unit/indentstyle/tests.rs"]
mod tests;
