//! 上書き禁止状態の検出とファイル排他制御(ロック)。
//!
//! 上書き禁止: ファイルの読み取り専用属性がオン(ディスク情報から判定)、または書き込み用に開けない(バックグラウンド確認で検出)。
//! 排他制御: 文書を開いている間、ファイルをロックする(`FileStore::hold`)。ロック中は書き込み可否の試行を行わない
//! (自身のロックによる失敗を上書き禁止と誤認しないため)。保存時は置換直前にロックを解放し、
//! 保存後に再取得する(保存スレッドが行い、結果を `SaveEvent::Hold` で返す)。

use reppuu_config::{Id, tr, trf};
use reppuu_platform::{FileHold, MessageButtons, MessageKind, MessageResult, ShareMode};
use reppuu_view::strings;

use crate::app::Win;
use crate::edit::Notice;

/// 上書き禁止状態とファイルロックのウィンドウごとの状態
#[derive(Default)]
pub(crate) struct LockState {
    /// 現在ロック中のハンドル(未ロックなら None)
    pub hold: Option<Box<dyn FileHold>>,
    /// 書き込み用に開けなかった(バックグラウンド確認またはロック取得の失敗)
    pub unwritable: bool,
    /// 上書き禁止か(読み取り専用属性または `unwritable`)。タイトル表示と編集可否に使う
    forbidden: bool,
}

impl LockState {
    /// タイトルに「(上書き禁止)」を付けるか
    pub(crate) fn forbidden_for_title(&self) -> bool {
        self.forbidden
    }
}

/// 上書き禁止か: ファイルの読み取り専用の属性がオン、または書き込み用に開けない
pub(crate) fn is_forbidden(read_only_attr: bool, unwritable: bool) -> bool {
    read_only_attr || unwritable
}

/// 上書き禁止のとき、設定が「編集禁止にする」なら本文を書き換えられない(ビューモードとは別の理由)
pub(crate) fn edit_locked(uneditable_setting: bool, forbidden: bool) -> bool {
    uneditable_setting && forbidden
}

/// 現在の文書をロックする共有モード。設定が「しない」、ビューモード、無題、読み込み中、読み取り専用属性の場合はロックしない
pub(crate) fn hold_policy(
    mode: ShareMode,
    view_mode: bool,
    has_path: bool,
    loading: bool,
    read_only_attr: bool,
) -> Option<ShareMode> {
    let skip = mode == ShareMode::None || view_mode || !has_path || loading || read_only_attr;
    (!skip).then_some(mode)
}

/// 保存後に保存先をロックする共有モード(設定が「しない」またはビューモードの場合はロックしない)
pub(crate) fn hold_policy_after_save(mode: ShareMode, view_mode: bool) -> Option<ShareMode> {
    (mode != ShareMode::None && !view_mode).then_some(mode)
}

impl Win {
    /// 上書き禁止の文書か
    pub(crate) fn overwrite_forbidden(&self) -> bool {
        self.lock.forbidden
    }

    /// 上書き禁止状態を再評価する。変化があればタイトルを更新し、編集可否も同期する
    pub(crate) fn refresh_forbidden(&mut self) {
        let forbidden = is_forbidden(
            self.editor.doc.disk.is_some_and(|d| d.read_only),
            self.lock.unwritable,
        );
        if forbidden != self.lock.forbidden {
            self.lock.forbidden = forbidden;
            self.update_title();
        }
        self.sync_read_only();
    }

    /// 編集を受け付けない状態を合わせる。ビューモードか、設定が「上書き禁止検出時は編集禁止にする」で上書き禁止のとき
    pub(crate) fn sync_read_only(&mut self) {
        let read_only = self.view_mode || self.file_edit_locked();
        self.editor.set_read_only(read_only);
    }

    /// 上書き禁止のため、編集を受け付けないか(設定が「編集禁止にする」のとき。ビューモードは別)
    pub(crate) fn file_edit_locked(&self) -> bool {
        edit_locked(self.prefs.uneditable_if_unwritable, self.lock.forbidden)
    }

    /// 文書差し替え時の初期化: ロックを解放し、上書き禁止状態をリセットする(新文書の判定は読み込み完了時に行う)
    pub(crate) fn lock_doc_replaced(&mut self) {
        self.lock.hold = None;
        self.lock.unwritable = false;
        self.lock.forbidden = false;
    }

    /// 現在の文書に適用するロックの共有モード(ロックしない条件なら None)。
    /// 無題・読み取り専用属性・ビューモード・読み込み中の文書はロックしない
    pub(crate) fn hold_mode(&self) -> Option<ShareMode> {
        let doc = &self.editor.doc;
        hold_policy(
            self.prefs.share_mode,
            self.view_mode,
            doc.path.is_some(),
            doc.is_loading(),
            doc.disk.is_some_and(|d| d.read_only),
        )
    }

    /// 保存後に保存先へ適用するロックの共有モード(保存済み文書はビューモード・読み取り専用属性ではない前提で判定)
    pub(crate) fn hold_mode_after_save(&self) -> Option<ShareMode> {
        hold_policy_after_save(self.prefs.share_mode, self.view_mode)
    }

    /// ロックを再取得する(既存ロックを解放してから設定と文書に応じて取得)。失敗時は上書き禁止とし、
    /// 「ロックできませんでした」を通知してロックなしで続行する。ロック不要な条件では解放のみ行う
    pub(crate) fn acquire_hold(&mut self) {
        self.lock.hold = None;
        if let Some(mode) = self.hold_mode()
            && let Some(path) = self.editor.doc.path.clone()
        {
            match self.file_store.hold(&path, mode) {
                Ok(hold) => {
                    self.lock.hold = Some(hold);
                    // 書き込み用に開けた
                    self.lock.unwritable = false;
                }
                // 元ファイルが存在しない文書(復元元のファイルが削除済みなど)は新規文書と同様にロックしない
                Err(_) if !path.exists() => {
                    self.lock.unwritable = false;
                }
                Err(_) => {
                    self.lock.unwritable = true;
                    self.notices.push(Notice::LockFailed {
                        path: path.display().to_string(),
                        mode,
                    });
                }
            }
        }
        self.refresh_forbidden();
    }

    /// 排他制御設定またはビューモード変更時: ロックを再取得し、未ロックなら書き込み可否も再検査する
    pub(crate) fn lock_refresh(&mut self) {
        self.acquire_hold();
        if self.lock.hold.is_none() {
            self.watch_probe_now();
        }
    }

    /// 保存バックグラウンドスレッドから返ったロック結果を受け取る
    pub(crate) fn take_hold_outcome(
        &mut self,
        outcome: reppuu_core::HoldOutcome,
        path: &std::path::Path,
        saved: bool,
    ) {
        // 別名保存に失敗した場合は、既存文書のロックをそのまま維持する
        if saved || self.lock.hold.is_none() {
            self.lock.hold = outcome.hold;
        }
        if self.lock.hold.is_some() {
            self.lock.unwritable = false;
        }
        if outcome.failed {
            // ロック再取得に失敗(保存先文書は書き込み不可として扱う)
            self.lock.unwritable = true;
            self.notices.push(Notice::LockFailed {
                path: path.display().to_string(),
                mode: self.prefs.share_mode,
            });
        }
    }

    /// 「ロックできませんでした」のエラー通知
    pub(crate) fn lock_failed_notice(&mut self, path: &str, mode: ShareMode) {
        let mode_text = match mode {
            ShareMode::DenyReadWrite => tr(Id::LockModeDenyReadWrite),
            _ => tr(Id::LockModeDenyWrite),
        };
        let _ = self.message_box.show(
            self.owner(),
            MessageKind::Error,
            MessageButtons::Ok,
            strings::error_title(),
            &trf(Id::LockFailed, &[path, mode_text]),
        );
    }

    /// 上書き禁止の文書を上書き保存しようとしたとき、書く前に尋ねる。名前を付けて保存へ進むなら true
    pub(crate) fn confirm_read_only_save(&mut self) -> bool {
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNo,
            strings::confirm_title(),
            tr(Id::ConfirmSaveReadOnly),
        );
        matches!(answer, Ok(MessageResult::Yes))
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/lock/tests.rs"]
mod tests;
