//! 変更行マーク。文書を開いてから編集した論理行を、閉区間 (開始行, 終了行) の並びで管理する。
//!
//! 全行置換しても 1 範囲で済み、変更が無いときはメモリを確保しない。
//! 編集のたびに対象論理行(挿入行すべてと削除で連結した行)をマークし、
//! 他のマークは行の増減に合わせてずらす(置換リストは先頭から順に適用)。Undo / Redo も編集としてマークする。

use std::ops::Range;

use crate::bookmarks::LineWalker;
use crate::buffer::TextBuffer;
use crate::eol;

/// 昇順で重ならない(隣り合うものは 1 つにまとめた)論理行の範囲の並び
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModifiedLines {
    ranges: Vec<(usize, usize)>,
}

/// 昇順を保ったまま、重複・隣接する範囲をマージして追加する
fn push_range(out: &mut Vec<(usize, usize)>, r: (usize, usize)) {
    if r.0 > r.1 {
        return;
    }
    if let Some(last) = out.last_mut()
        && r.0 <= last.1.saturating_add(1)
    {
        last.1 = last.1.max(r.1);
        return;
    }
    out.push(r);
}

fn shifted(r: (usize, usize), shift: isize) -> (usize, usize) {
    (
        r.0.saturating_add_signed(shift),
        r.1.saturating_add_signed(shift),
    )
}

impl ModifiedLines {
    pub fn new() -> Self {
        Self::default()
    }

    /// 範囲の並び(昇順、両端を含む)
    pub fn as_slice(&self) -> &[(usize, usize)] {
        &self.ranges
    }

    /// `line` より後ろにある、最初のブロックの頭の行
    pub fn head_after(&self, line: usize) -> Option<usize> {
        let i = self.ranges.partition_point(|r| r.0 <= line);
        self.ranges.get(i).map(|r| r.0)
    }

    /// `line` より前にある、最後のブロックの頭の行
    pub fn head_before(&self, line: usize) -> Option<usize> {
        let i = self.ranges.partition_point(|r| r.0 < line);
        i.checked_sub(1).map(|i| self.ranges[i].0)
    }

    /// 本文の全行(`lines` 行)を 1 範囲としてマークする(変更行が特定できない一括置換の後など)
    pub fn mark_all(&mut self, lines: usize) {
        self.ranges.clear();
        if lines > 0 {
            self.ranges.push((0, lines - 1));
        }
    }

    /// 置換の並び(`buf` での範囲 → 入れる文字列。位置の順で、重ならない)を前から順に当てる。
    /// `buf` は書き換える前の本文
    pub fn apply_pieces<'a>(
        &mut self,
        buf: &TextBuffer,
        pieces: impl IntoIterator<Item = (Range<usize>, &'a str)>,
    ) {
        let mut old = std::mem::take(&mut self.ranges);
        let mut out: Vec<(usize, usize)> = Vec::with_capacity(old.len() + 1);
        let mut walker = LineWalker::new(buf);
        let mut next = 0;
        let mut shift: isize = 0;
        for (range, text) in pieces {
            if range.is_empty() && text.is_empty() {
                continue;
            }
            let (first, _) = walker.line(range.start);
            let (last, _) = walker.line(range.end);
            let k = eol::tally_with(text.as_bytes(), buf.eol_mode()).total();
            // 編集対象より前のマークは、直前までの行シフト量だけずらして出力する
            while let Some(&r) = old.get(next) {
                if r.1 < first {
                    push_range(&mut out, shifted(r, shift));
                    next += 1;
                } else {
                    if r.0 < first {
                        push_range(&mut out, shifted((r.0, first - 1), shift));
                    }
                    break;
                }
            }
            // 編集対象内のマークは挿入行のマークに置き換わる。対象範囲より後ろへ続く部分は残す
            while let Some(&r) = old.get(next) {
                if r.0 > last {
                    break;
                }
                if r.1 > last {
                    old[next].0 = last + 1;
                    break;
                }
                next += 1;
            }
            let at = first.saturating_add_signed(shift);
            push_range(&mut out, (at, at + k));
            shift += k as isize - (last - first) as isize;
        }
        for &r in &old[next..] {
            push_range(&mut out, shifted(r, shift));
        }
        self.ranges = out;
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/modlines/tests.rs"]
mod tests;
