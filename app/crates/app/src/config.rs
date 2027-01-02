//! 設定の値。設定ファイル(`reppuu-config` の `Settings`)から、アプリが使う形(`Prefs`)に直す。
//! 設定ファイルが無い・読めない項目は、`reppuu-config` の既定値になる。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use reppuu_config::{self as cfg, Key, Settings};
use reppuu_core::{
    BackupKind, BackupOptions, CharCode, DateBase, DateParts, Document, EolKind, IndentOptions,
    SmartIndent, WrapIndent, WrapRules, code_page_exists,
};
use reppuu_csv::{Delimiter, Quote};
use reppuu_platform::{DateTimeFormat, FontSpec, Palette, ShareMode, TextMeasurer, Theme};
use reppuu_search::tags::TagRange;
use reppuu_syntax::{Field, Highlighters, TypeTable};
use reppuu_view::{
    AmbiguousWidths, Columns, Guides, Separator, Symbols, TabMark, TabText, VerticalCols, strings,
};

use crate::tray::TrayPrefs;

/// 既定のフォントの候補(先頭から試す)。設定のフォント名の後ろに続けて試す。
/// ファミリー名は正式な名前の日本語名(全角の「ＭＳ ゴシック」)と英語名の両方を並べる
/// (半角の「MS ゴシック」では見つからない)
const FONT_FAMILIES: [&str; 4] = [
    "ＭＳ ゴシック",
    "MS Gothic",
    "BIZ UDゴシック",
    "BIZ UDGothic",
];

/// 設定ファイルに読めない箇所があったとき、通知に表示する最大行数(残りは「ほか N 件」)
pub const SETTINGS_PROBLEMS_SHOWN: usize = 5;

/// あいまい幅の文字の桁数の決め方(設定 `view.ambiguous_width`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmbiguousSetting {
    /// フォントに合わせる(既定)
    Font,
    /// すべて 1 桁
    Narrow,
    /// すべて 2 桁
    Wide,
}

/// テーマの選び方(設定 `ui.theme`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeSetting {
    /// OS のアプリのモードに従う(既定)
    Auto,
    Light,
    Dark,
}

impl ThemeSetting {
    /// 設定の値の名前から(大文字小文字は問わない)
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            cfg::THEME_AUTO => Some(Self::Auto),
            cfg::THEME_LIGHT => Some(Self::Light),
            cfg::THEME_DARK => Some(Self::Dark),
            _ => None,
        }
    }

    /// 実際に使うテーマ。`system_dark` は OS のアプリのモードがダークか
    pub fn resolve(self, system_dark: bool) -> Theme {
        match self {
            Self::Dark => Theme::Dark,
            Self::Auto if system_dark => Theme::Dark,
            Self::Light | Self::Auto => Theme::Light,
        }
    }
}

/// 「開く」「名前を付けて保存」のダイアログの最初のフォルダーの決め方(設定 `file.dialog_start`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogStart {
    /// 開いているファイルのフォルダー(既定)
    Current,
    /// 最近使ったフォルダーの先頭
    Recent,
    /// 設定で指定したフォルダー
    Fixed,
}

/// 設定 `search.tagfile_search`・`search.tagfile_search_keyword` の値から、読むタグファイルの範囲を決める
/// (知らない値は、既定の「当たりのあるタグファイルまで」)
pub(crate) fn tag_range_of(value: &str) -> TagRange {
    match value {
        cfg::TAGFILE_SEARCH_NONE => TagRange::None,
        cfg::TAGFILE_SEARCH_UNTIL_EXACT => TagRange::UntilExact,
        cfg::TAGFILE_SEARCH_ALL => TagRange::All,
        _ => TagRange::UntilFound,
    }
}

/// タブバーの設定(設定ファイルの `[tab_bar]`)
#[derive(Clone, Debug, PartialEq)]
pub struct TabPrefs {
    /// タブバーを出すか(メニューの切り替えでも変わる)
    pub show: bool,
    /// ウィンドウをまとめてグループ化するか
    pub group: bool,
    /// 最後のファイルを閉じたとき、(無題)の文書を残すか
    pub retain_empty: bool,
    /// ウィンドウの閉じるボタンで、今のタブだけを閉じるか
    pub close_one: bool,
    /// 外部から起動するとき、新しいウィンドウで開くか
    pub open_new_window: bool,
    pub icon: bool,
    pub same_width: bool,
    pub close_button: reppuu_ui::CloseButton,
    /// タブの一覧(右端の▼)を名前の順に並べるか
    pub sort_list: bool,
    pub multi_line: bool,
    /// 置く場所(上・下・右・左。右・左は縦に並べる)
    pub position: TabPosition,
    /// タブの上のホイールでタブを切り替えるか
    pub wheel: bool,
}

impl TabPrefs {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            show: s.bool(Key::TabBarShow),
            group: s.bool(Key::TabBarGroup),
            retain_empty: s.bool(Key::TabBarRetainEmpty),
            close_one: s.bool(Key::TabBarCloseOne),
            open_new_window: s.bool(Key::TabBarOpenNewWindow),
            icon: s.bool(Key::TabBarIcon),
            same_width: s.bool(Key::TabBarSameWidth),
            close_button: match s.text(Key::TabBarCloseButton) {
                cfg::TAB_CLOSE_ALWAYS => reppuu_ui::CloseButton::Always,
                cfg::TAB_CLOSE_AUTO => reppuu_ui::CloseButton::Auto,
                _ => reppuu_ui::CloseButton::None,
            },
            sort_list: s.bool(Key::TabBarSortList),
            multi_line: s.bool(Key::TabBarMultiLine),
            position: TabPosition::from_setting(s.text(Key::TabBarPosition)),
            wheel: s.bool(Key::TabBarWheel),
        }
    }
}

pub use reppuu_view::CaretStyle;

/// ホイールと組み合わせるキー・ボタン
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelKey {
    #[default]
    None,
    Middle,
    Side1,
    Side2,
    Ctrl,
    Shift,
}

impl WheelKey {
    fn from_name(name: &str) -> Self {
        match name {
            cfg::WHEEL_KEY_MIDDLE => WheelKey::Middle,
            cfg::WHEEL_KEY_SIDE1 => WheelKey::Side1,
            cfg::WHEEL_KEY_SIDE2 => WheelKey::Side2,
            cfg::WHEEL_KEY_CTRL => WheelKey::Ctrl,
            cfg::WHEEL_KEY_SHIFT => WheelKey::Shift,
            _ => WheelKey::None,
        }
    }
}

/// 起動時の位置・大きさの決め方
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaceMode {
    /// 指定しない(位置は OS 任せ、大きさは組み込みの大きさ)
    #[default]
    Default,
    /// 最後のものを引き継ぐ
    Last,
    /// 設定の値
    Custom,
}

impl PlaceMode {
    fn from_name(name: &str) -> Self {
        match name {
            cfg::WINDOW_MODE_LAST => PlaceMode::Last,
            cfg::WINDOW_MODE_CUSTOM => PlaceMode::Custom,
            _ => PlaceMode::Default,
        }
    }
}

/// 起動時のウィンドウの状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartState {
    #[default]
    Normal,
    Maximized,
}

/// ウィンドウの起動時の位置と大きさの設定(設定ファイルの `[window]`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPrefs {
    pub position_mode: PlaceMode,
    /// 直接指定の位置(画面の座標。物理ピクセル)
    pub x: i32,
    pub y: i32,
    pub size_mode: PlaceMode,
    pub state: StartState,
    /// 直接指定の大きさ(論理ピクセル)
    pub width: u32,
    pub height: u32,
}

/// ステータスバーの表示の設定(設定ファイルの `[status]`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusPrefs {
    pub unicode_sjis: bool,
    pub unicode_jis: bool,
    pub unicode_euc: bool,
    pub utf8_codepoint: bool,
    pub surrogate_codepoint: bool,
    pub selection_bytes: bool,
    pub column_by_char: bool,
}

impl StatusPrefs {
    /// 描画に渡すステータスバーの表示の設定
    pub fn options(self) -> reppuu_view::StatusOptions {
        reppuu_view::StatusOptions {
            code: reppuu_view::CodeValueOptions {
                unicode_sjis: self.unicode_sjis,
                unicode_jis: self.unicode_jis,
                unicode_euc: self.unicode_euc,
                utf8_codepoint: self.utf8_codepoint,
                surrogate_codepoint: self.surrogate_codepoint,
            },
            selection_bytes: self.selection_bytes,
            column_by_char: self.column_by_char,
        }
    }
}

/// タブバーを置く場所
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabPosition {
    #[default]
    Top,
    Bottom,
    Right,
    Left,
}

impl TabPosition {
    /// 設定の値(`tab_bar.position`)から。知らない値は上
    pub fn from_setting(text: &str) -> Self {
        match text {
            cfg::TAB_POSITION_BOTTOM => TabPosition::Bottom,
            cfg::TAB_POSITION_RIGHT => TabPosition::Right,
            cfg::TAB_POSITION_LEFT => TabPosition::Left,
            _ => TabPosition::Top,
        }
    }

    /// 縦に並べる(右・左)か
    pub fn is_vertical(self) -> bool {
        matches!(self, TabPosition::Right | TabPosition::Left)
    }
}

/// 題の書式の設定の値。空・長すぎる文字列のときは既定の書式
fn title_format(s: &Settings, key: Key, default: &str) -> String {
    let text = s.text(key);
    if text.trim().is_empty() || text.chars().count() > cfg::TITLE_FORMAT_MAX_CHARS {
        default.to_string()
    } else {
        text.to_string()
    }
}

/// アプリが使う設定の値
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// テーマの選び方と、ライト・ダークの色の表(設定ファイルの上書きを当てたもの)
    pub theme: ThemeSetting,
    pub palette_light: Palette,
    pub palette_dark: Palette,
    pub font_family: String,
    /// フォントの大きさ(pt)
    pub font_size_pt: f32,
    /// ツールバー・ステータスバーを出すか(メニューの切り替えでも変わる)
    pub toolbar: bool,
    pub status_bar: bool,
    /// タブバー
    pub tab: TabPrefs,
    /// 分割したペインの垂直スクロールの同期(`[split]`)
    pub sync_vscroll: bool,
    /// 分割したペインの水平スクロールの同期(`[split]`)
    pub sync_hscroll: bool,
    /// 縦スクロールの止まり方。true: 最後の行が上端に来るまでスクロールできる
    pub scroll_past_end: bool,
    pub ambiguous: AmbiguousSetting,
    /// タイプの表(組み込みに、タイプ別設定ファイルの内容を重ねたもの。照らす順)
    pub types: Arc<TypeTable>,
    /// タイプごとに効く値(`types` と同じ並び)
    pub views: Arc<Vec<TypeView>>,
    /// タイプごとの色分けルール(`types` と同じ並び。必要時に構築する)
    pub highlights: Arc<Highlighters>,
    /// NEL・LS・PS も改行として扱う文書用の色分けルール(`highlights` は CR・LF のみを改行とする文書用。
    /// 文書ごとに設定が異なるため両方を保持し、`highlights_for` で切り替える)
    pub highlights_unicode: Arc<Highlighters>,
    /// 開いたときに、前回のキャレットの位置へ戻すか
    pub restore_caret: bool,
    /// 開いたときに、前回のブックマークを戻すか
    pub restore_bookmarks: bool,
    /// 開いているファイルが外部で書き換えられたかを確かめるか
    pub watch_updates: bool,
    /// 開いている間のファイルの排他制御
    pub share_mode: ShareMode,
    /// 上書き禁止の間は、ビューモードと同じく編集を受け付けないか
    pub uneditable_if_unwritable: bool,
    /// 保存時のバックアップの指示(作らない設定なら None)
    pub backup: Option<BackupOptions>,
    /// 自動保存するか。間隔(分)
    pub autosave: bool,
    pub autosave_minutes: u32,
    /// 異常終了に備えて、変更のある文書を書き出すか
    pub recovery: bool,
    /// アウトライン解析で見出し記号とする文字と、番号付き見出しを検出するか
    pub outline_marks: String,
    pub outline_numbered: bool,
    /// アウトラインウィンドウで項目を選択した際、ウィンドウを閉じるか・本文にフォーカスを移すか
    pub outline_auto_close: bool,
    pub outline_focus_on_jump: bool,
    /// アウトラインウィンドウを名前順で並べるか・ブックマーク一覧で空行を無視するか・
    /// フローティングウィンドウの位置とサイズを記憶するか
    pub outline_sort_by_name: bool,
    pub outline_ignore_blank: bool,
    pub outline_remember_geometry: bool,
    /// 正規表現ライブラリ(外部 DLL)のパス(空なら EXE フォルダの既定ファイル)
    pub regex_library: String,
    /// MIGEMO の DLL パスと辞書フォルダのパス(空なら EXE フォルダの既定名)
    pub migemo_dll: String,
    pub migemo_dict: String,
    /// 共通設定の、外部ヘルプ・外部 HTML ヘルプ・ビューアを 1 つにするか
    pub help: crate::exthelp::HelpSetting,
    /// キーワードヘルプ説明枠のフォント(名前が空・サイズ 0 の項目はパネルのフォントを使用)
    pub keyword_help_font_face: String,
    pub keyword_help_font_size_pt: f32,
    /// キーワードヘルプを自動表示するか(true はキャレット位置の単語、false は選択文字列で検索)
    pub keyword_help_auto: bool,
    /// 最近使ったファイル・フォルダーを出す件数(0〜36。履歴には常に上限まで蓄える)
    pub history_max_files: usize,
    pub history_max_folders: usize,
    /// UI の言語の設定(`auto`・`ja`・`en`。次の起動から使う)
    pub language: String,
    /// 未選択時のコピー・切り取りで、キャレット行を対象とするか
    pub copy_no_selection: bool,
    /// 行モードでコピーした文字列をキャレット行の前に貼り付けるか
    pub line_mode_paste: bool,
    /// コピーしたら選択を外すか
    pub copy_deselect: bool,
    /// コピー・切り取りで、折り返しの位置に改行を付けるか
    pub copy_wrap_breaks: bool,
    /// 貼り付ける文字列の改行を、入力改行コードにそろえるか
    pub paste_convert_eol: bool,
    /// 日付・時刻の書式
    pub date_format: DateTimeFormat,
    pub time_format: DateTimeFormat,
    /// 引用符付きコピーで行の頭に付ける文字列
    pub quote: String,
    /// 矩形選択の移動後、選択状態をロックするか
    pub box_move_lock: bool,
    /// URL の上を修飾キーなしでクリックしたら、その URL を選ぶか
    pub select_url_on_click: bool,
    /// 単語単位・段落単位で移動するときに、両端に止まるか
    pub word_both_ends: bool,
    pub para_both_ends: bool,
    /// フリーカーソル
    pub free_cursor: bool,
    /// 単語補完の候補ウィンドウで確定に使うキー
    pub complete_enter: bool,
    pub complete_tab: bool,
    pub complete_right: bool,
    /// ドラッグ & ドロップ編集する・ドロップ元にする
    pub dnd_edit: bool,
    pub dnd_source: bool,
    /// 非アクティブウィンドウをクリックして前面化した際、そのクリックでキャレットを動かさないか
    pub no_move_on_activate: bool,
    /// キャレットが画面の端を越えたとき、一度にずらす行数
    pub scroll_lines: usize,
    /// 上書きモードで改行を置き換えないか
    pub overwrite_keep_eol: bool,
    /// 矩形選択への入力で、矩形の中身を先に消すか
    pub box_input_deletes: bool,
    /// ファイルダイアログの最初のフォルダー: 決め方と、指定のフォルダー
    pub dialog_start: DialogStart,
    pub dialog_folder: String,
    /// 外部変更を検知した後、書き込み完了を確認するため再チェックするまでの待機時間
    pub autoload_delay: Duration,
    /// 変更が無くても上書き保存するか
    pub save_unmodified: bool,
    /// 「名前を付けて保存」で、種類「ユーザー指定」を `*.*` にするか(無題の文書・名前のある文書)
    pub save_all_types_new: bool,
    pub save_all_types_existing: bool,
    /// 一度に開くファイル数の上限
    pub drop_max: usize,
    /// 自動判定の結果が前回の文字コードと違うとき確認するか
    pub ask_code_change: bool,
    /// 存在しないパスを開こうとしたとき通知するか
    pub warn_missing: bool,
    /// 検索語の初期値を、選択・カーソルの単語から取るか(偽は前回の検索語)
    pub search_default_from_cursor: bool,
    /// 検索の条件をすべてのウィンドウで共有するか
    pub search_share_conditions: bool,
    /// Grep の結果のウィンドウを閉じるとき確認するか
    pub grep_confirm_on_close: bool,
    /// Grep の結果を見つかるたびに出すか
    pub grep_realtime: bool,
    /// Grep の結果のウィンドウで、Enter・ダブルクリックでタグジャンプするか
    pub grep_tagjump_enter: bool,
    pub grep_tagjump_dblclick: bool,
    /// ダイレクトタグジャンプで、読むタグファイルの範囲
    pub tagfile_search: TagRange,
    /// キーワードを指定してタグジャンプで、読むタグファイルの範囲
    pub tagfile_search_keyword: TagRange,
    /// メニューのアクセスキーを必ず「(&X)」の形で出すか
    pub menu_access_key_parentheses: bool,
    pub caret_style: CaretStyle,
    /// 複数のウィンドウをまとめて閉じるとき確認するか
    pub confirm_close_multiple: bool,
    /// 終了するとき、開いているウィンドウがあれば確認するか
    pub confirm_exit: bool,
    /// タスクトレイの設定(アイコン・常駐・呼び出しのキー)
    pub tray: TrayPrefs,
    /// 滑らかなスクロール
    pub scroll_smooth: bool,
    /// ホイールと組み合わせて、ページ・横にスクロールするキー・ボタン
    pub wheel_page_key: WheelKey,
    pub wheel_hscroll_key: WheelKey,
    /// 水平スクロールバーを出すか
    pub hscrollbar: bool,
    /// メニューにアイコンを表示するか
    pub menu_icon: bool,
    /// ルーラーの高さ(論理ピクセル。0 は行の高さ)・ルーラーとテキストの隙間・行番号とテキストの隙間(論理ピクセル)
    pub ruler_height: u32,
    pub ruler_gap: u32,
    pub line_number_gap: u32,
    /// ウィンドウのタイトルの書式(アクティブ時・非アクティブ時)
    pub title_active: String,
    pub title_inactive: String,
    /// ツールバーのボタンを平らにするか・収まらないボタンを折り返すか・検索ボックスを出すか
    pub toolbar_flat: bool,
    pub toolbar_wrap: bool,
    pub toolbar_search_box: bool,
    /// ファンクションキーバーの表示(メニュー切り替えでも変更)・下配置(false は上)・1 グループのボタン数(1〜12)
    pub function_keys: bool,
    pub function_keys_bottom: bool,
    pub function_keys_group: usize,
    /// ミニマップを出すか(メニューの切り替えでも変わる)・幅(論理ピクセル。表示スケールを掛けて使う)
    pub minimap: bool,
    pub minimap_width: u32,
    /// タブの文字のフォントの名前(空は OS の画面の文字)・大きさ(ポイント。0 は OS の大きさ)
    pub tab_font_face: String,
    pub tab_font_size_pt: f32,
    /// タブの題の書式
    pub tab_title: String,
    pub status: StatusPrefs,
    /// 長いパスを省略するときの基準の幅(半角の桁数)。省略しないときは None
    pub path_ellipsis: Option<usize>,
    /// ファイル名の簡易表示の置換
    pub name_replace: Vec<cfg::NameRule>,
    pub window: WindowPrefs,
    /// ファイルのドロップで、今の文書を閉じてから開くか
    pub drop_close_open: bool,
    /// ファイルを開くとき、MIME で符号化されたヘッダーを文字に直すか
    pub decode_mime_header: bool,
    /// 大きいファイルを開くとき確認する大きさ(バイト)。確認しないときは None
    pub warn_large_bytes: Option<u64>,
    /// ファイルのダイアログを新しい形式で出すか
    pub vista_dialog: bool,
    /// 上書きで全角を半角に替えたとき、文字幅に合わせて空白を詰めるか
    pub overwrite_fill_space: bool,
    /// NEL・LS・PS を改行として扱うか(文書の新規作成・オープン時に文書へ引き継ぐ)
    pub unicode_eol: bool,
}

impl Prefs {
    /// 改行モードが `mode` の文書用の色分けルール
    pub fn highlights_for(&self, mode: reppuu_core::EolMode) -> &Arc<Highlighters> {
        match mode {
            reppuu_core::EolMode::Ascii => &self.highlights,
            reppuu_core::EolMode::Unicode => &self.highlights_unicode,
        }
    }

    /// 新しく作る・開く文書に持たせる、改行として見る範囲
    pub fn eol_mode(&self) -> reppuu_core::EolMode {
        if self.unicode_eol {
            reppuu_core::EolMode::Unicode
        } else {
            reppuu_core::EolMode::Ascii
        }
    }

    /// エディタの移動のふるまい
    pub fn move_options(&self) -> reppuu_core::MoveOptions {
        reppuu_core::MoveOptions {
            word_both_ends: self.word_both_ends,
            para_both_ends: self.para_both_ends,
            box_lock: self.box_move_lock,
            free_cursor: self.free_cursor,
        }
    }

    /// エディタの文字の入力のふるまい
    pub fn edit_options(&self) -> reppuu_core::EditOptions {
        reppuu_core::EditOptions {
            overwrite_keep_eol: self.overwrite_keep_eol,
            box_input_deletes: self.box_input_deletes,
            overwrite_fill_space: self.overwrite_fill_space,
        }
    }
}

/// 書式の設定(選び方と、カスタムの書式の文字列)から書式を作る
pub(crate) fn date_time_format(kind: &str, custom: &str) -> DateTimeFormat {
    if kind == cfg::FORMAT_CUSTOM {
        DateTimeFormat::Custom(custom.to_string())
    } else {
        DateTimeFormat::Standard
    }
}

/// タイプごとの実効値(タイプ別設定 → 共通設定ファイル → 組み込み既定値の順で解決)
#[derive(Clone, Debug, PartialEq)]
pub struct TypeView {
    pub tab_width: u32,
    /// 字下げ: タブを空白に置き換えるか・自動インデント・全角空白も字下げとみなすか
    pub indent: IndentOptions,
    /// 折り返しの方法(指定桁のときは、折り返し桁が入っている)
    pub wrap_mode: WrapMode,
    /// 指定桁で折り返すときの桁数
    pub wrap_column: u32,
    pub line_numbers: bool,
    /// 行番号の欄の最小桁数
    pub line_number_digits: usize,
    /// 行番号と本文の区切り
    pub line_number_separator: Separator,
    /// 文書読み込み時にインデントスタイルを自動判定し、その文書だけに適用するか
    pub detect_indent_style: bool,
    pub ruler: bool,
    /// 空白などの記号を出すか
    pub symbols: Symbols,
    /// 新規の文書の文字コード・BOM・改行コード
    pub new_code: CharCode,
    /// 文字コードの自動判別で、UTF-8 としても CESU-8 としても正しいファイルを CESU-8 とするか
    pub prefer_cesu8: bool,
    pub new_bom: bool,
    pub new_eol: EolKind,
    /// 保存時に改行コードの混在を確認するか
    pub confirm_mixed_eol: bool,
    pub cursor_line_underline: bool,
    pub cursor_line_background: bool,
    pub bracket_highlight: bool,
    /// 列の桁そろえ(テキストのまま、タブ・カンマの幅で列の始まりをそろえる)
    pub tsv_mode: TsvMode,
    /// CSV の区切り文字・囲み文字(None は自動判定)
    pub csv_delimiter: Option<Delimiter>,
    pub csv_quote: Option<Quote>,
    /// 列ごとに色分けするか
    pub csv_column_colors: bool,
    /// 表形式で、先頭のレコードを見出し行として固定するか
    pub csv_header: bool,
    /// 単語補完: 英大文字小文字を同一視する・編集中のファイルから探す・強調キーワードを含める・単語ファイル
    pub complete_ignore_case: bool,
    pub complete_from_file: bool,
    pub complete_keywords: bool,
    pub word_file: String,
    /// 起動時の IME の ON/OFF と入力モード
    pub ime_switch: reppuu_platform::ImeSwitch,
    pub ime_mode: reppuu_platform::ImeMode,
    /// ウィンドウのアイコンを、文書の拡張子のアイコンにするか
    pub doc_icon: bool,
    /// 折り返しルール(英文ワードラップ・禁則・ぶら下げ・インデント)
    pub wrap_rules: WrapRules,
    /// 句読点ぶら下げ用の右余白(3 桁)を確保するか(句読点ぶら下げが有効かつ「余白を取らない」が無効なとき)
    pub hang_margin: bool,
    /// 行番号の単位
    pub line_number_unit: LineNumberUnit,
    /// ミニマップに、今見ている範囲を塗るか
    pub show_minimap_view: bool,
    /// 背景画像のファイル(設定に書いたまま。前後の空白は除く。空なら出さない)
    pub background_image: String,
    /// 背景画像の配置・オフセット(論理ピクセル、右・下が正)・繰り返し(横・縦)・スクロール連動(横・縦)・不透明度(%)
    pub background_position: reppuu_view::BgPosition,
    pub background_offset: (i32, i32),
    pub background_repeat: (bool, bool),
    pub background_scroll: (bool, bool),
    pub background_opacity: u32,
    /// 本文の線と偶数行の背景色(指定桁縦線・カーソル位置縦線・ノート線・偶数行)
    pub guides: Guides,
    /// タイプ別のフォントを使うか・その名前と大きさ(ポイント)
    pub use_type_font: bool,
    pub type_font_face: String,
    pub type_font_size: f64,
    /// 文字の間隔・行の間隔(論理ピクセル)
    pub char_spacing: u32,
    pub line_spacing: u32,
    /// このタイプの外部ヘルプ・外部 HTML ヘルプ・ビューアを 1 つにするか(空のファイルは、共通設定のものを使う)
    pub help: crate::exthelp::HelpSetting,
    /// このタイプのキーワードヘルプの設定
    pub keyword_help: crate::keyhelp::KeywordHelpView,
}

/// TAB 表示の文字(正しくない書き方は、既定の文字にする)
fn tab_text_from(text: &str) -> TabText {
    if cfg::valid_tab_mark_text(text) {
        TabText::new(text)
    } else {
        TabText::new(cfg::TAB_MARK_TEXT_DEFAULT)
    }
}

/// コードページの番号 `number` の文字コード(`CharCode::from_code_page`)。範囲(1〜65535)の外は `None`。
/// 今の種類に読み替わる番号(932・1200・1201・1252・65001 など)はその種類を返し、
/// `CodePage(_)` になる番号は OS に無ければ `None`(起動引数の `-CODE=` と、新規の文書のコードページで共通)
pub(crate) fn code_from_page_number(number: i64) -> Option<CharCode> {
    let n = u16::try_from(number).ok().filter(|&n| n != 0)?;
    match CharCode::from_code_page(n) {
        CharCode::CodePage(_) if !code_page_exists(n) => None,
        code => Some(code),
    }
}

/// 新規の文書の文字コード。名前が `CP` のときは `code_page`(番号)のコードページで、
/// OS に無い番号なら既定の文字コード
fn new_code_from(name: &str, code_page: i64) -> CharCode {
    if name.eq_ignore_ascii_case(cfg::NEW_ENCODING_CODE_PAGE) {
        return code_from_page_number(code_page).unwrap_or(CharCode::DEFAULT);
    }
    CharCode::from_name(name).unwrap_or(CharCode::DEFAULT)
}

/// 行番号の単位(タイプ別設定の「行番号の単位」)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineNumberUnit {
    /// 改行ごと(論理行の最初の表示行にだけ出す)
    #[default]
    Logical,
    /// 折り返した行ごと
    Row,
}

/// タイプの値から折り返しルールを構築する。禁則はチェックが有効な場合のみ文字欄の内容を使う。
/// 行頭インデント合わせでは、インデントとみなす文字(全角空白・追加のインデント文字)もタイプの値から取る
fn wrap_rules_from(v: &cfg::TypeValues) -> WrapRules {
    let chars = |field: Field| -> Arc<[char]> { v.text(field).chars().collect() };
    let kinsoku = |on: Field, set: Field| v.bool(on).then(|| chars(set));
    WrapRules {
        word_wrap: v.bool(Field::WordWrap),
        kinsoku_head: kinsoku(Field::KinsokuHead, Field::KinsokuHeadChars),
        kinsoku_tail: kinsoku(Field::KinsokuTail, Field::KinsokuTailChars),
        hang_punct: v.bool(Field::HangPunctuation),
        hang_eol: v.bool(Field::HangEol),
        indent: match v.text(Field::WrapIndent) {
            cfg::WRAP_INDENT_TAB => WrapIndent::Tab,
            cfg::WRAP_INDENT_LINE_START => WrapIndent::LineStart {
                zenkaku_space: v.bool(Field::AutoIndentZenkakuSpace),
                chars: chars(Field::IndentChars),
            },
            _ => WrapIndent::None,
        },
    }
}

/// 列の桁そろえの方式(タイプ別設定の「TSV/CSV モード」)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TsvMode {
    /// そろえない
    #[default]
    Normal,
    /// タブをそろえる
    Tsv,
    /// カンマをそろえる
    Csv,
}

impl TypeView {
    pub fn from_values(v: &cfg::TypeValues, keyword_dicts: &[String]) -> Self {
        let tab_width = v.int(Field::TabWidth) as u32;
        let wrap_column = v.int(Field::WrapColumn) as u32;
        Self {
            tab_width,
            indent: IndentOptions {
                tab_width,
                replace_tabs: v.bool(Field::InsertSpaces),
                auto_indent: v.bool(Field::AutoIndent),
                zen_space: v.bool(Field::AutoIndentZenkakuSpace),
                smart: match v.text(Field::SmartIndent) {
                    cfg::SMART_INDENT_CPP => SmartIndent::Cpp,
                    _ => SmartIndent::None,
                },
                trim_on_newline: v.bool(Field::TrimOnNewline),
                extra_chars: v.text(Field::IndentChars).to_string(),
                smart_ignore_strings: v.bool(Field::SmartIndentIgnoreStrings),
                smart_ignore_comments: v.bool(Field::SmartIndentIgnoreComments),
                smart_split_undo: v.bool(Field::SmartIndentSplitUndo),
            },
            wrap_mode: match v.text(Field::WrapMode) {
                cfg::WRAP_COLUMN => WrapMode::Column(wrap_column),
                cfg::WRAP_WINDOW => WrapMode::Window,
                _ => WrapMode::None,
            },
            wrap_column,
            line_numbers: v.bool(Field::LineNumbers),
            line_number_digits: v.int(Field::LineNumberDigits).max(1) as usize,
            line_number_separator: match v.text(Field::LineNumberSeparator) {
                cfg::SEPARATOR_NONE => Separator::None,
                cfg::SEPARATOR_CHAR => {
                    let text = v.text(Field::LineNumberSeparatorChar);
                    Separator::Char(
                        text.chars()
                            .next()
                            .filter(|_| cfg::valid_separator_char(text))
                            .unwrap_or(':'),
                    )
                }
                _ => Separator::Line,
            },
            detect_indent_style: v.bool(Field::DetectIndentStyle),
            ruler: v.bool(Field::Ruler),
            symbols: Symbols {
                space: v.bool(Field::ShowSpace),
                tab: v.bool(Field::ShowTab),
                full_width_space: v.bool(Field::ShowZenkakuSpace),
                eol: v.bool(Field::ShowEol),
                eof: v.bool(Field::ShowEof),
                wrap_mark: v.bool(Field::ShowWrapMark),
                tab_mark: match v.text(Field::TabMark) {
                    cfg::TAB_MARK_SHORT_ARROW => TabMark::ShortArrow,
                    cfg::TAB_MARK_LONG_ARROW => TabMark::LongArrow,
                    _ => TabMark::Text,
                },
                tab_text: tab_text_from(v.text(Field::TabMarkText)),
                control_codes: v.bool(Field::ShowControlCodes),
            },
            guides: Guides {
                vertical: if v.bool(Field::ShowVerticalLines) {
                    // 書き方の誤りは、欄を空とみなす
                    VerticalCols::new(
                        &cfg::parse_vertical_lines(v.text(Field::VerticalLines))
                            .unwrap_or_default(),
                    )
                } else {
                    VerticalCols::default()
                },
                cursor_column: v.bool(Field::ShowCursorColumn),
                note_lines: v.bool(Field::ShowNoteLines),
                even_lines: v.bool(Field::ShowEvenLines),
            },
            use_type_font: v.bool(Field::UseTypeFont),
            type_font_face: v.text(Field::TypeFontFace).to_string(),
            type_font_size: v.float(Field::TypeFontSize),
            char_spacing: v.int(Field::CharSpacing).max(0) as u32,
            line_spacing: v.int(Field::LineSpacing).max(0) as u32,
            help: crate::exthelp::HelpSetting {
                ext_help: v.text(Field::ExtHelp).trim().to_string(),
                ext_html_help: v.text(Field::ExtHtmlHelp).trim().to_string(),
                html_single: v.bool(Field::HtmlHelpSingle),
            },
            keyword_help: crate::keyhelp::KeywordHelpView::from_values(v, keyword_dicts),
            new_code: new_code_from(v.text(Field::NewEncoding), v.int(Field::NewCodePage)),
            prefer_cesu8: v.bool(Field::PreferCesu8),
            new_bom: v.bool(Field::NewBom),
            new_eol: match v.text(Field::NewEol) {
                cfg::EOL_LF => EolKind::Lf,
                cfg::EOL_CR => EolKind::Cr,
                _ => EolKind::Crlf,
            },
            confirm_mixed_eol: v.bool(Field::ConfirmMixedEol),
            cursor_line_underline: v.bool(Field::CursorLineUnderline),
            cursor_line_background: v.bool(Field::CursorLineBackground),
            bracket_highlight: v.bool(Field::BracketHighlight),
            tsv_mode: match v.text(Field::TsvMode) {
                cfg::TSV_MODE_TSV => TsvMode::Tsv,
                cfg::TSV_MODE_CSV => TsvMode::Csv,
                _ => TsvMode::Normal,
            },
            csv_delimiter: match v.text(Field::CsvDelimiter) {
                cfg::CSV_DELIMITER_COMMA => Some(Delimiter::Comma),
                cfg::CSV_DELIMITER_TAB => Some(Delimiter::Tab),
                cfg::CSV_DELIMITER_SEMICOLON => Some(Delimiter::Semicolon),
                cfg::CSV_DELIMITER_BAR => Some(Delimiter::Bar),
                _ => None,
            },
            csv_quote: match v.text(Field::CsvQuote) {
                cfg::CSV_QUOTE_DOUBLE => Some(Quote::Double),
                cfg::CSV_QUOTE_SINGLE => Some(Quote::Single),
                cfg::CSV_QUOTE_NONE => Some(Quote::None),
                _ => None,
            },
            csv_column_colors: v.bool(Field::CsvColumnColors),
            csv_header: v.bool(Field::CsvHeader),
            complete_ignore_case: v.bool(Field::CompleteIgnoreCase),
            complete_from_file: v.bool(Field::CompleteFromFile),
            complete_keywords: v.bool(Field::CompleteKeywords),
            word_file: v.text(Field::WordFile).trim().to_string(),
            ime_switch: match v.text(Field::ImeSwitch) {
                cfg::IME_SWITCH_ON => reppuu_platform::ImeSwitch::On,
                cfg::IME_SWITCH_OFF => reppuu_platform::ImeSwitch::Off,
                _ => reppuu_platform::ImeSwitch::AsIs,
            },
            ime_mode: match v.text(Field::ImeState) {
                cfg::IME_STATE_FULL => reppuu_platform::ImeMode::Full,
                cfg::IME_STATE_FULL_HIRA => reppuu_platform::ImeMode::FullHira,
                cfg::IME_STATE_FULL_KATA => reppuu_platform::ImeMode::FullKata,
                cfg::IME_STATE_NO_CONV => reppuu_platform::ImeMode::NoConv,
                _ => reppuu_platform::ImeMode::Default,
            },
            doc_icon: v.bool(Field::DocIcon),
            wrap_rules: wrap_rules_from(v),
            hang_margin: v.bool(Field::HangPunctuation) && !v.bool(Field::HideHangingMargin),
            line_number_unit: match v.text(Field::LineNumberUnit) {
                cfg::LINE_NUMBER_UNIT_ROW => LineNumberUnit::Row,
                _ => LineNumberUnit::Logical,
            },
            show_minimap_view: v.bool(Field::ShowMinimapView),
            background_image: v.text(Field::BackgroundImage).trim().to_string(),
            background_position: reppuu_view::BgPosition::from_setting(
                v.text(Field::BackgroundPosition),
            ),
            background_offset: (
                v.int(Field::BackgroundOffsetX) as i32,
                v.int(Field::BackgroundOffsetY) as i32,
            ),
            background_repeat: (
                v.bool(Field::BackgroundRepeatX),
                v.bool(Field::BackgroundRepeatY),
            ),
            background_scroll: (
                v.bool(Field::BackgroundScrollX),
                v.bool(Field::BackgroundScrollY),
            ),
            background_opacity: v.int(Field::BackgroundOpacity).clamp(0, 100) as u32,
        }
    }

    /// 折り返しの方法のうち、桁が「タイプの折り返し桁を使う」(`WRAP_COLUMN_FROM_SETTINGS`)のものを、その桁にする
    pub fn resolve_wrap(&self, mode: WrapMode) -> WrapMode {
        match mode {
            WrapMode::Column(WRAP_COLUMN_FROM_SETTINGS) => WrapMode::Column(self.wrap_column),
            other => other,
        }
    }

    /// 新規の文書(このタイプの文字コード・BOM・改行コード)。BOM を付けられない文字コードでは付けない。
    /// 改行として見る範囲(`eol_mode`)は本文が持ち、作ったあとは変えられない
    pub fn new_document_with(
        &self,
        path: Option<PathBuf>,
        eol_mode: reppuu_core::EolMode,
    ) -> Document {
        let mut doc = Document::empty_with(path, eol_mode);
        doc.code = self.new_code;
        doc.bom = self.new_bom && self.new_code.bom_allowed();
        doc.input_eol = self.new_eol;
        doc
    }
}

impl Prefs {
    /// 組み込みのタイプだけで作る
    pub fn from_settings(s: &Settings) -> Self {
        Self::with_types(s, Arc::new(TypeTable::builtin()))
    }

    pub fn with_types(s: &Settings, types: Arc<TypeTable>) -> Self {
        let views = types
            .types()
            .iter()
            .map(|t| TypeView::from_values(&cfg::resolve_type(t, s), &t.keyword_help_dicts))
            .collect();
        Self {
            theme: ThemeSetting::from_name(s.text(Key::UiTheme)).unwrap_or(ThemeSetting::Auto),
            palette_light: s.palette(Theme::Light).clone(),
            palette_dark: s.palette(Theme::Dark).clone(),
            font_family: s.text(Key::FontFace).to_string(),
            font_size_pt: s.float(Key::FontSize) as f32,
            toolbar: s.bool(Key::ViewToolbar),
            status_bar: s.bool(Key::ViewStatusBar),
            tab: TabPrefs::from_settings(s),
            sync_vscroll: s.bool(Key::SplitSyncVscroll),
            sync_hscroll: s.bool(Key::SplitSyncHscroll),
            scroll_past_end: s.bool(Key::ViewScrollPastEnd),
            ambiguous: match s.text(Key::ViewAmbiguousWidth) {
                cfg::AMBIGUOUS_NARROW => AmbiguousSetting::Narrow,
                cfg::AMBIGUOUS_WIDE => AmbiguousSetting::Wide,
                _ => AmbiguousSetting::Font,
            },
            highlights: Arc::new(Highlighters::new(types.clone())),
            highlights_unicode: Arc::new(Highlighters::new_with(
                types.clone(),
                reppuu_core::EolMode::Unicode,
            )),
            types,
            views: Arc::new(views),
            restore_caret: s.bool(Key::FileRestoreCaret),
            restore_bookmarks: s.bool(Key::FileRestoreBookmarks),
            watch_updates: s.bool(Key::FileWatchUpdates),
            share_mode: match s.text(Key::FileShareMode) {
                cfg::SHARE_NONE => ShareMode::None,
                cfg::SHARE_DENY_READ_WRITE => ShareMode::DenyReadWrite,
                _ => ShareMode::DenyWrite,
            },
            uneditable_if_unwritable: s.bool(Key::FileUneditableIfUnwritable),
            backup: backup_options(s),
            autosave: s.bool(Key::FileAutosave),
            autosave_minutes: s.int(Key::FileAutosaveMinutes).clamp(1, 999) as u32,
            recovery: s.bool(Key::RecoveryEnabled),
            outline_marks: s.text(Key::OutlineHeadingMarks).to_string(),
            outline_numbered: s.bool(Key::OutlineNumberedHeadings),
            outline_auto_close: s.bool(Key::OutlineAutoClose),
            outline_focus_on_jump: s.bool(Key::OutlineFocusOnJump),
            outline_sort_by_name: s.text(Key::OutlineSort) == cfg::OUTLINE_SORT_NAME,
            outline_ignore_blank: s.bool(Key::OutlineIgnoreBlankBookmarks),
            outline_remember_geometry: s.bool(Key::OutlineRememberGeometry),
            regex_library: s.text(Key::SearchRegexLibrary).to_string(),
            migemo_dll: s.text(Key::MigemoDll).to_string(),
            migemo_dict: s.text(Key::MigemoDict).to_string(),
            help: crate::exthelp::HelpSetting {
                ext_help: s.text(Key::AssistExtHelp).trim().to_string(),
                ext_html_help: s.text(Key::AssistExtHtmlHelp).trim().to_string(),
                html_single: s.bool(Key::AssistHtmlHelpSingle),
            },
            keyword_help_font_face: s.text(Key::AssistKeywordHelpFontFace).trim().to_string(),
            keyword_help_font_size_pt: s.float(Key::AssistKeywordHelpFontSize) as f32,
            keyword_help_auto: s.bool(Key::AssistKeywordHelpAuto),
            history_max_files: s.int(Key::HistoryMaxFiles).max(0) as usize,
            history_max_folders: s.int(Key::HistoryMaxFolders).max(0) as usize,
            language: s.text(Key::UiLanguage).to_string(),
            copy_no_selection: s.bool(Key::EditCopyNoSelection),
            line_mode_paste: s.bool(Key::EditLineModePaste),
            copy_deselect: s.bool(Key::EditCopyDeselect),
            copy_wrap_breaks: s.bool(Key::EditCopyWrapBreaks),
            paste_convert_eol: s.bool(Key::EditPasteConvertEol),
            date_format: date_time_format(s.text(Key::FormatDateKind), s.text(Key::FormatDate)),
            time_format: date_time_format(s.text(Key::FormatTimeKind), s.text(Key::FormatTime)),
            quote: s.text(Key::FormatQuote).to_string(),
            box_move_lock: s.bool(Key::EditBoxMoveLock),
            select_url_on_click: s.bool(Key::EditSelectUrlOnClick),
            word_both_ends: s.bool(Key::GeneralWordBothEnds),
            para_both_ends: s.bool(Key::GeneralParaBothEnds),
            free_cursor: s.bool(Key::GeneralFreeCursor),
            complete_enter: s.bool(Key::CompleteEnter),
            complete_tab: s.bool(Key::CompleteTab),
            complete_right: s.bool(Key::CompleteRight),
            dnd_edit: s.bool(Key::EditDndEdit),
            dnd_source: s.bool(Key::EditDndSource),
            no_move_on_activate: s.bool(Key::GeneralNoMoveOnActivate),
            scroll_lines: s.int(Key::ScrollLines).max(1) as usize,
            overwrite_keep_eol: s.bool(Key::EditOverwriteKeepEol),
            box_input_deletes: s.bool(Key::EditBoxInputDeletes),
            dialog_start: match s.text(Key::FileDialogStart) {
                cfg::DIALOG_START_RECENT => DialogStart::Recent,
                cfg::DIALOG_START_FIXED => DialogStart::Fixed,
                _ => DialogStart::Current,
            },
            dialog_folder: s.text(Key::FileDialogFolder).to_string(),
            autoload_delay: Duration::from_secs(s.int(Key::FileAutoloadDelay).max(0) as u64),
            save_unmodified: s.bool(Key::FileSaveUnmodified),
            save_all_types_new: s.bool(Key::FileSaveAllTypesNew),
            save_all_types_existing: s.bool(Key::FileSaveAllTypesExisting),
            drop_max: s.int(Key::FileDropMax).max(1) as usize,
            ask_code_change: s.bool(Key::FileAskCodeChange),
            warn_missing: s.bool(Key::FileWarnMissing),
            search_default_from_cursor: s.bool(Key::SearchDefaultFromCursor),
            search_share_conditions: s.bool(Key::SearchShareConditions),
            grep_confirm_on_close: s.bool(Key::GrepConfirmOnClose),
            grep_realtime: s.bool(Key::GrepRealtime),
            grep_tagjump_enter: s.bool(Key::GrepTagjumpEnter),
            grep_tagjump_dblclick: s.bool(Key::GrepTagjumpDblclick),
            tagfile_search: tag_range_of(s.text(Key::SearchTagfileSearch)),
            tagfile_search_keyword: tag_range_of(s.text(Key::SearchTagfileSearchKeyword)),
            menu_access_key_parentheses: s.bool(Key::MenuAccessKeyParentheses),
            caret_style: match s.text(Key::GeneralCaretStyle) {
                cfg::CARET_STYLE_DOS => CaretStyle::Dos,
                _ => CaretStyle::Windows,
            },
            confirm_close_multiple: s.bool(Key::GeneralConfirmCloseMultiple),
            confirm_exit: s.bool(Key::GeneralConfirmExit),
            tray: TrayPrefs::from_settings(s),
            scroll_smooth: s.bool(Key::ScrollSmooth),
            wheel_page_key: WheelKey::from_name(s.text(Key::ScrollWheelPageKey)),
            wheel_hscroll_key: WheelKey::from_name(s.text(Key::ScrollWheelHscrollKey)),
            hscrollbar: s.bool(Key::ViewHscrollbar),
            menu_icon: s.bool(Key::ViewMenuIcon),
            ruler_height: s.int(Key::ViewRulerHeight).max(0) as u32,
            ruler_gap: s.int(Key::ViewRulerGap).max(0) as u32,
            line_number_gap: s.int(Key::ViewLineNumberGap).max(0) as u32,
            title_active: title_format(s, Key::ViewTitleActive, cfg::TITLE_FORMAT_DEFAULT),
            title_inactive: title_format(s, Key::ViewTitleInactive, cfg::TITLE_FORMAT_DEFAULT),
            toolbar_flat: s.bool(Key::ViewToolbarFlat),
            toolbar_wrap: s.bool(Key::ViewToolbarWrap),
            toolbar_search_box: s.bool(Key::ViewToolbarSearchBox),
            function_keys: s.bool(Key::ViewFunctionKeys),
            function_keys_bottom: s.text(Key::ViewFunctionKeysPosition) != cfg::FUNCTION_KEYS_TOP,
            function_keys_group: s
                .int(Key::ViewFunctionKeysGroup)
                .clamp(cfg::FUNCTION_KEYS_GROUP_MIN, cfg::FUNCTION_KEYS_GROUP_MAX)
                as usize,
            minimap: s.bool(Key::ViewMinimap),
            minimap_width: s
                .int(Key::ViewMinimapWidth)
                .clamp(cfg::MINIMAP_WIDTH_MIN, cfg::MINIMAP_WIDTH_MAX)
                as u32,
            tab_font_face: s.text(Key::TabBarFontFace).trim().to_string(),
            tab_font_size_pt: s.float(Key::TabBarFontSize) as f32,
            tab_title: title_format(s, Key::TabBarTitle, cfg::TAB_TITLE_FORMAT_DEFAULT),
            status: StatusPrefs {
                unicode_sjis: s.bool(Key::StatusUnicodeSjis),
                unicode_jis: s.bool(Key::StatusUnicodeJis),
                unicode_euc: s.bool(Key::StatusUnicodeEuc),
                utf8_codepoint: s.bool(Key::StatusUtf8Codepoint),
                surrogate_codepoint: s.bool(Key::StatusSurrogateCodepoint),
                selection_bytes: s.bool(Key::StatusSelectionBytes),
                column_by_char: s.bool(Key::StatusColumnByChar),
            },
            path_ellipsis: s
                .bool(Key::DisplayPathEllipsis)
                .then(|| s.int(Key::DisplayPathEllipsisChars).max(1) as usize),
            name_replace: s.name_replace().to_vec(),
            window: WindowPrefs {
                position_mode: PlaceMode::from_name(s.text(Key::WindowPositionMode)),
                x: s.int(Key::WindowX) as i32,
                y: s.int(Key::WindowY) as i32,
                size_mode: PlaceMode::from_name(s.text(Key::WindowSizeMode)),
                state: match s.text(Key::WindowState) {
                    cfg::WINDOW_STATE_MAXIMIZED => StartState::Maximized,
                    _ => StartState::Normal,
                },
                width: s.int(Key::WindowWidth).max(1) as u32,
                height: s.int(Key::WindowHeight).max(1) as u32,
            },
            drop_close_open: s.bool(Key::FileDropCloseOpen),
            decode_mime_header: s.bool(Key::FileDecodeMimeHeader),
            warn_large_bytes: s
                .bool(Key::FileWarnLarge)
                .then(|| s.int(Key::FileWarnLargeMb).max(1) as u64 * 1_048_576),
            vista_dialog: s.bool(Key::FileVistaDialog),
            overwrite_fill_space: s.bool(Key::EditOverwriteFillSpace),
            unicode_eol: s.bool(Key::EditUnicodeEol),
        }
    }

    /// タイプ `index` に効く値(番号が表の外なら「基本」)
    pub fn view(&self, index: usize) -> &TypeView {
        self.views.get(index).unwrap_or_else(|| &self.views[0])
    }

    /// 桁の数え方(タブ幅と、あいまい幅の決め方)。フォントごと・設定ごと・タイプごとに作る
    pub fn columns(&self, tab_width: u32, measurer: &dyn TextMeasurer, font: &FontSpec) -> Columns {
        let ambiguous = match self.ambiguous {
            AmbiguousSetting::Font => AmbiguousWidths::from_font(measurer, font),
            AmbiguousSetting::Narrow => AmbiguousWidths::narrow(),
            AmbiguousSetting::Wide => AmbiguousWidths::wide(),
        };
        Columns::new(tab_width, ambiguous)
    }
}

/// 設定からバックアップの指示を作る(作らない設定なら None)
fn backup_options(s: &Settings) -> Option<BackupOptions> {
    if !s.bool(Key::BackupEnabled) {
        return None;
    }
    let folder = s.text(Key::BackupFolder).trim();
    Some(BackupOptions {
        kind: match s.text(Key::BackupKind) {
            cfg::BACKUP_BAK => BackupKind::Bak,
            cfg::BACKUP_NUMBERED => BackupKind::Numbered,
            cfg::BACKUP_FORMAT => BackupKind::Format,
            _ => BackupKind::Date,
        },
        retain_extension: s.bool(Key::BackupRetainExtension),
        generations: s.int(Key::BackupGenerations).clamp(1, 99) as u32,
        date_base: match s.text(Key::BackupDateBase) {
            cfg::BACKUP_BASE_MODIFIED => DateBase::Modified,
            _ => DateBase::Save,
        },
        date_parts: DateParts::parse(s.text(Key::BackupDateParts)),
        format: s.text(Key::BackupFormat).to_string(),
        // 指定フォルダーを使う設定がオンで、フォルダー名があるときだけ、そのフォルダーに作る
        folder: (s.bool(Key::BackupUseFolder) && !folder.is_empty()).then(|| PathBuf::from(folder)),
        folder_removable_only: s.bool(Key::BackupFolderRemovableOnly),
        recycle: s.bool(Key::BackupRecycle),
        confirm: s.bool(Key::BackupConfirm),
    })
}

/// 問題 1 件の説明の行
fn problem_line(p: &cfg::Problem) -> String {
    match p.kind {
        cfg::ProblemKind::Unreadable => strings::settings_unreadable(p.line),
        cfg::ProblemKind::InvalidValue => strings::settings_invalid_value(p.line, &p.detail),
        cfg::ProblemKind::UnknownKey => strings::settings_unknown_key(p.line, &p.detail),
        cfg::ProblemKind::DuplicateKey => strings::settings_duplicate_key(p.line, &p.detail),
        cfg::ProblemKind::ReadFailed => strings::settings_read_failed(&p.detail),
        cfg::ProblemKind::InvalidText => cfg::trf(
            cfg::Id::LanguageFileInvalidText,
            &[&p.line.to_string(), &p.detail],
        ),
        cfg::ProblemKind::TooLarge => cfg::tr(cfg::Id::LanguageFileTooLarge).to_string(),
    }
}

/// 言語ファイルに関する通知文(ファイル欠如・読み込みエラー)。通知対象が無ければ空
pub fn language_notices(report: &cfg::LanguageReport) -> Vec<String> {
    let missing = report.missing.as_ref().map(|(name, path)| {
        cfg::trf(
            cfg::Id::LanguageFileMissing,
            &[name, &path.display().to_string()],
        )
    });
    let problems = report.problems.as_ref().and_then(|(path, problems)| {
        problem_text(cfg::tr(cfg::Id::LanguageFileProblemHead), path, problems)
    });
    missing.into_iter().chain(problems).collect()
}

/// 設定ファイルに読めない箇所があったときの通知文。先頭 `SETTINGS_PROBLEMS_SHOWN` 件と残りの件数を含める。
/// 未知のキーは通知しない(新しい版の設定ファイルを開いた際に毎回出ないよう配慮。ファイルには残る)。
/// 通知対象の問題が無ければ None
pub fn settings_problem_text(path: &Path, problems: &[cfg::Problem]) -> Option<String> {
    // タイプ別設定ファイルの問題は、ファイル名が分かる文言で通知する
    let head = if path.file_name().is_some_and(|n| n == cfg::TYPES_FILE) {
        strings::types_problem_head()
    } else {
        strings::settings_problem_head()
    };
    problem_text(head, path, problems)
}

/// 読めない箇所の通知文。見出し `head` とファイルパスに続けて問題の行を連結する
fn problem_text(head: &str, path: &Path, problems: &[cfg::Problem]) -> Option<String> {
    let shown: Vec<&cfg::Problem> = problems
        .iter()
        .filter(|p| p.kind != cfg::ProblemKind::UnknownKey)
        .collect();
    if shown.is_empty() {
        return None;
    }
    let mut text = format!("{head}\n{}\n", path.display());
    for p in shown.iter().take(SETTINGS_PROBLEMS_SHOWN) {
        text.push('\n');
        text.push_str(&problem_line(p));
    }
    if shown.len() > SETTINGS_PROBLEMS_SHOWN {
        text.push_str("\n\n");
        text.push_str(&strings::settings_more(
            shown.len() - SETTINGS_PROBLEMS_SHOWN,
        ));
    }
    Some(text)
}

impl Default for Prefs {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

/// 拡大縮小(Ctrl+ホイール)の大きさの並び(pt)。1段ずつ動く
pub const ZOOM_STEPS: [f32; 19] = [
    6.0, 7.0, 8.0, 9.0, 10.0, 10.5, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0, 32.0,
    36.0, 48.0, 72.0,
];

/// 今の大きさ `current`(pt)から、1段大きい(`up`)・小さい大きさ。端ではそのまま
pub fn zoom_step(current: f32, up: bool) -> f32 {
    const EPS: f32 = 0.01;
    if up {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > current + EPS)
            .unwrap_or(current)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < current - EPS)
            .unwrap_or(current)
    }
}

/// 設定の大きさ `base` と違うときの、倍率(%)。同じなら None(ステータスバーに出さない)
pub fn zoom_percent(current: f32, base: f32) -> Option<u32> {
    let pct = (current / base * 100.0).round() as u32;
    (pct != 100).then_some(pct)
}

#[cfg(test)]
#[path = "../../../test/app/unit/config/zoom_tests.rs"]
mod zoom_tests;

/// 折り返しの方法
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapMode {
    /// 折り返さない
    None,
    /// 指定桁で折り返す(桁数。10〜10240)
    Column(u32),
    /// 右端で折り返す(ウィンドウの幅から決まる桁)
    Window,
}

/// `WrapMode::Column` の桁がこの値のときは、設定の折り返し桁を使う(キーは設定を知らないため。
/// `Prefs::resolve_wrap` で設定の桁にする)
pub const WRAP_COLUMN_FROM_SETTINGS: u32 = 0;

/// 右端で折り返すときの右の余白の桁数: 改行の記号の 1 桁
pub const WRAP_MARGIN_COLS: u32 = 1;
/// 句読点をぶら下げるときの右余白の桁数: ぶら下げた全角句読点の 2 桁と改行記号の 1 桁
pub const WRAP_HANG_MARGIN_COLS: u32 = 3;

/// 右の余白の桁数(`hang_margin` は、句読点ぶら下げのための余白を取るか)
fn wrap_margin_cols(hang_margin: bool) -> u32 {
    if hang_margin {
        WRAP_HANG_MARGIN_COLS
    } else {
        WRAP_MARGIN_COLS
    }
}

/// 右端で折り返すときの折り返し桁: 本文の領域に完全に入る桁数から、右の余白の桁数(改行の記号の 1 桁。
/// `hang_margin` のときは句読点をぶら下げる分も)を引いた数(最小 10)
pub fn window_wrap_spec_with(visible_cols: u32, hang_margin: bool) -> reppuu_core::WrapSpec {
    reppuu_core::WrapSpec::cols(visible_cols.saturating_sub(wrap_margin_cols(hang_margin)))
}

/// 折り返し桁数の切り替えで、ウィンドウの幅の次に選ぶ桁(最大)
pub const WRAP_CYCLE_MAX_COLS: u32 = reppuu_core::WRAP_MAX_COLS;

/// 折り返し桁数の切り替え: 現在の折り返し `current`(桁は確定値)から次の桁数を求める。
/// 順は「ウィンドウ幅(`window_cols`) → 最大(10240) → タイプ別設定の値(`settings_cols`) → ウィンドウ幅 …」。
/// 指定桁がこの順のいずれかに一致する場合は、その位置(重複時は先頭側)から巡回し、現在の桁と異なる最初の値を返す。
/// 全要素が現在の桁と一致する場合はそのまま返す。折り返しなし・ウィンドウ幅・順に無い桁の場合はウィンドウ幅を返す。
/// 桁数は 10〜10240 に収める
pub fn next_wrap_column(current: WrapMode, window_cols: u32, settings_cols: u32) -> u32 {
    let fit = |cols: u32| {
        reppuu_core::WrapSpec::cols(cols)
            .width()
            .unwrap_or(reppuu_core::WRAP_MIN_COLS)
    };
    let order = [fit(window_cols), WRAP_CYCLE_MAX_COLS, fit(settings_cols)];
    match current {
        WrapMode::Column(cols) => order
            .iter()
            .position(|c| *c == cols)
            .map_or(order[0], |at| {
                (1..order.len())
                    .map(|step| order[(at + step) % order.len()])
                    .find(|next| *next != cols)
                    .unwrap_or(cols)
            }),
        WrapMode::None | WrapMode::Window => order[0],
    }
}

/// 折り返しの方法から決まる、横スクロールの範囲(桁)。
/// 指定桁は折り返し桁 + 1(改行の記号の分)、右端は横にスクロールしない(0)。
/// 折り返さないときは None(表示した行の最大の桁数から求める)。
/// 指定桁の範囲は、折り返し桁 + 右の余白(`hang_margin` のときは句読点をぶら下げる分も)
pub fn wrap_scroll_cols_with(
    mode: WrapMode,
    spec: reppuu_core::WrapSpec,
    hang_margin: bool,
) -> Option<u32> {
    match (mode, spec.width()) {
        (WrapMode::Column(_), Some(w)) => Some(w + wrap_margin_cols(hang_margin)),
        (WrapMode::Window, _) => Some(0),
        _ => None,
    }
}

/// 起動時のウィンドウの大きさ(論理ピクセル)
pub const INITIAL_WIDTH: f64 = 1000.0;
pub const INITIAL_HEIGHT: f64 = 700.0;

/// フォント指定を生成する(見つからない場合は次の候補を試す。重複名は先頭のみ残す)。
/// `view` でタイプ別フォントが有効かつ名前が指定されている場合は、そのフォントを先頭候補にする。
/// 候補順は「タイプ別フォント → 設定のフォント → 既定の候補」。
/// サイズはタイプ別フォント使用時は `type_font_size`(0 なら共通設定のサイズ)、それ以外は共通設定のサイズ
pub fn font_spec_for(prefs: &Prefs, view: Option<&TypeView>) -> FontSpec {
    let typed = view.filter(|v| v.use_type_font && !v.type_font_face.is_empty());
    let mut families: Vec<String> = Vec::new();
    for name in typed
        .map(|v| v.type_font_face.as_str())
        .into_iter()
        .chain(std::iter::once(prefs.font_family.as_str()))
        .chain(FONT_FAMILIES)
    {
        if !families.iter().any(|f| f == name) {
            families.push(name.to_string());
        }
    }
    let size_pt = match typed {
        Some(v) if v.type_font_size > 0.0 => v.type_font_size as f32,
        _ => prefs.font_size_pt,
    };
    FontSpec { families, size_pt }
}

#[cfg(test)]
#[path = "../../../test/app/unit/config/tests.rs"]
mod tests;
