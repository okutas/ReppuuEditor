//! 開いているファイルが外部で書き換えられたかの監視(app 側)。
//!
//! ファイル属性(スタンプ)の読み取りはバックグラウンドスレッドで行い(UI スレッドでは属性を読まない)、結果は `UserEvent::Watch` で通知される。
//! 同時実行は 1 つ。検出後の扱い(落ち着くのを待つ・監視モード)の状態遷移は `reppuu_core` の `Watcher`。
//! 通知ダイアログは他の通知と同様に、イベント処理を抜けてから表示する(`Notice::FileUpdated`)。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    Gate, OnChange, POLL_INTERVAL, Seen, Verdict, WatchMode, Watcher, chosen, may_check, next_due,
    on_change,
};
use reppuu_platform::{DiskStamp, MessageButtons, MessageKind, UpdateChoice, UpdateDialogSpec};
use reppuu_view::strings;

use crate::app::{UserEvent, Win};
use crate::edit::Notice;
use crate::manual::{self, HelpDialog};

/// バックグラウンドで実行中の確認処理
struct CheckJob {
    /// 確認開始時点の文書エポック番号(不一致なら結果を破棄する)
    epoch: u64,
    /// 外部変更の確認か(偽なら書き込み可否だけを調べる処理)
    compare: bool,
    rx: Receiver<Checked>,
}

/// 確認結果
struct Checked {
    seen: Seen,
    /// 書き込み用に開けるか(調べなかった・調べられなかったときは None)
    writable: Option<bool>,
}

/// 外部変更監視のウィンドウごとの状態
pub(crate) struct WatchRun {
    /// 監視モードと、落ち着くのを待つ途中の状態
    pub watcher: Watcher,
    job: Option<CheckJob>,
    /// 結果通知を送信済みで未処理か
    wake_pending: Arc<AtomicBool>,
    /// 次に確認する時刻(確認中・確認不可の間は None または先送り)
    due: Option<Instant>,
    /// 文書切り替え・スタンプ更新のたびに増える番号
    epoch: u64,
}

impl Default for WatchRun {
    fn default() -> Self {
        Self {
            watcher: Watcher::default(),
            job: None,
            wake_pending: Arc::new(AtomicBool::new(false)),
            due: None,
            epoch: 0,
        }
    }
}

/// 通知ダイアログの指定(現在の言語)。`modified` は文書に変更があるか(あれば破棄される旨を 2 行目に書く)
pub(crate) fn update_spec(path: String, modified: bool) -> UpdateDialogSpec {
    UpdateDialogSpec {
        title: tr(Id::UpdateTitle).to_string(),
        path,
        body: tr(Id::UpdateBody).to_string(),
        note: if modified {
            tr(Id::UpdateDiscard).to_string()
        } else {
            String::new()
        },
        buttons: [
            Id::UpdateReload,
            Id::UpdateClose,
            Id::UpdateAutoReload,
            Id::UpdateNotifyOnly,
            Id::UpdateOff,
        ]
        .map(|id| tr(id).to_string()),
    }
}

impl Win {
    /// 確かめてよい状況か
    fn watch_gate(&self) -> Gate {
        let doc = &self.editor.doc;
        Gate {
            enabled: self.prefs.watch_updates,
            has_stamp: doc.path.is_some() && doc.disk.is_some(),
            mode_off: self.watch.watcher.mode == WatchMode::Off,
            loading: doc.is_loading() || !self.loader_idle(),
            saving: self.saver.is_some(),
            notice_pending: self.notices.is_pending(),
            job_running: self.watch.job.is_some(),
        }
    }

    /// 書き込み用に開けるかも調べるか(自分が押さえている間と、読み取り専用の属性がオンのときは調べない。
    /// 自分の押さえで開けないのを、上書き禁止と取り違えないため)
    fn should_probe_write(&self) -> bool {
        self.lock.hold.is_none() && !self.editor.doc.disk.is_some_and(|d| d.read_only)
    }

    /// 確認をバックグラウンドで開始する。`compare` は外部変更の確認、`probe` は書き込み可否の確認
    fn spawn_check(&mut self, compare: bool, probe: bool) -> bool {
        let Some(path) = self.editor.doc.path.clone() else {
            return false;
        };
        let (store, proxy, flag, key) = (
            self.file_store.clone(),
            self.proxy.clone(),
            self.watch.wake_pending.clone(),
            self.key,
        );
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            // 読めないときも、無いのと同じに扱う
            let seen = match store.disk_stamp(&path) {
                Ok(Some(stamp)) => Seen::Present(stamp),
                _ => Seen::Missing,
            };
            let writable = if probe && matches!(seen, Seen::Present(_)) {
                store.can_write(&path).ok()
            } else {
                None
            };
            let _ = tx.send(Checked { seen, writable });
            // 通知が未処理でなければ UI スレッドを起こす
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = proxy.send_event(UserEvent::Watch(key));
            }
        });
        self.watch.job = Some(CheckJob {
            epoch: self.watch.epoch,
            compare,
            rx,
        });
        true
    }

    /// 外部変更の確認をバックグラウンドで開始する(開始可能な状況でなければ false)
    pub(crate) fn watch_check_now(&mut self) -> bool {
        if !may_check(&self.watch_gate()) {
            return false;
        }
        let probe = self.should_probe_write();
        self.spawn_check(true, probe)
    }

    /// 書き込み可否だけをバックグラウンドで調べる(読込完了・保存完了・排他制御設定変更時)。
    /// 調べられない状況(読込中・保存中・他確認の途中・ロック保持中)では何もしない
    pub(crate) fn watch_probe_now(&mut self) {
        let doc = &self.editor.doc;
        if doc.path.is_none()
            || doc.is_loading()
            || !self.loader_idle()
            || self.saver.is_some()
            || self.watch.job.is_some()
            || !self.should_probe_write()
        {
            return;
        }
        self.spawn_check(false, true);
    }

    /// ウィンドウが前に来た: すぐ確かめる
    pub(crate) fn watch_on_focus(&mut self) {
        self.watch.due = None;
        if !self.watch_check_now() {
            self.watch.due = Some(Instant::now() + POLL_INTERVAL);
        }
    }

    /// 前面にある間の確認時刻が来ていれば確認する(`tick` から)
    pub(crate) fn watch_tick(&mut self, now: Instant) {
        if !self.focused || self.watch.due.is_none_or(|due| due > now) {
            return;
        }
        self.watch.due = None;
        if !self.watch_check_now() {
            // 確認できない状況(読込中・保存中・通知待ち)は少し先で再確認する
            self.watch.due = Some(now + POLL_INTERVAL);
        }
    }

    /// 次に起こしてほしい時刻(背面ウィンドウ・監視無効・Off モードのときは None)
    pub(crate) fn watch_next_wakeup(&self) -> Option<Instant> {
        if !self.focused || !self.prefs.watch_updates || self.watch.watcher.mode == WatchMode::Off {
            return None;
        }
        self.watch.due
    }

    /// 文書を差し替えた(読み込み・新規・開き直し)。同じファイルの再読み込み・開き直し(`keep_mode`)では監視モードを維持し、
    /// 別のファイルでは初期モード(確認)に戻る。ディスクスタンプは新しい文書が持つ
    pub(crate) fn watch_doc_replaced(&mut self, keep_mode: bool) {
        self.watch.epoch += 1;
        self.watch.job = None;
        self.watch.due = None;
        if keep_mode {
            self.watch.watcher.forget_progress();
        } else {
            self.watch.watcher.reset();
        }
    }

    /// 文書のディスクスタンプを記録した(読込完了・保存完了)。落ち着き待ち状態を破棄し、一定間隔で確認を始める
    pub(crate) fn watch_stamped(&mut self) {
        self.watch.epoch += 1;
        self.watch.job = None;
        self.watch.watcher.forget_progress();
        self.watch.due = Some(Instant::now() + POLL_INTERVAL);
        // 書き込み用に開けるかも、ここで調べる
        self.watch_probe_now();
    }

    /// 設定の「更新の監視」が変わった
    pub(crate) fn watch_setting_changed(&mut self) {
        self.watch.epoch += 1;
        self.watch.job = None;
        self.watch.watcher.forget_progress();
        self.watch.due = (self.prefs.watch_updates && self.focused).then(Instant::now);
    }

    /// バックグラウンド確認の結果を反映する
    pub(crate) fn pump_watch(&mut self) {
        self.watch.wake_pending.store(false, Ordering::Release);
        let Some(job) = self.watch.job.take() else {
            return;
        };
        let Checked { seen, writable } = match job.rx.try_recv() {
            Ok(checked) => checked,
            Err(TryRecvError::Empty) => {
                self.watch.job = Some(job);
                return;
            }
            Err(TryRecvError::Disconnected) => return,
        };
        let now = Instant::now();
        // 古い文書の結果は破棄する(新文書の確認はその文書のスタンプ記録時に始まる)
        if job.epoch != self.watch.epoch {
            return;
        }
        // 保存中は自分が書き込んでいるファイルを見てしまうため、結果を破棄して少し先で再確認する
        if self.saver.is_some() {
            self.watch.due = Some(now + POLL_INTERVAL);
            return;
        }
        // 書き込み用に開けるかの結果(確かめている間に押さえたなら、使わない)
        if let Some(writable) = writable
            && self.lock.hold.is_none()
        {
            self.lock.unwritable = !writable;
            self.refresh_forbidden();
        }
        if !job.compare {
            return;
        }
        let Some(known) = self.editor.doc.disk else {
            return;
        };
        let verdict = self.watch.watcher.on_seen(&known, seen);
        self.watch.due = Some(next_due(now, verdict, self.prefs.autoload_delay));
        match verdict {
            Verdict::Idle | Verdict::Recheck => {}
            // 読み取り専用の属性だけが変わった: 覚える印を替えて、上書き禁止の表示を合わせる
            Verdict::Restamp(stamp) => {
                self.editor.doc.disk = Some(stamp);
                self.refresh_forbidden();
            }
            Verdict::Gone => {
                let path = self
                    .editor
                    .doc
                    .path
                    .as_deref()
                    .map(|p| p.display().to_string());
                self.show_status_notice(trf(
                    Id::FileMissingNotice,
                    &[path.as_deref().unwrap_or_default()],
                ));
            }
            Verdict::Changed(stamp) => self.on_external_change(stamp),
        }
    }

    /// 外部での書き換えに気づいて落ち着いた。監視の形で扱う
    fn on_external_change(&mut self, stamp: DiskStamp) {
        let epoch = self.watch.epoch;
        match on_change(self.watch.watcher.mode, self.has_unsaved_input()) {
            OnChange::Ask => self.notices.push(Notice::FileUpdated { epoch, stamp }),
            OnChange::Reload => self.reload_for_update(),
            OnChange::NotifyOnly => {
                self.editor.doc.disk = Some(stamp);
                self.show_status_notice(trf(
                    Id::FileUpdatedNotice,
                    &[self.settings.local_clock().as_str()],
                ));
            }
            OnChange::Ignore => {}
        }
    }

    /// 今の文字コードのまま、確認を出さずにファイルを読み直す(キャレットとブックマークは持ち越す)
    pub(crate) fn reload_for_update(&mut self) {
        if self.saver.is_some() || self.editor.doc.is_loading() {
            return;
        }
        let Some(path) = self.editor.doc.path.clone() else {
            return;
        };
        let code = self.editor.doc.code;
        self.reload_now(&path, code);
    }

    /// 通知ダイアログを表示して、選択された対応を行う(イベント処理を抜けてから)
    pub(crate) fn update_dialog_flow(&mut self, epoch: u64, stamp: DiskStamp) {
        // 通知を予約した後に文書が切り替わっていたら表示しない
        if epoch != self.watch.epoch {
            return;
        }
        let Some(path) = self
            .editor
            .doc
            .path
            .as_ref()
            .map(|p| p.display().to_string())
        else {
            return;
        };
        let spec = update_spec(path, self.has_unsaved_input());
        let answer = manual::with_dialog(HelpDialog::ExternalChange, || {
            self.update_dialog.show_update(self.owner(), &spec)
        });
        let choice = match answer {
            Ok(choice) => choice,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                UpdateChoice::Close
            }
        };
        // 再読み込みしない場合は新しいスタンプを記録し、同じ変更で重複通知しない
        let chosen = chosen(choice, self.watch.watcher.mode);
        self.watch.watcher.mode = chosen.mode;
        if chosen.reload {
            self.reload_for_update();
        } else {
            self.editor.doc.disk = Some(stamp);
        }
        self.watch.due = Some(Instant::now() + POLL_INTERVAL);
    }

    /// 上書き保存の前に、書き出す先が外部で書き換えられていた: 続けるか確かめる(保存のスレッドは答えを待っている)
    pub(crate) fn overwrite_changed_confirm(&mut self) {
        if self.saver.is_none() {
            return;
        }
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::OkCancelDefaultCancel,
            strings::confirm_title(),
            tr(Id::ConfirmOverwriteChanged),
        );
        let Some(job) = &self.saver else {
            return;
        };
        let proceed = matches!(answer, Ok(reppuu_platform::MessageResult::Ok));
        job.handle.answer(if proceed {
            reppuu_core::SaveAnswer::Continue
        } else {
            reppuu_core::SaveAnswer::Stop
        });
    }

    /// 保存を始めるときに、書く前に比べる印(上書き保存のときだけ。設定が「更新の監視」でなければ比べない)
    pub(crate) fn expected_stamp_for_save(&self, path: &std::path::Path) -> Option<DiskStamp> {
        if !self.prefs.watch_updates || self.watch.watcher.mode == WatchMode::Off {
            return None;
        }
        let doc = &self.editor.doc;
        if doc.path.as_deref() != Some(path) {
            return None;
        }
        doc.disk
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/watch/tests.rs"]
mod tests;
