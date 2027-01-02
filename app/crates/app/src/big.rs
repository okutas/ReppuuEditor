//! 行数の多い矩形・字下げ操作をバックグラウンドで計算し、1 回の編集として適用する。
//! すべて置換(`bg.rs`、`replace_ui.rs`)と同じ構成: 本文のスナップショットから別スレッドで置換列と
//! 新しい本文を作成し、UI スレッドで差し替える(Undo 1 回分)。処理中は編集を受け付けず(`Editor::set_busy`)、
//! スクロールのみ可能。ステータスバーに「処理中」を表示し、Esc で中止(結果は破棄)できる。
//! Undo 記録が上限を超える場合は適用前に確認する。
//! コピーは別スレッドで文字列を作成し、クリップボードへの格納は UI スレッドで行う。
//! 行数が `BIG_ROWS` 未満の操作は UI スレッド上で直接実行する(`Editor` の矩形・字下げメソッド)。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use reppuu_core::{BigDone, BigEdit, BigOp, LineOp, to_clipboard_eol_with};
use reppuu_view::strings;

use crate::app::Win;
use crate::bg::{BgJob, BgKind, BgResult};
use crate::edit::Notice;

/// バックグラウンド処理中にステータスバーへ表示する操作名(検索の「検索中」・置換の「置換中 N 件」と同じ形式)
fn working_text(op: &BigOp) -> &'static str {
    match op {
        BigOp::BoxCopy => strings::box_copying(),
        BigOp::BoxCut => strings::box_cutting(),
        BigOp::BoxDelete(_) => strings::box_deleting(),
        BigOp::BoxInsert(_) => strings::box_typing(),
        BigOp::BoxPaste(_) => strings::box_pasting(),
        BigOp::Indent { .. } => strings::indenting(),
        BigOp::Line { op, .. } if op.is_sort() => strings::sorting(),
        BigOp::Line {
            op:
                LineOp::Chars(_) | LineOp::TabsToSpaces | LineOp::SpacesToTabs | LineOp::CodeConvert(_),
            ..
        } => strings::converting(),
        BigOp::Line { .. } => strings::editing_lines(),
    }
}

/// 元に戻せないことの確認待ちになっている、バックグラウンドで生成した編集結果
pub(crate) struct PendingBig {
    pub edit: BigEdit,
}

impl Win {
    /// `op` が行数の多い操作ならバックグラウンドで開始して true を返す(呼び出し側は何もしない)。そうでなければ false
    /// (UI スレッドで直接実行する)。バックグラウンドの置換・大量操作の実行中は受け付けず true を返す
    pub(crate) fn try_big(&mut self, op: BigOp) -> bool {
        let big = self
            .exec(|e, ctx| e.is_big(&op, ctx))
            .is_some_and(|(_, big)| big);
        if !big {
            return false;
        }
        let busy_job = matches!(
            self.bg,
            Some(BgJob {
                kind: BgKind::Replace | BgKind::Big(_),
                ..
            })
        );
        if busy_job || self.pending_big.is_some() || (op.edits() && !self.editor.editable()) {
            return true;
        }
        let Some((_, job)) = self.exec(|e, ctx| e.big_job(op.clone(), ctx)) else {
            return false;
        };
        let Some(columns) = self.gfx.as_ref().map(|g| g.columns.clone()) else {
            return false;
        };
        // バックグラウンド検索があれば中止する(新しい処理を開始する際は前の検索を中止する)
        self.abort_background();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let rx = self.spawn_bg("big", move || {
            BgResult::Big(Box::new(job.run(&columns, &flag)))
        });
        if op.edits() {
            self.editor.set_busy(true);
        }
        let status = working_text(&op);
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress: Arc::new(AtomicUsize::new(0)),
            kind: BgKind::Big(op),
            rx,
            canceling: false,
        });
        self.bg_status = Some(status.to_string());
        self.bg_tick = None;
        self.repaint_status();
        true
    }

    /// 切り取り・コピーした矩形テキストを矩形フラグ付きでクリップボードへ格納する。失敗時は通知を予約して false
    pub(crate) fn put_box_text(&mut self, text: &str) -> bool {
        let text = to_clipboard_eol_with(text, self.editor.doc.buffer.eol_mode());
        match self.clipboard.set_text_boxed(self.owner(), &text, true) {
            Ok(()) => true,
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::copy_failed(&e.to_string())));
                false
            }
        }
    }

    /// バックグラウンド処理の結果を受け取る(UI スレッド)。書き換えの場合、Undo 記録が上限を超えるなら適用前に確認する
    pub(crate) fn finish_big(&mut self, _op: BigOp, done: BigDone) {
        match done {
            BigDone::Canceled => {
                self.editor.set_busy(false);
                self.paint_all();
            }
            BigDone::Text(t) => {
                self.put_box_text(&t);
            }
            BigDone::Failed(e) => {
                self.editor.set_busy(false);
                self.notices
                    .push(Notice::Error(crate::editops::convert_error_text(e)));
                self.paint_all();
            }
            BigDone::NoEdit {
                text,
                after,
                clear_box,
            } => {
                self.editor.set_busy(false);
                if let Some(t) = text {
                    self.put_box_text(&t);
                }
                if let Some((before, out)) = self.exec(|e, _| e.apply_big_noedit(after, clear_box))
                {
                    self.after_command(before, out, true);
                }
            }
            BigDone::Edit(edit) => {
                // 切り取りは、コピーできなければ消さない
                if let Some(t) = &edit.text
                    && !self.put_box_text(t)
                {
                    self.editor.set_busy(false);
                    return;
                }
                if edit.too_big {
                    // 適用前に「この操作は元に戻せません」と確認する(ビジー状態は回答まで維持する)
                    self.pending_big = Some(PendingBig { edit: *edit });
                    self.notices.push(Notice::ConfirmBig);
                    return;
                }
                self.apply_big_edit(*edit);
            }
        }
    }

    /// バックグラウンドで生成した編集を適用する(1 Undo 単位)。後始末と再描画は通常の編集と同じ
    fn apply_big_edit(&mut self, edit: BigEdit) {
        self.editor.set_busy(false);
        if let Some((before, out)) = self.exec(|e, ctx| e.apply_big(edit, ctx)) {
            self.after_command(before, out, true);
        }
    }

    /// 確認結果に従って、バックグラウンドで生成した編集を適用または破棄する
    pub(crate) fn confirm_big(&mut self) {
        let Some(p) = self.pending_big.take() else {
            return;
        };
        if self.ask_no_undo() {
            // 元に戻せない(記録は捨ててある)
            self.apply_big_edit(p.edit);
        } else {
            self.editor.set_busy(false);
            self.paint_all();
        }
    }
}
