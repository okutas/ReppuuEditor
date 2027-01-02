//! 設定ダイアログの「ツールバー」コントロールの OS 非依存部分: 文言・ボタン・ページモデル(`ToolbarPageModel`)。
//! 並びとコマンドは保持しない(複製は呼び出し側が保持し、UI は番号でモデルを呼ぶ)。

use crate::services::MenuIcon;

/// 並びを編集するボタン
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    /// 選んだ項目の前に、選んだ機能を入れる(選んでいなければ末尾)
    Insert,
    /// 末尾に、選んだ機能を入れる
    Append,
    /// 選んだ項目の前に、区切りを入れる(選んでいなければ末尾)
    Separator,
    /// 選んだ項目の前に、折り返しを入れる(選んでいなければ末尾)
    Break,
    /// 選んだ項目を消す
    Delete,
    /// 選んだ項目を上へ
    Up,
    /// 選んだ項目を下へ
    Down,
}

/// 一覧の 1 行: 表示名と左側のアイコン(None は空欄)
pub type ToolbarRow = (String, Option<MenuIcon>);

/// 「ツールバー」ページのモデル。機能は現在の種別での一覧番号、項目は並びの一覧番号で受け渡す。
/// データは所有者が保持するためメソッドは `&self`
pub trait ToolbarPageModel {
    /// 種別の一覧の表示名(先頭は「すべて」)
    fn categories(&self) -> Vec<String>;
    /// 機能の一覧の行
    fn functions(&self, category: usize) -> Vec<ToolbarRow>;
    /// 並びの一覧の行
    fn items(&self) -> Vec<ToolbarRow>;
    /// ボタンが使えるか。`function` は選んでいる機能、`item` は選んでいる項目
    fn can_press(
        &self,
        button: ToolbarButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool;
    /// ボタンを押す。戻りは、操作のあとに選ぶ項目。外側の None は、操作できなかった
    fn press(
        &self,
        button: ToolbarButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>>;
    /// 既定の並びに戻す
    fn reset(&self);
    /// アイコンフォルダーを開けるか(配置先が存在するか)
    fn can_open_icons(&self) -> bool;
    /// アイコンフォルダーを開く(なければ作成してから)。Some は通知メッセージ
    fn open_icons(&self) -> Option<String>;
}

/// 「ツールバー」コントロールの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolbarPageTexts {
    pub category_label: String,
    pub function_label: String,
    /// 機能の一覧の列の見出し
    pub function_column: String,
    pub items_label: String,
    /// 並びの一覧の列の見出し
    pub items_column: String,
    pub insert_button: String,
    pub append_button: String,
    pub separator_button: String,
    pub break_button: String,
    pub delete_button: String,
    pub up_button: String,
    pub down_button: String,
    pub reset_button: String,
    /// 既定に戻すときの確かめの文
    pub reset_confirm: String,
    pub open_icons_button: String,
    /// ボタン下部のアイコン配置方法の説明
    pub icon_note: String,
}

impl ToolbarPageTexts {
    /// 設定の検索で当てる部品の名前(アクセスキーの印を含む。部品の並び)
    pub fn search_names(&self) -> [&str; 12] {
        [
            &self.category_label,
            &self.function_label,
            &self.items_label,
            &self.insert_button,
            &self.append_button,
            &self.separator_button,
            &self.break_button,
            &self.delete_button,
            &self.up_button,
            &self.down_button,
            &self.reset_button,
            &self.open_icons_button,
        ]
    }
}
