//! 外部変更監視: ディスクスタンプの比較と検知時の状態遷移(OS・時計非依存)。
//!
//! スタンプ取得(バックグラウンドスレッド)と実行タイミング判断(`next_due`・`may_check`)は呼び出し側が担う。
//! 本モジュールは取得結果(`Seen`)を受け取り、無視・再確認・スタンプ更新・通知のいずれかを返す。

use std::time::{Duration, Instant};

use reppuu_platform::{DiskStamp, UpdateChoice};

/// ウィンドウが前にある間に確かめる間隔
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);
/// 変わっているのに気づいたあと、書いている途中でないか確かめ直すまでの待ち
pub const SETTLE_WAIT: Duration = Duration::from_secs(1);

/// 外部での書き換えに気づいたときの扱い(文書ごと)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WatchMode {
    /// 通知ダイアログを表示して確認する
    #[default]
    Confirm,
    /// 文書に変更が無ければ、尋ねずに読み直す(変更があれば尋ねる)
    AutoReload,
    /// 再読み込みせず、ステータスバーに通知するだけ
    NotifyOnly,
    /// 何もしない
    Off,
}

/// 読んだ今のファイル
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// 無い(消された・名前が変わった・読めない)
    Missing,
    Present(DiskStamp),
}

/// 読んだ結果への答え
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 変わりなし(次は決まった間隔で)
    Idle,
    /// 変わっているが、書いている途中かもしれない。少し待ってもう一度確かめる
    Recheck,
    /// 読み取り専用属性のみ変更。保持スタンプを更新する(通知しない)
    Restamp(DiskStamp),
    /// ファイル消失状態が安定した(通知は 1 回のみ)
    Gone,
    /// 本文が書き換えられて落ち着いた。値は新しい印
    Changed(DiskStamp),
}

/// 監視状態(文書ごと)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watcher {
    pub mode: WatchMode,
    /// 前回の確かめで見た、覚えている印と違うファイル(次の確かめでも同じなら、落ち着いたとみなす)
    settling: Option<Seen>,
    /// 「見つかりません」を通知済みか(再出現するまで繰り返さない)
    gone_reported: bool,
}

/// 覚えている印と今のファイルの比べ方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    /// 読み取り専用の属性だけが違う
    ReadOnlyOnly,
    /// 最終更新日時か大きさが違う
    Modified,
    Gone,
}

pub fn classify(known: &DiskStamp, seen: &Seen) -> Change {
    match seen {
        Seen::Missing => Change::Gone,
        Seen::Present(now) if now.content_differs(known) => Change::Modified,
        Seen::Present(now) if now.read_only != known.read_only => Change::ReadOnlyOnly,
        Seen::Present(_) => Change::Same,
    }
}

impl Watcher {
    /// 状態をはじめに戻す(別のファイルを開いたとき。監視の形も「確認」に戻る)
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 確認途中の状態をクリアする(再読み込み・保存・別スタンプ記録時。監視モードは維持)
    pub fn forget_progress(&mut self) {
        self.settling = None;
        self.gone_reported = false;
    }

    /// 読んだ結果 `seen` を、覚えている印 `known` と比べて、答えを返す
    pub fn on_seen(&mut self, known: &DiskStamp, seen: Seen) -> Verdict {
        match classify(known, &seen) {
            Change::Same => {
                self.forget_progress();
                Verdict::Idle
            }
            Change::ReadOnlyOnly => {
                self.forget_progress();
                match seen {
                    Seen::Present(now) => Verdict::Restamp(now),
                    Seen::Missing => Verdict::Idle,
                }
            }
            Change::Modified | Change::Gone => {
                // 存在しない状態が続く間は通知済みのため待機不要
                if seen == Seen::Missing && self.gone_reported {
                    self.settling = None;
                    return Verdict::Idle;
                }
                if self.settling != Some(seen) {
                    // 初めて見た違い、またはまだ変わり続けている
                    self.settling = Some(seen);
                    return Verdict::Recheck;
                }
                self.settling = None;
                match seen {
                    Seen::Missing => {
                        self.gone_reported = true;
                        Verdict::Gone
                    }
                    Seen::Present(now) => {
                        self.gone_reported = false;
                        Verdict::Changed(now)
                    }
                }
            }
        }
    }
}

/// 確かめてよい状況か
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// 設定が「更新を監視する」
    pub enabled: bool,
    /// ファイルの印を覚えている(無題・印を取れなかった文書は確かめない)
    pub has_stamp: bool,
    pub mode_off: bool,
    pub loading: bool,
    pub saving: bool,
    /// 通知ダイアログなど表示待ちの通知がある
    pub notice_pending: bool,
    /// 前の確かめがまだ終わっていない
    pub job_running: bool,
}

pub fn may_check(g: &Gate) -> bool {
    g.enabled
        && g.has_stamp
        && !g.mode_off
        && !g.loading
        && !g.saving
        && !g.notice_pending
        && !g.job_running
}

/// 確かめの結果を受けたあと、次に確かめる時刻。落ち着くのを待つ(`Recheck`)ときは `settle` だけ待ち、
/// そうでなければ決まった間隔
pub fn next_due(now: Instant, verdict: Verdict, settle: Duration) -> Instant {
    match verdict {
        Verdict::Recheck => now + settle,
        _ => now + POLL_INTERVAL,
    }
}

/// 外部変更の安定を検知した際の監視モード別の対応
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnChange {
    /// 通知ダイアログを表示する
    Ask,
    /// 尋ねずに読み直す
    Reload,
    /// ステータスバーに通知するのみ
    NotifyOnly,
    /// 何もしない
    Ignore,
}

/// `has_edits` は、文書に変更がある(文字コードだけを変えた印を含む)か
pub fn on_change(mode: WatchMode, has_edits: bool) -> OnChange {
    match mode {
        WatchMode::Confirm => OnChange::Ask,
        WatchMode::AutoReload if has_edits => OnChange::Ask,
        WatchMode::AutoReload => OnChange::Reload,
        WatchMode::NotifyOnly => OnChange::NotifyOnly,
        WatchMode::Off => OnChange::Ignore,
    }
}

/// 通知ダイアログでの選択結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chosen {
    /// 読み直すか(読み直さないときは、新しいディスクの印を覚える)
    pub reload: bool,
    /// 選択後の監視モード
    pub mode: WatchMode,
}

pub fn chosen(choice: UpdateChoice, current: WatchMode) -> Chosen {
    let (reload, mode) = match choice {
        UpdateChoice::Reload => (true, current),
        UpdateChoice::Close => (false, current),
        UpdateChoice::AutoReload => (true, WatchMode::AutoReload),
        UpdateChoice::NotifyOnly => (false, WatchMode::NotifyOnly),
        UpdateChoice::Off => (false, WatchMode::Off),
    };
    Chosen { reload, mode }
}

/// 文書差し替え時に監視モードを維持するか(同一ファイルの再読み込み・開き直し)。別ファイルや無題では初期値に戻す
pub fn keeps_mode(old: Option<&std::path::Path>, new: Option<&std::path::Path>) -> bool {
    new.is_some() && new == old
}

#[cfg(test)]
#[path = "../../../test/core/unit/watch/tests.rs"]
mod tests;
