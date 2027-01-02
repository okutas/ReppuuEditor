//! タグファイルの文字コード判定と、バイト列から文字列へのデコード。
//!
//! 名前・拡張フィールドを読む文字コードは、先頭 `TAG_ENCODING_PROBE_BYTES` 内のメタデータ行で決定し、無ければ自動判定する。
//! ファイル欄（パス）は、有効な UTF-8 なら UTF-8、そうでなければ渡された関数（ANSI コードページ）でデコードする。

use std::borrow::Cow;

use reppuu_encoding::{CharCode, Decoder, base_char, detect_with_default};

use super::{LINE_FEED, TAB, TAG_ENCODING_PROBE_BYTES};

/// 文字コード宣言のメタデータ行キー
const KEY_FILE_ENCODING: &[u8] = b"!_TAG_FILE_ENCODING";
/// UTF-8 の BOM
pub(crate) const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
/// JIS エスケープシーケンスの印（ASCII 範囲に現れるためそのまま扱えない）
const ESCAPE: u8 = 0x1B;

/// 文字コード宣言で使用される別名と対応する文字コード
const NAME_ALIASES: [(&[&str], CharCode); 4] = [
    (
        &[
            "shift_jis",
            "shift-jis",
            "sjis",
            "x-sjis",
            "cp932",
            "ms932",
            "windows-31j",
        ],
        CharCode::Sjis,
    ),
    (&["utf-8", "utf8"], CharCode::Utf8),
    (&["euc-jp", "eucjp"], CharCode::EucJp),
    (&["iso-8859-1", "latin1"], CharCode::Latin1),
];

/// ANSI コードページのバイト列を文字列にデコードする関数
pub type AnsiDecoder<'a> = &'a dyn Fn(&[u8]) -> String;

/// 先頭 `head`（`TAG_ENCODING_PROBE_BYTES` まで）から、名前・拡張フィールドの文字コードを決定する。
/// `complete` はファイル全体が `head` に収まっているか（収まっていなければ最終行は途中で切れている）。
/// メタデータ行の文字コード名を別名テーブルまたは `CharCode::from_name` で解決できればその文字コード、
/// 無ければ自動判定し、判別できない場合は `default` を返す
pub(crate) fn decide_code(head: &[u8], complete: bool, default: CharCode) -> CharCode {
    let head = &head[..head.len().min(TAG_ENCODING_PROBE_BYTES)];
    let body = head.strip_prefix(UTF8_BOM).unwrap_or(head);
    let mut lines = body.split(|&b| b == LINE_FEED).peekable();
    while let Some(line) = lines.next() {
        // 最終行は改行まで読めていなければ途中で切れている
        if lines.peek().is_none() && !complete {
            break;
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(rest) = line.strip_prefix(KEY_FILE_ENCODING) else {
            continue;
        };
        let Some(value) = rest.strip_prefix(&[TAB]) else {
            continue;
        };
        let value = value.split(|&b| b == TAB).next().unwrap_or(value);
        let name = String::from_utf8_lossy(value);
        // 解決できない名前が宣言されていた場合は、宣言無しとみなして自動判定に委ねる
        return code_by_name(name.trim())
            .unwrap_or_else(|| detect_with_default(head, default).code);
    }
    detect_with_default(head, default).code
}

/// メタデータ行の文字コード名を解決する。別名テーブル（大小無視）を先に調べ、無ければ `CharCode::from_name` を参照する
fn code_by_name(name: &str) -> Option<CharCode> {
    NAME_ALIASES
        .iter()
        .find(|(aliases, _)| aliases.iter().any(|a| a.eq_ignore_ascii_case(name)))
        .map(|&(_, code)| code)
        .or_else(|| CharCode::from_name(name))
}

/// 先頭 1 バイトずつがそのまま ASCII として読める文字コードか
fn is_ascii_compatible(code: CharCode) -> bool {
    !matches!(code, CharCode::Utf16Le | CharCode::Utf16Be | CharCode::Utf7)
}

/// `bytes` を `code` でデコードする。ASCII のみならコピーせず借用する
pub(crate) fn decode_text(bytes: &[u8], code: CharCode) -> Cow<'_, str> {
    if is_ascii_compatible(code)
        && bytes.iter().all(|&b| b < 0x80 && b != ESCAPE)
        && let Ok(s) = std::str::from_utf8(bytes)
    {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(bytes.len());
    Decoder::new(code).decode(bytes, true, &mut out);
    Cow::Owned(out)
}

/// パスのバイト列をデコードする。有効な UTF-8 なら UTF-8、そうでなければ `ansi` でデコードする
pub(crate) fn decode_path(bytes: &[u8], ansi: AnsiDecoder<'_>) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => ansi(bytes),
    }
}

/// 照合用に、ラウンドトリップしない SJIS の符号を表す文字を本来の文字へ読み替える（ASCII のみならコピーしない）
pub(crate) fn fold_special(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        return Cow::Borrowed(s);
    }
    let mapped: String = s.chars().map(base_char).collect();
    if mapped == s {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(mapped)
    }
}
