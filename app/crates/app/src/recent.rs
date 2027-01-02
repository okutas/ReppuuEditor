//! 最近使ったファイル・フォルダ、カーソル位置の復元、ドラッグ&ドロップ、ツールバーの「開く」▼メニュー。
//!
//! 履歴は全ウィンドウで共有する `HistoryStore` が、「読んだ・書いた結果」(`read`。表示のベース)と
//! 「このプロセスの記録」(`mine`。新しい順)の 2 つを保持する。表示は `merge(mine, read)`。
//! 書き込み時は `save_history(mine)` を呼び、返り値で `read` を置き換える。
//! 保持件数は常に上限(36)で、メニュー・ダイアログに表示するのは設定件数まで。
//! ストアを借用している間は、他ウィンドウやハブを呼ばない。
//! 設定を使わないとき(`config_loc` が None)は、読み込み・書き込み・記録を一切行わない。
//!
//! メニュー文字列(「&0 パス」など)は OS 非依存の純粋関数で生成する。platform-win は渡された文字列を並べるだけ。

use std::path::{Path, PathBuf};

use reppuu_config::{
    BOOKMARKS_PER_FILE_MAX, FavoriteKind, FileRecord, HISTORY_MAX, History, HistoryEdit, Id,
    Location, expand_meta, merge, path_excluded, same_path, tr, trf, truncate_keeping,
};
use reppuu_core::{Bookmarks, CharCode, OpenMode, Selection, char_col_at};
use reppuu_platform::{
    DynamicItem, DynamicSlot, FAVORITE_MARK, FileStore, MenuIcon, MenuId, MetaEnv, PopupItem,
};
use reppuu_view::{Viewport, strings};

use crate::app::{HubRequest, Win};
use crate::edit::Notice;
use crate::keymap::AppCommand;
use crate::keytable::shortcut_label;
use crate::menu::{MenuFacts, command_label, command_state};
use crate::openfile::code_to_warn;
use crate::save::{Action, OpenRequest, OpenTarget};
use crate::shared::SharedHistory;
use crate::startup::ScrollOrigin;
use crate::titles::NameStyle;

/// 履歴に保持する件数(常に上限。メニュー・ダイアログに表示するのは設定件数まで)
pub(crate) const HISTORY_KEEP: usize = HISTORY_MAX as usize;
/// メニューに表示可能な履歴項目の最大数(保持件数に、上限対象外のお気に入り分を加算)
pub(crate) const MENU_ITEMS_MAX: usize = HISTORY_KEEP + reppuu_config::FAVORITE_MAX;
/// メニュー項目の文字列長目安(文字数)。超過時はパス途中を「...」で省略する
pub(crate) const LABEL_MAX_CHARS: usize = 60;

/// メニューバーの「最近使ったファイル」「最近使ったフォルダー」サブメニューの識別子(`MenuEntry::Dynamic`)
pub(crate) const SLOT_RECENT_FILES: DynamicSlot = 1;
pub(crate) const SLOT_RECENT_FOLDERS: DynamicSlot = 2;
/// サブメニュー項目の ID 開始値(項目 i の ID は開始値 + i)。静的項目(1 からの連番)と重ならない範囲
pub(crate) const MENU_ID_RECENT_FILE: MenuId = 1000;
pub(crate) const MENU_ID_RECENT_FOLDER: MenuId = 2000;
/// 履歴が空のときに表示するグレーアウト項目「(なし)」の ID
const MENU_ID_RECENT_NONE: MenuId = 3000;

// ---- 純粋な関数(メニューの文字列) ----

/// 1 MB のバイト数(MB はバイト ÷ 1,048,576)
pub(crate) const BYTES_PER_MB: u64 = 1_048_576;

/// サイズ `len`(バイト)が警告閾値 `limit`(バイト。None なら警告しない)を超えるか(同値は超えない)
pub(crate) fn exceeds_warn_size(len: u64, limit: Option<u64>) -> bool {
    limit.is_some_and(|l| len > l)
}

/// MB 単位の表記(小数 1 桁。1 MB = 1,048,576 バイト)
pub(crate) fn megabytes_text(len: u64) -> String {
    format!("{:.1}", len as f64 / BYTES_PER_MB as f64)
}

/// ドロップ時に開く件数の上限: 「閉じて開く」なら 1 件のみ、それ以外は設定件数
pub(crate) fn drop_open_limit(close_open: bool, drop_max: usize) -> usize {
    if close_open { 1 } else { drop_max }
}

/// 履歴項目 `index`(0 始まり)のアクセスキー: 0〜9、A〜Z の順。36 番目以降は None
pub(crate) fn access_key(index: usize) -> Option<char> {
    match index {
        0..=9 => Some((b'0' + index as u8) as char),
        10..=35 => Some((b'A' + (index - 10) as u8) as char),
        _ => None,
    }
}

/// 長いパスの省略方法はファイル名の簡易表示と同一(半角幅で計測)
pub(crate) use reppuu_view::shorten_path;

/// メニュー項目ラベル: 「&0 パス」。パス内の `&` は `&&` にエスケープし、簡易表示(置換・長パス省略)を適用する
pub(crate) fn menu_label(index: usize, path: &str, names: &NameStyle) -> String {
    let text = names.display(path).replace('&', "&&");
    match access_key(index) {
        Some(key) => format!("&{key} {text}"),
        None => text,
    }
}

/// お気に入りの星アイコン用グリフ
const FAVORITE_ICON: char = '\u{E734}';

/// お気に入りマークの付け方。`icon` が true(`view.menu_icon` が ON)なら星アイコン、false なら先頭に「★」
#[derive(Clone, Copy)]
pub(crate) struct FavoriteMarks<'a> {
    pub file: &'a dyn Fn(&str) -> bool,
    pub folder: &'a dyn Fn(&str) -> bool,
    pub icon: bool,
}

/// 項目の (表示文言, アイコン)。お気に入りで `icon` が true ならアイコン、false なら文言先頭に「★」を付ける
fn star(label: String, favorite: bool, icon: bool) -> (String, Option<MenuIcon>) {
    match (favorite, icon) {
        (false, _) => (label, None),
        (true, true) => (label, Some(MenuIcon::Glyph(FAVORITE_ICON))),
        (true, false) => (format!("{FAVORITE_MARK}{label}"), None),
    }
}

/// 動的サブメニューへ渡す項目一覧。`paths` は新しい順(呼び出し側で設定件数に切り詰めておく)。
/// `is_open` が true のパス(いずれかのウィンドウで開いているファイル)にはチェックを付ける。
/// お気に入り(`is_favorite`)には星を付け、`icon` でアイコン表示か「★」接頭辞かを選ぶ。
/// 空の場合はグレーアウトした「(なし)」を 1 件返す
pub(crate) fn dynamic_items_marked(
    paths: &[String],
    id_base: MenuId,
    is_open: impl Fn(&str) -> bool,
    is_favorite: impl Fn(&str) -> bool,
    icon: bool,
    names: &NameStyle,
) -> Vec<DynamicItem> {
    if paths.is_empty() {
        return vec![DynamicItem {
            id: MENU_ID_RECENT_NONE,
            label: strings::recent_none().to_string(),
            enabled: false,
            checked: false,
            separator: false,
            icon: None,
        }];
    }
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let (label, icon) = star(menu_label(i, path, names), is_favorite(path), icon);
            DynamicItem {
                id: id_base.saturating_add(MenuId::try_from(i).unwrap_or(MenuId::MAX)),
                label,
                enabled: true,
                checked: is_open(path),
                separator: false,
                icon,
            }
        })
        .collect()
}

/// メニューバーの履歴項目が選択されたときの対象(履歴内インデックス)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecentTarget {
    File(usize),
    Folder(usize),
}

/// メニュー ID から履歴の選択対象を求める(履歴項目でなければ None)
pub(crate) fn menu_target(id: MenuId) -> Option<RecentTarget> {
    let within = |base: MenuId| {
        id.checked_sub(base)
            .filter(|&n| (n as usize) < MENU_ITEMS_MAX)
    };
    if let Some(n) = within(MENU_ID_RECENT_FILE) {
        Some(RecentTarget::File(n as usize))
    } else {
        within(MENU_ID_RECENT_FOLDER).map(|n| RecentTarget::Folder(n as usize))
    }
}

/// ツールバーの「開く」▼メニューで選択されたアクション
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropdownAction {
    /// 最近使ったファイル(履歴内インデックス)
    File(usize),
    /// 最近使ったフォルダ
    Folder(usize),
    New,
    Open,
}

/// ツールバーの「開く」▼メニュー: 最近使ったファイル、(ファイルがあれば)区切り、
/// 「最近使ったフォルダー」サブメニュー(空ならグレーアウト)、区切り、新規作成・開く。
/// 戻り値は項目一覧と、`popup_flatten` 後のインデックスごとのアクション(区切り・サブメニュー親は None)。
/// `is_open` が true のファイルにはチェックを付け、お気に入りには `marks` に従って星を付ける
pub(crate) fn dropdown_menu_marked(
    files: &[String],
    folders: &[String],
    facts: &MenuFacts,
    is_open: impl Fn(&str) -> bool,
    marks: &FavoriteMarks,
    names: &NameStyle,
) -> (Vec<PopupItem>, Vec<Option<DropdownAction>>) {
    let mut items = Vec::new();
    let mut actions = Vec::new();
    for (i, path) in files.iter().enumerate() {
        let (label, icon) = star(menu_label(i, path, names), (marks.file)(path), marks.icon);
        items.push(PopupItem::new(label, is_open(path)).icon(icon));
        actions.push(Some(DropdownAction::File(i)));
    }
    if !files.is_empty() {
        items.push(PopupItem::separator());
        actions.push(None);
    }
    // サブメニュー項目は親インデックスの直後に子項目が続く(`popup_flatten` と同じ並び)
    let children: Vec<PopupItem> = folders
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let (label, icon) = star(menu_label(i, path, names), (marks.folder)(path), marks.icon);
            PopupItem::new(label, false).icon(icon)
        })
        .collect();
    items.push(PopupItem::submenu(
        reppuu_config::plain_label(reppuu_config::tr(reppuu_config::Id::MenuRecentFolders)),
        children,
    ));
    actions.push(None);
    actions.extend((0..folders.len()).map(|i| Some(DropdownAction::Folder(i))));
    items.push(PopupItem::separator());
    actions.push(None);
    for (cmd, action) in [
        (AppCommand::New, DropdownAction::New),
        (AppCommand::Open, DropdownAction::Open),
    ] {
        let label = command_label(cmd).unwrap_or_default();
        let text = match shortcut_label(cmd) {
            Some(key) => format!("{label}\t{key}"),
            None => label.to_string(),
        };
        items.push(PopupItem::new(text, false).enabled(command_state(cmd, facts).enabled));
        actions.push(Some(action));
    }
    (items, actions)
}

/// ドラッグ&ドロップ後にステータスバーへ表示する通知
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropNotice {
    /// 開かなかった他ファイルの件数(フォルダは含めない)
    OthersIgnored(usize),
    /// フォルダは開けない
    FolderNotOpened,
}

/// ドロップされた項目の処理計画: フォルダを除いたファイルをドロップ順に `open` 件まで開く
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DropPlan {
    pub open: usize,
    pub notice: Option<DropNotice>,
}

/// ドロップされたファイル数 `files` とフォルダ数 `folders` から処理計画を決定する。
/// ファイルは上限 `max` まで開き、超過分があれば「ほかの N 個のファイルは開いていません」。
/// 超過分が無くフォルダがあれば(ファイル 0 件時を含む)「フォルダーは開けません」
pub(crate) fn plan_drops(files: usize, folders: usize, max: usize) -> DropPlan {
    let notice = if files > max {
        Some(DropNotice::OthersIgnored(files - max))
    } else if folders > 0 {
        Some(DropNotice::FolderNotOpened)
    } else {
        None
    };
    DropPlan {
        open: files.min(max),
        notice,
    }
}

/// ドロップされたパスをフォルダとファイルに分離する(それぞれ元の順序を維持)。戻り値は (フォルダ, ファイル)
pub(crate) fn split_dropped(
    paths: Vec<PathBuf>,
    is_dir: impl Fn(&Path) -> bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    paths.into_iter().partition(|p| is_dir(p))
}

/// ドロップされたファイルからオープン要求リストを作成する(ドロップ順に `open` 件まで。文字コードは自動判定)
pub(crate) fn drop_requests(files: Vec<PathBuf>, open: usize) -> Vec<OpenRequest> {
    files
        .into_iter()
        .take(open)
        .map(|path| OpenRequest::new(path, OpenMode::Auto))
        .collect()
}

/// 起動引数 `-X`・`-Y`(1 始まり、未指定側は 1)からキャレット復元先を作る。両方未指定なら None
pub(crate) fn start_target(col: Option<usize>, line: Option<usize>) -> Option<RestoreTarget> {
    if col.is_none() && line.is_none() {
        return None;
    }
    Some(RestoreTarget {
        line: line.unwrap_or(1).saturating_sub(1),
        col: u32::try_from(col.unwrap_or(1).saturating_sub(1)).unwrap_or(u32::MAX),
        top_line: None,
    })
}

// ---- キャレット復元先 ----

/// オープン後にキャレットと表示位置を復元する先。行は 0 始まり、桁は行頭からの `char` 数(0 始まり。
/// フォントやタブ幅の変更に影響されず、起動引数 `-X` と同じ数え方)。
/// `top_line` は画面先頭の論理行(パネルの余白行は含めない)。None ならキャレット可視位置へ移動するのみ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RestoreTarget {
    pub line: usize,
    pub col: u32,
    pub top_line: Option<usize>,
}

/// 文書先頭(キャレットを動かさず表示位置のみ適用する際の復元先)
const START_TARGET: RestoreTarget = RestoreTarget {
    line: 0,
    col: 0,
    top_line: None,
};

/// 読み込み中に保留しているキャレット復元。目的行を読み終えた時点で適用する。
/// それまでにユーザーがキャレット移動やスクロールを行った場合は破棄する(そのため開始時状態を保持する)
#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingRestore {
    pub target: RestoreTarget,
    selection: Selection,
    viewport: Viewport,
    /// 復元後、画面左端の桁・上端の行をこの位置へ合わせる(起動引数 `-VX`・`-VY`)
    pub scroll: Option<ScrollOrigin>,
}

impl PendingRestore {
    pub(crate) fn new(target: RestoreTarget, selection: Selection, viewport: Viewport) -> Self {
        Self {
            target,
            selection,
            viewport,
            scroll: None,
        }
    }

    /// 全体の読み込み完了を待つか(表示位置指定があるとき。読み込み途中は横幅・最長行が確定しないため)
    pub(crate) fn waits_for_load(&self) -> bool {
        self.scroll.is_some()
    }

    /// ユーザーがキャレットまたは表示位置を操作したか
    pub(crate) fn disturbed(&self, selection: Selection, viewport: Viewport) -> bool {
        self.selection != selection || self.viewport != viewport
    }

    /// 復元に必要な行(キャレット行と画面先頭行のうち大きい方)が確定するのに必要な総行数。
    /// 読み込み中は最終行が伸長中のため、次の行が存在して初めて確定する
    pub(crate) fn lines_needed(&self) -> usize {
        let scroll_top = self.scroll.and_then(|s| s.top_line).unwrap_or(0);
        self.target
            .line
            .max(self.target.top_line.unwrap_or(0))
            .max(scroll_top)
            + 2
    }
}

/// 履歴レコードからキャレット復元先を作成する
fn target_of(record: &FileRecord) -> RestoreTarget {
    RestoreTarget {
        line: record.line as usize,
        col: record.col,
        top_line: Some(record.top_line as usize),
    }
}

/// 履歴レコードから復元するブックマークを取得する。設定無効・記録なし・ブックマーク空なら None
fn bookmarks_to_restore(record: Option<&FileRecord>, enabled: bool) -> Option<Bookmarks> {
    record
        .filter(|r| enabled && !r.bookmarks.is_empty())
        .map(|r| Bookmarks::from_lines(r.bookmarks.clone()))
}

/// パス `path` が除外パターン `excludes` に一致するか(メタ文字列を展開して照合。`data_dir` は設定フォルダ)
pub(crate) fn is_excluded_path(excludes: &[String], path: &str, data_dir: Option<&str>) -> bool {
    if excludes.is_empty() {
        return false;
    }
    let env: std::cell::OnceCell<Box<dyn MetaEnv>> = std::cell::OnceCell::new();
    // `%` を含む項目のみ OS の値を参照する
    let expand = |s: &str| {
        if s.contains('%') {
            let env = env
                .get_or_init(|| reppuu_platform_win::create_meta_env(data_dir.map(str::to_string)));
            expand_meta(s, env.as_ref())
        } else {
            s.to_string()
        }
    };
    path_excluded(excludes, path, &expand)
}

/// 統合済み履歴全体(このプロセスの記録を優先して `read` とマージしたもの。上限件数まで)
pub(crate) fn merged_history_of(history: &SharedHistory) -> History {
    let h = history.borrow();
    merge(&h.mine, &h.read, HISTORY_KEEP, HISTORY_KEEP)
}

/// メニュー・ダイアログに表示する最近使ったファイル(新しい順。設定上限 `max` まで、お気に入りは件数外で常時表示)
pub(crate) fn recent_files_of(history: &SharedHistory, max: usize) -> Vec<FileRecord> {
    let h = merged_history_of(history);
    let mut files = h.files;
    truncate_keeping(&mut files, max, |r| {
        h.favorites.contains(FavoriteKind::File, &r.path)
    });
    files
}

/// メニュー・ダイアログに表示する最近使ったフォルダ(新しい順。設定上限 `max` まで、お気に入りは件数外)
pub(crate) fn recent_folders_of(history: &SharedHistory, max: usize) -> Vec<String> {
    let h = merged_history_of(history);
    let mut folders = h.folders;
    truncate_keeping(&mut folders, max, |p| {
        h.favorites.contains(FavoriteKind::Folder, p)
    });
    folders
}

/// 存在しなかったファイル(`file`)・フォルダ(`folder`)を履歴から削除し、履歴ファイルへ即時反映する
/// (再読み込み側からも除外)。`loc` が None(設定未使用)時は書き込まない
pub(crate) fn forget_recent_in(
    history: &SharedHistory,
    loc: Option<&Location>,
    store: &dyn FileStore,
    file: Option<&str>,
    folder: Option<&str>,
) {
    let drop_files: Vec<String> = file.map(str::to_string).into_iter().collect();
    let drop_folders: Vec<String> = folder.map(str::to_string).into_iter().collect();
    let mut guard = history.borrow_mut();
    let h = &mut *guard;
    let edits: Vec<HistoryEdit> = drop_files
        .iter()
        .map(|p| HistoryEdit::RemoveFile(p.clone()))
        .chain(
            drop_folders
                .iter()
                .map(|p| HistoryEdit::RemoveFolder(p.clone())),
        )
        .collect();
    for list in [&mut h.mine, &mut h.read] {
        list.apply_edits(&edits);
    }
    h.rev += 1;
    let Some(loc) = loc else {
        return;
    };
    if let Ok(written) = reppuu_config::save_history_without(
        store,
        loc,
        &h.mine,
        &drop_files,
        &drop_folders,
        HISTORY_KEEP,
        HISTORY_KEEP,
    ) {
        h.mine.settle_after_write(written.clears);
        h.read = written;
        h.rev += 1;
    }
}

/// 警告閾値 `limit`(バイト。None なら警告しない)を超えるファイルサイズ(バイト)。
/// 警告無効・通常ファイルでない・存在しない場合は None
pub(crate) fn large_file_len_in(
    limit: Option<u64>,
    store: &dyn FileStore,
    path: &Path,
) -> Option<u64> {
    let limit = limit?;
    if !path.is_file() {
        return None;
    }
    let len = store.disk_stamp(path).ok()??.len;
    exceeds_warn_size(len, Some(limit)).then_some(len)
}

/// 大容量ファイルを開く確認ダイアログ(はい・いいえ、既定はいいえ)を `owner` 配下で表示する(オーナー無しは `NativeWindow(0)`)。
/// 確認不要(`limit` または `len` が None)または「はい」なら true
pub(crate) fn ask_large_open_with(
    message_box: &dyn reppuu_platform::MessageBox,
    owner: reppuu_platform::NativeWindow,
    path: &Path,
    limit: Option<u64>,
    len: Option<u64>,
) -> bool {
    let (Some(limit), Some(len)) = (limit, len) else {
        return true;
    };
    let text = trf(
        Id::LargeOpenConfirm,
        &[
            &path.display().to_string(),
            &megabytes_text(len),
            &(limit / BYTES_PER_MB).to_string(),
        ],
    );
    let answer = message_box.show(
        owner,
        reppuu_platform::MessageKind::Question,
        reppuu_platform::MessageButtons::YesNoDefaultNo,
        tr(Id::LargeOpenTitle),
        &text,
    );
    matches!(answer, Ok(reppuu_platform::MessageResult::Yes))
}

/// 最近使ったファイルからオープン要求を生成する(履歴の文字コードで開く。未知の名前なら自動判定。
/// 履歴由来の文字コードはユーザー明示指定ではない)
pub(crate) fn recent_file_request(record: &FileRecord) -> OpenRequest {
    let mode = CharCode::from_name(&record.encoding).map_or(OpenMode::Auto, OpenMode::Code);
    OpenRequest {
        path: PathBuf::from(&record.path),
        mode,
        explicit: false,
        view: None,
        caret: None,
        scroll: None,
        type_ext: None,
    }
}

/// 親フォルダパス。空の場合は None
fn folder_of(path: &str) -> Option<String> {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| !p.is_empty())
}

impl Win {
    // ---- 履歴 ----

    /// 履歴機能が有効か(設定未使用時は無効)
    pub(crate) fn history_enabled(&self) -> bool {
        self.config_loc.is_some()
    }

    /// 統合済み履歴全体(このプロセスの記録を優先して `read` とマージしたもの。上限件数まで)
    pub(crate) fn merged_history(&self) -> History {
        merged_history_of(&self.history)
    }

    /// メニュー・ダイアログに表示する最近使ったファイル(新しい順。設定件数まで、お気に入りは件数外で常時表示)
    pub(crate) fn recent_files(&self) -> Vec<FileRecord> {
        recent_files_of(&self.history, self.prefs.history_max_files)
    }

    /// メニュー・ダイアログに表示する最近使ったフォルダ(新しい順。設定件数まで、お気に入りは件数外)
    pub(crate) fn recent_folders(&self) -> Vec<String> {
        recent_folders_of(&self.history, self.prefs.history_max_folders)
    }

    /// 履歴内の `path` のレコード(表示件数設定にかかわらず保持全体から検索)
    pub(crate) fn history_record_for(&self, path: &Path) -> Option<FileRecord> {
        if !self.history_enabled() {
            return None;
        }
        let path = path.to_string_lossy();
        self.merged_history()
            .files
            .into_iter()
            .find(|r| same_path(&r.path, &path))
    }

    /// 履歴表示が更新された(メニュー再構築のトリガー)
    pub(crate) fn history_changed(&mut self) {
        self.history.borrow_mut().rev += 1;
    }

    /// キャレットの (行, 桁)(どちらも 0 始まり。桁は行頭からの文字数)
    pub(crate) fn caret_char_pos(&self) -> (usize, u32) {
        let buf = &self.editor.doc.buffer;
        let caret = self.editor.caret();
        let line = buf.line_of(caret);
        (line, char_col_at(buf, line, caret))
    }

    /// 現在文書の履歴レコード。パスあり・読み込み完了済み・ファイル実在時のみ返す
    /// (存在しないパスを新規文書として開いた場合は保存時に記録する)
    fn current_record(&self) -> Option<FileRecord> {
        let doc = &self.editor.doc;
        let path = doc.path.as_ref()?;
        if doc.is_loading() || !path.exists() {
            return None;
        }
        let (line, col) = self.caret_char_pos();
        let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Some(FileRecord {
            path: path.to_string_lossy().into_owned(),
            encoding: doc.code.status_name().to_string(),
            bom: doc.bom,
            line: to_u32(line),
            col,
            top_line: to_u32(self.viewport.top_line.saturating_sub(self.pad_applied)),
            bookmarks: self
                .editor
                .bookmarks()
                .as_slice()
                .iter()
                .take(BOOKMARKS_PER_FILE_MAX)
                .copied()
                .collect(),
        })
    }

    /// 現在文書(およびキャレット・表示位置)と親フォルダをこのプロセスの記録先頭へ追加する。
    /// ファイルへの書き出しは `write_history` が行う
    pub(crate) fn remember_current_doc(&mut self) {
        if !self.history_enabled() {
            return;
        }
        let Some(record) = self.current_record() else {
            return;
        };
        // 除外対象のファイルおよび親フォルダは記録しない(既存レコードは維持)
        let folder = folder_of(&record.path);
        let excluded = {
            let h = self.history.borrow();
            let list: Vec<String> = h
                .mine
                .excludes
                .iter()
                .chain(&h.read.excludes)
                .cloned()
                .collect();
            let data_dir = self
                .config_loc
                .as_ref()
                .map(|l| l.dir().display().to_string());
            is_excluded_path(&list, &record.path, data_dir.as_deref())
                || folder
                    .as_deref()
                    .is_some_and(|f| is_excluded_path(&list, f, data_dir.as_deref()))
        };
        if excluded {
            return;
        }
        let mut h = self.history.borrow_mut();
        if let Some(folder) = folder {
            h.mine.push_folder(folder, HISTORY_KEEP);
        }
        h.mine.push_file(record, HISTORY_KEEP);
        h.dirty = true;
        h.rev += 1;
    }

    /// 履歴ファイルへ保存する(書き込み前に再読み込みし、このプロセスの記録を優先してマージする)。
    /// 書き込み失敗時は通知せず続行する(dirty フラグを残し次回再試行)
    pub(crate) fn write_history(&mut self) {
        let Some(loc) = &self.config_loc else {
            return;
        };
        let mut h = self.history.borrow_mut();
        if let Ok(written) = reppuu_config::save_history_edited(
            &*self.file_store,
            loc,
            &h.mine,
            &h.pending,
            &[],
            &[],
            HISTORY_KEEP,
            HISTORY_KEEP,
        ) {
            h.mine.settle_after_write(written.clears);
            h.read = written;
            h.pending.clear();
            h.dirty = false;
            h.rev += 1;
        }
    }

    /// 現在文書を離れる際の処理(閉じる・別ファイルを開く・終了する)。位置を記録し、未書き込み分があれば履歴ファイルへ保存する
    pub(crate) fn leave_document(&mut self) {
        self.sync_outline_placement();
        self.remember_current_doc();
        if self.history.borrow().dirty {
            self.write_history();
        }
    }

    /// 存在しなかったファイル(`file`)・フォルダ(`folder`)を履歴から削除し、履歴ファイルへ即時反映する
    /// (再読み込み側からも除外)
    pub(crate) fn forget_recent(&mut self, file: Option<&str>, folder: Option<&str>) {
        forget_recent_in(
            &self.history,
            self.config_loc.as_ref(),
            &*self.file_store,
            file,
            folder,
        );
    }

    /// 履歴リビジョンが変わっていればメニューバーの履歴項目を更新する(表示時の再構築は platform-win)
    pub(crate) fn sync_recent_menu(&mut self) {
        let rev = self.history.borrow().rev;
        if self.menu_recent_rev == Some(rev) {
            return;
        }
        self.menu_recent_rev = Some(rev);
        let files: Vec<String> = self.recent_files().into_iter().map(|r| r.path).collect();
        let folders = self.recent_folders();
        let names = self.name_style();
        let favorites = self.merged_history().favorites;
        let icon = self.prefs.menu_icon;
        let items = dynamic_items_marked(
            &files,
            MENU_ID_RECENT_FILE,
            |p| self.is_open_path(p),
            |p| favorites.contains(FavoriteKind::File, p),
            icon,
            &names,
        );
        self.menu_host.set_dynamic(SLOT_RECENT_FILES, items);
        self.menu_host.set_dynamic(
            SLOT_RECENT_FOLDERS,
            dynamic_items_marked(
                &folders,
                MENU_ID_RECENT_FOLDER,
                |_| false,
                |p| favorites.contains(FavoriteKind::Folder, p),
                icon,
                &names,
            ),
        );
    }

    /// メニューバーの履歴項目が選択された。キー操作と同じオープン要求フローに乗せるため通知キューへ積む
    pub(crate) fn on_recent_menu(&mut self, target: RecentTarget) {
        match target {
            RecentTarget::File(i) => {
                if let Some(record) = self.recent_files().into_iter().nth(i) {
                    self.notices.push(Notice::RecentFile(record));
                }
            }
            RecentTarget::Folder(i) => {
                if let Some(folder) = self.recent_folders().into_iter().nth(i) {
                    self.notices.push(Notice::RecentFolder(folder));
                }
            }
        }
    }

    // ---- 最近使ったファイル・フォルダを開く ----

    /// 最近使ったファイルを開く。存在しなければ通知して履歴から削除する。
    /// 履歴の文字コードを指定して開く(前回との文字コード不一致確認は行わない)。未知の名前なら自動判定
    pub(crate) fn open_recent_file(&mut self, record: &FileRecord) {
        if !Path::new(&record.path).is_file() {
            self.notices
                .push(Notice::Error(strings::recent_file_missing(&record.path)));
            self.forget_recent(Some(&record.path), None);
            return;
        }
        // 履歴由来の文字コードはユーザー明示指定ではない(既に開いているファイルなら異なっていても通知しない)
        self.notices
            .push(Notice::Open(OpenTarget::File(recent_file_request(record))));
    }

    /// 最近使ったフォルダを選択した。そのフォルダで「開く」ダイアログを表示する。存在しなければ通知して履歴から削除する
    pub(crate) fn open_recent_folder(&mut self, folder: String) {
        if !Path::new(&folder).is_dir() {
            self.notices
                .push(Notice::Error(strings::recent_folder_missing(&folder)));
            self.forget_recent(None, Some(&folder));
            return;
        }
        self.notices.push(Notice::Open(OpenTarget::Dialog {
            folder: Some(PathBuf::from(folder)),
        }));
    }

    /// ファイルのオープン要求(「開く」ダイアログ・最近使ったファイル・ドロップ・起動引数)。
    /// ビューモード指定を適用し、現在文書の位置を保存してから開く。キャレット復元先は
    /// 要求指定(起動引数)があればそれ、無ければ履歴(`restore_caret` 有効時)。
    /// ブックマークは履歴に存在し `restore_bookmarks` が有効なら読み込み完了時に復元する(行・桁指定時も有効)。
    /// 自動判定で開く場合は履歴の文字コードを保持し、判定結果と異なれば確認する
    pub(crate) fn open_request(&mut self, request: OpenRequest) {
        // 大容量ファイルは文書切り替え前に確認する(確認ダイアログはイベント処理後に表示)
        if self.large_file_len(&request.path).is_some() {
            self.notices.push(Notice::ConfirmLargeOpen(request));
            return;
        }
        self.open_request_confirmed(&request);
    }

    /// 設定上の警告閾値を超えるファイルサイズ(バイト)。警告無効・通常ファイルでない・不在時は None
    pub(crate) fn large_file_len(&self, path: &Path) -> Option<u64> {
        large_file_len_in(self.prefs.warn_large_bytes, &*self.file_store, path)
    }

    /// 大容量ファイルを開く確認(はい・いいえ、既定はいいえ)。はいなら開き、いいえなら何もしない
    pub(crate) fn confirm_large_open(&mut self, request: &OpenRequest) {
        if self.ask_large_open(&request.path) {
            self.open_request_confirmed(request);
        }
    }

    /// オープン前の大容量ファイル確認。確認不要または「はい」なら true。
    /// ハブがウィンドウ(タブ)を作成する前にも使用する
    pub(crate) fn ask_large_open(&mut self, path: &Path) -> bool {
        ask_large_open_with(
            &*self.message_box,
            self.owner(),
            path,
            self.prefs.warn_large_bytes,
            self.large_file_len(path),
        )
    }

    /// 複数(`count` 個)のウィンドウを閉じる確認(はい・いいえ、既定はいいえ)。はいなら true
    pub(crate) fn confirm_close_multiple(&mut self, count: usize) -> bool {
        let text = trf(Id::CloseMultipleConfirm, &[&count.to_string()]);
        let answer = self.message_box.show(
            self.owner(),
            reppuu_platform::MessageKind::Question,
            reppuu_platform::MessageButtons::YesNoDefaultNo,
            tr(Id::CloseMultipleTitle),
            &text,
        );
        matches!(answer, Ok(reppuu_platform::MessageResult::Yes))
    }

    /// 全ウィンドウを閉じてアプリケーションを終了するかの確認(はい・いいえ、既定はいいえ)。はいなら true
    pub(crate) fn confirm_exit(&mut self) -> bool {
        let answer = self.message_box.show(
            self.owner(),
            reppuu_platform::MessageKind::Question,
            reppuu_platform::MessageButtons::YesNoDefaultNo,
            tr(Id::ExitConfirmTitle),
            tr(Id::ExitConfirm),
        );
        matches!(answer, Ok(reppuu_platform::MessageResult::Yes))
    }

    /// `open_request` のサイズ確認済み本体
    pub(crate) fn open_request_confirmed(&mut self, request: &OpenRequest) {
        if let Some(on) = request.view {
            self.set_view_mode(on);
        }
        self.leave_document();
        let record = self.history_record_for(&request.path);
        let from_history = record
            .as_ref()
            .filter(|_| self.prefs.restore_caret)
            .map(target_of);
        let marks = bookmarks_to_restore(record.as_ref(), self.prefs.restore_bookmarks);
        let last_code = if request.mode == OpenMode::Auto {
            record.and_then(|r| CharCode::from_name(&r.encoding))
        } else {
            None
        };
        // 表示位置指定(`-VX`・`-VY`)のみの場合、キャレット復元先は履歴または先頭とする
        let caret = request
            .caret
            .or(from_history)
            .or_else(|| request.scroll.map(|_| START_TARGET));
        // 起動引数 `-TYPE`: このファイルを開く間だけ該当タイプを一時適用する
        self.open_type = request
            .type_ext
            .as_deref()
            .map(|ext| crate::filetype::temp_type_for_ext(&self.prefs.types, ext).id);
        self.open(&request.path, request.mode, caret, last_code);
        self.open_type = None;
        if let Some(scroll) = request.scroll {
            self.set_restore_scroll(scroll);
        }
        if let Some(marks) = marks {
            self.carry_bookmarks(marks);
        }
    }

    /// 既にこのウィンドウで開いているファイルへのオープン要求(二重オープンしない)。ウィンドウを前面化し、
    /// 要求にキャレット位置があれば移動する(移動履歴に記録)。ユーザー明示の文字コードが現在と異なれば
    /// 開き直しを促す通知を出す(履歴由来の文字コードでは通知しない)。ビューモードの違いは前面化のみ
    pub(crate) fn show_existing(&mut self, request: &OpenRequest) {
        self.bring_to_front();
        if let Some(target) = request.caret {
            self.move_caret_for_open(target);
        }
        if let Some(scroll) = request.scroll {
            self.scroll_for_open(scroll);
        }
        let current = self.editor.doc.code;
        if let Some(code) = code_to_warn(request.mode, request.explicit, current)
            && let Some(path) = self.doc_path()
        {
            let text = strings::opened_other_encoding(
                &path.display().to_string(),
                &current.dialog_name(),
                &code.dialog_name(),
            );
            self.notices.push(Notice::Message(text));
        }
    }

    /// 前回と異なる文字コードの確認。はい: 前回の文字コードで開き直す(キャレット復元先は維持)、
    /// いいえ: 今回のまま。確認中に別文書へ切り替わっていたら何もしない
    pub(crate) fn encoding_mismatch(
        &mut self,
        path: &Path,
        now: CharCode,
        last: CharCode,
        restore: Option<RestoreTarget>,
    ) {
        if self.editor.doc.path.as_deref() != Some(path) {
            return;
        }
        let message = strings::encoding_mismatch(
            &path.display().to_string(),
            &now.dialog_name(),
            &last.dialog_name(),
        );
        let answer = self.message_box.show(
            self.owner(),
            reppuu_platform::MessageKind::Question,
            reppuu_platform::MessageButtons::YesNo,
            strings::encoding_mismatch_title(),
            &message,
        );
        if matches!(answer, Ok(reppuu_platform::MessageResult::Yes)) {
            // 履歴から復元予定のブックマークが未適用ならそれも引き継ぐ
            let marks = self.bookmarks_to_carry();
            self.open(path, OpenMode::Code(last), restore, None);
            self.carry_bookmarks(marks);
        }
    }

    // ---- ドラッグ&ドロップ ----

    /// 蓄積したドロップパスを一括処理する(イベント処理後)。
    /// フォルダを除いたファイルをドロップ順に上限までオープン要求へ変換し、超過件数はステータスバーに通知する。
    /// 超過通知が無くフォルダが含まれていれば「フォルダーは開けません」と通知する
    pub(crate) fn process_drops(&mut self) {
        if self.dropped.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.dropped);
        let (folders, files) = split_dropped(paths, Path::is_dir);
        let close_open = self.prefs.drop_close_open;
        let max = drop_open_limit(close_open, self.prefs.drop_max);
        let plan = plan_drops(files.len(), folders.len(), max);
        if let Some(notice) = plan.notice {
            self.show_status_notice(match notice {
                DropNotice::OthersIgnored(n) => strings::drop_others_ignored(n),
                DropNotice::FolderNotOpened => strings::drop_folder_only().to_string(),
            });
        }
        let requests = drop_requests(files, plan.open);
        // 「閉じて開く」: 現在文書を閉じ(未保存なら確認)、先頭 1 件をこのウィンドウで開く
        if close_open {
            if let Some(request) = requests.into_iter().next() {
                self.notices
                    .push(Notice::Guarded(Action::CloseOpenFile(request)));
            }
            return;
        }
        if !requests.is_empty() {
            self.requests.push(HubRequest::Open {
                requests,
                allow_current: true,
                external: false,
            });
        }
    }

    /// ステータスバー左側に通知を表示する(次のキー入力・クリックで消去)
    pub(crate) fn show_status_notice(&mut self, text: String) {
        self.status_notice = Some(text);
        self.repaint_status();
    }
}

impl Win {
    // ---- ツールバーの「開く」▼メニュー ----

    /// 「開く」一覧コマンド: ツールバーの▼と同じメニューを「開く」ボタンの左下に表示する
    /// (ボタンが無ければキャレット位置)。メニューはイベント処理後に表示する
    pub(crate) fn open_list(&mut self) {
        let Some((x, y)) = self.open_button_pos().or_else(|| self.caret_menu_pos()) else {
            return;
        };
        self.notices.push(Notice::ToolbarDropdown { x, y });
    }

    /// ツールバーの「開く」ボタンの左下座標(クライアント座標)。ツールバー非表示・ボタン不在時は None
    fn open_button_pos(&mut self) -> Option<(i32, i32)> {
        if !self.toolbar_visible() {
            return None;
        }
        self.layout_toolbar();
        let i = self
            .toolbar_commands
            .iter()
            .position(|&c| c == AppCommand::Open)?;
        let full = self.toolbar.full_rect(i)?;
        Some((full.x, full.bottom()))
    }

    /// ▼メニューを表示する。座標はクライアント座標(物理ピクセル、ボタン左下)。
    /// 選択結果はメニューバー・キー操作と同じ経路で処理し、終了後は▼の押下状態を解除する
    pub(crate) fn toolbar_dropdown(&mut self, x: i32, y: i32) {
        // 押下状態表示中はツールチップを出さない
        if self.tooltip_for.take().is_some() {
            self.tooltip.hide();
        }
        self.repaint_toolbar();
        let files: Vec<String> = self.recent_files().into_iter().map(|r| r.path).collect();
        let folders = self.recent_folders();
        let names = self.name_style();
        let favorites = self.merged_history().favorites;
        let (file_fav, folder_fav) = (
            |p: &str| favorites.contains(FavoriteKind::File, p),
            |p: &str| favorites.contains(FavoriteKind::Folder, p),
        );
        let marks = FavoriteMarks {
            file: &file_fav,
            folder: &folder_fav,
            icon: self.prefs.menu_icon,
        };
        let (items, actions) = dropdown_menu_marked(
            &files,
            &folders,
            &self.menu_facts(),
            |p| self.is_open_path(p),
            &marks,
            &names,
        );
        let picked = self.popup_menu.show(self.owner(), &items, x, y);
        let (mx, my) = (self.mouse.x as i32, self.mouse.y as i32);
        if self.toolbar.close_arrow(mx, my) {
            self.repaint_toolbar();
        }
        match picked {
            Ok(Some(i)) => match actions.get(i).copied().flatten() {
                Some(DropdownAction::File(n)) => self.on_recent_menu(RecentTarget::File(n)),
                Some(DropdownAction::Folder(n)) => self.on_recent_menu(RecentTarget::Folder(n)),
                Some(DropdownAction::New) => self.run_command(AppCommand::New),
                Some(DropdownAction::Open) => self.run_command(AppCommand::Open),
                None => {}
            },
            Ok(None) => {}
            Err(e) => self
                .notices
                .push(Notice::Error(strings::menu_failed(&e.to_string()))),
        }
    }
}

/// 履歴クリアの対象スコープ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryScope {
    /// 最近使ったファイル
    Files,
    /// 最近使ったフォルダー
    Folders,
}

/// 履歴 `scope` を空にして履歴ファイルへ即時保存する。他種別(検索・置換・Grep・比較・ウィンドウ等)は保持する。
/// `mine` と `read` を空にし、該当スコープのクリアリビジョンを 1 進める。
/// 小さいリビジョンの履歴はマージ時に破棄され、他インスタンスも次回書き込み時に古い記録を捨てる(復活しない)。
/// 表示リビジョンも進むため全ウィンドウのメニューが次回同期で空になる。
/// 設定未使用(`loc` が None)時はメモリ上のストアのみ空にする。書き込み失敗時はエラー文言を返す
pub(crate) fn clear_history(
    history: &SharedHistory,
    store: &dyn FileStore,
    loc: Option<&Location>,
    scope: HistoryScope,
) -> Result<(), String> {
    let mut guard = history.borrow_mut();
    let h = &mut *guard;
    let disk = loc
        .map(reppuu_config::load_history)
        .unwrap_or_default()
        .clears;
    let files = scope == HistoryScope::Files;
    h.mine.clear(files, !files, disk);
    match scope {
        HistoryScope::Files => h.read.files.clear(),
        HistoryScope::Folders => h.read.folders.clear(),
    }
    h.rev += 1;
    let Some(loc) = loc else {
        return Ok(());
    };
    match reppuu_config::save_history(store, loc, &h.mine, HISTORY_KEEP, HISTORY_KEEP) {
        Ok(written) => {
            h.mine.settle_after_write(written.clears);
            h.read = written;
            h.dirty = false;
            h.rev += 1;
            Ok(())
        }
        Err(e) => {
            // 次回再試行する(リビジョンは進めたまま)
            h.dirty = true;
            Err(strings::history_clear_failed(
                &loc.history_path().display().to_string(),
                &e.to_string(),
            ))
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/recent/tests.rs"]
mod tests;
