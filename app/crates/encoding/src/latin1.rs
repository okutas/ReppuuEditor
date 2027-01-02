//! Latin1(Windows-1252)の読み書き。
//!
//! 0x00〜0x7F は ASCII、0xA0〜0xFF は U+00A0〜U+00FF、0x80〜0x9F は Windows-1252 の割り当て。
//! 割り当ての無い 5 つのバイト(0x81・0x8D・0x8F・0x90・0x9D)は退避する。

use crate::encode::Unmappable;
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high, push_escaped};
use crate::runs::{SpecialChar, decode_runs, encode_runs};

/// 0x80〜0x9F の割り当て(0 は割り当て無し)。
const HIGH_TABLE: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// 表の先頭のバイト。
const TABLE_FIRST: u8 = 0x80;
/// 0xA0 から先は、そのまま U+00A0〜U+00FF。
const DIRECT_FIRST: u32 = 0xA0;
const DIRECT_LAST: u32 = 0xFF;

/// バイトを文字にする。割り当ての無いバイトは None。
#[inline]
fn byte_to_char(b: u8) -> Option<char> {
    if b < TABLE_FIRST {
        Some(b as char)
    } else if u32::from(b) >= DIRECT_FIRST {
        char::from_u32(u32::from(b))
    } else {
        match HIGH_TABLE[(b - TABLE_FIRST) as usize] {
            0 => None,
            v => char::from_u32(u32::from(v)),
        }
    }
}

/// 文字をバイトにする。表せなければ None。
#[inline]
fn char_to_byte(c: char) -> Option<u8> {
    let v = c as u32;
    if v < u32::from(TABLE_FIRST) || (DIRECT_FIRST..=DIRECT_LAST).contains(&v) {
        return Some(v as u8);
    }
    let v = u16::try_from(v).ok()?;
    HIGH_TABLE
        .iter()
        .position(|&t| t == v)
        .map(|i| TABLE_FIRST + i as u8)
}

/// `input` をデコードして `out` に追記し、消費バイト数(全量)を返す。
pub(crate) fn decode(input: &[u8], out: &mut String) -> usize {
    decode_runs(input, true, out, |input, i, out| {
        match byte_to_char(input[i]) {
            Some(c) => out.push(c),
            None => push_escaped(out, &input[i..=i]),
        }
        1
    })
}

/// `input` を Latin1 でエンコードして `out` に追記する。表現不可文字は `?` に置換してカウントする。
pub(crate) fn encode(input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    encode_runs(
        input,
        true,
        b'?',
        SpecialChar::Original,
        out,
        rep,
        |c, out| match char_to_byte(c) {
            Some(b) => {
                out.push(b);
                true
            }
            None => false,
        },
    );
}

/// `c`(非 ASCII)が Latin1 で表現可能か。退避文字やラウンドトリップしない SJIS 符号は
/// 本来の文字で判定する。
pub(crate) fn can_encode(c: char) -> bool {
    if c as u32 >= HIGH_PUA_FIRST {
        return match classify_high(c) {
            HighChar::Escaped(_) => true,
            HighChar::Special { original, .. } => char_to_byte(original).is_some(),
            HighChar::Other => false,
        };
    }
    char_to_byte(c).is_some()
}
