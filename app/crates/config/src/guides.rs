//! 本文の縦線と TAB 表示に関する設定値のパース(ウィンドウを作らず検証できる純粋関数)。
//!
//! - 指定桁縦線: `N` と `S(A,B)`(A から B まで S おき)をカンマ区切りで指定する(例: `5(6,21), 80` → 6, 11, 16, 21, 80)
//! - TAB 表示文字: 半角文字を 8 文字まで

/// 指定桁縦線の最大本数
pub const VERTICAL_LINES_MAX: usize = 16;
/// 指定桁縦線の桁番号の範囲(1 始まり)
pub const VERTICAL_COLUMN_MIN: u32 = 1;
pub const VERTICAL_COLUMN_MAX: u32 = 10240;
/// 指定桁縦線入力欄の文字数上限
pub const VERTICAL_LINES_TEXT_MAX: usize = 200;
/// TAB 表示文字の文字数上限と既定値
pub const TAB_MARK_TEXT_MAX: usize = 8;
pub const TAB_MARK_TEXT_DEFAULT: &str = "^";

/// 半角範囲(ASCII 0x20〜0x7E および半角カナ U+FF61〜U+FF9F)の文字か
fn is_half_width(c: char) -> bool {
    matches!(c, '\u{20}'..='\u{7E}' | '\u{FF61}'..='\u{FF9F}')
}

/// TAB 表示文字として妥当か(空も許容。半角文字のみ最大 8 文字)
pub fn valid_tab_mark_text(text: &str) -> bool {
    text.chars().count() <= TAB_MARK_TEXT_MAX && text.chars().all(is_half_width)
}

/// 先頭の 10 進数値を読む。数字が無ければ None
fn number(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<u32> {
    let mut n: Option<u32> = None;
    while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
        chars.next();
        n = Some(n.unwrap_or(0).checked_mul(10)?.checked_add(d)?);
    }
    n
}

/// 指定桁縦線の書式エラー(構文不正・範囲外・17 本以上)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerticalLinesError;

/// 指定桁縦線の指定文字列をパースし、1 始まりの桁番号を昇順・重複なしで返す。空白は無視する。
/// 空文字は空の `Vec`。構文不正・範囲外・17 本以上の場合は Err
pub fn parse_vertical_lines(text: &str) -> Result<Vec<u32>, VerticalLinesError> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut cols: Vec<u32> = Vec::new();
    if text.is_empty() {
        return Ok(cols);
    }
    let range = VERTICAL_COLUMN_MIN..=VERTICAL_COLUMN_MAX;
    let mut chars = text.chars().peekable();
    loop {
        let first = number(&mut chars).ok_or(VerticalLinesError)?;
        if chars.peek() == Some(&'(') {
            // S(A,B): A から B まで S おき
            chars.next();
            let from = number(&mut chars).ok_or(VerticalLinesError)?;
            if chars.next() != Some(',') {
                return Err(VerticalLinesError);
            }
            let to = number(&mut chars).ok_or(VerticalLinesError)?;
            if chars.next() != Some(')') {
                return Err(VerticalLinesError);
            }
            if first == 0 || !range.contains(&from) || !range.contains(&to) || from > to {
                return Err(VerticalLinesError);
            }
            let mut c = from;
            while c <= to {
                cols.push(c);
                if cols.len() > VERTICAL_LINES_MAX * 2 {
                    return Err(VerticalLinesError);
                }
                c = c.checked_add(first).ok_or(VerticalLinesError)?;
            }
        } else {
            if !range.contains(&first) {
                return Err(VerticalLinesError);
            }
            cols.push(first);
        }
        match chars.next() {
            None => break,
            Some(',') => {}
            Some(_) => return Err(VerticalLinesError),
        }
    }
    cols.sort_unstable();
    cols.dedup();
    if cols.len() > VERTICAL_LINES_MAX {
        return Err(VerticalLinesError);
    }
    Ok(cols)
}

#[cfg(test)]
#[path = "../../../test/config/unit/guides/tests.rs"]
mod tests;
