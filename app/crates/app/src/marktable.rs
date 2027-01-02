//! 位置ごとの状態を持つ区切りテーブルと、バックグラウンドでの再計算。
//!
//! シンタックスハイライトの行頭状態テーブル(`hlstate.rs`)と CSV レコードテーブル(`csvstate.rs`)は
//! 状態型(`Scanner`)のみ異なり、編集後の更新・UI スレッドでの近傍再計算・バックグラウンド再計算
//! (本文スナップショット受け渡し、キャンセルフラグ、結果チャネル)は共通のためここに集約する。
//! ウィンドウを起こすイベント(`UserEvent`)種別と、結果適用後の再描画は呼び出し側が定義する。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use reppuu_core::{LineChange, TextBuffer};
use reppuu_syntax::{CountEvent, Scanner, StateTable, recount};

use crate::highlight::BufSource;

/// 書き換え範囲(編集前位置)とバイト増減量からテーブルを更新する関数
pub(crate) type EditFn<S> = fn(&mut StateTable<S>, usize, usize, isize);

/// バックグラウンドから UI スレッドへの通知
enum MarkMsg<S> {
    Event(CountEvent<S>),
    /// 仕事が終わった(中止を含む)
    Done,
}

/// 実行中の再計算ジョブ
struct MarkJob<S> {
    cancel: Arc<AtomicBool>,
    rx: Receiver<MarkMsg<S>>,
}

/// `pump` の結果
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pumped {
    /// 結果を表に当てた
    pub changed: bool,
    /// 仕事が終わった
    pub done: bool,
    /// 時間の予算を使い切った(残りは次の通知で継続する)
    pub more: bool,
}

/// 区切りテーブルと、それを再計算するバックグラウンドジョブ
pub(crate) struct MarkState<T: Scanner> {
    /// この表を作った読み方(違うものに替わると、表は作り直す)
    pub scanner: T,
    pub table: StateTable<T::State>,
    edit: EditFn<T::State>,
    job: Option<MarkJob<T::State>>,
    /// 前のジョブ開始時の本文バイト数(進められなかったときに同一ジョブを繰り返さないため)
    idle_len: usize,
    /// 実行中ジョブ開始時の本文バイト数
    job_len: usize,
}

impl<T> MarkState<T>
where
    T: Scanner + Clone + Send + 'static,
    T::State: Send + 'static,
{
    pub(crate) fn new(scanner: T, edit: EditFn<T::State>) -> Self {
        Self {
            scanner,
            table: StateTable::new(),
            edit,
            job: None,
            idle_len: usize::MAX,
            job_len: 0,
        }
    }

    /// 動いている仕事を中止する(結果は受け取らない)
    pub(crate) fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 本文が書き換わった(1 回の編集・元に戻す・やり直し)。テーブルを更新し、UI スレッドで近傍まで再計算する。
    /// `bytes_before` は編集前の本文バイト数、`first_changed` は全体置換編集で最初に変化した位置
    /// (それより前の区切りを保持)。不明なら None。残りのバックグラウンド計算は `kick` で起動する
    pub(crate) fn edited(
        &mut self,
        buf: &TextBuffer,
        change: LineChange,
        bytes_before: usize,
        first_changed: Option<usize>,
    ) {
        self.cancel();
        self.idle_len = usize::MAX;
        let delta = buf.len_bytes() as isize - bytes_before as isize;
        match change {
            LineChange::None if delta == 0 => {}
            LineChange::Span { first, new, .. } => {
                let lines = buf.len_lines();
                let a = buf.line_start(first.min(lines - 1));
                let b_new = if first + new >= lines {
                    buf.len_bytes()
                } else {
                    buf.line_start(first + new)
                };
                let b_old = b_new.saturating_add_signed(-delta).max(a);
                (self.edit)(&mut self.table, a, b_old, delta);
            }
            // 全体を入れ替えた書き換え。最初に変わった所より後ろの区切りを捨てる
            _ => match first_changed {
                Some(a) => self.table.cut(a),
                None => self.table.clear(),
            },
        }
        // ふつうの入力は、次の区切りまで数え直して状態が同じなら、これで終わる
        self.settle_near(buf);
    }

    /// UI スレッドで最初の未確定区切りまで計算する(遠すぎる場合は何もしないでバックグラウンドに委ねる)。
    /// 実行中ジョブがある場合は結果競合を避けるため何もしない(テーブル生成直後・編集直後・表ペイン作成時)
    pub(crate) fn settle_near(&mut self, buf: &TextBuffer) {
        if self.job.is_some() {
            return;
        }
        self.table.settle_near(&self.scanner, &BufSource(buf));
    }

    /// 未計算箇所(未確定区切りや読み込みで増えた本文)がありジョブ未実行なら、バックグラウンド計算を開始する。
    /// `wake` は結果到着を UI スレッドへ通知するコールバック(バックグラウンドスレッドから呼ばれる)
    pub(crate) fn kick(&mut self, buf: &TextBuffer, wake: impl Fn() + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let len = buf.len_bytes();
        let (start, old) = self.table.work();
        if old.is_empty() && (!self.table.needs_work(len) || len == self.idle_len) {
            return;
        }
        let old = old.to_vec();
        let buf = buf.clone();
        let scanner = self.scanner.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let c = cancel.clone();
        std::thread::spawn(move || {
            let stop = || c.load(Ordering::Acquire);
            let src = BufSource(&buf);
            recount(&scanner, &src, start, &old, usize::MAX, &stop, &mut |e| {
                let _ = tx.send(MarkMsg::Event(e));
                wake();
            });
            let _ = tx.send(MarkMsg::Done);
            wake();
        });
        self.job = Some(MarkJob { cancel, rx });
        self.job_len = len;
    }

    /// バックグラウンド再計算の結果をテーブルに適用する(`budget` 時間まで。残りは次の通知で継続)
    pub(crate) fn pump(&mut self, started: Instant, budget: Duration) -> Pumped {
        let mut out = Pumped::default();
        while let Some(job) = &self.job {
            if started.elapsed() > budget {
                out.more = true;
                break;
            }
            match job.rx.try_recv() {
                Ok(MarkMsg::Event(e)) => {
                    self.table.apply(e);
                    out.changed = true;
                }
                Ok(MarkMsg::Done) | Err(TryRecvError::Disconnected) => {
                    out.done = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if out.done {
            self.job = None;
            self.idle_len = self.job_len;
        }
        out
    }
}
