//! 自動保存(app 側)。
//!
//! 指定間隔(分)ごとに、変更のある文書を通常の上書き保存と同じ経路で保存する。間隔の判定は
//! `reppuu_core::autosave_step`(時刻を引数に取る関数)。間隔は文書ごとに、開いた・読み直した・保存した・見送った
//! 時刻から計測する。ダイアログが必要な場面(外部変更・失われる文字・バックアップの確認と失敗・改行混在)では
//! ダイアログを出さずに見送り、ステータスバーに通知する。

use std::time::Instant;

use reppuu_config::{Id, tr, trf};
use reppuu_core::{AutosaveBasis, AutosaveStep, autosave_step};

use crate::app::Win;
use crate::dialogs::SaveChoice;

/// ウィンドウごとの自動保存状態
pub(crate) struct AutosaveRun {
    /// 間隔の計測開始時刻
    pub since: Instant,
}

impl Default for AutosaveRun {
    fn default() -> Self {
        Self {
            since: Instant::now(),
        }
    }
}

/// 自動保存可否を判定するための、文書とウィンドウの現在状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// 変更がある
    pub modified: bool,
    /// パスがある(無題ではない)
    pub has_path: bool,
    /// ビューモード
    pub view_mode: bool,
    /// 上書き禁止
    pub forbidden: bool,
    /// 読み込み中
    pub loading: bool,
    /// 保存中
    pub saving: bool,
    /// 未処理の通知が残っている(ダイアログ処理中)
    pub notices_pending: bool,
    /// 終了処理中
    pub closing: bool,
}

/// 自動保存対象か: 変更あり・パスあり、かつビューモード・上書き禁止・読み込み中・保存中・通知処理中・終了処理中のいずれでもない
pub(crate) fn autosave_eligible(c: &Candidate) -> bool {
    c.modified
        && c.has_path
        && !c.view_mode
        && !c.forbidden
        && !c.loading
        && !c.saving
        && !c.notices_pending
        && !c.closing
}

impl Win {
    /// 間隔をリセットする(開いた・読み直した・保存した・見送った・設定変更時)
    pub(crate) fn autosave_rebase(&mut self) {
        self.autosave.since = Instant::now();
    }

    /// 自動保存タイミング判定用の現在状態
    fn autosave_basis(&self) -> AutosaveBasis {
        let doc = &self.editor.doc;
        let eligible = autosave_eligible(&Candidate {
            modified: doc.modified,
            has_path: doc.path.is_some(),
            view_mode: self.view_mode,
            forbidden: self.overwrite_forbidden(),
            loading: doc.is_loading() || !self.loader_idle(),
            saving: self.saver.is_some(),
            notices_pending: self.notices.is_pending(),
            closing: self.exit_requested,
        });
        AutosaveBasis {
            enabled: self.prefs.autosave,
            minutes: self.prefs.autosave_minutes,
            since: self.autosave.since,
            eligible,
        }
    }

    /// 次回の起床予定時刻(自動保存無効時は None)
    pub(crate) fn autosave_next_wakeup(&self) -> Option<Instant> {
        match autosave_step(&self.autosave_basis(), Instant::now()) {
            AutosaveStep::Wait(t) => Some(t),
            _ => None,
        }
    }

    /// イベント処理後: 間隔に達していれば保存する(対象外なら計測をリセットするのみ)
    pub(crate) fn autosave_tick(&mut self, now: Instant) {
        match autosave_step(&self.autosave_basis(), now) {
            AutosaveStep::Save => {
                self.autosave.since = now;
                self.start_autosave();
            }
            AutosaveStep::Rebase => self.autosave.since = now,
            AutosaveStep::Idle | AutosaveStep::Wait(_) => {}
        }
    }

    /// 上書き保存を開始する。改行混在の確認が必要な場合は開始せず見送る
    fn start_autosave(&mut self) {
        let doc = &self.editor.doc;
        let Some(path) = doc.path.clone() else {
            return;
        };
        let options = SaveChoice {
            code: doc.code,
            bom: doc.bom,
            eol: None,
        };
        if self.tview().confirm_mixed_eol && doc.eol_counts().is_mixed() {
            self.autosave_skipped(Id::AutosaveReasonMixedEol);
            return;
        }
        self.start_save_inner(path, None, options, true);
    }

    /// 自動保存を見送った旨をステータスバーに通知する
    pub(crate) fn autosave_skipped(&mut self, reason: Id) {
        self.show_status_notice(trf(Id::AutosaveSkipped, &[tr(reason)]));
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/autosave/tests.rs"]
mod tests;
