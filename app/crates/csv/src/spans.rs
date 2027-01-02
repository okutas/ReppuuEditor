//! 列ごとの色分け用に、1 行(または長い行の表示ウィンドウ)内のフィールド範囲を抽出する。
//!
//! 解析はレコード区切り表の走査と同じ(`CsvScanner::run`)。行頭の状態は区切り表(`table.rs`)から取得する。

use std::ops::Range;

use crate::format::Format;
use crate::scanner::{CsvScanner, CsvState, Sink};

/// フィールド 1 つの本文範囲(囲み文字を含み、区切り文字を含まない)と列番号(0 始まり)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSpan {
    pub range: Range<usize>,
    pub col: u32,
}

struct Spans {
    col: u32,
    from: usize,
    out: Vec<ColumnSpan>,
}

impl Spans {
    fn push(&mut self, end: usize) {
        if end > self.from {
            self.out.push(ColumnSpan {
                range: self.from..end,
                col: self.col,
            });
        }
    }
}

impl Sink for Spans {
    fn field_end(&mut self, end: usize, _quoted: bool) {
        self.push(end);
        self.from = end + 1;
        self.col = self.col.saturating_add(1);
    }

    fn record_end(&mut self, next: usize) {
        self.from = next;
        self.col = 0;
    }

    fn text_end(&mut self, end: usize, _quoted: bool) {
        self.push(end);
    }
}

/// `text`(改行を含まない 1 行、または長い行の表示ウィンドウ)を状態 `start` から解析し、
/// フィールド範囲一覧と終了時の状態を返す。空フィールドは含めない
pub fn column_spans(format: Format, start: CsvState, text: &str) -> (Vec<ColumnSpan>, CsvState) {
    let mut st = start;
    st.records = 0;
    let mut sink = Spans {
        col: st.col,
        from: 0,
        out: Vec::new(),
    };
    CsvScanner::new(format).run(&mut st, text.as_bytes(), false, u32::MAX, &mut sink);
    (sink.out, st)
}
