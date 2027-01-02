//! タグジャンプで「上へ遡って最も近い `■`・`◎` の行」を探すための補助モジュール。
//!
//! - `TagMarks`: 結果文書へ追記する際、`■`・`◎` で始まる行番号を記録しておく。100 万行の結果でも、
//!   タグジャンプ 1 回あたり二分探索で特定できる
//! - `BufferContext`: `TagContext` を本文から構築する。記録済みの行があればそれを使い、無ければ（保存済み結果を開き直した場合など）
//!   上へ一定行数（`TAG_SCAN_LINES_MAX`）まで遡って探索する（ブロック単位で読むため 1 行ずつより高速）

use reppuu_core::{EolMode, TextBuffer, find_eol_with};

use super::output::{FILE_MARK, FOLDER_MARK};
use super::tagjump::{TAG_LINE_MAX_CHARS, TagContext};

/// 行番号を記録していない文書で、上へ遡る行数の上限
pub const TAG_SCAN_LINES_MAX: usize = 20_000;
/// 遡り検索で一度に読み込む行数
const SCAN_BLOCK_LINES: usize = 512;
/// 見出し行を読む長さ（バイト）。1 文字あたり最大 4 バイト
const HEADER_READ_BYTES: usize = TAG_LINE_MAX_CHARS * 4;
/// 行頭の記号を判定するために読む長さ（バイト。記号は 3 バイト）
const MARK_PREFIX_BYTES: usize = 8;

/// `■`・`◎` で始まる行番号（昇順、0 始まり）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagMarks {
    files: Vec<usize>,
    folders: Vec<usize>,
}

impl TagMarks {
    /// 本文末尾へ追記するブロック `text` を走査する。`text` は行頭から始まり（直前のブロックは行末で終わる）、
    /// `first_line` はその先頭行番号（0 始まり）。
    /// 改行判定モードは `mode`（結果文書の指定。`Unicode` なら NEL・LS・PS も改行として扱う）
    pub fn scan_chunk_with(&mut self, first_line: usize, text: &str, mode: EolMode) {
        let b = text.as_bytes();
        let (file, folder) = (mark_bytes(FILE_MARK), mark_bytes(FOLDER_MARK));
        let (mut line, mut start) = (first_line, 0usize);
        while start < b.len() {
            if b[start..].starts_with(&file) {
                self.files.push(line);
            } else if b[start..].starts_with(&folder) {
                self.folders.push(line);
            }
            // 次の行頭へ進める（改行のバイト長分。CRLF は 1 つの改行として扱う）
            let Some((i, n)) = find_eol_with(&b[start..], mode) else {
                break;
            };
            start += i + n;
            line += 1;
        }
    }

    /// `line` より上で最も近い `■` の行番号（無ければ `None`）
    pub fn file_before(&self, line: usize) -> Option<usize> {
        before(&self.files, line)
    }

    /// `line` より上で最も近い `◎` の行番号（無ければ `None`）
    pub fn folder_before(&self, line: usize) -> Option<usize> {
        before(&self.folders, line)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.folders.is_empty()
    }
}

fn mark_bytes(mark: char) -> Vec<u8> {
    let mut buf = [0u8; 4];
    mark.encode_utf8(&mut buf).as_bytes().to_vec()
}

fn before(list: &[usize], line: usize) -> Option<usize> {
    let i = list.partition_point(|&l| l < line);
    i.checked_sub(1).map(|i| list[i])
}

/// 本文の `line` 行目（キャレットのある行）から上を参照する `TagContext`
pub struct BufferContext<'a> {
    buf: &'a TextBuffer,
    line: usize,
    /// 記録済みの行番号（文書全体を対象に記録したもの）。無ければ遡って探索する
    marks: Option<&'a TagMarks>,
}

impl<'a> BufferContext<'a> {
    pub fn new(buf: &'a TextBuffer, line: usize, marks: Option<&'a TagMarks>) -> Self {
        BufferContext { buf, line, marks }
    }

    fn find(&mut self, mark: char) -> Option<String> {
        if let Some(marks) = self.marks {
            let found = if mark == FILE_MARK {
                marks.file_before(self.line)
            } else {
                marks.folder_before(self.line)
            };
            // 記録済みデータは文書全体を対象としているため、見つからなければ上には存在しない。
            // 該当行が書き換わって記号と合わなくなっている場合のみ遡って再探索する
            let l = found?;
            let text = self.buf.line_text(l, HEADER_READ_BYTES);
            if text.starts_with(mark) {
                return Some(text);
            }
        }
        self.scan(mark)
    }

    /// 上へ `TAG_SCAN_LINES_MAX` 行まで遡り、`mark` で始まる最初の行を探す
    fn scan(&self, mark: char) -> Option<String> {
        let (mut end, mut scanned) = (self.line.min(self.buf.len_lines()), 0usize);
        while end > 0 && scanned < TAG_SCAN_LINES_MAX {
            let n = SCAN_BLOCK_LINES.min(end).min(TAG_SCAN_LINES_MAX - scanned);
            let start = end - n;
            let lines = self.buf.lines_from(start, n, MARK_PREFIX_BYTES);
            if let Some(hit) = lines.iter().rev().find(|l| l.text.starts_with(mark)) {
                return Some(self.buf.line_text(hit.number, HEADER_READ_BYTES));
            }
            end = start;
            scanned += n;
        }
        None
    }
}

impl TagContext for BufferContext<'_> {
    fn file_header(&mut self) -> Option<String> {
        self.find(FILE_MARK)
    }

    fn folder_header(&mut self) -> Option<String> {
        self.find(FOLDER_MARK)
    }
}

#[cfg(test)]
#[path = "../../../../test/search/unit/grep/tagbuf/tests.rs"]
mod tests;
