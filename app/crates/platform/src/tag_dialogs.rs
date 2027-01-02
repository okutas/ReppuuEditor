//! タグジャンプ一覧ダイアログ(`TagListDialog`)とタグファイル作成ダイアログ(`TagMakeDialog`)のインターフェース。
//! OS に依存するコードは持たない。実装は platform-win が行う。
//!
//! 一覧ダイアログ自体はバックグラウンド検索を持たない。入力・チェック変更時に呼び出し側へ再検索を要求し、
//! 非同期の検索結果をダイアログのタイマーで受け取って一覧に追加する。

use crate::types::{NativeWindow, Result};

/// 一覧の列数(名前・階層・行・種類・ファイル・備考)
pub const TAG_LIST_COLUMNS: usize = 6;
/// 入力やチェック変更から再検索を要求するまでのデバウンス時間(ミリ秒)
pub const TAG_LIST_RESTART_WAIT_MS: u32 = 200;
/// 呼び出し側の結果を受け取る間隔(ミリ秒)
pub const TAG_LIST_POLL_MS: u32 = 50;

/// 一覧のダイアログの検索の指定(キーワードの欄と 2 つのチェック)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagListQuery {
    /// キーワードの欄の文字
    pub keyword: String,
    /// 英大文字と小文字を区別する
    pub case_sensitive: bool,
    /// 名前の途中にも一致する
    pub anywhere: bool,
}

/// 一覧のダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagListDialogSpec {
    pub title: String,
    /// キーワードの欄・2 つのチェックの文言
    pub keyword_label: String,
    pub case_label: String,
    pub anywhere_label: String,
    /// 列の見出し(`TAG_LIST_COLUMNS` 個)
    pub columns: [String; TAG_LIST_COLUMNS],
    /// 「ジャンプ」と「キャンセル」のボタンの文言
    pub jump_text: String,
    pub cancel_text: String,
    /// 探し始めるフォルダーの行の文(長いパスは、ダイアログが途中を「...」で縮める)
    pub base_folder_text: String,
    /// 欄の最初の文字と、2 つのチェックの最初の値
    pub query: TagListQuery,
    /// キーワードの履歴(新しい順)
    pub history: Vec<String>,
    /// 最初の一覧の行(列ごとの文字)。無ければ空
    pub rows: Vec<[String; TAG_LIST_COLUMNS]>,
    /// ステータス行の初期文言
    pub status: String,
    /// 開いてすぐに、`TagListHandlers::restart` を呼ぶか(最初の `rows` は、呼ぶときは捨てる)
    pub search_on_open: bool,
}

/// 呼び出し側からの結果受信 1 回分
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagListUpdate {
    /// 現在の行をクリア(選択も解除)してから `rows` を追加する
    pub clear: bool,
    /// 追加する行(列ごとの文字列)
    pub rows: Vec<[String; TAG_LIST_COLUMNS]>,
    /// ステータス行の文字列
    pub status: String,
    /// 検索完了(次回再検索までポーリング不要)
    pub finished: bool,
}

/// 一覧ダイアログが呼び出すコールバック群
pub struct TagListHandlers<'a> {
    /// 入力・チェック変更から `TAG_LIST_RESTART_WAIT_MS` 経過(または `search_on_open` で表示)。
    /// 呼び出し側は既存検索を停止し、新条件でバックグラウンド検索を開始する
    pub restart: &'a dyn Fn(&TagListQuery),
    /// `TAG_LIST_POLL_MS` ごとに呼ぶ。新しい結果があれば返す(なければ None)
    pub receive: &'a dyn Fn() -> Option<TagListUpdate>,
}

/// 一覧のダイアログを閉じたときの答え
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagListClosed {
    /// 選んで「ジャンプ」した行の番号(足した順に数えた、一覧の最初の行からの番号)。取り消しなら None
    pub row: Option<usize>,
    /// 閉じるときの、欄の文字と 2 つのチェック
    pub query: TagListQuery,
}

pub trait TagListDialog {
    /// タグジャンプ一覧ダイアログ(モーダル。サイズ変更可能)。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_tag_list(
        &self,
        owner: NativeWindow,
        spec: &TagListDialogSpec,
        handlers: &TagListHandlers<'_>,
    ) -> Result<TagListClosed>;
}

/// タグファイルの作成のダイアログの入力の値(最初の値と、「作成」で返す値)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagMakeValues {
    /// フォルダーの欄
    pub folder: String,
    /// サブフォルダーも対象にする
    pub subfolders: bool,
    /// ctags のオプションの欄
    pub options: String,
}

/// タグファイルの作成のダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagMakeDialogSpec {
    pub title: String,
    pub folder_label: String,
    /// 「...」(フォルダーを選ぶ)と「上へ」のボタンの文言
    pub browse_text: String,
    pub up_text: String,
    pub subfolders_label: String,
    pub options_label: String,
    pub create_text: String,
    pub cancel_text: String,
    /// 「...」で出すフォルダーを選ぶダイアログの題
    pub pick_folder_title: String,
    pub values: TagMakeValues,
}

pub trait TagMakeDialog {
    /// タグファイル作成ダイアログ(モーダル)。「作成」で入力値を返し、キャンセルなら None。
    /// 「作成」押下時に `check` がメッセージを返した場合はメッセージボックスを表示して開いたままにする。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_tag_make(
        &self,
        owner: NativeWindow,
        spec: &TagMakeDialogSpec,
        check: &dyn Fn(&TagMakeValues) -> Option<String>,
    ) -> Result<Option<TagMakeValues>>;
}
