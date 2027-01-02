//! 退避文字、外字、ラウンドトリップしない SJIS 符号の扱い。
//!
//! - 退避: ラウンドトリップしないバイトは 1 バイトずつ U+10FF00 + バイト値へ退避する
//! - 外字: SJIS の F040〜F9FC を U+E000〜U+E757 に割り当てる(一般的な慣例と同じ対応)
//! - ラウンドトリップしない SJIS 符号(NEC 選定 IBM 拡張文字など): U+100000 + 符号(例: ED40 → U+10ED40)に置き、
//!   表示・桁計算・コピー・SJIS 以外での保存では本来の文字(U+7E8A)として扱う

use crate::tables::{self, GAIJI_FIRST, GAIJI_LAST};

/// 退避した文字の先頭(U+10FF00)。
pub const ESCAPE_BASE: u32 = 0x10_FF00;

/// 補助私用領域 B の先頭(U+100000)。ここから先の文字は、保存では特別に扱う。
pub const HIGH_PUA_FIRST: u32 = 0x10_0000;

/// 1バイトを退避した文字にする。
#[inline]
pub fn escape_char(b: u8) -> char {
    // U+10FF00〜U+10FFFF は常に正しい文字
    char::from_u32(ESCAPE_BASE + u32::from(b)).unwrap_or('\u{10FF00}')
}

/// 退避した文字なら、元の1バイトを返す。
#[inline]
pub fn escaped_byte(c: char) -> Option<u8> {
    let v = c as u32;
    if v >= ESCAPE_BASE {
        Some((v - ESCAPE_BASE) as u8)
    } else {
        None
    }
}

/// 退避した文字か。
#[inline]
pub fn is_escaped(c: char) -> bool {
    c as u32 >= ESCAPE_BASE
}

/// バイト列を退避文字に変換して `out` に追記する。
pub(crate) fn push_escaped(out: &mut String, bytes: &[u8]) {
    for &b in bytes {
        out.push(escape_char(b));
    }
}

/// SJIS の外字の領域(U+E000〜U+E757)か。
#[inline]
pub fn is_gaiji(c: char) -> bool {
    (GAIJI_FIRST..=GAIJI_LAST).contains(&(c as u32))
}

/// U+100000 以上の文字(保存で特別に扱う)の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighChar {
    /// 退避した文字。保存では元の1バイトを書く。
    Escaped(u8),
    /// ラウンドトリップしない SJIS 符号。`code` は SJIS 符号、`original` は本来の文字。
    Special { code: u16, original: char },
    /// それ以外の補助私用領域 B の文字。保存すると失われる文字として扱う。
    Other,
}

/// U+100000 以上の文字を分類する。
pub fn classify_high(c: char) -> HighChar {
    if let Some(b) = escaped_byte(c) {
        return HighChar::Escaped(b);
    }
    match tables::sjis_dec().special(c) {
        Some((code, original)) => HighChar::Special { code, original },
        None => HighChar::Other,
    }
}

/// ラウンドトリップしない SJIS 符号を表す文字(U+100000 + SJIS 符号)か。
pub fn is_special(c: char) -> bool {
    let v = c as u32;
    (HIGH_PUA_FIRST..ESCAPE_BASE).contains(&v) && tables::sjis_dec().special(c).is_some()
}

/// ラウンドトリップしない SJIS 符号を表す文字なら本来の文字、それ以外は `c` をそのまま返す。
/// 表示幅・コピー・検索で使用する。退避文字は変更しない。
pub fn base_char(c: char) -> char {
    let v = c as u32;
    if !(HIGH_PUA_FIRST..ESCAPE_BASE).contains(&v) {
        return c;
    }
    tables::sjis_dec().special(c).map(|(_, o)| o).unwrap_or(c)
}
