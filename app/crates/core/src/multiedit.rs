//! 複数カーソルの編集処理: 計画した置換リストを一括編集として適用し、カーソル配列を再配置して Undo 履歴に記録する。
//! 範囲選択・選択解除操作もここに置く。

use std::ops::Range;

use crate::boxplan::make_bulk;
use crate::bulk::BulkEdit;
use crate::editor::{
    Command, Editor, ExecCtx, Outcome, PendingOp, change_after, change_before, normalize_eol_with,
};
use crate::history::{CursorEdit, CursorList, Edit, EditKind, Follow, Rewrite, Selection};
use crate::lineplan::{RangeKind, ends_with_eol};
use crate::multicursor::{TextCursor, merge_cursors};
use crate::multiplan::CursorPlan;
use crate::wrap::LineChange;

/// 複数カーソルの貼り付けで入れられる量の合計(バイト)
const MAX_CURSOR_PASTE_BYTES: usize = 128 * 1024 * 1024;

/// 選択を置き換える書き換えは、続けた入力・削除にまとめない
fn kind_for(cursors: &[TextCursor], kind: EditKind) -> EditKind {
    if cursors.iter().all(|c| c.sel.is_empty()) {
        kind
    } else {
        EditKind::Other
    }
}

impl Editor {
    // ---- 当てる ----

    /// 置換リストを適用し、各種マーク・移動履歴・他ペインの位置を更新する。
    /// 戻り値は最初の置換行から最後の置換行までの行変化情報
    pub(crate) fn replace_span(&mut self, bulk: &BulkEdit, backward: bool) -> LineChange {
        let pieces = || {
            if backward {
                bulk.backward_pieces()
            } else {
                bulk.forward_pieces()
            }
        };
        let (Some((first, _)), Some((last, _))) = (pieces().next(), pieces().last()) else {
            return LineChange::None;
        };
        let before = change_before(&self.doc.buffer, &(first.start..last.end));
        self.shift_by_bulk(bulk, backward);
        self.doc.buffer = self.doc.buffer.replaced(pieces());
        change_after(&self.doc.buffer, before)
    }

    /// 現在の全カーソルの選択と主カーソルの番号
    fn cursor_list(&self) -> CursorList {
        let (cursors, primary) = self.base_cursors();
        CursorList {
            sels: cursors.iter().map(|c| c.sel).collect(),
            primary,
        }
    }

    /// 記録したカーソルの並びに戻す
    pub(crate) fn restore_cursors(&mut self, list: &CursorList) {
        let cursors = list
            .sels
            .iter()
            .map(|&sel| TextCursor::new(sel, false))
            .collect();
        self.set_cursors(cursors, list.primary);
    }

    /// 計画を 1 回の Undo 単位として適用する。記録サイズが上限を超える場合は `pending` の確認を要求する
    /// (`force` なら Undo 不可の編集として適用する)。置換が無ければ何もしない。
    /// `ctx` は、キャレットを表示行の桁へ寄せる計画(`keep_cols`)で使う
    fn apply_cursor_plan(
        &mut self,
        plan: CursorPlan,
        kind: EditKind,
        force: bool,
        ctx: Option<&ExecCtx>,
        pending: impl FnOnce() -> PendingOp,
    ) -> Outcome {
        let CursorPlan {
            pieces,
            mut carets,
            each,
            at_end,
            keep_cols,
        } = plan;
        let Some(start) = pieces.first().map(|(r, _)| r.start) else {
            return Outcome::default();
        };
        let before = self.cursor_list();
        let bulk = make_bulk(&self.doc.buffer, &pieces, None).unwrap_or(None);
        let list_bytes = 2 * before.sels.len() * size_of::<Selection>();
        let too_big = bulk
            .as_ref()
            .is_none_or(|b| self.history.exceeds_limit(b.bytes() + list_bytes));
        if too_big && !force {
            return Outcome::confirm(pending());
        }
        let primary_before = self.sel;
        let lines = match &bulk {
            Some(b) => self.replace_span(b, false),
            None => {
                let new = self
                    .doc
                    .buffer
                    .replaced(pieces.iter().map(|(r, t)| (r.clone(), t.as_str())));
                self.apply_bulk(new, None, primary_before).lines
            }
        };
        if let Some(ctx) = ctx.filter(|_| !keep_cols.is_empty()) {
            let env = self.env(ctx, None);
            for (pos, &col) in carets.iter_mut().zip(&keep_cols) {
                *pos = env.place_near(env.buf, *pos, col);
            }
        }
        let buf = &self.doc.buffer;
        // CR と LF が隣り合って CRLF になった所のキャレットは、LF の後ろへ。
        // ずらしたキャレットは書き換えた位置から離れるので、あとに続けられない
        let mut skipped = false;
        let cursors = carets
            .iter()
            .map(|&p| {
                let at = buf.skip_crlf_middle(p);
                skipped |= at != p;
                TextCursor::new(Selection::at(at), false)
            })
            .collect();
        let (cursors, primary) = merge_cursors(cursors, before.primary);
        let same_count = cursors.len() == before.sels.len();
        self.set_cursors(cursors, primary);
        match bulk.filter(|_| !too_big) {
            Some(bulk) => {
                let follow = if !each || !same_count {
                    Follow::Never
                } else if at_end && !skipped {
                    Follow::Open
                } else {
                    Follow::Last
                };
                let after = self.cursor_list();
                let record = CursorEdit::new(bulk, before, after, follow);
                self.history.record(Edit {
                    pos: start,
                    removed: String::new(),
                    inserted: String::new(),
                    before: primary_before,
                    after: self.sel,
                    kind,
                    eol: Some(Rewrite::Cursors(Box::new(record))),
                    chain: None,
                });
            }
            // Undo 不可のため、位置整合性を失う既存履歴を破棄する
            None => self.history.clear(),
        }
        self.doc.modified = self.history.is_modified();
        Outcome {
            edited: true,
            moved: true,
            edit_start: Some(start),
            lines,
            ..Outcome::default()
        }
    }

    // ---- すべてのカーソルの書き換え ----

    /// すべてのカーソルに `text` を打つ。`kind` は、キー入力(`Typing`)か IME の確定(`Other`)
    pub(crate) fn type_at_cursors(
        &mut self,
        text: &str,
        kind: EditKind,
        force: bool,
        ctx: Option<&ExecCtx>,
    ) -> Outcome {
        let cursors = self.base_cursors().0;
        let plan = self.plan_typed(&cursors, text, ctx);
        self.apply_cursor_plan(plan, kind_for(&cursors, kind), force, None, || match kind {
            EditKind::Typing => PendingOp::Type(text.to_string()),
            _ => PendingOp::Commit(text.to_string()),
        })
    }

    /// Backspace・Delete・単語の削除を、すべてのカーソルで行う
    pub(crate) fn delete_at_cursors(&mut self, cmd: Command, force: bool) -> Outcome {
        let cursors = self.base_cursors().0;
        let plan = self.plan_delete(&cursors, cmd);
        let kind = match cmd {
            Command::Backspace => EditKind::Backspace,
            Command::Delete => EditKind::Delete,
            _ => EditKind::Other,
        };
        self.apply_cursor_plan(plan, kind_for(&cursors, kind), force, None, || {
            PendingOp::Command(cmd)
        })
    }

    /// すべてのカーソルの選択を消す。どのカーソルにも選択が無ければ何もしない
    pub(crate) fn delete_selections_at_cursors(&mut self, force: bool) -> Outcome {
        let cursors = self.base_cursors().0;
        if cursors.iter().all(|c| c.sel.is_empty()) {
            return Outcome::default();
        }
        let plan = self.plan_delete_selections(&cursors);
        self.apply_cursor_plan(plan, EditKind::Other, force, None, || {
            PendingOp::DeleteSelection
        })
    }

    /// すべてのカーソルで改行する
    pub(crate) fn newline_at_cursors(&mut self, force: bool) -> Outcome {
        let plan = self.plan_newline(&self.base_cursors().0);
        self.apply_cursor_plan(plan, EditKind::Other, force, None, || {
            PendingOp::Command(Command::Newline)
        })
    }

    /// すべてのカーソルに Tab を入れる
    pub(crate) fn tab_at_cursors(&mut self, ctx: &ExecCtx, force: bool) -> Outcome {
        let cursors = self.base_cursors().0;
        let plan = self.plan_tab(&cursors, ctx);
        let kind = kind_for(&cursors, EditKind::Typing);
        self.apply_cursor_plan(plan, kind, force, None, || PendingOp::Command(Command::Tab))
    }

    /// すべてのカーソルに貼り付ける。`normalize` なら、全体を入れるときの改行を入力改行コードにそろえる
    pub(crate) fn paste_at_cursors(&mut self, text: &str, force: bool, normalize: bool) -> Outcome {
        let cursors = self.base_cursors().0;
        if self.cursor_paste_len(text, cursors.len(), normalize) > MAX_CURSOR_PASTE_BYTES {
            return Outcome::too_large();
        }
        let plan = self.plan_paste(&cursors, text, || {
            if normalize {
                normalize_eol_with(text, self.doc.input_eol, self.doc.buffer.eol_mode())
            } else {
                text.to_string()
            }
        });
        self.apply_cursor_plan(plan, EditKind::Other, force, None, || {
            if normalize {
                PendingOp::Paste(text.to_string())
            } else {
                PendingOp::PasteRaw(text.to_string())
            }
        })
    }

    /// 行単位フラグ付き文字列を、すべてのカーソルの論理行先頭に挿入する。
    /// いずれかのカーソルに選択があるときは通常の貼り付けに任せる(`None` を返す)
    pub(crate) fn paste_line_at_cursors(&mut self, text: &str, force: bool) -> Option<Outcome> {
        let cursors = self.base_cursors().0;
        if text.is_empty() || cursors.iter().any(|c| !c.sel.is_empty()) {
            return None;
        }
        let mut body = text.to_string();
        if !ends_with_eol(&body, self.doc.buffer.eol_mode()) {
            body.push_str(self.doc.input_eol.as_str());
        }
        let Some(plan) = self.plan_line_paste(&cursors, &body, MAX_CURSOR_PASTE_BYTES) else {
            return Some(Outcome::too_large());
        };
        Some(
            self.apply_cursor_plan(plan, EditKind::Other, force, None, || {
                PendingOp::PasteLine(body)
            }),
        )
    }

    /// カーソルのある論理行を消す。`ctx` は折り返さない指定
    pub(crate) fn delete_lines_at_cursors(&mut self, ctx: &ExecCtx, force: bool) -> Outcome {
        let plan = self.plan_line_delete(&self.base_cursors().0, ctx);
        self.apply_cursor_plan(plan, EditKind::Other, force, Some(ctx), || {
            PendingOp::CaretLineDelete
        })
    }

    // ---- 範囲を選ぶ・選択を外す ----

    /// すべてのカーソルで、範囲の種類 `kind` の範囲を選ぶ(選択があるカーソル・範囲が空のカーソルはそのまま)。
    /// どのカーソルにも範囲が無ければ、何も変えずに false
    pub fn select_ranges_at_cursors(&mut self, kind: RangeKind, ctx: &ExecCtx) -> bool {
        let (mut cursors, primary) = self.base_cursors();
        let ranges: Vec<Option<Range<usize>>> = {
            let mut env = self.env(ctx, None);
            env.boxsel = None;
            cursors
                .iter()
                .map(|c| {
                    env.sel = c.sel;
                    env.range_of(kind)
                })
                .collect()
        };
        if ranges.iter().all(Option::is_none) {
            return false;
        }
        for (c, range) in cursors.iter_mut().zip(ranges) {
            if let Some(r) = range {
                let sel = Selection {
                    anchor: r.start,
                    caret: r.end,
                };
                *c = TextCursor::new(sel, false);
            }
        }
        let (cursors, primary) = merge_cursors(cursors, primary);
        self.install_cursors(cursors, primary);
        true
    }

    /// すべてのカーソルの選択を外す(カーソルはキャレットの位置に残る)。選択があれば true
    pub fn deselect_cursors(&mut self) -> bool {
        let (mut cursors, primary) = self.base_cursors();
        if cursors.iter().all(|c| c.sel.is_empty()) {
            return false;
        }
        for c in &mut cursors {
            *c = TextCursor::new(Selection::at(c.sel.caret), c.caret_upstream);
        }
        let (cursors, primary) = merge_cursors(cursors, primary);
        self.install_cursors(cursors, primary);
        true
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/multiedit/tests.rs"]
mod tests;
