//! クリップボード、ファイルダイアログ、メッセージボックス、保存の OS 依存部分のトレイト。
//! 実装は platform-win。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::history_parts::filter_cells;
use crate::image::ImageBuf;
use crate::import_export::{ExchangeButtons, ImportExportFiles, PartExchange};
use crate::palette::Palette;
use crate::settings_keys::{KeyBindingsModel, KeyBindingsTexts, SettingsFileTexts};
use crate::settings_mainmenu::{MainMenuPageModel, MainMenuPageTexts};
use crate::settings_menus::{CustomMenusModel, CustomMenusTexts};
use crate::settings_parts::{
    ColorsEdit, ColorsTexts, KeywordLimits, KeywordPickDialog, KeywordTexts, ListButtons,
    ListColumn, ListInput, SetEdit, SettingsListCheck, SettingsRowCheck,
};
use crate::settings_toolbar::{ToolbarPageModel, ToolbarPageTexts};
use crate::types::{Color, NativeMenu, NativeWindow, Rect, Result};

/// 文字列の読み書き。改行の変換は呼び出し側(core)が行う
pub trait Clipboard {
    /// 文字列が無ければ None
    fn get_text(&self, owner: NativeWindow) -> Result<Option<String>>;
    fn set_text(&self, owner: NativeWindow, text: &str) -> Result<()>;

    /// 文字列を書く。`boxed` なら、矩形選択の印(`MSDEVColumnSelect`)も置く。
    /// 印を扱えない実装は、文字列だけ書く
    fn set_text_boxed(&self, owner: NativeWindow, text: &str, boxed: bool) -> Result<()> {
        let _ = boxed;
        self.set_text(owner, text)
    }

    /// クリップボードにファイル・フォルダー(エクスプローラーでコピーしたもの)があれば、そのパス(コピーした順)。
    /// 無いとき・扱えない実装は None
    fn get_files(&self, owner: NativeWindow) -> Result<Option<Vec<std::path::PathBuf>>> {
        let _ = owner;
        Ok(None)
    }

    /// クリップボードに矩形選択の印があるか(形式があるかだけを見る。中身は読まない)
    fn has_box_mark(&self, owner: NativeWindow) -> Result<bool> {
        let _ = owner;
        Ok(false)
    }

    /// 文字列を書く。`lined` なら、行ごと写したものであることを示す印(`MSDEVLineSelect`)も置く。
    /// 印を扱えない実装は、文字列だけ書く
    fn set_text_lined(&self, owner: NativeWindow, text: &str, lined: bool) -> Result<()> {
        let _ = lined;
        self.set_text(owner, text)
    }

    /// クリップボードに行の印があるか(形式があるかだけを見る。中身は読まない)
    fn has_line_mark(&self, owner: NativeWindow) -> Result<bool> {
        let _ = owner;
        Ok(false)
    }

    /// 文字列 `text` と、同じ中身の HTML(`html` は `<html>` の中の断片。ヘッダーは実装が付ける)を一緒に書く。
    /// HTML を扱えない実装は、文字列だけ書く
    fn set_text_html(&self, owner: NativeWindow, text: &str, html: &str) -> Result<()> {
        let _ = html;
        self.set_text(owner, text)
    }
}

/// 日付・時刻の書式の指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DateTimeFormat {
    /// OS の標準(日付は長い形式、時刻は既定の形式)
    Standard,
    /// 書式の文字列(`yyyy'年'M'月'd'日'` や `HH:mm:ss` の形)
    Custom(String),
}

/// 今の日付・時刻の文字列
pub trait DateTimeText {
    /// 今日の日付
    fn date_text(&self, format: &DateTimeFormat) -> Result<String>;
    /// 今の時刻
    fn time_text(&self, format: &DateTimeFormat) -> Result<String>;
    /// 時刻 `at`(ファイルの更新日時など)の日付(ローカルの時刻で)
    fn date_text_at(&self, format: &DateTimeFormat, at: std::time::SystemTime) -> Result<String>;
    /// 時刻 `at` の時刻(ローカルの時刻で)
    fn time_text_at(&self, format: &DateTimeFormat, at: std::time::SystemTime) -> Result<String>;
}

/// ファイルの種類(ダイアログの絞り込み)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    /// 表示名(「テキストファイル (*.txt)」など)
    pub name: String,
    /// パターン(`*.txt`。複数なら `;` で区切る)
    pub pattern: String,
}

/// ファイルダイアログの指定。文言は呼び出し側(app)が決める
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogSpec {
    pub title: String,
    /// 種類。先頭が既定
    pub filters: Vec<FileFilter>,
    /// 最初のフォルダ。None なら OS の既定(前に使ったフォルダ)
    pub folder: Option<PathBuf>,
    /// 最初のファイル名(名前を付けて保存)。None なら空欄
    pub file_name: Option<String>,
    /// 既定の拡張子(ドットなし。名前を付けて保存)
    pub default_ext: Option<String>,
    /// ダイアログに足す追加の項目(文字コードの一覧など)。並べる順
    pub extras: Vec<DialogExtra>,
}

/// ダイアログに足す追加の項目
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogExtra {
    /// 一覧から1つ選ぶ項目(文字コードセットなど)
    Choice {
        /// 項目の名前(`&C` のようにアクセラレータを含めてよい)
        label: String,
        options: Vec<String>,
        /// 最初に選ぶ番号(`options` の添字)
        selected: usize,
    },
    /// チェック(BOM など)
    Check {
        label: String,
        checked: bool,
        /// 一覧の選択と連動させるときの決まり
        link: Option<CheckLink>,
    },
    /// 最近のファイルの一覧。最初は何も選ばれていない。選ぶと、そのパスをダイアログのファイル名の欄に入れる
    /// (結果は `ExtraValue::Unused`)
    PickFile { label: String, options: Vec<String> },
    /// 最近のフォルダーの一覧。最初は何も選ばれていない。選ぶと、ダイアログをそのフォルダーへ移す
    /// (結果は `ExtraValue::Unused`)
    PickFolder { label: String, options: Vec<String> },
}

/// チェックボックスを一覧(`DialogSpec::extras` 内の `Choice`)の選択に連動させるルール。
/// 一覧の値を選び直した際、該当する `rules` に従ってチェックの有効・無効と状態を決める。
/// ただし一覧を初期値(`Choice::selected`)へ戻した場合は初期値 `checked` に戻す
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckLink {
    /// 連動する一覧の、`DialogSpec::extras` 内のインデックス
    pub choice: usize,
    /// 一覧の各値(`options` の添字)ごとのルール。`options` と同じ長さ
    pub rules: Vec<CheckRule>,
}

/// 一覧の値ごとのチェックボックス連動ルール
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckRule {
    /// 有効にするか(無効時はチェックを外してグレー表示にする)
    pub enabled: bool,
    /// 有効時に選び直したときのチェック状態
    pub default: bool,
}

/// `DialogExtra` の結果(`DialogSpec::extras` と同じ並び・同じ種類)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraValue {
    Choice(usize),
    Check(bool),
    /// 結果を持たない項目(`PickFile`・`PickFolder`)
    Unused,
}

/// ダイアログで選ばれたもの
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogOutcome {
    pub path: PathBuf,
    /// 追加の項目の結果(`DialogSpec::extras` と同じ並び)
    pub extras: Vec<ExtraValue>,
}

/// 「開く」のダイアログで選ばれたもの(複数のファイル)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogOutcomes {
    /// 選んだファイル(1 つ以上。ダイアログが返した順)
    pub paths: Vec<PathBuf>,
    /// 追加の項目の結果(`DialogSpec::extras` と同じ並び)
    pub extras: Vec<ExtraValue>,
}

pub trait FileDialog {
    /// 1 つ以上選ぶ(複数の選択を許す)。追加の項目の結果もいっしょに返す。キャンセルされたら None
    fn open_files_with(
        &self,
        owner: NativeWindow,
        spec: &DialogSpec,
    ) -> Result<Option<DialogOutcomes>>;
    /// 名前を付けて保存。上書きの確認は OS 標準。追加の項目の結果もいっしょに返す。キャンセルされたら None
    fn save_file_with(
        &self,
        owner: NativeWindow,
        spec: &DialogSpec,
    ) -> Result<Option<DialogOutcome>>;

    /// フォルダーを 1 つ選ぶ。題と最初のフォルダは `spec` の `title`・`folder`(ほかの欄は使わない)。
    /// キャンセルされたら None
    fn pick_folder(&self, owner: NativeWindow, spec: &DialogSpec) -> Result<Option<PathBuf>>;

    /// 選んだ最初の 1 つ(追加の項目の結果は使わない)。キャンセルされたら None
    fn open_file(&self, owner: NativeWindow, spec: &DialogSpec) -> Result<Option<PathBuf>> {
        Ok(self
            .open_files_with(owner, spec)?
            .and_then(|o| o.paths.into_iter().next()))
    }
    /// 名前を付けて保存(追加の項目の結果は使わない)。キャンセルされたら None
    fn save_file(&self, owner: NativeWindow, spec: &DialogSpec) -> Result<Option<PathBuf>> {
        Ok(self.save_file_with(owner, spec)?.map(|o| o.path))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageButtons {
    Ok,
    OkCancel,
    /// OK とキャンセル。既定のボタンはキャンセル
    OkCancelDefaultCancel,
    YesNo,
    /// はいといいえ。既定のボタンはいいえ
    YesNoDefaultNo,
    YesNoCancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Question,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageResult {
    Ok,
    Yes,
    No,
    Cancel,
}

pub trait MessageBox {
    fn show(
        &self,
        owner: NativeWindow,
        kind: MessageKind,
        buttons: MessageButtons,
        title: &str,
        message: &str,
    ) -> Result<MessageResult>;

    /// 警告音を鳴らす(「見つかりません」のメッセージを出さない設定のとき)
    fn beep(&self);
}

/// 「一覧から1つ選ぶ + チェック」の小さなダイアログの指定(「文字コードの指定」)。
/// OK・キャンセルの2つのボタンを持つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceDialogSpec {
    pub title: String,
    pub choice_label: String,
    pub options: Vec<String>,
    /// 最初に選ぶ番号
    pub selected: usize,
    pub check_label: String,
    pub checked: bool,
    /// 一覧の各値でのチェックの決まり(`options` と同じ長さ)。選び直したとき、最初の選択に戻したら最初の `checked` に戻す
    pub rules: Vec<CheckRule>,
    /// ボタンの文言(UI の言語に合わせる)
    pub ok_text: String,
    pub cancel_text: String,
}

/// `ChoiceDialogSpec` の結果(OK を押したとき)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChoiceDialogOutcome {
    pub choice: usize,
    pub checked: bool,
}

pub trait ChoiceDialog {
    /// ダイアログを表示する(モーダル)。キャンセル時は None。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_choice(
        &self,
        owner: NativeWindow,
        spec: &ChoiceDialogSpec,
    ) -> Result<Option<ChoiceDialogOutcome>>;
}

/// 外部変更通知ダイアログの指定。5 つのボタンを持ち、「閉じる」が既定ボタン(Esc も同じ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateDialogSpec {
    pub title: String,
    /// 上部の読み取り専用欄に表示するファイルパス
    pub path: String,
    /// 本文の 1 行目
    pub body: String,
    /// 本文の 2 行目(なければ空)
    pub note: String,
    /// ボタン文言(`UpdateChoice` の順: 再読込・閉じる・以後未編集で再読込・以後通知メッセージのみ・以後更新を監視しない。
    /// `&` がアクセスキー)
    pub buttons: [String; 5],
}

/// 外部変更通知ダイアログで選択された操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChoice {
    /// 再読み込みする
    Reload,
    /// 再読み込みしない
    Close,
    /// 再読み込みし、以後は未編集なら自動再読み込みする
    AutoReload,
    /// 再読み込みせず、以後は通知のみ行う
    NotifyOnly,
    /// 再読み込みせず、以後は監視しない
    Off,
}

pub trait UpdateDialog {
    /// ダイアログを表示する(`owner` をオーナーとするモーダル)。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_update(&self, owner: NativeWindow, spec: &UpdateDialogSpec) -> Result<UpdateChoice>;
}

/// 読み取り専用の複数行欄と 2 ボタン(コピー・閉じる)を持つダイアログの指定(ファイルのプロパティ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDialogSpec {
    pub title: String,
    /// 欄に表示する文字列(行は CRLF 区切り。欄幅で折り返し)
    pub body: String,
    /// 「コピー」ボタンの文言(`&` がアクセスキー)
    pub copy_text: String,
    /// 「閉じる」ボタンの文言(キャンセルボタン。既定ボタン・Esc・タイトルバーの閉じるを兼ねる)
    pub close_text: String,
}

/// `TextDialogSpec` のダイアログで押されたボタン
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDialogResult {
    /// 「コピー」(ダイアログは閉じる。クリップボードへのコピーは呼び出し側が行う)
    Copy,
    /// 「閉じる」
    Close,
}

pub trait TextDialog {
    /// ダイアログを表示する(`owner` をオーナーとするモーダル)。クリップボードには触れない。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_text(&self, owner: NativeWindow, spec: &TextDialogSpec) -> Result<TextDialogResult>;
}

/// 「一覧から 1 つ選んで、3 つのボタンのどれかで閉じる」ダイアログの指定(タイプ別設定一覧)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListDialogSpec {
    pub title: String,
    /// 一覧の上の見出し
    pub caption: String,
    pub items: Vec<String>,
    /// 最初に選ぶ番号
    pub selected: usize,
    /// 既定のボタン(選んだ項目の設定を変える)
    pub change_text: String,
    /// 選んだ項目をいまの文書だけに当てるボタン(空の文字なら、このボタンを出さない)
    pub apply_text: String,
    pub cancel_text: String,
    /// 押しても閉じないボタン(右の列の、キャンセルの下に並ぶ。`ListHandlers` が処理する)
    pub actions: Vec<ListActionButton>,
    /// 一覧の下に置くチェック(無しなら出さない)
    pub check: Option<ListCheck>,
    /// 右の列のボタンを広げる(ボタンの文言が長いとき)
    pub wide_buttons: bool,
    /// 一覧の下に置く、選んだ行についてのチェックとボタン(無しなら出さない。`ListHandlers::row` もあるときだけ出す)
    pub row_controls: Option<ListRowControls>,
}

/// 一覧の下に置くチェック
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListCheck {
    /// 文言(`&` がアクセスキー)
    pub text: String,
    /// 開いたときの値
    pub checked: bool,
}

/// 一覧の下に置く、選んだ行についてのチェック(いくつでも、縦に並べる)とボタン(その下)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRowControls {
    /// チェックの文言(上から。`&` がアクセスキー)
    pub checks: Vec<String>,
    /// ボタンの文言(`&` がアクセスキー)
    pub button_text: String,
}

/// 選んだ行についてのチェック 1 つの状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListRowCheck {
    /// チェックを押せる
    pub enabled: bool,
    /// チェックの入り切り
    pub checked: bool,
}

/// 選んだ行についてのチェックとボタンの、そのときの状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListRowState {
    /// チェックの状態(`ListRowControls::checks` と同じ並び)
    pub checks: Vec<ListRowCheck>,
    /// ボタンを押せる
    pub button_enabled: bool,
}

/// 選んだ行についてのチェックとボタンのために呼ぶ処理
pub struct ListRowHandlers<'a> {
    /// 行を選んだときの、チェックとボタンの状態
    pub state: &'a dyn Fn(usize) -> ListRowState,
    /// チェックが押された(引数は行・チェック番号(0 始まり)・変更後の値)。通知メッセージがあれば返す
    pub check: &'a dyn Fn(usize, usize, bool) -> Option<String>,
    /// ボタンが押された(引数は行)。通知メッセージがあれば返す
    pub button: &'a dyn Fn(usize) -> Option<String>,
}

/// 押してもダイアログを閉じないボタン 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListActionButton {
    pub text: String,
    /// ボタンの番号(`ListHandlers` に渡す)
    pub action: u32,
}

/// ボタンを押したあとの一覧
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListUpdate {
    pub items: Vec<String>,
    /// 選ぶ行
    pub selected: usize,
    /// `ListDialogSpec::actions` と同じ並びの、ボタンの使える・使えない
    pub enabled: Vec<bool>,
    /// 通知メッセージ(あればメッセージボックスで表示)
    pub message: Option<String>,
}

/// 一覧ダイアログの非クローズボタン用コールバック群
pub struct ListHandlers<'a> {
    /// ボタン押下時(引数はこのダイアログウィンドウ(子ダイアログのオーナー用)・ボタン番号・選択行)。
    /// 更新後の一覧状態を返す
    pub press: &'a dyn Fn(NativeWindow, u32, usize) -> ListUpdate,
    /// 押下前の確認メッセージ(あれば はい・いいえ で確認し、はい のときだけ `press` を呼ぶ)
    pub confirm: &'a dyn Fn(u32, usize) -> Option<String>,
    /// 行選択時のボタン有効・無効(`actions` と同じ並び)
    pub enabled: &'a dyn Fn(usize) -> Vec<bool>,
    /// 選択行に紐づくチェックとボタンの処理(`ListDialogSpec::row_controls` がある場合のみ使用)
    pub row: Option<&'a ListRowHandlers<'a>>,
}

/// コントロールコードのダイアログの 1 行
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlCodeRow {
    /// 表記の文字(`@`・`A`〜`Z`・`[`・`\`・`]`・`^`・`_`・`?`)。一覧にフォーカスがあるときこの文字を押すと、その行で決める
    pub key: char,
    /// 列の文字列: コード・表記・名前・説明
    pub cells: [String; 4],
}

/// コントロールコードのダイアログの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlCodeDialogSpec {
    pub title: String,
    /// 列の見出し(コード・表記・名前・説明)
    pub columns: [String; 4],
    pub rows: Vec<ControlCodeRow>,
    pub ok_text: String,
    pub cancel_text: String,
}

pub trait ControlCodeDialog {
    /// 一覧から 1 行選ぶダイアログ(モーダル)。選んだ行の番号を返し、キャンセルなら None。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_control_codes(
        &self,
        owner: NativeWindow,
        spec: &ControlCodeDialogSpec,
    ) -> Result<Option<usize>>;
}

/// 2 列の一覧から 1 行選ぶ、絞り込みの欄つきのダイアログの指定(コードページの選択)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickListDialogSpec {
    pub title: String,
    /// 絞り込みの欄のラベル(`&` がアクセスキー)
    pub filter_label: String,
    /// 列の見出し
    pub columns: [String; 2],
    /// 一覧の行(列ごとの文字)
    pub rows: Vec<[String; 2]>,
    /// 最初に選ぶ行(`rows` の番号)
    pub selected: usize,
    pub ok_text: String,
    pub cancel_text: String,
    /// OK とキャンセルのほかに置くボタン(OK とキャンセルの間に、この並びで置く。無しなら今までの形)
    pub buttons: Vec<PickListButton>,
}

/// OK・キャンセルのほかに置くボタン 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickListButton {
    /// 文言(`&` がアクセスキー)
    pub text: String,
    /// ボタンの番号(`PickListHandlers` と `PickListOutcome` で使う)
    pub action: u32,
    /// 押すとダイアログを閉じるか(偽なら、処理を呼んで一覧を作り直す)
    pub closes: bool,
}

/// 押してもダイアログを閉じないボタンを押したあとの一覧
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickListUpdate {
    /// 押したボタンの働きは、ダイアログを閉じて、押したボタンと選んでいた行を返すことにする
    /// (真のとき、ほかの欄は使わない。選んでいる行によって、閉じるかどうかが変わるボタンのため)
    pub close: bool,
    /// 一覧の行(列ごとの文字)。空になったら、ダイアログを閉じる(取り消しと同じ)
    pub rows: Vec<[String; 2]>,
    /// 選ぶ行(`rows` の番号)
    pub selected: usize,
    /// `PickListDialogSpec::buttons` と同じ並びの、ボタンの使える・使えない
    pub enabled: Vec<bool>,
    /// 通知メッセージ(あればメッセージボックスで表示)
    pub message: Option<String>,
}

/// ボタンつきの 2 列の一覧のダイアログが呼ぶ処理
pub struct PickListHandlers<'a> {
    /// 押しても閉じないボタンが押された(引数はボタンの番号と選んでいる行の番号)。変えたあとの一覧を返す
    pub press: &'a dyn Fn(u32, usize) -> PickListUpdate,
    /// 行を選んだときの、ボタンの使える・使えない(引数は選んだ行の番号。`buttons` と同じ並び)
    pub enabled: &'a dyn Fn(usize) -> Vec<bool>,
}

/// ボタンつきの 2 列の一覧のダイアログで、閉じたときの答え
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickListOutcome {
    /// 押した追加のボタンの番号。OK(既定のボタン・Enter・ダブルクリック)なら None
    pub button: Option<u32>,
    /// 選んでいた行の番号(そのとき一覧にあった行の番号)
    pub row: usize,
}

impl PickListDialogSpec {
    /// 絞り込みの欄の文字 `query` に合う行の番号(`rows` の番号。元の並びのまま)。
    /// どちらかの列に部分一致する行が残り、大文字小文字は区別しない。空(空白だけを含む)なら、すべての行
    pub fn filter(&self, query: &str) -> Vec<usize> {
        filter_cells(self.rows.iter().map(<[String; 2]>::as_slice), query)
    }
}

pub trait PickListDialog {
    /// 一覧から 1 行選ぶダイアログ(モーダル)。選んだ行の `rows` の番号を返し、キャンセルなら None。
    /// `spec.buttons` は使わない(置かない)。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_pick_list(
        &self,
        owner: NativeWindow,
        spec: &PickListDialogSpec,
    ) -> Result<Option<usize>>;

    /// `show_pick_list` に、`spec.buttons` のボタンを置いたもの。押しても閉じないボタンは `handlers` の処理で一覧を作り直し
    /// (絞り込みの欄の文字は残す)、押すと閉じるボタン・OK は、押したボタンと選んでいた行を返して閉じる。
    /// 取り消しなら None。モーダルのループを回すので、イベントの処理の中からは呼ばないこと
    fn show_pick_list_with(
        &self,
        owner: NativeWindow,
        spec: &PickListDialogSpec,
        handlers: &PickListHandlers<'_>,
    ) -> Result<Option<PickListOutcome>>;
}

/// ファイル内容比較のダイアログの入力の値(最初の値と、OK で返す値)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareDialogValues {
    /// 一覧で選んだ行(`CompareDialogSpec::items` の番号)
    pub selected: usize,
    /// 左右に表示
    pub side_by_side: bool,
}

/// ファイル内容比較のダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareDialogSpec {
    pub title: String,
    /// 編集中のファイルのフルパス(読むだけの欄)
    pub edit_path: String,
    /// 一覧の上の見出しと、「左右に表示」のチェックの文言
    pub label: String,
    pub side_by_side_label: String,
    /// 一覧の行(「番号 名前」)
    pub items: Vec<String>,
    pub ok_text: String,
    pub cancel_text: String,
    pub values: CompareDialogValues,
}

pub trait CompareDialog {
    /// ファイル内容比較のダイアログ(モーダル)。OK で入力の値を返し、キャンセルなら None。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_compare(
        &self,
        owner: NativeWindow,
        spec: &CompareDialogSpec,
    ) -> Result<Option<CompareDialogValues>>;
}

/// DIFF差分表示のダイアログの入力の値(最初の値と、OK で返す値)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffDialogValues {
    /// 比べる相手が外部ファイルか(偽なら、ほかの編集中のファイル)
    pub use_file: bool,
    /// 外部ファイルのパス
    pub file: String,
    /// 一覧で選んだ行(`DiffDialogSpec::items` の番号)
    pub selected: usize,
    /// チェック 5 つ: 大文字小文字の同一視・空白無視・空白変更無視・空白行無視・タブ空白変換
    pub options: [bool; 5],
    /// 編集中のファイルが旧ファイル(偽なら新ファイル)
    pub edit_is_old: bool,
    /// 次の差分(前の差分)へ移動時: 見つからないときにメッセージを表示
    pub show_message: bool,
    /// 次の差分(前の差分)へ移動時: 先頭(末尾)から再検索する
    pub wrap: bool,
    /// DIFF差分がないときにメッセージを表示
    pub notify_none: bool,
}

/// DIFF差分表示のダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffDialogSpec {
    pub title: String,
    /// 「編集中のファイル」の見出しと、読むだけの欄に出すフルパス
    pub edit_label: String,
    pub edit_path: String,
    /// 「比較するファイル」の枠・「外部ファイルを指定」のラジオ・「参照」のボタン・「他の編集中のファイル」のラジオ
    pub compare_group: String,
    pub file_radio: String,
    pub browse: String,
    pub open_radio: String,
    /// 一覧の行(「番号 名前」)。空なら、「他の編集中のファイル」のラジオと一覧を灰色にする
    pub items: Vec<String>,
    /// チェック 5 つの文言(`DiffDialogValues::options` と同じ並び)
    pub option_labels: [String; 5],
    /// 「編集中ファイルが...」の枠・「新ファイル」・「旧ファイル」
    pub side_group: String,
    pub new_file: String,
    pub old_file: String,
    /// 「次の差分(前の差分)へ移動時」の枠・2 つのチェック
    pub jump_group: String,
    pub show_message: String,
    pub wrap: String,
    /// 「DIFF差分がないときにメッセージを表示」
    pub notify_none: String,
    pub ok_text: String,
    pub cancel_text: String,
    /// 「参照」で出すファイルのダイアログの題・種類の名前(すべてのファイル)と、最初のフォルダー
    /// (入力欄のパスのフォルダーが先。無ければこれ)
    pub browse_title: String,
    pub browse_filter: String,
    pub browse_folder: Option<std::path::PathBuf>,
    pub values: DiffDialogValues,
}

pub trait DiffDialog {
    /// DIFF差分表示のダイアログ(モーダル)。OK で入力の値を返し、キャンセルなら None。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_diff(
        &self,
        owner: NativeWindow,
        spec: &DiffDialogSpec,
    ) -> Result<Option<DiffDialogValues>>;
}

/// 外部コマンドの実行のダイアログで選べる文字コードの数(並びは SJIS・UTF-16・UTF-8)
pub const EXEC_CHARSET_COUNT: usize = 3;

/// 外部コマンドの実行のダイアログの入力の値(最初の値と、OK で返す値)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecDialogValues {
    /// コマンドの欄
    pub command: String,
    /// 出力を受け取る
    pub capture: bool,
    /// 出力を受け取る文字コード(`ExecDialogSpec::charsets` の番号)
    pub capture_charset: usize,
    /// 出力を編集中の文書に入れる(偽ならアウトプットに出す。出力を受け取るときだけ使える)
    pub to_editor: bool,
    /// 標準入力に送る
    pub stdin: bool,
    /// 標準入力に送る文字コード(`ExecDialogSpec::charsets` の番号)
    pub stdin_charset: usize,
    /// 作業フォルダーを指定する
    pub use_dir: bool,
    /// 作業フォルダーの欄
    pub dir: String,
}

/// 外部コマンドの実行のダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecDialogSpec {
    pub title: String,
    /// 「コマンド」の見出しと、その下の書き方の文
    pub command_label: String,
    pub note: String,
    /// 「出力を受け取る」のチェックと、その下のラジオ 2 つ
    pub capture_label: String,
    pub to_output_label: String,
    pub to_editor_label: String,
    /// 「標準入力に送る」のチェック
    pub stdin_label: String,
    /// 「作業フォルダー」のチェック
    pub dir_label: String,
    /// 文字コードの選択の名前(`EXEC_CHARSET_COUNT` 個。値の番号と同じ並び)
    pub charsets: [String; EXEC_CHARSET_COUNT],
    /// コマンド・作業フォルダーの欄の履歴(新しい順)
    pub commands: Vec<String>,
    pub dirs: Vec<String>,
    pub ok_text: String,
    pub cancel_text: String,
    /// コマンドの「...」(実行ファイルを選ぶ)のダイアログの題・種類(先頭が既定)と、最初のフォルダー
    pub browse_exe_title: String,
    pub browse_exe_filters: Vec<FileFilter>,
    pub browse_exe_folder: Option<std::path::PathBuf>,
    /// 作業フォルダーの「...」(フォルダーを選ぶ)のダイアログの題。最初のフォルダーは、欄にあるフォルダー、無ければ `browse_dir_folder`
    pub browse_dir_title: String,
    pub browse_dir_folder: Option<std::path::PathBuf>,
    pub values: ExecDialogValues,
}

pub trait ExecDialog {
    /// 外部コマンドの実行のダイアログ(モーダル)。OK で入力の値を返し、キャンセルなら None。
    /// 「実行」押下時に `check` がエラーメッセージを返したらメッセージボックスで表示して開いたままにする。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_exec(
        &self,
        owner: NativeWindow,
        spec: &ExecDialogSpec,
        check: &dyn Fn(&ExecDialogValues) -> Option<String>,
    ) -> Result<Option<ExecDialogValues>>;
}

/// 一覧のダイアログの閉じ方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListAction {
    /// 設定変更のボタン
    Change,
    /// 一時適用のボタン、または一覧のダブルクリック
    Apply,
}

/// 一覧のダイアログの結果(キャンセルでないとき)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListDialogOutcome {
    pub action: ListAction,
    pub selected: usize,
    /// 閉じたときのチェックの値(チェックを置かなかったときは偽)
    pub checked: bool,
}

pub trait ListDialog {
    /// ダイアログを出す(モーダル)。キャンセルされたら None。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
    fn show_list(
        &self,
        owner: NativeWindow,
        spec: &ListDialogSpec,
        handlers: &ListHandlers<'_>,
    ) -> Result<Option<ListDialogOutcome>>;
}

/// 名前入力ダイアログ(1 行入力・OK・キャンセル)の指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameDialogSpec {
    pub title: String,
    /// 欄の見出し(`&` がアクセスキー)
    pub label: String,
    /// 初期文字列
    pub initial: String,
    /// OK(既定ボタン)の文言
    pub ok_text: String,
    pub cancel_text: String,
}

pub trait NameDialog {
    /// 名前入力ダイアログ(モーダル)。OK 押下時に `check` がエラーメッセージを返したらメッセージボックスを表示して開いたままにする。
    /// OK なら入力文字列、キャンセルなら None。
    /// `owner` の値が 0 のときは現在の前面ウィンドウをオーナーにする(一覧ダイアログ内から呼ぶ際に前面へ重ねるため)。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_name(
        &self,
        owner: NativeWindow,
        spec: &NameDialogSpec,
        check: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<String>>;
}

/// フォントの選択(名前と大きさ)。名前は OS の一覧に出る名前(「ＭＳ ゴシック」など)
#[derive(Clone, Debug, PartialEq)]
pub struct FontChoice {
    pub face: String,
    /// 大きさ(ポイント)
    pub size_pt: f32,
}

impl FontChoice {
    /// 画面に出す文字列: 「ＭＳ ゴシック 11pt」「BIZ UDゴシック 10.5pt」
    pub fn display(&self) -> String {
        if self.size_pt.fract() == 0.0 {
            format!("{} {}pt", self.face, self.size_pt as i64)
        } else {
            format!("{} {:.1}pt", self.face, self.size_pt)
        }
    }
}

/// フォントの部品の「既定に戻す」ボタン
#[derive(Clone, Debug, PartialEq)]
pub struct FontReset {
    /// ボタンの文言
    pub label: String,
    /// 押したとき、表示と値になるフォント(指定なしのときに出すフォント)
    pub to: FontChoice,
}

/// OS 標準のフォント選択ダイアログ(「フォント設定...」)。
/// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
pub trait FontDialog {
    /// `current` を初期選択したダイアログを表示する。OK なら選択フォント、キャンセルなら None。
    /// 等幅フォントに限らない。下線・色などの装飾効果は表示しない
    fn choose(&self, owner: NativeWindow, current: &FontChoice) -> Result<Option<FontChoice>>;
}

/// 共通設定ダイアログのコントロール定義 1 つ
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsField {
    /// チェック
    Check { label: String, value: bool },
    /// 数字の入力欄と上下ボタン。`min`〜`max`(入力の検証は呼び出し側)。`unit` は上下ボタンの後ろに置く文字(空なら置かない)
    Number {
        label: String,
        value: i64,
        min: i64,
        max: i64,
        unit: String,
    },
    /// 選択肢(一覧から 1 つ)
    Choice {
        label: String,
        options: Vec<String>,
        selected: usize,
    },
    /// フォントの表示と、押すと `FontDialog` と同じダイアログを出すボタン。`reset` があれば、押すと指定なしの
    /// フォントに戻す「既定に戻す」のボタンを、選ぶボタンの隣に添える
    Font {
        label: String,
        button: String,
        current: FontChoice,
        reset: Option<FontReset>,
    },
    /// 文字の入力欄。`max_len` は入力できる文字数の上限(UTF-16 の単位)。ラベルが空なら、ラベルを出さず入力欄を枠の幅いっぱいに置く
    Text {
        label: String,
        value: String,
        max_len: usize,
    },
    /// キーを押して入れる欄: 見た目は文字の入力欄で、読み取りだけ。押したキーの組を `HotKey` の書き方(`Ctrl+Alt+Z`)で出す。
    /// 空の値(キーなし)のときは、欄に `none_text` を薄く出す。値は `SettingsValue::Text`(空は空の文字列)。
    /// 欄にフォーカスがあるとき、Tab・Enter・Esc のほかのキーは欄が受ける。読める組(`HotKey::parse` が読めるもの)を押すとその組になり、
    /// 読めない組は何も変えない。修飾なしの Backspace・Delete で空にする
    HotKey {
        label: String,
        value: String,
        none_text: String,
    },
    /// ファイル・フォルダーの参照: 入力欄と、押すと `FileDialog` で選ぶ「...」のボタン。選んだパスが入力欄に入る。
    /// ラベルが空なら、ラベルを出さない
    Path {
        label: String,
        value: String,
        kind: PathKind,
        /// 「...」で出す OS のダイアログの題
        title: String,
    },
    /// ラジオの組(排他の選択肢)。`label` は枠の中の小見出し(空なら出さない)。並べ方は幅に収まるかで決まる
    Radio {
        label: String,
        options: Vec<String>,
        selected: usize,
    },
    /// ボタン。押すと、ダイアログを閉じずに `SettingsDialog::show` の `on_button` を `action` つきで呼ぶ。値は無い。
    /// `confirm` があれば、先にその文をはい・いいえで確かめ、「はい」のときだけ呼ぶ
    /// `closes` なら、`on_button` を呼ばず、OK と同じに検証して、通れば値を返して閉じる(`SettingsAction::OkAnd(action)`)
    Button {
        label: String,
        action: u32,
        confirm: Option<String>,
        closes: bool,
    },
    /// 新しいファイルを書き出すボタン。押すと、ダイアログを閉じずに、呼び出し側が決めたフォルダーと名前で
    /// 保存のダイアログ(種類は `file`)を出し、選んだ先へ呼び出し側の口で書く。値は無い
    SaveFile {
        label: String,
        file: SettingsFileTexts,
    },
    /// 行を続けるチェック: 直前の部品も行を続けるチェックなら、枠の幅に収まる限りその右に並べる(収まらなければ次の行へ)。
    /// 並べ方以外は `Check` と同じ(値も `Check`)
    InlineCheck { label: String, value: bool },
    /// 読み取りだけの文字の欄(ラベルと、文字の入力欄と同じ形の欄)。文字は `SettingsPreview` が値の並びから作る。値は無い
    Preview { label: String },
    /// 読み取りだけの文の行: 枠の幅いっぱいに、幅で折り返して出す。ラベル・アクセスキー・フォーカスは持たず、値も無い
    Note { text: String },
    /// 一覧の編集: 列つきの一覧と、行の内容を編集する入力欄、挿入・追加・更新・削除・移動のボタン。
    /// 値は `SettingsValue::List`(行の並び。1 行は列ごとの文字)。`max_rows` は行の数の上限
    List {
        label: String,
        columns: Vec<ListColumn>,
        inputs: Vec<ListInput>,
        rows: Vec<Vec<String>>,
        buttons: ListButtons,
        max_rows: usize,
        /// 入力欄の下に出すインポート・エクスポート(None は出さない)
        exchange: Option<ExchangeButtons>,
    },
    /// 色の表: 「編集するテーマ」のコンボ・色の一覧・一覧の下にある部品(色分け/表示・太字・下線・色の見本 2 つ)・統一ボタン。
    /// 値は `SettingsValue::Colors`。`theme_labels` はライト・ダークの順の表示名
    Colors {
        theme_label: String,
        theme_labels: Vec<String>,
        edit: ColorsEdit,
        texts: ColorsTexts,
        /// 統一のボタンの下に出すインポート・エクスポート
        exchange: ExchangeButtons,
    },
    /// 強調キーワードのセットの編集(セット名のコンボ・語の一覧など)。値は `SettingsValue::KeywordSets`
    KeywordSets {
        sets: Vec<SetEdit>,
        /// 開いたとき選ぶセットの番号
        selected: usize,
        limits: KeywordLimits,
        texts: KeywordTexts,
        /// 大小の区別のチェックの下に出すインポート・エクスポート
        exchange: ExchangeButtons,
    },
    /// キー割り当てページ全体: 対象・種別・機能一覧・修飾チェック・キー入力欄・キー一覧・ボタン・下部注記。
    /// 値は持たない(`SettingsValue::Unused`)。割り当ての複製は呼び出し側が保持し、`SettingsChecks::key_bindings` を呼ぶ
    KeyBindings { texts: KeyBindingsTexts },
    /// カスタムメニューページ全体: メニュー選択・名前・サブメニューチェック・機能一覧・項目一覧・ボタン・アクセスキー欄。
    /// 値は持たない(`SettingsValue::Unused`)。データの複製は呼び出し側が保持し、`SettingsChecks::custom_menus` を呼ぶ
    CustomMenus { texts: CustomMenusTexts },
    /// ツールバー編集コントロール: 種別・機能一覧・並び一覧・ボタン・説明行。
    /// 値は持たない(`SettingsValue::Unused`)。データの複製は呼び出し側が保持し、`SettingsChecks::toolbar` を呼ぶ
    ToolbarSet { texts: ToolbarPageTexts },
    /// メインメニューツリー編集コントロール: 種別・機能一覧・ツリー・名前とアクセスキー欄・ボタン。
    /// 値は持たない(`SettingsValue::Unused`)。データの複製は呼び出し側が保持し、`SettingsChecks::main_menu` を呼ぶ
    MainMenuTree { texts: MainMenuPageTexts },
    /// 強調キーワード選択: コンボボックス 1 つ(1 つ目のセット)と、10 個まで選択する子ダイアログを開くボタン。
    /// 値は `SettingsValue::KeywordNames`(選択セット名リスト、最大 10)。コンボ選択肢は「なし」(`none_text`)と `sets`
    KeywordPick {
        label: String,
        button: String,
        none_text: String,
        sets: Vec<String>,
        selected: Vec<String>,
        dialog: KeywordPickDialog,
    },
    /// 子ダイアログを開くボタン。押すと `spec` の単一ページダイアログを、このダイアログをオーナーとするモーダルで表示する。
    /// 子で「閉じる」を押して検証を通過すると、その値がこのコントロールの値(`SettingsValue::Sub`)になる。親の OK まで保存しない。
    /// 子の通し番号は子の中で 0 始まり。下段ボタンは `spec.ok_text` の 1 つだけ(`spec.cancel_text` を空にする)
    Sub {
        button: String,
        spec: Box<SettingsDialogSpec>,
    },
}

impl SettingsField {
    /// 何も変えずに OK を押したときの、この部品の値
    pub fn initial_value(&self) -> SettingsValue {
        match self {
            SettingsField::Check { value, .. } | SettingsField::InlineCheck { value, .. } => {
                SettingsValue::Check(*value)
            }
            SettingsField::Number { value, .. } => SettingsValue::Number(value.to_string()),
            SettingsField::Choice { selected, .. } | SettingsField::Radio { selected, .. } => {
                SettingsValue::Choice(*selected)
            }
            SettingsField::Font { current, .. } => SettingsValue::Font(current.clone()),
            SettingsField::Text { value, .. }
            | SettingsField::HotKey { value, .. }
            | SettingsField::Path { value, .. } => SettingsValue::Text(value.clone()),
            SettingsField::Button { .. }
            | SettingsField::SaveFile { .. }
            | SettingsField::Preview { .. }
            | SettingsField::Note { .. }
            | SettingsField::KeyBindings { .. }
            | SettingsField::CustomMenus { .. }
            | SettingsField::ToolbarSet { .. }
            | SettingsField::MainMenuTree { .. } => SettingsValue::Unused,
            SettingsField::List { rows, .. } => SettingsValue::List(rows.clone()),
            SettingsField::Colors { edit, .. } => SettingsValue::Colors(edit.clone()),
            SettingsField::KeywordSets { sets, .. } => SettingsValue::KeywordSets(sets.clone()),
            SettingsField::KeywordPick { selected, .. } => {
                SettingsValue::KeywordNames(selected.clone())
            }
            SettingsField::Sub { spec, .. } => SettingsValue::Sub(spec.initial_values()),
        }
    }

    /// この部品に値 `value` を入れた部品(子のダイアログを開き直すとき、前の編集を出すため)。
    /// 値の種類が合わない部品・値の無い部品・数字でない入力は、そのまま
    pub fn with_value(&self, value: &SettingsValue) -> SettingsField {
        let mut field = self.clone();
        match (&mut field, value) {
            (
                SettingsField::Check { value: v, .. } | SettingsField::InlineCheck { value: v, .. },
                SettingsValue::Check(b),
            ) => *v = *b,
            (SettingsField::Number { value: v, .. }, SettingsValue::Number(t)) => {
                if let Ok(n) = t.trim().parse() {
                    *v = n;
                }
            }
            (
                SettingsField::Choice { selected, .. } | SettingsField::Radio { selected, .. },
                SettingsValue::Choice(i),
            ) => *selected = *i,
            (SettingsField::Font { current, .. }, SettingsValue::Font(f)) => *current = f.clone(),
            (
                SettingsField::Text { value: v, .. }
                | SettingsField::HotKey { value: v, .. }
                | SettingsField::Path { value: v, .. },
                SettingsValue::Text(t),
            ) => v.clone_from(t),
            (SettingsField::List { rows, .. }, SettingsValue::List(r)) => rows.clone_from(r),
            (SettingsField::Sub { spec, .. }, SettingsValue::Sub(values)) => {
                **spec = spec.with_values(values);
            }
            _ => {}
        }
        field
    }
}

/// 参照で選ぶもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// ファイル(1 つ)
    File,
    /// フォルダー
    Folder,
    /// ヘルプのファイル(1 つ。種類は「ヘルプ」「すべて」)
    HelpFile,
    /// HTML ヘルプのファイル(1 つ。種類は「HTML ヘルプ」「すべて」)
    HtmlHelpFile,
}

/// 枠の列: 左
pub const COLUMN_LEFT: usize = 0;
/// 枠の列: 右
pub const COLUMN_RIGHT: usize = 1;
/// 枠の列: 全幅(左右の列の下の深い方の下に、2 列ぶんの幅で置く)
pub const COLUMN_FULL: usize = 2;

/// 見出し 1 つと、その下に並べる部品。題が空なら、見出しは出さず、部品だけを並べる
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsGroup {
    pub title: String,
    /// 左(`COLUMN_LEFT`)・右(`COLUMN_RIGHT`)・全幅(`COLUMN_FULL`)。ダイアログの並べ方には使わない
    pub column: usize,
    pub fields: Vec<SettingsField>,
}

/// ダイアログのページ(左の一覧の 1 行分)
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsPage {
    /// 左の一覧の文言とページの上の大きな見出し(ページが 1 つだけのときは出さないので使わない)
    pub title: String,
    pub groups: Vec<SettingsGroup>,
}

impl SettingsPage {
    /// 題の無いページ(ページが 1 つだけのダイアログ用)
    pub fn untitled(groups: Vec<SettingsGroup>) -> Self {
        Self {
            title: String::new(),
            groups,
        }
    }
}

/// 共通設定のダイアログの指定。部品の通し番号は、ページ並び・見出し並び・見出し内の並びのとおり、
/// ページをまたいで 0 から通す。ページが 1 つのときは、左の一覧と検索欄を出さない
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDialogSpec {
    pub title: String,
    pub pages: Vec<SettingsPage>,
    /// 検索欄が空のときに薄く出す案内の文言
    pub search_hint: String,
    pub ok_text: String,
    pub cancel_text: String,
    /// 「設定ファイルを開く」のボタンの文言(空ならボタンを作らない)と、押せるか(設定を使わないときは灰色)
    pub open_file_text: String,
    pub open_file_enabled: bool,
    /// 下の段の左の、押すとメニューを出すボタン(「設定フォルダー」)。無ければ出さない
    pub footer_button: Option<SettingsFooterButton>,
    /// 下の段の右端の「ヘルプ」のボタンの文言(空ならボタンを作らない)
    pub help_text: String,
    /// 部品の使える・使えないの条件(条件の無い部品は、いつも使える)
    pub enables: Vec<EnableRule>,
    /// 開くページの番号。ダイアログは、開くときにこの値のページを出し、ページを切り替えるたびに今のページの番号を書き戻す
    /// (どの閉じ方でも、最後に見たページが呼び出し側に残る)。範囲の外なら最後のページ
    pub page: Rc<Cell<usize>>,
}

/// 下の段のボタン(ページの部品ではない)。押すと、ボタンの下に 2 項目のメニューを出し、選んだ項目の番号で
/// `on_button` を呼ぶ(ダイアログは閉じない)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFooterButton {
    pub text: String,
    /// 押せるか(灰色にするか)
    pub enabled: bool,
    /// 1 つ目の項目(開く)の文言と処理の番号
    pub open_text: String,
    pub action: u32,
    /// 2 つ目の項目(インポート・エクスポートの最初のフォルダーを戻す)の文言と処理の番号。
    /// 覚えているフォルダーが無いときは灰色
    pub reset_text: String,
    pub reset_action: u32,
}

impl SettingsDialogSpec {
    /// 左のページの一覧と検索欄を出すか(ページが 2 つ以上のときだけ)
    pub fn has_page_list(&self) -> bool {
        self.pages.len() > 1
    }

    /// 部品を通し番号の順(ページ → 見出し → 見出しの中)に並べたもの
    pub fn fields(&self) -> impl Iterator<Item = &SettingsField> {
        self.pages
            .iter()
            .flat_map(|p| p.groups.iter())
            .flat_map(|g| g.fields.iter())
    }

    /// 何も変えずに OK を押したときの値の並び(部品の通し番号の順)
    pub fn initial_values(&self) -> Vec<SettingsValue> {
        self.fields().map(SettingsField::initial_value).collect()
    }

    /// 部品の値を `values`(部品の通し番号の順)にした指定。数が合わないときは、足りない部品をそのままにする
    pub fn with_values(&self, values: &[SettingsValue]) -> SettingsDialogSpec {
        let mut spec = self.clone();
        let mut next = values.iter();
        for page in &mut spec.pages {
            for group in &mut page.groups {
                for field in &mut group.fields {
                    if let Some(v) = next.next() {
                        *field = field.with_value(v);
                    }
                }
            }
        }
        spec
    }
}

/// 部品の使える条件 1 つ。`usize` は条件の元になる部品の通し番号
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnableCond {
    /// チェックが入っている
    Checked(usize),
    /// チェックが入っていない
    Unchecked(usize),
    /// ラジオの組・選択肢の、選んでいる番号が集合の中にある
    Among(usize, Vec<usize>),
    /// 文字の入力欄・参照の入力欄が空でない(空白だけは空とみなす)
    NotEmpty(usize),
    /// いつも満たされない(その部品は、いつも使えない)
    Never,
}

impl EnableCond {
    fn holds(&self, values: &[SettingsValue]) -> bool {
        match self {
            EnableCond::Checked(n) => matches!(values.get(*n), Some(SettingsValue::Check(true))),
            EnableCond::Unchecked(n) => {
                matches!(values.get(*n), Some(SettingsValue::Check(false)))
            }
            EnableCond::Among(n, set) => {
                matches!(values.get(*n), Some(SettingsValue::Choice(i)) if set.contains(i))
            }
            EnableCond::NotEmpty(n) => {
                matches!(values.get(*n), Some(SettingsValue::Text(t)) if !t.trim().is_empty())
            }
            EnableCond::Never => false,
        }
    }
}

/// 部品 `field` は、`when` の条件がすべて満たされているときだけ使える
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnableRule {
    pub field: usize,
    pub when: Vec<EnableCond>,
}

/// 現在の値リストから、各コントロール(`count` 個)の有効・無効フラグを算出する(ルールなしは有効)
pub fn enabled_flags(count: usize, rules: &[EnableRule], values: &[SettingsValue]) -> Vec<bool> {
    let mut out = vec![true; count];
    for rule in rules {
        if let Some(flag) = out.get_mut(rule.field)
            && !rule.when.iter().all(|c| c.holds(values))
        {
            *flag = false;
        }
    }
    out
}

/// 部品の値(`SettingsField` と同じ並び・同じ種類)。数字の欄は、入力された文字列のまま
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsValue {
    Check(bool),
    Number(String),
    /// 選択肢・ラジオの組の、選んだ番号
    Choice(usize),
    Font(FontChoice),
    /// 文字の入力欄・参照の入力欄の文字列
    Text(String),
    /// 一覧の編集の行の並び
    List(Vec<Vec<String>>),
    /// 色の表の編集の状態
    Colors(ColorsEdit),
    /// 強調キーワードのセットの並び
    KeywordSets(Vec<SetEdit>),
    /// 強調キーワードの選択の、選んだセットの名前の並び
    KeywordNames(Vec<String>),
    /// 子のダイアログにある部品の値の並び(子の部品の通し番号順)
    Sub(Vec<SettingsValue>),
    /// 値を持たない部品(ボタン)。値の並びを部品の並びと同じにするために置く
    Unused,
}

/// 入力値が不正な場合の通知情報。OK 押下時、ダイアログが通知して `field` にフォーカスを移す
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsInvalid {
    /// 部品の通し番号
    pub field: usize,
    pub message: String,
    /// メッセージボックスの題
    pub title: String,
}

/// ダイアログの閉じ方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    /// OK
    Ok,
    /// 「設定ファイルを開く」(キャンセルと同じく設定は変えない)
    OpenFile,
    /// OK と同じに検証して値を返して閉じ、呼び出し側が数に応じて次の処理をする(`SettingsField::Button` の `closes`)
    OkAnd(u32),
}

/// ダイアログの結果
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsOutcome {
    pub action: SettingsAction,
    pub values: Vec<SettingsValue>,
}

/// OK 押下時の検証(`config` の定義で行う)。不正ならエラー情報を返す
pub type SettingsValidator<'a> = &'a dyn Fn(&[SettingsValue]) -> Option<SettingsInvalid>;

/// ボタン(`SettingsField::Button`)押下時の処理。引数はボタンの `action`。
/// 戻り値が Some なら、その文字列をメッセージボックスで通知する
pub type SettingsButtonHandler<'a> = &'a dyn Fn(u32) -> Option<String>;

/// 読み取りだけの文字欄(`SettingsField::Preview`)に出す文字を作る。引数は今の値の並びと、その欄の通し番号
pub type SettingsPreview<'a> = &'a dyn Fn(&[SettingsValue], usize) -> String;

/// 子ダイアログ(`SettingsField::Sub`)で「閉じる」を押したときの検証。引数は親での開くボタンの通し番号と子の値リスト。
/// 不正ならそのエラー情報(`SettingsInvalid::field` は子での通し番号)
pub type SettingsSubValidator<'a> = &'a dyn Fn(usize, &[SettingsValue]) -> Option<SettingsInvalid>;

/// 部品内で行う各種検査のまとめ(`SettingsDialog::show` の引数)
#[derive(Clone, Copy)]
pub struct SettingsChecks<'a> {
    /// 一覧編集で行に変換する際の検査
    pub row: SettingsRowCheck<'a>,
    /// 一覧編集で行を追加・更新する際の、既存行リストも参照する検査(`row` の前に実行)
    pub list: SettingsListCheck<'a>,
    /// 子ダイアログで「閉じる」を押した際の検証
    pub sub: SettingsSubValidator<'a>,
    /// キー割り当てコントロール(`SettingsField::KeyBindings`)用モデル。未使用時は None
    pub key_bindings: Option<&'a dyn KeyBindingsModel>,
    /// カスタムメニューコントロール(`SettingsField::CustomMenus`)用モデル。未使用時は None
    pub custom_menus: Option<&'a dyn CustomMenusModel>,
    /// ツールバーコントロール(`SettingsField::ToolbarSet`)用モデル。未使用時は None
    pub toolbar: Option<&'a dyn ToolbarPageModel>,
    /// メインメニューコントロール(`SettingsField::MainMenuTree`)用モデル。未使用時は None
    pub main_menu: Option<&'a dyn MainMenuPageModel>,
    /// インポート・エクスポートのファイルダイアログ共通ルールと、下部メニューの無効化判定。未使用時は None
    pub files: Option<&'a dyn ImportExportFiles>,
    /// コンポーネント保持値のインポート・エクスポート。ボタンがないダイアログでは None
    pub exchange: Option<&'a dyn PartExchange>,
}

impl SettingsChecks<'_> {
    /// 何も検査しない
    pub const NONE: SettingsChecks<'static> = SettingsChecks {
        row: &|_, _| None,
        list: &|_, _, _, _| None,
        sub: &|_, _| None,
        key_bindings: None,
        custom_menus: None,
        toolbar: None,
        main_menu: None,
        files: None,
        exchange: None,
    };
}

/// OS 標準の共通設定(簡易設定)ダイアログ(モーダル)。
/// イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
pub trait SettingsDialog {
    /// ダイアログを表示する。キャンセル時は None。OK 時は `validate` を通過するまで閉じない。
    /// ボタン押下時はダイアログを閉じずに `on_button` を呼ぶ。読み取り専用欄の文字は `preview` が生成する。
    /// 一覧編集の行検査と子ダイアログ(`SettingsField::Sub`)の検証は `checks` を使用する
    fn show(
        &self,
        owner: NativeWindow,
        spec: &SettingsDialogSpec,
        validate: SettingsValidator<'_>,
        on_button: SettingsButtonHandler<'_>,
        preview: SettingsPreview<'_>,
        checks: SettingsChecks<'_>,
    ) -> Result<Option<SettingsOutcome>>;
}

/// メニュー項目の左に表示するアイコン
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuIcon {
    /// アイコン用フォントの 1 文字
    Glyph(char),
    /// 差し替え画像
    Image(MenuImage),
}

/// メニュー項目の差し替え画像を描画時に取得するインターフェース。サイズ(表示倍率)と明暗は描画側が決める
pub trait IconSource: std::fmt::Debug {
    /// 一辺 `side` の枠に収まる画像(乗算済みアルファ形式)。`dark` はダークメニューか。
    /// 表示可能な画像が無ければ None
    fn image(&self, side: u32, dark: bool) -> Option<Arc<ImageBuf>>;
}

/// メニュー項目の差し替え画像
#[derive(Clone, Debug)]
pub struct MenuImage {
    pub source: Rc<dyn IconSource>,
    /// 画像を表示できない場合の代替アイコン文字(なければ None)
    pub fallback: Option<char>,
}

/// 画像ソースと代替アイコン文字が同じなら等しい
impl PartialEq for MenuImage {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(&self.source), Rc::as_ptr(&other.source))
            && self.fallback == other.fallback
    }
}

impl Eq for MenuImage {}

/// ポップアップメニューの項目
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopupItem {
    /// 表示する文字列(タブに続けて書いたものは、右にそろえて出る。キーの表示用)
    pub label: String,
    /// 印(チェック)を付けるか
    pub checked: bool,
    /// 選べるか(false なら灰色)
    pub enabled: bool,
    /// 区切りの線か(true なら `label` などは使わない。番号は他の項目と同じく並びの添字になる)
    pub separator: bool,
    /// 下の階層(Some なら、この項目は下の階層を開く項目で、自分は選べない。中身が空でもメニューは作る)
    pub children: Option<Vec<PopupItem>>,
    /// 項目の左に出す絵(無ければ None)
    pub icon: Option<MenuIcon>,
}

impl PopupItem {
    /// 選べる普通の項目
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            checked,
            enabled: true,
            separator: false,
            children: None,
            icon: None,
        }
    }

    /// 区切りの線
    pub fn separator() -> Self {
        Self {
            label: String::new(),
            checked: false,
            enabled: false,
            separator: true,
            children: None,
            icon: None,
        }
    }

    /// 項目の左に表示するアイコンを設定する(None なら非表示)
    pub fn icon(mut self, icon: Option<MenuIcon>) -> Self {
        self.icon = icon;
        self
    }

    /// 下の階層を持つ項目。中身が空なら灰色にする
    pub fn submenu(label: impl Into<String>, children: Vec<PopupItem>) -> Self {
        Self {
            label: label.into(),
            checked: false,
            enabled: !children.is_empty(),
            separator: false,
            children: Some(children),
            icon: None,
        }
    }

    /// 選べるか(灰色にするか)を決める
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// 項目の並びを、番号の順(深さ優先。下の階層を持つ項目のすぐ後に、その中身が続く)に平らにして並べる。
/// `PopupMenu::show` が返す番号は、この並びの添字
pub fn popup_flatten(items: &[PopupItem]) -> Vec<&PopupItem> {
    let mut out = Vec::new();
    for item in items {
        out.push(item);
        if let Some(children) = &item.children {
            out.extend(popup_flatten(children));
        }
    }
    out
}

/// OS 標準のポップアップメニュー(ステータスバーの改行コードの欄の右クリックなど)。
/// モーダルのループを回すので、イベントの処理の中からは呼ばないこと(app の `Notice` の流れで出す)
pub trait PopupMenu {
    /// `owner` のウィンドウの内側の座標 (`x`, `y`)(物理ピクセル)にメニューを出す。
    /// 選ばれた項目の番号(`popup_flatten` の並びの添字、0から。区切りの線も 1 つと数える。
    /// 下の階層がなければ `items` の添字と同じ)を返す。
    /// 選ばれなかった(外をクリックした、Esc)ときは None
    fn show(
        &self,
        owner: NativeWindow,
        items: &[PopupItem],
        x: i32,
        y: i32,
    ) -> Result<Option<usize>>;
}

/// メニューの項目の番号(app が決める。0 は使わない)
pub type MenuId = u32;

/// メニューバーの項目(文言は呼び出し側が決める。`&` の付いたアクセスキーを含めてよい)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    /// 選べる項目
    Item(MenuItem),
    /// 区切りの線
    Separator,
    /// 下の階層を持つ項目(メニューバーの一番上の並びは、すべてこれ)
    Submenu {
        label: String,
        entries: Vec<MenuEntry>,
    },
    /// 中身が実行時に変わる下の階層(最近使ったファイルなど)。中身は `MenuHost::set_dynamic` で渡す。
    /// 開くとき(`WM_INITMENUPOPUP`)に、渡されている中身で作り直す
    Dynamic { label: String, slot: DynamicSlot },
}

/// 実行時に中身が変わる下の階層の識別(app が決める)
pub type DynamicSlot = u32;

/// 実行時に変わる下の階層の項目 1 つ(文言は呼び出し側が決める。`&` の付いたアクセスキーを含めてよい)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicItem {
    pub id: MenuId,
    pub label: String,
    /// 選べるか(false なら灰色。「(なし)」の項目)
    pub enabled: bool,
    /// 印(チェック)を付けるか(いま開いているファイル)
    pub checked: bool,
    /// 区切りの線か(true なら、ほかの欄は使わない)
    pub separator: bool,
    /// 項目の左に出す絵(お気に入りの星。無ければ None)
    pub icon: Option<MenuIcon>,
}

impl DynamicItem {
    /// 区切りの線
    pub fn separator() -> Self {
        Self {
            id: 0,
            label: String::new(),
            enabled: false,
            checked: false,
            separator: true,
            icon: None,
        }
    }
}

/// 選べる項目
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: MenuId,
    pub label: String,
    /// 右にそろえて出すキーの表示(「Ctrl+S」など。無ければ None)
    pub shortcut: Option<String>,
    /// 項目の左に出す絵(無ければ None)
    pub icon: Option<MenuIcon>,
}

/// 項目の印
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuMark {
    /// 付けない
    #[default]
    None,
    /// チェックの印
    Check,
    /// ラジオの印(選ばれている 1 つだけに付ける)
    Radio,
}

/// メニューを開くときに当てる、1 項目の状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuItemState {
    /// 選べるか(false なら灰色)
    pub enabled: bool,
    pub mark: MenuMark,
}

impl Default for MenuItemState {
    fn default() -> Self {
        Self {
            enabled: true,
            mark: MenuMark::None,
        }
    }
}

/// メニュー全体の状態(灰色と印の一覧)。無い項目は「選べる・印なし」
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    items: std::collections::HashMap<MenuId, MenuItemState>,
    /// 文言を差し替える項目(状態によって文言が変わる項目)
    labels: std::collections::HashMap<MenuId, String>,
}

impl MenuState {
    pub fn set(&mut self, id: MenuId, state: MenuItemState) {
        self.items.insert(id, state);
    }

    /// 項目 `id` の文言を `label` に替える(アクセスキーの `&` を含む。右のキーの表示は変わらない)
    pub fn set_label(&mut self, id: MenuId, label: impl Into<String>) {
        self.labels.insert(id, label.into());
    }

    /// 差し替える文言(無ければ、メニューを作ったときのまま)
    pub fn label(&self, id: MenuId) -> Option<&str> {
        self.labels.get(&id).map(String::as_str)
    }

    pub fn get(&self, id: MenuId) -> MenuItemState {
        self.items.get(&id).copied().unwrap_or_default()
    }
}

/// OS が先に取るキーの、キー(修飾を除く)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsKeyBase {
    F4,
    F10,
}

/// OS が先に取るキー(キーと、押している修飾キー)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsKey {
    pub base: OsKeyBase,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// OS 標準のメニューバー。
/// メニューを開くときの灰色・印は、メニューの中のループから同期で当てるので、app が状態の変わるたびに先に渡しておく
/// (`set_state`)。選択された項目は、メニューを閉じたあとに `attach` で渡したコールバックで通知する
pub trait MenuHost {
    /// メニューバーを作る(まだウィンドウには付けない。ウィンドウを作るときに渡す)
    fn build(&self, bar: &[MenuEntry]) -> Result<NativeMenu>;

    /// `window`(作成時にメニューバーを渡したもの)のメニュー通知を受け取るよう登録する。
    /// `on_command` は項目選択時に UI スレッドから呼ばれるため軽量に保ち、イベント通知の送信に留めること
    fn attach(&self, window: NativeWindow, on_command: Box<dyn Fn(MenuId)>) -> Result<()>;

    /// メニューを開くときに当てる、灰色と印の状態を替える
    fn set_state(&self, state: MenuState);

    /// `window`(`attach` 済み)のメニューバーを、`bar` から再構築したものに取り替える(文言や並びを変更したいとき)。
    /// 並びは前と違ってよい。呼び出し側は項目番号の対応も同時に更新する。旧メニューで選択され、
    /// 未処理の通知は破棄する。動的サブメニューの識別子は新メニューのものへ切り替わる
    /// (渡しておいた項目は残る)。作れなかったときは、今のメニューのまま
    fn replace_menu(&self, window: NativeWindow, bar: &[MenuEntry]) -> Result<()>;

    /// `attach` したウィンドウのメニューバー(かウィンドウのメニュー)を開いていれば、閉じるように頼んで true。
    /// 閉じ終えるのは、呼び出しから戻ったあと
    fn close_menu(&self) -> bool {
        false
    }

    /// `MenuEntry::Dynamic` の下の階層 `slot` に出す項目を替える(次に開くときから)。
    /// 文字列は呼び出し側が作り、ここは並べるだけ
    fn set_dynamic(&self, slot: DynamicSlot, items: Vec<DynamicItem>);

    /// Alt+文字でメニューを開く(アクセスキー)のを許すか。パネルに入力が行くときは、パネルのアクセスキーを優先するため false にする。
    /// Alt を押して離すだけでメニューバーに移る動きは、これに関わらず Windows の標準のまま
    /// (ただし、Alt を押したままマウスやキーを使ったあとは移らない)
    fn set_mnemonics(&self, enabled: bool);

    /// 非アクティブウィンドウの本文クリックによる前面化フラグを残すか。有効にすると、クライアント領域への押下で
    /// ウィンドウがアクティブになった際にフラグが立つ(ウィンドウの挙動自体は変えない)。`take_activate_click` で取得する。
    /// 無効化時やフォーカス喪失時にフラグをクリアする
    fn set_mark_activate_click(&self, _enabled: bool) {}

    /// ウィンドウをアクティブ化した押下フラグを取り出す(取り出すとクリアされる)。立っていれば true
    fn take_activate_click(&self) -> bool {
        false
    }

    /// タイトルバー左アイコンのドラッグ時にファイルドラッグとして渡すファイル(なければ None。
    /// 動かさず離した場合は通常どおりウィンドウメニューを表示)。既存指定を上書きする
    fn set_drag_file(&self, _file: Option<PathBuf>) {}

    /// アプリが独自ショートカットに使う Alt+文字(大小区別なし。メニューバーに該当アクセスキーが無いもの)。
    /// 該当キー押下時に OS がメニュー未発見の警告音を鳴らすのを抑止する(キーイベントは通常どおり app へ届く)。
    /// 既存指定を上書きする
    fn set_app_alt_keys(&self, keys: &[char]);

    /// OS が優先的に処理するキー(Alt+F4 は終了、F10 はメニューバー/右クリックメニュー起動)のうち、
    /// `keys` に含まれる組み合わせを OS 既定処理に渡さず `on_key` へ渡す(キーリピートでは呼ばない)。
    /// `keys` 外の組み合わせは通常どおり OS 任せ。既存指定を上書きする
    fn set_os_keys(&self, keys: &[OsKey], on_key: Box<dyn Fn(OsKey)>);

    /// `UiTheme` の配色変更を `window` のメニューバーとシステムメニュー(タイトルバー右クリック)に反映する
    /// (ダーク時は自前描画、ライト時は OS 既定描画に戻す)
    fn apply_theme(&self, window: NativeWindow);

    /// IME 再変換に渡すキャレット周辺の文字列を更新する(なければ None)。変換キーからの再変換リクエストに
    /// この文字列で応答するため、app が編集・移動のたびに事前更新しておく
    fn set_reconvert_text(&self, _text: Option<ReconvertText>) {}

    /// 編集(E) ▸ 変換 の「再変換」: `window` の IME に `set_reconvert_text` の文字列で再変換を開始させる。
    /// 開始できた場合、IME が決定した再変換範囲(文字列内の UTF-16 位置と長さ)を返す
    fn start_reconvert(&self, _window: NativeWindow) -> Option<(usize, usize)> {
        None
    }

    /// IME 変換キーからの再変換で、IME が決定した範囲(UTF-16 位置と長さ)が届いていれば取り出す
    fn take_reconvert_target(&self) -> Option<(usize, usize)> {
        None
    }
}

/// IME 再変換に渡す文字列。`text` のうち `start` から `len`(ともに UTF-16 単位)が対象範囲。
/// `len` が 0 なら IME が `start` 位置の単語を自動決定する
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconvertText {
    pub text: String,
    pub start: usize,
    pub len: usize,
}

/// OS コントロール(メニュー・ツールチップ・アウトラインウィンドウ・各種ダイアログ)の配色。プロセスに 1 つ。
/// 自前描画領域(本文・パネル・ツールバー等)は `Palette` を直接受け取るため対象外
pub trait UiTheme {
    /// ダーク配色(`Some`)または OS 既定(`None`)を設定する。
    /// 表示中の各要素への反映は各 `apply_theme` で行う。以降に開くダイアログ・メニューへは自動適用される
    fn set_dark(&self, palette: Option<&Palette>);

    /// ウィンドウ背景色を設定する(リサイズ中に OS が塗りつぶす色)
    fn set_window_background(&self, window: NativeWindow, color: Color);
}

/// OS 標準のツールチップ(ツールバーのボタンの名前とキー)。
/// マウスが乗っている間に、OS の既定の待ち時間のあとで出る。ボタンを押したときなど、OS が自分で消す
pub trait Tooltip {
    /// `window` に付ける(ウィンドウを作ったあとに 1 回)
    fn attach(&self, window: NativeWindow) -> Result<()>;
    /// マウスが `area`(ウィンドウの内側の座標。物理ピクセル)に乗っている間に出す文字列を決める。
    /// `area` の外では出ない。前の指定は置き換わる
    fn show(&self, text: &str, area: Rect);
    /// 出さない状態にする(出ていれば消す)
    fn hide(&self);
    /// `UiTheme` の配色が変わったので、見た目を替える
    fn apply_theme(&self);
}

/// ファイルの ID(同じファイルかを、名前の違い・ハードリンク・リンクを越えて見分ける)。
/// ボリュームの番号と、ボリュームの中のファイルの番号(128 ビット。取れなければ 64 ビットを広げたもの)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    pub volume: u64,
    pub index: u128,
}

/// ファイルの状態(保存の手順の分岐に使う)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileInfo {
    pub read_only: bool,
    /// ハードリンクの数(2以上なら、置き換えるとリンクが切れる)
    pub hard_links: u32,
}

/// ディスクの上のファイルの印(最終更新日時・大きさ・読み取り専用の属性)。外部で書き換えられたかの見分けに使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    /// 最終更新日時(読めなければ None)
    pub modified: Option<std::time::SystemTime>,
    pub len: u64,
    /// 読み取り専用の属性
    pub read_only: bool,
}

impl DiskStamp {
    /// std のファイルの情報から作る
    pub fn from_metadata(m: &std::fs::Metadata) -> Self {
        Self {
            modified: m.modified().ok(),
            len: m.len(),
            read_only: m.permissions().readonly(),
        }
    }

    /// 本文が書き換えられたとみなす違いか(最終更新日時か大きさ。読み取り専用の属性だけの違いは含まない)
    pub fn content_differs(&self, other: &DiskStamp) -> bool {
        self.modified != other.modified || self.len != other.len
    }
}

/// 現地時刻(年月日時分秒)。バックアップの名前に使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalTime {
    /// 1970-01-01 00:00:00 からの秒数(その地方の時刻として読む)から作る
    pub fn from_unix_secs(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        // 日数から年月日を求める(閏年を含む暦の計算)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
        let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).unwrap_or(i32::MAX);
        Self {
            year,
            month,
            day,
            hour: (sod / 3_600) as u32,
            minute: (sod % 3_600 / 60) as u32,
            second: (sod % 60) as u32,
        }
    }

    /// `t` を UTC のまま読んだ時刻
    pub fn utc_of(t: std::time::SystemTime) -> Self {
        let secs = match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
        };
        Self::from_unix_secs(secs)
    }
}

/// 開いている間、ファイルを押さえる(排他制御)ときの、ほかのプロセスへの許し
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShareMode {
    /// 押さえない
    None,
    /// 読むことだけを許す(書き込み・消す・名前を変えるを禁止する)
    #[default]
    DenyWrite,
    /// 何も許さない(読むことも禁止する)
    DenyReadWrite,
}

/// ファイルの押さえ。持っている間、ファイルを開いたままにして、ほかのプロセスを制限する。捨てると閉じる
pub trait FileHold: Send + std::fmt::Debug {}

/// 外のプログラムを起動できなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchFailure {
    /// 利用者が管理者としての起動の確認を断った
    Cancelled,
    /// ファイルを開くアプリが登録されていない
    NoAssociation,
    /// ほかの失敗(理由の文)
    Failed(String),
}

/// 起動するプログラムの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    /// プログラム(実行ファイルの名前かパス)
    pub program: String,
    /// 引数(1 本の文字列。空なら無し)
    pub args: String,
    /// 今のフォルダー
    pub dir: PathBuf,
    /// 管理者として起動するか
    pub elevated: bool,
}

/// 保存の OS 依存部分
pub trait FileStore: Send + Sync {
    /// シンボリックリンク(ジャンクションを含む)なら実体のパスに解決する。リンクでなければそのまま
    fn resolve_link(&self, path: &Path) -> Result<PathBuf>;
    /// ファイルが無ければ None
    fn file_info(&self, path: &Path) -> Result<Option<FileInfo>>;
    /// ファイルを書き込み用に開けるか。書き込みの許しを求めて開き(作らない・切り詰めない・ほかの読み書きは許す)、
    /// すぐ閉じる。中身も日時も変えない。ほかのプロセスが書き込みを禁止している・アクセス権が無いなら false。
    /// ファイルが無ければ true(判断する材料が無い)。既定は std で開く
    fn can_write(&self, path: &Path) -> Result<bool> {
        match std::fs::OpenOptions::new().write(true).open(path) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(false),
            Err(e) => Err(crate::types::PlatformError(e.to_string())),
        }
    }
    /// ファイルを押さえる。読み書きの許しで開き、`mode` に応じてほかのプロセスを制限したまま開いておく。
    /// 押さえられなければ Err(ほかのプロセスが書き込み用に開いている、など)。既定は未対応
    fn hold(&self, path: &Path, mode: ShareMode) -> Result<Box<dyn FileHold>> {
        let _ = (path, mode);
        Err(crate::types::PlatformError("押さえに未対応".into()))
    }
    /// ファイルの印(属性だけを読む。ほかのプロセスが開いていても読める)。ファイルが無ければ None
    /// (既定は std のファイル情報)
    fn disk_stamp(&self, path: &Path) -> Result<Option<DiskStamp>> {
        match std::fs::metadata(path) {
            Ok(m) => Ok(Some(DiskStamp::from_metadata(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(crate::types::PlatformError(e.to_string())),
        }
    }
    /// ファイルの ID。ファイルが無い・取れないときは None(既定は取れない)
    fn file_id(&self, path: &Path) -> Result<Option<FileId>> {
        let _ = path;
        Ok(None)
    }
    /// `target` と同じフォルダに、隠し属性の一時ファイルを作る(烈風エディタのものと分かる名前)。
    /// 書き込みは呼び出し側が行い、閉じた後に `replace` を呼ぶ
    fn create_temp(&self, target: &Path) -> Result<(std::fs::File, PathBuf)>;
    /// 一時ファイルを `target` に置き換える。`target` があれば属性・アクセス権・作成日時を引き継ぐ。
    /// 無ければ名前を変える
    fn replace(&self, temp: &Path, target: &Path) -> Result<()>;
    /// 置き換えが使えないときのバックアップの置き場所
    fn backup_dir(&self) -> PathBuf;
    /// `path` のあるドライブが、リムーバブルのドライブか(取れないときは false。既定は false)
    fn is_removable(&self, path: &Path) -> bool {
        let _ = path;
        false
    }
    /// 時刻 `t` を現地時刻にする(既定は UTC のまま)
    fn local_time(&self, t: std::time::SystemTime) -> LocalTime {
        LocalTime::utc_of(t)
    }
    /// プロセス `pid` の起動時刻(OS の比較用値)。存在しない(終了済み)・取得不可の場合は None。
    /// 読み取りのみで対象プロセスには干渉しない。復元用書き出しの所有プロセス生存確認に使用。既定は None
    fn process_start(&self, pid: u32) -> Option<u64> {
        let _ = pid;
        None
    }
    /// ファイルをごみ箱へ送る(確認や画面は出さない)。送れなければ Err。既定は未対応
    fn recycle(&self, path: &Path) -> Result<()> {
        let _ = path;
        Err(crate::types::PlatformError("ごみ箱に未対応".into()))
    }
    /// ファイルのあるフォルダーをエクスプローラーで開き、そのファイルを選んだ形にする。既定は未対応
    fn reveal_file(&self, path: &Path) -> Result<()> {
        let _ = path;
        Err(crate::types::PlatformError(
            "ファイルの場所を開くに未対応".into(),
        ))
    }
    /// フォルダー `path` があるか(ファイルは数えない。既定は std で調べる)
    fn dir_exists(&self, path: &Path) -> bool {
        path.is_dir()
    }
    /// フォルダーの名前を `from` から `to` に変える(中身ごと。`to` がすでにあれば失敗する)。既定は未対応
    fn rename_dir(&self, from: &Path, to: &Path) -> Result<()> {
        let _ = (from, to);
        Err(crate::types::PlatformError(
            "フォルダーの名前の変更に未対応".into(),
        ))
    }
    /// フォルダー `dir` をエクスプローラーで開く。既定は未対応
    fn open_folder(&self, dir: &Path) -> Result<()> {
        let _ = dir;
        Err(crate::types::PlatformError(
            "フォルダーを開くに未対応".into(),
        ))
    }
    /// ファイルを OS の関連付けで開く。既定は未対応
    fn open_with_default(&self, path: &Path) -> std::result::Result<(), LaunchFailure> {
        let _ = path;
        Err(LaunchFailure::Failed(UNSUPPORTED_LAUNCH.into()))
    }
    /// URL を OS に渡して開く(パスには直さない)。既定は未対応
    fn open_url(&self, url: &str) -> std::result::Result<(), LaunchFailure> {
        let _ = url;
        Err(LaunchFailure::Failed(UNSUPPORTED_LAUNCH.into()))
    }
    /// 手元の HTML のファイルを、ウェブページを見るのに使うブラウザーで開く(`.html` の関連付けより先に使う)。
    /// 既定は未対応
    fn open_in_browser(&self, path: &Path) -> std::result::Result<(), LaunchFailure> {
        let _ = path;
        Err(LaunchFailure::Failed(UNSUPPORTED_LAUNCH.into()))
    }
    /// プログラムを、引数と今のフォルダーを指定して起動する(管理者としてかも指定できる)。既定は未対応
    fn launch(&self, spec: &LaunchSpec) -> std::result::Result<(), LaunchFailure> {
        let _ = spec;
        Err(LaunchFailure::Failed(UNSUPPORTED_LAUNCH.into()))
    }
}

/// 外のプログラムの起動に未対応のときの理由
const UNSUPPORTED_LAUNCH: &str = "未対応";

/// 現在のユーザーの `Software\Classes`(`HKEY_CURRENT_USER\Software\Classes`)配下のみを読み書き・削除するインターフェース。
/// キー引数はそこからの相対パス(`\` 区切り)。空キーや `\` 始まりのキーは OS を呼ばず失敗とする。
/// 全ユーザー領域(`HKEY_LOCAL_MACHINE`・`HKEY_CLASSES_ROOT`)は扱わない
pub trait UserClasses: Send + Sync {
    /// 文字列値を読む(`name` が空なら既定値)。キー・値が存在しない(文字列以外)なら None
    fn read_text(&self, key: &str, name: &str) -> Result<Option<String>>;
    /// 値が存在するか(種類不問)
    fn has_value(&self, key: &str, name: &str) -> Result<bool>;
    /// キーが無ければ作成し、文字列値を書き込む(`name` が空なら既定値)
    fn write_text(&self, key: &str, name: &str, value: &str) -> Result<()>;
    /// キーが無ければ作成し、空の値(型 NONE・長さ 0)を書き込む
    fn write_empty(&self, key: &str, name: &str) -> Result<()>;
    /// キーをサブツリーごと削除する。存在しなければ何もしない(成功)
    fn delete_tree(&self, key: &str) -> Result<()>;
    /// 値を 1 つ削除する(`name` が空なら既定値)。キー・値が無ければ何もしない(成功)
    fn delete_value(&self, key: &str, name: &str) -> Result<()>;
    /// 関連付けの変更を OS に通知する
    fn notify_changed(&self);
    /// OS の既定のアプリ設定画面を開く
    fn open_default_apps(&self) -> Result<()>;
}

/// OS の設定の読み取り
pub trait SystemSettings {
    /// マウスホイール1目盛りで進む行数(OS の設定。0 は「1画面分」を表す設定で、呼び出し側が扱う)
    fn wheel_scroll_lines(&self) -> u32;
    /// キャレットの点滅の間隔(ミリ秒)。点滅しない設定なら None
    fn caret_blink_ms(&self) -> Option<u32>;
    /// ダブルクリックと見なす間隔(ミリ秒)
    fn double_click_ms(&self) -> u32;
    /// ウィンドウのアイコンの大きさ (小さいほう=タイトルバー, 大きいほう=タスクバー)。表示倍率 `scale`(1.0 = 100%)に合わせた OS の値
    fn window_icon_sizes(&self, scale: f64) -> (u32, u32);
    /// OS の UI の言語が日本語か(UI の言語の設定が「OS に従う」のとき、日本語か英語かを決める)
    fn ui_language_is_japanese(&self) -> bool;
    /// OS のアプリのモードがダークか。読めなければ None
    fn prefers_dark(&self) -> Option<bool>;
    /// 現在の現地時刻を `HH:MM:SS` で返す(ステータスバー表示・通知用)
    fn local_clock(&self) -> String;
    /// ドラッグを始めるまでに動かす距離(OS の値。物理ピクセルの幅・高さ)。表示スケール `scale`(1.0 = 100%)に合わせた値。
    /// 既定は 4 DIP
    fn drag_threshold(&self, scale: f64) -> (u32, u32) {
        let px = (4.0 * scale).round().max(1.0) as u32;
        (px, px)
    }
    /// OS の UI フォント(メッセージフォント)の名前とサイズ(ポイント)。取得できなければ None
    fn ui_font(&self) -> Option<FontChoice> {
        None
    }
}

/// マウスキャプチャ(ボタン押下中はウィンドウ外に出てもイベント通知を受け取る)
pub trait MouseCapture {
    fn capture(&self, window: NativeWindow);
    fn release(&self);
}

/// 主ウィンドウの操作(前に出す、操作できる・できないの切り替え)
pub trait MainWindowOps {
    /// ウィンドウを前に出して、入力先にする(最小化していれば元に戻す)。OS の「前に出す制限」で前に出せなかったときは、
    /// 何もしない。winit の `focus_window` のように、キー入力のふりを OS に送って前に出す方法は使わない
    /// (左 Alt の押下と離しが送られ、ウィンドウがメニューバーへ移ってしまうため)
    fn bring_to_front(&self, window: NativeWindow);

    /// ウィンドウを操作できる状態(`true`)・できない状態(`false`)にする
    /// (ほかのウィンドウがダイアログを出している間、操作できないとはっきり見せるため)
    fn set_enabled(&self, window: NativeWindow, enabled: bool);

    /// OS の更新領域と内部の再描画フラグをウィンドウ全体についてクリアする(モーダルダイアログに入る前に使用。
    /// 再描画要求が残ったままモーダルループに入ると、ループがアイドルにならずダイアログが表示されない)
    fn validate_window(&self, window: NativeWindow);

    /// ウィンドウを、ほかのアプリのウィンドウより手前に置く(`true`)・普通の重なりに戻す(`false`)。動かさず、前に出さない
    fn set_topmost(&self, window: NativeWindow, topmost: bool);

    /// `windows` を、`reference` のウィンドウがある画面の作業領域に、少しずつずらして重ねる。
    /// 最小化しているウィンドウは対象にしない(最大化しているものは、元に戻してから)
    fn cascade(&self, windows: &[NativeWindow], reference: NativeWindow);

    /// `windows` を、`reference` のウィンドウがある画面の作業領域に並べる。`stacked` なら上から下へ(横長に)、
    /// そうでなければ左から右へ(縦長に)。最小化しているウィンドウは対象にしない(最大化しているものは、元に戻してから)
    fn tile(&self, windows: &[NativeWindow], reference: NativeWindow, stacked: bool);

    /// 横の位置と幅はそのままで、上端と高さを、そのウィンドウがある画面の作業領域に合わせる(最大化していたら、元に戻してから)
    fn maximize_vertically(&self, window: NativeWindow);

    /// 縦の位置と高さはそのままで、左端と幅を、そのウィンドウがある画面の作業領域に合わせる(最大化していたら、元に戻してから)
    fn maximize_horizontally(&self, window: NativeWindow);

    /// 2 つのウィンドウを、`left` のウィンドウがある画面の作業領域の左半分(`left`)・右半分(`right`)に置く。
    /// 最小化・最大化は解く。ほかのウィンドウは動かさない。見えない枠(影)の分は補って、隙間と重なりが出ないようにする
    fn place_side_by_side(&self, left: NativeWindow, right: NativeWindow);

    /// 最小化する
    fn minimize(&self, window: NativeWindow);

    /// ウィンドウの IME に `plan` を当てる(`ime_plan` の結果。何も当てない計画のときは何もしない)
    fn apply_ime(&self, window: NativeWindow, plan: crate::ImePlan);

    /// ウィンドウの IME が開いている(オンの)か。IME が無い・文脈が取れないときは false。読むだけで、状態は変えない
    fn ime_open(&self, window: NativeWindow) -> bool;

    /// ウィンドウのアイコン(題の左・Alt+Tab)を、拡張子 `ext`(ドットなし)に OS が当てているアイコンにする。
    /// 引けなかったときは何もせず false
    fn set_window_file_icon(&self, window: NativeWindow, ext: &str) -> bool;

    /// ウィンドウの内側の大きさ(物理ピクセル。幅・高さ)。最大化していれば、元に戻したときの大きさ。
    /// 最小化しているとき・取れないときは None
    fn restored_inner_size(&self, window: NativeWindow) -> Option<(u32, u32)>;

    /// 主な画面の作業領域に、メニューバーつきの普通のウィンドウを置いたときの、内側の大きさの上限(物理ピクセル。幅・高さ)。
    /// `scale` はその画面の表示スケール(1.0 = 100%)。取れないときは None
    fn primary_inner_limit(&self, scale: f64) -> Option<(u32, u32)>;

    /// すべてのモニターの作業領域(タスクバーなどを除く。画面の座標)。取れなければ空
    fn monitor_work_areas(&self) -> Vec<Rect>;

    /// ウィンドウが見えているか(隠していない。最小化していても見えているとする)
    fn is_visible(&self, window: NativeWindow) -> bool;

    /// ウィンドウを隠す(タスクバーにも Alt+Tab にも出なくなる)
    fn hide(&self, window: NativeWindow);

    /// 隠しているウィンドウを、前に出さず、フォーカスも移さずに見せる
    fn show_inactive(&self, window: NativeWindow);

    /// ウィンドウが最小化しているか
    fn is_minimized(&self, window: NativeWindow) -> bool;

    /// `from` の外側位置・サイズ・最大化・復元時の位置とサイズを `to` へコピーする。
    /// 最大化状態に変更する際 `to` が表示状態になることがある(呼び出し側はこの後に `to` を前面化する)
    fn copy_frame(&self, from: NativeWindow, to: NativeWindow);

    /// OS のウィンドウの開く・閉じる・最小化・最大化のアニメーションを止める(`true`)・戻す(`false`)
    fn set_transitions_disabled(&self, window: NativeWindow, disabled: bool);

    /// 画面の点 (`x`, `y`)(物理ピクセル)にある、いちばん上の階層のウィンドウと、その内側の座標。
    /// このプロセスのウィンドウとは限らない(呼び出し側が、自分のウィンドウか確かめる)。無ければ None
    fn window_at(&self, x: i32, y: i32) -> Option<(NativeWindow, i32, i32)>;

    /// ウィンドウの内側の座標 (`x`, `y`) を、画面の座標にする
    fn client_to_screen(&self, window: NativeWindow, x: i32, y: i32) -> (i32, i32);

    /// 元に戻した形(最大化していれば、元に戻したときの大きさ)にして、内側の左上が画面の (`x`, `y`) に来るように置き、
    /// 見せる。大きさは変えない
    fn place_client_at(&self, window: NativeWindow, x: i32, y: i32);

    /// ウィンドウの外側(枠とタイトルを含む)の左上の位置(画面の座標)と大きさ(幅・高さ。物理ピクセル)を当てる。
    /// None の値は今のまま。前に出さず、見せも隠しもしない
    fn set_outer_rect(
        &self,
        window: NativeWindow,
        position: (Option<i32>, Option<i32>),
        size: (Option<u32>, Option<u32>),
    );
}

#[cfg(test)]
#[path = "../../../test/platform/unit/services/tests.rs"]
mod tests;
