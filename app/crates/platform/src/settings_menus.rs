//! 設定ダイアログの「カスタムメニュー」コントロールの OS 非依存部分: 文言・ボタン・ページモデル(`CustomMenusModel`)。
//! メニューテーブルとコマンドは保持しない(複製は呼び出し側が保持し、UI は番号でモデルを呼ぶ)。

use std::path::Path;

use crate::settings_keys::SettingsFileTexts;

/// 項目を編集するボタン
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuButton {
    /// 選んだ項目の前に、選んだ機能を入れる(選んでいなければ末尾)
    Insert,
    /// 末尾に、選んだ機能を入れる
    Append,
    /// 選んだ項目の前に、区切りを入れる(選んでいなければ末尾)
    Separator,
    /// 選んだ項目を消す
    Delete,
    /// 選んだ項目を上へ
    Up,
    /// 選んだ項目を下へ
    Down,
}

/// 「カスタムメニュー」ページのモデル。メニューは 0 始まりの番号、機能は現在の種別での一覧番号、項目は項目一覧番号で受け渡す。
/// データは所有者が保持するためメソッドは `&self`
pub trait CustomMenusModel {
    /// メニューの一覧の表示名(名前が空のメニューは、既定の名前)
    fn menus(&self) -> Vec<String>;
    /// メニューの名前の欄の文字(空は既定の名前)
    fn name(&self, menu: usize) -> String;
    /// メニューの名前を決める(文字数の上限で切る)
    fn set_name(&self, menu: usize, name: &str);
    /// 名前の欄に入れられる文字数の上限
    fn name_max(&self) -> usize;
    /// 「サブメニューとして出す」
    fn submenu(&self, menu: usize) -> bool;
    fn set_submenu(&self, menu: usize, on: bool);
    /// 種別の一覧の表示名(先頭は「すべて」)
    fn categories(&self) -> Vec<String>;
    /// 機能の一覧の表示名
    fn functions(&self, category: usize) -> Vec<String>;
    /// 項目の一覧の行(文言、効いているアクセスキーの文字。区切りは空の文言でない決まった文字、アクセスキーは空)
    fn items(&self, menu: usize) -> Vec<(String, String)>;
    /// 項目が区切りか
    fn is_separator(&self, menu: usize, item: usize) -> bool;
    /// ボタンが使えるか。`function` は選んでいる機能、`item` は選んでいる項目
    fn can_press(
        &self,
        menu: usize,
        button: MenuButton,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool;
    /// ボタンを押す。戻りは、操作のあとに選ぶ項目(挿入・追加は入れた項目、削除は同じ番号(無ければ 1 つ前。空になれば選ばない)、
    /// 上へ・下へは動かした項目)。外側の None は、操作できなかった
    fn press(
        &self,
        menu: usize,
        button: MenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>>;
    /// 選んだ項目のアクセスキーを決める(1 文字。空は「無し」。使えない文字は変えない)
    fn set_access_key(&self, menu: usize, item: usize, key: &str);
    /// 選んだメニューだけを既定に戻す
    fn reset_menu(&self, menu: usize);
    /// ファイルから読み込んで置き換える。Some は通知メッセージ(置き換えていない)
    fn import(&self, path: &Path) -> Option<String>;
    /// ファイルへ書き出す。Some は通知メッセージ
    fn export(&self, path: &Path) -> Option<String>;
}

/// 「カスタムメニュー」コントロールの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomMenusTexts {
    pub menu_label: String,
    pub name_label: String,
    pub submenu_label: String,
    pub category_label: String,
    pub function_label: String,
    /// 機能の一覧の列の見出し
    pub function_column: String,
    pub insert_button: String,
    pub append_button: String,
    pub separator_button: String,
    pub delete_button: String,
    pub up_button: String,
    pub down_button: String,
    pub items_label: String,
    /// 項目の一覧の列の見出し(項目・アクセスキー)
    pub item_column: String,
    pub access_column: String,
    pub access_label: String,
    pub reset_button: String,
    pub import_button: String,
    pub export_button: String,
    /// インポート・エクスポートのファイルのダイアログの文言
    pub file: SettingsFileTexts,
}

impl CustomMenusTexts {
    /// 設定の検索で当てる部品の名前(アクセスキーの印を含む。部品の並び)
    pub fn search_names(&self) -> [&str; 16] {
        [
            &self.menu_label,
            &self.name_label,
            &self.submenu_label,
            &self.category_label,
            &self.function_label,
            &self.insert_button,
            &self.append_button,
            &self.separator_button,
            &self.delete_button,
            &self.up_button,
            &self.down_button,
            &self.items_label,
            &self.access_label,
            &self.reset_button,
            &self.import_button,
            &self.export_button,
        ]
    }
}
