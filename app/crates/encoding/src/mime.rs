//! メールヘッダー部の MIME エンコード語(`=?charset?B?…?=` / `=?charset?Q?…?=`)の復号。
//! ファイル読み込み時に先頭チャンクの文字列へ適用する。

use crate::convert::{mime_word_any, read_charset};

/// ヘッダーの最初の行が `名前:` の形か(名前は、空白・コロン・制御文字を含まない 1 文字以上)
fn starts_like_header(text: &str) -> bool {
    let line = text.lines().next().unwrap_or("");
    match line.split_once(':') {
        Some((name, _)) => {
            !name.is_empty() && name.chars().all(|c| !c.is_whitespace() && !c.is_control())
        }
        None => false,
    }
}

/// 最初の空行直前(ヘッダー部)のバイト長。空行がなければ None。
fn header_len(text: &str) -> Option<usize> {
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        if body.is_empty() && pos > 0 {
            return Some(pos);
        }
        pos += line.len();
    }
    None
}

/// 1 行内の MIME エンコード語を復号する。エンコード語間の空白のみの部分は破棄し、復号不可の語はそのまま残す。
fn decode_line(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let (mut plain_start, mut prev_word, mut i) = (0, false, 0);
    while i < bytes.len() {
        if bytes[i] == b'='
            && let Some((end, charset, raw)) = mime_word_any(bytes, i)
            && let Some(text) = read_charset(charset, &raw)
        {
            let plain = &line[plain_start..i];
            if !(prev_word && plain.chars().all(char::is_whitespace)) {
                out.push_str(plain);
            }
            out.push_str(&text);
            prev_word = true;
            i = end;
            plain_start = end;
            continue;
        }
        i += 1;
    }
    out.push_str(&line[plain_start..]);
    out
}

/// 先頭チャンク文字列 `text` のヘッダー部にある MIME エンコード語を復号する。
/// ヘッダー部は先頭行が `名前:` 形式の場合に限り、最初の空行の手前までを対象とする。
/// 折り返し行も各行内で復号して行構造を保つ。空行なし・ヘッダー形式外・復号対象なしの場合は None。
pub fn decode_mime_header_block(text: &str) -> Option<String> {
    if !starts_like_header(text) {
        return None;
    }
    let len = header_len(text)?;
    let (head, rest) = text.split_at(len);
    let mut out = String::with_capacity(text.len());
    for line in head.split_inclusive('\n') {
        out.push_str(&decode_line(line));
    }
    out.push_str(rest);
    (out != text).then_some(out)
}

#[cfg(test)]
#[path = "../../../test/encoding/unit/mime/tests.rs"]
mod tests;
