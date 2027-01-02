//! 1 バイト文字コードおよびテーブル変換方式に共通する読み書きのメインループ。
//!
//! いずれも「ASCII の連続領域は一括コピーし、それ以外のバイト(文字)は 1 つずつ処理する」流れで共通しており、
//! 異なるのは「1 単位あたりの処理」のみである。共通ループをここに集約し、各文字コードからクロージャで渡す。
//! 渡されたクロージャは呼び出し元へインライン展開されるため、手書きループと同等の性能が得られる。

use crate::encode::Unmappable;
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high};

/// 先頭から続く ASCII(0x80 未満)のバイト数。
// 1 文字ごとに呼ばれるホットパスのため、関数呼び出しが残らないよう単純なループでインライン展開を保証する
// (`iter().position()` では展開されず、呼び出しオーバーヘッドが残って遅くなる)。
#[inline(always)]
pub(crate) fn ascii_run_len(b: &[u8]) -> usize {
    let mut n = 0;
    while n < b.len() && b[n] < 0x80 {
        n += 1;
    }
    n
}

#[inline]
pub(crate) fn push_ascii(out: &mut String, b: &[u8]) {
    // b は全部 ASCII なので、検査は必ず通る
    if let Ok(s) = std::str::from_utf8(b) {
        out.push_str(s);
    }
}

/// デコードの共通ループ。`ascii` が true なら連続する ASCII 領域をそのまま一括コピーする。
/// 非 ASCII 位置では入力全体と現在位置を `step` に渡す(1 文字ごとのスライス分割によるオーバーヘッドを避けるため)。
/// `step` は出力を `out` に追記して消費バイト数を返す。0 が返された場合は追加入力待ちとして現在位置を返す。
/// 最後まで消費した場合は `input.len()` を返す。
#[inline(always)]
pub(crate) fn decode_runs(
    input: &[u8],
    ascii: bool,
    out: &mut String,
    mut step: impl FnMut(&[u8], usize, &mut String) -> usize,
) -> usize {
    let len = input.len();
    let mut i = 0;
    while i < len {
        if ascii {
            let run = ascii_run_len(&input[i..]);
            if run > 0 {
                push_ascii(out, &input[i..i + run]);
                i += run;
                if i >= len {
                    break;
                }
            }
        }
        let used = step(input, i, out);
        if used == 0 {
            return i;
        }
        i += used;
    }
    len
}

/// ラウンドトリップしない SJIS 符号(U+100000 + 符号)の出力方針。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpecialChar {
    /// 本来の文字として 1 単位処理に渡す。
    Original,
    /// SJIS 符号を 2 バイトで出力する。
    SjisCode,
}

/// エンコードの共通ループ。`ascii` が true なら連続する ASCII 領域をそのままコピーする。
/// 退避文字は元の 1 バイトへ戻し、ラウンドトリップしない SJIS 符号は `special` に従って出力する。
/// それ以外の U+100000 以上の文字および `one` が false を返した文字は、`question` を出力して `rep` にカウントする。
/// その他の文字は `one` で出力する(出力できたら true)。
#[inline(always)]
pub(crate) fn encode_runs(
    input: &str,
    ascii: bool,
    question: u8,
    special: SpecialChar,
    out: &mut Vec<u8>,
    rep: &mut Unmappable,
    mut one: impl FnMut(char, &mut Vec<u8>) -> bool,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if ascii {
            let run = ascii_run_len(&bytes[i..]);
            out.extend_from_slice(&bytes[i..i + run]);
            i += run;
            if i >= bytes.len() {
                break;
            }
        }
        let Some(mut c) = input[i..].chars().next() else {
            break;
        };
        let off = i;
        i += c.len_utf8();
        if c as u32 >= HIGH_PUA_FIRST {
            match classify_high(c) {
                HighChar::Escaped(b) => {
                    out.push(b);
                    continue;
                }
                HighChar::Special { code, original } => match special {
                    SpecialChar::SjisCode => {
                        out.extend_from_slice(&code.to_be_bytes());
                        continue;
                    }
                    SpecialChar::Original => c = original,
                },
                HighChar::Other => {
                    out.push(question);
                    rep.note(off, c);
                    continue;
                }
            }
        }
        if !one(c, out) {
            out.push(question);
            rep.note(off, c);
        }
    }
}
