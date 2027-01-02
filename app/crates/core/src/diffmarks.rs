//! 差分マーク。比較結果のハンクを論理行マーク(＋・！・－・↑・↓)の範囲リストで保持する。
//!
//! 同じマークが連続する行は 1 つの範囲にまとめ、マークが無いときはメモリを確保しない。
//! 編集のたびに行マークとして追従更新する: ブックマークと同じ `LineMove` 規則を範囲内の各行へ適用する
//! (行途中の編集では残る、行頭への挿入では下へずれる、削除行のマークは消える、後続行はずれる)。
//! 範囲内に行を挿入すると範囲は 2 つに分かれ、挿入行にはマークが付かない。

use std::ops::Range;

use crate::bookmarks::{LineMove, PieceMoves};
use crate::buffer::TextBuffer;
use crate::diff::DiffResult;

/// 行番号の左に出す印の字
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkGlyph {
    /// ＋(編集中にだけある行)
    Plus,
    /// ！(変更)
    Bang,
    /// －(編集中にだけある行。編集中を旧ファイルとしたとき)
    Minus,
    /// ↑(その行と前の行の間に、相手にだけある行がある)
    Up,
    /// ↓(その行の次に、相手にだけある行がある。最後の行より後)
    Down,
}

/// 印の色(テーマの色の 3 つ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkColor {
    Add,
    Change,
    Delete,
}

/// 印 1 つ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffMark {
    pub glyph: MarkGlyph,
    pub color: MarkColor,
}

impl DiffMark {
    /// 行ではなく、行と行の間の場所を表す印(↑・↓)か
    pub fn is_gap(&self) -> bool {
        matches!(self.glyph, MarkGlyph::Up | MarkGlyph::Down)
    }
}

/// 同じ印の続く論理行の範囲(両端を含む)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffRange {
    pub first: usize,
    pub last: usize,
    pub mark: DiffMark,
}

/// 昇順で重ならない印の範囲の並び
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffMarks {
    ranges: Vec<DiffRange>,
}

/// 昇順を保ち、既存の行を飛ばし、同一マークで隣接する範囲は統合して追加する
fn push_range(out: &mut Vec<DiffRange>, first: usize, last: usize, mark: DiffMark) {
    let first = match out.last() {
        Some(prev) if first <= prev.last => prev.last.saturating_add(1),
        _ => first,
    };
    if first > last {
        return;
    }
    if let Some(prev) = out.last_mut()
        && prev.mark == mark
        && prev.last + 1 == first
    {
        prev.last = last;
        return;
    }
    out.push(DiffRange { first, last, mark });
}

impl DiffMarks {
    pub fn new() -> Self {
        Self::default()
    }

    /// 差分結果からマークを生成する。`edit_is_new` は編集中のファイルを新ファイルとして扱うか
    /// (偽なら旧ファイル。見る向きを入れ替える)。
    ///
    /// - 編集中にだけある行: 新ファイルは ＋(追加の色)、旧ファイルは －(削除の色)
    /// - 相手にだけある行の場所: 次の行に ↑、最後の行より後なら最後の行(空のファイルなら 1 行目)に ↓。
    ///   色は、新ファイルは削除、旧ファイルは追加
    /// - 変更: その行に ！(変更の色)
    ///
    /// 1 つの行に ↑・↓ と ほかの印が重なるときは、＋・！・－ を残す
    pub fn from_result(result: &DiffResult, edit_is_new: bool) -> Self {
        let (only_edit, only_other) = if edit_is_new {
            (
                DiffMark {
                    glyph: MarkGlyph::Plus,
                    color: MarkColor::Add,
                },
                MarkColor::Delete,
            )
        } else {
            (
                DiffMark {
                    glyph: MarkGlyph::Minus,
                    color: MarkColor::Delete,
                },
                MarkColor::Add,
            )
        };
        let change = DiffMark {
            glyph: MarkGlyph::Bang,
            color: MarkColor::Change,
        };
        let mut out: Vec<DiffRange> = Vec::new();
        for h in &result.hunks {
            if !h.edit.is_empty() {
                let mark = if h.other.is_empty() {
                    only_edit
                } else {
                    change
                };
                // 行の印は、同じ行にある ↑・↓ より先にする
                if let Some(prev) = out.last()
                    && prev.mark.is_gap()
                    && prev.last >= h.edit.start
                {
                    out.pop();
                }
                push_range(&mut out, h.edit.start, h.edit.end - 1, mark);
            } else {
                let (line, glyph) = if h.edit.start < result.edit_lines {
                    (h.edit.start, MarkGlyph::Up)
                } else {
                    (result.edit_lines.saturating_sub(1), MarkGlyph::Down)
                };
                // すでに印のある行には付けない
                if out.last().is_some_and(|prev| prev.last >= line) {
                    continue;
                }
                let mark = DiffMark {
                    glyph,
                    color: only_other,
                };
                push_range(&mut out, line, line, mark);
            }
        }
        Self { ranges: out }
    }

    /// 範囲の並び(昇順、両端を含む)
    pub fn as_slice(&self) -> &[DiffRange] {
        &self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn clear(&mut self) {
        self.ranges = Vec::new();
    }

    /// マーク行の連続ブロックのうち、`line` より後ろにある最初のブロックの先頭行
    pub fn head_after(&self, line: usize) -> Option<usize> {
        let i = self.ranges.partition_point(|r| r.first <= line);
        // 前の範囲と続いている範囲は、前から続く塊の途中(その頭は `line` 以前)
        (i..self.ranges.len())
            .find(|&j| j == 0 || self.ranges[j - 1].last + 1 != self.ranges[j].first)
            .map(|j| self.ranges[j].first)
    }

    /// マーク行の連続ブロックのうち、`line` より前にある最後のブロックの先頭行
    pub fn head_before(&self, line: usize) -> Option<usize> {
        let i = self.ranges.partition_point(|r| r.first < line);
        let mut j = i.checked_sub(1)?;
        while j > 0 && self.ranges[j - 1].last + 1 == self.ranges[j].first {
            j -= 1;
        }
        Some(self.ranges[j].first)
    }

    /// 行数が `lines` になった際、末尾行以降のマークを破棄する
    pub fn truncate_lines(&mut self, lines: usize) {
        let keep = self.ranges.partition_point(|r| r.first < lines);
        self.ranges.truncate(keep);
        if let Some(last) = self.ranges.last_mut() {
            last.last = last.last.min(lines.saturating_sub(1));
        }
    }

    /// 置換リスト(`buf` 内の範囲 → 挿入文字列。位置昇順・非重複)を先頭から順に適用する。
    /// `buf` は書き換える前の本文
    pub fn apply_pieces<'a>(
        &mut self,
        buf: &TextBuffer,
        pieces: impl IntoIterator<Item = (Range<usize>, &'a str)>,
    ) {
        if self.ranges.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.ranges.len() + 2);
        let mut sweep = Sweep::new(&self.ranges);
        let mut changed = false;
        for raw in PieceMoves::new(buf, pieces) {
            let mv = raw.line_move(sweep.shift);
            if mv.is_noop() {
                continue;
            }
            changed = true;
            sweep.apply(&mut out, &mv);
        }
        if changed {
            sweep.finish(&mut out);
            self.ranges = out;
        }
    }
}

/// マーク範囲リストを先頭から一度だけ走査し、行移動を順次適用する。
/// 未処理の範囲は累積移動量(`shift`)で遅延反映する(最後にまとめて適用)
struct Sweep<'a> {
    old: &'a [DiffRange],
    next: usize,
    /// `old[next]` の、まだ当てていない後ろの部分(前の部分は当て終えた)
    rest: Option<DiffRange>,
    /// ここまでの動きの合計
    shift: isize,
}

impl<'a> Sweep<'a> {
    fn new(old: &'a [DiffRange]) -> Self {
        Self {
            old,
            next: 0,
            rest: None,
            shift: 0,
        }
    }

    /// 書き換える前の行 `line` の、ここまでの動きを足した番号
    fn current(&self, line: usize) -> usize {
        line.saturating_add_signed(self.shift)
    }

    /// まだ当てていない先頭の範囲(書き換える前の番号のまま)
    fn front(&self) -> Option<DiffRange> {
        self.rest.or_else(|| self.old.get(self.next).copied())
    }

    /// 先頭の範囲の、書き換える前の行 `upto` までを使い終える
    fn consume_to(&mut self, upto: usize) {
        let Some(r) = self.front() else {
            return;
        };
        if upto >= r.last {
            self.rest = None;
            self.next += 1;
        } else {
            self.rest = Some(DiffRange {
                first: upto + 1,
                ..r
            });
        }
    }

    /// 1 回の移動(現在の行番号基準)を適用し、確定したマークを `out` に追加する
    fn apply(&mut self, out: &mut Vec<DiffRange>, mv: &LineMove) {
        // 前の移動で `mv.first` に到達したマークは、今回の移動でも再判定する
        let pending = match out.last_mut() {
            Some(last) if last.last == mv.first => {
                let mark = last.mark;
                if last.first == last.last {
                    out.pop();
                } else {
                    last.last -= 1;
                }
                Some(mark)
            }
            _ => None,
        };
        // `mv.first` より前の印は、動かさず(前の動きの分だけずらして)出す
        while let Some(r) = self.front() {
            let lo = self.current(r.first);
            if lo >= mv.first {
                break;
            }
            let hi = self.current(r.last);
            let cut = hi.min(mv.first - 1);
            push_range(out, lo, cut, r.mark);
            self.consume_to(r.first + (cut - lo));
            if hi >= mv.first {
                break;
            }
        }
        if let Some(mark) = pending
            && let Some(l) = mv.moved(mv.first)
        {
            push_range(out, l, l, mark);
        }
        // 書き換えの範囲の中の印は、始まりと終わりの行だけが残りうる(間の行は消える)
        while let Some(r) = self.front() {
            let lo = self.current(r.first);
            if lo > mv.last {
                break;
            }
            let hi = self.current(r.last);
            let top = hi.min(mv.last);
            if lo <= mv.first
                && mv.first <= top
                && let Some(l) = mv.moved(mv.first)
            {
                push_range(out, l, l, r.mark);
            }
            if mv.last != mv.first
                && lo <= mv.last
                && mv.last <= top
                && let Some(l) = mv.moved(mv.last)
            {
                push_range(out, l, l, r.mark);
            }
            self.consume_to(r.first + (top - lo));
            if hi > mv.last {
                break;
            }
        }
        self.shift += mv.delta;
    }

    /// 残りの範囲を、動きの合計だけずらして出す
    fn finish(&mut self, out: &mut Vec<DiffRange>) {
        while let Some(r) = self.front() {
            push_range(out, self.current(r.first), self.current(r.last), r.mark);
            self.consume_to(r.last);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/diffmarks/tests.rs"]
mod tests;
