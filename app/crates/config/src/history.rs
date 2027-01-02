//! 履歴ファイル(`history.toml`)の型、読み書き、マージ処理。
//! 最近使ったファイル(`[[file]]`)およびフォルダー(`[[folder]]`)を新しい順に保持する。
//! 検索履歴(`[search]`)、ウィンドウサイズ(`[window]`)、アウトラインウィンドウの位置・サイズ(`[outline]`)も保持する。
//! アプリは文書を閉じる・別のファイルを開く・終了するタイミングで書き込む。

use std::fmt::Write as _;

use crate::dock::{DockLayout, DockSettings, dock_size_valid, place_from_name, place_name};
use crate::history_edit::{EXCLUDE_MAX, FAVORITE_MAX, Favorites, HistoryEdit, truncate_keeping};
use crate::items::{BOOKMARKS_PER_FILE_MAX, HISTORY_MAX, WORD_HISTORY_LEN_LIMIT, WORD_HISTORY_MAX};
use crate::lang::{Id, Lang, language};
use crate::settings::push_note;
use crate::toml::{Doc, EOL, LineKind, Scope, Value, render_string};

/// テーブル配列名
const TABLE_FILE: &str = "file";
const TABLE_FOLDER: &str = "folder";
const TABLE_FAVORITE: &str = "favorite";
const TABLE_EXCLUDE: &str = "exclude";
/// お気に入り種別のキーと値
const KEY_KIND: &str = "kind";
const KIND_FILE: &str = "file";
const KIND_FOLDER: &str = "folder";
/// キー
const KEY_PATH: &str = "path";
const KEY_ENCODING: &str = "encoding";
const KEY_BOM: &str = "bom";
const KEY_LINE: &str = "line";
const KEY_COL: &str = "col";
const KEY_TOP: &str = "top";
const KEY_BOOKMARKS: &str = "bookmarks";
/// 検索履歴テーブルとキー
const TABLE_CLEAR: &str = "clear";
const KEY_CLEAR_FILES: &str = "files";
const KEY_CLEAR_FOLDERS: &str = "folders";

const TABLE_SEARCH: &str = "search";
const KEY_FIND: &str = "find";
const KEY_REPLACE: &str = "replace";
/// Grep の履歴・選択状態テーブルとキー
const TABLE_GREP: &str = "grep";
const KEY_GREP_FOLDERS: &str = "folders";
const KEY_GREP_FILES: &str = "files";
const KEY_GREP_EXCLUDE_FILES: &str = "exclude_files";
const KEY_GREP_EXCLUDE_FOLDERS: &str = "exclude_folders";
const KEY_GREP_SUBFOLDERS: &str = "subfolders";
const KEY_GREP_DEFAULT_FOLDER: &str = "default_folder";
const KEY_GREP_EXCLUDE_REGEX: &str = "exclude_regex";
const KEY_GREP_OUTPUT: &str = "output";
const KEY_GREP_FORMAT: &str = "format";
const KEY_GREP_FIRST_ONLY: &str = "first_only";
const KEY_GREP_PER_FOLDER: &str = "per_folder";
const KEY_GREP_BASE_FOLDER: &str = "base_folder";
const KEY_GREP_ENCODING: &str = "encoding";
const KEY_GREP_BACKUP: &str = "backup";
const KEY_GREP_PASTE: &str = "paste";
/// タグキーワード履歴およびタグ作成・一覧ダイアログの選択状態テーブルとキー
const TABLE_TAGS: &str = "tags";
const KEY_TAGS_KEYWORDS: &str = "keywords";
const KEY_TAGS_KEYWORD_CASE: &str = "keyword_case";
const KEY_TAGS_KEYWORD_ANYWHERE: &str = "keyword_anywhere";
const KEY_TAGS_MAKE_FOLDER: &str = "make_folder";
const KEY_TAGS_MAKE_SUBFOLDERS: &str = "make_subfolders";
const KEY_TAGS_MAKE_OPTIONS: &str = "make_options";
/// 外部コマンドダイアログの履歴・選択状態テーブルとキー
const TABLE_EXEC: &str = "exec";
const KEY_EXEC_COMMANDS: &str = "commands";
const KEY_EXEC_DIRS: &str = "dirs";
const KEY_EXEC_CAPTURE: &str = "capture";
const KEY_EXEC_CAPTURE_ENCODING: &str = "capture_encoding";
const KEY_EXEC_TO_EDITOR: &str = "to_editor";
const KEY_EXEC_STDIN: &str = "stdin";
const KEY_EXEC_STDIN_ENCODING: &str = "stdin_encoding";
const KEY_EXEC_USE_DIR: &str = "use_dir";
/// インポート・エクスポートで前回使用したフォルダーのテーブルとキー
const TABLE_IMPORT_EXPORT: &str = "import_export";
const KEY_IMPORT_EXPORT_FOLDER: &str = "folder";

/// 外部コマンドダイアログの文字コード既定値(ステータスバー表記名)
pub const EXEC_ENCODING_DEFAULT: &str = "SJIS";

const TABLE_DIFF: &str = "diff";
const KEY_DIFF_IGNORE_CASE: &str = "ignore_case";
const KEY_DIFF_IGNORE_SPACE: &str = "ignore_space";
const KEY_DIFF_IGNORE_SPACE_CHANGE: &str = "ignore_space_change";
const KEY_DIFF_IGNORE_BLANK_LINES: &str = "ignore_blank_lines";
const KEY_DIFF_TAB_SPACE: &str = "tab_space";
const KEY_DIFF_EDIT_IS_OLD: &str = "edit_is_old";
const KEY_DIFF_NOTIFY_NONE: &str = "notify_none";
const KEY_DIFF_USE_FILE: &str = "use_file";
const KEY_DIFF_FILE: &str = "file";
const KEY_DIFF_SIDE_BY_SIDE: &str = "side_by_side";
/// ウィンドウサイズ・位置テーブルとキー
const TABLE_WINDOW: &str = "window";
const KEY_WIDTH: &str = "width";
const KEY_HEIGHT: &str = "height";
const KEY_MAXIMIZED: &str = "maximized";
/// アウトラインウィンドウの位置・サイズテーブルとキー(幅・高さのキーは `[window]` と共通)
const TABLE_OUTLINE: &str = "outline";
const KEY_X: &str = "x";
const KEY_Y: &str = "y";
/// ドッキング配置のキー(共通配置は `[outline]`、タイプ別配置は `[[outline_type]]`。`id` はタイプ ID)
const TABLE_OUTLINE_TYPE: &str = "outline_type";
const KEY_ID: &str = "id";
const KEY_DOCK: &str = "dock";
const KEY_DOCK_LEFT: &str = "dock_left";
const KEY_DOCK_RIGHT: &str = "dock_right";
const KEY_DOCK_TOP: &str = "dock_top";
const KEY_DOCK_BOTTOM: &str = "dock_bottom";
const KEY_DOCK_SHOWN: &str = "dock_shown";
const KEY_DOCK_SYNC: &str = "dock_sync";
/// 記憶するサイズ(論理ピクセル)の許容範囲。範囲外は読み込み・保存時に破棄する(極端なサイズで開くのを防ぐため)
pub const REMEMBER_SIZE_MIN: u32 = 200;
pub const REMEMBER_SIZE_MAX: u32 = 20000;
/// ブックマーク行番号の区切り文字
const BOOKMARK_SEPARATOR: &str = ",";
/// 履歴ファイル先頭の説明コメント文字列 ID
const FILE_HEADER: Id = Id::NoteHistoryHeader;

/// 最近使ったファイル 1 件
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRecord {
    pub path: String,
    /// 文字コード名(`--encoding` と同じ形式)
    pub encoding: String,
    pub bom: bool,
    /// キャレット行(0 始まりの論理行)
    pub line: u32,
    /// キャレット桁: 行先頭からの文字数(Rust の `char` 単位、0 始まり)。フォント・タブ幅・あいまい幅が変わってもずれない
    /// (ステータスバーの桁とは異なる)
    pub col: u32,
    /// 画面先頭の論理行(0 始まり。検索パネル等の空き行は含まない)
    pub top_line: u32,
    /// ブックマーク行(0 始まりの論理行、昇順。1 ファイル最大 `BOOKMARKS_PER_FILE_MAX` 個)
    pub bookmarks: Vec<usize>,
}

/// 記憶したウィンドウサイズ(位置は `History::window_pos`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSize {
    /// 通常状態(最大化時は復元後)のクライアント領域サイズ。論理ピクセル(DPI 非依存)
    pub width: u32,
    pub height: u32,
    /// 最大化状態だったか
    pub maximized: bool,
}

impl WindowSize {
    /// 保存可能なサイズか(`REMEMBER_SIZE_MIN`〜`REMEMBER_SIZE_MAX`)
    pub fn is_valid(&self) -> bool {
        size_in_range(self.width) && size_in_range(self.height)
    }
}

/// アウトラインウィンドウの位置とサイズ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlineRect {
    /// 左上座標(スクリーン座標、物理ピクセル)
    pub x: i32,
    pub y: i32,
    /// 外枠サイズ(論理ピクセル、DPI 非依存)
    pub width: u32,
    pub height: u32,
}

impl OutlineRect {
    /// 保存可能なサイズか(`REMEMBER_SIZE_MIN`〜`REMEMBER_SIZE_MAX`)
    pub fn is_valid(&self) -> bool {
        size_in_range(self.width) && size_in_range(self.height)
    }
}

fn size_in_range(n: u32) -> bool {
    (REMEMBER_SIZE_MIN..=REMEMBER_SIZE_MAX).contains(&n)
}

/// Grep パネルのチェック・ラジオ・文字コード選択状態(単語単位・大小区別・正規表現は現在の検索条件のため除外)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepSettings {
    /// サブフォルダーも検索
    pub subfolders: bool,
    /// カレントフォルダーが初期値
    pub default_folder: bool,
    /// 除外ファイルを正規表現で書く
    pub exclude_regex: bool,
    /// 結果出力(0 該当行、1 該当部分、2 否該当行)
    pub output: u8,
    /// 結果出力形式(0 ノーマル、1 ファイル毎、2 結果のみ)
    pub format: u8,
    pub first_only: bool,
    pub per_folder: bool,
    pub base_folder: bool,
    /// 文字コード名(`--encoding` と同じ形式)。空は自動選択
    pub encoding: String,
    /// Grep 置換: バックアップ作成
    pub backup: bool,
    /// Grep 置換: クリップボードの内容で置換(置換パネル側とは独立)
    pub paste: bool,
}

impl Default for GrepSettings {
    fn default() -> Self {
        Self {
            subfolders: true,
            default_folder: false,
            exclude_regex: false,
            output: 0,
            format: 0,
            first_only: false,
            per_folder: false,
            base_folder: false,
            encoding: String::new(),
            backup: true,
            paste: false,
        }
    }
}

/// `GrepSettings::output`・`format` の最大値
const GREP_CHOICE_MAX: u8 = 2;

/// Grep の履歴(検索場所・対象・除外ファイル・除外フォルダーの入力値、新しい順)とパネル選択状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrepHistory {
    pub folders: Vec<String>,
    pub files: Vec<String>,
    pub exclude_files: Vec<String>,
    pub exclude_folders: Vec<String>,
    /// パネルの選択状態(未記録なら None)
    pub settings: Option<GrepSettings>,
}

impl GrepHistory {
    fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.files.is_empty()
            && self.exclude_files.is_empty()
            && self.exclude_folders.is_empty()
            && self.settings.is_none()
    }
}

/// タグジャンプ一覧ダイアログ(キーワード指定時)とタグファイル作成ダイアログの選択状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagSettings {
    /// 一覧ダイアログの「英大文字と小文字を区別する」
    pub keyword_case: bool,
    /// 一覧ダイアログの「名前の途中にも一致する」
    pub keyword_anywhere: bool,
    /// 最後にタグファイルを作成したフォルダー
    pub make_folder: String,
    /// タグファイル作成の「サブフォルダーも対象にする」
    pub make_subfolders: bool,
    /// タグファイル作成の「ctags のオプション」
    pub make_options: String,
}

/// タグキーワード履歴(新しい順)とダイアログ選択状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagsHistory {
    pub keywords: Vec<String>,
    /// ダイアログ選択状態(未記録なら None)
    pub settings: Option<TagSettings>,
}

impl TagsHistory {
    fn is_empty(&self) -> bool {
        self.keywords.is_empty() && self.settings.is_none()
    }
}

/// 外部コマンドダイアログのチェック・文字コード選択状態
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecSettings {
    /// 出力を受け取る
    pub capture: bool,
    /// 出力の文字コード名(ステータスバー表記名)
    pub capture_encoding: String,
    /// 出力を編集中文書に挿入する(false ならアウトプットへ出力)
    pub to_editor: bool,
    /// 標準入力に送る
    pub stdin: bool,
    /// 標準入力の文字コード名(ステータスバー表記名)
    pub stdin_encoding: String,
    /// 作業フォルダーを指定する
    pub use_dir: bool,
}

impl Default for ExecSettings {
    fn default() -> Self {
        Self {
            capture: true,
            capture_encoding: EXEC_ENCODING_DEFAULT.to_string(),
            to_editor: false,
            stdin: false,
            stdin_encoding: EXEC_ENCODING_DEFAULT.to_string(),
            use_dir: false,
        }
    }
}

/// 外部コマンド履歴(コマンド・作業フォルダー入力値、新しい順)とダイアログ選択状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecHistory {
    pub commands: Vec<String>,
    pub dirs: Vec<String>,
    /// ダイアログ選択状態(未記録なら None)
    pub settings: Option<ExecSettings>,
}

impl ExecHistory {
    fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.dirs.is_empty() && self.settings.is_none()
    }
}

/// ファイル比較ダイアログの選択状態
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSettings {
    /// 大文字小文字の同一視
    pub ignore_case: bool,
    /// 空白無視
    pub ignore_space: bool,
    /// 空白変更無視
    pub ignore_space_change: bool,
    /// 空白行無視
    pub ignore_blank_lines: bool,
    /// タブ空白変換
    pub tab_space: bool,
    /// 編集中ファイルを旧ファイルとして扱う
    pub edit_is_old: bool,
    /// 差分が無いときにメッセージを表示
    pub notify_none: bool,
    /// 比較相手に外部ファイルを選ぶ(false なら他の編集中ファイル)
    pub use_file: bool,
    /// 外部ファイルパス(最後に使用した 1 件)
    pub file: String,
    /// ファイル内容比較の「左右に表示」
    pub side_by_side: bool,
}

impl Default for DiffSettings {
    fn default() -> Self {
        Self {
            ignore_case: false,
            ignore_space: false,
            ignore_space_change: false,
            ignore_blank_lines: false,
            tab_space: false,
            edit_is_old: false,
            notify_none: false,
            use_file: false,
            file: String::new(),
            side_by_side: true,
        }
    }
}

/// 履歴。すべて新しい順
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub files: Vec<FileRecord>,
    pub folders: Vec<String>,
    /// 検索履歴(検索・置換前・インクリメンタルサーチの語)
    pub find: Vec<String>,
    /// 置換後履歴
    pub replace: Vec<String>,
    /// Grep 履歴と選択状態
    pub grep: GrepHistory,
    /// 外部コマンド履歴と選択状態
    pub exec: ExecHistory,
    /// タグキーワード履歴およびタグジャンプ一覧・タグファイル作成ダイアログの選択状態
    pub tags: TagsHistory,
    /// ファイル比較の選択状態(未記録なら None)
    pub diff: Option<DiffSettings>,
    /// インポート・エクスポートで前回使用したフォルダー(空は設定フォルダー。未記録なら None)
    pub import_folder: Option<String>,
    /// 最後にリサイズしたウィンドウサイズ(無ければ None)
    pub window: Option<WindowSize>,
    /// 最後に移動したウィンドウ位置(外枠左上、スクリーン座標、物理ピクセル。無ければ None)
    pub window_pos: Option<(i32, i32)>,
    /// アウトラインウィンドウの位置とサイズ(無ければ None)
    pub outline: Option<OutlineRect>,
    /// アウトラインウィンドウのドッキング配置(共通・タイプ別・同期。None ならすべて既定値)
    pub dock: Option<DockSettings>,
    /// 履歴クリアの世代番号(ファイル保存対象)。ファイル側が自プロセスより新しければ他プロセスがクリア済み
    pub clears: Clears,
    /// 前回の保存成功後に自プロセスが追加したファイル・フォルダー(非保存)。
    /// 他プロセスがクリアしたとき、自記録からはこの分だけを残す
    pub fresh_files: Vec<String>,
    pub fresh_folders: Vec<String>,
    /// お気に入り(件数上限の対象外で押し出されない、保存対象)。
    /// 自プロセス記録(`mine`)では前回保存後に追加した分のみ保持する
    pub favorites: Favorites,
    /// 履歴除外パターン(`*`・`?`・メタ文字列対応、保存対象)。`mine` では保存後に追加した分のみ保持する
    pub excludes: Vec<String>,
}

/// 履歴クリアの世代番号。対象ごとにクリアするたび 1 増える。未作成ファイルは 0(時刻には依存しない)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clears {
    pub files: u64,
    pub folders: u64,
}

impl Clears {
    /// 各フィールドの最大値を取る
    pub fn max(self, other: Clears) -> Clears {
        Clears {
            files: self.files.max(other.files),
            folders: self.folders.max(other.folders),
        }
    }
}

/// 語を履歴に追加してよいか(空文字および `WORD_HISTORY_LEN_LIMIT` 文字以上は除外)
pub fn word_fits_history(word: &str) -> bool {
    !word.is_empty() && word.chars().count() < WORD_HISTORY_LEN_LIMIT
}

/// 語 `word` を履歴 `list`(新しい順)の先頭に追加する。完全一致(大小区別)する既存項目は削除し、
/// `WORD_HISTORY_MAX` 件に切り詰める。追加不可の語は何もしない。変化があれば true
pub fn push_word(list: &mut Vec<String>, word: &str) -> bool {
    if !word_fits_history(word) || list.first().is_some_and(|w| w == word) {
        return false;
    }
    list.retain(|w| w != word);
    list.insert(0, word.to_string());
    list.truncate(WORD_HISTORY_MAX);
    true
}

/// 読み込んだ語配列を正規化する(不正な語と重複を除去し、件数上限で切り詰める)
fn clean_words(words: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words {
        if word_fits_history(w) && !out.contains(w) {
            out.push(w.clone());
        }
    }
    out.truncate(WORD_HISTORY_MAX);
    out
}

/// `first`(優先)と `second` を重複排除・件数制限付きでマージする
fn merge_words(first: &[String], second: &[String]) -> Vec<String> {
    let all: Vec<String> = first.iter().chain(second).cloned().collect();
    clean_words(&all)
}

/// パス配列 `first`(優先)と `second` を、重複排除・`remove` 除外・お気に入り上限切り詰めでマージする
fn merge_paths(first: &[String], second: &[String], remove: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in first.iter().chain(second) {
        if remove.iter().any(|r| same_path(r, p)) || out.iter().any(|o| same_path(o, p)) {
            continue;
        }
        out.push(p.clone());
    }
    out.truncate(FAVORITE_MAX);
    out
}

/// 文字列配列 `first`(優先)と `second` を完全一致で重複排除し、除外上限で切り詰めてマージする
fn merge_exact(first: &[String], second: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in first.iter().chain(second) {
        if !p.is_empty() && !out.contains(p) {
            out.push(p.clone());
        }
    }
    out.truncate(EXCLUDE_MAX);
    out
}

/// 2 つのパス文字列が同一箇所を指すか。Windows では大文字小文字と `/`・`\` の差異を無視する
pub fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        let norm = |s: &str| s.replace('/', "\\").to_lowercase();
        norm(a) == norm(b)
    } else {
        a == b
    }
}

fn limit(max: usize) -> usize {
    max.min(HISTORY_MAX as usize)
}

impl History {
    /// 先頭に `record` を追加する。同一パスの古い記録を削除し `max` 件に切り詰める
    pub fn push_file(&mut self, record: FileRecord, max: usize) {
        self.files.retain(|r| !same_path(&r.path, &record.path));
        self.fresh_files.retain(|p| !same_path(p, &record.path));
        self.fresh_files.push(record.path.clone());
        self.files.insert(0, record);
        let fav = &self.favorites.files;
        truncate_keeping(&mut self.files, limit(max), |r| {
            fav.iter().any(|f| same_path(f, &r.path))
        });
    }

    /// 先頭にフォルダー `path` を追加する。同一パスの古い記録を削除し `max` 件に切り詰める
    pub fn push_folder(&mut self, path: String, max: usize) {
        self.folders.retain(|p| !same_path(p, &path));
        self.fresh_folders.retain(|p| !same_path(p, &path));
        self.fresh_folders.push(path.clone());
        self.folders.insert(0, path);
        let fav = &self.favorites.folders;
        truncate_keeping(&mut self.folders, limit(max), |p| {
            fav.iter().any(|f| same_path(f, p))
        });
    }

    /// 自プロセスの記録を履歴ファイルのクリア世代番号 `current` に同期する。
    /// ファイル側が新しい対象については他プロセスでクリア済みとみなし、前回保存後に追加した分(`fresh_*`)のみ残す。
    /// 世代番号は双方の大きい方を採用する
    pub fn settled(&self, current: Clears) -> History {
        let mut out = self.clone();
        let fresh = |list: &[String], p: &str| list.iter().any(|f| same_path(f, p));
        if current.files > self.clears.files {
            out.files.retain(|r| fresh(&self.fresh_files, &r.path));
            out.favorites.files.clear();
        }
        if current.folders > self.clears.folders {
            out.folders.retain(|p| fresh(&self.fresh_folders, p));
            out.favorites.folders.clear();
        }
        out.clears = self.clears.max(current);
        out
    }

    /// 保存成功後の後処理(保存後の世代番号は `written`): 記録を世代番号に合わせ、未保存追加分(`fresh_*`)をクリアする
    pub fn settle_after_write(&mut self, written: Clears) {
        *self = self.settled(written);
        self.fresh_files.clear();
        self.fresh_folders.clear();
        // お気に入り・除外は保存済みファイルが正となる(他プロセスで解除した項目が次回保存で復活しないようにする)
        self.favorites = Favorites::default();
        self.excludes.clear();
    }

    /// `files`・`folders` をクリアする: 自記録(お気に入り含む)を空にし、世代番号を `disk`(既存ファイルの番号)より 1 進める。
    /// 保存時(`merge_without`)、より古い世代番号を持つファイル側の記録は破棄される
    pub fn clear(&mut self, files: bool, folders: bool, disk: Clears) {
        let base = self.clears.max(disk);
        if files {
            self.files.clear();
            self.fresh_files.clear();
            self.favorites.files.clear();
            self.clears.files = base.files + 1;
        }
        if folders {
            self.folders.clear();
            self.fresh_folders.clear();
            self.favorites.folders.clear();
            self.clears.folders = base.folders + 1;
        }
    }
}

/// 履歴ファイルをパースする。パスが空の記録や構文エラー行は破棄する
pub fn parse(text: &str) -> History {
    let doc = Doc::parse(text);
    let mut history = History::default();
    let (mut window, mut outline) = (WindowParts::default(), OutlineParts::default());
    let mut dock = DockParts::default();
    let mut dock_sync: Option<bool> = None;
    let mut dock_types: Vec<(String, DockParts)> = Vec::new();
    let mut grep_settings = GrepSettings::default();
    let mut grep_seen = false;
    let mut exec_settings = ExecSettings::default();
    let mut exec_seen = false;
    let mut tag_settings = TagSettings::default();
    let mut tags_seen = false;
    let mut diff_settings = DiffSettings::default();
    let mut diff_seen = false;
    // お気に入り `(種別, パス)` と除外パス
    let mut favs: Vec<(String, String)> = Vec::new();
    let mut excludes: Vec<String> = Vec::new();
    for line in &doc.lines {
        match (&line.kind, &line.scope) {
            (LineKind::TableArray(name), _) => match name.as_str() {
                TABLE_FILE => history.files.push(FileRecord::default()),
                TABLE_FOLDER => history.folders.push(String::new()),
                TABLE_FAVORITE => favs.push((String::new(), String::new())),
                TABLE_EXCLUDE => excludes.push(String::new()),
                TABLE_OUTLINE_TYPE => dock_types.push((String::new(), DockParts::default())),
                _ => {}
            },
            (LineKind::Entry(entry), Scope::Array(name)) => {
                let Some(value) = &entry.value else { continue };
                match (name.as_str(), entry.key.as_str()) {
                    (TABLE_OUTLINE_TYPE, KEY_ID) => {
                        if let (Some(t), Value::Text(s)) = (dock_types.last_mut(), value) {
                            t.0.clone_from(s);
                        }
                    }
                    (TABLE_OUTLINE_TYPE, key) => {
                        if let Some(t) = dock_types.last_mut() {
                            t.1.set(key, value);
                        }
                    }
                    (TABLE_FAVORITE, KEY_KIND) => {
                        if let (Some(f), Value::Text(s)) = (favs.last_mut(), value) {
                            f.0.clone_from(s);
                        }
                    }
                    (TABLE_FAVORITE, KEY_PATH) => {
                        if let (Some(f), Value::Text(s)) = (favs.last_mut(), value) {
                            f.1.clone_from(s);
                        }
                    }
                    (TABLE_EXCLUDE, KEY_PATH) => {
                        if let (Some(e), Value::Text(s)) = (excludes.last_mut(), value) {
                            e.clone_from(s);
                        }
                    }
                    (TABLE_FILE, key) => {
                        if let Some(record) = history.files.last_mut() {
                            set_field(record, key, value);
                        }
                    }
                    (TABLE_FOLDER, KEY_PATH) => {
                        if let (Some(folder), Value::Text(s)) = (history.folders.last_mut(), value)
                        {
                            folder.clone_from(s);
                        }
                    }
                    _ => {}
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_CLEAR => {
                // 負数・非整数は 0 扱い(世代番号なしファイルと同じ)
                let n = match &entry.value {
                    Some(Value::Int(n)) => u64::try_from(*n).unwrap_or(0),
                    _ => 0,
                };
                match entry.key.as_str() {
                    KEY_CLEAR_FILES => history.clears.files = n,
                    KEY_CLEAR_FOLDERS => history.clears.folders = n,
                    _ => {}
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_SEARCH => {
                let Some(value) = &entry.value else { continue };
                // 文字列配列でなければ空
                let words = match value {
                    Value::List(list) => clean_words(list),
                    _ => Vec::new(),
                };
                match entry.key.as_str() {
                    KEY_FIND => history.find = words,
                    KEY_REPLACE => history.replace = words,
                    _ => {}
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_GREP => {
                let Some(value) = &entry.value else { continue };
                grep_seen |= set_grep(
                    &mut history.grep,
                    &mut grep_settings,
                    entry.key.as_str(),
                    value,
                );
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_EXEC => {
                let Some(value) = &entry.value else { continue };
                exec_seen |= set_exec(
                    &mut history.exec,
                    &mut exec_settings,
                    entry.key.as_str(),
                    value,
                );
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_TAGS => {
                let Some(value) = &entry.value else { continue };
                tags_seen |= set_tags(
                    &mut history.tags,
                    &mut tag_settings,
                    entry.key.as_str(),
                    value,
                );
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_DIFF => {
                if let Some(value) = &entry.value {
                    diff_seen |= set_diff(&mut diff_settings, entry.key.as_str(), value);
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_IMPORT_EXPORT => {
                // 文字列でなければ未記録扱い
                if entry.key == KEY_IMPORT_EXPORT_FOLDER
                    && let Some(Value::Text(folder)) = &entry.value
                {
                    history.import_folder = Some(folder.clone());
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_WINDOW => {
                if let Some(value) = &entry.value {
                    window.set(&entry.key, value);
                }
            }
            (LineKind::Entry(entry), Scope::Table(name)) if name == TABLE_OUTLINE => {
                if let Some(value) = &entry.value {
                    if entry.key == KEY_DOCK_SYNC {
                        if let Value::Bool(b) = value {
                            dock_sync = Some(*b);
                        }
                        dock.seen = true;
                    } else if !dock.set(&entry.key, value) {
                        outline.set(&entry.key, value);
                    }
                }
            }
            _ => {}
        }
    }
    history.files.retain(|r| !r.path.is_empty());
    history.folders.retain(|p| !p.is_empty());
    for (kind, path) in favs {
        let list = match kind.as_str() {
            KIND_FILE => &mut history.favorites.files,
            KIND_FOLDER => &mut history.favorites.folders,
            _ => continue,
        };
        if !path.is_empty()
            && !list.iter().any(|p| same_path(p, &path))
            && list.len() < FAVORITE_MAX
        {
            list.push(path);
        }
    }
    for path in excludes {
        if !path.is_empty()
            && !history.excludes.contains(&path)
            && history.excludes.len() < EXCLUDE_MAX
        {
            history.excludes.push(path);
        }
    }
    history.window = window.finish();
    history.window_pos = window.position();
    history.outline = outline.finish();
    // `id` の無い `[[outline_type]]` は破棄。重複 `id` は先頭を優先
    let mut types: Vec<(String, DockLayout)> = Vec::new();
    for (id, parts) in dock_types {
        if !id.is_empty() && !types.iter().any(|(i, _)| *i == id) {
            types.push((id, parts.finish()));
        }
    }
    history.dock = (dock.seen || !types.is_empty()).then(|| DockSettings {
        common: dock.finish(),
        sync: dock_sync.unwrap_or(true),
        types,
    });
    history.grep.settings = grep_seen.then_some(grep_settings);
    history.exec.settings = exec_seen.then_some(exec_settings);
    history.tags.settings = tags_seen.then_some(tag_settings);
    history.diff = diff_seen.then_some(diff_settings);
    history
}

/// `[tags]` の 1 行を処理する。選択値(`settings` 対象)なら true。
/// 型不一致時は既定値を維持(語配列でなければ空)
fn set_tags(tags: &mut TagsHistory, settings: &mut TagSettings, key: &str, value: &Value) -> bool {
    let flag = |v: &Value| matches!(v, Value::Bool(true));
    let text = |v: &Value| match v {
        Value::Text(s) => s.clone(),
        _ => String::new(),
    };
    match key {
        KEY_TAGS_KEYWORDS => {
            tags.keywords = match value {
                Value::List(list) => clean_words(list),
                _ => Vec::new(),
            };
        }
        KEY_TAGS_KEYWORD_CASE => settings.keyword_case = flag(value),
        KEY_TAGS_KEYWORD_ANYWHERE => settings.keyword_anywhere = flag(value),
        KEY_TAGS_MAKE_FOLDER => settings.make_folder = text(value),
        KEY_TAGS_MAKE_SUBFOLDERS => settings.make_subfolders = flag(value),
        KEY_TAGS_MAKE_OPTIONS => settings.make_options = text(value),
        _ => return false,
    }
    key != KEY_TAGS_KEYWORDS
}

/// `[exec]` の 1 行を処理する。選択値(`settings` 対象)なら true。
/// 型不一致時は既定値を維持(語配列でなければ空、文字コード名が非文字列なら既定名)
fn set_exec(exec: &mut ExecHistory, settings: &mut ExecSettings, key: &str, value: &Value) -> bool {
    let words = |v: &Value| match v {
        Value::List(list) => clean_words(list),
        _ => Vec::new(),
    };
    let flag = |v: &Value, default: bool| match v {
        Value::Bool(b) => *b,
        _ => default,
    };
    let name = |v: &Value| match v {
        Value::Text(s) if !s.is_empty() => s.clone(),
        _ => EXEC_ENCODING_DEFAULT.to_string(),
    };
    match key {
        KEY_EXEC_COMMANDS => exec.commands = words(value),
        KEY_EXEC_DIRS => exec.dirs = words(value),
        KEY_EXEC_CAPTURE => settings.capture = flag(value, true),
        KEY_EXEC_CAPTURE_ENCODING => settings.capture_encoding = name(value),
        KEY_EXEC_TO_EDITOR => settings.to_editor = flag(value, false),
        KEY_EXEC_STDIN => settings.stdin = flag(value, false),
        KEY_EXEC_STDIN_ENCODING => settings.stdin_encoding = name(value),
        KEY_EXEC_USE_DIR => settings.use_dir = flag(value, false),
        _ => return false,
    }
    !matches!(key, KEY_EXEC_COMMANDS | KEY_EXEC_DIRS)
}

/// `[diff]` の 1 行を処理する。既知のキーなら true。型不一致時は既定値を維持
fn set_diff(settings: &mut DiffSettings, key: &str, value: &Value) -> bool {
    let flag = |v: &Value, default: bool| match v {
        Value::Bool(b) => *b,
        _ => default,
    };
    match key {
        KEY_DIFF_IGNORE_CASE => settings.ignore_case = flag(value, false),
        KEY_DIFF_IGNORE_SPACE => settings.ignore_space = flag(value, false),
        KEY_DIFF_IGNORE_SPACE_CHANGE => settings.ignore_space_change = flag(value, false),
        KEY_DIFF_IGNORE_BLANK_LINES => settings.ignore_blank_lines = flag(value, false),
        KEY_DIFF_TAB_SPACE => settings.tab_space = flag(value, false),
        KEY_DIFF_EDIT_IS_OLD => settings.edit_is_old = flag(value, false),
        KEY_DIFF_NOTIFY_NONE => settings.notify_none = flag(value, false),
        KEY_DIFF_USE_FILE => settings.use_file = flag(value, false),
        KEY_DIFF_SIDE_BY_SIDE => settings.side_by_side = flag(value, true),
        KEY_DIFF_FILE => {
            settings.file = match value {
                Value::Text(s) => s.clone(),
                _ => String::new(),
            }
        }
        _ => return false,
    }
    true
}

/// `[grep]` の 1 行を処理する。選択値(`settings` 対象)なら true。
/// 型不一致・範囲外は既定値を維持(語配列でなければ空)
fn set_grep(grep: &mut GrepHistory, settings: &mut GrepSettings, key: &str, value: &Value) -> bool {
    let words = |v: &Value| match v {
        Value::List(list) => clean_words(list),
        _ => Vec::new(),
    };
    let flag = |v: &Value, default: bool| match v {
        Value::Bool(b) => *b,
        _ => default,
    };
    let choice = |v: &Value| match v {
        Value::Int(n) => u8::try_from(*n)
            .ok()
            .filter(|n| *n <= GREP_CHOICE_MAX)
            .unwrap_or(0),
        _ => 0,
    };
    match key {
        KEY_GREP_FOLDERS => grep.folders = words(value),
        KEY_GREP_FILES => grep.files = words(value),
        KEY_GREP_EXCLUDE_FILES => grep.exclude_files = words(value),
        KEY_GREP_EXCLUDE_FOLDERS => grep.exclude_folders = words(value),
        KEY_GREP_SUBFOLDERS => settings.subfolders = flag(value, true),
        KEY_GREP_DEFAULT_FOLDER => settings.default_folder = flag(value, false),
        KEY_GREP_EXCLUDE_REGEX => settings.exclude_regex = flag(value, false),
        KEY_GREP_OUTPUT => settings.output = choice(value),
        KEY_GREP_FORMAT => settings.format = choice(value),
        KEY_GREP_FIRST_ONLY => settings.first_only = flag(value, false),
        KEY_GREP_PER_FOLDER => settings.per_folder = flag(value, false),
        KEY_GREP_BASE_FOLDER => settings.base_folder = flag(value, false),
        KEY_GREP_BACKUP => settings.backup = flag(value, true),
        KEY_GREP_PASTE => settings.paste = flag(value, false),
        KEY_GREP_ENCODING => {
            settings.encoding = match value {
                Value::Text(s) => s.clone(),
                _ => String::new(),
            }
        }
        _ => return false,
    }
    !matches!(
        key,
        KEY_GREP_FOLDERS | KEY_GREP_FILES | KEY_GREP_EXCLUDE_FILES | KEY_GREP_EXCLUDE_FOLDERS
    )
}

/// パース途中の `[window]` 値(不足・範囲外時はテーブル全体を無効扱い)
#[derive(Default)]
struct WindowParts {
    width: Option<u32>,
    height: Option<u32>,
    maximized: bool,
    x: Option<i32>,
    y: Option<i32>,
}

impl WindowParts {
    fn set(&mut self, key: &str, value: &Value) {
        match (key, value) {
            (KEY_WIDTH, v) => self.width = to_u32(v),
            (KEY_HEIGHT, v) => self.height = to_u32(v),
            (KEY_MAXIMIZED, Value::Bool(b)) => self.maximized = *b,
            (KEY_X, v) => self.x = to_i32(v),
            (KEY_Y, v) => self.y = to_i32(v),
            _ => {}
        }
    }

    fn finish(&self) -> Option<WindowSize> {
        Some(WindowSize {
            width: self.width?,
            height: self.height?,
            maximized: self.maximized,
        })
        .filter(WindowSize::is_valid)
    }

    /// 位置(`x`・`y` が両方揃っている場合のみ)
    fn position(&self) -> Option<(i32, i32)> {
        Some((self.x?, self.y?))
    }
}

/// パース途中の `[outline]` 値
#[derive(Default)]
struct OutlineParts {
    x: Option<i32>,
    y: Option<i32>,
    width: Option<u32>,
    height: Option<u32>,
}

impl OutlineParts {
    fn set(&mut self, key: &str, value: &Value) {
        match key {
            KEY_X => self.x = to_i32(value),
            KEY_Y => self.y = to_i32(value),
            KEY_WIDTH => self.width = to_u32(value),
            KEY_HEIGHT => self.height = to_u32(value),
            _ => {}
        }
    }

    fn finish(&self) -> Option<OutlineRect> {
        Some(OutlineRect {
            x: self.x?,
            y: self.y?,
            width: self.width?,
            height: self.height?,
        })
        .filter(OutlineRect::is_valid)
    }
}

/// パース途中のドッキング配置(不足・範囲外キーは既定値にフォールバック)
#[derive(Default)]
struct DockParts {
    place: Option<reppuu_platform::DockPlace>,
    left: Option<u32>,
    right: Option<u32>,
    top: Option<u32>,
    bottom: Option<u32>,
    shown: Option<bool>,
    /// 配置関連キーを 1 つでも読み込んだか
    seen: bool,
}

impl DockParts {
    /// 配置関連キーであれば読み込んで true(値が不正でもキー名が一致すれば true)
    fn set(&mut self, key: &str, value: &Value) -> bool {
        let size = |v: &Value| to_u32(v).filter(|n| dock_size_valid(*n));
        match key {
            KEY_DOCK => {
                self.place = match value {
                    Value::Text(s) => place_from_name(s),
                    _ => None,
                }
            }
            KEY_DOCK_LEFT => self.left = size(value),
            KEY_DOCK_RIGHT => self.right = size(value),
            KEY_DOCK_TOP => self.top = size(value),
            KEY_DOCK_BOTTOM => self.bottom = size(value),
            KEY_DOCK_SHOWN => {
                self.shown = match value {
                    Value::Bool(b) => Some(*b),
                    _ => None,
                }
            }
            _ => return false,
        }
        self.seen = true;
        true
    }

    fn finish(&self) -> DockLayout {
        let d = DockLayout::default();
        DockLayout {
            place: self.place.unwrap_or(d.place),
            left: self.left.unwrap_or(d.left),
            right: self.right.unwrap_or(d.right),
            top: self.top.unwrap_or(d.top),
            bottom: self.bottom.unwrap_or(d.bottom),
            shown: self.shown.unwrap_or(d.shown),
        }
    }
}

/// ドッキング配置の各キーを出力する
fn push_layout(out: &mut String, l: &DockLayout) {
    let _ = write!(
        out,
        "{KEY_DOCK} = {}{EOL}",
        render_string(place_name(l.place))
    );
    let _ = write!(out, "{KEY_DOCK_LEFT} = {}{EOL}", l.left);
    let _ = write!(out, "{KEY_DOCK_RIGHT} = {}{EOL}", l.right);
    let _ = write!(out, "{KEY_DOCK_TOP} = {}{EOL}", l.top);
    let _ = write!(out, "{KEY_DOCK_BOTTOM} = {}{EOL}", l.bottom);
    let _ = write!(out, "{KEY_DOCK_SHOWN} = {}{EOL}", l.shown);
}

/// 整数値を `u32` に変換(非整数・範囲外は None)
fn to_u32(v: &Value) -> Option<u32> {
    match v {
        Value::Int(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

/// 整数値を `i32` に変換(非整数・範囲外は None)
fn to_i32(v: &Value) -> Option<i32> {
    match v {
        Value::Int(n) => i32::try_from(*n).ok(),
        _ => None,
    }
}

fn set_field(record: &mut FileRecord, key: &str, value: &Value) {
    let number = |v: &Value| match v {
        Value::Int(n) => u32::try_from(*n).ok(),
        _ => None,
    };
    match (key, value) {
        (KEY_PATH, Value::Text(s)) => record.path.clone_from(s),
        (KEY_ENCODING, Value::Text(s)) => record.encoding.clone_from(s),
        (KEY_BOM, Value::Bool(b)) => record.bom = *b,
        (KEY_LINE, v) => record.line = number(v).unwrap_or(0),
        (KEY_COL, v) => record.col = number(v).unwrap_or(0),
        (KEY_TOP, v) => record.top_line = number(v).unwrap_or(0),
        (KEY_BOOKMARKS, Value::Text(s)) => record.bookmarks = parse_bookmarks(s),
        // 型不一致ならブックマークなし
        (KEY_BOOKMARKS, _) => record.bookmarks = Vec::new(),
        _ => {}
    }
}

/// `"3,17,240"` 形式の文字列からブックマーク行番号をパースする。
/// 不正な要素を捨て、昇順ソート・重複排除して `BOOKMARKS_PER_FILE_MAX` 個に切り詰める
fn parse_bookmarks(s: &str) -> Vec<usize> {
    let mut lines: Vec<usize> = s
        .split(BOOKMARK_SEPARATOR)
        .filter_map(|part| part.trim().parse().ok())
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines.truncate(BOOKMARKS_PER_FILE_MAX);
    lines
}

/// ブックマーク行番号を履歴ファイル保存用文字列に変換する(先頭 `BOOKMARKS_PER_FILE_MAX` 個まで)
fn render_bookmarks(lines: &[usize]) -> String {
    lines
        .iter()
        .take(BOOKMARKS_PER_FILE_MAX)
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(BOOKMARK_SEPARATOR)
}

/// 履歴ファイル出力文字列を生成する(UTF-8・CRLF・BOM なし。先頭説明は現在の UI 言語)
pub fn to_text(history: &History) -> String {
    to_text_in(history, language())
}

/// 履歴ファイル出力文字列を生成する(説明言語を `lang` で指定)
pub(crate) fn to_text_in(history: &History, lang: Lang) -> String {
    let mut out = String::new();
    push_note(&mut out, lang, FILE_HEADER);
    for r in &history.files {
        let _ = write!(out, "{EOL}[[{TABLE_FILE}]]{EOL}");
        let _ = write!(out, "{KEY_PATH} = {}{EOL}", render_string(&r.path));
        let _ = write!(out, "{KEY_ENCODING} = {}{EOL}", render_string(&r.encoding));
        let _ = write!(out, "{KEY_BOM} = {}{EOL}", r.bom);
        let _ = write!(out, "{KEY_LINE} = {}{EOL}", r.line);
        let _ = write!(out, "{KEY_COL} = {}{EOL}", r.col);
        let _ = write!(out, "{KEY_TOP} = {}{EOL}", r.top_line);
        if !r.bookmarks.is_empty() {
            let _ = write!(
                out,
                "{KEY_BOOKMARKS} = {}{EOL}",
                render_string(&render_bookmarks(&r.bookmarks))
            );
        }
    }
    for p in &history.folders {
        let _ = write!(out, "{EOL}[[{TABLE_FOLDER}]]{EOL}");
        let _ = write!(out, "{KEY_PATH} = {}{EOL}", render_string(p));
    }
    for (kind, list) in [
        (KIND_FILE, &history.favorites.files),
        (KIND_FOLDER, &history.favorites.folders),
    ] {
        for p in list {
            let _ = write!(out, "{EOL}[[{TABLE_FAVORITE}]]{EOL}");
            let _ = write!(out, "{KEY_KIND} = {}{EOL}", render_string(kind));
            let _ = write!(out, "{KEY_PATH} = {}{EOL}", render_string(p));
        }
    }
    for p in &history.excludes {
        let _ = write!(out, "{EOL}[[{TABLE_EXCLUDE}]]{EOL}");
        let _ = write!(out, "{KEY_PATH} = {}{EOL}", render_string(p));
    }
    // 履歴クリア世代番号: 両方 0(未クリア)ならテーブルごと省略する
    if history.clears != Clears::default() {
        let _ = write!(out, "{EOL}[{TABLE_CLEAR}]{EOL}");
        let _ = write!(out, "{KEY_CLEAR_FILES} = {}{EOL}", history.clears.files);
        let _ = write!(out, "{KEY_CLEAR_FOLDERS} = {}{EOL}", history.clears.folders);
    }
    // 検索履歴: 語が 0 件ならテーブルごと省略する
    if !history.find.is_empty() || !history.replace.is_empty() {
        let _ = write!(out, "{EOL}[{TABLE_SEARCH}]{EOL}");
        for (key, words) in [(KEY_FIND, &history.find), (KEY_REPLACE, &history.replace)] {
            if !words.is_empty() {
                let _ = write!(out, "{key} = {}{EOL}", Value::List(words.clone()).render());
            }
        }
    }
    // Grep 履歴・選択状態: 空ならテーブルごと省略する
    if !history.grep.is_empty() {
        let _ = write!(out, "{EOL}[{TABLE_GREP}]{EOL}");
        let g = &history.grep;
        for (key, words) in [
            (KEY_GREP_FOLDERS, &g.folders),
            (KEY_GREP_FILES, &g.files),
            (KEY_GREP_EXCLUDE_FILES, &g.exclude_files),
            (KEY_GREP_EXCLUDE_FOLDERS, &g.exclude_folders),
        ] {
            if !words.is_empty() {
                let _ = write!(out, "{key} = {}{EOL}", Value::List(words.clone()).render());
            }
        }
        if let Some(s) = &g.settings {
            for (key, on) in [
                (KEY_GREP_SUBFOLDERS, s.subfolders),
                (KEY_GREP_DEFAULT_FOLDER, s.default_folder),
                (KEY_GREP_EXCLUDE_REGEX, s.exclude_regex),
                (KEY_GREP_FIRST_ONLY, s.first_only),
                (KEY_GREP_PER_FOLDER, s.per_folder),
                (KEY_GREP_BASE_FOLDER, s.base_folder),
                (KEY_GREP_BACKUP, s.backup),
                (KEY_GREP_PASTE, s.paste),
            ] {
                let _ = write!(out, "{key} = {on}{EOL}");
            }
            let _ = write!(out, "{KEY_GREP_OUTPUT} = {}{EOL}", s.output);
            let _ = write!(out, "{KEY_GREP_FORMAT} = {}{EOL}", s.format);
            let _ = write!(
                out,
                "{KEY_GREP_ENCODING} = {}{EOL}",
                render_string(&s.encoding)
            );
        }
    }
    // 外部コマンド履歴・選択状態: 空ならテーブルごと省略する
    if !history.exec.is_empty() {
        let _ = write!(out, "{EOL}[{TABLE_EXEC}]{EOL}");
        let e = &history.exec;
        for (key, words) in [(KEY_EXEC_COMMANDS, &e.commands), (KEY_EXEC_DIRS, &e.dirs)] {
            if !words.is_empty() {
                let _ = write!(out, "{key} = {}{EOL}", Value::List(words.clone()).render());
            }
        }
        if let Some(s) = &e.settings {
            for (key, on) in [
                (KEY_EXEC_CAPTURE, s.capture),
                (KEY_EXEC_TO_EDITOR, s.to_editor),
                (KEY_EXEC_STDIN, s.stdin),
                (KEY_EXEC_USE_DIR, s.use_dir),
            ] {
                let _ = write!(out, "{key} = {on}{EOL}");
            }
            for (key, name) in [
                (KEY_EXEC_CAPTURE_ENCODING, &s.capture_encoding),
                (KEY_EXEC_STDIN_ENCODING, &s.stdin_encoding),
            ] {
                let _ = write!(out, "{key} = {}{EOL}", render_string(name));
            }
        }
    }
    // タグキーワード履歴・選択状態: 空ならテーブルごと省略する
    if !history.tags.is_empty() {
        let _ = write!(out, "{EOL}[{TABLE_TAGS}]{EOL}");
        let t = &history.tags;
        if !t.keywords.is_empty() {
            let _ = write!(
                out,
                "{KEY_TAGS_KEYWORDS} = {}{EOL}",
                Value::List(t.keywords.clone()).render()
            );
        }
        if let Some(s) = &t.settings {
            for (key, on) in [
                (KEY_TAGS_KEYWORD_CASE, s.keyword_case),
                (KEY_TAGS_KEYWORD_ANYWHERE, s.keyword_anywhere),
                (KEY_TAGS_MAKE_SUBFOLDERS, s.make_subfolders),
            ] {
                let _ = write!(out, "{key} = {on}{EOL}");
            }
            for (key, text) in [
                (KEY_TAGS_MAKE_FOLDER, &s.make_folder),
                (KEY_TAGS_MAKE_OPTIONS, &s.make_options),
            ] {
                let _ = write!(out, "{key} = {}{EOL}", render_string(text));
            }
        }
    }
    // ファイル比較の選択状態: 未記録ならテーブルごと省略する
    if let Some(d) = &history.diff {
        let _ = write!(out, "{EOL}[{TABLE_DIFF}]{EOL}");
        for (key, on) in [
            (KEY_DIFF_IGNORE_CASE, d.ignore_case),
            (KEY_DIFF_IGNORE_SPACE, d.ignore_space),
            (KEY_DIFF_IGNORE_SPACE_CHANGE, d.ignore_space_change),
            (KEY_DIFF_IGNORE_BLANK_LINES, d.ignore_blank_lines),
            (KEY_DIFF_TAB_SPACE, d.tab_space),
            (KEY_DIFF_EDIT_IS_OLD, d.edit_is_old),
            (KEY_DIFF_NOTIFY_NONE, d.notify_none),
            (KEY_DIFF_USE_FILE, d.use_file),
            (KEY_DIFF_SIDE_BY_SIDE, d.side_by_side),
        ] {
            let _ = write!(out, "{key} = {on}{EOL}");
        }
        let _ = write!(out, "{KEY_DIFF_FILE} = {}{EOL}", render_string(&d.file));
    }
    // インポート・エクスポートで前回使用したフォルダー: 未記録ならテーブルごと省略する
    if let Some(folder) = &history.import_folder {
        let _ = write!(out, "{EOL}[{TABLE_IMPORT_EXPORT}]{EOL}");
        let _ = write!(
            out,
            "{KEY_IMPORT_EXPORT_FOLDER} = {}{EOL}",
            render_string(folder)
        );
    }
    // ウィンドウサイズ・アウトラインウィンドウ: 未記録ならテーブルごと省略する
    let size = history.window.filter(WindowSize::is_valid);
    if size.is_some() || history.window_pos.is_some() {
        let _ = write!(out, "{EOL}[{TABLE_WINDOW}]{EOL}");
    }
    if let Some(w) = size {
        let _ = write!(out, "{KEY_WIDTH} = {}{EOL}", w.width);
        let _ = write!(out, "{KEY_HEIGHT} = {}{EOL}", w.height);
        let _ = write!(out, "{KEY_MAXIMIZED} = {}{EOL}", w.maximized);
    }
    if let Some((x, y)) = history.window_pos {
        let _ = write!(out, "{KEY_X} = {x}{EOL}");
        let _ = write!(out, "{KEY_Y} = {y}{EOL}");
    }
    let outline = history.outline.filter(OutlineRect::is_valid);
    if outline.is_some() || history.dock.is_some() {
        let _ = write!(out, "{EOL}[{TABLE_OUTLINE}]{EOL}");
    }
    if let Some(o) = outline {
        let _ = write!(out, "{KEY_X} = {}{EOL}", o.x);
        let _ = write!(out, "{KEY_Y} = {}{EOL}", o.y);
        let _ = write!(out, "{KEY_WIDTH} = {}{EOL}", o.width);
        let _ = write!(out, "{KEY_HEIGHT} = {}{EOL}", o.height);
    }
    if let Some(d) = &history.dock {
        push_layout(&mut out, &d.common);
        let _ = write!(out, "{KEY_DOCK_SYNC} = {}{EOL}", d.sync);
        for (id, layout) in d.types.iter().filter(|(id, _)| !id.is_empty()) {
            let _ = write!(out, "{EOL}[[{TABLE_OUTLINE_TYPE}]]{EOL}");
            let _ = write!(out, "{KEY_ID} = {}{EOL}", render_string(id));
            push_layout(&mut out, layout);
        }
    }
    out
}

/// 再読み込みした既存履歴 `current` に対し、自プロセスの記録 `mine` を優先してマージする。
/// 重複パスは先行側を残し、上限件数で切り詰める
pub fn merge(mine: &History, current: &History, max_files: usize, max_folders: usize) -> History {
    merge_without(mine, current, &[], &[], max_files, max_folders)
}

/// `merge` に除外パス(存在しなかったファイル・フォルダー)を指定できる版。
/// 除外パスを双方の記録から除去した後で上限件数に切り詰める
pub fn merge_without(
    mine: &History,
    current: &History,
    remove_files: &[String],
    remove_folders: &[String],
    max_files: usize,
    max_folders: usize,
) -> History {
    merge_edited(
        mine,
        current,
        &[],
        remove_files,
        remove_folders,
        max_files,
        max_folders,
    )
}

/// `merge_without` に管理ダイアログの操作リスト `edits` を適用できる版。
/// マージ前に双方へ適用する(削除項目・解除フラグ・編集済み除外が再読み込み側から復活しないようにするため)
pub fn merge_edited(
    mine: &History,
    current: &History,
    edits: &[HistoryEdit],
    remove_files: &[String],
    remove_folders: &[String],
    max_files: usize,
    max_folders: usize,
) -> History {
    let edited;
    let (mine, current) = if edits.is_empty() {
        (mine, current)
    } else {
        let (mut m, mut c) = (mine.clone(), current.clone());
        m.apply_edits(edits);
        c.apply_edits(edits);
        edited = (m, c);
        (&edited.0, &edited.1)
    };
    // 他プロセスがクリアしていれば、自記録は前回保存後の追加分だけを残す。
    // 自プロセスがクリアして世代が進んでいれば、ファイル側の古い世代の記録を破棄する
    let mine = &mine.settled(current.clears);
    let mut out = History {
        clears: mine.clears,
        ..History::default()
    };
    let no_files = Vec::new();
    let no_folders = Vec::new();
    let current_files = if current.clears.files < mine.clears.files {
        &no_files
    } else {
        &current.files
    };
    let current_folders = if current.clears.folders < mine.clears.folders {
        &no_folders
    } else {
        &current.folders
    };
    for record in mine.files.iter().chain(current_files) {
        if remove_files.iter().any(|p| same_path(p, &record.path)) {
            continue;
        }
        if !out.files.iter().any(|r| same_path(&r.path, &record.path)) {
            out.files.push(record.clone());
        }
    }
    for path in mine.folders.iter().chain(current_folders) {
        if remove_folders.iter().any(|p| same_path(p, path)) {
            continue;
        }
        if !out.folders.iter().any(|p| same_path(p, path)) {
            out.folders.push(path.clone());
        }
    }
    // お気に入り・除外: 自追加分とファイル側をマージする(自側が空になるのは保存成功後)。
    // ファイル側の世代番号が古い対象(自プロセスでクリア済み)についてはファイル側のお気に入りを破棄する
    let cur_fav_files: &[String] = if current.clears.files < mine.clears.files {
        &[]
    } else {
        &current.favorites.files
    };
    let cur_fav_folders: &[String] = if current.clears.folders < mine.clears.folders {
        &[]
    } else {
        &current.favorites.folders
    };
    out.favorites.files = merge_paths(&mine.favorites.files, cur_fav_files, remove_files);
    out.favorites.folders = merge_paths(&mine.favorites.folders, cur_fav_folders, remove_folders);
    out.excludes = merge_exact(&mine.excludes, &current.excludes);
    // お気に入りは上限カウント対象外。記録本体が無いお気に入りはパスのみの記録を補う
    let (fav_files, fav_folders) = (&out.favorites.files, &out.favorites.folders);
    truncate_keeping(&mut out.files, limit(max_files), |r| {
        fav_files.iter().any(|f| same_path(f, &r.path))
    });
    truncate_keeping(&mut out.folders, limit(max_folders), |p| {
        fav_folders.iter().any(|f| same_path(f, p))
    });
    for path in fav_files {
        if !out.files.iter().any(|r| same_path(&r.path, path)) {
            out.files.push(FileRecord {
                path: path.clone(),
                ..FileRecord::default()
            });
        }
    }
    for path in fav_folders {
        if !out.folders.iter().any(|p| same_path(p, path)) {
            out.folders.push(path.clone());
        }
    }
    out.find = merge_words(&mine.find, &current.find);
    out.replace = merge_words(&mine.replace, &current.replace);
    out.grep = GrepHistory {
        folders: merge_words(&mine.grep.folders, &current.grep.folders),
        files: merge_words(&mine.grep.files, &current.grep.files),
        exclude_files: merge_words(&mine.grep.exclude_files, &current.grep.exclude_files),
        exclude_folders: merge_words(&mine.grep.exclude_folders, &current.grep.exclude_folders),
        settings: mine
            .grep
            .settings
            .clone()
            .or_else(|| current.grep.settings.clone()),
    };
    out.exec = ExecHistory {
        commands: merge_words(&mine.exec.commands, &current.exec.commands),
        dirs: merge_words(&mine.exec.dirs, &current.exec.dirs),
        settings: mine
            .exec
            .settings
            .clone()
            .or_else(|| current.exec.settings.clone()),
    };
    out.tags = TagsHistory {
        keywords: merge_words(&mine.tags.keywords, &current.tags.keywords),
        settings: mine
            .tags
            .settings
            .clone()
            .or_else(|| current.tags.settings.clone()),
    };
    // 自プロセスで変更した値があればそれを採用し、無ければファイル側の値を維持する(他プロセスの値を消さない)
    out.diff = mine.diff.clone().or_else(|| current.diff.clone());
    out.import_folder = mine
        .import_folder
        .clone()
        .or_else(|| current.import_folder.clone());
    out.window = mine.window.or(current.window);
    out.window_pos = mine.window_pos.or(current.window_pos);
    out.outline = mine.outline.or(current.outline);
    out.dock = mine.dock.clone().or_else(|| current.dock.clone());
    out
}

#[cfg(test)]
#[path = "../../../test/config/unit/history/tests.rs"]
mod tests;
