//! 段落の単位の移動。段落の区切りは、改行・半角空白・全角空白・タブだけの行(空の行)。
//!
//! 行の表(`TextBuffer::line_start`・`line_end`)で行を探し、各行は頭の数文字だけ見る
//! (空の行でないと分かった所で止める)ので、全体の文字を読まない。行を歩くときは、1 行を 1 回だけ調べる。

use crate::buffer::TextBuffer;
use crate::textops::is_blank;

/// 最初に読むバイト数。空白だけで終わらないときは広げる
const PROBE_BYTES: usize = 64;
/// 空の行かを調べるために、まとめて読む行数(最初の回、増やす倍率、上限)
const FIRST_READ_LINES: usize = 32;
const BATCH_GROWTH: usize = 4;
const READ_LINES: usize = 1024;

/// 行 `line` が空の行(空白とタブだけ)か
fn is_blank_line(buf: &TextBuffer, line: usize) -> bool {
    let mut cap = PROBE_BYTES;
    loop {
        let text = buf.line_text(line, cap);
        if text.chars().any(|c| !is_blank(c)) {
            return false;
        }
        // 行の終わりまで読めた(切れた文字の分の余裕を見る)
        if text.len() + 4 <= cap {
            return true;
        }
        cap *= 8;
    }
}

/// 行頭が `start` の、区間に分けた長い行が、空白だけの行か。区間ごとに読み、空白でない文字が見つかったらそこで止める
fn long_line_is_blank(buf: &TextBuffer, start: usize) -> bool {
    buf.long_line(start)
        .is_some_and(|ll| (0..ll.seg_count()).all(|i| ll.seg_text(buf, i).chars().all(is_blank)))
}

/// 空の行かの判定を、行をまとめて続けて読んで行う。1 行ずつ `line_start` で引くと、行数 × チャンクの中の行数の時間がかかる
/// (空の行ばかりのチャンクでは 1 行数十 µs)。判定は `is_blank_line` と同じ
struct Blanks<'a> {
    buf: &'a TextBuffer,
    /// 読んである最初の行
    from: usize,
    flags: Vec<bool>,
    /// 次に読む行数
    batch: usize,
}

impl<'a> Blanks<'a> {
    fn new(buf: &'a TextBuffer) -> Self {
        Self {
            buf,
            from: 0,
            flags: Vec::new(),
            batch: FIRST_READ_LINES,
        }
    }

    /// 行 `line` が空行か。キャッシュ範囲外なら、`forward` の向きに応じてバッファを再読み込みする
    fn is_blank(&mut self, line: usize, forward: bool) -> bool {
        if line < self.from || line >= self.from + self.flags.len() {
            let total = self.buf.len_lines();
            // 近くで止まることが多いので、最初は少なく読み、続くなら増やす
            let batch = self.batch;
            self.batch = (batch * BATCH_GROWTH).min(READ_LINES);
            self.from = if forward {
                line
            } else {
                (line + 1).saturating_sub(batch)
            };
            let count = batch.min(total.saturating_sub(self.from));
            let buf = self.buf;
            self.flags = buf
                .lines_from(self.from, count, PROBE_BYTES)
                .iter()
                .map(|l| {
                    if l.long {
                        // 区間に分けた長い行は、内容を読んでいない(`text` が空)。区間ごとに(文字の境目で)読んで調べる
                        long_line_is_blank(buf, l.start)
                    } else if l.text.chars().any(|c| !is_blank(c)) {
                        false
                    } else if l.text.len() + 4 <= PROBE_BYTES {
                        true
                    } else {
                        // 頭の 64 バイトが空白だけで、続きがある行。読む量を広げて調べる
                        is_blank_line(buf, l.number)
                    }
                })
                .collect();
        }
        self.flags[line - self.from]
    }
}

/// 行 `l` と次の行 `l + 1` の境目にある止まる位置(昇順)。`above`・`below` は、それぞれの行が空の行か。
/// `both_ends` なら、空行の並びの手前にある行の終わりと、並びの後ろにある最初の行の頭にも止まる
fn stops_between(
    buf: &TextBuffer,
    l: usize,
    (above, below): (bool, bool),
    both_ends: bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    match (above, below) {
        (false, true) => {
            if both_ends {
                out.push(buf.line_end(l));
            }
            out.push(buf.line_start(l + 1));
        }
        (true, false) if both_ends => out.push(buf.line_start(l + 1)),
        _ => {}
    }
}

/// 次の段落への移動先。`caret` より後ろで最初の止まる位置。無ければ本文の終わり
pub fn next_paragraph(buf: &TextBuffer, caret: usize, both_ends: bool) -> usize {
    let last = buf.len_lines() - 1;
    let first = buf.line_of(caret);
    if first >= last {
        return buf.len_bytes();
    }
    let mut stops = Vec::with_capacity(2);
    let mut blanks = Blanks::new(buf);
    let mut above = blanks.is_blank(first, true);
    for l in first..last {
        let below = blanks.is_blank(l + 1, true);
        stops_between(buf, l, (above, below), both_ends, &mut stops);
        if let Some(&p) = stops.iter().find(|&&p| p > caret) {
            return p;
        }
        above = below;
    }
    buf.len_bytes()
}

/// 前の段落への移動先。`caret` より前で最後の止まる位置。無ければ本文の先頭
pub fn prev_paragraph(buf: &TextBuffer, caret: usize, both_ends: bool) -> usize {
    let line = buf.line_of(caret).min(buf.len_lines() - 1);
    if line == 0 {
        return 0;
    }
    let mut stops = Vec::with_capacity(2);
    // 境目 (l, l + 1) を l = line - 1 から前へ。下の行の状態は前の回の「上の行」を引き継ぐ
    let mut blanks = Blanks::new(buf);
    let mut below = blanks.is_blank(line, false);
    for l in (0..line).rev() {
        let above = blanks.is_blank(l, false);
        stops_between(buf, l, (above, below), both_ends, &mut stops);
        if let Some(&p) = stops.iter().rev().find(|&&p| p < caret) {
            return p;
        }
        below = above;
    }
    0
}

#[cfg(test)]
#[path = "../../../test/core/unit/para/tests.rs"]
mod tests;
