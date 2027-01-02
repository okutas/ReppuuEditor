//! 複数カーソル: 副カーソル配列の管理、重複カーソルの統合、追加・削除・単語/行選択・行末配置・一括移動。
//! 主カーソルは `Editor` の選択フィールドに置き、副カーソルは位置順の配列で保持する。配列が空なら単一カーソル。
//! 通常の選択更新では配列をクリアし、複数カーソル操作時のみ配列を保持する。

use crate::boxplan::line_span;
use crate::editor::{Editor, ExecCtx, MoveKind, Outcome};
use crate::history::Selection;
use crate::nav;

/// カーソルの数の上限
pub const MAX_CURSORS: usize = 1_000;

/// カーソル 1 つ分: 選択と、それに付く状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextCursor {
    pub sel: Selection,
    /// 上下の移動で保つ桁
    pub desired_col: Option<u32>,
    /// キャレットが表示行の境目にあるとき、前の表示行の終わりに描くか
    pub caret_upstream: bool,
}

impl TextCursor {
    pub(crate) fn new(sel: Selection, caret_upstream: bool) -> Self {
        Self {
            sel,
            desired_col: None,
            caret_upstream,
        }
    }

    /// キャレットを `pos` に移したもの。`extend` なら選択の起点はそのまま
    fn moved_to(self, pos: usize, extend: bool) -> Self {
        let anchor = if extend { self.sel.anchor } else { pos };
        Self::new(Selection { anchor, caret: pos }, false)
    }

    /// 並べる順(位置の順。同じ始まりなら、短いほうが先)
    fn order_key(&self) -> (usize, usize) {
        (self.sel.start(), self.sel.end())
    }
}

/// カーソル追加操作の結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorChange {
    /// 指定した所にカーソルがある(追加した、他と統合した、単一カーソルの位置だった)
    Placed,
    /// 指定した位置のカーソルを外した
    Removed,
    /// 数の上限を超えるので、何も変えていない
    TooMany,
}

/// ドラッグ開始前のカーソル配列のスナップショット。ドラッグ中は移動のたびにここから再計算する
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorSnapshot(Vec<TextCursor>);

/// 選択 `a` と、位置の順で `a` より後ろの選択 `b` を 1 つにまとめるか。
/// どちらかに選択が無ければ、接していればまとめる。選択どうしは、1 文字以上重なればまとめる
fn overlaps(a: Selection, b: Selection) -> bool {
    if a.is_empty() || b.is_empty() {
        b.start() <= a.end()
    } else {
        b.start() < a.end()
    }
}

/// 重なる 2 つのカーソルをまとめる。`a` は位置の順で前、`b_primary` は `b` が主カーソルか。
/// 向きは、片方だけに選択があればそれ、ほかは主カーソル、どちらでもなければ前のもの
fn join(a: TextCursor, b: TextCursor, b_primary: bool) -> TextCursor {
    let take_b = match (a.sel.is_empty(), b.sel.is_empty()) {
        (true, false) => true,
        (false, true) => false,
        _ => b_primary,
    };
    let (owner, other) = if take_b { (b, a) } else { (a, b) };
    let (start, end) = (a.sel.start(), a.sel.end().max(b.sel.end()));
    let sel = if owner.sel.anchor <= owner.sel.caret {
        Selection {
            anchor: start,
            caret: end,
        }
    } else {
        Selection {
            anchor: end,
            caret: start,
        }
    };
    // 希望の桁と境目の向きは、まとめたあとのキャレットの位置にあったものから引き継ぐ
    match [owner, other]
        .into_iter()
        .find(|c| c.sel.caret == sel.caret)
    {
        Some(c) => TextCursor { sel, ..c },
        None => TextCursor::new(sel, false),
    }
}

/// カーソルを位置の順に並べて、重なるものをまとめる。`primary` は主カーソルの番号。
/// 返すのは、まとめた並びと、主カーソル(を含むもの)の番号
pub(crate) fn merge_cursors(cursors: Vec<TextCursor>, primary: usize) -> (Vec<TextCursor>, usize) {
    let mut tagged: Vec<(TextCursor, bool)> = cursors
        .into_iter()
        .enumerate()
        .map(|(i, c)| (c, i == primary))
        .collect();
    tagged.sort_by_key(|(c, _)| c.order_key());
    let mut merged: Vec<TextCursor> = Vec::with_capacity(tagged.len());
    let mut main = 0;
    for (cursor, is_primary) in tagged {
        match merged.last_mut() {
            Some(last) if overlaps(last.sel, cursor.sel) => {
                *last = join(*last, cursor, is_primary);
            }
            _ => merged.push(cursor),
        }
        if is_primary {
            main = merged.len() - 1;
        }
    }
    (merged, main)
}

/// カーソルが 2 つ以上のとき、すべてのカーソルを動かす移動か。そうでない移動は、主カーソルだけに戻して行う
pub fn moves_every_cursor(kind: MoveKind) -> bool {
    match kind {
        MoveKind::Left
        | MoveKind::Right
        | MoveKind::Up
        | MoveKind::Down
        | MoveKind::LineStart
        | MoveKind::LineEnd
        | MoveKind::DocStart
        | MoveKind::DocEnd
        | MoveKind::PageUp
        | MoveKind::PageDown
        | MoveKind::WordLeft
        | MoveKind::WordRight
        | MoveKind::Up2
        | MoveKind::Down2
        | MoveKind::HalfPageUp
        | MoveKind::HalfPageDown
        | MoveKind::ParaPrev
        | MoveKind::ParaNext
        | MoveKind::LogicalLineStart => true,
        MoveKind::FuncMarkNext
        | MoveKind::FuncMarkPrev
        | MoveKind::ModifiedNext
        | MoveKind::ModifiedPrev => false,
    }
}

impl Editor {
    // ---- 並び ----

    /// 副カーソルの並び(位置順。主カーソルは含まない)
    pub fn extra_cursors(&self) -> &[TextCursor] {
        &self.extras
    }

    /// カーソルの数
    pub fn cursor_count(&self) -> usize {
        self.extras.len() + 1
    }

    /// 主カーソルだけに戻す(選択は残す)。戻したら true
    pub fn collapse_cursors(&mut self) -> bool {
        if self.extras.is_empty() {
            return false;
        }
        self.extras = Vec::new();
        self.history.break_group();
        true
    }

    fn primary_cursor(&self) -> TextCursor {
        TextCursor {
            sel: self.sel,
            desired_col: self.desired_col,
            caret_upstream: self.caret_upstream,
        }
    }

    fn load_primary(&mut self, cursor: TextCursor) {
        self.sel = cursor.sel;
        self.desired_col = cursor.desired_col;
        self.caret_upstream = cursor.caret_upstream;
    }

    /// 複数カーソル操作の起点になる全カーソル(位置順)と主カーソルの番号。
    /// 矩形選択があるときは、矩形のキャレットの位置の、選択の無いカーソル 1 つ
    pub(crate) fn base_cursors(&self) -> (Vec<TextCursor>, usize) {
        if self.boxsel.is_some() {
            let caret = TextCursor::new(Selection::at(self.sel.caret), false);
            return (vec![caret], 0);
        }
        let main = self.primary_cursor();
        let at = self
            .extras
            .partition_point(|c| c.order_key() < main.order_key());
        let mut cursors = Vec::with_capacity(self.extras.len() + 1);
        cursors.extend_from_slice(&self.extras[..at]);
        cursors.push(main);
        cursors.extend_from_slice(&self.extras[at..]);
        (cursors, at)
    }

    /// まとめ終えた並びにする。矩形選択・選択のロック・フリーカーソルの桁は外す。
    /// 続けた入力は、ここで区切る
    pub(crate) fn install_cursors(&mut self, cursors: Vec<TextCursor>, primary: usize) {
        self.history.break_group();
        self.set_cursors(cursors, primary);
    }

    /// `install_cursors` の、連続入力の Undo グループを区切らない版(編集後の再配置用)
    pub(crate) fn set_cursors(&mut self, mut cursors: Vec<TextCursor>, primary: usize) {
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        let main = cursors.remove(primary);
        self.load_primary(main);
        self.extras = if cursors.is_empty() {
            Vec::new()
        } else {
            cursors
        };
    }

    /// `cursors` に `cursor` を追加して主カーソルにする。上限超過時は変更しない
    fn push_cursor(&mut self, mut cursors: Vec<TextCursor>, cursor: TextCursor) -> CursorChange {
        cursors.push(cursor);
        let last = cursors.len() - 1;
        let (cursors, primary) = merge_cursors(cursors, last);
        if cursors.len() > MAX_CURSORS {
            return CursorChange::TooMany;
        }
        self.install_cursors(cursors, primary);
        CursorChange::Placed
    }

    /// `index` 番目を外した並びにする。主カーソルを外したら、位置がいちばん後ろのものを主カーソルにする
    fn remove_cursor(&mut self, mut cursors: Vec<TextCursor>, primary: usize, index: usize) {
        cursors.remove(index);
        let primary = match index.cmp(&primary) {
            std::cmp::Ordering::Less => primary - 1,
            std::cmp::Ordering::Equal => cursors.len() - 1,
            std::cmp::Ordering::Greater => primary,
        };
        self.install_cursors(cursors, primary);
    }

    /// 本文の長さで切り、文字の境目に合わせた位置
    fn cursor_pos(&self, pos: usize) -> usize {
        let buf = &self.doc.buffer;
        buf.align_down(pos.min(buf.len_bytes()))
    }

    // ---- 足す・外す ----

    /// `pos` に選択の無いカーソルを足して、主なカーソルにする。その位置に選択の無いカーソルがあれば外す
    /// (カーソルが 1 つだけのときは外さない)
    pub fn toggle_cursor(&mut self, pos: usize, upstream: bool) -> CursorChange {
        let at = Selection::at(self.cursor_pos(pos));
        let (cursors, primary) = self.base_cursors();
        match cursors.iter().position(|c| c.sel == at) {
            Some(i) if cursors.len() > 1 => {
                self.remove_cursor(cursors, primary, i);
                CursorChange::Removed
            }
            Some(_) => {
                self.install_cursors(cursors, primary);
                CursorChange::Placed
            }
            None => self.push_cursor(cursors, TextCursor::new(at, upstream)),
        }
    }

    /// 起点 `anchor`・キャレット `caret` の選択を持つカーソルを足して、主なカーソルにする
    pub fn add_cursor_selection(&mut self, anchor: usize, caret: usize) -> CursorChange {
        let sel = Selection {
            anchor: self.cursor_pos(anchor),
            caret: self.cursor_pos(caret),
        };
        let (cursors, _) = self.base_cursors();
        self.push_cursor(cursors, TextCursor::new(sel, false))
    }

    /// `pos` にある単語を選んだカーソルを足して、主なカーソルにする
    pub fn add_cursor_word(&mut self, pos: usize) -> CursorChange {
        let (start, end) = nav::word_range_at(&self.doc.buffer, self.cursor_pos(pos));
        self.add_cursor_selection(start, end)
    }

    /// `pos` のある論理行の全体(改行を含む)を選んだカーソルを足して、主なカーソルにする
    pub fn add_cursor_line(&mut self, pos: usize) -> CursorChange {
        let (start, end) = self.line_span(self.line_of(self.cursor_pos(pos)));
        self.add_cursor_selection(start, end)
    }

    /// カーソルが 2 つ以上のとき、`pos` を含む選択のカーソルを外す(選択の終わりの境目は含まない)。外したら true
    pub fn remove_selection_at(&mut self, pos: usize) -> bool {
        if self.extras.is_empty() {
            return false;
        }
        let (cursors, primary) = self.base_cursors();
        let Some(i) = cursors
            .iter()
            .position(|c| c.sel.start() <= pos && pos < c.sel.end())
        else {
            return false;
        };
        self.remove_cursor(cursors, primary, i);
        true
    }

    // ---- ドラッグ ----

    /// ドラッグ開始前(カーソル追加前)の配列をスナップショットとして保存する
    pub fn cursor_snapshot(&self) -> CursorSnapshot {
        CursorSnapshot(self.base_cursors().0)
    }

    /// ドラッグ中: スナップショットに `anchor`〜`caret` の選択カーソルを追加した状態へ更新する
    pub fn drag_cursor(
        &mut self,
        base: &CursorSnapshot,
        anchor: usize,
        caret: usize,
        upstream: bool,
    ) -> CursorChange {
        // スナップショット取得後に本文が変更されていても、位置が範囲外や文字途中にならないよう補正する
        let mut cursors = base.0.clone();
        for c in &mut cursors {
            c.sel = Selection {
                anchor: self.cursor_pos(c.sel.anchor),
                caret: self.cursor_pos(c.sel.caret),
            };
        }
        let sel = Selection {
            anchor: self.cursor_pos(anchor),
            caret: self.cursor_pos(caret),
        };
        self.push_cursor(cursors, TextCursor::new(sel, upstream))
    }

    // ---- 単語・行・行末 ----

    /// すべてのカーソルで、キャレットの位置の単語を選ぶ(`only_empty` なら、選択の無いカーソルだけ)。
    /// 1 つでも選べたら true
    pub fn select_words_at_cursors(&mut self, only_empty: bool) -> bool {
        let (mut cursors, primary) = self.base_cursors();
        let mut found = false;
        for c in &mut cursors {
            if only_empty && !c.sel.is_empty() {
                continue;
            }
            let (start, end) = nav::word_range_at(&self.doc.buffer, c.sel.caret);
            found |= start != end;
            *c = TextCursor::new(
                Selection {
                    anchor: start,
                    caret: end,
                },
                false,
            );
        }
        let (cursors, primary) = merge_cursors(cursors, primary);
        self.install_cursors(cursors, primary);
        found
    }

    /// すべてのカーソルで、キャレットのある論理行の全体(改行を含む)を選ぶ
    pub fn select_lines_at_cursors(&mut self) {
        let (mut cursors, primary) = self.base_cursors();
        for c in &mut cursors {
            let (start, end) = self.line_span(self.line_of(c.sel.caret));
            *c = TextCursor::new(
                Selection {
                    anchor: start,
                    caret: end,
                },
                false,
            );
        }
        let (cursors, primary) = merge_cursors(cursors, primary);
        self.install_cursors(cursors, primary);
    }

    /// 選択(矩形を含む)がかかる各論理行の行末に、選択の無いカーソルを置く。選択の無いカーソルは、その行が対象。
    /// 主なカーソルは、前の主なカーソルのキャレットにいちばん近い行のもの。上限を超えるなら 1 つも置かない
    pub fn cursors_at_line_ends(&mut self) -> CursorChange {
        let buf = &self.doc.buffer;
        // 対象の論理行の範囲(両端を含む。位置の順で、同じ行を含むものはまとめる)
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut add = |first: usize, last: usize| match spans.last_mut() {
            Some(s) if first <= s.1 => s.1 = s.1.max(last),
            _ => spans.push((first, last)),
        };
        match self.boxsel {
            Some(b) => add(b.top().line, b.bottom().line),
            None => {
                for c in self.base_cursors().0 {
                    let span = line_span(buf, c.sel.start(), c.sel.end());
                    add(span.first, span.last);
                }
            }
        }
        // 行を並べる前に数える(大きい選択で、行の数だけメモリを取らない)
        let count: usize = spans.iter().map(|&(first, last)| last - first + 1).sum();
        if count > MAX_CURSORS {
            return CursorChange::TooMany;
        }
        let here = buf.line_of(self.sel.caret);
        let mut cursors = Vec::with_capacity(count);
        let mut primary = 0;
        let mut nearest = usize::MAX;
        for line in spans.iter().flat_map(|&(first, last)| first..=last) {
            let distance = line.abs_diff(here);
            if distance < nearest {
                nearest = distance;
                primary = cursors.len();
            }
            cursors.push(TextCursor::new(Selection::at(buf.line_end(line)), false));
        }
        self.install_cursors(cursors, primary);
        CursorChange::Placed
    }

    // ---- 移動 ----

    /// カーソルが 2 つ以上のときの移動。1 つのときと同じ計算をカーソルごとに行い、重なったものをまとめる
    pub(crate) fn move_cursors(&mut self, kind: MoveKind, extend: bool, ctx: &ExecCtx) -> Outcome {
        let (mut cursors, primary) = self.base_cursors();
        let before = (cursors.clone(), primary);
        let paragraph = matches!(kind, MoveKind::ParaPrev | MoveKind::ParaNext);
        let backward = kind == MoveKind::ParaPrev;
        // 段落の移動で、直前に求めた移動先
        let mut found: Option<usize> = None;
        let count = cursors.len();
        for n in 0..count {
            let i = if backward { count - 1 - n } else { n };
            let cursor = cursors[i];
            cursors[i] = if paragraph {
                // 直前の移動先がこのキャレットより先なら同じ移動先を再利用する(同じ行範囲を再走査しない)
                let caret = cursor.sel.caret;
                let to = found
                    .filter(|&p| if backward { p < caret } else { p > caret })
                    .unwrap_or_else(|| self.jump_target(kind, caret).unwrap_or(caret));
                found = Some(to);
                cursor.moved_to(to, extend)
            } else {
                // 主カーソルの欄に入れて、単一カーソル時の移動処理をそのまま再利用する
                self.load_primary(cursor);
                self.do_move(kind, extend, ctx);
                self.primary_cursor()
            };
        }
        let (cursors, primary) = merge_cursors(cursors, primary);
        let moved = before.1 != primary
            || before.0.len() != cursors.len()
            || before
                .0
                .iter()
                .zip(&cursors)
                .any(|(a, b)| a.sel != b.sel || a.caret_upstream != b.caret_upstream);
        self.install_cursors(cursors, primary);
        Outcome {
            moved,
            ..Outcome::default()
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/multicursor/tests.rs"]
pub(crate) mod tests;
