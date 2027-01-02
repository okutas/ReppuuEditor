//! 本文セル範囲とタブ区切り文字列(表計算ソフトとのクリップボード連携)の相互変換。
//!
//! 形式はタブ区切り・行末 CRLF(最終行にも付与)。タブ・改行・`"` を含む値は `"` で囲み、
//! 内部の `"` は二重化する。文書の CSV フォーマットにかかわらず常にこの固定形式を用いる。

use std::ops::Range;

use reppuu_core::TextBuffer;

use crate::format::{Delimiter, Format, Quote};
use crate::reader::records;
use crate::span::BufRecords;
use crate::value::{buffer_field_value, encode_field, field_value};

/// タブ区切り文字列のフォーマット
const TAB_FORMAT: Format = Format {
    delimiter: Delimiter::Tab,
    quote: Quote::Double,
};
/// タブ区切り文字列の改行コード
const TAB_TEXT_EOL: &str = "\r\n";

/// 本文のセル範囲をタブ区切り文字列に変換する(コピー用)。`first_start` は先頭行のレコード開始位置
/// (None や本文末尾の場合は、それ以降すべて空レコード扱い)。`rows` 行分の列 `cols` を並べる。
/// フィールド欠損セルおよび存在しない行は空とする
pub fn range_tab_text(
    buf: &TextBuffer,
    format: Format,
    first_start: Option<usize>,
    rows: usize,
    cols: Range<usize>,
) -> String {
    let tab = TAB_FORMAT.delimiter.byte() as char;
    let mut records = first_start.map(|s| BufRecords::new(buf, format, s));
    let mut out = String::new();
    for _ in 0..rows {
        let rec = records.as_mut().and_then(Iterator::next);
        for (i, col) in cols.clone().enumerate() {
            if i > 0 {
                out.push(tab);
            }
            if let Some(f) = rec.as_ref().and_then(|r| r.fields.get(col)) {
                let value = buffer_field_value(buf, f, format);
                out.push_str(&encode_field(&value, TAB_FORMAT, false));
            }
        }
        out.push_str(TAB_TEXT_EOL);
    }
    out
}

/// タブ区切り文字列を二次元の値テーブルへ変換する。末尾改行は空行を増やさない。空文字列は 0 行
pub fn parse_tab_text(text: &str) -> Vec<Vec<String>> {
    records(text, TAB_FORMAT)
        .map(|r| {
            r.fields
                .iter()
                .map(|f| field_value(text, f, TAB_FORMAT).into_owned())
                .collect()
        })
        .collect()
}
