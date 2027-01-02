//! CESU-8 の読み書き。
//!
//! UTF-8 と同様だが、U+10000 以上の文字をサロゲートペア各 3 バイト(計 6 バイト)で表す。
//! デコード時、孤立サロゲート・4 バイトの UTF-8 シーケンス(F0 以上)・不正なバイトは
//! 1 バイトずつ退避する。U+100000 以上のペアは UTF-8 と同様に 6 バイトすべて退避する。

use crate::encode::Unmappable;
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high, push_escaped};

/// サロゲートの先頭バイト(ED)と、上位・下位サロゲートの 2 バイト目の範囲。
const SURROGATE_LEAD: u8 = 0xED;
const HIGH_SECOND_FIRST: u8 = 0xA0;
const HIGH_SECOND: std::ops::RangeInclusive<u8> = HIGH_SECOND_FIRST..=0xAF;
const LOW_SECOND: std::ops::RangeInclusive<u8> = 0xB0..=0xBF;
/// サロゲートペアのバイト長(3 バイト × 2)。
const PAIR_LEN: usize = 6;
/// 4 バイト UTF-8 先頭バイトの最小値(F0)。
pub(crate) const FOUR_BYTE_LEAD: u8 = 0xF0;

#[inline]
fn is_cont(b: u8) -> bool {
    b & 0xC0 == 0x80
}

/// 先頭シーケンスのデコード結果。
enum Step {
    /// 1 文字(文字, 使うバイト数)
    Char(char, usize),
    /// サロゲートペアの文字(コードポイント)。6 バイト消費する
    Pair(u32),
    /// 不正なバイト列(先頭 1 バイトを退避する)
    Bad,
    /// 入力不足(最終チャンクでなければ次へ持ち越す)
    Need,
}

/// `s`(先頭は 0x80 以上)から先頭 1 文字分をデコードする。
fn step(s: &[u8]) -> Step {
    let b0 = s[0];
    match b0 {
        0xC2..=0xDF => match s.get(1) {
            None => Step::Need,
            Some(&b1) if is_cont(b1) => {
                let v = ((u32::from(b0) & 0x1F) << 6) | (u32::from(b1) & 0x3F);
                char::from_u32(v).map_or(Step::Bad, |c| Step::Char(c, 2))
            }
            Some(_) => Step::Bad,
        },
        0xE0..=0xEF => {
            let second_min = if b0 == 0xE0 { 0xA0 } else { 0x80 };
            let b1 = match s.get(1) {
                None => return Step::Need,
                Some(&b) if (second_min..=0xBF).contains(&b) => b,
                Some(_) => return Step::Bad,
            };
            let b2 = match s.get(2) {
                None => return Step::Need,
                Some(&b) if is_cont(b) => b,
                Some(_) => return Step::Bad,
            };
            if b0 == SURROGATE_LEAD && b1 >= HIGH_SECOND_FIRST {
                return surrogate_pair(s, b1, b2);
            }
            let v = ((u32::from(b0) & 0x0F) << 12)
                | ((u32::from(b1) & 0x3F) << 6)
                | (u32::from(b2) & 0x3F);
            char::from_u32(v).map_or(Step::Bad, |c| Step::Char(c, 3))
        }
        // 80〜C1、F0〜FF
        _ => Step::Bad,
    }
}

/// 3 バイトの上位サロゲートに続く 3 バイトの下位サロゲートを読んで、1 文字にする。
/// `b1`・`b2` は先頭の 3 バイトの 2・3 バイト目。
fn surrogate_pair(s: &[u8], b1: u8, b2: u8) -> Step {
    if !HIGH_SECOND.contains(&b1) {
        // 単独の下位サロゲート
        return Step::Bad;
    }
    match s.get(3) {
        None => return Step::Need,
        Some(&b) if b == SURROGATE_LEAD => {}
        Some(_) => return Step::Bad,
    }
    let c1 = match s.get(4) {
        None => return Step::Need,
        Some(&b) if LOW_SECOND.contains(&b) => b,
        Some(_) => return Step::Bad,
    };
    let c2 = match s.get(5) {
        None => return Step::Need,
        Some(&b) if is_cont(b) => b,
        Some(_) => return Step::Bad,
    };
    let high = ((u32::from(b1) & 0x3F) << 6) | (u32::from(b2) & 0x3F);
    let low = ((u32::from(c1) & 0x3F) << 6) | (u32::from(c2) & 0x3F);
    Step::Pair(0x1_0000 + ((high & 0x3FF) << 10) + (low & 0x3FF))
}

/// `input` をデコードして `out` に追記し、消費したバイト数を返す。
/// `last` が false の場合、末尾の不完全なシーケンスは消費せず残す(次へ持ち越す)。
pub(crate) fn decode(input: &[u8], last: bool, out: &mut String) -> usize {
    let len = input.len();
    let mut pos = 0;
    // 次の ED または F0 以上のバイト位置(それまでは通常の UTF-8 として一括コピーする)
    let mut special = next_special(input, 0);
    while pos < len {
        if pos > special {
            special = next_special(input, pos);
        }
        match std::str::from_utf8(&input[pos..special]) {
            Ok(s) => {
                out.push_str(s);
                pos = special;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if let Ok(s) = std::str::from_utf8(&input[pos..pos + valid]) {
                    out.push_str(s);
                }
                pos += valid;
            }
        }
        if pos >= len {
            break;
        }
        match step(&input[pos..]) {
            Step::Char(c, n) => {
                out.push(c);
                pos += n;
            }
            Step::Pair(v) => {
                if v >= HIGH_PUA_FIRST {
                    push_escaped(out, &input[pos..pos + PAIR_LEN]);
                } else if let Some(c) = char::from_u32(v) {
                    out.push(c);
                }
                pos += PAIR_LEN;
            }
            Step::Bad => {
                push_escaped(out, &input[pos..=pos]);
                pos += 1;
            }
            Step::Need => {
                if !last {
                    return pos;
                }
                push_escaped(out, &input[pos..=pos]);
                pos += 1;
            }
        }
    }
    len
}

/// `from` 以降で最初の「ED か F0 以上のバイト」の位置(無ければ末尾)。
fn next_special(input: &[u8], from: usize) -> usize {
    input[from..]
        .iter()
        .position(|&b| b == SURROGATE_LEAD || b >= FOUR_BYTE_LEAD)
        .map_or(input.len(), |p| from + p)
}

/// 自動判定用の走査結果。
pub(crate) struct Scan {
    /// 有効な CESU-8 か(バッファ末尾で途切れたシーケンスは許容)。
    pub valid: bool,
    /// サロゲートペア(6 バイト)の出現数。
    pub pairs: usize,
}

/// `d` を CESU-8 として検査する。
pub(crate) fn scan(d: &[u8]) -> Scan {
    let mut pos = 0;
    let mut pairs = 0;
    while pos < d.len() {
        if d[pos] < 0x80 {
            pos += 1;
            continue;
        }
        match step(&d[pos..]) {
            Step::Char(_, n) => pos += n,
            Step::Pair(_) => {
                pairs += 1;
                pos += PAIR_LEN;
            }
            Step::Bad => {
                return Scan {
                    valid: false,
                    pairs,
                };
            }
            // 読み込み境界で途切れただけ
            Step::Need => break,
        }
    }
    Scan { valid: true, pairs }
}

/// UTF-16 の 1 コードユニットを 3 バイトで出力する。
fn push_unit(out: &mut Vec<u8>, u: u32) {
    out.push(0xE0 | (u >> 12) as u8);
    out.push(0x80 | ((u >> 6) & 0x3F) as u8);
    out.push(0x80 | (u & 0x3F) as u8);
}

/// `input` を CESU-8 でエンコードし `out` に追記する。U+10000 以上の文字は 6 バイトで出力する。
/// 退避文字は元の 1 バイトに戻し、それ以外の U+100000 以上の文字は `?` に置換してカウントする。
pub(crate) fn encode(input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    let bytes = input.as_bytes();
    let mut copied = 0;
    let mut search = 0;
    // U+10000 以上の文字は F0 以上で始まる。なければそのままコピーする
    while let Some(rel) = bytes[search..].iter().position(|&b| b >= FOUR_BYTE_LEAD) {
        let at = search + rel;
        let Some(c) = input[at..].chars().next() else {
            break;
        };
        out.extend_from_slice(&bytes[copied..at]);
        let v = c as u32;
        if v < HIGH_PUA_FIRST {
            let u = v - 0x1_0000;
            push_unit(out, 0xD800 + (u >> 10));
            push_unit(out, 0xDC00 + (u & 0x3FF));
        } else {
            match classify_high(c) {
                HighChar::Escaped(b) => out.push(b),
                HighChar::Special { original, .. } => {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(original.encode_utf8(&mut buf).as_bytes());
                }
                HighChar::Other => {
                    out.push(b'?');
                    rep.note(at, c);
                }
            }
        }
        copied = at + c.len_utf8();
        search = copied;
    }
    out.extend_from_slice(&bytes[copied..]);
}
