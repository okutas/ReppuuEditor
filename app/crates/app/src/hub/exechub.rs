//! ハブにおける外部コマンド実行およびアウトプットウィンドウ関連操作。
//!
//! 外部コマンドはプロセス内で同時 1 つのみ(実行中はガード `ExecMark` を保持する)。バックグラウンドスレッドが
//! 出力を読み取って文字列化し(`exec::read_output`)、ここへ 8ms 予算ずつ渡す(`pump_exec`。Grep と同じ流れ)。
//! 出力はアウトプットウィンドウ末尾へ追記するか、終了まで蓄積して編集中文書へ 1 回の編集として挿入する。
//! アウトプットウィンドウはプロセス内で 1 つ(`output` にキーを保持する)。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use reppuu_platform::ProcessControl;

use super::*;
use crate::app::PUMP_BUDGET;
use crate::exec::{self, ExecEnd, ExecMsg, ExecPlan, ExecTarget, OUTPUT_LIMIT_BYTES};
use crate::exec_ui::ExecMark;

/// 実行中の外部コマンド(出力キャプチャありの起動のみ)
pub(super) struct ExecRun {
    /// ドロップ(終了)時に実行中フラグを下ろす
    _mark: ExecMark,
    control: Arc<dyn ProcessControl>,
    rx: Receiver<ExecMsg>,
    /// 中止フラグ(読み取りスレッドは残りの出力を破棄して終了する)
    canceled: Arc<AtomicBool>,
    /// 通知送信済み・未処理フラグ
    wake: Arc<AtomicBool>,
    /// 起動元ウィンドウ
    origin: WinKey,
    plan: ExecPlan,
    /// 出力追記先のアウトプットウィンドウ(アウトプット出力時のみ)
    out_key: Option<WinKey>,
    /// 編集中文書へ挿入する出力(終了まで蓄積)
    collected: String,
}

impl Hub {
    /// アウトプットウィンドウを返す(存在し、かつアウトプット状態のままである場合)
    fn output_window_key(&self) -> Option<WinKey> {
        self.output
            .filter(|k| self.wins.get(k).is_some_and(|w| w.output_window))
    }

    /// アウトプットウィンドウを前面に出す。無ければ `origin` グループの新しいタブ(ウィンドウ不在時は新規ウィンドウ)に
    /// 空ウィンドウを作って前面に出す。生成失敗時は `origin` に通知して None
    pub(super) fn show_output(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: WinKey,
    ) -> Option<WinKey> {
        let key = if let Some(key) = self.output_window_key() {
            key
        } else {
            let place = if self.wins.contains_key(&origin) {
                Place::TabOf(origin)
            } else {
                Place::NewGroup
            };
            match self.open_window_in(event_loop, false, place) {
                Ok(key) => {
                    self.with_win(key, Win::become_output);
                    self.output = Some(key);
                    key
                }
                Err(text) => {
                    self.report_error(origin, strings::error_new_window_failed(&text));
                    return None;
                }
            }
        };
        self.activate(key);
        Some(key)
    }

    /// 閉じたウィンドウ `key` がアウトプットウィンドウなら保持キーを消去し、そこへ出力中の外部コマンドを中止する
    pub(super) fn output_closed(&mut self, key: WinKey) {
        if self.output == Some(key) {
            self.output = None;
        }
        if self
            .exec
            .as_ref()
            .is_some_and(|run| run.out_key == Some(key))
        {
            self.cancel_exec();
        }
    }

    /// 実行中の外部コマンドを中止する(子プロセスも含めて強制終了する。終了通知は読み取りスレッドから送られる)
    pub(super) fn cancel_exec(&mut self) {
        if let Some(run) = &self.exec {
            run.canceled.store(true, Ordering::Release);
            run.control.kill();
        }
    }

    /// 実行中外部コマンドの関係ウィンドウ(起動元と出力先ウィンドウ)へ実行中・終了状態を通知する
    fn set_exec_running(&mut self, keys: [Option<WinKey>; 2], running: bool) {
        for key in keys.into_iter().flatten() {
            self.with_win(key, |w| w.set_exec_running(running));
        }
    }

    /// 外部コマンドを開始する。開始したら(ウィンドウ作成時を含む)true。
    /// 実行中または起動失敗時は起動元ウィンドウに通知する。出力をキャプチャしない起動は待機せず終了通知もしない
    pub(super) fn start_exec(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: WinKey,
        plan: ExecPlan,
    ) -> bool {
        let Some(mark) = ExecMark::take() else {
            self.with_win(origin, |w| w.exec_notice(tr(Id::ExecRunning)));
            return false;
        };
        let mut created = false;
        // アウトプットへ出力する場合は先にウィンドウを用意する(作成失敗時は開始しない)
        let out_key = if plan.capture && plan.target == ExecTarget::Output {
            let existed = self.output_window_key().is_some();
            let Some(key) = self.show_output(event_loop, origin) else {
                return false;
            };
            created = !existed;
            Some(key)
        } else {
            None
        };
        let run = match self.common.process_runner.start(&exec::process_spec(&plan)) {
            Ok(run) => run,
            Err(e) => {
                self.with_win(origin, |w| w.exec_failed(&e.to_string()));
                return created;
            }
        };
        // 出力を受け取らない起動は、起動できたら待たない
        let Some(mut output) = run.output else {
            return created;
        };
        let (tx, rx) = channel();
        let canceled = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(AtomicBool::new(false));
        let (proxy, wake_flag, cancel_flag) = (self.proxy.clone(), wake.clone(), canceled.clone());
        let (control, charset) = (run.control.clone(), plan.charset);
        let spawned = std::thread::Builder::new()
            .name("exec".to_string())
            .spawn(move || {
                let mut send = |msg: ExecMsg| {
                    // 通知が溜まっていなければ UI スレッドを起こす
                    if tx.send(msg).is_ok() && !wake_flag.swap(true, Ordering::AcqRel) {
                        let _ = proxy.send_event(UserEvent::Exec);
                    }
                };
                exec::read_output(
                    &mut *output,
                    &*control,
                    charset,
                    &cancel_flag,
                    OUTPUT_LIMIT_BYTES,
                    &mut send,
                );
            });
        if let Err(e) = spawned {
            run.control.kill();
            self.with_win(origin, |w| w.exec_failed(&e.to_string()));
            return created;
        }
        // 頭の行(作業フォルダーと、実行するコマンド)
        if let Some(key) = out_key {
            self.with_win(key, |w| w.append_exec_header(&plan));
        }
        self.set_exec_running([Some(origin), out_key], true);
        self.exec = Some(ExecRun {
            _mark: mark,
            control: run.control,
            rx,
            canceled,
            wake,
            origin,
            plan,
            out_key,
            collected: String::new(),
        });
        created
    }

    /// バックグラウンド読み取りスレッドからの通知を出力先へ渡す(時間予算まで。残りは次の通知で処理)。
    /// 終了通知を受けたら後始末を行う
    pub(super) fn pump_exec(&mut self, event_loop: &ActiveEventLoop) {
        let Some(run) = &mut self.exec else {
            return;
        };
        run.wake.store(false, Ordering::Release);
        let started = Instant::now();
        let mut text = String::new();
        let (mut end, mut more) = (None, false);
        loop {
            if started.elapsed() > PUMP_BUDGET {
                more = true;
                break;
            }
            match run.rx.try_recv() {
                Ok(ExecMsg::Text(t)) => text.push_str(&t),
                Ok(ExecMsg::Finished(e)) => {
                    end = Some(e);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                // 終了通知が来ずに読み取りスレッドが停止した(終了コード不明)
                Err(TryRecvError::Disconnected) => {
                    end = Some(ExecEnd::Exit(None));
                    break;
                }
            }
        }
        if more && !run.wake.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::Exec);
        }
        if !text.is_empty() {
            self.deliver_exec_text(&text);
        }
        if let Some(end) = end {
            self.finish_exec(event_loop, end);
        }
    }

    /// 出力文字列を出力先へ渡す: アウトプットウィンドウ末尾へ追記するか、編集中文書挿入用に蓄積する。
    /// アウトプットウィンドウが失われた場合(閉鎖・通常化)は外部コマンドを中止する
    fn deliver_exec_text(&mut self, text: &str) {
        let Some(run) = &mut self.exec else {
            return;
        };
        let Some(key) = run.out_key else {
            run.collected.push_str(text);
            return;
        };
        if self.wins.get(&key).is_some_and(|w| w.output_window) {
            self.with_win(key, |w| w.append_output(text));
        } else {
            self.cancel_exec();
        }
    }

    /// 外部コマンドが終わった(中止・打ち切りを含む): 終わりの行を足す・編集中の文書に入れる・印を下ろす
    fn finish_exec(&mut self, event_loop: &ActiveEventLoop, end: ExecEnd) {
        let Some(run) = self.exec.take() else {
            return;
        };
        let ExecRun {
            origin,
            plan,
            out_key,
            collected,
            ..
        } = run;
        self.set_exec_running([Some(origin), out_key], false);
        let cut_off = end == ExecEnd::CutOff;
        match (&plan.target, out_key) {
            // アウトプットに出した: 終わりの行を足す
            (_, Some(key)) => {
                if self.wins.get(&key).is_some_and(|w| w.output_window) {
                    self.with_win(key, |w| w.append_exec_footer(end));
                }
            }
            // 編集中の文書に入れる(中止・打ち切りのときは入れない)
            (ExecTarget::Editor { range, generation }, None) => {
                if matches!(end, ExecEnd::Exit(_)) {
                    let unchanged = self
                        .wins
                        .get(&origin)
                        .is_some_and(|w| w.text_generation() == *generation);
                    let mut inserted = false;
                    if unchanged {
                        self.with_win(origin, |w| {
                            inserted = w.insert_exec_output(range.clone(), &collected);
                        });
                    }
                    // 実行中に文書が書き換わった(閉鎖・別文書切替)か挿入できなかったため、
                    // 挿入せずアウトプットウィンドウへ出力して通知する
                    if !inserted {
                        self.exec_to_output(event_loop, origin, &plan, &collected, end);
                    }
                }
            }
            (ExecTarget::Output, None) => {}
        }
        if cut_off {
            self.with_win(origin, |w| w.exec_notice(tr(Id::ExecCutOff)));
        }
        // 出力の挿入を待っているキーマクロは、ここから続ける(中止・打ち切りのときは止める)
        let ended = matches!(end, ExecEnd::Exit(_));
        self.with_win(origin, |w| w.macro_exec_ended(ended));
    }

    /// 編集中文書へ挿入予定だった出力をアウトプットウィンドウへ出す(ヘッダー・出力・フッター)。
    /// 起動元ウィンドウへ理由を通知する
    fn exec_to_output(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: WinKey,
        plan: &ExecPlan,
        text: &str,
        end: ExecEnd,
    ) {
        let Some(key) = self.show_output(event_loop, origin) else {
            return;
        };
        self.with_win(key, |w| {
            w.append_exec_header(plan);
            w.append_output(text);
            w.append_exec_footer(end);
        });
        self.with_win(origin, |w| w.exec_notice(tr(Id::ExecDocChanged)));
    }
}
