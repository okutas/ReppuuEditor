//! ウィンドウ管理ハブ。すべてのウィンドウ(`Win`)を所有し、winit のイベントを各ウィンドウに振り分ける。
//!
//! - ウィンドウのマップ(`WinKey` で引く)と生成順を保持する。`window_event` は `WindowId` からウィンドウを検索して渡し、
//!   存在しない(閉じられた)ウィンドウのイベントは破棄する。バックグラウンドスレッドの通知(`UserEvent`)は宛先キー(`WinKey`)で引く。
//! - ウィンドウからハブへのリクエスト(新規ウィンドウ作成・設定配信など)は各ウィンドウがキューに積み、
//!   イベント処理完了後(`about_to_wait` の末尾)にここでまとめて処理する。
//! - 履歴はウィンドウ間で単一インスタンスを共有する(`shared.rs`)。設定と検索・置換・行ジャンプ条件はウィンドウごとに
//!   コピーを持ち、変更されたらここで他ウィンドウへ配信する。
//! - ウィンドウ閉鎖後の後始末と、最後のウィンドウが閉じたときのアプリ終了もここで担当する。

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::Instant;

use reppuu_config::{Id, tr};
use reppuu_platform::{HotKey, NativeWindow, OutlineWindow, TrayEvent, TrayHost};
use reppuu_view::strings;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::WindowId;

use crate::app::{ArrangeKind, Common, FirstOpts, HubRequest, UserEvent, Win, WinKey};
use crate::args::Args;
use crate::groups::{
    CloseScope, DropAction, DropPoint, GroupChoice, GroupInfo, GroupTable, LastTab, OpenWhere,
    Place, TabDrop, TabOp, close_targets, decide_drop, decide_group, decide_target,
    last_tab_action, listing_of, move_key, new_window_place, place_in_group, reorder_keys,
    step_target, target_in_group, visible_targets,
};
use crate::keymap::AppCommand;
use crate::openfile::{FileIdentity, limit_open_count, same_identity};
use crate::save::OpenRequest;
use crate::shared::Conds;
use crate::startup::{Delivery, WindowGeometry};
use crate::tagjump_ui::{TagOrigin, TagStack};
use crate::tray::{TrayAction, tray_plan};
use crate::winlist::WinInfo;
use crate::winmanager::{Follow, ManagerEntry, ManagerState};

mod exechub;
mod grouphub;
mod tagmakehub;
mod trayhub;

/// ウィンドウが 1 つも無いときの依頼元キー(マップに存在しない値。各所で「依頼元ウィンドウなし」として扱う。
/// `next_key` はこの値に到達しない)
const NO_WINDOW: WinKey = WinKey(u64::MAX);

pub struct Hub {
    proxy: EventLoopProxy<UserEvent>,
    /// 新しいウィンドウを作るときの元(設定が変わったら、新しい値に直す)
    common: Common,
    /// 最初のウィンドウにだけ渡す値(渡したら None)
    first: Option<FirstOpts>,
    wins: HashMap<WinKey, Win>,
    /// OS ウィンドウ ID からウィンドウキーを引くマップ
    by_window: HashMap<WindowId, WinKey>,
    /// 開いた順
    order: Vec<WinKey>,
    /// タブの並び(グループ化無効時の並べ替え可能な順序。新規ウィンドウは末尾)。
    /// タブバー表示時のタブバー・前後ウィンドウ移動・ウィンドウ一覧・左右を閉じるで使用する
    tab_order: Vec<WinKey>,
    next_key: u64,
    /// 検索・置換・行ジャンプ条件の最新値(新規ウィンドウへ渡す)
    conds: Conds,
    /// ウィンドウから受けたリクエスト(依頼元キー付き)。`about_to_wait` 末尾で処理する
    requests: Vec<(WinKey, HubRequest)>,
    /// 所有者ウィンドウを閉じた後、ツリー項目の破棄完了まで進めているアウトラインウィンドウ
    closing_outlines: Vec<Box<dyn OutlineWindow>>,
    /// 最初のウィンドウを作る処理を始めたか
    started: bool,
    /// 最初のウィンドウを作れなかった(終了コードに使う)
    failed: bool,
    /// 最後にフォーカスを得たウィンドウ(外部からの依頼に関する通知先)
    active: Option<WinKey>,
    /// 最初のウィンドウができる前に届いた、あとから起動した烈風の依頼(できてから行う)
    pending_external: Vec<Delivery>,
    /// 外側の大きさと位置の指定(起動引数 `-SX` ほか)。依頼を行う間だけ持ち、新しく作る最初のウィンドウ
    /// (グループの新しいタブでないもの)に当てる
    pending_geometry: Option<WindowGeometry>,
    /// 進行中の順次クローズ処理(すべて閉じる・他を閉じる)
    close_job: Option<CloseJob>,
    /// キューに積まれたクローズ要求。現在の処理が終わったら先頭から順に開始する
    pending_close: VecDeque<PendingClose>,
    /// タスクトレイに常駐しているか(`tray_plan` で決定。全ウィンドウが閉じても終了コマンドまでプロセスを維持する)
    resident: bool,
    /// タスクトレイのホストインターフェース(アイコン表示時に生成。利用不可の起動では作らない)
    tray: Option<Box<dyn TrayHost>>,
    /// タスクトレイを利用可能な起動か(先発インスタンスとして待ち受けできた)
    tray_usable: bool,
    /// 起動引数 `-NOWIN`(利用可能な起動時のみ真)。ウィンドウを表示せずに起動する
    no_window: bool,
    /// `-NOWIN` で初回ウィンドウを未作成(後で最初に開くウィンドウを初回ウィンドウとして扱う)
    first_deferred: bool,
    /// 通知領域にアイコンを表示しているか
    tray_icon_shown: bool,
    /// OS に登録中の呼び出しホットキー
    tray_hotkey: Option<HotKey>,
    /// 登録に失敗した呼び出しホットキー(同キーで再試行・連続通知しないため保持)
    tray_hotkey_failed: Option<HotKey>,
    /// 次の周回でタスクトレイメニューを表示するフラグ
    tray_menu_pending: bool,
    /// 次の周回で実行するタスクトレイアクション(アイコンダブルクリックでの新規作成など)
    tray_actions: VecDeque<TrayAction>,
    /// 通知先ウィンドウが無かったため、次回開くウィンドウのステータスバーへ出すメッセージ
    pending_status_notice: Option<String>,
    /// 終了コマンドですべて閉じ終えた(常駐時も最後のウィンドウを閉じたら終了するフラグ)
    exit_after_close: bool,
    /// タグジャンプ元の位置スタック(タグジャンプバック用)
    tag_stack: TagStack,
    /// 実行中のタグファイル生成(プロセス内で同時 1 つのみ)
    tag_make: Option<tagmakehub::TagMakeRun>,
    /// 実行中の外部コマンド(プロセス内で同時 1 つのみ)
    exec: Option<exechub::ExecRun>,
    /// アウトプットウィンドウ(プロセス内で 1 つ。閉鎖・通常化は各ウィンドウの `output_window` で判別)
    output: Option<WinKey>,
    /// グループテーブル(グループ化有効時のみ内容を持つ)
    groups: GroupTable,
    /// グループ化が有効か(設定 `tab_bar` の `show` と `group` が両方オン)
    grouping: bool,
}

/// キューに積まれたクローズ要求 1 件
struct PendingClose {
    /// 閉じる範囲
    scope: CloseScope,
    /// 基準ウィンドウ
    subject: WinKey,
    /// 元のコマンド(すべて閉じる・編集の全終了・終了。タブ・グループ単位の要求は None)
    command: Option<AppCommand>,
}

/// 閉じる順の列
struct CloseJob {
    /// これから閉じるウィンドウ(閉じる順)
    queue: VecDeque<WinKey>,
    /// 閉じる要求を出して、確認・保存の終わりを待っているウィンドウ
    waiting: Option<WinKey>,
    /// 閉じる範囲(グループの最後のタブを(無題)にして残すかの決めに使う)
    scope: CloseScope,
    /// すべて閉じ終えたら、烈風を終えるか(`exits_after_close`)
    exits: bool,
}

/// 開く先が `target` のとき、ウィンドウ(タブ)を作る・文書を替える前に、大きいファイルの確認が要るか
/// (すでに開いているファイルを前に出すだけなら、要らない)
fn vets_large_open(target: &OpenWhere) -> bool {
    !matches!(target, OpenWhere::Existing(_))
}

/// ダイアログ表示中(`blocked`)、`wins` 内のウィンドウを操作不可にする。表示終了後(`blocked` が偽)は復元する。
/// 再描画要求が残ったままモーダルに入らないよう落ち着かせ、復帰後に取り戻す。
/// タスクトレイ(`tray`)があれば同じ間だけ一時停止する(クリック・キー通知を捨て、ホットキー登録を解除。
/// ダイアログ閉鎖直後に遅れてメニューが出るのを防ぐ)。復帰時にホットキー再登録に失敗したら true
fn block_windows(
    wins: &mut HashMap<WinKey, Win>,
    tray: Option<&dyn TrayHost>,
    blocked: bool,
) -> bool {
    for other in wins.values_mut() {
        other.set_blocked(blocked);
        if blocked {
            other.settle_for_modal();
        } else {
            other.restore_after_modal();
        }
    }
    tray.is_some_and(|t| t.set_suspended(blocked).is_err())
}

/// ハブがウィンドウ経由で直接出すメッセージボックスの間(`f`)、タスクトレイを一時停止する(他ウィンドウは止めない)。
/// 戻り値は `f` の結果と、復帰時のホットキー再登録失敗フラグ(`Hub::after_direct_dialog` に渡す)
fn pause_tray<R>(tray: Option<&dyn TrayHost>, f: impl FnOnce() -> R) -> (R, bool) {
    if let Some(t) = tray {
        let _ = t.set_suspended(true);
    }
    let result = f();
    (
        result,
        tray.is_some_and(|t| t.set_suspended(false).is_err()),
    )
}

/// 閉じる頼みの元のコマンドが、頼んだウィンドウを含むすべてを閉じるものか(そうでなければ、頼んだウィンドウ以外)
fn close_command_closes_all(command: AppCommand) -> bool {
    !matches!(command, AppCommand::CloseOthers)
}

/// 閉じる対象が `targets` 個のとき、確認(「N 個のウィンドウを閉じます」)を出すか。設定が入っていて、2 つ以上のとき
pub(crate) fn needs_close_confirm(setting: bool, targets: usize) -> bool {
    setting && targets >= 2
}

/// 終了のコマンド(`ExitApp`)で、閉じる前の確認(「開いているウィンドウをすべて閉じて、烈風を終了しますか?」)を出すか。
/// 設定が入っていて、ウィンドウが 1 つ以上あるとき
pub(crate) fn needs_exit_confirm(setting: bool, windows: usize) -> bool {
    setting && windows >= 1
}

/// すべて閉じたあとに烈風を終えるか。`ExitApp` はいつも終える。`QuitAll` は、タスクトレイに常駐していなければ終える。
/// ほかの閉じるコマンドは、終えるかどうかを決めない(偽)
pub(crate) fn exits_after_close(command: AppCommand, resident: bool) -> bool {
    match command {
        AppCommand::ExitApp => true,
        AppCommand::QuitAll => !resident,
        _ => false,
    }
}

/// 閉じるときに、最後のウィンドウが閉じたら烈風を終えるか。常駐していなければ、いつも終える。
/// 常駐しているときは、終了のコマンド(`exits_after_close`)で閉じたときだけ終える
fn quits_when_empty(resident: bool, exit_after_close: bool) -> bool {
    !resident || exit_after_close
}

impl Hub {
    /// `place` は、起動で 1 回だけ決めた設定の置き場所とプロファイル。
    /// `tray_usable` は、待ち受ける側になれた起動か(タスクトレイを使えるか。使えないときは、`-NOWIN` も無視する)
    pub fn new(
        proxy: EventLoopProxy<UserEvent>,
        args: Args,
        place: crate::profile::Placement,
        tray_usable: bool,
    ) -> Self {
        let no_window = tray_usable && args.no_window;
        let (common, first) = Common::from_args(proxy.clone(), args, place);
        // 新しいウィンドウに配る条件は、前回までに覚えた Grep のパネルの選択から始める
        let mut conds = Conds::initial();
        if let Some(grep) = common.remembered_grep() {
            conds.grep = grep;
        }
        if let Some(diff) = common.remembered_diff() {
            conds.diff = diff;
        }
        Self {
            tag_stack: TagStack::default(),
            tag_make: None,
            exec: None,
            output: None,
            groups: GroupTable::default(),
            grouping: false,
            active: None,
            pending_external: Vec::new(),
            pending_geometry: None,
            close_job: None,
            pending_close: VecDeque::new(),
            resident: false,
            tray: None,
            tray_usable,
            no_window,
            first_deferred: false,
            tray_icon_shown: false,
            tray_hotkey: None,
            tray_hotkey_failed: None,
            tray_menu_pending: false,
            tray_actions: VecDeque::new(),
            pending_status_notice: None,
            exit_after_close: false,
            proxy,
            common,
            first: Some(first),
            wins: HashMap::new(),
            by_window: HashMap::new(),
            order: Vec::new(),
            tab_order: Vec::new(),
            next_key: 0,
            conds,
            requests: Vec::new(),
            closing_outlines: Vec::new(),
            started: false,
            failed: false,
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// ウィンドウを 1 つ作って、表に入れる(グループ化のときは、新しいグループ)。
    /// `first` は起動のときの最初のウィンドウ(起動引数の指定が効く)
    fn open_window(&mut self, event_loop: &ActiveEventLoop, first: bool) -> Result<WinKey, String> {
        self.open_window_in(event_loop, first, Place::NewGroup)
    }

    /// ウィンドウを 1 つ作成してマップに登録する。グループ化時は `place` に従って新規グループまたは
    /// 既存グループの新しいタブにする(タブウィンドウは非表示のまま生成し、枠位置をコピーしてから表示・アクティブ化する)
    fn open_window_in(
        &mut self,
        event_loop: &ActiveEventLoop,
        first: bool,
        place: Place,
    ) -> Result<WinKey, String> {
        let key = WinKey(self.next_key);
        self.next_key += 1;
        // `-NOWIN` で、起動のときの最初のウィンドウをまだ作っていないときは、今作るウィンドウが、その最初のウィンドウ
        let is_first = first || std::mem::take(&mut self.first_deferred);
        let mut first = if is_first { self.first.take() } else { None };
        // 起動引数の 2 つ目以降のファイル(最初のウィンドウだけ)。最初のウィンドウができたあと、新しいウィンドウに開く
        let rest = first.as_mut().map(FirstOpts::take_rest).unwrap_or_default();
        let mut win = Win::new(key, &self.common, first);
        win.import_conds(&self.conds, self.common.prefs.search_share_conditions);
        // グループの新しいタブ: 隠したまま作る
        let tab_of = match place {
            Place::TabOf(origin) if self.grouping => self
                .groups
                .group_of(origin)
                .and_then(|g| self.groups.current_of(g).map(|cur| (g, cur))),
            _ => None,
        };
        win.set_create_hidden(tab_of.is_some());
        // 外側の大きさと位置の指定は、新しいウィンドウ(タブでないもの)に 1 回だけ当てる
        if tab_of.is_none() {
            win.launch_geometry = self.pending_geometry.take().or(win.launch_geometry);
        }
        win.create_window(event_loop)?;
        if let Some(id) = win.window_id() {
            self.by_window.insert(id, key);
        }
        if self.grouping {
            win.main_ops.set_transitions_disabled(win.owner(), true);
        }
        self.wins.insert(key, win);
        self.order.push(key);
        self.tab_order.push(key);
        if self.grouping {
            match tab_of {
                Some((g, cur)) => {
                    // 表では末尾に足す。今のタブは、見せるまで元のまま
                    self.groups.add_tab(g, key, None);
                    self.groups.set_current(cur);
                    self.switch_to(key);
                }
                None => {
                    self.groups.add_group(key);
                }
            }
        }
        if !rest.is_empty() {
            self.requests.push((
                key,
                HubRequest::Open {
                    requests: rest,
                    allow_current: false,
                    external: false,
                },
            ));
        }
        // 通知先ウィンドウが無かったため保留していたメッセージ(非表示タブには出さない)
        if tab_of.is_none()
            && let Some(text) = self.pending_status_notice.take()
            && let Some(win) = self.wins.get_mut(&key)
        {
            win.show_status_notice(text);
        }
        if is_first {
            self.after_first_window(key);
        }
        Ok(key)
    }

    /// 起動時に最初のウィンドウができたあとの仕事: 起動引数での Grep、前回の異常終了で残った書き出しの調べ、
    /// 最初のウィンドウの前に届いていた依頼。
    /// `-NOWIN` のときは、あとで最初に開いたウィンドウができたときに行う(復元の調べは、尋ねるウィンドウが要るため)
    fn after_first_window(&mut self, first_key: WinKey) {
        // 起動引数 `-GREPMODE`: 最初のウィンドウ自身を結果のウィンドウにして始める(空のウィンドウを余分に出さない)
        let in_first_window = self.common.grep_in_first_window;
        match self.common.grep_start.take() {
            Some(Ok(mut request)) if in_first_window => {
                self.fill_open_files(&mut request);
                self.with_win(first_key, |w| w.start_grep(request));
            }
            Some(Ok(request)) => self
                .requests
                .push((first_key, HubRequest::Grep(Box::new(request)))),
            Some(Err(e)) => {
                if let Some(win) = self.wins.get_mut(&first_key) {
                    win.push_notice(e.into_notice());
                }
            }
            None => {}
        }
        // 起動引数 `-DEBUGMODE`: 最初のウィンドウ自身を空のアウトプットウィンドウにする
        if self.common.debug_mode {
            self.with_win(first_key, Win::become_output);
            self.output = Some(first_key);
        }
        // 前回異常終了時に残ったリカバリーファイルをバックグラウンドで走査する(見つかれば初回ウィンドウで復元確認)
        self.start_recovery_scan();
        // 初回ウィンドウ作成前に届いていた外部依頼を処理する
        for requests in std::mem::take(&mut self.pending_external) {
            self.handle_external(requests);
        }
    }

    /// 一覧(ウィンドウ一覧・ウィンドウの管理)に並べるウィンドウと、属するグループの番号(グループ化しないときは None)。
    /// グループ化のときは、グループを作った順・グループの中はタブの並び。そうでなければ開いた順
    fn window_keys(&self) -> Vec<(WinKey, Option<usize>)> {
        if self.grouping {
            self.groups
                .groups()
                .iter()
                .enumerate()
                .flat_map(|(g, grp)| grp.tabs.iter().map(move |k| (*k, Some(g))))
                .collect()
        } else {
            self.listing_order().iter().map(|k| (*k, None)).collect()
        }
    }

    /// 開いているすべてのウィンドウの情報(パス・変更の有無・グループ。一覧の並び)
    fn window_infos(&self) -> Vec<WinInfo> {
        self.window_keys()
            .iter()
            .filter_map(|(k, g)| {
                self.wins.get(k).map(|w| {
                    let mut info = w.info();
                    info.group = *g;
                    info
                })
            })
            .collect()
    }

    /// 開いているすべてのウィンドウの情報(パス・変更の有無・グループ)を、すべてのウィンドウに配る
    /// (ウィンドウ一覧・タブバーと、最近使ったファイルの印のため。変わっていれば、各ウィンドウがメニューを作り直す)。
    /// グループ化のときは、グループを作った順・グループの中はタブの並び。そうでなければ開いた順
    fn sync_windows(&mut self) {
        let infos = self.window_infos();
        let (groups, grouping) = (&self.groups, self.grouping);
        for (key, win) in &mut self.wins {
            win.set_group_info(GroupInfo {
                grouping,
                tabs_in_group: groups.tabs_of(*key).len(),
                groups: groups.len(),
            });
            win.set_windows(&infos);
        }
    }

    /// 閉じる順の列を進める。先頭のウィンドウに閉じる要求を出し(変更があれば、前に出して確認する)、閉じることが決まれば
    /// 閉じて次へ。閉じる要求の前に、表のセルの入力欄が開いていれば確定する(確定できなければ、そのタブを前に出して、
    /// この流れの残りは閉じない)。確認や保存の終わりを待つ間は、その印(`waiting`)を持って抜ける。確認でキャンセルされた
    /// (閉じる操作の途中でなくなったのに、閉じていない)ら、残りは閉じない。それまでに閉じたものは戻さない
    fn advance_close_job(&mut self) {
        loop {
            let Some(job) = self.close_job.as_mut() else {
                // 今の流れが無ければ、積んである頼みの次を始める
                if self.start_next_close() {
                    continue;
                }
                return;
            };
            if let Some(key) = job.waiting {
                match self.wins.get(&key) {
                    // 閉じ終えた
                    None => job.waiting = None,
                    // 確認・保存の途中
                    Some(win) if win.close_pending() => return,
                    // キャンセルされた(この流れの残りは閉じない。積んである次の頼みは行う)
                    Some(_) => {
                        self.close_job = None;
                        continue;
                    }
                }
            }
            let Some(key) = job.queue.pop_front() else {
                // 最後まで閉じ終えた。終了のコマンドなら、最後のウィンドウを閉じたあとに烈風を終える
                self.exit_after_close |= job.exits;
                self.close_job = None;
                continue;
            };
            let scope = job.scope;
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            // 表のセルの入力欄が開いていれば、閉じる判断の前に確定する。確定できなければ、そのタブを前に出して、
            // この流れの残りは閉じない(積んである次の頼みは行う)
            if !win.table_commit() {
                self.activate(key);
                self.close_job = None;
                continue;
            }
            let Some(win) = self.wins.get(&key) else {
                continue;
            };
            // グループの最後のタブは、設定によっては閉じずに(無題)の文書にする
            let last = last_tab_action(
                self.grouping,
                self.common.prefs.tab.retain_empty,
                scope,
                self.groups.tabs_of(key).len(),
                win.is_empty_window(),
            );
            if last == LastTab::Nothing {
                continue;
            }
            // 変更があれば、確認の前にそのタブに切り替える(隠れているタブなら、グループを前に出す)
            if win.needs_close_confirm() {
                self.activate(key);
            }
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            if last == LastTab::ToUntitled {
                win.close_to_untitled();
            } else {
                win.on_close_requested();
            }
            if win.exit_requested {
                self.close_window(key);
            } else if let Some(job) = self.close_job.as_mut() {
                job.waiting = Some(key);
                return;
            }
        }
    }

    /// 積んである閉じる頼みを、始められるものが見つかるまで取り出して始める。始めたら true。
    /// 頼みの対象がもう閉じたウィンドウだけ(閉じる順が空)なら何もしない
    fn start_next_close(&mut self) -> bool {
        while let Some(PendingClose {
            scope,
            subject,
            command,
        }) = self.pending_close.pop_front()
        {
            if !self.wins.contains_key(&subject) {
                continue;
            }
            let listing = self.listing_order();
            let queue = close_targets(&self.groups, &listing, self.grouping, scope, subject);
            if queue.is_empty() {
                continue;
            }
            // 終了コマンドは閉じる前に 1 回だけ確認する(複数ウィンドウ閉鎖の確認は出さない)。
            // それ以外で複数ウィンドウを閉じる場合はその確認を出す。
            // どちらも依頼元ウィンドウがオーナー。いいえならクローズ処理を開始しない
            let ask_exit = command == Some(AppCommand::ExitApp)
                && needs_exit_confirm(self.common.prefs.confirm_exit, self.wins.len());
            let ask_multiple = command != Some(AppCommand::ExitApp)
                && needs_close_confirm(self.common.prefs.confirm_close_multiple, queue.len());
            if (ask_exit || ask_multiple)
                && let Some(win) = self.wins.get_mut(&subject)
            {
                // 確認の間は、タスクトレイの口を止める
                let (yes, key_lost) = pause_tray(self.tray.as_deref(), || {
                    (!ask_exit || win.confirm_exit())
                        && (!ask_multiple || win.confirm_close_multiple(queue.len()))
                });
                self.after_direct_dialog(key_lost);
                if !yes {
                    continue;
                }
            }
            self.exit_after_close = false;
            self.close_job = Some(CloseJob {
                queue: queue.into(),
                waiting: None,
                scope,
                exits: command.is_some_and(|c| exits_after_close(c, self.resident)),
            });
            return true;
        }
        false
    }

    /// 次の周回で確認表示のため即時実行(Poll)すべきか。順次クローズ処理があり、確認通知が残っているウィンドウを待っているとき。
    /// キューに積まれた要求がある場合も即時実行する
    fn close_job_needs_poll(&self) -> bool {
        if self.close_job.is_none() {
            return !self.pending_close.is_empty();
        }
        self.close_job
            .as_ref()
            .is_some_and(|job| match job.waiting {
                None => true,
                Some(key) => self.wins.get(&key).is_some_and(Win::has_notices),
            })
    }

    /// すべてのウィンドウを閉じる(`QuitAll`・`ExitApp`・`CloseAll`)・頼んだウィンドウ以外を閉じる(`CloseOthers`)頼みを積む。
    /// すべて閉じる(編集の全終了)は(無題)を残さない。グループ化のときは、隠れているタブを先に閉じる順。
    /// 閉じる順の列が進んでいる間に来た頼みは積み、今の流れが終わってから始める
    fn request_close(&mut self, origin: WinKey, command: AppCommand) {
        let scope = if close_command_closes_all(command) {
            CloseScope::AllGroups
        } else {
            CloseScope::OthersInGroup
        };
        self.pending_close.push_back(PendingClose {
            scope,
            subject: origin,
            command: Some(command),
        });
    }

    /// ウィンドウの並べ方などの頼みを行う
    fn arrange(&mut self, origin: WinKey, kind: ArrangeKind) {
        let Some(win) = self.wins.get(&origin) else {
            return;
        };
        // 並べる対象は、見えているウィンドウだけ(隠れているタブは、次に見せるときに枠の位置を写す)
        let shown = |k: WinKey| {
            self.wins
                .get(&k)
                .is_some_and(|w| w.main_ops.is_visible(w.owner()))
        };
        let natives: Vec<NativeWindow> = visible_targets(&self.order, &shown)
            .iter()
            .filter_map(|k| self.wins.get(k))
            .map(Win::owner)
            .collect();
        match kind {
            ArrangeKind::Cascade => win.main_ops.cascade(&natives, win.owner()),
            ArrangeKind::Stacked => win.main_ops.tile(&natives, win.owner(), true),
            ArrangeKind::SideBySide => win.main_ops.tile(&natives, win.owner(), false),
        }
        // 並べた分の大きさの変化は、各ウィンドウが覚えない
        for win in self.wins.values_mut() {
            win.note_arranged();
        }
    }

    /// 2 つのウィンドウ(`left` が左、`right` が右)を、`left` のあるモニターの作業領域の左半分・右半分に置く。
    /// ほかのウィンドウは動かさない。グループ化のとき、2 つが同じタブのグループにあれば、相手を新しいグループに分けてから置く。
    /// 相手のグループで相手のタブが見えていなければ、そのタブに切り替える
    fn place_side_by_side(&mut self, left: WinKey, right: WinKey) {
        if self.grouping {
            let group = self.groups.group_of(left);
            if group.is_some() && group == self.groups.group_of(right) {
                self.separate_tab(right, None);
            }
            // 相手のタブが隠れているなら見せる(分けたあとは、相手が今のタブ)
            self.activate(right);
        }
        let (Some(a), Some(b)) = (self.wins.get(&left), self.wins.get(&right)) else {
            return;
        };
        a.main_ops.place_side_by_side(a.owner(), b.owner());
        // 並べた分の大きさの変化は、各ウィンドウが覚えない
        for win in self.wins.values_mut() {
            win.note_arranged();
        }
    }

    /// `path` と同じファイルを開いているウィンドウ(開いた順で最初のもの。読み込み中も含む。無題は除く)。
    /// 同じファイルかの見分け方は `openfile::same_identity`。開いているファイルの一覧は持たず、その場で全ウィンドウを見る
    fn find_open(&self, path: &Path) -> Option<WinKey> {
        let store = &*self.common.file_store;
        let mut target: Option<FileIdentity> = None;
        for key in &self.order {
            let Some(doc_path) = self.wins.get(key).and_then(Win::doc_path) else {
                continue;
            };
            let target = target.get_or_insert_with(|| FileIdentity::of(store, path));
            if same_identity(target, &FileIdentity::of(store, doc_path)) {
                return Some(*key);
            }
        }
        None
    }

    /// 開いているファイル(パスのある文書)と、その変更の有無(開いた順)
    fn open_file_snapshot(&self) -> Vec<(std::path::PathBuf, bool)> {
        self.order
            .iter()
            .filter_map(|k| self.wins.get(k))
            .filter_map(|w| {
                w.doc_path()
                    .map(|p| (p.to_path_buf(), w.has_unsaved_input()))
            })
            .collect()
    }

    /// 開く依頼の並びを、順に行う。開いているウィンドウがあれば前に出し、無ければ、頼んだウィンドウが空で
    /// `allow_current` ならそのウィンドウで、それ以外は新しいウィンドウで開く(今のウィンドウの保存の確認はしない)。
    /// 最後に開いた(前面に出した)ウィンドウを前面に出す。新規ウィンドウを作れなかったら依頼元ウィンドウに通知し、
    /// 残りは開かない。`choice` は起動引数 `-GROUP` の指定(新規タブ・新規ウィンドウで開くもののみ対象)。
    /// 戻りは、開いた(前に出した)ウィンドウ(依頼の順)
    fn open_requests(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: WinKey,
        requests: Vec<OpenRequest>,
        allow_current: bool,
        external: bool,
        choice: GroupChoice,
    ) -> Vec<WinKey> {
        let mut opened: Vec<WinKey> = Vec::new();
        let mut last: Option<WinKey> = None;
        // 外から来た依頼は、設定 `open_new_window` がオンなら、新しいグループで開く
        let new_group = external && self.common.prefs.tab.open_new_window;
        // `-GROUP` で選んだ番号のグループの今のタブ(そのグループに新しいタブを足す)
        let nth = match choice {
            GroupChoice::Nth(i) => self.groups.current_of(i),
            _ => None,
        };
        // 新しいグループを選んだとき、最初のファイルで作ったグループのタブ(2 つ目からは、そのタブに足す)
        let mut made: Option<WinKey> = None;
        for request in requests {
            let found = self.find_open(&request.path);
            let current_empty = self.wins.get(&origin).is_some_and(Win::is_empty_window);
            let target = target_in_group(
                decide_target(
                    found,
                    allow_current,
                    current_empty,
                    self.grouping,
                    new_group,
                    origin,
                ),
                choice,
                origin,
                nth,
                made,
            );
            // 大きいファイルは、ウィンドウ(タブ)を作る前に確認する(いいえなら、空のウィンドウを残さない)
            if vets_large_open(&target) && !self.confirm_large_open(origin, &request.path) {
                continue;
            }
            let key = match target {
                OpenWhere::Existing(key) => {
                    // 隠れているタブなら、そのタブに切り替えてから(二重に開かない)
                    self.activate(key);
                    if let Some(win) = self.wins.get_mut(&key) {
                        win.show_existing(&request);
                    }
                    key
                }
                OpenWhere::Current(origin) => {
                    if let Some(win) = self.wins.get_mut(&origin) {
                        win.open_request_confirmed(&request);
                    }
                    origin
                }
                target @ (OpenWhere::NewTab(_) | OpenWhere::NewWindow) => {
                    let place = match target {
                        OpenWhere::NewTab(o) => Place::TabOf(o),
                        _ => Place::NewGroup,
                    };
                    match self.open_window_in(event_loop, false, place) {
                        Ok(key) => {
                            if let Some(win) = self.wins.get_mut(&key) {
                                win.open_request_confirmed(&request);
                            }
                            if choice == GroupChoice::New {
                                made.get_or_insert(key);
                            }
                            key
                        }
                        Err(text) => {
                            self.report_error(origin, strings::error_new_window_failed(&text));
                            break;
                        }
                    }
                }
            };
            self.collect(key);
            opened.push(key);
            last = Some(key);
        }
        if let Some(key) = last {
            self.activate(key);
        }
        opened
    }

    /// 印のウィンドウに対して `f` を実行し、その後にリクエスト回収と条件の再配信を行う(閉鎖済みなら何もしない)
    fn with_win(&mut self, key: WinKey, f: impl FnOnce(&mut Win)) {
        let Some(win) = self.wins.get_mut(&key) else {
            return;
        };
        f(win);
        self.collect(key);
    }

    /// ウィンドウのリクエストを回収し、検索・置換・行ジャンプの条件に変化があれば他ウィンドウへ配信する
    fn collect(&mut self, key: WinKey) {
        let Some(win) = self.wins.get_mut(&key) else {
            return;
        };
        let requests = win.take_requests();
        // 検索の条件を共有しない設定のときは、検索の部分は比べも配りもしない(置換・Grep・比較・行ジャンプは共有のまま)
        let share = self.common.prefs.search_share_conditions;
        let changed = win
            .conds_differ(&self.conds, share)
            .then(|| win.export_conds());
        self.requests.extend(requests.into_iter().map(|r| (key, r)));
        if let Some(conds) = changed {
            for (k, other) in &mut self.wins {
                if *k != key {
                    other.import_conds(&conds, share);
                }
            }
            self.conds = conds;
        }
    }

    /// 通知待ちウィンドウのダイアログ等を表示する。表示中は他ウィンドウ(とそのアウトラインウィンドウ)を
    /// 操作不可にする(モーダル中は他ウィンドウのイベントが滞留するだけのため)。
    /// 対象ウィンドウは貸し出し中だけマップから外す(マップ内の他ウィンドウのみを切り替えるため)
    fn show_notices_of(&mut self, key: WinKey) {
        // 非表示タブ(または最小化グループ)の通知は、そのタブに切り替えてから表示する
        self.reveal(key);
        let Some(mut win) = self.wins.remove(&key) else {
            return;
        };
        // 他ウィンドウで開いているファイルパス(名前を付けて保存時の重複確認用)。
        // ダイアログ中は他ウィンドウの文書は変わらない(イベントが処理されない)ため、表示前のスナップショットで十分
        win.other_paths = self
            .wins
            .values()
            .filter_map(|w| w.doc_path().map(Path::to_path_buf))
            .collect();
        let mut key_lost = false;
        let shown = win.show_notices(&mut |blocked| {
            key_lost |= block_windows(&mut self.wins, self.tray.as_deref(), blocked);
        });
        win.other_paths.clear();
        self.wins.insert(key, win);
        if key_lost {
            self.tray_hotkey_lost();
        }
        if shown {
            // ダイアログ表示前に届いていたタスクトレイ通知を破棄する(閉鎖直後に遅れてメニューが出ないため)
            self.drop_pending_tray();
        }
        // ダイアログ表示していた場合はイベントループを起こす(待機中に溜まったイベントを流す)
        if shown {
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
    }

    /// ウィンドウ管理ダイアログを表示する(`origin` がオーナー)。表示中は他ウィンドウを無効化する(通知時と同様)。
    /// 閉じた後に、一覧から削除されたウィンドウを順に閉じ、選択アクション(前面表示・閉じる・上書き保存)を実行する。
    /// 閉じる・上書き保存は対象を前面に出してから通常経路で行う
    fn window_manager(&mut self, origin: WinKey) {
        // 隠れているタブ(または最小化しているグループ)は、そのタブに切り替えてから出す
        self.reveal(origin);
        let entries: Vec<ManagerEntry> = self
            .window_keys()
            .iter()
            .filter_map(|(k, group)| self.wins.get(k).map(|w| w.manager_entry(*group)))
            .collect();
        // このウィンドウは、貸している間、表から外す(表の中のほかのウィンドウだけを止めるため)
        let Some(mut win) = self.wins.remove(&origin) else {
            return;
        };
        let state = ManagerState::new(entries, origin, win.name_style());
        let mut key_lost = false;
        let result = win.window_manager_dialog(&state, &mut |blocked| {
            key_lost |= block_windows(&mut self.wins, self.tray.as_deref(), blocked);
        });
        self.wins.insert(origin, win);
        if key_lost {
            self.tray_hotkey_lost();
        }
        self.drop_pending_tray();
        // 出している間に溜まったイベントが流れるように、イベントのループを起こす
        let _ = self.proxy.send_event(UserEvent::Wake);
        let close_tab = |key: WinKey| PendingClose {
            scope: CloseScope::Tab,
            subject: key,
            command: None,
        };
        for key in result.removed {
            self.pending_close.push_back(close_tab(key));
        }
        match result.follow {
            Some(Follow::Activate(key)) => self.activate(key),
            Some(Follow::Close(key)) => {
                self.activate(key);
                self.pending_close.push_back(close_tab(key));
            }
            Some(Follow::Save(key)) => {
                self.activate(key);
                self.with_win(key, |w| w.push_notice(crate::edit::Notice::Save));
            }
            None => {}
        }
    }

    /// 外部からの依頼に関する通知先ウィンドウ: 最後にフォーカスを得たウィンドウ。まだ無ければ開いた順の先頭
    fn origin_window(&self) -> Option<WinKey> {
        self.active
            .filter(|k| self.wins.contains_key(k))
            .or_else(|| self.order.first().copied())
    }

    /// 復元用の書き出しの置き場所を、裏で調べ始める。動いているプロセスの組には触れない。
    /// 設定の置き場所を使わないとき(置き場所が無いとき)は、調べない
    fn start_recovery_scan(&self) {
        let Some(dir) = self.common.recovery_dir.clone() else {
            return;
        };
        let (store, proxy) = (self.common.file_store.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let alive = |o: reppuu_core::ProcessId| {
                store.process_start(o.pid).is_some_and(|s| s == o.start)
            };
            let scan = reppuu_core::scan_recovery(&dir, &alive);
            let _ = proxy.send_event(UserEvent::RecoveryScan(scan));
        });
    }

    /// 調べた結果が届いた: 復元できる組があれば、最初のウィンドウで尋ねる
    fn on_recovery_scan(&mut self, scan: reppuu_core::Scan) {
        if scan.found.is_empty() {
            return;
        }
        let Some(origin) = self.origin_window() else {
            return;
        };
        if let Some(win) = self.wins.get_mut(&origin) {
            win.push_notice(crate::edit::Notice::RecoverAsk(scan.found));
        }
    }

    /// あとから起動した烈風の依頼が届いた(読めなかったものは捨てる)。
    /// 最初のウィンドウができる前なら、できてから行う
    fn on_external(&mut self, result: Result<Box<Delivery>, String>) {
        let delivery = match result {
            Ok(delivery) => *delivery,
            Err(_) => return,
        };
        if !self.started {
            self.pending_external.push(delivery);
        } else if !self.wins.is_empty() || self.resident {
            // 常駐しているときは、ウィンドウが無くても開ける(`-NOWIN` のあと・すべて閉じたあと)
            self.handle_external(delivery);
        }
    }

    /// 外部からの依頼を実行キューへ積む(ハブへのリクエストとして、イベント処理後の `run_delivery` が実行する)。
    /// 同時オープン上限を超えたファイルは開かずに通知する
    fn handle_external(&mut self, mut delivery: Delivery) {
        let dropped = limit_open_count(&mut delivery.requests, self.common.prefs.drop_max);
        // ウィンドウが 1 つも無いとき(常駐のあと)は、頼み元の無い印で行う
        let origin = self.origin_window().unwrap_or(NO_WINDOW);
        // ウィンドウが無ければ、次に開いたウィンドウのステータスバーに出す
        if dropped > 0 {
            self.notify_status(strings::drop_others_ignored(dropped));
        }
        self.requests
            .push((origin, HubRequest::Delivered(Box::new(delivery))));
    }

    /// 渡された依頼を、起動のときと同じに当てる。Grep を始める依頼(ファイルは開かない)は、新しいウィンドウで始める。
    /// そうでなければ、ファイルの指定があれば、開く先の決まりで(今のウィンドウは使わず)開く(開いていれば前に出す)。
    /// 無ければ、空の新しいウィンドウ。グループ(`-GROUP`)・タイプ(`-TYPE`)・外側の大きさと位置は、新しく作る最初のウィンドウに当てる。
    /// Grep のパネルを開く依頼は、開く最初のウィンドウに開く
    fn run_delivery(&mut self, event_loop: &ActiveEventLoop, origin: WinKey, delivery: Delivery) {
        let Delivery {
            startup,
            requests,
            grep,
            panel,
            output,
        } = delivery;
        let choice = decide_group(self.grouping, startup.group, self.groups.len());
        let nth = match choice {
            GroupChoice::Nth(i) => self.groups.current_of(i),
            _ => None,
        };
        self.pending_geometry = Some(startup.geometry).filter(|g| !g.is_empty());
        // Grep を始める依頼
        if let (Some(launch), None) = (&grep, &panel) {
            let place = place_in_group(choice, origin, nth, Place::TabOf(origin));
            let eol_mode = self.common.prefs.eol_mode();
            let cwd = std::env::current_dir().ok();
            let args = launch.to_grep_args();
            let library =
                crate::extlib::regex_library_if(&self.common.regex_lib, args.options.regex);
            match crate::grep_ui::request_from_args_with(
                &args,
                cwd.as_deref(),
                eol_mode,
                library.as_ref(),
            ) {
                Ok(request) => {
                    self.start_grep_window(event_loop, origin, Box::new(request), place);
                }
                Err(e) => match self.wins.get_mut(&origin) {
                    Some(win) => win.push_notice(e.into_notice()),
                    // ウィンドウが無いときは、オーナー無しのメッセージボックスで表示する
                    None => self.report_error(origin, e.text()),
                },
            }
            self.pending_geometry = None;
            return;
        }
        // アウトプットウィンドウを前面に出す(`-DEBUGMODE`。コマンド「アウトプット」と同じ。ファイルは開かない)
        if output {
            self.show_output(event_loop, origin);
            self.pending_geometry = None;
            return;
        }
        // ファイルを開く・空の新しいウィンドウを開く
        let opened = if requests.is_empty() {
            let place = place_in_group(choice, origin, nth, new_window_place(false, origin));
            match self.open_window_in(event_loop, false, place) {
                Ok(key) => {
                    if let Some(ext) = &startup.type_ext {
                        self.with_win(key, |w| w.apply_launch_type(ext));
                    }
                    self.activate(key);
                    vec![key]
                }
                Err(text) => {
                    self.report_error(origin, strings::error_new_window_failed(&text));
                    Vec::new()
                }
            }
        } else {
            self.open_requests(event_loop, origin, requests, false, true, choice)
        };
        self.pending_geometry = None;
        // Grep のパネル: 開く最初のウィンドウに開く
        if let (Some(launch), Some(&first)) = (&panel, opened.first()) {
            let args = Box::new(launch.to_grep_args());
            self.with_win(first, |w| {
                w.push_notice(crate::edit::Notice::GrepPanel(args));
            });
        }
    }

    /// Grep 結果ウィンドウを `place` に作成し、そこで Grep を開始する(同時実行は 1 つのみ。実行中なら
    /// `origin` ウィンドウに通知する)。開始したらその結果ウィンドウを返す
    fn start_grep_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: WinKey,
        mut request: Box<crate::grep_ui::GrepRequest>,
        place: Place,
    ) -> Option<WinKey> {
        // 同時に動かせるのは 1 つ
        if self.wins.values().any(Win::grep_running) {
            self.report_error(origin, tr(Id::GrepRunning).to_string());
            return None;
        }
        self.fill_open_files(&mut request);
        match self.open_window_in(event_loop, false, place) {
            Ok(key) => {
                self.with_win(key, |w| w.start_grep(*request));
                self.activate(key);
                Some(key)
            }
            // 生成失敗時は依頼元ウィンドウに通知して Grep を開始しない
            Err(text) => {
                self.report_error(origin, strings::error_new_window_failed(&text));
                None
            }
        }
    }

    /// Grep 置換: 始める時点で開いているファイルと変更の有無を、裏へ渡すために依頼に入れる
    fn fill_open_files(&self, request: &mut crate::grep_ui::GrepRequest) {
        if let Some(r) = &mut request.replace {
            r.open_files = self.open_file_snapshot();
        }
    }

    /// すべて保存: すべてのウィンドウに、開いた順で「すべて保存の 1 つ分」を頼む。保存の終わりは待たない
    fn save_all_windows(&mut self) {
        for key in self.listing_order() {
            self.with_win(key, |w| {
                w.save_for_all();
            });
        }
    }

    /// ウィンドウを閉じる。現在の文書位置を履歴に記録し、アウトラインウィンドウを破棄キューへ引き取り、
    /// 残りのリソース(バックグラウンドの読込・保存・検索ジョブ、描画層、ウィンドウ)を解放する
    fn close_window(&mut self, key: WinKey) {
        // グループのタブを閉じるときは、閉じるウィンドウがまだあるうちに、次のタブを見せる
        self.leave_group(key);
        let Some(mut win) = self.wins.remove(&key) else {
            return;
        };
        self.order.retain(|k| *k != key);
        self.tab_order.retain(|k| *k != key);
        self.tag_stack.forget(key);
        // 出力を受けているアウトプットウィンドウを閉じた場合は外部コマンドを中止する(出力先が無いため)
        self.output_closed(key);
        if self.active == Some(key) {
            self.active = None;
        }
        if let Some(id) = win.window_id() {
            self.by_window.remove(&id);
        }
        win.finish_close();
        self.closing_outlines.push(win.into_outline_window());
    }

    /// 全ウィンドウにこれまでに積まれた通知件数の合計
    fn notices_pushed(&self) -> u64 {
        self.wins.values().map(Win::notices_pushed).sum()
    }

    /// ウィンドウからのリクエストを処理する。次周回を即時実行すべき場合(ウィンドウ作成・ファイルオープン・
    /// 次周回への持ち越し発生時)は true
    fn process_requests(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let mut created = false;
        let mut deferred = false;
        for (origin, request) in std::mem::take(&mut self.requests) {
            match request {
                HubRequest::Open {
                    requests,
                    allow_current,
                    external,
                } => {
                    self.open_requests(
                        event_loop,
                        origin,
                        requests,
                        allow_current,
                        external,
                        GroupChoice::Unspecified,
                    );
                    created = true;
                }
                HubRequest::Delivered(delivery) => {
                    self.run_delivery(event_loop, origin, *delivery);
                    created = true;
                }
                HubRequest::NewWindow | HubRequest::NewGroup => {
                    // 新規作成は、グループ化のときは同じグループの新しいタブ。新しいグループは、頼まれたときだけ
                    let place = new_window_place(matches!(request, HubRequest::NewGroup), origin);
                    match self.open_window_in(event_loop, false, place) {
                        Ok(key) => {
                            created = true;
                            self.activate(key);
                        }
                        // 生成失敗時は依頼元ウィンドウに通知して続行する
                        Err(text) => {
                            if let Some(win) = self.wins.get_mut(&origin) {
                                win.push_error(strings::error_new_window_failed(&text));
                                let _ = self.proxy.send_event(UserEvent::Wake);
                            }
                        }
                    }
                }
                HubRequest::TagJump {
                    mut request,
                    has_line,
                    from,
                    close_origin,
                } => {
                    // 行・桁の指定が無く、すでに開いているファイルなら、キャレットはそのまま前に出すだけ
                    if !has_line && self.find_open(&request.path).is_some() {
                        request.caret = None;
                    }
                    self.tag_stack.push(TagOrigin {
                        key: origin,
                        line: from.0,
                        col: from.1,
                    });
                    let opened = self.open_requests(
                        event_loop,
                        origin,
                        vec![request],
                        true,
                        false,
                        GroupChoice::Unspecified,
                    );
                    created = true;
                    // 先が開けて、頼んだウィンドウと違うウィンドウなら、頼んだウィンドウを閉じる
                    // (変更があれば、ふだんの閉じると同じ確認を出し、取り消したら閉じない)
                    if close_origin
                        && opened.last().is_some_and(|key| *key != origin)
                        && self.wins.contains_key(&origin)
                    {
                        self.pending_close.push_back(PendingClose {
                            scope: CloseScope::Tab,
                            subject: origin,
                            command: None,
                        });
                    }
                }
                HubRequest::TagJumpBack => {
                    // 閉じたウィンドウの記録は飛ばして、いちばん新しい元へ戻る
                    let wins = &self.wins;
                    match self.tag_stack.pop_alive(|k| wins.contains_key(&k)) {
                        Some(o) => {
                            // 元のタブへ切り替える(隠れていれば、グループを前に出す)
                            self.activate(o.key);
                            self.with_win(o.key, |w| w.tag_back_to(o.line, o.col));
                        }
                        None => {
                            if let Some(win) = self.wins.get_mut(&origin) {
                                win.tag_jump_failed(true);
                            }
                        }
                    }
                }
                HubRequest::CloseWindows { command } => self.request_close(origin, command),
                HubRequest::CloseScope { scope, subject } => {
                    self.pending_close.push_back(PendingClose {
                        scope,
                        subject,
                        command: None,
                    });
                }
                HubRequest::WindowManager => self.window_manager(origin),
                HubRequest::StepWindow { forward } => {
                    let listing = self.listing_order();
                    if let Some(key) =
                        step_target(&self.groups, &listing, self.grouping, origin, forward)
                    {
                        self.activate(key);
                    }
                }
                HubRequest::SaveAll => self.save_all_windows(),
                HubRequest::Activate(key) => self.activate(key),
                HubRequest::TabOp(op) => self.tab_op(op, origin),
                HubRequest::TabDrop(drop) => self.tab_drop(origin, drop),
                HubRequest::ActivateForMenu { key, index, x, y } => {
                    self.activate(key);
                    // 右ボタンを離した先のウィンドウ(今のタブ)が、タブメニューを出す
                    self.with_win(key, |w| w.arm_tab_menu_at(index, x, y));
                }
                HubRequest::GrepReopen { paths } => {
                    // 閉じたウィンドウは、開き直すものが無い。変更があるなどで開き直せなかったものを返す
                    let mut not_reopened = Vec::new();
                    for path in paths {
                        let Some(key) = self.find_open(&path) else {
                            continue;
                        };
                        let reopened = self
                            .wins
                            .get_mut(&key)
                            .is_some_and(Win::reopen_after_replace);
                        if reopened {
                            self.collect(key);
                        } else {
                            not_reopened.push(path);
                        }
                    }
                    self.with_win(origin, |w| w.grep_reopen_reply(not_reopened));
                }
                HubRequest::Grep(request) => {
                    // 結果は、頼んだウィンドウのグループの新しいタブに出す
                    created |= self
                        .start_grep_window(event_loop, origin, request, Place::TabOf(origin))
                        .is_some();
                }
                HubRequest::Exec(plan) => {
                    created |= self.start_exec(event_loop, origin, *plan);
                }
                HubRequest::ExecCancel => self.cancel_exec(),
                HubRequest::MakeTags(plan) => self.start_tag_make(origin, *plan),
                HubRequest::ShowOutput => {
                    created |= self.show_output(event_loop, origin).is_some();
                }
                HubRequest::Diff { target, settings } => {
                    // 相手本文のスナップショット(チャンクを共有)。ウィンドウ不在・読込中なら依頼元に通知する
                    let other = self
                        .wins
                        .get(&target)
                        .map(|w| (!w.editor.doc.is_loading()).then(|| w.editor.doc.buffer.clone()));
                    self.with_win(origin, |w| match other {
                        Some(Some(buffer)) => {
                            w.start_diff(crate::diff_ui::DiffSource::Buffer(buffer), *settings);
                        }
                        Some(None) => w.diff_failed(crate::diff_ui::DiffFailure::Loading),
                        None => w.diff_failed(crate::diff_ui::DiffFailure::NoTarget),
                    });
                }
                HubRequest::Compare {
                    target,
                    side_by_side,
                } => {
                    // 相手本文のスナップショット(チャンクを共有)・キャレット位置・本文世代。
                    // ウィンドウ不在・読込中なら依頼元に通知する
                    let other = self.wins.get(&target).map(|w| {
                        (!w.editor.doc.is_loading()).then(|| crate::diff_ui::CompareOther {
                            buffer: w.editor.doc.buffer.clone(),
                            caret: w.editor.caret(),
                            generation: w.text_generation(),
                        })
                    });
                    self.with_win(origin, |w| match other {
                        Some(Some(o)) => w.start_compare(target, o, side_by_side),
                        Some(None) => w.diff_failed(crate::diff_ui::DiffFailure::Loading),
                        None => w.diff_failed(crate::diff_ui::DiffFailure::NoTarget),
                    });
                }
                HubRequest::CompareDone {
                    target,
                    found,
                    other_generation,
                    side_by_side,
                } => {
                    // 相手が閉じられた・比べている間に書き換えられたときは、結果を捨てる(位置がずれるため)
                    let Some(now_generation) = self.wins.get(&target).map(Win::text_generation)
                    else {
                        self.with_win(origin, |w| {
                            w.diff_status_notice(tr(Id::CompareOtherClosed));
                        });
                        continue;
                    };
                    if now_generation != other_generation {
                        self.with_win(origin, |w| {
                            w.diff_status_notice(tr(Id::DiffCanceledByEdit));
                        });
                        continue;
                    }
                    if let Some((mine, theirs)) = found {
                        self.with_win(origin, |w| w.compare_move_caret(mine));
                        self.with_win(target, |w| w.compare_move_caret(theirs));
                    }
                    self.with_win(origin, |w| w.compare_message(found.is_some())); // 違いの有無に依らず、左右に並べる。最後に、頼んだウィンドウを前に出す
                    if side_by_side {
                        self.place_side_by_side(origin, target);
                    }
                    self.activate(origin);
                }
                HubRequest::Recover(found) => {
                    let mut last: Option<WinKey> = None;
                    for f in found {
                        // 頼んだウィンドウが空ならそのウィンドウで(最初の 1 つ)、それ以外は新しいウィンドウで開く
                        let key = if self.wins.get(&origin).is_some_and(Win::is_empty_window) {
                            origin
                        } else {
                            match self.open_window_in(event_loop, false, Place::TabOf(origin)) {
                                Ok(key) => key,
                                Err(text) => {
                                    if let Some(win) = self.wins.get_mut(&origin) {
                                        win.push_error(strings::error_new_window_failed(&text));
                                        let _ = self.proxy.send_event(UserEvent::Wake);
                                    }
                                    break;
                                }
                            }
                        };
                        if let Some(win) = self.wins.get_mut(&key) {
                            win.open_recovered(f);
                        }
                        self.collect(key);
                        last = Some(key);
                        created = true;
                    }
                    if let Some(key) = last {
                        self.activate(key);
                    }
                }
                HubRequest::Arrange(kind) => self.arrange(origin, kind),
                HubRequest::MinimizeAll => {
                    // 見えているウィンドウだけ(隠れているタブは、最小化すると見えてしまう)
                    let shown = |k: WinKey| {
                        self.wins
                            .get(&k)
                            .is_some_and(|w| w.main_ops.is_visible(w.owner()))
                    };
                    for key in visible_targets(&self.order, &shown) {
                        if let Some(win) = self.wins.get(&key) {
                            win.main_ops.minimize(win.owner());
                        }
                    }
                }
                HubRequest::KeysChanged => {
                    for (key, win) in &mut self.wins {
                        if *key != origin {
                            win.refresh_keys();
                        }
                    }
                }
                HubRequest::MenuBarChanged => {
                    // メニューを開いているウィンドウがあれば閉じ終えるまで待つ。
                    // 全ウィンドウで項目番号とアイコンの対応をそろえるため、一括で差し替える
                    let mut open = false;
                    for win in self.wins.values() {
                        open |= win.close_open_menu();
                    }
                    if open {
                        // 閉じるのは呼び出しから戻ったあと。イベントを待たずに、次の回でもう一度行う
                        self.requests.push((origin, HubRequest::MenuBarChanged));
                        deferred = true;
                    } else {
                        for win in self.wins.values_mut() {
                            win.replace_menu_bar();
                        }
                    }
                }
                HubRequest::ToolbarChanged => {
                    for win in self.wins.values_mut() {
                        win.toolbar_layout_changed();
                    }
                }
                HubRequest::IconFilesChanged => {
                    for win in self.wins.values() {
                        win.refresh_window_icon();
                    }
                    self.refresh_tray_icon();
                }
                HubRequest::SettingsChanged { settings, prefs } => {
                    for (key, win) in &mut self.wins {
                        if *key != origin {
                            win.adopt_settings((*settings).clone(), (*prefs).clone());
                        }
                    }
                    self.common.settings_values = *settings;
                    self.common.prefs = *prefs;
                    // タスクトレイの設定が変わっていれば、すぐ当てる(アイコン・キー・常駐)
                    self.apply_tray_plan();
                }
            }
        }
        created || deferred
    }
}

/// 2 つのウィンドウが起こしてほしい時刻の指定を 1 つにまとめる: 待たずに回す(Poll)が最優先、
/// 次に、いちばん早い時刻、どちらも無ければ待つ
fn merge_flow(a: ControlFlow, b: ControlFlow) -> ControlFlow {
    match (a, b) {
        (ControlFlow::Poll, _) | (_, ControlFlow::Poll) => ControlFlow::Poll,
        (ControlFlow::WaitUntil(x), ControlFlow::WaitUntil(y)) => ControlFlow::WaitUntil(x.min(y)),
        (ControlFlow::WaitUntil(t), ControlFlow::Wait)
        | (ControlFlow::Wait, ControlFlow::WaitUntil(t)) => ControlFlow::WaitUntil(t),
        (ControlFlow::Wait, ControlFlow::Wait) => ControlFlow::Wait,
    }
}

impl ApplicationHandler<UserEvent> for Hub {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        // 最初のウィンドウが、最初のグループになる
        self.grouping = self.grouping_wanted();
        // タスクトレイの方針(アイコン・常駐・呼び出しホットキー)を初回ウィンドウより先に適用する。
        // 常駐フラグは初回周回前に立てる(`-NOWIN` ではウィンドウ不在でも終了しないため)
        self.apply_tray_plan();
        // タスクトレイのホスト生成に失敗した場合は `-NOWIN` を取り消し通常起動する(不可視プロセスを残さない)
        if self.no_window && self.tray.is_none() {
            self.no_window = false;
        }
        if self.no_window {
            // ウィンドウを出さずに起動する。あとで最初に開くウィンドウを、起動のときの最初のウィンドウとして扱う
            // (その中で、前回の異常終了で残した書き出しの調べも始める)。待たせていた依頼は、待たせずに開く
            self.first_deferred = true;
            for delivery in std::mem::take(&mut self.pending_external) {
                self.handle_external(delivery);
            }
            return;
        }
        // 最初のウィンドウができたあとの仕事は、`open_window_in` が行う(`after_first_window`)
        if let Err(e) = self.open_window(event_loop, true) {
            eprintln!("{e}");
            self.failed = true;
            event_loop.exit();
        }
    }

    /// イベントループ終了時: 開いている HTML ヘルプウィンドウを閉じる
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.cancel_tag_make();
        self.common.help_viewer.close_all();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        // 外部コマンドの出力はアウトプットウィンドウを生成することがあるため、イベントループを渡す
        if matches!(event, UserEvent::Exec) {
            self.pump_exec(event_loop);
        } else {
            self.handle_user_event(event);
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(&key) = self.by_window.get(&id) else {
            return;
        };
        if matches!(event, WindowEvent::Focused(true)) {
            self.active = Some(key);
        }
        self.with_win(key, |w| w.on_window_event(event));
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.wait_round(event_loop);
    }
}

impl Hub {
    fn handle_user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::LoadProgress(k) => self.with_win(k, Win::pump_loader),
            UserEvent::SaveProgress(k) => self.with_win(k, Win::pump_saver),
            UserEvent::Background(k) => self.with_win(k, Win::pump_background),
            UserEvent::RowCount(k) => self.with_win(k, Win::pump_rowcount),
            UserEvent::Highlight(k) => self.with_win(k, Win::pump_hl),
            UserEvent::CsvCount(k) => self.with_win(k, Win::pump_csv),
            UserEvent::Grep(k) => self.with_win(k, Win::pump_grep),
            UserEvent::GrepCheck(k) => self.with_win(k, Win::pump_grep_check),
            UserEvent::Outline(k) => self.with_win(k, Win::pump_outline),
            UserEvent::TableFilter(k) => self.with_win(k, Win::pump_filter),
            UserEvent::FileTree(k) => self.with_win(k, Win::pump_file_tree),
            UserEvent::KeywordDicts(k) => self.with_win(k, Win::pump_keyword_dicts),
            UserEvent::Diff(k) => self.with_win(k, Win::pump_diff),
            // 外部コマンドの出力は `user_event` が `pump_exec` で処理する。起床専用の通知(`Wake`)も何もしない
            UserEvent::Exec | UserEvent::Wake => {}
            UserEvent::TagMake => self.pump_tag_make(),
            UserEvent::Watch(k) => self.with_win(k, Win::pump_watch),
            UserEvent::Recovery(k) => self.with_win(k, Win::pump_recovery),
            UserEvent::RecoveryScan(scan) => self.on_recovery_scan(scan),
            UserEvent::OutlineWindow(k, ev) => self.with_win(k, |w| w.on_outline_event(ev)),
            UserEvent::Menu(k, id, generation) => {
                self.with_win(k, |w| w.on_menu_command(id, generation));
            }
            UserEvent::OsKey(k, key) => self.with_win(k, |w| w.on_os_key(key)),
            UserEvent::Drop(k, ev) => self.with_win(k, |w| w.on_drop_event(ev)),
            UserEvent::External(result) => self.on_external(result),
            UserEvent::Tray(event) => self.on_tray_event(event),
        }
    }

    /// イベント処理完了後のハブ主処理(`about_to_wait` の本体)
    fn wait_round(&mut self, event_loop: &ActiveEventLoop) {
        let mut flow = ControlFlow::Wait;
        let mut closing: Vec<WinKey> = Vec::new();
        // グループ化設定が変更されていればウィンドウを統合・分離する
        self.sync_grouping();
        // 開いているファイルが替わっていればメニュー表示用に全ウィンドウへ配信する(各ウィンドウの同期より先)
        self.sync_windows();
        for key in self.order.clone() {
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            // ドロップされたパスはイベント処理を抜けたここでまとめて扱う
            win.process_drops();
            // 通知待ちのまま非表示で再描画イベントを受けていないウィンドウ(グループの初回タブが
            // 描画前に隠れた等)は表示させる。表示で再描画通知が来て次周回で通知を出せる
            if win.notices_wait_for_show() {
                self.reveal(key);
            }
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            // 各種通知(エラー、確認、メニュー、ダイアログ)はイベント処理を抜けたここで表示する
            if win.has_notices() {
                self.show_notices_of(key);
            }
            self.collect(key);
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            if win.exit_requested {
                closing.push(key);
                continue;
            }
            flow = merge_flow(flow, win.tick(Instant::now()));
            if win.exit_requested {
                closing.push(key);
            }
            self.collect(key);
        }
        for key in closing {
            self.close_window(key);
        }
        // 破棄中のアウトラインウィンドウのツリー項目削除を 1 ステップずつ進める。残っている間は待機しない
        self.closing_outlines.retain(|outline| outline.work());
        if !self.closing_outlines.is_empty() {
            flow = ControlFlow::Poll;
        }
        // 新規ウィンドウ作成・ファイルオープン時は、次周回で起床時刻とオープン印を更新する。
        // リクエスト処理中に新規通知が積まれた場合も次周回で処理する
        // (イベント到着を待たない。新規積み増し時のみのため、出せない残通知で無限回転はしない)
        let pushed_before = self.notices_pushed();
        if self.process_requests(event_loop) {
            flow = ControlFlow::Poll;
        }
        // タスクトレイアクションの処理(メニュー表示・選択項目実行)。ウィンドウが無くても実行する
        if self.process_tray(event_loop) {
            flow = ControlFlow::Poll;
        }
        if self.notices_pushed() != pushed_before {
            flow = ControlFlow::Poll;
        }
        // 順次クローズ処理(すべて閉じる・他を閉じる)を 1 件ずつ進める(確認表示は次周回)
        self.advance_close_job();
        if self.close_job_needs_poll() {
            flow = ControlFlow::Poll;
        }
        // 最後のウィンドウを閉じたらアプリを終了する(破棄中のアウトラインウィンドウは終了時に OS が片付ける)
        if self.started
            && self.wins.is_empty()
            && quits_when_empty(self.resident, self.exit_after_close)
        {
            event_loop.exit();
            return;
        }
        event_loop.set_control_flow(flow);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/hub/tests.rs"]
mod tests;
