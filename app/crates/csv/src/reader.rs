//! レコードとフィールドの解析ルール。
//!
//! 本文(UTF-8)をバイト単位で走査する。区切り文字・囲み文字・改行はすべて ASCII のため、多バイト文字の途中と誤認しない。
//! - フィールド先頭が囲み文字なら引用符付きフィールド。囲み内の区切り文字・改行は値の一部であり、
//!   連続した囲み文字は 1 つの囲み文字として扱う
//! - 閉じ囲み文字の後ろから区切り文字・改行までの文字は、同じフィールドの内容として継続する
//! - 非引用符フィールドの途中にある囲み文字は通常の文字として扱う
//! - 囲み外の改行(CR・LF・CRLF)でレコードを終える。囲みが閉じないまま本文末尾に達した場合はそこまでを最終フィールドとする

use std::ops::Range;

use crate::format::Format;
use crate::scanner::{CsvScanner, CsvState, Sink};

/// フィールド 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// 本文内のバイト範囲。引用符付きフィールドは囲み文字も含む(置換時は囲み文字ごと差し替わる)
    pub range: Range<usize>,
    /// 引用符で囲まれたフィールドか
    pub quoted: bool,
}

/// レコード 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub fields: Vec<Field>,
    /// 次のレコード開始位置(改行の直後。末尾改行のない最終レコードは本文長)
    pub next: usize,
}

impl Record {
    /// レコード先頭位置(先頭フィールドの開始位置)
    pub fn start(&self) -> usize {
        self.fields.first().map_or(self.next, |f| f.range.start)
    }

    /// レコード内容の終端(改行手前。最終フィールドの終端)
    pub fn end(&self) -> usize {
        self.fields.last().map_or(self.next, |f| f.range.end)
    }
}

/// 走査中に通知されるフィールド終端位置から `Field` を収集する
pub(crate) struct Collect {
    /// 現在走査しているチャンクの本文オフセット(通知位置はここからの相対)
    pub base: usize,
    pub field_start: usize,
    pub fields: Vec<Field>,
    pub next: Option<usize>,
    /// 最終チャンクか。false の場合はチャンク末尾でフィールドを閉じない(次チャンクで閉じる)
    pub last: bool,
}

impl Collect {
    fn push(&mut self, end: usize, quoted: bool) {
        self.fields.push(Field {
            range: self.field_start..self.base + end,
            quoted,
        });
    }
}

impl Sink for Collect {
    fn field_end(&mut self, end: usize, quoted: bool) {
        self.push(end, quoted);
        // 区切り文字の直後が次フィールドの開始位置
        self.field_start = self.base + end + 1;
    }

    fn record_end(&mut self, next: usize) {
        self.next = Some(self.base + next);
    }

    fn text_end(&mut self, end: usize, quoted: bool) {
        if self.last {
            self.push(end, quoted);
        }
    }
}

/// `start` から始まるレコードを 1 件解析する。`start` はレコード開始位置であること。
/// 区切り表の走査と同じロジック(`CsvScanner::run`)を使用する
pub fn read_record(text: &str, start: usize, format: Format) -> Record {
    let start = start.min(text.len());
    let mut sink = Collect {
        base: start,
        field_start: start,
        fields: Vec::new(),
        next: None,
        last: true,
    };
    CsvScanner::new(format).run(
        &mut CsvState::default(),
        &text.as_bytes()[start..],
        false,
        1,
        &mut sink,
    );
    Record {
        fields: sink.fields,
        next: sink.next.unwrap_or(text.len()),
    }
}

/// 本文の全レコードを順に返すイテレータを生成する
pub fn records(text: &str, format: Format) -> Records<'_> {
    Records {
        text,
        pos: 0,
        format,
    }
}

pub struct Records<'a> {
    text: &'a str,
    pos: usize,
    format: Format,
}

impl Iterator for Records<'_> {
    type Item = Record;

    fn next(&mut self) -> Option<Record> {
        if self.pos >= self.text.len() {
            return None;
        }
        let r = read_record(self.text, self.pos, self.format);
        self.pos = r.next;
        Some(r)
    }
}
