//! 設定・履歴ファイルの読み書き。書き込みは本文の保存と同じ安全な保存手順を用いる:
//! リンクを実体に解決 → 読み取り専用なら書き込まない → 同一フォルダー内の一時ファイルへ出力 →
//! ディスクへフラッシュ → 置き換え(`FileStore::replace`)。OS 依存処理は `FileStore` を経由する。

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;

use reppuu_platform::FileStore;

use crate::history::{self, History};
use crate::lang::{Id, Lang, language, tr};
use crate::location::Location;
use crate::settings::{self, Loaded, Problem, ProblemKind};
use crate::toml::{Doc, EOL, LineKind, Scope, Value, render_string};
use crate::types::{self, TypesLoaded};

/// UTF-8 としてデコードする(不正なバイト列は置換文字に変換する。先頭 BOM は `Doc::parse` が除去する)
pub(crate) fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// ファイルを文字列として読み込む。存在しなければ None
pub fn read_text(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(decode(&bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 安全な保存手順で `bytes` を `path` へ書き込む。親フォルダーが無ければ作成する
pub fn write_atomic(store: &dyn FileStore, path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let other = |e: reppuu_platform::PlatformError| io::Error::other(e.to_string());
    let target = store.resolve_link(path).map_err(other)?;
    let info = store.file_info(&target).map_err(other)?;
    if info.is_some_and(|i| i.read_only) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            tr(Id::ErrWriteReadOnly),
        ));
    }
    let (mut file, temp) = store.create_temp(&target).map_err(other)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    if let Err(e) = store.replace(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(other(e));
    }
    Ok(())
}

/// 配置先の設定ファイルを読み込む。ファイルが無ければ既定値(問題なし)。
/// 読み込みに失敗した場合も既定値を返し、`ReadFailed` を記録する
pub fn load_settings(location: &Location) -> Loaded {
    match read_text(&location.settings_path()) {
        Ok(Some(text)) => settings::parse(&text),
        Ok(None) => Loaded::default(),
        Err(e) => Loaded {
            problems: vec![Problem {
                line: 0,
                kind: ProblemKind::ReadFailed,
                detail: e.to_string(),
            }],
            ..Loaded::default()
        },
    }
}

/// 設定ファイルへ `text` を安全に書き込む
pub fn save_settings_text(
    store: &dyn FileStore,
    location: &Location,
    text: &str,
) -> io::Result<()> {
    write_atomic(store, &location.settings_path(), text.as_bytes())
}

/// 配置先のタイプ別設定ファイルを読み込む。ファイルが無ければ組み込み定義のみ(問題なし)。
/// 読み込みに失敗した場合も組み込み定義のみを返し、`ReadFailed` を記録する
pub fn load_types(location: &Location) -> TypesLoaded {
    match read_text(&location.types_path()) {
        Ok(Some(text)) => types::parse_types(&text),
        Ok(None) => TypesLoaded::default(),
        Err(e) => TypesLoaded {
            problems: vec![Problem {
                line: 0,
                kind: ProblemKind::ReadFailed,
                detail: e.to_string(),
            }],
            ..TypesLoaded::default()
        },
    }
}

/// タイプ別設定ファイルへ `text` を安全に書き込む
pub fn save_types_text(store: &dyn FileStore, location: &Location, text: &str) -> io::Result<()> {
    write_atomic(store, &location.types_path(), text.as_bytes())
}

/// キー割り当てファイルのエントリ(キー名と値の文字列)。ファイル内の出現順
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyFileEntries {
    /// `[text]` テーブルの行
    pub text: Vec<(String, String)>,
    /// `[table]` テーブルの行
    pub table: Vec<(String, String)>,
    /// `[text]` または `[table]` の見出しが存在したか(中身が空でも見出しがあれば true)
    pub sections: bool,
}

/// キー割り当てファイルの本文用テーブル名
const KEY_TABLE_TEXT: &str = "text";
/// キー割り当てファイルの表形式表示用テーブル名
const KEY_TABLE_TABLE: &str = "table";

/// キー割り当てファイルをパースする。`[text]`・`[table]` テーブル内の値が文字列の行のみを出現順に抽出する。
/// テーブル前の行、他テーブル、テーブル配列、非文字列の値、構文エラー行は無視する
pub fn parse_key_file(text: &str) -> KeyFileEntries {
    let mut out = KeyFileEntries::default();
    for line in &Doc::parse(text).lines {
        let entry = match &line.kind {
            LineKind::Table(name) if name == KEY_TABLE_TEXT || name == KEY_TABLE_TABLE => {
                out.sections = true;
                continue;
            }
            LineKind::Entry(entry) => entry,
            _ => continue,
        };
        let Some(Value::Text(value)) = &entry.value else {
            continue;
        };
        let Scope::Table(table) = &line.scope else {
            continue;
        };
        let target = match table.as_str() {
            KEY_TABLE_TEXT => &mut out.text,
            KEY_TABLE_TABLE => &mut out.table,
            _ => continue,
        };
        target.push((entry.key.clone(), value.clone()));
    }
    out
}

/// キー割り当てファイルの出力文字列を生成する(説明言語は現在の UI 言語)。形式は `key_file_text_in` 参照
pub fn key_file_text(entries: &KeyFileEntries) -> String {
    key_file_text_in(language(), entries)
}

/// キー割り当てファイルの出力文字列を生成する。先頭に説明 1 行、空行、`[text]` と各行、空行、`[table]` と各行。
/// 行が空でも両セクションの見出しは出力する。キー・値とも引用符で囲む
pub fn key_file_text_in(lang: Lang, entries: &KeyFileEntries) -> String {
    let mut out = String::new();
    settings::push_note(&mut out, lang, Id::NoteKeysHeader);
    for (table, rows) in [
        (KEY_TABLE_TEXT, &entries.text),
        (KEY_TABLE_TABLE, &entries.table),
    ] {
        out.push_str(EOL);
        let _ = write!(out, "[{table}]{EOL}");
        for (key, value) in rows {
            let _ = write!(
                out,
                "{} = {}{EOL}",
                render_string(key),
                render_string(value)
            );
        }
    }
    out
}

/// キー割り当てファイルへ `text` を安全に書き込む
pub fn save_keys_text(store: &dyn FileStore, location: &Location, text: &str) -> io::Result<()> {
    write_atomic(store, &location.keys_path(), text.as_bytes())
}

/// 配置先のキー割り当てファイルを読み込む。存在しない・読めない場合は空
pub fn load_keys(location: &Location) -> KeyFileEntries {
    match read_text(&location.keys_path()) {
        Ok(Some(text)) => parse_key_file(&text),
        _ => KeyFileEntries::default(),
    }
}

/// カスタムメニューファイルのテーブル名(右クリック・表の右クリック・タブ・メニュー 1〜23。出力順)
pub const MENU_TABLE_NAMES: [&str; 26] = [
    "context",
    "table_context",
    "tab",
    "menu1",
    "menu2",
    "menu3",
    "menu4",
    "menu5",
    "menu6",
    "menu7",
    "menu8",
    "menu9",
    "menu10",
    "menu11",
    "menu12",
    "menu13",
    "menu14",
    "menu15",
    "menu16",
    "menu17",
    "menu18",
    "menu19",
    "menu20",
    "menu21",
    "menu22",
    "menu23",
];

/// カスタムメニューファイルにおける 1 テーブル内の項目キー
const MENU_KEY_NAME: &str = "name";
const MENU_KEY_SUBMENU: &str = "submenu";
const MENU_KEY_ITEMS: &str = "items";

/// カスタムメニューファイルの 1 テーブル分。未指定の項目は None
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuFileTable {
    /// テーブル名(`MENU_TABLE_NAMES` のいずれか)
    pub table: String,
    pub name: Option<String>,
    pub submenu: Option<bool>,
    /// 項目指定文字列の配列(`"識別名"`・`"識別名|X"`・`"識別名|"`・`"-"`)
    pub items: Option<Vec<String>>,
}

/// カスタムメニューファイルのパース結果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuFileEntries {
    /// テーブル一覧(出現順。同名テーブルが重複した場合は後続の行で上書きし 1 つにまとめる)
    pub tables: Vec<MenuFileTable>,
    /// 既知のテーブル見出しが存在したか(中身が空でも見出しがあれば true)
    pub sections: bool,
}

/// カスタムメニューファイルをパースする。既知のテーブル(`MENU_TABLE_NAMES`)内の、
/// 型が一致する `name`・`submenu`・`items` のみ抽出する。
/// 未知のテーブル、テーブル前の行、テーブル配列、型不一致の値、構文エラー行は無視する
pub fn parse_menu_file(text: &str) -> MenuFileEntries {
    let mut out = MenuFileEntries::default();
    let known = |name: &str| MENU_TABLE_NAMES.contains(&name);
    for line in &Doc::parse(text).lines {
        match &line.kind {
            LineKind::Table(name) if known(name) => {
                out.sections = true;
                if !out.tables.iter().any(|t| &t.table == name) {
                    out.tables.push(MenuFileTable {
                        table: name.clone(),
                        ..MenuFileTable::default()
                    });
                }
            }
            LineKind::Entry(entry) => {
                let Scope::Table(name) = &line.scope else {
                    continue;
                };
                let Some(table) = out.tables.iter_mut().find(|t| &t.table == name) else {
                    continue;
                };
                match (entry.key.as_str(), &entry.value) {
                    (MENU_KEY_NAME, Some(Value::Text(v))) => table.name = Some(v.clone()),
                    (MENU_KEY_SUBMENU, Some(Value::Bool(v))) => table.submenu = Some(*v),
                    (MENU_KEY_ITEMS, Some(Value::List(v))) => table.items = Some(v.clone()),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

/// 配置先のカスタムメニューファイルを読み込む。存在しない・読めない場合は空
pub fn load_menus(location: &Location) -> MenuFileEntries {
    match read_text(&location.menus_path()) {
        Ok(Some(text)) => parse_menu_file(&text),
        _ => MenuFileEntries::default(),
    }
}

/// カスタムメニューファイルの出力文字列を生成する(説明言語は現在の UI 言語)。形式は `menu_file_text_in` 参照
pub fn menu_file_text(entries: &MenuFileEntries) -> String {
    menu_file_text_in(language(), entries)
}

/// カスタムメニューファイルの出力文字列を生成する。先頭に説明 1 行、続けてテーブルごとに空行・`[テーブル名]`・
/// 指定済み項目(`name`・`submenu`・`items`。`items` は 1 行配列)。テーブルが 0 件なら説明行のみ
pub fn menu_file_text_in(lang: Lang, entries: &MenuFileEntries) -> String {
    let mut out = String::new();
    settings::push_note(&mut out, lang, Id::NoteMenusHeader);
    for table in &entries.tables {
        out.push_str(EOL);
        let _ = write!(out, "[{}]{EOL}", table.table);
        if let Some(name) = &table.name {
            let _ = write!(out, "{MENU_KEY_NAME} = {}{EOL}", render_string(name));
        }
        if let Some(submenu) = table.submenu {
            let _ = write!(out, "{MENU_KEY_SUBMENU} = {submenu}{EOL}");
        }
        if let Some(items) = &table.items {
            let list: Vec<String> = items.iter().map(|s| render_string(s)).collect();
            let _ = write!(out, "{MENU_KEY_ITEMS} = [{}]{EOL}", list.join(", "));
        }
    }
    out
}

/// カスタムメニューファイルへ `text` を安全に書き込む
pub fn save_menus_text(store: &dyn FileStore, location: &Location, text: &str) -> io::Result<()> {
    write_atomic(store, &location.menus_path(), text.as_bytes())
}

/// メインメニューファイルのテーブル名
const MAIN_MENU_TABLE: &str = "menu";

/// メインメニューファイルをパースし、`[menu]` テーブル内の文字列配列 `items` のみ返す。無ければ None
pub fn parse_main_menu_file(text: &str) -> Option<Vec<String>> {
    parse_items_file(text, MAIN_MENU_TABLE)
}

/// メインメニューファイルに `[menu]` テーブルの見出しがあるか
pub fn has_main_menu_table(text: &str) -> bool {
    Doc::parse(text)
        .lines
        .iter()
        .any(|line| matches!(&line.kind, LineKind::Table(name) if name == MAIN_MENU_TABLE))
}

/// テーブル `name` 内の文字列配列 `items` のみ返す。無ければ None
fn parse_items_file(text: &str, name: &str) -> Option<Vec<String>> {
    parse_list_file(text, name, MENU_KEY_ITEMS)
}

/// テーブル `table` 内の文字列配列キー `key` を返す。テーブル・キーが無い、または配列でない場合は None
pub fn parse_list_file(text: &str, table: &str, key: &str) -> Option<Vec<String>> {
    let mut items = None;
    for line in &Doc::parse(text).lines {
        let LineKind::Entry(entry) = &line.kind else {
            continue;
        };
        let Scope::Table(name) = &line.scope else {
            continue;
        };
        if name == table
            && entry.key == key
            && let Some(Value::List(list)) = &entry.value
        {
            items = Some(list.clone());
        }
    }
    items
}

/// テーブル `table` に文字列配列キー `key` を 1 つ持つファイル内容を返す(1 行に 1 要素)
pub fn list_file_text(table: &str, key: &str, items: &[String]) -> String {
    let mut out = format!("[{table}]{EOL}");
    push_list(&mut out, key, items);
    out
}

/// 文字列配列を 1 行 1 要素で追記する
fn push_list(out: &mut String, key: &str, items: &[String]) {
    let _ = write!(out, "{key} = [{EOL}");
    for item in items {
        let _ = write!(out, "  {},{EOL}", render_string(item));
    }
    let _ = write!(out, "]{EOL}");
}

/// 配置先のメインメニューファイルを読み込む。存在しない・読めない・`items` が無い場合は None
pub fn load_main_menu(location: &Location) -> Option<Vec<String>> {
    match read_text(&location.main_menu_path()) {
        Ok(Some(text)) => parse_main_menu_file(&text),
        _ => None,
    }
}

/// メインメニューファイルの出力文字列を生成する(説明言語は現在の UI 言語)。形式は `main_menu_file_text_in` 参照
pub fn main_menu_file_text(items: Option<&[String]>) -> String {
    main_menu_file_text_in(language(), items)
}

/// メインメニューファイルの出力文字列を生成する。先頭に説明 1 行、`[menu]`、`items`(1 行 1 要素)。
/// `items` が None ならテーブル見出しまで
pub fn main_menu_file_text_in(lang: Lang, items: Option<&[String]>) -> String {
    let mut out = String::new();
    settings::push_note(&mut out, lang, Id::NoteMainMenuHeader);
    let _ = write!(out, "[{MAIN_MENU_TABLE}]{EOL}");
    if let Some(items) = items {
        push_list(&mut out, MENU_KEY_ITEMS, items);
    }
    out
}

/// メインメニューファイルへ `text` を安全に書き込む
pub fn save_main_menu_text(
    store: &dyn FileStore,
    location: &Location,
    text: &str,
) -> io::Result<()> {
    write_atomic(store, &location.main_menu_path(), text.as_bytes())
}

/// ツールバーファイルのテーブル名
const TOOLBAR_TABLE: &str = "toolbar";

/// ツールバーファイルをパースし、`[toolbar]` テーブル内の文字列配列 `items` のみ返す。無ければ None
pub fn parse_toolbar_file(text: &str) -> Option<Vec<String>> {
    parse_items_file(text, TOOLBAR_TABLE)
}

/// 配置先のツールバーファイルを読み込む。存在しない・読めない・`items` が無い場合は None
pub fn load_toolbar(location: &Location) -> Option<Vec<String>> {
    match read_text(&location.toolbar_path()) {
        Ok(Some(text)) => parse_toolbar_file(&text),
        _ => None,
    }
}

/// ツールバーファイルの出力文字列を生成する(説明言語は現在の UI 言語)。形式は `toolbar_file_text_in` 参照
pub fn toolbar_file_text(items: Option<&[String]>) -> String {
    toolbar_file_text_in(language(), items)
}

/// ツールバーファイルの出力文字列を生成する。先頭に説明 1 行、`[toolbar]`、`items`(1 行配列)。
/// `items` が None ならテーブル見出しまで
pub fn toolbar_file_text_in(lang: Lang, items: Option<&[String]>) -> String {
    let mut out = String::new();
    settings::push_note(&mut out, lang, Id::NoteToolbarHeader);
    let _ = write!(out, "[{TOOLBAR_TABLE}]{EOL}");
    if let Some(items) = items {
        let list: Vec<String> = items.iter().map(|item| render_string(item)).collect();
        let _ = write!(out, "{MENU_KEY_ITEMS} = [{}]{EOL}", list.join(", "));
    }
    out
}

/// ツールバーファイルへ `text` を安全に書き込む
pub fn save_toolbar_text(store: &dyn FileStore, location: &Location, text: &str) -> io::Result<()> {
    write_atomic(store, &location.toolbar_path(), text.as_bytes())
}

/// 履歴ファイルを読み込む。存在しない・読めない場合は空
pub fn load_history(location: &Location) -> History {
    match read_text(&location.history_path()) {
        Ok(Some(text)) => history::parse(&text),
        _ => History::default(),
    }
}

/// 履歴ファイルを読み込む。ファイルが無ければ空。**存在するのに読めない場合**(他プロセスによるロック等)は Err
fn try_load_history(location: &Location) -> io::Result<History> {
    Ok(read_text(&location.history_path())?
        .map(|text| history::parse(&text))
        .unwrap_or_default())
}

/// 履歴を保存する。書き込み前に既存ファイルを再読み込みし、`mine`(このプロセスの記録)を優先して
/// 重複を除き、上限件数で切り詰めてから書く(同時起動中の他プロセスの記録を消さないため)。保存後の履歴を返す。
/// 書き込み失敗、または既存ファイルの再読み込み失敗時は書き込まず Err を返す
/// (呼び出し側は通知せず続行し、次の機会に再試行する)
pub fn save_history(
    store: &dyn FileStore,
    location: &Location,
    mine: &History,
    max_files: usize,
    max_folders: usize,
) -> io::Result<History> {
    save_history_without(store, location, mine, &[], &[], max_files, max_folders)
}

/// `save_history` に除外パス(存在しなかったファイル・フォルダー)を指定できる版。
/// 再読み込みした記録側からも除去してから保存する
pub fn save_history_without(
    store: &dyn FileStore,
    location: &Location,
    mine: &History,
    remove_files: &[String],
    remove_folders: &[String],
    max_files: usize,
    max_folders: usize,
) -> io::Result<History> {
    save_history_edited(
        store,
        location,
        mine,
        &[],
        remove_files,
        remove_folders,
        max_files,
        max_folders,
    )
}

/// `save_history_without` に管理ダイアログの操作リストを渡せる版。
/// 操作は再読み込みした記録と自プロセスの記録の両方に適用してからマージして保存する
#[allow(clippy::too_many_arguments)]
pub fn save_history_edited(
    store: &dyn FileStore,
    location: &Location,
    mine: &History,
    edits: &[crate::history_edit::HistoryEdit],
    remove_files: &[String],
    remove_folders: &[String],
    max_files: usize,
    max_folders: usize,
) -> io::Result<History> {
    // 既存履歴ファイルが読めない場合は書かない(空扱いして他プロセスの記録を上書き消去するのを防ぐ)
    let current = try_load_history(location)?;
    let merged = history::merge_edited(
        mine,
        &current,
        edits,
        remove_files,
        remove_folders,
        max_files,
        max_folders,
    );
    write_atomic(
        store,
        &location.history_path(),
        history::to_text(&merged).as_bytes(),
    )?;
    Ok(merged)
}

/// 2 つのパスが同一ファイルを指すか(存在すれば正規化パスで、無ければパス文字列で比較する)
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => history::same_path(&a.to_string_lossy(), &b.to_string_lossy()),
    }
}

#[cfg(test)]
#[path = "../../../test/config/unit/files/tests.rs"]
mod tests;
