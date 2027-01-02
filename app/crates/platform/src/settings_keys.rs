//! 設定ダイアログの「キー割り当て」コントロールの OS 非依存部分: 文言・入力キー・ページモデル(`KeyBindingsModel`)・
//! キー一覧の行検索ルール。キーテーブルとコマンドは保持しない(複製は呼び出し側が保持し、UI はモデルを呼ぶのみ)。

use std::path::Path;

/// 本文の対象の番号
pub const KEY_TARGET_TEXT: usize = 0;
/// 表形式表示の対象の番号
pub const KEY_TARGET_TABLE: usize = 1;

/// キーの一覧の修飾(Shift・Ctrl・Alt のチェック)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyPageMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// 押したキー(修飾を除く)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressedKey {
    /// F1〜F12(1〜12)
    F(u8),
    Tab,
    Esc,
    Backspace,
    Insert,
    Delete,
    Home,
    End,
    Left,
    Up,
    Right,
    Down,
    PageUp,
    PageDown,
    Space,
    Enter,
    Apps,
    /// テンキーの +
    NumPlus,
    /// テンキーの -
    NumMinus,
    /// 文字のキー(英字・数字・記号。修飾を外した、今の配列の文字)
    Char(char),
}

/// 押したキーの組み合わせ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub key: PressedKey,
    pub mods: KeyPageMods,
}

/// 「キー割り当て」ページのモデル。対象は番号(`KEY_TARGET_TEXT`・`KEY_TARGET_TABLE`)、キーは現在の修飾キーでの一覧番号、
/// 機能は現在の種別での一覧番号で受け渡す。データは所有者が保持するためメソッドは `&self`
pub trait KeyBindingsModel {
    /// 種別の一覧の表示名(先頭は「すべて」)
    fn categories(&self, target: usize) -> Vec<String>;
    /// 機能の一覧の行(表示名、割り当てたキー)
    fn functions(&self, target: usize, category: usize) -> Vec<(String, String)>;
    /// キーの一覧の行(キーの表示、機能)
    fn keys(&self, target: usize, mods: KeyPageMods) -> Vec<(String, String)>;
    /// キーの一覧の `key` 番目の、(割り当てられるか、下の欄の文)
    fn key_note(&self, target: usize, mods: KeyPageMods, key: usize) -> (bool, String);
    /// キーに機能を割り当てる。割り当てられたら true
    fn assign(
        &self,
        target: usize,
        category: usize,
        function: usize,
        mods: KeyPageMods,
        key: usize,
    ) -> bool;
    /// キーを割り当てなしにする。できたら true
    fn unassign(&self, target: usize, mods: KeyPageMods, key: usize) -> bool;
    /// 表形式表示の表の、キーの行を消して本文の表に従わせる。できたら true
    fn follow_text(&self, target: usize, mods: KeyPageMods, key: usize) -> bool;
    /// 本文・表形式表示の両方を既定にする
    fn reset_all(&self);
    /// ファイルから読み込んで置き換える。Some は通知メッセージ(置き換えていない)
    fn import(&self, path: &Path) -> Option<String>;
    /// ファイルへ書き出す。Some は通知メッセージ
    fn export(&self, path: &Path) -> Option<String>;
    /// 押されたキーに対応する (修飾キー, キー一覧番号)。一覧にない・表示対象外のキーは None
    fn key_of_press(&self, press: KeyPress) -> Option<(KeyPageMods, usize)>;
}

/// インポート・エクスポートのファイルを選ぶ・書くダイアログの指定(文言と、対象ごとの種類)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsFileTexts {
    pub import_title: String,
    pub export_title: String,
    /// ファイルの種類の表示名(例: キー割り当て (*.toml))とすべてのファイル
    pub file_type_name: String,
    pub all_files_name: String,
    /// エクスポートの既定のファイル名
    pub export_file_name: String,
    /// ファイルの種類のパターン(`*.toml`。複数なら `;` で区切る)
    pub pattern: String,
    /// エクスポートで拡張子を省いたときに付ける拡張子(ドットなし)
    pub default_ext: String,
}

/// 「キー割り当て」コントロールの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBindingsTexts {
    /// 対象の選択のラベルと、2 つの選択肢(本文・表形式表示)
    pub target_label: String,
    pub target_text: String,
    pub target_table: String,
    pub category_label: String,
    pub function_label: String,
    /// 機能の一覧の列の見出し(機能・キー)
    pub function_column: String,
    pub function_keys_column: String,
    pub shift_label: String,
    pub ctrl_label: String,
    pub alt_label: String,
    pub press_label: String,
    /// キーを押して選ぶ欄が空のときに薄く出す文
    pub press_cue: String,
    pub key_label: String,
    /// キーの一覧の列の見出し(キー・機能)
    pub key_column: String,
    pub key_function_column: String,
    pub assign_button: String,
    pub remove_button: String,
    pub follow_button: String,
    pub import_button: String,
    pub export_button: String,
    pub reset_button: String,
    /// すべて既定に戻すの確認の文(はい・いいえ)
    pub reset_confirm: String,
    /// インポート・エクスポートのファイルのダイアログの文言
    pub file: SettingsFileTexts,
}

impl KeyBindingsTexts {
    /// 設定の検索で当てる部品の名前(アクセスキーの印を含む。部品の並び)
    pub fn search_names(&self) -> [&str; 14] {
        [
            &self.target_label,
            &self.category_label,
            &self.function_label,
            &self.shift_label,
            &self.ctrl_label,
            &self.alt_label,
            &self.press_label,
            &self.key_label,
            &self.assign_button,
            &self.remove_button,
            &self.follow_button,
            &self.import_button,
            &self.export_button,
            &self.reset_button,
        ]
    }
}

const SHIFT_PREFIX: &str = "Shift+";
const CTRL_PREFIX: &str = "Ctrl+";
const ALT_PREFIX: &str = "Alt+";

/// キーの表示の頭につく修飾の文字(`Shift+Ctrl+` など。修飾が無ければ空)
pub fn mods_prefix(mods: KeyPageMods) -> String {
    let mut out = String::new();
    for (on, prefix) in [
        (mods.shift, SHIFT_PREFIX),
        (mods.ctrl, CTRL_PREFIX),
        (mods.alt, ALT_PREFIX),
    ] {
        if on {
            out.push_str(prefix);
        }
    }
    out
}

/// キーの一覧の行の表示から、修飾を除いたキーの名前
pub fn key_base_name(label: &str, mods: KeyPageMods) -> &str {
    label.strip_prefix(&mods_prefix(mods)).unwrap_or(label)
}

/// キーの一覧 `rows` から、修飾 `mods` でキーの名前が `base` の行を探す。修飾を替えても同じキーを選び続けるために使う
pub fn find_key_row(rows: &[(String, String)], base: &str, mods: KeyPageMods) -> Option<usize> {
    rows.iter()
        .position(|(label, _)| key_base_name(label, mods) == base)
}
