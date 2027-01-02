//! 履歴とお気に入りの管理ダイアログ(`HistoryDialog`)のデータ型と純粋関数。
//! ウィンドウを作らずにテストできる部分(種別の性質・一覧行の文字列・検索絞り込み・存在しない項目の抽出)をここに置く。

use crate::types::{NativeWindow, Result};

/// 管理のダイアログの種類(左の一覧の並びは画面のとおり)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryTab {
    File,
    Folder,
    /// ファイル・フォルダー除外
    Exclude,
    Find,
    Replace,
    GrepFile,
    GrepFolder,
    GrepExcludeFile,
    GrepExcludeFolder,
    /// 外部コマンドの欄の履歴
    ExecCommand,
    /// 外部コマンドの作業フォルダーの欄の履歴
    ExecDir,
}

/// 種類の数
pub const HISTORY_TAB_COUNT: usize = 11;

impl HistoryTab {
    /// 画面の並び
    pub const ALL: [HistoryTab; HISTORY_TAB_COUNT] = [
        HistoryTab::File,
        HistoryTab::Folder,
        HistoryTab::Exclude,
        HistoryTab::Find,
        HistoryTab::Replace,
        HistoryTab::GrepFile,
        HistoryTab::GrepFolder,
        HistoryTab::GrepExcludeFile,
        HistoryTab::GrepExcludeFolder,
        HistoryTab::ExecCommand,
        HistoryTab::ExecDir,
    ];

    /// 並びの中の番号
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// お気に入りの印を持つか(ファイルとフォルダー)
    pub fn has_favorite(self) -> bool {
        matches!(self, HistoryTab::File | HistoryTab::Folder)
    }

    /// 「存在しない項目」の対象か(ファイル・フォルダー・除外・外部コマンドの作業フォルダー。外部コマンドの欄は消さない)
    pub fn has_missing(self) -> bool {
        matches!(
            self,
            HistoryTab::File | HistoryTab::Folder | HistoryTab::Exclude | HistoryTab::ExecDir
        )
    }

    /// 右クリックの「除外リストに追加」を出すか(ファイルとフォルダー)
    pub fn can_exclude(self) -> bool {
        self.has_favorite()
    }
}

/// 一覧の 1 行
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryRow {
    /// お気に入りか(ファイル・フォルダーのタブだけ)
    pub favorite: bool,
    /// 行を決める文字(パス・語・除外の項目)
    pub text: String,
    /// ファイルのタブの、文字コードと行(ほかは空)
    pub encoding: String,
    pub line: String,
}

/// お気に入りの印の文字
pub const FAVORITE_MARK: &str = "★";

impl HistoryRow {
    /// タブ `tab` の一覧の、列ごとの文字
    pub fn cells(&self, tab: HistoryTab) -> Vec<String> {
        let mark = if self.favorite { FAVORITE_MARK } else { "" }.to_string();
        match tab {
            HistoryTab::File => vec![
                mark,
                self.text.clone(),
                self.encoding.clone(),
                self.line.clone(),
            ],
            HistoryTab::Folder => vec![mark, self.text.clone()],
            _ => vec![self.text.clone()],
        }
    }
}

/// 各種別の一覧データ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryData {
    /// 種類の並び(`HistoryTab::ALL`)ごとの行
    pub tabs: Vec<Vec<HistoryRow>>,
}

impl Default for HistoryData {
    fn default() -> Self {
        Self {
            tabs: vec![Vec::new(); HISTORY_TAB_COUNT],
        }
    }
}

impl HistoryData {
    pub fn rows(&self, tab: HistoryTab) -> &[HistoryRow] {
        self.tabs.get(tab.index()).map_or(&[], Vec::as_slice)
    }
}

/// 検索欄の文字 `query` に合う行について、元の行番号(元の並びのまま)。表示している文字(`HistoryRow::text`)の
/// 部分一致で、大文字小文字は区別しない。`query` が空(空白だけを含む)なら、すべての行
pub fn filter_rows(rows: &[HistoryRow], query: &str) -> Vec<usize> {
    filter_cells(rows.iter().map(|r| [r.text.as_str()]), query)
}

/// 絞り込みルール(履歴管理・コードページ選択で共通): 各行の列文字列 `rows` のうち、`query` を
/// 含む列が 1 つでもある行の番号を元の順序で返す。部分一致・大文字小文字区別なし。
/// `query` が空(空白のみを含む)なら全行を返す
pub fn filter_cells<R, C>(rows: R, query: &str) -> Vec<usize>
where
    R: IntoIterator,
    R::Item: IntoIterator<Item = C>,
    C: AsRef<str>,
{
    let needle = query.trim().to_lowercase();
    rows.into_iter()
        .enumerate()
        .filter_map(|(i, cells)| {
            let hit = needle.is_empty()
                || cells
                    .into_iter()
                    .any(|c| c.as_ref().to_lowercase().contains(&needle));
            hit.then_some(i)
        })
        .collect()
}

/// 絞り込んだ表示の `shown` 行目が指す元の行。`view` は `filter_rows` の結果(表示の行 → 元の行の番号)
pub fn source_row<'a>(
    rows: &'a [HistoryRow],
    view: &[usize],
    shown: usize,
) -> Option<&'a HistoryRow> {
    view.get(shown).and_then(|&source| rows.get(source))
}

/// 絞り込んだ表示で選んでいる行 `picked`(表示の行の番号)の、行を決める文字。表示の外の番号は数えない
pub fn picked_texts(rows: &[HistoryRow], view: &[usize], picked: &[usize]) -> Vec<String> {
    picked
        .iter()
        .filter_map(|&shown| source_row(rows, view, shown))
        .map(|r| r.text.clone())
        .collect()
}

/// ダイアログのボタン・右クリック操作(ウィンドウから app へのリクエスト)。行はキー文字列(`HistoryRow::text`)で識別する
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryCommand {
    /// 追加(履歴の先頭に追加)
    Add(HistoryTab, String),
    /// 編集(古い文字、新しい文字)
    Edit(HistoryTab, String, String),
    /// お気に入りフラグの切り替え
    ToggleFavorite(HistoryTab, String),
    /// 選択行・存在しない行を削除
    Remove(HistoryTab, Vec<String>),
    /// すべて削除(お気に入りを含む)
    RemoveAll(HistoryTab),
    /// お気に入り以外を削除
    RemoveNotFavorite(HistoryTab),
    /// 除外リストに追加
    AddToExclude(HistoryTab, String),
}

/// 操作結果: 再構築した一覧データ、メッセージ行、選択する行(キー文字列)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryReply {
    pub data: HistoryData,
    pub message: String,
    pub select: Option<String>,
}

/// ダイアログが app に依頼するコールバック
pub struct HistoryHandlers<'a> {
    /// 操作を実行し(履歴ファイルへ書き込み)、結果を返す
    pub run: &'a dyn Fn(HistoryCommand) -> HistoryReply,
    /// ウィンドウを前面に出した際、別プロセスが履歴を書き換えていれば再読み込み結果を返す(変更なしなら None)
    pub refresh: &'a dyn Fn() -> Option<HistoryReply>,
}

/// ダイアログの文言(日英は呼び出し側が決める)。確認の文の `%s` は、種類の名前に置き換える
#[derive(Clone, Debug, Default)]
pub struct HistoryTexts {
    pub title: String,
    /// 検索欄が空のときに薄く出す案内
    pub search_hint: String,
    /// 種類の名前(`HistoryTab::ALL` の並び。左の一覧の行と、右の領域の題)
    pub tab_names: Vec<String>,
    pub column_favorite: String,
    pub column_path: String,
    pub column_encoding: String,
    pub column_line: String,
    pub column_text: String,
    pub add_button: String,
    pub clear_label: String,
    pub all_button: String,
    pub not_favorite_button: String,
    pub missing_button: String,
    pub selected_button: String,
    pub close_button: String,
    pub menu_edit: String,
    pub menu_add: String,
    pub menu_add_exclude: String,
    pub menu_not_favorite: String,
    pub menu_missing: String,
    pub menu_all: String,
    pub menu_selected: String,
    pub add_title: String,
    pub add_prompt: String,
    pub edit_title: String,
    pub edit_prompt: String,
    pub ok: String,
    pub cancel: String,
    pub confirm_all: String,
    pub confirm_not_favorite: String,
    pub confirm_missing: String,
    /// 存在しない項目を調べている間の、メッセージの行
    pub checking: String,
    /// 調べた結果、存在しない項目が無かったとき
    pub nothing_missing: String,
    /// 1 行入力の文字数の上限
    pub input_max_len: usize,
}

/// 確認の文のテンプレートの `%s` を、種類の名前に置き換える
pub fn fill_tab_name(template: &str, tab_name: &str) -> String {
    template.replace("%s", tab_name)
}

/// 除外の項目などが、`*`・`?`・メタ文字列(`%`)を含むか(含む行は、存在の確認で残す)
pub fn has_pattern_chars(text: &str) -> bool {
    text.contains(['*', '?', '%'])
}

/// タブ `tab` の行の文字 `texts` のうち、存在しないもの。`exists` は存在の確認(ファイル・フォルダーのどちらでもよい)。
/// 除外のタブは、パターン(`*`・`?`・`%` を含む行)を調べずに残す。存在の確認の対象でないタブは、空
pub fn missing_texts(
    tab: HistoryTab,
    texts: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    if !tab.has_missing() {
        return Vec::new();
    }
    texts
        .iter()
        .filter(|t| !(tab == HistoryTab::Exclude && has_pattern_chars(t)) && !exists(t))
        .cloned()
        .collect()
}

/// 履歴とお気に入りの管理ダイアログ(モーダル)。イベントハンドラー内からは呼ばないこと
pub trait HistoryDialog {
    /// ダイアログを表示し、閉じるまで待機する。変更は操作のたびに `handlers.run` が履歴ファイルに書き込む。
    /// `initial` は初期表示データ
    fn show(
        &self,
        owner: NativeWindow,
        texts: &HistoryTexts,
        initial: &HistoryData,
        handlers: &HistoryHandlers<'_>,
    ) -> Result<()>;
}

#[cfg(test)]
#[path = "../../../test/platform/unit/history_parts/tests.rs"]
mod tests;
