//! ハブにおけるタスクトレイ操作: 設定の反映(アイコン・呼び出しホットキー・常駐)、メニュー表示、選択アクション実行。
//!
//! メニューはイベント受信時には直接開かず、フラグを立てて `wait_round` 内で表示する。表示中はダイアログと同様に
//! 全ウィンドウを落ち着かせて操作不可にし(`block_windows`)、タスクトレイホストにも一時停止を通知する。
//! ウィンドウ不在時(`-NOWIN` 直後・全閉鎖後)でも新規ウィンドウ作成やオーナー無しダイアログ表示などで動作する。
//! 動作方針・メニュー構成ルールは `tray.rs`(純粋関数)。

use std::path::{Path, PathBuf};

use reppuu_config::{FavoriteKind, same_path};
use reppuu_platform::{MessageButtons, MessageKind};

use super::*;
use crate::edit::Notice;
use crate::iconfiles;
use crate::recent::{FavoriteMarks, ask_large_open_with, large_file_len_in, recent_file_request};
use crate::save::{OpenDialogParts, dialog_start_folder_of, run_open_dialog};
use crate::tray::{TrayMenuInput, hotkey_failed_text, tray_menu};

impl Hub {
    /// 設定と起動条件からタスクトレイ動作方針を決定して適用する(起動時・設定変更時)。
    /// アイコン表示/非表示、キー変更時のみの再登録、常駐ON/OFF(終了判定は `wait_round` 末尾のルールに従う)
    pub(super) fn apply_tray_plan(&mut self) {
        let plan = tray_plan(self.tray_usable, self.no_window, &self.common.prefs.tray);
        if plan.icon && self.tray.is_none() {
            let proxy = self.proxy.clone();
            if let Ok(host) = reppuu_platform_win::create_tray_host(Box::new(move |event| {
                let _ = proxy.send_event(UserEvent::Tray(event));
            })) {
                // 置かれたアプリのアイコンがあれば、出す前に替える
                if let Some(file) = iconfiles::tray_icon_file() {
                    host.set_icon_file(Some(&file));
                }
                self.tray = Some(host);
            }
        }
        // 口を作れなかったときは、常駐しない(アイコンも無いまま、見えないプロセスを残さない)
        self.resident = plan.resident && self.tray.is_some();
        if let Some(host) = self.tray.as_deref() {
            if plan.icon && !self.tray_icon_shown {
                // 出せなかったときは何もしない(エクスプローラーが作り直されたとき、口が出し直す)
                let _ = host.show_icon(tr(Id::AppName));
                self.tray_icon_shown = true;
            } else if !plan.icon && self.tray_icon_shown {
                host.hide_icon();
                self.tray_icon_shown = false;
            }
        }
        self.apply_tray_hotkey(if self.tray.is_some() {
            plan.hotkey
        } else {
            None
        });
    }

    /// 配置済みアイコンファイルが変更された際のタスクトレイアイコン再適用(無ければ exe 内蔵アイコン)
    pub(super) fn refresh_tray_icon(&self) {
        if let Some(host) = self.tray.as_deref() {
            host.set_icon_file(iconfiles::tray_icon_file().as_deref());
        }
    }

    /// 呼び出しホットキーを `want`(None で解除)に設定する。未変更時や前回登録失敗キーと同じ場合は何もしない。
    /// 登録失敗時はステータスバーへ通知し、ホットキーなしで継続する
    fn apply_tray_hotkey(&mut self, want: Option<HotKey>) {
        if want != self.tray_hotkey_failed {
            self.tray_hotkey_failed = None;
        }
        if want == self.tray_hotkey || (want.is_some() && want == self.tray_hotkey_failed) {
            return;
        }
        let Some(host) = self.tray.as_deref() else {
            return;
        };
        match host.set_hotkey(want) {
            Ok(()) => self.tray_hotkey = want,
            Err(_) => {
                self.tray_hotkey = None;
                self.tray_hotkey_failed = want;
                if let Some(key) = want {
                    self.notify_status(hotkey_failed_text(key));
                }
            }
        }
    }

    /// ダイアログ閉鎖後のホットキー再登録に失敗した(一時停止中に他アプリが占有した)。
    /// 登録を諦めて(ホスト側の保持キーも解除し)通知する
    pub(super) fn tray_hotkey_lost(&mut self) {
        let Some(key) = self.tray_hotkey.take() else {
            return;
        };
        if let Some(host) = self.tray.as_deref() {
            let _ = host.set_hotkey(None);
        }
        self.tray_hotkey_failed = Some(key);
        self.notify_status(hotkey_failed_text(key));
    }

    /// 最後にアクティブだったウィンドウのステータスバーへ通知する。ウィンドウ不在時は次回開くウィンドウに表示する
    pub(super) fn notify_status(&mut self, text: String) {
        match self.origin_window() {
            Some(key) => self.with_win(key, |w| w.show_status_notice(text)),
            None => self.pending_status_notice = Some(text),
        }
    }

    /// 依頼元ウィンドウ `origin` にエラーを通知する。ウィンドウ不在(`NO_WINDOW`)時はオーナー無しメッセージボックスで表示する
    pub(super) fn report_error(&mut self, origin: WinKey, text: String) {
        if let Some(win) = self.wins.get_mut(&origin) {
            win.push_error(text);
            let _ = self.proxy.send_event(UserEvent::Wake);
        } else {
            self.tray_error(None, &text);
        }
    }

    /// ウィンドウを介さずハブが直接表示したダイアログの後処理: ホットキー再登録失敗時は通知し、
    /// ダイアログ表示前に届いていたタスクトレイ通知を破棄する
    pub(super) fn after_direct_dialog(&mut self, key_lost: bool) {
        if key_lost {
            self.tray_hotkey_lost();
        }
        self.drop_pending_tray();
    }

    /// 大きいファイルを開く前の確認(`Win::ask_large_open` と同じ条件・文言)。確認不要または「はい」なら true。
    /// 依頼元ウィンドウ `origin` 不在時はオーナー無しで表示する。表示中はタスクトレイホストを一時停止する
    pub(super) fn confirm_large_open(&mut self, origin: WinKey, path: &Path) -> bool {
        let limit = self.common.prefs.warn_large_bytes;
        let len = match self.wins.get(&origin) {
            Some(win) => win.large_file_len(path),
            None => large_file_len_in(limit, &*self.common.file_store, path),
        };
        if len.is_none() {
            return true;
        }
        let tray = self.tray.as_deref();
        let (answer, key_lost) = if let Some(win) = self.wins.get_mut(&origin) {
            pause_tray(tray, || win.ask_large_open(path))
        } else {
            let message_box = reppuu_platform_win::create_message_box();
            pause_tray(tray, || {
                ask_large_open_with(&*message_box, NativeWindow(0), path, limit, len)
            })
        };
        self.after_direct_dialog(key_lost);
        answer
    }

    /// 未処理のタスクトレイ通知(メニュー表示・新規作成)を破棄する
    pub(super) fn drop_pending_tray(&mut self) {
        self.tray_menu_pending = false;
        self.tray_actions.clear();
    }

    /// タスクトレイからのイベント受信(軽量処理のみ。実行は次周回の `wait_round`)
    pub(super) fn on_tray_event(&mut self, event: TrayEvent) {
        match event {
            TrayEvent::ShowMenu => self.tray_menu_pending = true,
            TrayEvent::New => self.tray_actions.push_back(TrayAction::New),
        }
    }

    /// タスクトレイの働きを行う(メニューを出す・選ばれたことを行う)。ウィンドウを作った・開いたときは true
    pub(super) fn process_tray(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let mut created = false;
        while let Some(action) = self.tray_actions.pop_front() {
            created |= self.run_tray_action(event_loop, action);
        }
        if std::mem::take(&mut self.tray_menu_pending)
            && let Some(action) = self.show_tray_menu()
        {
            created |= self.run_tray_action(event_loop, action);
        }
        created
    }

    /// ダイアログ・メッセージボックス・メニュー表示時の前後処理。`owner`(指定時)をオーナーとして貸し出し(マップから外す)、
    /// 他ウィンドウとタスクトレイホストを一時停止する。`f` にはオーナーウィンドウ(無ければ `NativeWindow(0)`)を渡す。
    /// 閉鎖後に復元し、イベントループを起こす(待機中に溜まったイベントを流す)
    fn with_modal<R>(
        &mut self,
        owner: Option<WinKey>,
        f: impl FnOnce(NativeWindow, Option<&dyn TrayHost>) -> R,
    ) -> R {
        let mut lent = owner.and_then(|key| self.wins.remove(&key).map(|win| (key, win)));
        let mut key_lost = block_windows(&mut self.wins, self.tray.as_deref(), true);
        let native = lent.as_mut().map_or(NativeWindow(0), |(_, win)| {
            win.settle_for_modal();
            win.owner()
        });
        let result = f(native, self.tray.as_deref());
        key_lost |= block_windows(&mut self.wins, self.tray.as_deref(), false);
        if let Some((key, win)) = lent {
            win.restore_after_modal();
            self.wins.insert(key, win);
        }
        let _ = self.proxy.send_event(UserEvent::Wake);
        if key_lost {
            self.tray_hotkey_lost();
        }
        result
    }

    /// メニューを出して、選ばれた働きを返す(選ばれなかったときは None)
    fn show_tray_menu(&mut self) -> Option<TrayAction> {
        self.tray.as_ref()?;
        let infos = self.window_infos();
        let files: Vec<String> = self
            .common
            .recent_files()
            .into_iter()
            .map(|r| r.path)
            .collect();
        let folders = self.common.recent_folders();
        let favorites = self.common.favorites();
        let names = self.common.name_style();
        let open_paths: Vec<&str> = infos.iter().filter_map(|i| i.path.as_deref()).collect();
        let is_open = |path: &str| open_paths.iter().any(|open| same_path(open, path));
        let favorite_file = |path: &str| favorites.contains(FavoriteKind::File, path);
        let favorite_folder = |path: &str| favorites.contains(FavoriteKind::Folder, path);
        let menu = tray_menu(&TrayMenuInput {
            windows: &infos,
            current: self.origin_window(),
            files: &files,
            folders: &folders,
            is_open: &is_open,
            marks: FavoriteMarks {
                file: &favorite_file,
                folder: &favorite_folder,
                icon: self.common.prefs.menu_icon,
            },
            names: &names,
        });
        let picked = self.with_modal(None, |_, tray| tray.map(|t| t.popup(&menu.items)));
        match picked {
            Some(Ok(Some(index))) => menu.action_at(index),
            _ => None,
        }
    }

    /// 新規ウィンドウ(グループ化時は新規グループ)を開いて前面に出す。生成失敗時は通知して None
    fn tray_new_window(&mut self, event_loop: &ActiveEventLoop) -> Option<WinKey> {
        match self.open_window_in(event_loop, false, Place::NewGroup) {
            Ok(key) => {
                self.activate(key);
                Some(key)
            }
            Err(text) => {
                let origin = self.origin_window();
                self.tray_error(origin, &strings::error_new_window_failed(&text));
                None
            }
        }
    }

    /// オーナーウィンドウ(あれば)上でエラーメッセージボックスを表示する(不在時はオーナー無し)
    fn tray_error(&mut self, owner: Option<WinKey>, text: &str) {
        let message_box = reppuu_platform_win::create_message_box();
        self.with_modal(owner, |native, _| {
            let _ = message_box.show(
                native,
                MessageKind::Error,
                MessageButtons::Ok,
                strings::error_title(),
                text,
            );
        });
    }

    /// 最後にアクティブだったウィンドウを前に出して、そこで `notice` を出す。ウィンドウが無ければ、空のウィンドウを開いてから出す。
    /// ウィンドウを作ったら true
    fn tray_notice(&mut self, event_loop: &ActiveEventLoop, notice: Notice) -> bool {
        let (key, created) = match self.origin_window() {
            Some(key) => (key, false),
            None => match self.tray_new_window(event_loop) {
                Some(key) => (key, true),
                None => return false,
            },
        };
        self.activate(key);
        self.with_win(key, |w| w.push_notice(notice));
        created
    }

    /// 「開く」ダイアログ(オーナーは最後にアクティブだったウィンドウ。不在時はオーナー無し)を表示し、選択ファイルを
    /// 新規ウィンドウで開く(既開時は前面表示)。`folder` 指定時はそこを初期フォルダーにする。
    /// キャンセル時は何もしない(空ウィンドウを残さない)。開いたものがあれば true
    fn tray_open(&mut self, event_loop: &ActiveEventLoop, folder: Option<PathBuf>) -> bool {
        let origin = self.origin_window();
        let files: Vec<String> = self
            .common
            .recent_files()
            .into_iter()
            .map(|r| r.path)
            .collect();
        let folders = self.common.recent_folders();
        let recent = folders.first().map(PathBuf::from);
        let start =
            folder.or_else(|| dialog_start_folder_of(&self.common.prefs, None, recent.as_deref()));
        let file_dialog = reppuu_platform_win::create_file_dialog();
        let pick = reppuu_platform_win::create_pick_list_dialog();
        let chosen = self.with_modal(origin, |owner, _| {
            run_open_dialog(
                &OpenDialogParts {
                    file_dialog: &*file_dialog,
                    pick: &*pick,
                    owner,
                },
                start.as_deref(),
                false,
                (&files, &folders),
                None,
            )
        });
        let mut requests = match chosen {
            Ok(Some(requests)) => requests,
            Ok(None) => return false,
            Err(e) => {
                self.tray_error(origin, &e.to_string());
                return false;
            }
        };
        let dropped = limit_open_count(&mut requests, self.common.prefs.drop_max);
        if dropped > 0 {
            self.notify_status(strings::drop_others_ignored(dropped));
        }
        self.open_tray_requests(event_loop, origin, requests)
    }

    /// 開く依頼を、新しいウィンドウ(グループ化しているときは、新しいグループ)に開く。開いた(前に出した)ものがあれば true
    fn open_tray_requests(
        &mut self,
        event_loop: &ActiveEventLoop,
        origin: Option<WinKey>,
        requests: Vec<OpenRequest>,
    ) -> bool {
        !self
            .open_requests(
                event_loop,
                origin.unwrap_or(NO_WINDOW),
                requests,
                false,
                false,
                GroupChoice::New,
            )
            .is_empty()
    }

    /// 選ばれた(呼ばれた)タスクトレイの働きを行う。ウィンドウを作った・開いたときは true
    fn run_tray_action(&mut self, event_loop: &ActiveEventLoop, action: TrayAction) -> bool {
        let origin = self.origin_window();
        match action {
            TrayAction::New => self.tray_new_window(event_loop).is_some(),
            TrayAction::Open => self.tray_open(event_loop, None),
            TrayAction::Grep => match self.tray_new_window(event_loop) {
                Some(key) => {
                    self.with_win(key, |w| {
                        w.push_notice(Notice::Command(AppCommand::GrepPanel));
                    });
                    true
                }
                None => false,
            },
            TrayAction::RecentFile(index) => {
                let Some(record) = self.common.recent_files().into_iter().nth(index) else {
                    return false;
                };
                // ファイルが存在しなければ通知して履歴から削除する(メニューバー一覧と同じ)
                if !Path::new(&record.path).is_file() {
                    self.tray_error(origin, &strings::recent_file_missing(&record.path));
                    self.common.forget_recent(Some(&record.path), None);
                    return false;
                }
                self.open_tray_requests(event_loop, origin, vec![recent_file_request(&record)])
            }
            TrayAction::RecentFolder(index) => {
                let Some(folder) = self.common.recent_folders().into_iter().nth(index) else {
                    return false;
                };
                if !Path::new(&folder).is_dir() {
                    self.tray_error(origin, &strings::recent_folder_missing(&folder));
                    self.common.forget_recent(None, Some(&folder));
                    return false;
                }
                self.tray_open(event_loop, Some(PathBuf::from(folder)))
            }
            TrayAction::SaveAll => {
                self.save_all_windows();
                false
            }
            TrayAction::Window(key) => {
                self.activate(key);
                false
            }
            TrayAction::Settings => self.tray_notice(event_loop, Notice::SettingsDialog),
            TrayAction::TypeList => self.tray_notice(event_loop, Notice::TypeList),
            TrayAction::About => self.tray_notice(event_loop, Notice::About),
            TrayAction::QuitAll | TrayAction::ExitApp => {
                let command = if action == TrayAction::ExitApp {
                    AppCommand::ExitApp
                } else {
                    AppCommand::QuitAll
                };
                match origin {
                    Some(key) => self.request_close(key, command),
                    // ウィンドウが無ければ、閉じるものは無い。終了のコマンドなら、すぐ烈風を終える
                    None => self.exit_after_close |= command == AppCommand::ExitApp,
                }
                false
            }
        }
    }
}
