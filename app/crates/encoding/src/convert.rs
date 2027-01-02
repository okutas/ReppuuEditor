//! 選択文字列の文字コード変換(バイト列としての再解釈)。
//!
//! 本文は Unicode で保持するため、変換は文字列をバイト列として再解釈する形で行う。
//! - 「X から SJIS」: 文字列を Shift_JIS のバイト列へ変換し、X としてデコードし直す
//! - 「SJIS から X」: 文字列を X のバイト列へ変換し、Shift_JIS としてデコードし直す
//!
//! 読めないバイトはファイル読み込み時と同様に退避文字となる(元のバイトへ復元可能)。

use crate::armor::decode_base64;
use crate::code::CharCode;
use crate::decode::Decoder;
use crate::detect::detect;
use crate::encode::Encoder;
use crate::utf7::{decode_utf7, encode_utf7};

/// 変換の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    /// 自動判定された文字コードとしてデコードし直す(Shift_JIS と判定された場合は無変換)。
    AutoToSjis,
    /// ISO-2022-JP としてデコードし直し、MIME エンコード語(ISO-2022-JP の B/Q)も復号する。
    MailToSjis,
    EucToSjis,
    /// UTF-16 リトルエンディアン。
    Utf16ToSjis,
    Utf16BeToSjis,
    Utf8ToSjis,
    Utf7ToSjis,
    SjisToJis,
    SjisToEuc,
    SjisToUtf8,
    SjisToUtf7,
}

/// 変換できなかった理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertError {
    /// 文字列に Shift_JIS で表せない文字がある。
    NotInSjis,
    /// 文字列に変換先の文字コード(名前)で表せない文字がある。
    NotInTarget(&'static str),
}

/// 変換先の文字コード名(通知メッセージ用)。
fn target_name(kind: Conversion) -> &'static str {
    match kind {
        Conversion::SjisToJis => "JIS",
        Conversion::SjisToEuc => "EUC-JP",
        Conversion::SjisToUtf8 => "UTF-8",
        _ => "UTF-7",
    }
}

fn read_bytes(code: CharCode, bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    Decoder::new(code).decode(bytes, true, &mut out);
    out
}

fn sjis_bytes(text: &str) -> Result<Vec<u8>, ConvertError> {
    let mut bytes = Vec::with_capacity(text.len());
    let rep = Encoder::new(CharCode::Sjis, false).encode(text, true, &mut bytes);
    if rep.count > 0 {
        return Err(ConvertError::NotInSjis);
    }
    Ok(bytes)
}

/// 選択文字列を変換する。
pub fn convert(kind: Conversion, text: &str) -> Result<String, ConvertError> {
    match kind {
        Conversion::SjisToJis
        | Conversion::SjisToEuc
        | Conversion::SjisToUtf8
        | Conversion::SjisToUtf7 => {
            let mut bytes = Vec::with_capacity(text.len());
            let unmappable = match kind {
                Conversion::SjisToJis => {
                    Encoder::new(CharCode::Jis, false).encode(text, true, &mut bytes)
                }
                Conversion::SjisToEuc => {
                    Encoder::new(CharCode::EucJp, false).encode(text, true, &mut bytes)
                }
                Conversion::SjisToUtf8 => {
                    Encoder::new(CharCode::Utf8, false).encode(text, true, &mut bytes)
                }
                _ => encode_utf7(text, &mut bytes),
            };
            if unmappable.count > 0 {
                return Err(ConvertError::NotInTarget(target_name(kind)));
            }
            Ok(read_bytes(CharCode::Sjis, &bytes))
        }
        _ => {
            let bytes = sjis_bytes(text)?;
            Ok(match kind {
                Conversion::AutoToSjis => {
                    let found = detect(&bytes);
                    if found.code == CharCode::Sjis {
                        text.to_string()
                    } else {
                        read_bytes(found.code, &bytes)
                    }
                }
                Conversion::MailToSjis => read_mail(&bytes),
                Conversion::EucToSjis => read_bytes(CharCode::EucJp, &bytes),
                Conversion::Utf16ToSjis => read_bytes(CharCode::Utf16Le, &bytes),
                Conversion::Utf16BeToSjis => read_bytes(CharCode::Utf16Be, &bytes),
                Conversion::Utf8ToSjis => read_bytes(CharCode::Utf8, &bytes),
                _ => {
                    let mut out = String::with_capacity(bytes.len());
                    decode_utf7(&bytes, &mut out);
                    out
                }
            })
        }
    }
}

// ---------------------------------------------------------------------------
// E-Mail(MIME の符号化された語)
// ---------------------------------------------------------------------------

/// Q 符号化(`=XX` と、空白を表す `_`)を復号する。
fn decode_q(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b'_' => out.push(b' '),
            b'=' => {
                let hex = text.get(i + 1..i + 3)?;
                let hex = std::str::from_utf8(hex).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    Some(out)
}

/// `at` から始まる MIME エンコード語(B/Q)を復号する(文字セット不問)。
/// 終了直後の位置、文字セット名、復号済みバイト列を返す。
pub(crate) fn mime_word_any(bytes: &[u8], at: usize) -> Option<(usize, &[u8], Vec<u8>)> {
    let rest = bytes.get(at..)?.strip_prefix(b"=?")?;
    let charset_end = rest.iter().position(|&c| c == b'?')?;
    let charset = &rest[..charset_end];
    let enc = *rest.get(charset_end + 1)?;
    if rest.get(charset_end + 2) != Some(&b'?') {
        return None;
    }
    let text_start = charset_end + 3;
    let text_len = rest[text_start..].windows(2).position(|w| w == b"?=")?;
    let text = &rest[text_start..text_start + text_len];
    if text.iter().any(u8::is_ascii_whitespace) {
        return None;
    }
    let raw = match enc {
        b'B' | b'b' => decode_base64(std::str::from_utf8(text).ok()?).ok()?,
        b'Q' | b'q' => decode_q(text)?,
        _ => return None,
    };
    Some((at + 2 + text_start + text_len + 2, charset, raw))
}

/// `at` から始まる ISO-2022-JP の MIME エンコード語を復号する。
/// 終了直後の位置と復号済みバイト列を返す。
fn mime_word_at(bytes: &[u8], at: usize) -> Option<(usize, Vec<u8>)> {
    let (end, charset, raw) = mime_word_any(bytes, at)?;
    charset
        .eq_ignore_ascii_case(b"ISO-2022-JP")
        .then_some((end, raw))
}

/// 文字セット名 `charset` でバイト列 `raw` を文字列に変換する(ISO-2022-JP はメール用デコードと同じ規則)。
/// 未対応の名前またはデコード失敗時は None。
pub(crate) fn read_charset(charset: &[u8], raw: &[u8]) -> Option<String> {
    // 言語タグ(`UTF-8*ja`)は文字セット名から除外する
    let name = charset.split(|&c| c == b'*').next()?;
    if name.eq_ignore_ascii_case(b"ISO-2022-JP") {
        return Some(read_bytes(CharCode::Jis, raw));
    }
    let encoding = encoding_rs::Encoding::for_label(name)?;
    // 置換なしデコード(不正な並びがあれば語を変更しない)
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut out = vec![0u16; decoder.max_utf16_buffer_length(raw.len())?];
    let (result, read, written) = decoder.decode_to_utf16_without_replacement(raw, &mut out, true);
    if result != encoding_rs::DecoderResult::InputEmpty || read != raw.len() {
        return None;
    }
    String::from_utf16(&out[..written]).ok()
}

/// ISO-2022-JP としてデコードし、MIME エンコード語を復号する。エンコード語間の空白のみの部分は破棄する。
fn read_mail(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut plain_start = 0;
    let mut prev_word = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'='
            && let Some((end, raw)) = mime_word_at(bytes, i)
        {
            let plain = &bytes[plain_start..i];
            if !(prev_word && plain.iter().all(u8::is_ascii_whitespace)) {
                out.push_str(&read_bytes(CharCode::Jis, plain));
            }
            out.push_str(&read_bytes(CharCode::Jis, &raw));
            prev_word = true;
            i = end;
            plain_start = end;
            continue;
        }
        i += 1;
    }
    out.push_str(&read_bytes(CharCode::Jis, &bytes[plain_start..]));
    out
}

#[cfg(test)]
#[path = "../../../test/encoding/unit/convert/tests.rs"]
mod tests;
