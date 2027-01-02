//! フィールド値のデコード(抽出)と本文書き戻し用エンコード。

use std::borrow::Cow;

use memchr::memchr;
use reppuu_core::TextBuffer;

use crate::format::Format;
use crate::reader::{Field, Record};

/// フィールド本文の断片 `raw`(囲み文字込み。先頭から読んだ部分だけでも可)から値を取り出す。
/// `quoted` はフィールドが引用符で始まっているか
pub fn raw_field_value(raw: &str, quoted: bool, format: Format) -> Cow<'_, str> {
    let field = Field {
        range: 0..raw.len(),
        quoted,
    };
    field_value(raw, &field, format)
}

/// 本文 `buf` のフィールド `field`(絶対バイト範囲)の値を全体読み出して返す
pub fn buffer_field_value(buf: &TextBuffer, field: &Field, format: Format) -> String {
    let raw = buf.slice(field.range.clone());
    raw_field_value(&raw, field.quoted, format).into_owned()
}

/// レコード `record` の列 `column` の値。フィールド欠損時は None。値全体を読み出す
pub fn record_column_value(
    buf: &TextBuffer,
    format: Format,
    record: &Record,
    column: usize,
) -> Option<String> {
    let field = record.fields.get(column)?;
    let raw = buf.slice(field.range.clone());
    if field.quoted && format.quote.byte().is_some() {
        Some(raw_field_value(&raw, true, format).into_owned())
    } else {
        Some(raw)
    }
}

/// フィールド値をデコードする。囲み文字を外し、連続する囲み文字を 1 つに戻す。
/// 閉じ囲み文字の後ろの文字はそのまま連結する。`text` はフィールド範囲を含む本文
pub fn field_value<'a>(text: &'a str, field: &Field, format: Format) -> Cow<'a, str> {
    let raw = &text[field.range.clone()];
    let Some(q) = format.quote.byte().filter(|_| field.quoted) else {
        return Cow::Borrowed(raw);
    };
    let b = raw.as_bytes();
    let mut out = String::new();
    // 開始囲み文字の直後から内容を収集する
    let mut at = 1;
    loop {
        match memchr(q, &b[at..]) {
            None => {
                out.push_str(&raw[at..]);
                return Cow::Owned(out);
            }
            Some(k) => {
                let hit = at + k;
                out.push_str(&raw[at..hit]);
                if b.get(hit + 1) == Some(&q) {
                    out.push(q as char);
                    at = hit + 2;
                } else {
                    // 引用終了。残りは値の続きとして連結する
                    out.push_str(&raw[hit + 1..]);
                    return Cow::Owned(out);
                }
            }
        }
    }
}

/// 値 `value` を本文用のフィールド文字列にエンコードする。区切り文字・囲み文字・改行を含む場合は囲み、囲み文字を二重化する。
/// `was_quoted`(元フィールドが引用符付き)が true なら不要でも囲む。囲みなしモードでは常にそのまま返す
pub fn encode_field(value: &str, format: Format, was_quoted: bool) -> String {
    let Some(q) = format.quote.byte() else {
        return value.to_string();
    };
    let delim = format.delimiter.byte();
    let needs = was_quoted
        || value
            .bytes()
            .any(|c| c == q || c == delim || c == b'\n' || c == b'\r');
    if !needs {
        return value.to_string();
    }
    let q = q as char;
    let mut out = String::with_capacity(value.len() + 2);
    out.push(q);
    for c in value.chars() {
        if c == q {
            out.push(q);
        }
        out.push(c);
    }
    out.push(q);
    out
}
