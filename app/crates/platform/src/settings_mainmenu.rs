//! 設定ダイアログの「メインメニュー」コントロールの OS 非依存部分: 文言・ボタン・ページモデル(`MainMenuPageModel`)。
//! ツリーとコマンドは保持しない(複製は呼び出し側が保持し、UI は番号でモデルを呼ぶ)。

use std::path::Path;

use crate::settings_keys::SettingsFileTexts;

/// ツリーを編集するボタン
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainMenuButton {
    /// 選んだ機能を、選んだ要素の前に入れる
    InsertBefore,
    /// 選んだ機能を、選んだ要素の後ろに入れる
    InsertAfter,
    /// 選んだ機能を、末尾に入れる
    Append,
    /// 区切りを入れる
    Separator,
    /// サブメニューの見出しを入れる
    Submenu,
    /// 選んだ要素を消す
    Delete,
    /// 上へ
    Up,
    /// 下へ
    Down,
    /// 上の階層へ
    LevelUp,
    /// 下の階層へ
    LevelDown,
    /// すべて消す
    Clear,
}

/// ツリーの 1 行。上から順の並びで、`depth` が 1 増える行は直前の行の子になる
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainMenuRow {
    pub depth: usize,
    pub text: String,
    /// 開いているか
    pub open: bool,
}

/// 「メインメニュー」ページのモデル。機能は現在の種別での一覧番号、ツリー要素は上から数えた番号で受け渡す。
/// データは所有者が保持するためメソッドは `&self`
pub trait MainMenuPageModel {
    /// 種別の一覧の表示名(先頭は「すべて」、末尾は「一覧」)
    fn categories(&self) -> Vec<String>;
    /// 機能の一覧の表示名
    fn functions(&self, category: usize) -> Vec<String>;
    /// ツリーの行
    fn rows(&self) -> Vec<MainMenuRow>;
    /// ツリーの 1 行の文字
    fn row_text(&self, item: usize) -> String;
    /// ツリーの展開・折りたたみ状態を保存する(並びは行の順)
    fn set_open(&self, open: &[bool]);
    /// 名前の欄の文字。名前を持たない要素は None
    fn name(&self, item: usize) -> Option<String>;
    /// 名前を決める。`before` は編集を始める前の名前(利用者の見出しで空になったときに使う)
    fn set_name(&self, item: usize, text: &str, before: &str);
    /// 名前の欄に入れられる文字数の上限
    fn name_max(&self) -> usize;
    /// 名前に入らない文字を除いた文字列
    fn filter_name(&self, text: &str) -> String;
    /// アクセスキーの欄の文字(無ければ空)。アクセスキーを持たない要素は None
    fn access_key(&self, item: usize) -> Option<String>;
    /// アクセスキーを決める(1 文字。空は「無し」。使えない文字は変えない)
    fn set_access_key(&self, item: usize, key: &str);
    /// ボタンが使えるか。`function` は選んでいる機能、`item` は選んでいる要素
    fn can_press(
        &self,
        button: MainMenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool;
    /// ボタンを押す。戻りは、操作のあとに選ぶ要素。外側の None は、操作できなかった
    fn press(
        &self,
        button: MainMenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>>;
    /// 要素を消す前に確かめる文(確かめの要らない要素は None)
    fn delete_question(&self, item: usize) -> Option<String>;
    /// 既定の並びに戻す
    fn reset(&self);
    /// 検査結果の通知メッセージ
    fn check(&self) -> String;
    /// ファイルから読み込んでツリーを置き換える。Some は通知メッセージ(置き換えていない)
    fn import(&self, path: &Path) -> Option<String>;
    /// ファイルへ書き出す。Some は通知メッセージ
    fn export(&self, path: &Path) -> Option<String>;
}

/// 「メインメニュー」コントロールの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainMenuPageTexts {
    pub category_label: String,
    pub function_label: String,
    /// 機能の一覧の列の見出し
    pub function_column: String,
    pub tree_label: String,
    pub name_label: String,
    pub access_label: String,
    pub insert_before_button: String,
    pub insert_after_button: String,
    pub append_button: String,
    pub separator_button: String,
    pub submenu_button: String,
    pub delete_button: String,
    pub up_button: String,
    pub down_button: String,
    pub level_up_button: String,
    pub level_down_button: String,
    pub expand_button: String,
    pub collapse_button: String,
    pub check_button: String,
    pub clear_button: String,
    pub reset_button: String,
    pub import_button: String,
    pub export_button: String,
    /// クリア・既定に戻すときの確かめの文
    pub clear_confirm: String,
    pub reset_confirm: String,
    /// インポート・エクスポートのファイルのダイアログの指定
    pub file: SettingsFileTexts,
}

impl MainMenuPageTexts {
    /// 設定の検索で当てる部品の名前(アクセスキーの印を含む。部品の並び)
    pub fn search_names(&self) -> [&str; 22] {
        [
            &self.category_label,
            &self.function_label,
            &self.tree_label,
            &self.name_label,
            &self.access_label,
            &self.insert_before_button,
            &self.insert_after_button,
            &self.append_button,
            &self.separator_button,
            &self.submenu_button,
            &self.delete_button,
            &self.up_button,
            &self.down_button,
            &self.level_up_button,
            &self.level_down_button,
            &self.expand_button,
            &self.collapse_button,
            &self.check_button,
            &self.clear_button,
            &self.reset_button,
            &self.import_button,
            &self.export_button,
        ]
    }
}
