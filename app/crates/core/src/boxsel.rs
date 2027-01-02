//! 矩形選択と、行の字下げ。
//!
//! 矩形は「表示行の範囲」と「桁の範囲」で持つ(桁は表示行の先頭を 0 として数える。折り返さないときは論理行)。
//! 各表示行で、始まりの桁が [左, 右) に入る書記素を矩形の中の文字とする。
//! 複数行にまたがる編集は置換リスト(`TextBuffer::replaced`)として 1 回の Undo 単位で適用する
//! (すべて置換と同じ構成。記録が上限を超える場合は確認を求める)。

use std::sync::atomic::AtomicBool;

use crate::boxplan::{
    BoxAfter, Env, NO_METRIC, PieceList, Plan, make_bulk, row_cells, row_total, spaces,
};
use crate::columns::col_at;
use crate::editor::{Command, Editor, ExecCtx, MoveKind, Outcome, PendingOp, vertical_delta};
use crate::history::Selection;
use crate::wrap::{RowLayout, RowRef, WrapSpec};
use crate::wraprules::CURRENT_RULES;

/// 矩形の角: 表示行と、その中の桁(行の終わりより右の桁も取れる)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxPos {
    pub row: RowRef,
    pub col: u32,
}

/// 矩形選択。起点とキャレットの 2 つの角
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxSel {
    pub anchor: BoxPos,
    pub caret: BoxPos,
}

impl BoxSel {
    pub fn top(&self) -> RowRef {
        self.anchor.row.min(self.caret.row)
    }

    pub fn bottom(&self) -> RowRef {
        self.anchor.row.max(self.caret.row)
    }

    /// 左の桁
    pub fn left(&self) -> u32 {
        self.anchor.col.min(self.caret.col)
    }

    /// 右の桁(この桁の書記素は含まない)
    pub fn right(&self) -> u32 {
        self.anchor.col.max(self.caret.col)
    }

    pub fn is_zero_width(&self) -> bool {
        self.left() == self.right()
    }
}

/// 矩形の操作のうち、payload を持つもの(上限を超えて確認を得たあとに、同じ操作をやり直すため)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoxJob {
    /// 文字を各行の左の桁に入れる
    Insert(String),
    /// 矩形貼り付け
    PasteBox(String),
}

/// スマートインデントの方式
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SmartIndent {
    /// なし
    #[default]
    None,
    /// C/C++
    Cpp,
}

/// 字下げ・自動インデントの設定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndentOptions {
    pub tab_width: u32,
    /// Tab を半角空白で入れる(「タブを空白に置き換える」)
    pub replace_tabs: bool,
    /// Enter で前の行の字下げを引き継ぐ
    pub auto_indent: bool,
    /// 全角空白も字下げとみなす
    pub zen_space: bool,
    /// スマートインデント
    pub smart: SmartIndent,
    /// 改行するとき、キャレットの直前の空白を消す
    pub trim_on_newline: bool,
    /// 空白・タブ以外に字下げとして扱う文字(自動インデントでコピーし、逆インデントで削除する)
    pub extra_chars: String,
    /// スマートインデントで、文字列の中の括弧を数えない
    pub smart_ignore_strings: bool,
    /// スマートインデントで、コメントの中の括弧を数えない
    pub smart_ignore_comments: bool,
    /// `{`・`}` 入力時の字下げ調整を、入力文字とは別の Undo 単位にする
    pub smart_split_undo: bool,
}

impl Default for IndentOptions {
    fn default() -> Self {
        Self {
            tab_width: 4,
            replace_tabs: false,
            auto_indent: false,
            zen_space: true,
            smart: SmartIndent::None,
            trim_on_newline: false,
            extra_chars: String::new(),
            smart_ignore_strings: true,
            smart_ignore_comments: true,
            smart_split_undo: false,
        }
    }
}

impl Editor {
    /// 矩形選択(なければ None)
    pub fn box_sel(&self) -> Option<BoxSel> {
        self.boxsel
    }

    /// 字下げ・自動インデントの設定を替える
    pub fn set_indent_options(&mut self, o: IndentOptions) {
        self.indent = o;
    }

    pub fn indent_options(&self) -> &IndentOptions {
        &self.indent
    }

    /// 2 行以上にまたがる選択(矩形でない)があるか。カーソルが 2 つ以上なら、どれかのカーソルの選択
    pub fn has_multiline_selection(&self) -> bool {
        self.boxsel.is_none()
            && self
                .extras
                .iter()
                .map(|c| c.sel)
                .chain([self.sel])
                .any(|s| !s.is_empty() && self.line_of(s.start()) != self.line_of(s.end()))
    }

    // ---- 矩形の選び方 ----

    /// 矩形を始める(マウスの Alt+クリック)。起点もキャレットも `row`・`col`
    pub fn box_begin(&mut self, ctx: &ExecCtx, row: RowRef, col: u32) -> Outcome {
        self.history.break_group();
        self.free_col = None;
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let row = layout.step(row, 0);
        let p = BoxPos { row, col };
        self.boxsel = Some(BoxSel {
            anchor: p,
            caret: p,
        });
        self.sync_sel_from_box(ctx);
        Outcome {
            moved: true,
            ..Outcome::default()
        }
    }

    /// 矩形のキャレットの角を動かす(マウスのドラッグ)。矩形が無ければ、今のキャレットを起点に始める
    pub fn box_extend(&mut self, ctx: &ExecCtx, row: RowRef, col: u32) -> Outcome {
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let row = layout.step(row, 0);
        let mut bs = self
            .boxsel
            .unwrap_or_else(|| self.box_at_caret(&layout, self.sel.caret));
        if bs.caret == (BoxPos { row, col }) {
            return Outcome::default();
        }
        bs.caret = BoxPos { row, col };
        self.boxsel = Some(bs);
        self.sync_sel_from_box(ctx);
        Outcome {
            moved: true,
            ..Outcome::default()
        }
    }

    fn box_at_caret(&self, layout: &RowLayout, pos: usize) -> BoxSel {
        let (row, col) = layout.locate(pos, self.caret_upstream);
        let p = BoxPos { row, col };
        BoxSel {
            anchor: p,
            caret: p,
        }
    }

    /// 矩形の角から選択範囲(バイト位置)を再計算する。外部からは 2 つの角の位置として見える
    fn sync_sel_from_box(&mut self, ctx: &ExecCtx) {
        let Some(bs) = self.boxsel else { return };
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let a = layout
            .pos_at(bs.anchor.row, f64::from(bs.anchor.col), false)
            .0;
        let c = layout
            .pos_at(bs.caret.row, f64::from(bs.caret.col), false)
            .0;
        self.collapse_cursors();
        self.sel = Selection {
            anchor: a,
            caret: c,
        };
        self.desired_col = None;
        self.caret_upstream = false;
    }

    /// 矩形を選びながら動く(Alt+矢印など)
    pub fn box_move(&mut self, kind: MoveKind, ctx: &ExecCtx) -> Outcome {
        self.history.break_group();
        self.free_col = None;
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let mut bs = self
            .boxsel
            .unwrap_or_else(|| self.box_at_caret(&layout, self.sel.caret));
        let BoxPos { row, col } = bs.caret;
        let buf = &self.doc.buffer;
        let vdelta = vertical_delta(kind, ctx.page_rows);
        let (nrow, ncol) = match kind {
            MoveKind::Left => (row, col.saturating_sub(1)),
            MoveKind::Right => (row, (col + 1).min(crate::wrap::WRAP_MAX_COLS * 100)),
            MoveKind::Up
            | MoveKind::Down
            | MoveKind::Up2
            | MoveKind::Down2
            | MoveKind::PageUp
            | MoveKind::PageDown
            | MoveKind::HalfPageUp
            | MoveKind::HalfPageDown => (layout.step(row, vdelta.unwrap_or(0)), col),
            MoveKind::LineStart => (row, 0),
            MoveKind::LogicalLineStart => (
                RowRef {
                    line: row.line,
                    row: 0,
                },
                0,
            ),
            MoveKind::LineEnd => (row, row_total(&layout, buf, ctx.columns, ctx.wrap, row)),
            MoveKind::WordLeft | MoveKind::WordRight => {
                let (pos, _) = layout.pos_at(row, f64::from(col), false);
                layout.locate(self.word_target(kind, pos), false)
            }
            MoveKind::ParaPrev
            | MoveKind::ParaNext
            | MoveKind::FuncMarkNext
            | MoveKind::FuncMarkPrev
            | MoveKind::ModifiedNext
            | MoveKind::ModifiedPrev => {
                let (pos, _) = layout.pos_at(row, f64::from(col), false);
                self.jump_target(kind, pos)
                    .map_or((row, col), |np| layout.locate(np, false))
            }
            MoveKind::DocStart => (RowRef { line: 0, row: 0 }, 0),
            MoveKind::DocEnd => layout.locate(buf.len_bytes(), false),
        };
        bs.caret = BoxPos {
            row: nrow,
            col: ncol,
        };
        let changed = self.boxsel != Some(bs);
        self.boxsel = Some(bs);
        self.sync_sel_from_box(ctx);
        Outcome {
            moved: changed,
            ..Outcome::default()
        }
    }

    /// 矩形の左上の位置(バイト位置。行が左の桁より短ければ行の終わり)
    pub(crate) fn box_top_left(&self, ctx: &ExecCtx) -> usize {
        let Some(bs) = self.boxsel else {
            return self.sel.start();
        };
        let buf = &self.doc.buffer;
        let layout = RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let (left, top) = (bs.left(), bs.top());
        row_cells(&layout, buf, ctx.columns, ctx.wrap, top, left, left + 1).insert_pos(left)
    }

    // ---- コピー ----

    /// 矩形内の文字列: 各表示行にある矩形内の文字を、行ごとに CRLF でつなぐ(最後の行の後ろにも CRLF)。
    /// 矩形が無ければ None
    pub fn box_text(&self, ctx: &ExecCtx) -> Option<String> {
        self.env(ctx, None).box_text()
    }

    /// 字下げの計画を求めるのに要るもの。字下げは桁の数え方を使わないので、折り返さない指定にした仮の環境とする
    fn indent_env(&self) -> Env<'_> {
        Env {
            buf: &self.doc.buffer,
            metric: &NO_METRIC,
            wrap: WrapSpec::OFF,
            rules: &CURRENT_RULES,
            boxsel: self.boxsel,
            sel: self.sel,
            indent: &self.indent,
            eol: self.doc.input_eol,
            cancel: None,
        }
    }

    /// 計画を求めるのに要るもの(今の本文・選択・矩形)
    pub(crate) fn env<'a>(
        &'a self,
        ctx: &'a ExecCtx<'a>,
        cancel: Option<&'a AtomicBool>,
    ) -> Env<'a> {
        Env {
            buf: &self.doc.buffer,
            metric: ctx.columns,
            wrap: ctx.wrap,
            rules: &self.wrap_rules,
            boxsel: self.boxsel,
            sel: self.sel,
            indent: &self.indent,
            eol: self.doc.input_eol,
            cancel,
        }
    }

    // ---- 書き換え ----

    /// 置換リストを 1 回の Undo 単位として適用する。上限を超える場合は `confirm` で確認を求める
    /// (`force` なら元に戻せない編集として適用する)
    pub(crate) fn commit_pieces(
        &mut self,
        pieces: &PieceList,
        after: Selection,
        force: bool,
        confirm: impl FnOnce() -> PendingOp,
    ) -> Outcome {
        if pieces.iter().all(|(r, t)| r.is_empty() && t.is_empty()) {
            return Outcome::default();
        }
        let buf = &self.doc.buffer;
        let bulk = make_bulk(buf, pieces, None).unwrap_or(None);
        let too_big = bulk
            .as_ref()
            .is_none_or(|b| self.history.exceeds_limit(b.bytes()));
        if too_big && !force {
            return Outcome::confirm(confirm());
        }
        let new = buf.replaced(pieces.iter().map(|(r, t)| (r.clone(), t.as_str())));
        let bulk = if too_big { None } else { bulk };
        self.apply_bulk(new, bulk, after)
    }

    /// 矩形を消す(Delete・Backspace・切り取り)。行はつなげない。キャレットは矩形の左上、矩形は外す。
    /// 幅 0 の矩形は、何も消さずに矩形を外してキャレットを左上に置く
    pub(crate) fn box_delete(&mut self, ctx: &ExecCtx, force: bool, cmd: Command) -> Outcome {
        let Some(Plan { pieces, after, .. }) = self.env(ctx, None).plan_box_delete() else {
            return Outcome::default();
        };
        let before_box = self.boxsel;
        if pieces.is_empty() {
            self.collapse_cursors();
            self.boxsel = None;
            let moved = self.sel != after;
            self.sel = after;
            self.history.break_group();
            return Outcome {
                moved: moved || before_box.is_some(),
                ..Outcome::default()
            };
        }
        let out = self.commit_pieces(&pieces, after, force, || PendingOp::Command(cmd));
        if out.confirm.is_none() {
            self.boxsel = None;
        }
        out
    }

    /// 矩形の各行の左の桁に文字列を入れる(文字の入力・IME の確定・Tab・Space)。
    /// 行の終わりより右に矩形がある行(空の行を含む)には入れない。入れたあと、矩形を入れた幅だけ右へずらす
    pub fn box_insert(&mut self, text: &str, ctx: &ExecCtx, force: bool) -> Outcome {
        if !self.editable() {
            return Outcome::default();
        }
        let Some(Plan {
            pieces,
            after,
            boxed,
        }) = self.env(ctx, None).plan_box_insert(text)
        else {
            return Outcome::default();
        };
        let t = text.to_string();
        let out = self.commit_pieces(&pieces, after, force, || PendingOp::Box(BoxJob::Insert(t)));
        if out.edited {
            self.set_box_after(boxed, ctx);
        }
        out
    }

    /// 計画適用後の矩形状態に更新する(`Set` なら選択範囲を矩形の角から再計算する)
    pub(crate) fn set_box_after(&mut self, boxed: BoxAfter, ctx: &ExecCtx) {
        match boxed {
            BoxAfter::Clear => self.boxsel = None,
            BoxAfter::Set(bs) => {
                self.boxsel = Some(bs);
                self.sync_sel_from_box(ctx);
            }
        }
    }

    /// 矩形貼り付け(矩形形式の文字列・Shift+F9)。選択があれば先に削除し、その左上から各行を 1 行ずつ
    /// 下へキャレットの桁に挿入する。短い行は半角空白で桁まで埋め、行が足りなければ入力改行コードで行を追加する。
    /// 貼り付け後、キャレットは貼り始めの位置に置く
    pub fn paste_box(&mut self, text: &str, ctx: &ExecCtx, force: bool) -> Outcome {
        if !self.editable() || text.is_empty() {
            return Outcome::default();
        }
        let Some(Plan { pieces, after, .. }) = self.env(ctx, None).plan_paste_box(text) else {
            return Outcome::default();
        };
        let body = text.to_string();
        let out = self.commit_pieces(&pieces, after, force, || {
            PendingOp::Box(BoxJob::PasteBox(body))
        });
        if out.confirm.is_none() {
            self.boxsel = None;
        }
        out
    }

    // ---- ドラッグ&ドロップ ----

    /// 同一文書内のドラッグ&ドロップ(文字列): 範囲 `from` を位置 `to` へ移動する(`copy` ならコピー)。
    /// 削除と挿入を 1 回の Undo にまとめ、ドロップした文字列を選択状態にする。範囲内・端へのドロップや
    /// 編集不可時、Undo 記録が上限を超える場合は何もしない
    pub fn drop_move(&mut self, from: std::ops::Range<usize>, to: usize, copy: bool) -> Outcome {
        if !self.editable() || from.is_empty() || (from.start..=from.end).contains(&to) {
            return Outcome::default();
        }
        let text = self.doc.buffer.slice(from.clone());
        let len = text.len();
        let mut pieces = PieceList::new();
        let new_start = if copy || to < from.start {
            to
        } else {
            to - len
        };
        if to < from.start {
            pieces.push((to..to, text.clone()));
            if !copy {
                pieces.push((from.clone(), String::new()));
            }
        } else {
            if !copy {
                pieces.push((from.clone(), String::new()));
            }
            pieces.push((to..to, text.clone()));
        }
        let after = Selection {
            anchor: new_start,
            caret: new_start + len,
        };
        let out = self.commit_pieces(&pieces, after, false, || PendingOp::Paste(String::new()));
        if out.confirm.is_some() {
            return Outcome::default();
        }
        out
    }

    /// 同一文書内のドラッグ&ドロップ(矩形): 選択中の矩形を位置 `pos` へ移動する(`copy` ならコピー)。
    /// 矩形選択内にドロップしたとき・編集不可のときは何もしない。移動時は削除と挿入の 2 回の書き換え
    pub fn drop_box(&mut self, ctx: &ExecCtx, pos: usize, copy: bool) -> Outcome {
        let (Some(bs), Some(text)) = (self.boxsel, self.box_text(ctx)) else {
            return Outcome::default();
        };
        if !self.editable() || text.is_empty() || bs.is_zero_width() {
            return Outcome::default();
        }
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let (row, col) = layout.locate(pos, false);
        if row >= bs.top() && row <= bs.bottom() && col >= bs.left() && col <= bs.right() {
            return Outcome::default();
        }
        if copy {
            self.set_caret(pos, false);
            return self.paste_box(&text, ctx, false);
        }
        // 移動: 矩形削除とドロップ位置への矩形挿入の置換を元の本文位置で 1 つのリストにまとめ、
        // 1 回の Undo にする
        let Some(delete) = self.env(ctx, None).plan_box_delete() else {
            return Outcome::default();
        };
        let saved = (self.boxsel, self.sel);
        self.boxsel = None;
        self.sel = Selection::at(pos);
        let paste = self.env(ctx, None).plan_paste_box(&text);
        (self.boxsel, self.sel) = saved;
        let Some(paste) = paste else {
            return Outcome::default();
        };
        let mut pieces = delete.pieces;
        pieces.extend(paste.pieces);
        pieces.sort_by_key(|(r, _)| (r.start, r.end));
        if pieces.windows(2).any(|w| w[1].0.start < w[0].0.end) {
            return Outcome::default();
        }
        // 貼り始めの位置(キャレットを置く所)は、手前で消えた分だけ前へ寄る
        let removed: usize = pieces
            .iter()
            .filter(|(r, t)| t.is_empty() && r.end <= pos)
            .map(|(r, _)| r.len())
            .sum();
        let after = Selection::at(pos - removed);
        let out = self.commit_pieces(&pieces, after, false, || PendingOp::Paste(String::new()));
        if out.confirm.is_some() {
            return Outcome::default();
        }
        self.boxsel = None;
        out
    }

    /// 他アプリ・他ウィンドウからドロップされた文字列を位置 `pos` に挿入する。矩形形式なら矩形貼り付けする。
    /// 矩形でない場合は挿入した文字列を選択状態にする(1 回の Undo)
    pub fn drop_insert(&mut self, ctx: &ExecCtx, pos: usize, text: &str, boxed: bool) -> Outcome {
        if !self.editable() || text.is_empty() {
            return Outcome::default();
        }
        if boxed {
            self.set_caret(pos, false);
            return self.paste_box(text, ctx, false);
        }
        let text =
            crate::editor::normalize_eol_with(text, self.doc.input_eol, self.doc.buffer.eol_mode());
        let after = Selection {
            anchor: pos,
            caret: pos + text.len(),
        };
        self.replace_range(pos..pos, &text, after)
    }

    /// 矩形を消して、その左上に `text` を入れる(矩形選択中の Enter、矩形でない文字列の貼り付け)。
    /// キャレットは入れた文字列の後ろ
    pub(crate) fn box_replace(
        &mut self,
        text: &str,
        ctx: &ExecCtx,
        force: bool,
        confirm: impl FnOnce() -> PendingOp,
    ) -> Outcome {
        let Some(Plan { pieces, after, .. }) = self.env(ctx, None).plan_box_replace(text) else {
            return Outcome::default();
        };
        let out = self.commit_pieces(&pieces, after, force, confirm);
        if out.confirm.is_none() {
            self.boxsel = None;
        }
        out
    }

    // ---- インデント ----

    /// Tab で入れる文字列: 「タブを空白に置き換える」なら次のタブ位置までの半角空白
    pub(crate) fn tab_text(&self, ctx: &ExecCtx, pos: usize) -> String {
        let col = if self.indent.replace_tabs {
            col_at(&self.doc.buffer, ctx.columns, self.line_of(pos), pos)
        } else {
            0
        };
        self.tab_text_at(col)
    }

    /// `tab_text` の、桁 `col` で打つ版
    pub(crate) fn tab_text_at(&self, col: u32) -> String {
        if !self.indent.replace_tabs {
            return "\t".to_string();
        }
        let w = self.indent.tab_width.max(1);
        spaces(w - col % w)
    }

    /// Enter で挿入する改行と字下げ: 改行位置 `pos` より前の行頭インデントを引き継ぐ
    pub(crate) fn newline_text(&self, pos: usize) -> String {
        let eol = self.doc.input_eol.as_str();
        if !self.indent.auto_indent {
            return eol.to_string();
        }
        let buf = &self.doc.buffer;
        let ls = buf.line_start(buf.line_of(pos));
        let head = buf.slice(ls..pos.max(ls));
        let mut out = String::from(eol);
        out.push_str(&self.auto_indent_chars(&head));
        // スマートインデント: 前の行に閉じていない `{` `(` があれば 1 段深く
        out.push_str(&self.smart_newline_extra(pos));
        out
    }

    /// 2 行以上の選択の字下げ(Tab・Space)と逆字下げ(Shift+Tab・Shift+Space)。
    /// 対象の行: 選択のかかる論理行。終わりが行頭ならその行は除く。空の行には入れない。
    /// あとで、対象行の全体(先頭行の頭から、最終行の次の行頭まで)を選んだままにする
    pub(crate) fn indent_lines(&mut self, space: bool, reverse: bool, force: bool) -> Outcome {
        // 字下げの設定は `ExecCtx` が無くても求まる(桁の数え方は使わない)ので、折り返さない指定の空の環境で求める
        let Some(Plan { pieces, after, .. }) = self.indent_env().plan_indent(space, reverse) else {
            return Outcome::default();
        };
        self.commit_pieces(&pieces, after, force, || {
            PendingOp::Command(Command::Indent { space, reverse })
        })
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/boxsel/tests.rs"]
pub(crate) mod tests;
