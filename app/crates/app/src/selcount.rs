//! ステータスバーの選択文字数・バイト数の集計。
//! 小さい選択(1 MiB 以下)および位置差だけで決まる UTF-8 バイト数は描画時に UI スレッドで計算する。
//! 大きい選択はバックグラウンドスレッドで集計する。選択が変わるたびに前回ジョブを中止し、
//! 150 ミリ秒変化が無ければ新規開始する(ドラッグで連続変化している間は開始しない)。
//! 完了まではステータスバーに「…」を表示する。結果は開始時点の選択範囲・本文世代と一致する場合のみ採用する。

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use reppuu_view::{CountUnit, count_is_sync, count_selection};

use crate::app::{UserEvent, Win};

/// 選択変更後の待機時間(この時間変化が無ければバックグラウンド集計を開始する)
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// 集計対象キー。同一なら完了済み結果を再利用できる
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CountKey {
    range: Range<usize>,
    unit: CountUnit,
    /// 本文世代(編集ごとに変化)
    generation: u64,
    /// 本文バイト長(世代更新漏れ対策の補助キー)
    len: usize,
}

/// バックグラウンドで実行中の集計
struct Running {
    key: CountKey,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Option<u64>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// 選択集計の状態
#[derive(Default)]
pub(crate) struct SelCount {
    /// 集計済みの結果
    done: Option<(CountKey, u64)>,
    /// バックグラウンド開始待ちの対象(開始予定時刻つき)
    waiting: Option<(CountKey, Instant)>,
    running: Option<Running>,
}

impl SelCount {
    /// 結果が揃っていれば返す
    fn value_of(&self, key: &CountKey) -> Option<u64> {
        self.done
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, n)| *n)
    }

    /// 集計が不要になった: 待機も実行中ジョブも取り消す(完了済み結果は保持)
    fn idle(&mut self) {
        self.waiting = None;
        self.running = None;
    }

    /// `key` の集計を予約する。バックグラウンド実行中でなければ `now + SETTLE` 後に開始予定を登録する
    fn want(&mut self, key: CountKey, now: Instant) {
        if self.running.as_ref().is_some_and(|r| r.key == key) {
            return;
        }
        if self.waiting.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        // 別の選択を集計しているジョブは停止する
        self.running = None;
        self.waiting = Some((key, now + SETTLE));
    }

    /// 開始時刻に達していれば対象を取り出す
    fn take_due(&mut self, now: Instant) -> Option<CountKey> {
        match &self.waiting {
            Some((_, due)) if now >= *due => self.waiting.take().map(|(k, _)| k),
            _ => None,
        }
    }

    /// 次回起床予定時刻
    pub(crate) fn next_wakeup(&self) -> Option<Instant> {
        self.waiting.as_ref().map(|(_, due)| *due)
    }
}

/// 選択をバイト数表示にするかの実効値。ウィンドウ個別切り替え(`override_bytes`)があればそれ、なければ設定値(`setting`)
pub(crate) fn effective_selection_bytes(override_bytes: Option<bool>, setting: bool) -> bool {
    override_bytes.unwrap_or(setting)
}

/// 選択範囲 `range` の集計単位。バイト数表示時は文書の文字コードでエンコードした際のバイト数
pub(crate) fn unit_for(selection_bytes: bool, code: reppuu_core::CharCode) -> CountUnit {
    if selection_bytes {
        CountUnit::Bytes(code)
    } else {
        CountUnit::Chars
    }
}

/// 待機せずに即時集計してよいか(小さい選択、または位置差でバイト数が求まる場合)
pub(crate) fn counts_now(unit: CountUnit, range: &Range<usize>) -> bool {
    matches!(unit, CountUnit::Bytes(reppuu_core::CharCode::Utf8)) || count_is_sync(range)
}

impl Win {
    /// 選択をバイト数表示にするか(ウィンドウ個別切り替え、または設定値)
    pub(crate) fn selection_bytes(&self) -> bool {
        effective_selection_bytes(
            self.selection_bytes_override,
            self.prefs.status.selection_bytes,
        )
    }

    /// 描画へ渡すステータスバー表示オプション(選択集計方式は実効値)
    pub(crate) fn status_options(&self) -> reppuu_view::StatusOptions {
        reppuu_view::StatusOptions {
            selection_bytes: self.selection_bytes(),
            ..self.prefs.status.options()
        }
    }

    /// 選択集計単位(文字数/バイト数)を切り替え、ステータスバーとメニューチェックを更新する
    pub(crate) fn toggle_selection_bytes(&mut self) {
        self.selection_bytes_override = Some(!self.selection_bytes());
        self.repaint_status();
        self.sync_menu();
    }

    /// 現在の選択を集計キー化する。ステータスバー非表示・未選択・矩形選択・
    /// マルチカーソル(欄にはカーソル数を表示)の場合は None
    fn count_key(&self) -> Option<CountKey> {
        let sel = self.editor.selection();
        if !self.prefs.status_bar
            || sel.is_empty()
            || self.editor.box_sel().is_some()
            || self.editor.cursor_count() > 1
        {
            return None;
        }
        Some(CountKey {
            range: sel.start()..sel.end(),
            unit: unit_for(self.selection_bytes(), self.editor.doc.code),
            generation: self.generation,
            len: self.editor.doc.buffer.len_bytes(),
        })
    }

    /// 描画用の選択文字数(またはバイト数)。集計未完了なら None
    pub(crate) fn selection_count_for_paint(&mut self, now: Instant) -> Option<u64> {
        let Some(key) = self.count_key() else {
            self.selcount.idle();
            return None;
        };
        if let Some(n) = self.selcount.value_of(&key) {
            return Some(n);
        }
        if counts_now(key.unit, &key.range) {
            let never = AtomicBool::new(false);
            let n = count_selection(&self.editor.doc.buffer, key.range.clone(), key.unit, &never)?;
            self.selcount.done = Some((key, n));
            return Some(n);
        }
        self.selcount.want(key, now);
        None
    }

    /// 待機時間が経過していればバックグラウンド集計を開始する
    pub(crate) fn selcount_tick(&mut self, now: Instant) {
        let Some(key) = self.selcount.take_due(now) else {
            return;
        };
        // 待機中に選択が変わっていたら開始しない(次回描画時に新キーで再待機する)
        if self.count_key().as_ref() != Some(&key) {
            return;
        }
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (range, unit) = (key.range.clone(), key.unit);
        let (tx, rx) = channel();
        let (proxy, win) = (self.proxy.clone(), self.key);
        let _ = std::thread::Builder::new()
            .name("selcount".to_string())
            .spawn(move || {
                let _ = tx.send(count_selection(&snapshot, range, unit, &flag));
                let _ = proxy.send_event(UserEvent::Background(win));
            });
        self.selcount.running = Some(Running { key, cancel, rx });
    }

    /// バックグラウンド集計結果が届いていれば受け取る。現在の選択と一致すればステータスバーを再描画する(古い結果は破棄)
    pub(crate) fn pump_selection_count(&mut self) {
        let Some(running) = &self.selcount.running else {
            return;
        };
        let counted = match running.rx.try_recv() {
            Ok(counted) => counted,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let Some(running) = self.selcount.running.take() else {
            return;
        };
        let Some(n) = counted else {
            return;
        };
        let current = self.count_key().as_ref() == Some(&running.key);
        self.selcount.done = Some((running.key.clone(), n));
        if current {
            self.repaint_status();
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/selcount/tests.rs"]
mod tests;
