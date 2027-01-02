//! タスクトレイ(通知領域のアイコンとホットキー)の仕様と、メニューの組み立て。
//! 非 UI の純粋な関数のみを置く(OS 呼び出しは `platform` の `TrayHost`、制御はハブ `hub.rs`)。

use reppuu_config::{Id, Key, Settings, tr};
use reppuu_platform::{DynamicItem, HotKey, PopupItem};

use crate::app::WinKey;
use crate::recent::{
    FavoriteMarks, MENU_ID_RECENT_FILE, MENU_ID_RECENT_FOLDER, dynamic_items_marked,
};
use crate::titles::NameStyle;
use crate::winlist::{WinInfo, access_key, list_layout, window_label_keyed};

/// メニューに出すウィンドウの一覧のアクセスキーの数(1〜9・0 の 10 個。11 個目からは無し。メニューの英字と重ならないため)
pub(crate) const TRAY_WINDOW_KEYS: usize = 10;

/// 設定のタスクトレイの項目(`[general]` の `tray_icon`・`tray_resident`・`tray_hotkey`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrayPrefs {
    /// タスクトレイを使う(アイコンを出す)
    pub icon: bool,
    /// 常駐する(「使う」が入のときだけ働く)
    pub resident: bool,
    /// 呼び出しのキー(空・読めない値は None。「使う」が入のときだけ登録する)
    pub hotkey: Option<HotKey>,
}

impl TrayPrefs {
    /// 設定から読む(キーの値が読めなければ None。設定を読むときに正しい書き方に直してあるので、空以外は読める)
    pub(crate) fn from_settings(s: &Settings) -> Self {
        Self {
            icon: s.bool(Key::GeneralTrayIcon),
            resident: s.bool(Key::GeneralTrayResident),
            hotkey: HotKey::parse(s.text(Key::GeneralTrayHotkey)),
        }
    }
}

/// タスクトレイの動作方針
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrayPlan {
    /// 通知領域にアイコンを出す
    pub icon: bool,
    /// ウィンドウがすべて閉じても、プロセスを残す(`Hub::resident`)
    pub resident: bool,
    /// OS 全体に登録する呼び出しのキー(アイコンを出している間だけ。無ければ登録しない)
    pub hotkey: Option<HotKey>,
}

/// タスクトレイの使い方を決める。`usable` は、待ち受ける側になれた起動(受け渡しの届く起動)か。
/// 使えない起動(設定の置き場所が決まらない・渡せなかった)は、設定も `-NOWIN`(`nowin`)も見ず、
/// アイコンもキーも出さず、常駐もしない。使える起動では、アイコン = `-NOWIN` か `tray_icon`、
/// 常駐 = `-NOWIN` か(`tray_icon` かつ `tray_resident`)、キー = アイコンを出している間だけ `tray_hotkey` の値
pub(crate) fn tray_plan(usable: bool, nowin: bool, prefs: &TrayPrefs) -> TrayPlan {
    if !usable {
        return TrayPlan::default();
    }
    let icon = nowin || prefs.icon;
    TrayPlan {
        icon,
        resident: nowin || (prefs.icon && prefs.resident),
        hotkey: prefs.hotkey.filter(|_| icon),
    }
}

/// タスクトレイのメニューで選べる働き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayAction {
    /// 新しいウィンドウ(グループ化しているときは、新しいグループ)
    New,
    /// 「開く」のダイアログを出して、選んだファイルを新しいウィンドウに開く
    Open,
    /// 新しいウィンドウに Grep のパネルを開く
    Grep,
    /// 最近使ったファイル(履歴の中の番号)を新しいウィンドウに開く
    RecentFile(usize),
    /// 最近使ったフォルダー(履歴の中の番号)で、「開く」のダイアログを出す
    RecentFolder(usize),
    SaveAll,
    /// 開いているウィンドウを前に出す
    Window(WinKey),
    Settings,
    TypeList,
    About,
    /// すべてのウィンドウを閉じる(常駐は続く)
    QuitAll,
    /// すべてのウィンドウを閉じて、常駐も終える
    ExitApp,
}

/// メニューの項目の並びと、項目ごとの働き(`popup_flatten` の番号の順。区切り・下の階層を開く項目は None)
#[derive(Debug, Default, PartialEq)]
pub(crate) struct TrayMenu {
    pub items: Vec<PopupItem>,
    pub actions: Vec<Option<TrayAction>>,
}

impl TrayMenu {
    fn push(&mut self, item: PopupItem, action: Option<TrayAction>) {
        self.items.push(item);
        self.actions.push(action);
    }

    fn separator(&mut self) {
        self.push(PopupItem::separator(), None);
    }

    /// 選ばれた項目(`PopupMenu::show` と同じ数え方の番号)の働き
    pub(crate) fn action_at(&self, index: usize) -> Option<TrayAction> {
        self.actions.get(index).copied().flatten()
    }
}

/// メニューを組み立てる材料
pub(crate) struct TrayMenuInput<'a> {
    /// 開いているウィンドウ(一覧の並び)
    pub windows: &'a [WinInfo],
    /// 最後にアクティブだったウィンドウ(一覧で印を付ける)
    pub current: Option<WinKey>,
    /// 最近使ったファイル・フォルダー(新しい順。メニューバーと同じ件数)
    pub files: &'a [String],
    pub folders: &'a [String],
    /// 今どれかのウィンドウで開いているファイル(印を付ける)
    pub is_open: &'a dyn Fn(&str) -> bool,
    /// お気に入りの印の付け方
    pub marks: FavoriteMarks<'a>,
    pub names: &'a NameStyle,
}

/// 履歴の下の階層の項目(`DynamicItem`)を、ポップアップの項目にする
fn popup_of(item: DynamicItem) -> PopupItem {
    PopupItem {
        label: item.label,
        checked: item.checked,
        enabled: item.enabled,
        separator: item.separator,
        children: None,
        icon: item.icon,
    }
}

/// 最近使ったもののサブメニューを追加する(サブメニューを開く項目の後に中身が続く)。空なら無効状態の「(なし)」を 1 つ
fn push_recent(
    menu: &mut TrayMenu,
    title: Id,
    items: Vec<DynamicItem>,
    empty: bool,
    action: impl Fn(usize) -> TrayAction,
) {
    let children: Vec<PopupItem> = items.into_iter().map(popup_of).collect();
    let count = children.len();
    menu.push(PopupItem::submenu(tr(title), children), None);
    for i in 0..count {
        menu.actions.push((!empty).then(|| action(i)));
    }
}

/// タスクトレイのメニューを組み立てる。並びは、新規作成・開く・Grep・最近使ったファイル▸・最近使ったフォルダー▸、
/// 区切り、すべて保存、開いているウィンドウの一覧(ウィンドウが無ければ、この並びと次の区切りは出さない)、
/// 共通設定・タイプ別設定一覧・バージョン情報、区切り、すべてのウィンドウを閉じる・終了。
/// すべて保存・すべてのウィンドウを閉じるは、ウィンドウが無ければ無効
pub(crate) fn tray_menu(input: &TrayMenuInput) -> TrayMenu {
    let mut menu = TrayMenu::default();
    let has_windows = !input.windows.is_empty();
    let plain = |id: Id| PopupItem::new(tr(id), false);
    menu.push(plain(Id::MenuNew), Some(TrayAction::New));
    menu.push(plain(Id::MenuOpen), Some(TrayAction::Open));
    menu.push(plain(Id::MenuGrep), Some(TrayAction::Grep));
    push_recent(
        &mut menu,
        Id::MenuRecentFiles,
        dynamic_items_marked(
            input.files,
            MENU_ID_RECENT_FILE,
            input.is_open,
            input.marks.file,
            input.marks.icon,
            input.names,
        ),
        input.files.is_empty(),
        TrayAction::RecentFile,
    );
    push_recent(
        &mut menu,
        Id::MenuRecentFolders,
        dynamic_items_marked(
            input.folders,
            MENU_ID_RECENT_FOLDER,
            |_| false,
            input.marks.folder,
            input.marks.icon,
            input.names,
        ),
        input.folders.is_empty(),
        TrayAction::RecentFolder,
    );
    menu.separator();
    menu.push(
        plain(Id::TrayMenuSaveAll).enabled(has_windows),
        Some(TrayAction::SaveAll),
    );
    if has_windows {
        for slot in list_layout(input.windows) {
            match slot {
                None => menu.separator(),
                Some(i) => {
                    let info = &input.windows[i];
                    let key = access_key(i).filter(|_| i < TRAY_WINDOW_KEYS);
                    let label = window_label_keyed(key, info, input.names);
                    menu.push(
                        PopupItem::new(label, input.current == Some(info.key)),
                        Some(TrayAction::Window(info.key)),
                    );
                }
            }
        }
        menu.separator();
    }
    menu.push(plain(Id::TrayMenuSettings), Some(TrayAction::Settings));
    menu.push(plain(Id::MenuTypeList), Some(TrayAction::TypeList));
    menu.push(plain(Id::MenuAbout), Some(TrayAction::About));
    menu.separator();
    menu.push(
        plain(Id::TrayMenuCloseAll).enabled(has_windows),
        Some(TrayAction::QuitAll),
    );
    menu.push(plain(Id::MenuQuitAll), Some(TrayAction::ExitApp));
    menu
}

/// ホットキー再登録時に登録失敗を通知する文(キー文字列は `key`)
pub(crate) fn hotkey_failed_text(key: HotKey) -> String {
    reppuu_config::trf(Id::TrayHotkeyFailed, &[&key.to_string()])
}

#[cfg(test)]
#[path = "../../../test/app/unit/tray/tests.rs"]
mod tests;
