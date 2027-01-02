//! 本文(チャンク列)からレコードを連続走査するイテレータと、レコード番号 ↔ バイト位置の索引。
//!
//! 本文を単一文字列にコピーせず、チャンク文字列を直接走査する(1MB のフィールドがあっても、
//! 範囲取得のために内容をコピーしない)。チャンクは CR と LF の間では分割されないため、
//! チャンク境界での改行の読み残しは不要。囲み文字なしモードでも同じ API で読める(レコード = 論理行)。

use reppuu_core::TextBuffer;
use reppuu_syntax::TextSource;

use crate::format::Format;
use crate::reader::{Collect, Record};
use crate::scanner::{CsvScanner, CsvState};
use crate::table::{CsvTable, RecordCount, record_count, record_of, record_start};

/// 本文が改行で終わっているか
pub(crate) fn ends_with_eol(buf: &TextBuffer) -> bool {
    matches!(
        buf.len_bytes().checked_sub(1).and_then(|p| buf.byte_at(p)),
        Some(b'\n' | b'\r')
    )
}

/// `pos` の直前にある改行のバイト長(CRLF は 2、無ければ 0)
pub(crate) fn eol_len_before(buf: &TextBuffer, pos: usize) -> usize {
    match pos.checked_sub(1).and_then(|p| buf.byte_at(p)) {
        Some(b'\n') => {
            if pos >= 2 && buf.byte_at(pos - 2) == Some(b'\r') {
                2
            } else {
                1
            }
        }
        Some(b'\r') => 1,
        _ => 0,
    }
}

/// 本文のレコードを開始位置から順に走査する。フィールド範囲は本文の絶対バイト位置で、
/// 引用符付きフィールドは囲み文字を含む。`Record::next` が次レコード開始位置(改行直後)
pub struct BufRecords<'a> {
    buf: &'a TextBuffer,
    scanner: CsvScanner,
    pos: usize,
}

impl<'a> BufRecords<'a> {
    /// `start` はレコード開始位置
    pub fn new(buf: &'a TextBuffer, format: Format, start: usize) -> Self {
        Self {
            buf,
            scanner: CsvScanner::new(format),
            pos: start,
        }
    }

    /// 次に走査するレコードの開始位置
    pub fn pos(&self) -> usize {
        self.pos
    }
}

impl Iterator for BufRecords<'_> {
    type Item = Record;

    fn next(&mut self) -> Option<Record> {
        let buf = self.buf;
        let len = buf.len_bytes();
        let start = self.pos;
        if start >= len {
            return None;
        }
        let mut st = CsvState::default();
        let mut quoted = false;
        let mut sink = Collect {
            base: start,
            field_start: start,
            fields: Vec::new(),
            next: None,
            last: false,
        };
        let (mut ci, mut from) = (buf.chunk_index_at(start), start);
        while let (Some(chunk_start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
            let end = chunk_start + text.len();
            let last = end >= len;
            sink.base = from;
            sink.last = last;
            self.scanner.run_with(
                &mut st,
                &text.as_bytes()[from - chunk_start..],
                false,
                1,
                &mut sink,
                &mut quoted,
            );
            if sink.next.is_some() || last {
                break;
            }
            (ci, from) = (ci + 1, end);
        }
        let next = sink.next.unwrap_or(len);
        self.pos = next;
        Some(Record {
            fields: sink.fields,
            next,
        })
    }
}

/// `record_start` から始まるレコード内で、位置 `pos` を含むフィールド番号を返す。
/// 区切り文字上は直前フィールド、改行手前・本文末尾は最終フィールド、
/// レコード範囲外はそれぞれ先頭・最終フィールドとする
pub fn column_at(buf: &TextBuffer, format: Format, record_start: usize, pos: usize) -> usize {
    let Some(rec) = BufRecords::new(buf, format, record_start).next() else {
        return 0;
    };
    // 次のフィールド開始位置が `pos` を超える最初のフィールドを返す
    let n = rec.fields.len();
    rec.fields
        .iter()
        .position(|f| pos <= f.range.end)
        .unwrap_or(n.saturating_sub(1))
}

/// `record_start` から始まるレコードの列 `column` のフィールド開始位置を返す。
/// フィールド不足時はレコード終端(改行手前)、レコードが存在しなければ `record_start`
pub fn field_start(buf: &TextBuffer, format: Format, record_start: usize, column: usize) -> usize {
    let Some(rec) = BufRecords::new(buf, format, record_start).next() else {
        return record_start;
    };
    rec.fields
        .get(column)
        .map_or_else(|| rec.end(), |f| f.range.start)
}

/// レコード番号(0 始まり) ↔ 本文バイト位置の索引。囲み内改行では番号は進まない
pub enum RecordIndex<'a> {
    /// レコード区切り表から検索する
    Table {
        table: &'a CsvTable,
        scanner: &'a CsvScanner,
        src: &'a dyn TextSource,
    },
    /// 囲み文字なしモード: レコード = 論理行として本文の行位置から検索する
    Lines(&'a TextBuffer),
}

impl RecordIndex<'_> {
    /// レコード数(未完了時は推定値とフラグ)
    pub fn count(&self) -> RecordCount {
        match self {
            RecordIndex::Table {
                table,
                scanner,
                src,
            } => record_count(table, scanner, *src),
            RecordIndex::Lines(buf) => {
                let lines = buf.len_lines();
                let value = if buf.len_bytes() == 0 {
                    0
                } else if ends_with_eol(buf) {
                    lines - 1
                } else {
                    lines
                };
                RecordCount {
                    value: value as u64,
                    exact: true,
                }
            }
        }
    }

    /// レコード `number` の開始位置。レコードが存在しないか未走査範囲にある場合は None
    pub fn start(&self, number: u64) -> Option<usize> {
        match self {
            RecordIndex::Table {
                table,
                scanner,
                src,
            } => record_start(table, scanner, *src, number),
            RecordIndex::Lines(buf) => {
                (number < self.count().value).then(|| buf.line_start(number as usize))
            }
        }
    }

    /// 位置 `pos`(レコード開始位置または文字境界)を含むレコード番号。距離上限超過時は None。
    /// 最終改行の直後はレコード数と同値(空行)を返す
    pub fn of(&self, pos: usize) -> Option<u64> {
        match self {
            RecordIndex::Table {
                table,
                scanner,
                src,
            } => record_of(table, scanner, *src, pos),
            RecordIndex::Lines(buf) => Some(buf.line_of(pos) as u64),
        }
    }
}
