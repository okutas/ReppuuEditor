//! プロファイル(名前付きの設定セット)一覧ファイル(`profiles.toml`)とプロファイル名の規則。
//!
//! 一覧ファイルはベースフォルダー(プロファイル選択前の設定フォルダー)に置く。形式は設定ファイルと同じ TOML で、
//! `[profiles]` の `names`(登録名配列)と `default`(起動時の既定名。空なら未指定)を持つ。
//! 更新時は変更されたキーの行のみ書き換える。文字列を扱う純粋関数とファイル I/O の薄いラッパーに分離している。

use std::io;

use reppuu_platform::FileStore;

use crate::files::{read_text, write_atomic};
use crate::location::{
    HELP_DIR, HISTORY_FILE, KEYS_FILE, LANG_DIR, Location, MAIN_MENU_FILE, MENUS_FILE,
    PROFILES_FILE, RECOVERY_DIR, SETTINGS_FILE, TOOLBAR_FILE, TYPES_FILE,
};
use crate::toml::{Doc, LineKind, Value};

/// 一覧ファイルのテーブル名とキー名
const TABLE: &str = "profiles";
const KEY_NAMES: &str = "names";
const KEY_DEFAULT: &str = "default";

/// プロファイル名の文字数上限
pub const PROFILE_NAME_MAX_CHARS: usize = 64;

/// フォルダー名に使用できない文字(制御文字も不可)
const FORBIDDEN_CHARS: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// Windows 予約デバイス名(拡張子付きも不可。大文字小文字を区別しない)
const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
/// 1〜9(上付き 1〜3 を含む)が続く名前が予約されている接頭辞
const DEVICE_PREFIXES: [&str; 2] = ["COM", "LPT"];
const DEVICE_DIGITS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³'];

/// 設定フォルダーおよび `%LOCALAPPDATA%\Reppuu` 配下に作成するバックアップフォルダー名
const BACKUP_DIR: &str = "backup";
/// 設定フォルダー配下に作成する予約名(フォルダー・ファイル)および EXE と同階層に置く名前。
/// プロファイル名としては使用できない
const RESERVED_NAMES: [&str; 12] = [
    RECOVERY_DIR,
    BACKUP_DIR,
    LANG_DIR,
    HELP_DIR,
    SETTINGS_FILE,
    HISTORY_FILE,
    TYPES_FILE,
    KEYS_FILE,
    MENUS_FILE,
    MAIN_MENU_FILE,
    TOOLBAR_FILE,
    PROFILES_FILE,
];

/// プロファイル名が使用できない理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    /// 空文字
    Empty,
    /// 文字数超過
    TooLong,
    /// 禁止文字・予約名・先頭/末尾空白・末尾 `.` など
    Invalid,
    /// 同名(大文字小文字を区別しない)が既に存在する
    Duplicate,
}

/// 2 つのプロファイル名が同一か(大文字小文字を区別しない)
pub fn same_profile_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Windows 予約デバイス名か(`CON`・`COM1`・`CON.txt` など)
fn is_device_name(name: &str) -> bool {
    // 拡張子が付いても予約名扱い(最初の `.` より前を見る)。末尾空白は OS が無視する
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_uppercase();
    if DEVICE_NAMES.contains(&upper.as_str()) {
        return true;
    }
    let mut chars = upper.chars();
    let head: String = chars.by_ref().take(3).collect();
    DEVICE_PREFIXES.contains(&head.as_str())
        && chars.next().is_some_and(|c| DEVICE_DIGITS.contains(&c))
        && chars.next().is_none()
}

/// `name` 中のファイル名禁止文字(制御文字を含む)を `_` に置換する
pub fn safe_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || FORBIDDEN_CHARS.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// フォルダー名として使用不可か(禁止文字・予約名・先頭/末尾空白・末尾 `.`)。
/// `.` と `..` も末尾 `.` の条件で弾かれる
fn is_invalid_name(name: &str) -> bool {
    name.chars()
        .any(|c| c.is_control() || FORBIDDEN_CHARS.contains(&c))
        || name.starts_with(char::is_whitespace)
        || name.ends_with(char::is_whitespace)
        || name.ends_with('.')
        || is_device_name(name)
        || RESERVED_NAMES.iter().any(|r| same_profile_name(r, name))
}

/// プロファイル名として妥当か検証する。`existing` は現在の登録名一覧(重複チェック用、大文字小文字不問)、
/// `renaming` は改名時の旧名(重複チェック対象から除外するため、大文字小文字のみの変更を許可)。
/// 検証順: 空 → 長さ → 禁止名 → 重複
pub fn check_profile_name(
    name: &str,
    existing: &[String],
    renaming: Option<&str>,
) -> Result<(), NameProblem> {
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    if name.chars().count() > PROFILE_NAME_MAX_CHARS {
        return Err(NameProblem::TooLong);
    }
    if is_invalid_name(name) {
        return Err(NameProblem::Invalid);
    }
    let taken = existing
        .iter()
        .filter(|n| renaming.is_none_or(|r| !same_profile_name(n, r)))
        .any(|n| same_profile_name(n, name));
    if taken {
        return Err(NameProblem::Duplicate);
    }
    Ok(())
}

/// 未登録でも使用可能な名前か(重複チェックなし。起動引数 `-PROF` の検証用)
pub fn profile_name_usable(name: &str) -> bool {
    check_profile_name(name, &[], None).is_ok()
}

/// プロファイル一覧
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileList {
    /// 登録名(登録順。大文字小文字を無視した重複なし)
    pub names: Vec<String>,
    /// 起動時の既定プロファイル(一覧内の名前。無ければ None)
    pub default: Option<String>,
}

impl ProfileList {
    /// `name`(大文字小文字不問)のインデックス
    pub fn position(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| same_profile_name(n, name))
    }

    /// `name` が起動時の既定か(大文字小文字不問)
    pub fn is_startup_default(&self, name: &str) -> bool {
        self.default
            .as_deref()
            .is_some_and(|d| same_profile_name(d, name))
    }

    /// 一覧の末尾に名前を追加する(重複時は追加せず false)
    pub fn add(&mut self, name: &str) -> bool {
        if self.position(name).is_some() {
            return false;
        }
        self.names.push(name.to_string());
        true
    }

    /// `from` を `to` に改名する(位置は維持。起動時の既定なら既定名も更新する)。
    /// `from` が存在しなければ何もしない(false)
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let Some(i) = self.position(from) else {
            return false;
        };
        if self.is_startup_default(from) {
            self.default = Some(to.to_string());
        }
        self.names[i] = to.to_string();
        true
    }

    /// `name` を一覧から削除する(起動時の既定なら既定も解除する)。存在しなければ何もしない(false)
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(i) = self.position(name) else {
            return false;
        };
        if self.is_startup_default(name) {
            self.default = None;
        }
        self.names.remove(i);
        true
    }

    /// 起動時の既定を `name` に設定する。`None` や未登録名の場合は解除する
    pub fn set_default(&mut self, name: Option<&str>) {
        self.default = name
            .and_then(|n| self.position(n))
            .map(|i| self.names[i].clone());
    }
}

/// `[profiles]` テーブルの `key` の値(パースできた場合のみ)
fn value_of<'a>(doc: &'a Doc, key: &str) -> Option<&'a Value> {
    let i = doc.find_entry(TABLE, key)?;
    match &doc.lines[i].kind {
        LineKind::Entry(entry) => entry.value.as_ref(),
        _ => None,
    }
}

/// 一覧ファイルをパースする。無効な値はそのキーが無いものとして扱う。
/// 使用不可な名前や大文字小文字不問で重複する後続の名前は破棄する。
/// `default` が一覧に存在しない場合は既定なし(ファイルは書き換えない)
pub fn parse_profiles(text: &str) -> ProfileList {
    let doc = Doc::parse(text);
    let mut list = ProfileList::default();
    if let Some(Value::List(items)) = value_of(&doc, KEY_NAMES) {
        for name in items {
            if check_profile_name(name, &list.names, None).is_ok() {
                list.names.push(name.clone());
            }
        }
    }
    if let Some(Value::Text(name)) = value_of(&doc, KEY_DEFAULT) {
        list.set_default(Some(name));
    }
    list
}

/// 一覧ファイルの内容 `text` を `list` に合わせて更新する。
/// 同値のキー行は変更せず、差分のあるキーの値のみ差し替える(コメントや未知キーは維持)。
/// キー行が存在せず値も空(名前空・既定なし)の場合は行を追加しない
pub fn edit_profiles_text(text: &str, list: &ProfileList) -> String {
    let mut doc = Doc::parse(text);
    set_value(
        &mut doc,
        KEY_NAMES,
        &Value::List(list.names.clone()),
        list.names.is_empty(),
    );
    set_value(
        &mut doc,
        KEY_DEFAULT,
        &Value::Text(list.default.clone().unwrap_or_default()),
        list.default.is_none(),
    );
    doc.to_text()
}

/// キー `key` の値を `value` に設定する。`empty` は「未指定」を表す値かどうか
fn set_value(doc: &mut Doc, key: &str, value: &Value, empty: bool) {
    match doc.find_entry(TABLE, key) {
        Some(i) => {
            if value_of(doc, key) != Some(value) {
                doc.replace_value(i, &value.render());
            }
        }
        None if !empty => doc.insert_entry(TABLE, key, &value.render()),
        None => {}
    }
}

/// 一覧ファイルを読み込む。存在しない・読めない場合は空一覧
pub fn load_profiles(location: &Location) -> ProfileList {
    match read_text(&location.profiles_path()) {
        Ok(Some(text)) => parse_profiles(&text),
        _ => ProfileList::default(),
    }
}

/// 一覧ファイルへ `list` を書き込む(変更されたキー行のみ更新。ベースフォルダーが無ければ作成)。
/// ファイルが存在するのに読めない場合は書き込まず Err を返す
pub fn save_profiles(
    store: &dyn FileStore,
    location: &Location,
    list: &ProfileList,
) -> io::Result<()> {
    let path = location.profiles_path();
    let current = read_text(&path)?.unwrap_or_default();
    write_atomic(store, &path, edit_profiles_text(&current, list).as_bytes())
}

#[cfg(test)]
#[path = "../../../test/config/unit/profiles/tests.rs"]
mod tests;
