//! 表示行数のバックグラウンド再計算。読み込み・保存・検索と同じく、ワーカースレッド + キャンセル用 `AtomicBool` +
//! `UserEvent` による UI スレッド起床で動作する。同時実行は 1 ジョブ。
//!
//! 結果はブロック番号で適用する(`RowIndex::apply_result`)。編集は変更したブロックの番号のみ更新するため、
//! 未編集ブロックの計算結果は編集中でも破棄されない。インデックス再構築時(折り返し桁変更など)は
//! キャンセルして `epoch` 不一致の結果を破棄する。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use reppuu_core::{LongWrap, RowLayout};
use reppuu_view::{Work, count_block_with};

use crate::app::{PUMP_BUDGET, UserEvent, Win};

/// 1 回のジョブに渡すブロック数の上限
const WORK_MAX: usize = 1 << 20;
/// スクロールバー用に長い行の表示行数を見積もる対象(長い行数がこの値以下の文書のみ)
const LONG_EST_MAX_LINES: usize = 16;
/// 1 回の `kick_row_job` で見積もる長い行の件数
const LONG_EST_PER_CALL: usize = 4;

/// バックグラウンドから UI スレッドへ届くメッセージ
pub(crate) enum RowMsg {
    /// ブロック 1 件の計算結果。`wraps` は区間数の多い長い行の完成済み折り返し情報(行頭位置, シリアル, 情報)
    Block {
        epoch: u64,
        id: u64,
        rows: u64,
        wraps: Vec<(usize, u64, Arc<LongWrap>)>,
    },
    /// ジョブ完了(キャンセルを含む)
    Done,
}

/// 実行中の再計算ジョブ
pub(crate) struct RowJob {
    pub cancel: Arc<AtomicBool>,
    pub rx: Receiver<RowMsg>,
}

impl Win {
    /// 未計算ブロック内の長い行について表示行数の推定値をインデックスへ登録する(縦スクロールバーの範囲とつまみドラッグが、
    /// 集計完了前でも長い行の中で動くようにするため)。長い行が少ない文書のみ対象(多い場合は平均値のまま)。
    /// UI スレッド負荷を抑えるため 1 回あたりの見積もり行数を制限する(`rows_in_line` は保存済み情報の近傍のみ走査)
    fn note_long_estimates(&mut self) {
        let Some(gfx) = self.gfx.as_ref() else { return };
        let buf = &self.editor.doc.buffer;
        let longs = buf.long_index().lines();
        if longs.is_empty() || longs.len() > LONG_EST_MAX_LINES {
            return;
        }
        let lines: Vec<usize> = longs.iter().map(|l| buf.line_of(l.start())).collect();
        let rules = self.rows.rules().clone();
        let layout =
            RowLayout::with_estimate(buf, &gfx.columns, self.rows.spec()).with_rules(&rules);
        self.rows
            .note_long_lines(&layout, &lines, LONG_EST_PER_CALL);
    }

    /// 実行中の再計算ジョブをキャンセルして破棄する(結果は適用しない)
    pub(crate) fn cancel_row_job(&mut self) {
        if let Some(job) = self.row_job.take() {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 折り返し有効時、未計算ブロックがあり再計算ジョブが未起動なら開始する。
    /// 本文のコピー(チャンク共有)は UI スレッド上で取得する
    pub(crate) fn kick_row_job(&mut self) {
        let spec = self.rows.spec();
        if !spec.is_on() {
            return;
        }
        self.note_long_estimates();
        if self.row_job.is_some() || !self.rows.has_pending() {
            return;
        }
        let Some(gfx) = self.gfx.as_ref() else { return };
        let work: Vec<Work> = self.rows.pending_work(WORK_MAX);
        if work.is_empty() {
            return;
        }
        let epoch = self.rows.epoch();
        let buf = self.editor.doc.buffer.clone();
        let columns = gfx.columns.clone();
        let rules = self.rows.rules().clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (proxy, flag, key) = (self.proxy.clone(), self.row_wake_pending.clone(), self.key);
        let c = cancel.clone();
        let wake = move || {
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = proxy.send_event(UserEvent::RowCount(key));
            }
        };
        std::thread::spawn(move || {
            let stop = || c.load(Ordering::Acquire);
            for w in work {
                if stop() {
                    break;
                }
                match count_block_with(&buf, &columns, spec, &rules, w.first_line, w.lines, &stop) {
                    Some(r) => {
                        let msg = RowMsg::Block {
                            epoch,
                            id: w.id,
                            rows: r.rows,
                            wraps: r.wraps,
                        };
                        if tx.send(msg).is_err() {
                            return;
                        }
                        wake();
                    }
                    None => break,
                }
            }
            let _ = tx.send(RowMsg::Done);
            wake();
        });
        self.row_job = Some(RowJob { cancel, rx });
    }

    /// バックグラウンド再計算の結果を反映する(時間上限まで処理し、残りは次の通知で続行)
    pub(crate) fn pump_rowcount(&mut self) {
        self.row_wake_pending.store(false, Ordering::Release);
        let started = Instant::now();
        let (mut changed, mut done, mut more) = (false, false, false);
        let mut hint = 0usize;
        // 長い行の折り返し情報が保存されたか(正確な位置が確定するため先頭表示行をバイト位置で再設定する)と、
        // 保存前の先頭表示行のバイト位置
        let mut wrap_stored = false;
        let mut top_before: Option<Option<usize>> = None;
        while let Some(job) = &self.row_job {
            if started.elapsed() > PUMP_BUDGET {
                more = true;
                break;
            }
            match job.rx.try_recv() {
                Ok(RowMsg::Block {
                    epoch,
                    id,
                    rows,
                    wraps,
                }) => {
                    if self.rows.apply_result(epoch, id, rows, &mut hint) {
                        changed = true;
                        // 完成した長い行の折り返し情報を、シリアル番号が一致する場合のみ本文へ保存する
                        if !wraps.is_empty() && top_before.is_none() {
                            top_before = Some(self.viewport_top_byte());
                        }
                        for (start, serial, w) in wraps {
                            wrap_stored |= self.editor.doc.buffer.set_long_wrap(start, serial, w);
                        }
                    }
                }
                Ok(RowMsg::Done) | Err(TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if more && !self.row_wake_pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::RowCount(self.key));
        }
        if done {
            self.row_job = None;
            // 実行中に増えた未計算ブロック(編集・読み込み)があれば続けて開始する
            self.kick_row_job();
        }
        // 集計した表示行数でミニマップの単位行と論理行の対応が確定するためキャッシュを再構築する
        if changed || wrap_stored {
            self.minimap_invalidate();
        }
        // 行番号を表示行単位で出す場合、表示行数確定で桁数が変わり得る(変化時は全体を再描画。
        // 右端折り返し時は桁数変化で折り返し桁も変わるためインデックスを再計算する)
        if changed && self.row_numbers() {
            let digits = self.grown_digits();
            if digits != self.digits {
                self.digits = digits;
                self.sync_wrap();
                self.clamp_viewport();
                self.paint_all();
                return;
            }
        }
        if wrap_stored {
            // 計算完了した長い行は推定値だった位置が正確になる。先頭表示行はバイト位置を保って再設定し、
            // 折り返し位置のずれを含め全体を再描画する(キャレットはバイト位置なのでそのまま)
            if let Some(Some(byte)) = top_before {
                self.set_viewport_top_byte(byte);
            }
            self.clamp_viewport();
            self.paint_all();
        } else if changed {
            self.repaint_row_totals();
        }
    }

    /// 総表示行数の変化に伴い縦スクロールバーを再描画する(間隔制御は読み込み進捗と同様)
    fn repaint_row_totals(&mut self) {
        let Some(geo) = self.geometry() else { return };
        self.add_pending(geo.vbar());
        self.flush_pending_if_due();
    }

    /// 折り返しインデックスを本文の現在状態に合わせて再構築する(`LineChange::All` を `RowIndex` へ渡す)。
    /// すべて置換の後などに呼び、再計算ジョブを開始し直す
    pub(crate) fn rows_all_changed(&mut self) {
        let spec = self.rows.spec();
        if !spec.is_on() {
            return;
        }
        self.cancel_row_job();
        let lines = self.editor.doc.buffer.len_lines();
        let rules = self.rows.rules().clone();
        self.rows.reset_with(spec, rules, lines);
        self.kick_row_job();
    }

    /// 編集で論理行が変化した。影響ブロックのみ再構築し、必要なら再計算ジョブを開始する。
    /// 戻り値は画面下側の表示行位置がずれる可能性があるか(`RowIndex::apply_change`)。折り返し無効時は false
    pub(crate) fn rows_changed(&mut self, change: reppuu_core::LineChange) -> bool {
        let spec = self.rows.spec();
        if !spec.is_on() {
            return false;
        }
        if self.gfx.is_none() {
            return true;
        }
        // 全体置換の編集ではインデックスを再構築する(実行中のジョブは古い本文対象のためキャンセル)
        if matches!(change, reppuu_core::LineChange::All) {
            self.cancel_row_job();
        }
        let Some(gfx) = self.gfx.as_ref() else {
            return true;
        };
        let rules = self.rows.rules().clone();
        let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec).with_rules(&rules);
        let shifted = self.rows.apply_change(change, &layout);
        // 長い行を編集した場合、実行中のジョブは編集前本文が対象(結果は番号不一致で破棄される)なので、
        // キャンセルして保持済みの左側区間の状態から再計算する
        let long_edited = matches!(change, reppuu_core::LineChange::Span { first, new, .. }
            if (first..first + new.max(1)).any(|l| layout.is_long_line(l)));
        if long_edited {
            self.cancel_row_job();
        }
        self.kick_row_job();
        shifted
    }
}
