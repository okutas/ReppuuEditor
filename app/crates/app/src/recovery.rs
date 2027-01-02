//! 異常終了に備えた自動退避書き出しと、次回起動時の復元(app 側)。
//!
//! 未保存文書の本文コピー(チャンク共有のため軽量)を取得し、バックグラウンドスレッドで復元用フォルダへ書き出す。
//! 結果は `UserEvent::Recovery` で通知される。同時実行は 1 件。タイミング判定は `reppuu_core::next_write_at`(時刻を引数に取る関数)。
//! 次回起動時は最初のウィンドウ生成後に保存先をバックグラウンドで走査し(`Hub`)、見つかった組をユーザーへ確認してから `open_recovered` で開く。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    Found, ProcessId, RecoveryInfo, WriteBasis, next_write_at, remove_pair, rewrite_info,
    slot_name, unix_now, write_due, write_pair,
};
use reppuu_platform::{MessageButtons, MessageKind, MessageResult};
use reppuu_view::strings;

use crate::app::{HubRequest, UserEvent, Win};
use crate::recent::RestoreTarget;

/// バックグラウンドで実行中の書き出しジョブ
struct WriteJob {
    rx: Receiver<std::io::Result<()>>,
    /// 書き出し開始時の本文世代(`Win::generation`)
    generation: u64,
    /// 書き出す本文ファイルの連番
    seq: u64,
    /// キャンセルフラグ(削除時に立てる。書き出し完了後でも出力した組を削除する)
    cancel: Arc<AtomicBool>,
}

/// 復元用書き出しのウィンドウごとの状態
pub(crate) struct RecoveryRun {
    /// 保存先ディレクトリ(設定未使用時は None)
    dir: Option<PathBuf>,
    /// このプロセス ID
    owner: ProcessId,
    /// 書き出し済み(または書き出し中)のスロット名
    slot: Option<String>,
    /// 最後に観測した本文世代と、書き出し済み世代
    seen_generation: u64,
    written_generation: Option<u64>,
    /// 本文ファイル連番: 最後に払い出した番号(書き出しごとに加算)と、書き出し完了済みの番号
    last_seq: u64,
    written_seq: Option<u64>,
    /// 最終編集時刻と前回書き出し開始時刻
    last_edit: Option<Instant>,
    last_write: Option<Instant>,
    job: Option<WriteJob>,
    /// 完了通知が送信済みで未処理か
    wake_pending: Arc<AtomicBool>,
    /// 書き出し中に削除要求が来た(完了後に削除する)
    remove_after_job: bool,
    /// 復元した文書か(保存または変更破棄までタイトルに印を出す)
    pub(crate) recovered: bool,
    /// 読み込み中の復元文書スロット(読み込み完了後に引き継ぐ)
    adopt: Option<Found>,
}

impl RecoveryRun {
    pub(crate) fn new(dir: Option<PathBuf>, owner: ProcessId) -> Self {
        Self {
            dir,
            owner,
            slot: None,
            seen_generation: 0,
            written_generation: None,
            last_seq: 0,
            written_seq: None,
            last_edit: None,
            last_write: None,
            job: None,
            wake_pending: Arc::new(AtomicBool::new(false)),
            remove_after_job: false,
            recovered: false,
            adopt: None,
        }
    }
}

impl Win {
    /// 書き出し可能な状態か(設定有効かつ保存先あり)
    fn recovery_on(&self) -> bool {
        self.recovery.dir.is_some() && self.prefs.recovery
    }

    /// 書き出しタイミング判定用の現在状態
    fn write_basis(&self) -> WriteBasis {
        let doc = &self.editor.doc;
        WriteBasis {
            modified: doc.modified,
            busy: doc.is_loading()
                || !self.loader_idle()
                || self.saver.is_some()
                || self.recovery.job.is_some(),
            dirty: self.recovery.written_generation != Some(self.generation),
            last_edit: self.recovery.last_edit,
            last_write: self.recovery.last_write,
            len: doc.buffer.len_bytes() as u64,
        }
    }

    /// 次回の起床予定時刻(書き出し対象外の状況では None)
    pub(crate) fn recovery_next_wakeup(&self) -> Option<Instant> {
        if !self.recovery_on() {
            return None;
        }
        next_write_at(&self.write_basis())
    }

    /// イベント処理後: 編集を検出して時刻を記録し、書き出しタイミングなら開始する。
    /// 未変更(保存済み状態に戻った)にもかかわらずスロットが残っていれば削除する
    pub(crate) fn recovery_tick(&mut self, now: Instant) {
        if self.generation != self.recovery.seen_generation {
            self.recovery.seen_generation = self.generation;
            self.recovery.last_edit = Some(now);
        }
        let doc = &self.editor.doc;
        if self.recovery.slot.is_some()
            && !doc.modified
            && !doc.is_loading()
            && self.loader_idle()
            && self.saver.is_none()
            && self.recovery.adopt.is_none()
        {
            self.recovery_remove();
            return;
        }
        if !self.recovery_on() {
            return;
        }
        if write_due(&self.write_basis(), now) {
            self.recovery_start_write(now);
        }
    }

    /// スロットに記録するメタ情報(本文サイズは書き込み時に設定)
    fn recovery_info(&self) -> RecoveryInfo {
        let doc = &self.editor.doc;
        let (line, col) = self.caret_char_pos();
        RecoveryInfo {
            path: doc.path.clone(),
            code: doc.code,
            bom: doc.bom,
            eol: doc.input_eol,
            eol_mode: doc.buffer.eol_mode(),
            type_id: self.doc_type.id.clone(),
            type_temp: self.doc_type.temp,
            caret_line: line,
            caret_col: col as usize,
            written: unix_now(),
            owner: self.recovery.owner,
            disk: doc.disk,
            body_len: 0,
            seq: 0,
        }
    }

    /// バックグラウンドで書き出しを開始する
    fn recovery_start_write(&mut self, now: Instant) {
        let Some(dir) = self.recovery.dir.clone() else {
            return;
        };
        let slot = self
            .recovery
            .slot
            .clone()
            .unwrap_or_else(|| slot_name(self.recovery.owner, self.key.0));
        self.recovery.last_seq += 1;
        let seq = self.recovery.last_seq;
        let prev_seq = self.recovery.written_seq;
        let info = RecoveryInfo {
            seq,
            ..self.recovery_info()
        };
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (proxy, flag, key) = (
            self.proxy.clone(),
            self.recovery.wake_pending.clone(),
            self.key,
        );
        {
            let (slot, cancel) = (slot.clone(), cancel.clone());
            std::thread::spawn(move || {
                let result = write_pair(&dir, &slot, &snapshot, &info, prev_seq, &cancel);
                let _ = tx.send(result);
                // 未処理の通知が無ければ UI スレッドを起こす
                if !flag.swap(true, Ordering::AcqRel) {
                    let _ = proxy.send_event(UserEvent::Recovery(key));
                }
            });
        }
        self.recovery.slot = Some(slot);
        self.recovery.last_write = Some(now);
        self.recovery.job = Some(WriteJob {
            rx,
            generation: self.generation,
            seq,
            cancel,
        });
    }

    /// バックグラウンド書き出しの結果を反映する
    pub(crate) fn pump_recovery(&mut self) {
        self.recovery.wake_pending.store(false, Ordering::Release);
        let Some(job) = self.recovery.job.take() else {
            return;
        };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                self.recovery.job = Some(job);
                return;
            }
            Err(TryRecvError::Disconnected) => {
                Err(std::io::Error::other("書き出しのスレッドが終わった"))
            }
        };
        match result {
            Ok(()) if !job.cancel.load(Ordering::Relaxed) => {
                self.recovery.written_generation = Some(job.generation);
                self.recovery.written_seq = Some(job.seq);
            }
            Ok(()) => {}
            Err(_) => {
                // 即座に再試行せず少し待つ(ディスク容量不足時のビジーループ防止)
                self.recovery.last_edit = Some(Instant::now());
            }
        }
        if self.recovery.remove_after_job {
            self.recovery.remove_after_job = false;
            self.recovery_remove();
        }
    }

    /// 現在文書のスロットを削除する(書き出し中ならキャンセルし、完了後に削除する)
    fn recovery_remove(&mut self) {
        self.recovery.written_generation = None;
        self.recovery.written_seq = None;
        if let Some(job) = &self.recovery.job {
            job.cancel.store(true, Ordering::Relaxed);
            self.recovery.remove_after_job = true;
            return;
        }
        if let (Some(dir), Some(slot)) = (&self.recovery.dir, self.recovery.slot.take()) {
            remove_pair(dir, &slot);
        }
        self.recovery.slot = None;
    }

    /// 文書差し替え・保存完了時: スロットを削除し、復元済みフラグも解除する
    pub(crate) fn recovery_doc_replaced(&mut self) {
        self.recovery_remove();
        self.recovery.recovered = false;
        self.recovery.adopt = None;
        self.recovery.last_edit = None;
        self.recovery.last_write = None;
        self.recovery.seen_generation = self.generation;
    }

    /// 保存完了(自動保存を含む): スロットを削除する。タイトルの「(復元)」はこの後の `update_title` で外れる
    pub(crate) fn recovery_saved(&mut self) {
        self.recovery_remove();
        self.recovery.recovered = false;
        self.recovery.last_write = None;
    }

    /// ウィンドウクローズ: スロットを削除する(正常終了時は残さない)。書き出し中ならキャンセルして後始末を委ねる
    pub(crate) fn recovery_close(&mut self) {
        if let Some(job) = &self.recovery.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let (Some(dir), Some(slot)) = (&self.recovery.dir, self.recovery.slot.take()) {
            remove_pair(dir, &slot);
        }
    }

    /// 「異常終了に備えて書き出す」設定が変更された。無効化されたら既存スロットを削除する
    pub(crate) fn recovery_setting_changed(&mut self) {
        if !self.prefs.recovery {
            self.recovery_remove();
        }
    }

    // ---- 次回起動時の復元 ----

    /// 見つかった復元スロットを復元するか確認する(はい・いいえ・キャンセル)。
    /// はい: ハブへ依頼して順に開く。いいえ: 削除する。キャンセル: 何もしない(次回起動時に再確認)
    pub(crate) fn recover_ask(&mut self, found: Vec<Found>) {
        let message = if found.len() == 1 {
            tr(Id::RecoverAskOne).to_string()
        } else {
            trf(Id::RecoverAsk, &[&found.len().to_string()])
        };
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNoCancel,
            strings::confirm_title(),
            &message,
        );
        match answer {
            Ok(MessageResult::Yes) => self.requests.push(HubRequest::Recover(found)),
            Ok(MessageResult::No) => {
                // 削除はバックグラウンドで行う(巨大スロットでも UI を止めない)
                std::thread::spawn(move || {
                    for f in &found {
                        f.remove();
                    }
                });
            }
            _ => {}
        }
    }

    /// 見つかったスロットを未保存文書として開く(ハブが対象ウィンドウを決定して呼ぶ)。
    /// 本文はバックグラウンドで読み込み、元パス・文字コード・BOM・改行コード・タイプ・キャレット位置を復元する。
    /// 読み込み完了時(`recovery_on_loaded`)に未保存マーク・元ファイルスタンプ・タイトル印を適用し、スロットを引き継ぐ
    pub(crate) fn open_recovered(&mut self, found: Found) {
        let info = found.info.clone();
        let target = RestoreTarget {
            line: info.caret_line,
            col: u32::try_from(info.caret_col).unwrap_or(u32::MAX),
            top_line: None,
        };
        self.open_internal(
            &found.body(),
            info.path.clone(),
            info.code,
            info.bom,
            info.eol_mode,
            Some(target),
        );
        self.restore_type(&info.type_id, info.type_temp);
        self.recovery.adopt = Some(found);
    }

    /// 復元文書の読み込み完了: 入力改行コードと元ファイルスタンプを復元し、未保存文書として扱う。
    /// スロットはオーナーをこのプロセスへ書き換えて引き継ぐ(保存または変更破棄時に削除する)
    pub(crate) fn recovery_on_loaded(&mut self) {
        let Some(found) = self.recovery.adopt.take() else {
            return;
        };
        let info = found.info.clone();
        let doc = &mut self.editor.doc;
        doc.input_eol = info.eol;
        // 保持するディスクスタンプは書き出し時点の元ファイルのもの(以降の変更は外部変更として検出する)
        doc.disk = info.disk;
        self.editor.mark_unsaved();
        self.recovery.recovered = true;
        self.recovery.slot = Some(found.slot.clone());
        self.recovery.seen_generation = self.generation;
        self.recovery.written_generation = Some(self.generation);
        // 引き継いだ本文ファイルの連番から継続する(次回書き出しでこの本文を削除する)
        self.recovery.last_seq = info.seq;
        self.recovery.written_seq = Some(info.seq);
        let mine = RecoveryInfo {
            owner: self.recovery.owner,
            ..info
        };
        // メタ情報書き換えに失敗しても復元自体は続行する
        rewrite_info(&found.dir, &found.slot, &mine, &AtomicBool::new(false)).ok();
        self.update_title();
    }
}
