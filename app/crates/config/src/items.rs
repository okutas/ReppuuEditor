//! 設定項目の定義。
//! キー・多言語表示名リソース ID・型・既定値・選択肢・値範囲を一元管理する。
//! 共通設定ダイアログおよびバリデーションは本定義を参照する。

use reppuu_platform::{HOTKEY_DEFAULT, HotKey};

use crate::lang::{Id, Lang, format_template, text as table_text};
use crate::langfile::valid_language_name;
use crate::toml::Value;

// ---- 値の範囲 ----

/// フォントサイズ(pt)。Ctrl+ホイール段階の両端と一致
pub const FONT_SIZE_MIN: f64 = 6.0;
pub const FONT_SIZE_MAX: f64 = 72.0;
/// タブ幅(桁)
pub const TAB_WIDTH_MIN: i64 = 1;
pub const TAB_WIDTH_MAX: i64 = 64;
/// 指定桁の折り返し桁数(core の `WRAP_MIN_COLS`・`WRAP_MAX_COLS` と一致)
pub const WRAP_COLUMN_MIN: i64 = 10;
pub const WRAP_COLUMN_MAX: i64 = 10240;
/// 履歴件数の上限
pub const HISTORY_MAX: i64 = 36;
/// 履歴ファイルに保存する 1 ファイルあたりのブックマーク数上限
pub const BOOKMARKS_PER_FILE_MAX: usize = 1000;
/// アウトライン解析で見出し記号とする文字の既定値
pub const OUTLINE_HEADING_MARKS: &str = "■□◆◇●○◎▲△▼▽★☆※§【［[";
/// アウトラインウィンドウの並び順の選択肢(設定ファイル値)
pub const OUTLINE_SORT_APPEARANCE: &str = "appearance";
pub const OUTLINE_SORT_NAME: &str = "name";
/// 検索履歴・置換後履歴の最大保持語数(それぞれ)
pub const WORD_HISTORY_MAX: usize = 20;
/// この文字数(`char` 数)以上の語は検索履歴・置換後履歴に保存しない
pub const WORD_HISTORY_LEN_LIMIT: usize = 260;

// ---- 選択肢(設定ファイル値) ----

pub const WRAP_NONE: &str = "none";
pub const WRAP_COLUMN: &str = "column";
pub const WRAP_WINDOW: &str = "window";
pub const TSV_MODE_NORMAL: &str = "normal";
pub const TSV_MODE_TSV: &str = "tsv";
pub const TSV_MODE_CSV: &str = "csv";
pub const CSV_AUTO: &str = "auto";
pub const CSV_DELIMITER_COMMA: &str = "comma";
pub const CSV_DELIMITER_TAB: &str = "tab";
pub const CSV_DELIMITER_SEMICOLON: &str = "semicolon";
pub const CSV_DELIMITER_BAR: &str = "bar";
pub const CSV_QUOTE_DOUBLE: &str = "double";
pub const CSV_QUOTE_SINGLE: &str = "single";
pub const CSV_QUOTE_NONE: &str = "none";
pub const AMBIGUOUS_FONT: &str = "font";
pub const AMBIGUOUS_NARROW: &str = "narrow";
pub const AMBIGUOUS_WIDE: &str = "wide";
pub const EOL_CRLF: &str = "CRLF";
pub const EOL_LF: &str = "LF";
pub const EOL_CR: &str = "CR";
pub const LANGUAGE_AUTO: &str = "auto";
pub use reppuu_lang::{LANGUAGE_EN, LANGUAGE_JA};
/// 表示言語の組み込み選択肢(ダイアログ表示順)
pub const LANGUAGE_CHOICES: [&str; 3] = [LANGUAGE_AUTO, LANGUAGE_JA, LANGUAGE_EN];
pub const SHARE_NONE: &str = "none";
pub const SHARE_DENY_WRITE: &str = "deny_write";
pub const SHARE_DENY_READ_WRITE: &str = "deny_read_write";
pub const BACKUP_BAK: &str = "bak";
pub const BACKUP_NUMBERED: &str = "numbered";
pub const BACKUP_DATE: &str = "date";
pub const BACKUP_FORMAT: &str = "format";
pub const BACKUP_BASE_SAVE: &str = "save";
pub const BACKUP_BASE_MODIFIED: &str = "modified";
/// 連番バックアップの世代数範囲(core の `GENERATIONS_MIN`・`GENERATIONS_MAX` と一致)
pub const BACKUP_GENERATIONS_MIN: i64 = 1;
pub const BACKUP_GENERATIONS_MAX: i64 = 99;
/// 自動保存間隔(分)の範囲(core の `AUTOSAVE_MINUTES_MIN`・`AUTOSAVE_MINUTES_MAX` と一致)
pub const AUTOSAVE_MINUTES_MIN: i64 = 1;
pub const AUTOSAVE_MINUTES_MAX: i64 = 999;
/// バックアップ書式の既定値
pub const BACKUP_FORMAT_DEFAULT: &str = ".\\$0_%Y%m%d.*";
pub const DIALOG_START_CURRENT: &str = "current";
pub const DIALOG_START_RECENT: &str = "recent";
pub const DIALOG_START_FIXED: &str = "fixed";
/// タグファイル検索範囲の選択肢(設定ファイル値)
pub const TAGFILE_SEARCH_NONE: &str = "none";
pub const TAGFILE_SEARCH_UNTIL_FOUND: &str = "until_found";
pub const TAGFILE_SEARCH_UNTIL_EXACT: &str = "until_exact";
pub const TAGFILE_SEARCH_ALL: &str = "all";
const TAGFILE_SEARCH_OPTIONS: &[&str] = &[
    TAGFILE_SEARCH_NONE,
    TAGFILE_SEARCH_UNTIL_FOUND,
    TAGFILE_SEARCH_UNTIL_EXACT,
    TAGFILE_SEARCH_ALL,
];
/// 一度に開くファイル数の範囲
pub const DROP_MAX_MIN: i64 = 1;
pub const DROP_MAX_MAX: i64 = 100;
/// 外部更新検出後、書き込み完了を確認するまでの待機秒数範囲
pub const AUTOLOAD_DELAY_MIN: i64 = 0;
pub const AUTOLOAD_DELAY_MAX: i64 = 60;
/// キャレットが画面端を越えたときのスクロール行数範囲
pub const SCROLL_LINES_MIN: i64 = 1;
pub const SCROLL_LINES_MAX: i64 = 100;
pub const TAB_CLOSE_NONE: &str = "none";
pub const TAB_CLOSE_ALWAYS: &str = "always";
pub const TAB_CLOSE_AUTO: &str = "auto";
pub const TAB_POSITION_TOP: &str = "top";
pub const TAB_POSITION_BOTTOM: &str = "bottom";
pub const TAB_POSITION_RIGHT: &str = "right";
pub const TAB_POSITION_LEFT: &str = "left";
/// ファンクションキーバーの配置位置
pub const FUNCTION_KEYS_TOP: &str = "top";
pub const FUNCTION_KEYS_BOTTOM: &str = "bottom";
/// ファンクションキーバーのグループ単位ボタン数の範囲(キー総数は 12)
pub const FUNCTION_KEYS_GROUP_MIN: i64 = 1;
pub const FUNCTION_KEYS_GROUP_MAX: i64 = 12;
/// ファンクションキーバーのグループ単位ボタン数の既定値
pub const FUNCTION_KEYS_GROUP_DEFAULT: i64 = 4;
/// ミニマップ幅(論理ピクセル)の範囲と既定値
pub const MINIMAP_WIDTH_MIN: i64 = 40;
pub const MINIMAP_WIDTH_MAX: i64 = 400;
pub const MINIMAP_WIDTH_DEFAULT: i64 = 150;
/// キャレットの形
pub const CARET_STYLE_WINDOWS: &str = "windows";
pub const CARET_STYLE_DOS: &str = "dos";
/// ホイールと組み合わせるキー・ボタン
pub const WHEEL_KEY_NONE: &str = "none";
pub const WHEEL_KEY_MIDDLE: &str = "middle";
pub const WHEEL_KEY_SIDE1: &str = "side1";
pub const WHEEL_KEY_SIDE2: &str = "side2";
pub const WHEEL_KEY_CTRL: &str = "ctrl";
pub const WHEEL_KEY_SHIFT: &str = "shift";
/// 起動時ウィンドウ位置・サイズの決定方式
pub const WINDOW_MODE_DEFAULT: &str = "default";
pub const WINDOW_MODE_LAST: &str = "last";
pub const WINDOW_MODE_CUSTOM: &str = "custom";
/// 起動時ウィンドウ状態
pub const WINDOW_STATE_NORMAL: &str = "normal";
pub const WINDOW_STATE_MAXIMIZED: &str = "maximized";
/// 直接指定の位置(物理ピクセル)・サイズ(論理ピクセル)の範囲
pub const WINDOW_POS_MIN: i64 = -32768;
pub const WINDOW_POS_MAX: i64 = 32767;
pub const WINDOW_SIZE_MIN: i64 = 200;
pub const WINDOW_SIZE_MAX: i64 = 20000;
/// ルーラー高さ・隙間・行番号隙間(論理ピクセル)の範囲
pub const GAP_MIN: i64 = 0;
pub const GAP_MAX: i64 = 100;
/// 長いパス省略の基準幅(半角桁数)の範囲
pub const PATH_ELLIPSIS_MIN: i64 = 20;
pub const PATH_ELLIPSIS_MAX: i64 = 260;
/// 大きいファイル警告のしきい値(MB。1 MB = 1,048,576 バイト)の範囲
pub const WARN_LARGE_MB_MIN: i64 = 1;
pub const WARN_LARGE_MB_MAX: i64 = 10240;
/// タイトル・タブタイトル書式の文字数上限
pub const TITLE_FORMAT_MAX_CHARS: usize = 260;
/// タイトル書式の既定値(従来の表示と一致する定義)
/// (`w` の条件は 3 文字列を取る: Grep 結果 / アウトプット / 通常。結果とアウトプットはどちらも題 `$h`)
pub const TITLE_FORMAT_DEFAULT: &str = "${U?*$}${w?$h$:$h$:$f$} - $A$q$m";
/// タブタイトル書式の既定値(従来のタブ表示と一致する定義)
pub const TAB_TITLE_FORMAT_DEFAULT: &str = "${U?*$}${w?$h$:$h$:$f$}$m";
/// ファイル名簡易表示の置換ルール数上限
pub const NAME_REPLACE_MAX: usize = 16;
pub const THEME_AUTO: &str = "auto";
pub const THEME_LIGHT: &str = "light";
pub const THEME_DARK: &str = "dark";
/// 日付・時刻書式の選択(OS 標準 / カスタム書式)
pub const FORMAT_STANDARD: &str = "standard";
pub const FORMAT_CUSTOM: &str = "custom";
/// 日付・時刻カスタム書式の既定値
pub const DATE_FORMAT_DEFAULT: &str = "yyyy'年'M'月'd'日('dddd')'";
pub const TIME_FORMAT_DEFAULT: &str = "tthh'時'mm'分'ss'秒'";
/// 引用符の既定値
pub const QUOTE_DEFAULT: &str = ">";

/// 新規文書の文字コード(`--encoding` と同じ形式。`CharCode::from_name` で解釈する。
/// `CP` のみ `new_code_page` のコードページ番号を使用する)
const ENCODING_UTF8: &str = "UTF-8";
pub const NEW_ENCODING_CODE_PAGE: &str = "CP";
const NEW_ENCODINGS: &[&str] = &[
    "SJIS",
    "JIS",
    "EUC-JP",
    "Latin1",
    "UTF-16",
    "UTF-16BE",
    ENCODING_UTF8,
    "CESU-8",
    "UTF-7",
    NEW_ENCODING_CODE_PAGE,
];
/// 新規文書のコードページ番号の範囲と既定値(Windows-1252)
pub const NEW_CODE_PAGE_MIN: i64 = 1;
pub const NEW_CODE_PAGE_MAX: i64 = 65535;
pub const NEW_CODE_PAGE_DEFAULT: i64 = 1252;

/// 設定項目のキー。`ITEMS` 配列と同一順序(コンパイル時検証あり)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    FontFace,
    FontSize,
    EditTabWidth,
    EditInsertSpaces,
    EditAutoIndent,
    EditAutoIndentZenkakuSpace,
    WrapMode,
    WrapColumn,
    ViewToolbar,
    ViewStatusBar,
    ViewLineNumbers,
    ViewRuler,
    ViewShowSpace,
    ViewShowTab,
    ViewShowZenkakuSpace,
    ViewShowEol,
    ViewShowEof,
    ViewScrollPastEnd,
    ViewAmbiguousWidth,
    FileNewEncoding,
    FileNewCodePage,
    FileNewBom,
    FileNewEol,
    FileConfirmMixedEol,
    FileRestoreCaret,
    FileRestoreBookmarks,
    FileWatchUpdates,
    FileUneditableIfUnwritable,
    FileShareMode,
    FileAutosave,
    FileAutosaveMinutes,
    BackupEnabled,
    BackupKind,
    BackupRetainExtension,
    BackupGenerations,
    BackupDateBase,
    BackupDateParts,
    BackupFormat,
    BackupFolder,
    BackupFolderRemovableOnly,
    BackupRecycle,
    BackupConfirm,
    RecoveryEnabled,
    HistoryMaxFiles,
    HistoryMaxFolders,
    OutlineHeadingMarks,
    OutlineNumberedHeadings,
    OutlineAutoClose,
    OutlineFocusOnJump,
    TabBarShow,
    TabBarGroup,
    TabBarRetainEmpty,
    TabBarCloseOne,
    TabBarOpenNewWindow,
    TabBarIcon,
    TabBarSameWidth,
    TabBarCloseButton,
    TabBarSortList,
    TabBarMultiLine,
    TabBarPosition,
    TabBarWheel,
    SplitSyncVscroll,
    SplitSyncHscroll,
    UiLanguage,
    UiTheme,
    EditCopyNoSelection,
    EditLineModePaste,
    EditCopyDeselect,
    EditCopyWrapBreaks,
    EditPasteConvertEol,
    FormatDateKind,
    FormatDate,
    FormatTimeKind,
    FormatTime,
    FormatQuote,
    EditBoxMoveLock,
    GeneralWordBothEnds,
    GeneralParaBothEnds,
    GeneralFreeCursor,
    CompleteEnter,
    CompleteTab,
    CompleteRight,
    EditDndEdit,
    EditDndSource,
    BackupUseFolder,
    GeneralNoMoveOnActivate,
    ScrollLines,
    EditOverwriteKeepEol,
    EditBoxInputDeletes,
    FileDialogStart,
    FileDialogFolder,
    FileAutoloadDelay,
    FileSaveUnmodified,
    FileSaveAllTypesNew,
    FileSaveAllTypesExisting,
    FileDropMax,
    FileAskCodeChange,
    FileWarnMissing,
    SearchDefaultFromCursor,
    SearchShareConditions,
    GrepConfirmOnClose,
    GrepRealtime,
    GrepTagjumpEnter,
    GrepTagjumpDblclick,
    SearchTagfileSearch,
    SearchTagfileSearchKeyword,
    MenuAccessKeyParentheses,
    GeneralCaretStyle,
    GeneralConfirmCloseMultiple,
    GeneralConfirmExit,
    ScrollSmooth,
    ScrollWheelPageKey,
    ScrollWheelHscrollKey,
    ViewHscrollbar,
    ViewMenuIcon,
    ViewRulerHeight,
    ViewRulerGap,
    ViewLineNumberGap,
    ViewTitleActive,
    ViewTitleInactive,
    ViewToolbarFlat,
    ViewToolbarWrap,
    ViewToolbarSearchBox,
    TabBarFontFace,
    TabBarFontSize,
    TabBarTitle,
    StatusUnicodeSjis,
    StatusUnicodeJis,
    StatusUnicodeEuc,
    StatusUtf8Codepoint,
    StatusSurrogateCodepoint,
    StatusSelectionBytes,
    StatusColumnByChar,
    DisplayPathEllipsis,
    DisplayPathEllipsisChars,
    WindowPositionMode,
    WindowX,
    WindowY,
    WindowSizeMode,
    WindowState,
    WindowWidth,
    WindowHeight,
    FileDropCloseOpen,
    FileDecodeMimeHeader,
    FileWarnLarge,
    FileWarnLargeMb,
    FileVistaDialog,
    EditOverwriteFillSpace,
    ViewFunctionKeys,
    ViewFunctionKeysPosition,
    ViewFunctionKeysGroup,
    ViewMinimap,
    ViewMinimapWidth,
    EditUnicodeEol,
    GeneralTrayIcon,
    GeneralTrayResident,
    GeneralTrayHotkey,
    EditSelectUrlOnClick,
    OutlineSort,
    OutlineIgnoreBlankBookmarks,
    OutlineRememberGeometry,
    SearchRegexLibrary,
    MigemoDll,
    MigemoDict,
    FileTreeLoadFolderFiles,
    FileTreeDefaultFile,
    FileTreeItems,
    AssistExtHelp,
    AssistExtHtmlHelp,
    AssistHtmlHelpSingle,
    AssistKeywordHelpFontFace,
    AssistKeywordHelpFontSize,
    AssistKeywordHelpAuto,
    MacroFolder,
}

/// 値の型と範囲
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// 整数(`min`〜`max`)
    Int {
        min: i64,
        max: i64,
    },
    /// 小数(`min`〜`max`。整数で書いてもよい)
    Float {
        min: f64,
        max: f64,
    },
    /// 文字列(空文字不可)
    Text,
    /// 文字列(空文字可)
    TextOrEmpty,
    /// 選択肢のいずれか(大文字小文字不問。正規表記へ変換して保持)
    Choice(&'static [&'static str]),
    /// 表示言語: `LANGUAGE_CHOICES`(正規表記へ変換して保持)または言語ファイル ID
    Language,
    /// グローバルホットキー(`Ctrl+Alt+Z` 形式。不正値はエラー。正規表記で保持。空は無効)
    HotKey,
    /// 文字列配列(空配列可。共通設定ダイアログには非表示)
    TextList,
}

/// 既定値(定数定義のため文字列は `&'static str`)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DefaultValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(&'static str),
    /// 空配列
    EmptyList,
}

/// 設定項目 1 つの定義
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub key: Key,
    /// 設定ファイルのテーブル名(`[font]` の `font`)
    pub table: &'static str,
    /// 設定ファイルのキー名
    pub name: &'static str,
    /// 表示名の多言語リソース ID(テーブル定義は `lang.rs`)
    pub label_id: &'static str,
    pub kind: Kind,
    pub default: DefaultValue,
    /// 設定ファイル新規作成時に付与する説明(1 行)の文字列 ID
    pub comment: Id,
}

impl Item {
    pub fn default_value(&self) -> Value {
        match self.default {
            DefaultValue::Bool(b) => Value::Bool(b),
            DefaultValue::Int(n) => Value::Int(n),
            DefaultValue::Float(f) => Value::Float(f),
            DefaultValue::Text(s) => Value::Text(s.to_string()),
            DefaultValue::EmptyList => Value::List(Vec::new()),
        }
    }

    /// 値が妥当であれば正規化して返す(範囲外・型不一致は None)
    pub fn validate(&self, value: &Value) -> Option<Value> {
        validate_kind(self.kind, value)
    }

    /// 設定ファイルのコメントに添える値形式のヒント(「true / false」等)
    pub fn value_hint(&self, lang: Lang) -> String {
        kind_hint(self.kind, lang)
    }
}

/// 値が型 `kind` に適合すれば正規化して返す(範囲外・型不一致は None)
pub fn validate_kind(kind: Kind, value: &Value) -> Option<Value> {
    match (kind, value) {
        (Kind::Bool, Value::Bool(_))
        | (Kind::TextOrEmpty, Value::Text(_))
        | (Kind::TextList, Value::List(_)) => Some(value.clone()),
        (Kind::Int { min, max }, Value::Int(n)) => (min..=max).contains(n).then(|| value.clone()),
        (Kind::Float { min, max }, Value::Float(f)) => {
            (min..=max).contains(f).then(|| value.clone())
        }
        (Kind::Float { min, max }, Value::Int(n)) => {
            let f = *n as f64;
            (min..=max).contains(&f).then_some(Value::Float(f))
        }
        (Kind::Text, Value::Text(s)) => (!s.trim().is_empty()).then(|| value.clone()),
        (Kind::Choice(options), Value::Text(s)) => {
            choice_of(options, s).map(|o| Value::Text(o.to_string()))
        }
        (Kind::Language, Value::Text(s)) => {
            let name = s.trim();
            choice_of(&LANGUAGE_CHOICES, name)
                .or_else(|| valid_language_name(name).then_some(name))
                .map(|n| Value::Text(n.to_string()))
        }
        (Kind::HotKey, Value::Text(s)) if s.trim().is_empty() => Some(Value::Text(String::new())),
        (Kind::HotKey, Value::Text(s)) => HotKey::parse(s).map(|key| Value::Text(key.to_string())),
        _ => None,
    }
}

/// 選択肢 `options` のうち `s`(前後空白・大文字小文字不問)に一致するもの
fn choice_of(options: &[&'static str], s: &str) -> Option<&'static str> {
    options
        .iter()
        .find(|o| o.eq_ignore_ascii_case(s.trim()))
        .copied()
}

/// 値形式のヒント文字列(「true / false」等)
pub fn kind_hint(kind: Kind, lang: Lang) -> String {
    let range = |min: String, max: String| {
        format_template(table_text(lang, Id::NoteHintRange), &[&min, &max])
    };
    match kind {
        Kind::Bool => "true / false".to_string(),
        Kind::Int { min, max } => range(min.to_string(), max.to_string()),
        Kind::Float { min, max } => range(min.to_string(), max.to_string()),
        Kind::Text => table_text(lang, Id::NoteHintText).to_string(),
        Kind::TextOrEmpty => table_text(lang, Id::NoteHintTextOrEmpty).to_string(),
        Kind::HotKey => format_template(table_text(lang, Id::NoteHintHotKey), &[HOTKEY_DEFAULT]),
        Kind::TextList => table_text(lang, Id::NoteHintTextList).to_string(),
        Kind::Language => table_text(lang, Id::NoteHintLanguage).to_string(),
        Kind::Choice(options) => options
            .iter()
            .map(|o| format!("\"{o}\""))
            .collect::<Vec<_>>()
            .join(" / "),
    }
}

const fn item(
    key: Key,
    table: &'static str,
    name: &'static str,
    label_id: &'static str,
    kind: Kind,
    default: DefaultValue,
    comment: Id,
) -> Item {
    Item {
        key,
        table,
        name,
        label_id,
        kind,
        default,
        comment,
    }
}

const fn flag(
    key: Key,
    table: &'static str,
    name: &'static str,
    label_id: &'static str,
    default: bool,
    comment: Id,
) -> Item {
    item(
        key,
        table,
        name,
        label_id,
        Kind::Bool,
        DefaultValue::Bool(default),
        comment,
    )
}

/// 全設定項目。設定ファイル新規作成時はこの順で出力する
// `TYPE_ITEMS` が定数式内で参照するため const 配列として保持する
#[allow(clippy::large_const_arrays)]
pub const ITEMS: [Item; 174] = [
    item(
        Key::FontFace,
        "font",
        "face",
        "settings.font.face",
        Kind::Text,
        DefaultValue::Text("ＭＳ ゴシック"),
        Id::NoteFontFace,
    ),
    item(
        Key::FontSize,
        "font",
        "size",
        "settings.font.size",
        Kind::Float {
            min: FONT_SIZE_MIN,
            max: FONT_SIZE_MAX,
        },
        DefaultValue::Float(11.0),
        Id::NoteFontSize,
    ),
    item(
        Key::EditTabWidth,
        "edit",
        "tab_width",
        "settings.edit.tab_width",
        Kind::Int {
            min: TAB_WIDTH_MIN,
            max: TAB_WIDTH_MAX,
        },
        DefaultValue::Int(4),
        Id::NoteEditTabWidth,
    ),
    flag(
        Key::EditInsertSpaces,
        "edit",
        "insert_spaces",
        "settings.edit.insert_spaces",
        false,
        Id::NoteEditInsertSpaces,
    ),
    flag(
        Key::EditAutoIndent,
        "edit",
        "auto_indent",
        "settings.edit.auto_indent",
        true,
        Id::NoteEditAutoIndent,
    ),
    flag(
        Key::EditAutoIndentZenkakuSpace,
        "edit",
        "auto_indent_zenkaku_space",
        "settings.edit.auto_indent_zenkaku_space",
        true,
        Id::NoteEditAutoIndentZenkakuSpace,
    ),
    item(
        Key::WrapMode,
        "wrap",
        "mode",
        "settings.wrap.mode",
        Kind::Choice(&[WRAP_NONE, WRAP_COLUMN, WRAP_WINDOW]),
        DefaultValue::Text(WRAP_NONE),
        Id::NoteWrapMode,
    ),
    item(
        Key::WrapColumn,
        "wrap",
        "column",
        "settings.wrap.column",
        Kind::Int {
            min: WRAP_COLUMN_MIN,
            max: WRAP_COLUMN_MAX,
        },
        DefaultValue::Int(120),
        Id::NoteWrapColumn,
    ),
    flag(
        Key::ViewToolbar,
        "view",
        "toolbar",
        "settings.view.toolbar",
        true,
        Id::NoteViewToolbar,
    ),
    flag(
        Key::ViewStatusBar,
        "view",
        "status_bar",
        "settings.view.status_bar",
        true,
        Id::NoteViewStatusBar,
    ),
    flag(
        Key::ViewLineNumbers,
        "view",
        "line_numbers",
        "settings.view.line_numbers",
        true,
        Id::NoteViewLineNumbers,
    ),
    flag(
        Key::ViewRuler,
        "view",
        "ruler",
        "settings.view.ruler",
        true,
        Id::NoteViewRuler,
    ),
    flag(
        Key::ViewShowSpace,
        "view",
        "show_space",
        "settings.view.show_space",
        false,
        Id::NoteViewShowSpace,
    ),
    flag(
        Key::ViewShowTab,
        "view",
        "show_tab",
        "settings.view.show_tab",
        true,
        Id::NoteViewShowTab,
    ),
    flag(
        Key::ViewShowZenkakuSpace,
        "view",
        "show_zenkaku_space",
        "settings.view.show_zenkaku_space",
        true,
        Id::NoteViewShowZenkakuSpace,
    ),
    flag(
        Key::ViewShowEol,
        "view",
        "show_eol",
        "settings.view.show_eol",
        true,
        Id::NoteViewShowEol,
    ),
    flag(
        Key::ViewShowEof,
        "view",
        "show_eof",
        "settings.view.show_eof",
        true,
        Id::NoteViewShowEof,
    ),
    flag(
        Key::ViewScrollPastEnd,
        "view",
        "scroll_past_end",
        "settings.view.scroll_past_end",
        false,
        Id::NoteViewScrollPastEnd,
    ),
    item(
        Key::ViewAmbiguousWidth,
        "view",
        "ambiguous_width",
        "settings.view.ambiguous_width",
        Kind::Choice(&[AMBIGUOUS_FONT, AMBIGUOUS_NARROW, AMBIGUOUS_WIDE]),
        DefaultValue::Text(AMBIGUOUS_FONT),
        Id::NoteViewAmbiguousWidth,
    ),
    item(
        Key::FileNewEncoding,
        "file",
        "new_encoding",
        "settings.file.new_encoding",
        Kind::Choice(NEW_ENCODINGS),
        DefaultValue::Text(ENCODING_UTF8),
        Id::NoteFileNewEncoding,
    ),
    item(
        Key::FileNewCodePage,
        "file",
        "new_code_page",
        "settings.file.new_code_page",
        Kind::Int {
            min: NEW_CODE_PAGE_MIN,
            max: NEW_CODE_PAGE_MAX,
        },
        DefaultValue::Int(NEW_CODE_PAGE_DEFAULT),
        Id::NoteFileNewCodePage,
    ),
    flag(
        Key::FileNewBom,
        "file",
        "new_bom",
        "settings.file.new_bom",
        false,
        Id::NoteFileNewBom,
    ),
    item(
        Key::FileNewEol,
        "file",
        "new_eol",
        "settings.file.new_eol",
        Kind::Choice(&[EOL_CRLF, EOL_LF, EOL_CR]),
        DefaultValue::Text(EOL_CRLF),
        Id::NoteFileNewEol,
    ),
    flag(
        Key::FileConfirmMixedEol,
        "file",
        "confirm_mixed_eol",
        "settings.file.confirm_mixed_eol",
        true,
        Id::NoteFileConfirmMixedEol,
    ),
    flag(
        Key::FileRestoreCaret,
        "file",
        "restore_caret",
        "settings.file.restore_caret",
        true,
        Id::NoteFileRestoreCaret,
    ),
    flag(
        Key::FileRestoreBookmarks,
        "file",
        "restore_bookmarks",
        "settings.file.restore_bookmarks",
        true,
        Id::NoteFileRestoreBookmarks,
    ),
    flag(
        Key::FileWatchUpdates,
        "file",
        "watch_updates",
        "settings.file.watch_updates",
        true,
        Id::NoteFileWatchUpdates,
    ),
    flag(
        Key::FileUneditableIfUnwritable,
        "file",
        "uneditable_if_unwritable",
        "settings.file.uneditable_if_unwritable",
        false,
        Id::NoteFileUneditableIfUnwritable,
    ),
    item(
        Key::FileShareMode,
        "file",
        "share_mode",
        "settings.file.share_mode",
        Kind::Choice(&[SHARE_NONE, SHARE_DENY_WRITE, SHARE_DENY_READ_WRITE]),
        DefaultValue::Text(SHARE_DENY_WRITE),
        Id::NoteFileShareMode,
    ),
    flag(
        Key::FileAutosave,
        "file",
        "autosave",
        "settings.file.autosave",
        false,
        Id::NoteFileAutosave,
    ),
    item(
        Key::FileAutosaveMinutes,
        "file",
        "autosave_minutes",
        "settings.file.autosave_minutes",
        Kind::Int {
            min: AUTOSAVE_MINUTES_MIN,
            max: AUTOSAVE_MINUTES_MAX,
        },
        DefaultValue::Int(5),
        Id::NoteFileAutosaveMinutes,
    ),
    flag(
        Key::BackupEnabled,
        "backup",
        "enabled",
        "settings.backup.enabled",
        false,
        Id::NoteBackupEnabled,
    ),
    item(
        Key::BackupKind,
        "backup",
        "kind",
        "settings.backup.kind",
        Kind::Choice(&[BACKUP_BAK, BACKUP_NUMBERED, BACKUP_DATE, BACKUP_FORMAT]),
        DefaultValue::Text(BACKUP_DATE),
        Id::NoteBackupKind,
    ),
    flag(
        Key::BackupRetainExtension,
        "backup",
        "retain_extension",
        "settings.backup.retain_extension",
        false,
        Id::NoteBackupRetainExtension,
    ),
    item(
        Key::BackupGenerations,
        "backup",
        "generations",
        "settings.backup.generations",
        Kind::Int {
            min: BACKUP_GENERATIONS_MIN,
            max: BACKUP_GENERATIONS_MAX,
        },
        DefaultValue::Int(10),
        Id::NoteBackupGenerations,
    ),
    item(
        Key::BackupDateBase,
        "backup",
        "date_base",
        "settings.backup.date_base",
        Kind::Choice(&[BACKUP_BASE_SAVE, BACKUP_BASE_MODIFIED]),
        DefaultValue::Text(BACKUP_BASE_SAVE),
        Id::NoteBackupDateBase,
    ),
    item(
        Key::BackupDateParts,
        "backup",
        "date_parts",
        "settings.backup.date_parts",
        Kind::Text,
        DefaultValue::Text("YMD"),
        Id::NoteBackupDateParts,
    ),
    item(
        Key::BackupFormat,
        "backup",
        "format",
        "settings.backup.format",
        Kind::Text,
        DefaultValue::Text(BACKUP_FORMAT_DEFAULT),
        Id::NoteBackupFormat,
    ),
    item(
        Key::BackupFolder,
        "backup",
        "folder",
        "settings.backup.folder",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteBackupFolder,
    ),
    flag(
        Key::BackupFolderRemovableOnly,
        "backup",
        "folder_removable_only",
        "settings.backup.folder_removable_only",
        false,
        Id::NoteBackupFolderRemovableOnly,
    ),
    flag(
        Key::BackupRecycle,
        "backup",
        "recycle",
        "settings.backup.recycle",
        false,
        Id::NoteBackupRecycle,
    ),
    flag(
        Key::BackupConfirm,
        "backup",
        "confirm",
        "settings.backup.confirm",
        true,
        Id::NoteBackupConfirm,
    ),
    flag(
        Key::RecoveryEnabled,
        "recovery",
        "enabled",
        "settings.recovery.enabled",
        true,
        Id::NoteRecoveryEnabled,
    ),
    item(
        Key::HistoryMaxFiles,
        "history",
        "max_files",
        "settings.history.max_files",
        Kind::Int {
            min: 0,
            max: HISTORY_MAX,
        },
        DefaultValue::Int(15),
        Id::NoteHistoryMaxFiles,
    ),
    item(
        Key::HistoryMaxFolders,
        "history",
        "max_folders",
        "settings.history.max_folders",
        Kind::Int {
            min: 0,
            max: HISTORY_MAX,
        },
        DefaultValue::Int(15),
        Id::NoteHistoryMaxFolders,
    ),
    item(
        Key::OutlineHeadingMarks,
        "outline",
        "heading_marks",
        "settings.outline.heading_marks",
        Kind::Text,
        DefaultValue::Text(OUTLINE_HEADING_MARKS),
        Id::NoteOutlineHeadingMarks,
    ),
    flag(
        Key::OutlineNumberedHeadings,
        "outline",
        "numbered_headings",
        "settings.outline.numbered_headings",
        true,
        Id::NoteOutlineNumberedHeadings,
    ),
    flag(
        Key::OutlineAutoClose,
        "outline",
        "auto_close",
        "settings.outline.auto_close",
        false,
        Id::NoteOutlineAutoClose,
    ),
    flag(
        Key::OutlineFocusOnJump,
        "outline",
        "focus_on_jump",
        "settings.outline.focus_on_jump",
        true,
        Id::NoteOutlineFocusOnJump,
    ),
    flag(
        Key::TabBarShow,
        "tab_bar",
        "show",
        "settings.tab_bar.show",
        false,
        Id::NoteTabBarShow,
    ),
    flag(
        Key::TabBarGroup,
        "tab_bar",
        "group",
        "settings.tab_bar.group",
        true,
        Id::NoteTabBarGroup,
    ),
    flag(
        Key::TabBarRetainEmpty,
        "tab_bar",
        "retain_empty",
        "settings.tab_bar.retain_empty",
        true,
        Id::NoteTabBarRetainEmpty,
    ),
    flag(
        Key::TabBarCloseOne,
        "tab_bar",
        "close_one",
        "settings.tab_bar.close_one",
        false,
        Id::NoteTabBarCloseOne,
    ),
    flag(
        Key::TabBarOpenNewWindow,
        "tab_bar",
        "open_new_window",
        "settings.tab_bar.open_new_window",
        false,
        Id::NoteTabBarOpenNewWindow,
    ),
    flag(
        Key::TabBarIcon,
        "tab_bar",
        "icon",
        "settings.tab_bar.icon",
        false,
        Id::NoteTabBarIcon,
    ),
    flag(
        Key::TabBarSameWidth,
        "tab_bar",
        "same_width",
        "settings.tab_bar.same_width",
        false,
        Id::NoteTabBarSameWidth,
    ),
    item(
        Key::TabBarCloseButton,
        "tab_bar",
        "close_button",
        "settings.tab_bar.close_button",
        Kind::Choice(&[TAB_CLOSE_NONE, TAB_CLOSE_ALWAYS, TAB_CLOSE_AUTO]),
        DefaultValue::Text(TAB_CLOSE_NONE),
        Id::NoteTabBarCloseButton,
    ),
    flag(
        Key::TabBarSortList,
        "tab_bar",
        "sort_list",
        "settings.tab_bar.sort_list",
        true,
        Id::NoteTabBarSortList,
    ),
    flag(
        Key::TabBarMultiLine,
        "tab_bar",
        "multi_line",
        "settings.tab_bar.multi_line",
        false,
        Id::NoteTabBarMultiLine,
    ),
    item(
        Key::TabBarPosition,
        "tab_bar",
        "position",
        "settings.tab_bar.position",
        Kind::Choice(&[
            TAB_POSITION_TOP,
            TAB_POSITION_BOTTOM,
            TAB_POSITION_RIGHT,
            TAB_POSITION_LEFT,
        ]),
        DefaultValue::Text(TAB_POSITION_TOP),
        Id::NoteTabBarPosition,
    ),
    flag(
        Key::TabBarWheel,
        "tab_bar",
        "wheel",
        "settings.tab_bar.wheel",
        false,
        Id::NoteTabBarWheel,
    ),
    flag(
        Key::SplitSyncVscroll,
        "split",
        "sync_vscroll",
        "settings.split.sync_vscroll",
        true,
        Id::NoteSplitSyncVscroll,
    ),
    flag(
        Key::SplitSyncHscroll,
        "split",
        "sync_hscroll",
        "settings.split.sync_hscroll",
        true,
        Id::NoteSplitSyncHscroll,
    ),
    item(
        Key::UiLanguage,
        "ui",
        "language",
        "settings.ui.language",
        Kind::Language,
        DefaultValue::Text(LANGUAGE_AUTO),
        Id::NoteUiLanguage,
    ),
    item(
        Key::UiTheme,
        "ui",
        "theme",
        "settings.ui.theme",
        Kind::Choice(&[THEME_AUTO, THEME_LIGHT, THEME_DARK]),
        DefaultValue::Text(THEME_AUTO),
        Id::NoteUiTheme,
    ),
    flag(
        Key::EditCopyNoSelection,
        "edit",
        "copy_no_selection",
        "settings.edit.copy_no_selection",
        true,
        Id::NoteEditCopyNoSelection,
    ),
    flag(
        Key::EditLineModePaste,
        "edit",
        "line_mode_paste",
        "settings.edit.line_mode_paste",
        true,
        Id::NoteEditLineModePaste,
    ),
    flag(
        Key::EditCopyDeselect,
        "edit",
        "copy_deselect",
        "settings.edit.copy_deselect",
        false,
        Id::NoteEditCopyDeselect,
    ),
    flag(
        Key::EditCopyWrapBreaks,
        "edit",
        "copy_wrap_breaks",
        "settings.edit.copy_wrap_breaks",
        false,
        Id::NoteEditCopyWrapBreaks,
    ),
    flag(
        Key::EditPasteConvertEol,
        "edit",
        "paste_convert_eol",
        "settings.edit.paste_convert_eol",
        false,
        Id::NoteEditPasteConvertEol,
    ),
    item(
        Key::FormatDateKind,
        "format",
        "date_kind",
        "settings.format.date_kind",
        Kind::Choice(&[FORMAT_STANDARD, FORMAT_CUSTOM]),
        DefaultValue::Text(FORMAT_STANDARD),
        Id::NoteFormatDateKind,
    ),
    item(
        Key::FormatDate,
        "format",
        "date",
        "settings.format.date",
        Kind::TextOrEmpty,
        DefaultValue::Text(DATE_FORMAT_DEFAULT),
        Id::NoteFormatDate,
    ),
    item(
        Key::FormatTimeKind,
        "format",
        "time_kind",
        "settings.format.time_kind",
        Kind::Choice(&[FORMAT_STANDARD, FORMAT_CUSTOM]),
        DefaultValue::Text(FORMAT_STANDARD),
        Id::NoteFormatTimeKind,
    ),
    item(
        Key::FormatTime,
        "format",
        "time",
        "settings.format.time",
        Kind::TextOrEmpty,
        DefaultValue::Text(TIME_FORMAT_DEFAULT),
        Id::NoteFormatTime,
    ),
    item(
        Key::FormatQuote,
        "format",
        "quote",
        "settings.format.quote",
        Kind::TextOrEmpty,
        DefaultValue::Text(QUOTE_DEFAULT),
        Id::NoteFormatQuote,
    ),
    flag(
        Key::EditBoxMoveLock,
        "edit",
        "box_move_lock",
        "settings.edit.box_move_lock",
        true,
        Id::NoteEditBoxMoveLock,
    ),
    flag(
        Key::GeneralWordBothEnds,
        "general",
        "word_both_ends",
        "settings.general.word_both_ends",
        false,
        Id::NoteGeneralWordBothEnds,
    ),
    flag(
        Key::GeneralParaBothEnds,
        "general",
        "para_both_ends",
        "settings.general.para_both_ends",
        false,
        Id::NoteGeneralParaBothEnds,
    ),
    flag(
        Key::GeneralFreeCursor,
        "general",
        "free_cursor",
        "settings.general.free_cursor",
        false,
        Id::NoteGeneralFreeCursor,
    ),
    flag(
        Key::CompleteEnter,
        "complete",
        "key_enter",
        "settings.complete.key_enter",
        true,
        Id::NoteCompleteEnter,
    ),
    flag(
        Key::CompleteTab,
        "complete",
        "key_tab",
        "settings.complete.key_tab",
        false,
        Id::NoteCompleteTab,
    ),
    flag(
        Key::CompleteRight,
        "complete",
        "key_right",
        "settings.complete.key_right",
        true,
        Id::NoteCompleteRight,
    ),
    flag(
        Key::EditDndEdit,
        "edit",
        "dnd_edit",
        "settings.edit.dnd_edit",
        true,
        Id::NoteEditDndEdit,
    ),
    flag(
        Key::EditDndSource,
        "edit",
        "dnd_source",
        "settings.edit.dnd_source",
        true,
        Id::NoteEditDndSource,
    ),
    flag(
        Key::BackupUseFolder,
        "backup",
        "use_folder",
        "settings.backup.use_folder",
        true,
        Id::NoteBackupUseFolder,
    ),
    flag(
        Key::GeneralNoMoveOnActivate,
        "general",
        "no_move_on_activate",
        "settings.general.no_move_on_activate",
        false,
        Id::NoteGeneralNoMoveOnActivate,
    ),
    item(
        Key::ScrollLines,
        "scroll",
        "lines",
        "settings.scroll.lines",
        Kind::Int {
            min: SCROLL_LINES_MIN,
            max: SCROLL_LINES_MAX,
        },
        DefaultValue::Int(1),
        Id::NoteScrollLines,
    ),
    flag(
        Key::EditOverwriteKeepEol,
        "edit",
        "overwrite_keep_eol",
        "settings.edit.overwrite_keep_eol",
        true,
        Id::NoteEditOverwriteKeepEol,
    ),
    flag(
        Key::EditBoxInputDeletes,
        "edit",
        "box_input_deletes",
        "settings.edit.box_input_deletes",
        false,
        Id::NoteEditBoxInputDeletes,
    ),
    item(
        Key::FileDialogStart,
        "file",
        "dialog_start",
        "settings.file.dialog_start",
        Kind::Choice(&[
            DIALOG_START_CURRENT,
            DIALOG_START_RECENT,
            DIALOG_START_FIXED,
        ]),
        DefaultValue::Text(DIALOG_START_CURRENT),
        Id::NoteFileDialogStart,
    ),
    item(
        Key::FileDialogFolder,
        "file",
        "dialog_folder",
        "settings.file.dialog_folder",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteFileDialogFolder,
    ),
    item(
        Key::FileAutoloadDelay,
        "file",
        "autoload_delay",
        "settings.file.autoload_delay",
        Kind::Int {
            min: AUTOLOAD_DELAY_MIN,
            max: AUTOLOAD_DELAY_MAX,
        },
        DefaultValue::Int(1),
        Id::NoteFileAutoloadDelay,
    ),
    flag(
        Key::FileSaveUnmodified,
        "file",
        "save_unmodified",
        "settings.file.save_unmodified",
        true,
        Id::NoteFileSaveUnmodified,
    ),
    flag(
        Key::FileSaveAllTypesNew,
        "file",
        "save_all_types_new",
        "settings.file.save_all_types_new",
        false,
        Id::NoteFileSaveAllTypesNew,
    ),
    flag(
        Key::FileSaveAllTypesExisting,
        "file",
        "save_all_types_existing",
        "settings.file.save_all_types_existing",
        false,
        Id::NoteFileSaveAllTypesExisting,
    ),
    item(
        Key::FileDropMax,
        "file",
        "drop_max",
        "settings.file.drop_max",
        Kind::Int {
            min: DROP_MAX_MIN,
            max: DROP_MAX_MAX,
        },
        DefaultValue::Int(8),
        Id::NoteFileDropMax,
    ),
    flag(
        Key::FileAskCodeChange,
        "file",
        "ask_code_change",
        "settings.file.ask_code_change",
        true,
        Id::NoteFileAskCodeChange,
    ),
    flag(
        Key::FileWarnMissing,
        "file",
        "warn_missing",
        "settings.file.warn_missing",
        false,
        Id::NoteFileWarnMissing,
    ),
    flag(
        Key::SearchDefaultFromCursor,
        "search",
        "default_from_cursor",
        "settings.search.default_from_cursor",
        true,
        Id::NoteSearchDefaultFromCursor,
    ),
    flag(
        Key::SearchShareConditions,
        "search",
        "share_conditions",
        "settings.search.share_conditions",
        true,
        Id::NoteSearchShareConditions,
    ),
    flag(
        Key::GrepConfirmOnClose,
        "grep",
        "confirm_on_close",
        "settings.grep.confirm_on_close",
        false,
        Id::NoteGrepConfirmOnClose,
    ),
    flag(
        Key::GrepRealtime,
        "grep",
        "realtime",
        "settings.grep.realtime",
        true,
        Id::NoteGrepRealtime,
    ),
    flag(
        Key::GrepTagjumpEnter,
        "grep",
        "tagjump_enter",
        "settings.grep.tagjump_enter",
        true,
        Id::NoteGrepTagjumpEnter,
    ),
    flag(
        Key::GrepTagjumpDblclick,
        "grep",
        "tagjump_dblclick",
        "settings.grep.tagjump_dblclick",
        true,
        Id::NoteGrepTagjumpDblclick,
    ),
    item(
        Key::SearchTagfileSearch,
        "search",
        "tagfile_search",
        "settings.search.tagfile_search",
        Kind::Choice(TAGFILE_SEARCH_OPTIONS),
        DefaultValue::Text(TAGFILE_SEARCH_UNTIL_FOUND),
        Id::NoteSearchTagfileSearch,
    ),
    item(
        Key::SearchTagfileSearchKeyword,
        "search",
        "tagfile_search_keyword",
        "settings.search.tagfile_search_keyword",
        Kind::Choice(TAGFILE_SEARCH_OPTIONS),
        DefaultValue::Text(TAGFILE_SEARCH_UNTIL_FOUND),
        Id::NoteSearchTagfileSearchKeyword,
    ),
    flag(
        Key::MenuAccessKeyParentheses,
        "menu",
        "access_key_parentheses",
        "settings.menu.access_key_parentheses",
        true,
        Id::NoteMenuAccessKeyParentheses,
    ),
    item(
        Key::GeneralCaretStyle,
        "general",
        "caret_style",
        "settings.general.caret_style",
        Kind::Choice(&[CARET_STYLE_WINDOWS, CARET_STYLE_DOS]),
        DefaultValue::Text(CARET_STYLE_WINDOWS),
        Id::NoteGeneralCaretStyle,
    ),
    flag(
        Key::GeneralConfirmCloseMultiple,
        "general",
        "confirm_close_multiple",
        "settings.general.confirm_close_multiple",
        false,
        Id::NoteGeneralConfirmCloseMultiple,
    ),
    flag(
        Key::GeneralConfirmExit,
        "general",
        "confirm_exit",
        "settings.general.confirm_exit",
        false,
        Id::NoteGeneralConfirmExit,
    ),
    flag(
        Key::ScrollSmooth,
        "scroll",
        "smooth",
        "settings.scroll.smooth",
        false,
        Id::NoteScrollSmooth,
    ),
    item(
        Key::ScrollWheelPageKey,
        "scroll",
        "wheel_page_key",
        "settings.scroll.wheel_page_key",
        Kind::Choice(&WHEEL_KEYS),
        DefaultValue::Text(WHEEL_KEY_NONE),
        Id::NoteScrollWheelPageKey,
    ),
    item(
        Key::ScrollWheelHscrollKey,
        "scroll",
        "wheel_hscroll_key",
        "settings.scroll.wheel_hscroll_key",
        Kind::Choice(&WHEEL_KEYS),
        DefaultValue::Text(WHEEL_KEY_SHIFT),
        Id::NoteScrollWheelHscrollKey,
    ),
    flag(
        Key::ViewHscrollbar,
        "view",
        "hscrollbar",
        "settings.view.hscrollbar",
        true,
        Id::NoteViewHscrollbar,
    ),
    flag(
        Key::ViewMenuIcon,
        "view",
        "menu_icon",
        "settings.view.menu_icon",
        false,
        Id::NoteViewMenuIcon,
    ),
    item(
        Key::ViewRulerHeight,
        "view",
        "ruler_height",
        "settings.view.ruler_height",
        Kind::Int {
            min: GAP_MIN,
            max: GAP_MAX,
        },
        DefaultValue::Int(0),
        Id::NoteViewRulerHeight,
    ),
    item(
        Key::ViewRulerGap,
        "view",
        "ruler_gap",
        "settings.view.ruler_gap",
        Kind::Int {
            min: GAP_MIN,
            max: GAP_MAX,
        },
        DefaultValue::Int(0),
        Id::NoteViewRulerGap,
    ),
    item(
        Key::ViewLineNumberGap,
        "view",
        "line_number_gap",
        "settings.view.line_number_gap",
        Kind::Int {
            min: GAP_MIN,
            max: GAP_MAX,
        },
        DefaultValue::Int(0),
        Id::NoteViewLineNumberGap,
    ),
    item(
        Key::ViewTitleActive,
        "view",
        "title_active",
        "settings.view.title_active",
        Kind::TextOrEmpty,
        DefaultValue::Text(TITLE_FORMAT_DEFAULT),
        Id::NoteViewTitleActive,
    ),
    item(
        Key::ViewTitleInactive,
        "view",
        "title_inactive",
        "settings.view.title_inactive",
        Kind::TextOrEmpty,
        DefaultValue::Text(TITLE_FORMAT_DEFAULT),
        Id::NoteViewTitleInactive,
    ),
    flag(
        Key::ViewToolbarFlat,
        "view",
        "toolbar_flat",
        "settings.view.toolbar_flat",
        true,
        Id::NoteViewToolbarFlat,
    ),
    flag(
        Key::ViewToolbarWrap,
        "view",
        "toolbar_wrap",
        "settings.view.toolbar_wrap",
        false,
        Id::NoteViewToolbarWrap,
    ),
    flag(
        Key::ViewToolbarSearchBox,
        "view",
        "toolbar_search_box",
        "settings.view.toolbar_search_box",
        false,
        Id::NoteViewToolbarSearchBox,
    ),
    item(
        Key::TabBarFontFace,
        "tab_bar",
        "font_face",
        "settings.tab_bar.font_face",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteTabBarFontFace,
    ),
    item(
        Key::TabBarFontSize,
        "tab_bar",
        "font_size",
        "settings.tab_bar.font_size",
        Kind::Float {
            min: 0.0,
            max: FONT_SIZE_MAX,
        },
        DefaultValue::Float(0.0),
        Id::NoteTabBarFontSize,
    ),
    item(
        Key::TabBarTitle,
        "tab_bar",
        "title",
        "settings.tab_bar.title",
        Kind::TextOrEmpty,
        DefaultValue::Text(TAB_TITLE_FORMAT_DEFAULT),
        Id::NoteTabBarTitle,
    ),
    flag(
        Key::StatusUnicodeSjis,
        "status",
        "unicode_sjis",
        "settings.status.unicode_sjis",
        false,
        Id::NoteStatusUnicodeSjis,
    ),
    flag(
        Key::StatusUnicodeJis,
        "status",
        "unicode_jis",
        "settings.status.unicode_jis",
        false,
        Id::NoteStatusUnicodeJis,
    ),
    flag(
        Key::StatusUnicodeEuc,
        "status",
        "unicode_euc",
        "settings.status.unicode_euc",
        false,
        Id::NoteStatusUnicodeEuc,
    ),
    flag(
        Key::StatusUtf8Codepoint,
        "status",
        "utf8_codepoint",
        "settings.status.utf8_codepoint",
        true,
        Id::NoteStatusUtf8Codepoint,
    ),
    flag(
        Key::StatusSurrogateCodepoint,
        "status",
        "surrogate_codepoint",
        "settings.status.surrogate_codepoint",
        true,
        Id::NoteStatusSurrogateCodepoint,
    ),
    flag(
        Key::StatusSelectionBytes,
        "status",
        "selection_bytes",
        "settings.status.selection_bytes",
        false,
        Id::NoteStatusSelectionBytes,
    ),
    flag(
        Key::StatusColumnByChar,
        "status",
        "column_by_char",
        "settings.status.column_by_char",
        false,
        Id::NoteStatusColumnByChar,
    ),
    flag(
        Key::DisplayPathEllipsis,
        "display",
        "path_ellipsis",
        "settings.display.path_ellipsis",
        true,
        Id::NoteDisplayPathEllipsis,
    ),
    item(
        Key::DisplayPathEllipsisChars,
        "display",
        "path_ellipsis_chars",
        "settings.display.path_ellipsis_chars",
        Kind::Int {
            min: PATH_ELLIPSIS_MIN,
            max: PATH_ELLIPSIS_MAX,
        },
        DefaultValue::Int(60),
        Id::NoteDisplayPathEllipsisChars,
    ),
    item(
        Key::WindowPositionMode,
        "window",
        "position_mode",
        "settings.window.position_mode",
        Kind::Choice(&WINDOW_MODES),
        DefaultValue::Text(WINDOW_MODE_DEFAULT),
        Id::NoteWindowPositionMode,
    ),
    item(
        Key::WindowX,
        "window",
        "x",
        "settings.window.x",
        Kind::Int {
            min: WINDOW_POS_MIN,
            max: WINDOW_POS_MAX,
        },
        DefaultValue::Int(0),
        Id::NoteWindowX,
    ),
    item(
        Key::WindowY,
        "window",
        "y",
        "settings.window.y",
        Kind::Int {
            min: WINDOW_POS_MIN,
            max: WINDOW_POS_MAX,
        },
        DefaultValue::Int(0),
        Id::NoteWindowY,
    ),
    item(
        Key::WindowSizeMode,
        "window",
        "size_mode",
        "settings.window.size_mode",
        Kind::Choice(&WINDOW_MODES),
        DefaultValue::Text(WINDOW_MODE_LAST),
        Id::NoteWindowSizeMode,
    ),
    item(
        Key::WindowState,
        "window",
        "state",
        "settings.window.state",
        Kind::Choice(&[WINDOW_STATE_NORMAL, WINDOW_STATE_MAXIMIZED]),
        DefaultValue::Text(WINDOW_STATE_NORMAL),
        Id::NoteWindowState,
    ),
    item(
        Key::WindowWidth,
        "window",
        "width",
        "settings.window.width",
        Kind::Int {
            min: WINDOW_SIZE_MIN,
            max: WINDOW_SIZE_MAX,
        },
        DefaultValue::Int(1000),
        Id::NoteWindowWidth,
    ),
    item(
        Key::WindowHeight,
        "window",
        "height",
        "settings.window.height",
        Kind::Int {
            min: WINDOW_SIZE_MIN,
            max: WINDOW_SIZE_MAX,
        },
        DefaultValue::Int(700),
        Id::NoteWindowHeight,
    ),
    flag(
        Key::FileDropCloseOpen,
        "file",
        "drop_close_open",
        "settings.file.drop_close_open",
        false,
        Id::NoteFileDropCloseOpen,
    ),
    flag(
        Key::FileDecodeMimeHeader,
        "file",
        "decode_mime_header",
        "settings.file.decode_mime_header",
        false,
        Id::NoteFileDecodeMimeHeader,
    ),
    flag(
        Key::FileWarnLarge,
        "file",
        "warn_large",
        "settings.file.warn_large",
        false,
        Id::NoteFileWarnLarge,
    ),
    item(
        Key::FileWarnLargeMb,
        "file",
        "warn_large_mb",
        "settings.file.warn_large_mb",
        Kind::Int {
            min: WARN_LARGE_MB_MIN,
            max: WARN_LARGE_MB_MAX,
        },
        DefaultValue::Int(10),
        Id::NoteFileWarnLargeMb,
    ),
    flag(
        Key::FileVistaDialog,
        "file",
        "vista_dialog",
        "settings.file.vista_dialog",
        true,
        Id::NoteFileVistaDialog,
    ),
    flag(
        Key::EditOverwriteFillSpace,
        "edit",
        "overwrite_fill_space",
        "settings.edit.overwrite_fill_space",
        false,
        Id::NoteEditOverwriteFillSpace,
    ),
    flag(
        Key::ViewFunctionKeys,
        "view",
        "function_keys",
        "settings.view.function_keys",
        false,
        Id::NoteViewFunctionKeys,
    ),
    item(
        Key::ViewFunctionKeysPosition,
        "view",
        "function_keys_position",
        "settings.view.function_keys_position",
        Kind::Choice(&[FUNCTION_KEYS_TOP, FUNCTION_KEYS_BOTTOM]),
        DefaultValue::Text(FUNCTION_KEYS_BOTTOM),
        Id::NoteViewFunctionKeysPosition,
    ),
    item(
        Key::ViewFunctionKeysGroup,
        "view",
        "function_keys_group",
        "settings.view.function_keys_group",
        Kind::Int {
            min: FUNCTION_KEYS_GROUP_MIN,
            max: FUNCTION_KEYS_GROUP_MAX,
        },
        DefaultValue::Int(FUNCTION_KEYS_GROUP_DEFAULT),
        Id::NoteViewFunctionKeysGroup,
    ),
    flag(
        Key::ViewMinimap,
        "view",
        "minimap",
        "settings.view.minimap",
        false,
        Id::NoteViewMinimap,
    ),
    item(
        Key::ViewMinimapWidth,
        "view",
        "minimap_width",
        "settings.view.minimap_width",
        Kind::Int {
            min: MINIMAP_WIDTH_MIN,
            max: MINIMAP_WIDTH_MAX,
        },
        DefaultValue::Int(MINIMAP_WIDTH_DEFAULT),
        Id::NoteViewMinimapWidth,
    ),
    flag(
        Key::EditUnicodeEol,
        "edit",
        "unicode_eol",
        "settings.edit.unicode_eol",
        false,
        Id::NoteEditUnicodeEol,
    ),
    flag(
        Key::GeneralTrayIcon,
        "general",
        "tray_icon",
        "settings.general.tray_icon",
        false,
        Id::NoteGeneralTrayIcon,
    ),
    flag(
        Key::GeneralTrayResident,
        "general",
        "tray_resident",
        "settings.general.tray_resident",
        false,
        Id::NoteGeneralTrayResident,
    ),
    item(
        Key::GeneralTrayHotkey,
        "general",
        "tray_hotkey",
        "settings.general.tray_hotkey",
        Kind::HotKey,
        DefaultValue::Text(HOTKEY_DEFAULT),
        Id::NoteGeneralTrayHotkey,
    ),
    flag(
        Key::EditSelectUrlOnClick,
        "edit",
        "select_url_on_click",
        "settings.edit.select_url_on_click",
        false,
        Id::NoteEditSelectUrlOnClick,
    ),
    item(
        Key::OutlineSort,
        "outline",
        "sort",
        "settings.outline.sort",
        Kind::Choice(&[OUTLINE_SORT_APPEARANCE, OUTLINE_SORT_NAME]),
        DefaultValue::Text(OUTLINE_SORT_APPEARANCE),
        Id::NoteOutlineSort,
    ),
    flag(
        Key::OutlineIgnoreBlankBookmarks,
        "outline",
        "ignore_blank_bookmarks",
        "settings.outline.ignore_blank_bookmarks",
        false,
        Id::NoteOutlineIgnoreBlankBookmarks,
    ),
    flag(
        Key::OutlineRememberGeometry,
        "outline",
        "remember_geometry",
        "settings.outline.remember_geometry",
        true,
        Id::NoteOutlineRememberGeometry,
    ),
    item(
        Key::SearchRegexLibrary,
        "search",
        "regex_library",
        "settings.search.regex_library",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteSearchRegexLibrary,
    ),
    item(
        Key::MigemoDll,
        "migemo",
        "dll",
        "settings.migemo.dll",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteMigemoDll,
    ),
    item(
        Key::MigemoDict,
        "migemo",
        "dict",
        "settings.migemo.dict",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteMigemoDict,
    ),
    flag(
        Key::FileTreeLoadFolderFiles,
        "file_tree",
        "load_folder_files",
        "settings.file_tree.load_folder_files",
        false,
        Id::NoteFileTreeLoadFolderFiles,
    ),
    item(
        Key::FileTreeDefaultFile,
        "file_tree",
        "default_file",
        "settings.file_tree.default_file",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteFileTreeDefaultFile,
    ),
    item(
        Key::FileTreeItems,
        "file_tree",
        "items",
        "settings.file_tree.items",
        Kind::TextList,
        DefaultValue::EmptyList,
        Id::NoteFileTreeItems,
    ),
    item(
        Key::AssistExtHelp,
        "assist",
        "ext_help",
        "settings.assist.ext_help",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteAssistExtHelp,
    ),
    item(
        Key::AssistExtHtmlHelp,
        "assist",
        "ext_html_help",
        "settings.assist.ext_html_help",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteAssistExtHtmlHelp,
    ),
    flag(
        Key::AssistHtmlHelpSingle,
        "assist",
        "html_help_single",
        "settings.assist.html_help_single",
        true,
        Id::NoteAssistHtmlHelpSingle,
    ),
    item(
        Key::AssistKeywordHelpFontFace,
        "assist",
        "keyword_help_font_face",
        "settings.assist.keyword_help_font_face",
        Kind::TextOrEmpty,
        DefaultValue::Text(""),
        Id::NoteAssistKeywordHelpFontFace,
    ),
    item(
        Key::AssistKeywordHelpFontSize,
        "assist",
        "keyword_help_font_size",
        "settings.assist.keyword_help_font_size",
        Kind::Float {
            min: 0.0,
            max: FONT_SIZE_MAX,
        },
        DefaultValue::Float(0.0),
        Id::NoteAssistKeywordHelpFontSize,
    ),
    flag(
        Key::AssistKeywordHelpAuto,
        "assist",
        "keyword_help_auto",
        "settings.assist.keyword_help_auto",
        false,
        Id::NoteAssistKeywordHelpAuto,
    ),
    item(
        Key::MacroFolder,
        "macro",
        "folder",
        "settings.macro.folder",
        Kind::Text,
        DefaultValue::Text(MACRO_FOLDER_DEFAULT),
        Id::NoteMacroFolder,
    ),
];

/// マクロフォルダーの既定値(相対パスは設定フォルダー基準)
pub const MACRO_FOLDER_DEFAULT: &str = "macro";

/// ホイール併用キー・ボタンの選択肢
const WHEEL_KEYS: [&str; 6] = [
    WHEEL_KEY_NONE,
    WHEEL_KEY_MIDDLE,
    WHEEL_KEY_SIDE1,
    WHEEL_KEY_SIDE2,
    WHEEL_KEY_CTRL,
    WHEEL_KEY_SHIFT,
];

/// 起動時位置・サイズの決定方式の選択肢
const WINDOW_MODES: [&str; 3] = [WINDOW_MODE_DEFAULT, WINDOW_MODE_LAST, WINDOW_MODE_CUSTOM];

// `Key` と `ITEMS` の順序一致をコンパイル時に検証する
const _: () = {
    let mut i = 0;
    while i < ITEMS.len() {
        assert!(ITEMS[i].key as usize == i);
        i += 1;
    }
};

/// `key` の定義
pub fn item_of(key: Key) -> &'static Item {
    &ITEMS[key as usize]
}

// ---- 共通設定ダイアログの構成 ----

/// ダイアログの 1 行
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogRow {
    /// 設定項目 1 件(コントロールは項目の型で決まる)
    Item(Key),
    /// フォント名とサイズ(`font.face`・`font.size`)をまとめた表示と「フォント...」ボタン
    Font,
    /// バックアップ名形式のラジオグループ(.bak・連番・保存時の日時・前回保存時の日時。`backup.kind` と `backup.date_base`)
    BackupKind,
    /// 「詳細設定する」チェックボックス(`backup.kind` が `format`)
    BackupDetailed,
    /// 詳細設定の日時基準のラジオグループ(保存時・前回更新時。`backup.date_base`)
    BackupDateBase,
    /// ファイル名に付与する日時要素のチェックボックス 1 件(`backup.date_parts` の 1 文字: `Y`・`M`・`D`・`h`・`m`・`s`)
    BackupDatePart(char),
    /// 日付書式プレビュー(読み取り専用)
    DatePreview,
    /// 時刻書式プレビュー(読み取り専用)
    TimePreview,
    /// 正規表現ライブラリの現在状態(読み取り専用 1 行。非設定項目)
    RegexStatus,
    /// 処理実行ボタン(非設定項目)
    Button(DialogButton),
    /// 強調キーワードセット編集 UI(セット名・語一覧など。`types.toml` の `[[keywords]]`。非設定項目)
    KeywordSets,
    /// タブフォント(`tab_bar.font_face`・`tab_bar.font_size`)の表示と「フォント...」ボタン
    TabFont,
    /// キーワードヘルプ説明枠フォント(`assist.keyword_help_font_face`・`assist.keyword_help_font_size`)の表示と「フォント...」ボタン
    KeywordHelpFont,
    /// ファイル名簡易表示の置換一覧編集 UI(`[[name_replace]]`。非設定項目)
    NameReplace,
    /// 「位置と大きさの設定」ボタン(サブダイアログで `WINDOW_PLACEMENT_KEYS` の 7 項目を編集。非設定項目)
    WindowPlacement,
    /// キー割り当てページ全体(`keys.toml`。非設定項目)
    KeyBindings,
    /// カスタムメニューページ全体(`menus.toml`。非設定項目)
    CustomMenus,
    /// ツールバー配置コントロール(`toolbar.toml`。非設定項目)
    ToolbarSet,
    /// メインメニューツリー編集コントロール(`mainmenu.toml`。非設定項目)
    MainMenuTree,
    /// マクロフォルダー欄下部の補足テキスト(読み取り専用。非設定項目)
    MacroFolderNote,
    /// 言語ファイルひな形のエクスポートボタン(非設定項目)
    LanguageExport,
}

/// 「位置と大きさの設定」サブダイアログの項目(上から: 位置モード・X・Y / サイズモード・状態・幅・高さ)
pub const WINDOW_PLACEMENT_KEYS: [Key; 7] = [
    Key::WindowPositionMode,
    Key::WindowX,
    Key::WindowY,
    Key::WindowSizeMode,
    Key::WindowState,
    Key::WindowWidth,
    Key::WindowHeight,
];

/// ダイアログ内のボタン
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogButton {
    /// 最近使ったファイルの履歴をクリアする
    ClearFileHistory,
    /// 最近使ったフォルダーの履歴をクリアする
    ClearFolderHistory,
}

/// カラム配置: 左・右・全幅(`reppuu_platform` の `COLUMN_LEFT`・`COLUMN_RIGHT`・`COLUMN_FULL` と同一値)
pub const COLUMN_LEFT: usize = 0;
pub const COLUMN_RIGHT: usize = 1;
pub const COLUMN_FULL: usize = 2;

/// ダイアログのグループボックス
#[derive(Clone, Copy, Debug)]
pub struct DialogGroup {
    /// タイトル文字列 ID。None なら枠を描画せずコントロールのみ配置する
    pub title: Option<Id>,
    /// 左・右・全幅カラム
    pub column: usize,
    pub rows: &'static [DialogRow],
}

use DialogRow::{
    BackupDateBase, BackupDatePart, BackupDetailed, BackupKind, Button, DatePreview, Font,
    Item as Row, TimePreview,
};

/// ダイアログのページ(タブ 1 枚分)
#[derive(Clone, Copy, Debug)]
pub struct DialogPage {
    /// タブ文言の文字列 ID
    pub title: Id,
    /// ページ識別名(`page_index` で参照)
    pub name: &'static str,
    /// グループボックス一覧(カラムごとに上から)
    pub groups: &'static [DialogGroup],
}

/// タイトル付きグループボックス
const fn group(title: Id, column: usize, rows: &'static [DialogRow]) -> DialogGroup {
    DialogGroup {
        title: Some(title),
        column,
        rows,
    }
}

/// タイトルなし(枠非描画)グループ
const fn bare(column: usize, rows: &'static [DialogRow]) -> DialogGroup {
    DialogGroup {
        title: None,
        column,
        rows,
    }
}

/// ダイアログページ一覧(タブ順)。タイプ別設定へ移行済みの項目(`TYPE_LEVEL_KEYS`)は表示しない
pub const DIALOG_PAGES: &[DialogPage] = &[
    DialogPage {
        title: Id::PageGeneral,
        name: "general",
        groups: &[
            group(
                Id::GroupCursor,
                COLUMN_LEFT,
                &[
                    Row(Key::GeneralFreeCursor),
                    Row(Key::GeneralWordBothEnds),
                    Row(Key::GeneralParaBothEnds),
                    Row(Key::GeneralNoMoveOnActivate),
                ],
            ),
            group(
                Id::GroupCaretStyle,
                COLUMN_LEFT,
                &[Row(Key::GeneralCaretStyle)],
            ),
            group(
                Id::GroupScroll,
                COLUMN_RIGHT,
                &[
                    Row(Key::ScrollLines),
                    Row(Key::ScrollSmooth),
                    Row(Key::ScrollWheelPageKey),
                    Row(Key::ScrollWheelHscrollKey),
                    Row(Key::ViewScrollPastEnd),
                ],
            ),
            group(
                Id::GroupHistory,
                COLUMN_RIGHT,
                &[
                    Row(Key::HistoryMaxFiles),
                    Button(DialogButton::ClearFileHistory),
                    Row(Key::HistoryMaxFolders),
                    Button(DialogButton::ClearFolderHistory),
                ],
            ),
            group(
                Id::GroupClosing,
                COLUMN_LEFT,
                &[
                    Row(Key::GeneralConfirmCloseMultiple),
                    Row(Key::GeneralConfirmExit),
                ],
            ),
            group(
                Id::GroupTray,
                COLUMN_LEFT,
                &[
                    Row(Key::GeneralTrayIcon),
                    Row(Key::GeneralTrayResident),
                    Row(Key::GeneralTrayHotkey),
                ],
            ),
        ],
    },
    DialogPage {
        title: Id::PageWindow,
        name: "window",
        groups: &[
            group(
                Id::GroupBasic,
                COLUMN_FULL,
                &[
                    Row(Key::ViewToolbar),
                    Row(Key::ViewStatusBar),
                    Row(Key::ViewHscrollbar),
                    Row(Key::ViewMenuIcon),
                    Row(Key::UiTheme),
                    DialogRow::WindowPlacement,
                ],
            ),
            group(
                Id::GroupFunctionKeys,
                COLUMN_FULL,
                &[
                    Row(Key::ViewFunctionKeys),
                    Row(Key::ViewFunctionKeysPosition),
                    Row(Key::ViewFunctionKeysGroup),
                    Row(Key::ViewMinimap),
                    Row(Key::ViewMinimapWidth),
                ],
            ),
            group(
                Id::GroupRulerLines,
                COLUMN_LEFT,
                &[
                    Row(Key::ViewRulerHeight),
                    Row(Key::ViewRulerGap),
                    Row(Key::ViewLineNumberGap),
                ],
            ),
            group(
                Id::GroupLanguage,
                COLUMN_RIGHT,
                &[Row(Key::UiLanguage), DialogRow::LanguageExport],
            ),
            group(
                Id::GroupFont,
                COLUMN_RIGHT,
                &[Font, Row(Key::ViewAmbiguousWidth)],
            ),
            group(
                Id::GroupSplit,
                COLUMN_LEFT,
                &[Row(Key::SplitSyncVscroll), Row(Key::SplitSyncHscroll)],
            ),
            group(
                Id::GroupTitleBar,
                COLUMN_FULL,
                &[Row(Key::ViewTitleActive), Row(Key::ViewTitleInactive)],
            ),
        ],
    },
    DialogPage {
        title: Id::PageMainMenu,
        name: "main_menu",
        groups: &[group(
            Id::GroupMainMenu,
            COLUMN_FULL,
            &[Row(Key::MenuAccessKeyParentheses), DialogRow::MainMenuTree],
        )],
    },
    DialogPage {
        title: Id::PageToolbar,
        name: "toolbar",
        groups: &[group(
            Id::GroupToolbar,
            COLUMN_FULL,
            &[
                Row(Key::ViewToolbarFlat),
                Row(Key::ViewToolbarWrap),
                Row(Key::ViewToolbarSearchBox),
                DialogRow::ToolbarSet,
            ],
        )],
    },
    DialogPage {
        title: Id::PageTabBar,
        name: "tab_bar",
        groups: &[
            bare(COLUMN_FULL, &[Row(Key::TabBarShow)]),
            group(
                Id::GroupTabAutomatic,
                COLUMN_FULL,
                &[
                    Row(Key::TabBarGroup),
                    Row(Key::TabBarRetainEmpty),
                    Row(Key::TabBarCloseOne),
                    Row(Key::TabBarOpenNewWindow),
                ],
            ),
            group(
                Id::GroupTabAppearance,
                COLUMN_FULL,
                &[
                    Row(Key::TabBarIcon),
                    Row(Key::TabBarSameWidth),
                    Row(Key::TabBarCloseButton),
                    DialogRow::TabFont,
                    Row(Key::TabBarSortList),
                    Row(Key::TabBarMultiLine),
                    Row(Key::TabBarPosition),
                    Row(Key::TabBarTitle),
                ],
            ),
            group(Id::GroupTabMisc, COLUMN_FULL, &[Row(Key::TabBarWheel)]),
        ],
    },
    DialogPage {
        title: Id::PageStatusBar,
        name: "status_bar",
        groups: &[
            group(
                Id::GroupStatusCode,
                COLUMN_FULL,
                &[
                    Row(Key::StatusUnicodeSjis),
                    Row(Key::StatusUnicodeJis),
                    Row(Key::StatusUnicodeEuc),
                    Row(Key::StatusUtf8Codepoint),
                    Row(Key::StatusSurrogateCodepoint),
                ],
            ),
            group(
                Id::GroupStatusCount,
                COLUMN_FULL,
                &[Row(Key::StatusSelectionBytes), Row(Key::StatusColumnByChar)],
            ),
        ],
    },
    DialogPage {
        title: Id::PageEdit,
        name: "edit",
        groups: &[
            group(
                Id::GroupCopy,
                COLUMN_LEFT,
                &[
                    Row(Key::EditCopyWrapBreaks),
                    Row(Key::EditCopyDeselect),
                    Row(Key::EditCopyNoSelection),
                    Row(Key::EditLineModePaste),
                    Row(Key::EditPasteConvertEol),
                ],
            ),
            group(
                Id::GroupFileDialogs,
                COLUMN_RIGHT,
                &[Row(Key::FileVistaDialog)],
            ),
            group(
                Id::GroupFileDialogStart,
                COLUMN_RIGHT,
                &[Row(Key::FileDialogStart), Row(Key::FileDialogFolder)],
            ),
            group(
                Id::GroupDnd,
                COLUMN_LEFT,
                &[Row(Key::EditDndEdit), Row(Key::EditDndSource)],
            ),
            group(
                Id::GroupOverwrite,
                COLUMN_LEFT,
                &[
                    Row(Key::EditOverwriteKeepEol),
                    Row(Key::EditOverwriteFillSpace),
                    Row(Key::EditBoxInputDeletes),
                ],
            ),
            group(
                Id::GroupEtc,
                COLUMN_RIGHT,
                &[
                    Row(Key::EditUnicodeEol),
                    Row(Key::EditBoxMoveLock),
                    Row(Key::EditSelectUrlOnClick),
                ],
            ),
        ],
    },
    DialogPage {
        title: Id::PageFile,
        name: "file",
        groups: &[
            group(
                Id::GroupFileLock,
                COLUMN_LEFT,
                &[
                    Row(Key::FileShareMode),
                    Row(Key::FileWatchUpdates),
                    Row(Key::FileAutoloadDelay),
                    Row(Key::FileUneditableIfUnwritable),
                ],
            ),
            group(
                Id::GroupSaving,
                COLUMN_RIGHT,
                &[
                    Row(Key::FileSaveUnmodified),
                    Row(Key::FileAutosave),
                    Row(Key::FileAutosaveMinutes),
                    Row(Key::RecoveryEnabled),
                ],
            ),
            group(
                Id::GroupSaveAllTypes,
                COLUMN_FULL,
                &[
                    Row(Key::FileSaveAllTypesNew),
                    Row(Key::FileSaveAllTypesExisting),
                ],
            ),
            group(
                Id::GroupFileOpen,
                COLUMN_FULL,
                &[
                    Row(Key::FileDropCloseOpen),
                    Row(Key::FileDropMax),
                    Row(Key::FileRestoreCaret),
                    Row(Key::FileRestoreBookmarks),
                    Row(Key::FileDecodeMimeHeader),
                    Row(Key::FileAskCodeChange),
                    Row(Key::FileWarnMissing),
                    Row(Key::FileWarnLarge),
                    Row(Key::FileWarnLargeMb),
                ],
            ),
        ],
    },
    DialogPage {
        title: Id::PageDisplay,
        name: "display",
        groups: &[
            bare(
                COLUMN_FULL,
                &[
                    Row(Key::DisplayPathEllipsis),
                    Row(Key::DisplayPathEllipsisChars),
                ],
            ),
            group(Id::GroupNameReplace, COLUMN_FULL, &[DialogRow::NameReplace]),
        ],
    },
    DialogPage {
        title: Id::PageBackup,
        name: "backup",
        groups: &[group(
            Id::GroupBackupCreate,
            COLUMN_FULL,
            &[
                Row(Key::BackupEnabled),
                BackupKind,
                Row(Key::BackupRetainExtension),
                Row(Key::BackupGenerations),
                BackupDatePart('Y'),
                BackupDatePart('M'),
                BackupDatePart('D'),
                BackupDatePart('h'),
                BackupDatePart('m'),
                BackupDatePart('s'),
                BackupDetailed,
                Row(Key::BackupFormat),
                BackupDateBase,
                Row(Key::BackupUseFolder),
                Row(Key::BackupFolder),
                Row(Key::BackupFolderRemovableOnly),
                Row(Key::BackupRecycle),
                Row(Key::BackupConfirm),
            ],
        )],
    },
    DialogPage {
        title: Id::PageFormat,
        name: "format",
        groups: &[
            group(
                Id::GroupDateFormat,
                COLUMN_FULL,
                &[Row(Key::FormatDateKind), Row(Key::FormatDate), DatePreview],
            ),
            group(
                Id::GroupTimeFormat,
                COLUMN_FULL,
                &[Row(Key::FormatTimeKind), Row(Key::FormatTime), TimePreview],
            ),
            group(
                Id::GroupHeaderNumbering,
                COLUMN_FULL,
                &[
                    Row(Key::OutlineHeadingMarks),
                    Row(Key::OutlineNumberedHeadings),
                ],
            ),
            group(Id::GroupQuote, COLUMN_FULL, &[Row(Key::FormatQuote)]),
            group(
                Id::GroupOutline,
                COLUMN_FULL,
                &[
                    Row(Key::OutlineAutoClose),
                    Row(Key::OutlineFocusOnJump),
                    Row(Key::OutlineSort),
                    Row(Key::OutlineIgnoreBlankBookmarks),
                ],
            ),
        ],
    },
    DialogPage {
        title: Id::PageSearch,
        name: "search",
        groups: &[
            group(
                Id::GroupSearchAll,
                COLUMN_FULL,
                &[
                    Row(Key::SearchDefaultFromCursor),
                    Row(Key::SearchShareConditions),
                    Row(Key::SearchRegexLibrary),
                    DialogRow::RegexStatus,
                ],
            ),
            group(
                Id::GroupGrep,
                COLUMN_FULL,
                &[Row(Key::GrepConfirmOnClose), Row(Key::GrepRealtime)],
            ),
            group(
                Id::GroupTagJump,
                COLUMN_FULL,
                &[Row(Key::GrepTagjumpEnter), Row(Key::GrepTagjumpDblclick)],
            ),
            group(
                Id::GroupTagFiles,
                COLUMN_FULL,
                &[
                    Row(Key::SearchTagfileSearch),
                    Row(Key::SearchTagfileSearchKeyword),
                ],
            ),
        ],
    },
    DialogPage {
        title: Id::PageKeyBindings,
        name: "keys",
        groups: &[group(
            Id::GroupKeyBindings,
            COLUMN_FULL,
            &[DialogRow::KeyBindings],
        )],
    },
    DialogPage {
        title: Id::PageCustomMenus,
        name: "custom_menus",
        groups: &[group(
            Id::GroupCustomMenus,
            COLUMN_FULL,
            &[DialogRow::CustomMenus],
        )],
    },
    DialogPage {
        title: Id::PageKeywords,
        name: "keywords",
        groups: &[group(
            Id::GroupKeywords,
            COLUMN_FULL,
            &[DialogRow::KeywordSets],
        )],
    },
    DialogPage {
        title: Id::PageAssist,
        name: "assist",
        groups: &[
            group(
                Id::GroupComplete,
                COLUMN_FULL,
                &[
                    Row(Key::CompleteEnter),
                    Row(Key::CompleteTab),
                    Row(Key::CompleteRight),
                ],
            ),
            group(Id::GroupExtHelp, COLUMN_FULL, &[Row(Key::AssistExtHelp)]),
            group(
                Id::GroupExtHtmlHelp,
                COLUMN_FULL,
                &[Row(Key::AssistExtHtmlHelp), Row(Key::AssistHtmlHelpSingle)],
            ),
            group(
                Id::GroupKeywordHelp,
                COLUMN_FULL,
                &[DialogRow::KeywordHelpFont],
            ),
            group(
                Id::GroupMigemo,
                COLUMN_FULL,
                &[Row(Key::MigemoDll), Row(Key::MigemoDict)],
            ),
        ],
    },
    DialogPage {
        title: Id::PageMacro,
        name: "macro",
        groups: &[group(
            Id::GroupMacro,
            COLUMN_FULL,
            &[Row(Key::MacroFolder), DialogRow::MacroFolderNote],
        )],
    },
];

/// タイプ別設定へ移行した項目。設定ファイルにあれば全タイプの既定値として読み込むが、
/// 共通設定ダイアログには表示せず、設定ファイル新規作成時も出力しない
pub const TYPE_LEVEL_KEYS: [Key; 18] = [
    Key::EditTabWidth,
    Key::EditInsertSpaces,
    Key::EditAutoIndent,
    Key::EditAutoIndentZenkakuSpace,
    Key::WrapMode,
    Key::WrapColumn,
    Key::ViewLineNumbers,
    Key::ViewRuler,
    Key::ViewShowSpace,
    Key::ViewShowTab,
    Key::ViewShowZenkakuSpace,
    Key::ViewShowEol,
    Key::ViewShowEof,
    Key::FileNewEncoding,
    Key::FileNewCodePage,
    Key::FileNewBom,
    Key::FileNewEol,
    Key::FileConfirmMixedEol,
];

/// 設定ファイルのテーブル名一覧(`ITEMS` 出現順)
pub fn tables() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for item in &ITEMS {
        if !out.contains(&item.table) {
            out.push(item.table);
        }
    }
    out
}

/// テーブル `table`・キー `name` の項目定義
pub fn find_item(table: &str, name: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.table == table && i.name == name)
}
