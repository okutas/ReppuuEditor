//! タイプ別設定ファイル(`types.toml`)の読み書きと、タイプごとの設定値解決ルール。
//!
//! 読み込み: 組み込みタイプと同一 `id` の `[[type]]` は記述された項目のみ上書きし、新規 `id` は追加する。
//! `[[keywords]]` は同一 `name` のセットを丸ごと置換する。無効箇所は設定ファイルと同様の `Problem` として記録し、
//! 当該項目のみ無視する。書き込み: 変更された項目の行のみ書き換える。

use std::fmt::Write as _;
use std::ops::Range;

use fancy_regex::Regex;
use reppuu_platform::FILE_TREE_SETTINGS_MAX;
use reppuu_syntax::{
    BlockComment, COMMENT_COLUMN_MAX, DEFAULT_ID, FIELD_COUNT, Field, HEREDOC_NONE, HEREDOC_PHP,
    HEREDOC_SHELL, Hue, KEYWORD_DICTS_MAX, KEYWORD_HELP_MENU_BOTTOM, KEYWORD_HELP_MENU_NONE,
    KEYWORD_HELP_MENU_TOP, KEYWORD_SETS_MAX, KeywordSet, OUTLINE_METHODS, Overlay,
    REGEX_PER_TYPE_MAX, RegexKeyword, SETS_PER_TYPE_MAX, Setting, StringEscape, TYPES_MAX, TypeDef,
    TypePatch, TypeTable, WORD_LEN_MAX, WORDS_PER_SET_MAX, parse_regex_keyword, valid_id,
};

use crate::guides::TAB_MARK_TEXT_DEFAULT;
use crate::items::{
    CSV_AUTO, CSV_DELIMITER_BAR, CSV_DELIMITER_COMMA, CSV_DELIMITER_SEMICOLON, CSV_DELIMITER_TAB,
    CSV_QUOTE_DOUBLE, CSV_QUOTE_NONE, CSV_QUOTE_SINGLE, DefaultValue, FONT_SIZE_MAX, ITEMS, Key,
    Kind, TSV_MODE_CSV, TSV_MODE_NORMAL, TSV_MODE_TSV, item_of, kind_hint, validate_kind,
};
use crate::lang::{Id, Lang, format_template, language, text as table_text};
use crate::settings::{Problem, ProblemKind, Settings, push_note};
use crate::toml::{Doc, EOL, Entry, LineKind, Scope, Value, render_string};

/// タイプ別項目 1 件の定義
#[derive(Clone, Copy, Debug)]
pub struct TypeItem {
    pub field: Field,
    /// `types.toml` 上のキー名
    pub name: &'static str,
    /// ダイアログ表示名の文字列 ID
    pub label: Id,
    pub kind: Kind,
    /// 共通設定(`settings.toml`)に対応する項目がある場合のキー。タイプ側で未指定時に参照する
    pub global: Option<Key>,
    /// 共通設定に対応項目が無い場合の既定値
    pub fallback: DefaultValue,
    /// 設定ファイルに付与する説明(1 行)の文字列 ID
    pub comment: Id,
}

const fn from_key(field: Field, name: &'static str, label: Id, key: Key) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: ITEMS[key as usize].kind,
        global: Some(key),
        fallback: DefaultValue::Bool(false),
        comment: ITEMS[key as usize].comment,
    }
}

const fn flag(field: Field, name: &'static str, label: Id, default: bool, comment: Id) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: Kind::Bool,
        global: None,
        fallback: DefaultValue::Bool(default),
        comment,
    }
}

const fn choice(
    field: Field,
    name: &'static str,
    label: Id,
    options: &'static [&'static str],
    default: &'static str,
    comment: Id,
) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: Kind::Choice(options),
        global: None,
        fallback: DefaultValue::Text(default),
        comment,
    }
}

/// 文字列項目(空文字可)
const fn text(field: Field, name: &'static str, label: Id, comment: Id) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: Kind::TextOrEmpty,
        global: None,
        fallback: DefaultValue::Text(""),
        comment,
    }
}

/// 文字列項目(空文字可、既定文字列あり)
const fn text_default(
    field: Field,
    name: &'static str,
    label: Id,
    default: &'static str,
    comment: Id,
) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: Kind::TextOrEmpty,
        global: None,
        fallback: DefaultValue::Text(default),
        comment,
    }
}

/// スマートインデントの選択肢
pub const SMART_INDENT_NONE: &str = "none";
pub const SMART_INDENT_CPP: &str = "cpp";
const SMART_INDENTS: &[&str] = &[SMART_INDENT_NONE, SMART_INDENT_CPP];

/// TSV/CSV モードの選択肢
const TSV_MODES: &[&str] = &[TSV_MODE_NORMAL, TSV_MODE_TSV, TSV_MODE_CSV];
/// CSV 区切り文字の選択肢
const CSV_DELIMITERS: &[&str] = &[
    CSV_AUTO,
    CSV_DELIMITER_COMMA,
    CSV_DELIMITER_TAB,
    CSV_DELIMITER_SEMICOLON,
    CSV_DELIMITER_BAR,
];
/// CSV 囲み文字の選択肢
const CSV_QUOTES: &[&str] = &[CSV_AUTO, CSV_QUOTE_DOUBLE, CSV_QUOTE_SINGLE, CSV_QUOTE_NONE];

/// タイプ別項目一覧(`Field` の並びと一致)
pub const TYPE_ITEMS: [TypeItem; FIELD_COUNT] = [
    from_key(
        Field::WrapMode,
        "wrap_mode",
        Id::TypeWrapMode,
        Key::WrapMode,
    ),
    from_key(
        Field::WrapColumn,
        "wrap_column",
        Id::TypeWrapColumn,
        Key::WrapColumn,
    ),
    from_key(
        Field::TabWidth,
        "tab_width",
        Id::TypeTabWidth,
        Key::EditTabWidth,
    ),
    from_key(
        Field::InsertSpaces,
        "insert_spaces",
        Id::TypeInsertSpaces,
        Key::EditInsertSpaces,
    ),
    from_key(
        Field::AutoIndent,
        "auto_indent",
        Id::TypeAutoIndent,
        Key::EditAutoIndent,
    ),
    from_key(
        Field::AutoIndentZenkakuSpace,
        "auto_indent_zenkaku_space",
        Id::TypeAutoIndentZenkaku,
        Key::EditAutoIndentZenkakuSpace,
    ),
    from_key(
        Field::LineNumbers,
        "show_line_numbers",
        Id::TypeLineNumbers,
        Key::ViewLineNumbers,
    ),
    from_key(Field::Ruler, "show_ruler", Id::TypeRuler, Key::ViewRuler),
    from_key(
        Field::ShowSpace,
        "show_space",
        Id::TypeShowSpace,
        Key::ViewShowSpace,
    ),
    from_key(
        Field::ShowZenkakuSpace,
        "show_zenkaku_space",
        Id::TypeShowZenkakuSpace,
        Key::ViewShowZenkakuSpace,
    ),
    from_key(
        Field::ShowTab,
        "show_tab",
        Id::TypeShowTab,
        Key::ViewShowTab,
    ),
    from_key(
        Field::ShowEol,
        "show_eol",
        Id::TypeShowEol,
        Key::ViewShowEol,
    ),
    from_key(
        Field::ShowEof,
        "show_eof",
        Id::TypeShowEof,
        Key::ViewShowEof,
    ),
    flag(
        Field::CursorLineUnderline,
        "cursor_line_underline",
        Id::TypeCursorLineUnderline,
        true,
        Id::NoteTypeCursorLineUnderline,
    ),
    flag(
        Field::CursorLineBackground,
        "cursor_line_background",
        Id::TypeCursorLineBackground,
        false,
        Id::NoteTypeCursorLineBackground,
    ),
    flag(
        Field::BracketHighlight,
        "bracket_highlight",
        Id::TypeBracketHighlight,
        true,
        Id::NoteTypeBracketHighlight,
    ),
    from_key(
        Field::NewEncoding,
        "new_encoding",
        Id::TypeNewEncoding,
        Key::FileNewEncoding,
    ),
    from_key(
        Field::NewCodePage,
        "new_code_page",
        Id::TypeNewCodePage,
        Key::FileNewCodePage,
    ),
    flag(
        Field::PreferCesu8,
        "prefer_cesu8",
        Id::TypePreferCesu8,
        false,
        Id::NoteTypePreferCesu8,
    ),
    from_key(Field::NewBom, "new_bom", Id::TypeNewBom, Key::FileNewBom),
    from_key(Field::NewEol, "new_eol", Id::TypeNewEol, Key::FileNewEol),
    from_key(
        Field::ConfirmMixedEol,
        "confirm_mixed_eol",
        Id::TypeConfirmMixedEol,
        Key::FileConfirmMixedEol,
    ),
    choice(
        Field::TsvMode,
        "tsv_mode",
        Id::TypeTsvMode,
        TSV_MODES,
        TSV_MODE_NORMAL,
        Id::NoteTypeTsvMode,
    ),
    choice(
        Field::CsvDelimiter,
        "csv_delimiter",
        Id::TypeCsvDelimiter,
        CSV_DELIMITERS,
        CSV_AUTO,
        Id::NoteTypeCsvDelimiter,
    ),
    choice(
        Field::CsvQuote,
        "csv_quote",
        Id::TypeCsvQuote,
        CSV_QUOTES,
        CSV_AUTO,
        Id::NoteTypeCsvQuote,
    ),
    flag(
        Field::CsvColumnColors,
        "csv_column_colors",
        Id::TypeCsvColumnColors,
        false,
        Id::NoteTypeCsvColumnColors,
    ),
    flag(
        Field::CsvHeader,
        "csv_header",
        Id::TypeCsvHeader,
        true,
        Id::NoteTypeCsvHeader,
    ),
    choice(
        Field::SmartIndent,
        "smart_indent",
        Id::TypeSmartIndent,
        SMART_INDENTS,
        SMART_INDENT_NONE,
        Id::NoteTypeSmartIndent,
    ),
    text(
        Field::IndentChars,
        "indent_chars",
        Id::TypeIndentChars,
        Id::NoteTypeIndentChars,
    ),
    flag(
        Field::TrimOnNewline,
        "trim_on_newline",
        Id::TypeTrimOnNewline,
        false,
        Id::NoteTypeTrimOnNewline,
    ),
    text(
        Field::WordFile,
        "word_file",
        Id::TypeWordFile,
        Id::NoteTypeWordFile,
    ),
    flag(
        Field::CompleteIgnoreCase,
        "complete_ignore_case",
        Id::TypeCompleteIgnoreCase,
        false,
        Id::NoteTypeCompleteIgnoreCase,
    ),
    flag(
        Field::CompleteFromFile,
        "complete_from_file",
        Id::TypeCompleteFromFile,
        true,
        Id::NoteTypeCompleteFromFile,
    ),
    flag(
        Field::CompleteKeywords,
        "complete_keywords",
        Id::TypeCompleteKeywords,
        false,
        Id::NoteTypeCompleteKeywords,
    ),
    int(
        Field::LineNumberDigits,
        "line_number_digits",
        Id::TypeLineNumberDigits,
        LINE_NUMBER_DIGITS_MIN,
        LINE_NUMBER_DIGITS_MAX,
        LINE_NUMBER_DIGITS_DEFAULT,
        Id::NoteTypeLineNumberDigits,
    ),
    choice(
        Field::LineNumberSeparator,
        "line_number_separator",
        Id::TypeLineNumberSeparator,
        LINE_NUMBER_SEPARATORS,
        SEPARATOR_LINE,
        Id::NoteTypeLineNumberSeparator,
    ),
    TypeItem {
        field: Field::LineNumberSeparatorChar,
        name: "line_number_separator_char",
        label: Id::TypeLineNumberSeparatorCharLabel,
        kind: Kind::Text,
        global: None,
        fallback: DefaultValue::Text(SEPARATOR_CHAR_DEFAULT),
        comment: Id::NoteTypeLineNumberSeparatorChar,
    },
    flag(
        Field::SmartIndentIgnoreStrings,
        "smart_indent_ignore_strings",
        Id::TypeSmartIndentIgnoreStrings,
        true,
        Id::NoteTypeSmartIndentIgnoreStrings,
    ),
    flag(
        Field::SmartIndentIgnoreComments,
        "smart_indent_ignore_comments",
        Id::TypeSmartIndentIgnoreComments,
        true,
        Id::NoteTypeSmartIndentIgnoreComments,
    ),
    flag(
        Field::SmartIndentSplitUndo,
        "smart_indent_split_undo",
        Id::TypeSmartIndentSplitUndo,
        false,
        Id::NoteTypeSmartIndentSplitUndo,
    ),
    flag(
        Field::DetectIndentStyle,
        "detect_indent_style",
        Id::TypeDetectIndentStyle,
        false,
        Id::NoteTypeDetectIndentStyle,
    ),
    choice(
        Field::ImeSwitch,
        "ime_switch",
        Id::TypeImeSwitch,
        IME_SWITCHES,
        IME_SWITCH_AS_IS,
        Id::NoteTypeImeSwitch,
    ),
    choice(
        Field::ImeState,
        "ime_state",
        Id::TypeImeState,
        IME_STATES,
        IME_STATE_DEFAULT,
        Id::NoteTypeImeState,
    ),
    flag(
        Field::DocIcon,
        "doc_icon",
        Id::TypeDocIcon,
        false,
        Id::NoteTypeDocIcon,
    ),
    flag(
        Field::WordWrap,
        "word_wrap",
        Id::TypeWordWrap,
        false,
        Id::NoteTypeWordWrap,
    ),
    flag(
        Field::KinsokuHead,
        "kinsoku_head",
        Id::TypeKinsokuHead,
        false,
        Id::NoteTypeKinsokuHead,
    ),
    text_default(
        Field::KinsokuHeadChars,
        "kinsoku_head_chars",
        Id::TypeKinsokuHeadChars,
        KINSOKU_HEAD_DEFAULT,
        Id::NoteTypeKinsokuHeadChars,
    ),
    flag(
        Field::KinsokuTail,
        "kinsoku_tail",
        Id::TypeKinsokuTail,
        false,
        Id::NoteTypeKinsokuTail,
    ),
    text_default(
        Field::KinsokuTailChars,
        "kinsoku_tail_chars",
        Id::TypeKinsokuTailChars,
        KINSOKU_TAIL_DEFAULT,
        Id::NoteTypeKinsokuTailChars,
    ),
    flag(
        Field::HangPunctuation,
        "hang_punctuation",
        Id::TypeHangPunctuation,
        false,
        Id::NoteTypeHangPunctuation,
    ),
    flag(
        Field::HangEol,
        "hang_eol",
        Id::TypeHangEol,
        true,
        Id::NoteTypeHangEol,
    ),
    flag(
        Field::HideHangingMargin,
        "hide_hanging_margin",
        Id::TypeHideHangingMargin,
        false,
        Id::NoteTypeHideHangingMargin,
    ),
    choice(
        Field::WrapIndent,
        "wrap_indent",
        Id::TypeWrapIndent,
        WRAP_INDENTS,
        WRAP_INDENT_NONE,
        Id::NoteTypeWrapIndent,
    ),
    choice(
        Field::LineNumberUnit,
        "line_number_unit",
        Id::TypeLineNumberUnit,
        LINE_NUMBER_UNITS,
        LINE_NUMBER_UNIT_LOGICAL,
        Id::NoteTypeLineNumberUnit,
    ),
    flag(
        Field::ShowWrapMark,
        "show_wrap_mark",
        Id::TypeShowWrapMark,
        false,
        Id::NoteTypeShowWrapMark,
    ),
    flag(
        Field::UseTypeFont,
        "use_type_font",
        Id::TypeUseTypeFont,
        false,
        Id::NoteTypeUseTypeFont,
    ),
    text(
        Field::TypeFontFace,
        "type_font_face",
        Id::TypeFontButton,
        Id::NoteTypeTypeFontFace,
    ),
    TypeItem {
        field: Field::TypeFontSize,
        name: "type_font_size",
        label: Id::TypeFontButton,
        kind: Kind::Float {
            min: 0.0,
            max: FONT_SIZE_MAX,
        },
        global: None,
        fallback: DefaultValue::Float(0.0),
        comment: Id::NoteTypeTypeFontSize,
    },
    int(
        Field::CharSpacing,
        "char_spacing",
        Id::TypeCharSpacing,
        0,
        CHAR_SPACING_MAX,
        0,
        Id::NoteTypeCharSpacing,
    ),
    int(
        Field::LineSpacing,
        "line_spacing",
        Id::TypeLineSpacing,
        0,
        LINE_SPACING_MAX,
        0,
        Id::NoteTypeLineSpacing,
    ),
    choice(
        Field::TabMark,
        "tab_mark",
        Id::TypeTabMark,
        TAB_MARKS,
        TAB_MARK_TEXT,
        Id::NoteTypeTabMark,
    ),
    text_default(
        Field::TabMarkText,
        "tab_mark_text",
        Id::TypeTabMarkString,
        TAB_MARK_TEXT_DEFAULT,
        Id::NoteTypeTabMarkText,
    ),
    text(
        Field::VerticalLines,
        "vertical_lines",
        Id::TypeVerticalLines,
        Id::NoteTypeVerticalLines,
    ),
    flag(
        Field::ShowCursorColumn,
        "show_cursor_column",
        Id::ColorCursorColumn,
        false,
        Id::NoteTypeShowCursorColumn,
    ),
    flag(
        Field::ShowEvenLines,
        "show_even_lines",
        Id::ColorEvenLine,
        false,
        Id::NoteTypeShowEvenLines,
    ),
    flag(
        Field::ShowControlCodes,
        "show_control_codes",
        Id::ColorControlCode,
        false,
        Id::NoteTypeShowControlCodes,
    ),
    flag(
        Field::ShowVerticalLines,
        "show_vertical_lines",
        Id::ColorVerticalLine,
        false,
        Id::NoteTypeShowVerticalLines,
    ),
    flag(
        Field::ShowNoteLines,
        "show_note_lines",
        Id::ColorNoteLine,
        false,
        Id::NoteTypeShowNoteLines,
    ),
    choice(
        Field::Heredoc,
        "heredoc",
        Id::TypeHeredoc,
        HEREDOC_STYLES,
        HEREDOC_NONE,
        Id::NoteTypeHeredoc,
    ),
    flag(
        Field::ShowMinimapView,
        "show_minimap_view",
        Id::ColorMinimapView,
        true,
        Id::NoteTypeShowMinimapView,
    ),
    text(
        Field::BackgroundImage,
        "background_image",
        Id::TypeBackgroundImage,
        Id::NoteTypeBackgroundImage,
    ),
    choice(
        Field::BackgroundPosition,
        "background_position",
        Id::TypeBackgroundPosition,
        BACKGROUND_POSITIONS,
        BACKGROUND_TOP_LEFT,
        Id::NoteTypeBackgroundPosition,
    ),
    int(
        Field::BackgroundOffsetX,
        "background_offset_x",
        Id::TypeBackgroundOffsetX,
        -BACKGROUND_OFFSET_MAX,
        BACKGROUND_OFFSET_MAX,
        0,
        Id::NoteTypeBackgroundOffsetX,
    ),
    int(
        Field::BackgroundOffsetY,
        "background_offset_y",
        Id::TypeBackgroundOffsetY,
        -BACKGROUND_OFFSET_MAX,
        BACKGROUND_OFFSET_MAX,
        0,
        Id::NoteTypeBackgroundOffsetY,
    ),
    flag(
        Field::BackgroundRepeatX,
        "background_repeat_x",
        Id::TypeBackgroundRepeatX,
        false,
        Id::NoteTypeBackgroundRepeatX,
    ),
    flag(
        Field::BackgroundRepeatY,
        "background_repeat_y",
        Id::TypeBackgroundRepeatY,
        false,
        Id::NoteTypeBackgroundRepeatY,
    ),
    flag(
        Field::BackgroundScrollX,
        "background_scroll_x",
        Id::TypeBackgroundScrollX,
        false,
        Id::NoteTypeBackgroundScrollX,
    ),
    flag(
        Field::BackgroundScrollY,
        "background_scroll_y",
        Id::TypeBackgroundScrollY,
        false,
        Id::NoteTypeBackgroundScrollY,
    ),
    int(
        Field::BackgroundOpacity,
        "background_opacity",
        Id::TypeBackgroundOpacity,
        0,
        BACKGROUND_OPACITY_MAX,
        BACKGROUND_OPACITY_MAX,
        Id::NoteTypeBackgroundOpacity,
    ),
    text(
        Field::ExtHelp,
        "ext_help",
        Id::TypeExtHelp,
        Id::NoteTypeExtHelp,
    ),
    text(
        Field::ExtHtmlHelp,
        "ext_html_help",
        Id::TypeExtHtmlHelp,
        Id::NoteTypeExtHtmlHelp,
    ),
    flag(
        Field::HtmlHelpSingle,
        "html_help_single",
        Id::TypeHtmlHelpSingle,
        true,
        Id::NoteTypeHtmlHelpSingle,
    ),
    flag(
        Field::KeywordHelp,
        "keyword_help",
        Id::TypeKeywordHelp,
        false,
        Id::NoteTypeKeywordHelp,
    ),
    flag(
        Field::KeywordHelpAll,
        "keyword_help_all",
        Id::TypeKeywordHelpAll,
        false,
        Id::NoteTypeKeywordHelpAll,
    ),
    flag(
        Field::KeywordHelpShowWord,
        "keyword_help_show_word",
        Id::TypeKeywordHelpShowWord,
        true,
        Id::NoteTypeKeywordHelpShowWord,
    ),
    flag(
        Field::KeywordHelpPrefix,
        "keyword_help_prefix",
        Id::TypeKeywordHelpPrefix,
        false,
        Id::NoteTypeKeywordHelpPrefix,
    ),
    choice(
        Field::KeywordHelpMenu,
        "keyword_help_menu",
        Id::TypeKeywordHelpMenu,
        KEYWORD_HELP_MENUS,
        KEYWORD_HELP_MENU_TOP,
        Id::NoteTypeKeywordHelpMenu,
    ),
];

/// キーワードヘルプ表示中の右クリックメニュー選択肢
const KEYWORD_HELP_MENUS: &[&str] = &[
    KEYWORD_HELP_MENU_NONE,
    KEYWORD_HELP_MENU_TOP,
    KEYWORD_HELP_MENU_BOTTOM,
];

/// 背景画像の位置の選択肢
pub const BACKGROUND_TOP_LEFT: &str = "top_left";
pub const BACKGROUND_TOP: &str = "top";
pub const BACKGROUND_TOP_RIGHT: &str = "top_right";
pub const BACKGROUND_LEFT: &str = "left";
pub const BACKGROUND_CENTER: &str = "center";
pub const BACKGROUND_RIGHT: &str = "right";
pub const BACKGROUND_BOTTOM_LEFT: &str = "bottom_left";
pub const BACKGROUND_BOTTOM: &str = "bottom";
pub const BACKGROUND_BOTTOM_RIGHT: &str = "bottom_right";
const BACKGROUND_POSITIONS: &[&str] = &[
    BACKGROUND_TOP_LEFT,
    BACKGROUND_TOP,
    BACKGROUND_TOP_RIGHT,
    BACKGROUND_LEFT,
    BACKGROUND_CENTER,
    BACKGROUND_RIGHT,
    BACKGROUND_BOTTOM_LEFT,
    BACKGROUND_BOTTOM,
    BACKGROUND_BOTTOM_RIGHT,
];
/// 背景画像のオフセット範囲(論理ピクセル、±)と不透明度上限(%)
pub const BACKGROUND_OFFSET_MAX: i64 = 9999;
pub const BACKGROUND_OPACITY_MAX: i64 = 100;

/// ヒアドキュメント構文の選択肢
const HEREDOC_STYLES: &[&str] = &[HEREDOC_NONE, HEREDOC_PHP, HEREDOC_SHELL];

/// 文字間隔・行間隔の上限
pub const CHAR_SPACING_MAX: i64 = 64;
pub const LINE_SPACING_MAX: i64 = 128;
/// TAB 表示方式の選択肢
pub const TAB_MARK_TEXT: &str = "text";
pub const TAB_MARK_SHORT_ARROW: &str = "short_arrow";
pub const TAB_MARK_LONG_ARROW: &str = "long_arrow";
const TAB_MARKS: &[&str] = &[TAB_MARK_TEXT, TAB_MARK_SHORT_ARROW, TAB_MARK_LONG_ARROW];

/// 行頭・行末禁則文字の既定値
pub const KINSOKU_HEAD_DEFAULT: &str = "、。，．・：；？！゛゜ヽヾゝゞ々ー）］｝〕〉》」』】〙〗’”ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ!),.:;?]}｡｣､･ｧｨｩｪｫｬｭｮｯｰﾞﾟ";
pub const KINSOKU_TAIL_DEFAULT: &str = "（［｛〔〈《「『【〘〖‘“([{｢";
/// 禁則文字欄の文字数上限
pub const KINSOKU_CHARS_MAX_LEN: usize = 200;

/// 折り返し行のインデント方式の選択肢
pub const WRAP_INDENT_NONE: &str = "none";
pub const WRAP_INDENT_TAB: &str = "tab";
pub const WRAP_INDENT_LINE_START: &str = "line_start";
const WRAP_INDENTS: &[&str] = &[WRAP_INDENT_NONE, WRAP_INDENT_TAB, WRAP_INDENT_LINE_START];
/// 行番号の単位の選択肢
pub const LINE_NUMBER_UNIT_LOGICAL: &str = "logical";
pub const LINE_NUMBER_UNIT_ROW: &str = "row";
const LINE_NUMBER_UNITS: &[&str] = &[LINE_NUMBER_UNIT_LOGICAL, LINE_NUMBER_UNIT_ROW];

/// 起動時 IME ON/OFF の選択肢
pub const IME_SWITCH_AS_IS: &str = "as_is";
pub const IME_SWITCH_ON: &str = "on";
pub const IME_SWITCH_OFF: &str = "off";
const IME_SWITCHES: &[&str] = &[IME_SWITCH_AS_IS, IME_SWITCH_ON, IME_SWITCH_OFF];
/// 起動時 IME 入力モードの選択肢
pub const IME_STATE_DEFAULT: &str = "default";
pub const IME_STATE_FULL: &str = "full";
pub const IME_STATE_FULL_HIRA: &str = "full_hira";
pub const IME_STATE_FULL_KATA: &str = "full_kata";
pub const IME_STATE_NO_CONV: &str = "no_conv";
const IME_STATES: &[&str] = &[
    IME_STATE_DEFAULT,
    IME_STATE_FULL,
    IME_STATE_FULL_HIRA,
    IME_STATE_FULL_KATA,
    IME_STATE_NO_CONV,
];

/// 行番号最小桁数の範囲と既定値
pub const LINE_NUMBER_DIGITS_MIN: i64 = 2;
pub const LINE_NUMBER_DIGITS_MAX: i64 = 10;
pub const LINE_NUMBER_DIGITS_DEFAULT: i64 = 3;
/// 行番号区切り方式の選択肢
pub const SEPARATOR_NONE: &str = "none";
pub const SEPARATOR_LINE: &str = "line";
pub const SEPARATOR_CHAR: &str = "char";
const LINE_NUMBER_SEPARATORS: &[&str] = &[SEPARATOR_NONE, SEPARATOR_LINE, SEPARATOR_CHAR];
/// 区切り文字の既定値
pub const SEPARATOR_CHAR_DEFAULT: &str = ":";

/// 区切り文字として妥当か(半角 ASCII 印字文字 1 文字)
pub fn valid_separator_char(s: &str) -> bool {
    let mut chars = s.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if c.is_ascii_graphic())
}

/// 整数項目(`min`〜`max`)
const fn int(
    field: Field,
    name: &'static str,
    label: Id,
    min: i64,
    max: i64,
    default: i64,
    comment: Id,
) -> TypeItem {
    TypeItem {
        field,
        name,
        label,
        kind: Kind::Int { min, max },
        global: None,
        fallback: DefaultValue::Int(default),
        comment,
    }
}

// `Field` と `TYPE_ITEMS` の順序一致をコンパイル時に検証する
const _: () = {
    let mut i = 0;
    while i < FIELD_COUNT {
        assert!(TYPE_ITEMS[i].field as usize == i);
        i += 1;
    }
};

/// 選択肢表示名 ID の接頭辞(`<接頭辞>.<値>`)
pub fn option_label_base(item: &TypeItem) -> &'static str {
    match item.field {
        Field::WrapMode => "type.wrap_mode",
        Field::TsvMode => "type.tsv_mode",
        Field::CsvDelimiter => "type.csv_delimiter",
        Field::CsvQuote => "type.csv_quote",
        Field::SmartIndent => "type.smart_indent",
        Field::LineNumberSeparator => "type.line_number_separator",
        Field::ImeSwitch => "type.ime_switch",
        Field::ImeState => "type.ime_state",
        Field::WrapIndent => "type.wrap_indent",
        Field::LineNumberUnit => "type.line_number_unit",
        Field::TabMark => "type.tab_mark",
        Field::Heredoc => "type.heredoc",
        Field::BackgroundPosition => "type.background_position",
        Field::KeywordHelpMenu => "type.keyword_help_menu",
        _ => "",
    }
}

impl TypeItem {
    pub fn default_value(&self) -> Value {
        match self.global {
            Some(key) => item_of(key).default_value(),
            None => match self.fallback {
                DefaultValue::Bool(b) => Value::Bool(b),
                DefaultValue::Int(n) => Value::Int(n),
                DefaultValue::Float(f) => Value::Float(f),
                DefaultValue::Text(s) => Value::Text(s.to_string()),
                DefaultValue::EmptyList => Value::List(Vec::new()),
            },
        }
    }

    pub fn validate(&self, value: &Value) -> Option<Value> {
        validate_kind(self.kind, value)
    }

    /// 設定ファイルのコメントに添える値形式ヒント
    pub fn value_hint(&self, lang: Lang) -> String {
        kind_hint(self.kind, lang)
    }
}

/// タイプ設定用の `Setting` に変換する(真偽値・整数・小数・文字列のみ)
pub fn value_to_setting(value: &Value) -> Option<Setting> {
    match value {
        Value::Bool(b) => Some(Setting::Bool(*b)),
        Value::Int(n) => Some(Setting::Int(*n)),
        Value::Float(f) => Some(Setting::Float(*f)),
        Value::Text(s) => Some(Setting::Text(s.clone())),
        _ => None,
    }
}

pub fn setting_to_value(setting: &Setting) -> Value {
    match setting {
        Setting::Bool(b) => Value::Bool(*b),
        Setting::Int(n) => Value::Int(*n),
        Setting::Float(f) => Value::Float(*f),
        Setting::Text(s) => Value::Text(s.clone()),
    }
}

/// 対象タイプにおいて実効となる項目値一式
#[derive(Clone, Debug, PartialEq)]
pub struct TypeValues {
    values: Vec<Value>,
}

impl TypeValues {
    pub fn get(&self, field: Field) -> &Value {
        &self.values[field as usize]
    }

    pub fn bool(&self, field: Field) -> bool {
        matches!(self.get(field), Value::Bool(true))
    }

    pub fn int(&self, field: Field) -> i64 {
        match self.get(field) {
            Value::Int(n) => *n,
            _ => 0,
        }
    }

    pub fn text(&self, field: Field) -> &str {
        match self.get(field) {
            Value::Text(s) => s,
            _ => "",
        }
    }

    pub fn float(&self, field: Field) -> f64 {
        match self.get(field) {
            Value::Float(f) => *f,
            Value::Int(n) => *n as f64,
            _ => 0.0,
        }
    }
}

/// 値の解決順: タイプ別指定値 → 共通設定値 → 組み込み既定値
pub fn resolve_type(def: &TypeDef, settings: &Settings) -> TypeValues {
    let values = TYPE_ITEMS
        .iter()
        .map(|item| match def.field(item.field) {
            Some(s) => setting_to_value(s),
            None => match item.global {
                Some(key) => settings.get(key).clone(),
                None => item.default_value(),
            },
        })
        .collect();
    TypeValues { values }
}

// ---- 読み込み ----

/// `types.toml` の読み込み結果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypesLoaded {
    pub overlay: Overlay,
    pub problems: Vec<Problem>,
}

impl TypesLoaded {
    /// 組み込み定義にオーバーレイを適用した `TypeTable`
    pub fn table(&self) -> TypeTable {
        TypeTable::build(&self.overlay)
    }
}

struct Sink {
    problems: Vec<Problem>,
}

impl Sink {
    fn add(&mut self, line: usize, kind: ProblemKind, detail: impl Into<String>) {
        self.problems.push(Problem {
            line,
            kind,
            detail: detail.into(),
        });
    }
}

/// パース途中の `[[type]]` 1 件
struct Draft {
    patch: TypePatch,
    line: usize,
    id_given: bool,
    name_given: bool,
    ext_given: bool,
    enabled: bool,
    seen: Vec<String>,
    keywords_line: usize,
    regex_line: usize,
}

impl Draft {
    /// `line` 行目の見出しから開始した空の `Draft`
    fn new(line: usize) -> Self {
        Self {
            patch: TypePatch::new(""),
            line,
            id_given: false,
            name_given: false,
            ext_given: false,
            enabled: true,
            seen: Vec::new(),
            keywords_line: line,
            regex_line: line,
        }
    }
}

/// パース途中の `[[keywords]]` 1 件
struct SetDraft {
    line: usize,
    name: Option<String>,
    ignore_case: bool,
    words: Vec<String>,
    words_line: usize,
    seen: Vec<String>,
    enabled: bool,
    /// 改名された組み込みセットの旧名
    builtin: Option<String>,
}

fn as_text(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::Text(s)) => Some(s),
        _ => None,
    }
}

fn as_bool(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn as_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    }
}

fn as_list(v: Option<&Value>) -> Option<&Vec<String>> {
    match v {
        Some(Value::List(l)) => Some(l),
        _ => None,
    }
}

const TYPE_KEYS: [&str; 33] = [
    "id",
    "name",
    "name_en",
    "extensions",
    "enabled",
    "line_comment",
    "line_comment2",
    "line_comment3",
    "line_comment_column",
    "line_comment2_column",
    "line_comment3_column",
    "block_comment",
    "block_comment2",
    "string_escape",
    "string_single_line",
    "string_to_eol",
    "keywords",
    "regex_keywords",
    "color_comment",
    "color_single_quote",
    "color_double_quote",
    "color_number",
    "color_url",
    "color_keywords",
    "color_regex",
    "color_if0",
    "color_heredoc",
    "outline",
    "outline_rule_file",
    "file_tree_load_folder_files",
    "file_tree_default_file",
    "file_tree_items",
    "keyword_help_dicts",
];

fn is_type_key(key: &str) -> bool {
    TYPE_KEYS.contains(&key) || TYPE_ITEMS.iter().any(|i| i.name == key)
}

fn block_comment_of(list: &[String]) -> Option<Option<BlockComment>> {
    match list {
        [] => Some(None),
        [start, end] if !start.is_empty() && !end.is_empty() => Some(Some(BlockComment {
            start: start.clone(),
            end: end.clone(),
        })),
        _ => None,
    }
}

/// 無効化された組み込みセット名一覧
fn removed_set_names<'a>(sets: &'a [SetDraft], builtin_names: &[String]) -> Vec<&'a str> {
    sets.iter()
        .filter(|s| !s.enabled && s.builtin.is_none())
        .filter_map(|s| s.name.as_deref())
        .filter(|n| builtin_names.iter().any(|b| b == n))
        .collect()
}

/// 改名適用後の組み込みセット名一覧(無効化分を除く)。
/// `accepted` は受理された改名フラグ(`sets` と同一順序)
fn kept_set_names(sets: &[SetDraft], builtin_names: &[String], accepted: &[bool]) -> Vec<String> {
    let removed = removed_set_names(sets, builtin_names);
    let mut out: Vec<String> = Vec::new();
    for b in builtin_names {
        if removed.contains(&b.as_str()) {
            continue;
        }
        let away = sets
            .iter()
            .zip(accepted)
            .any(|(s, a)| *a && s.builtin.as_deref() == Some(b.as_str()));
        if !away {
            out.push(b.clone());
        }
    }
    for (s, a) in sets.iter().zip(accepted) {
        if *a && let Some(name) = &s.name {
            out.push(name.clone());
        }
    }
    out
}

/// 組み込みセットの改名候補のうち受理するものを判定する(`sets` と同一順序の bool 配列)。
/// 改名元が組み込みセットで無効化されておらず、新名と異なり、同じ元名への先行改名が無いことが前提。
/// さらに、全改名適用後の名前同士や追加セット名と衝突する改名は却下する
/// (却下で旧名が戻って別項目と衝突する場合も、衝突分のみ順に却下する)
fn accepted_renames(sets: &[SetDraft], builtin_names: &[String]) -> Vec<bool> {
    let removed = removed_set_names(sets, builtin_names);
    let mut accepted: Vec<bool> = sets
        .iter()
        .map(|s| match (&s.name, &s.builtin) {
            (Some(name), Some(b)) => {
                s.enabled
                    && builtin_names.contains(b)
                    && b != name
                    && !removed.contains(&b.as_str())
            }
            _ => false,
        })
        .collect();
    for i in 0..sets.len() {
        for j in i + 1..sets.len() {
            if accepted[i] && accepted[j] && sets[i].builtin == sets[j].builtin {
                accepted[j] = false;
            }
        }
    }
    loop {
        let mut names = kept_set_names(sets, builtin_names, &accepted);
        // 追加セット(組み込み名を上書きするものを除く)の名前
        let builtin_kept: Vec<String> = names.clone();
        for (s, a) in sets.iter().zip(&accepted) {
            if let (false, true, Some(name)) = (*a, s.enabled, &s.name)
                && s.builtin.is_none()
                && !builtin_kept.contains(name)
            {
                names.push(name.clone());
            }
        }
        let mut changed = false;
        for (i, s) in sets.iter().enumerate() {
            if accepted[i]
                && let Some(name) = &s.name
                && names.iter().filter(|n| *n == name).count() > 1
            {
                accepted[i] = false;
                changed = true;
            }
        }
        if !changed {
            return accepted;
        }
    }
}

/// `[[type]]` の 1 行を `Draft` に適用する。無効値なら false
fn apply_type_entry(d: &mut Draft, key: &str, value: Option<&Value>, number: usize) -> bool {
    let p = &mut d.patch;
    if let Some(item) = TYPE_ITEMS.iter().find(|i| i.name == key) {
        return value
            .and_then(|v| item.validate(v))
            .filter(|v| {
                item.field != Field::LineNumberSeparatorChar
                    || matches!(v, Value::Text(s) if valid_separator_char(s))
            })
            .and_then(|v| value_to_setting(&v))
            .map(|s| p.fields[item.field as usize] = Some(s))
            .is_some();
    }
    let line_index = |k: &str| match k {
        "line_comment" | "line_comment_column" => 0,
        "line_comment2" | "line_comment2_column" => 1,
        _ => 2,
    };
    match key {
        "id" => as_text(value)
            .map(str::trim)
            .filter(|s| valid_id(s))
            .map(|s| {
                p.id = s.to_string();
                d.id_given = true;
            })
            .is_some(),
        "name" => as_text(value)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                p.name = Some(s.to_string());
                d.name_given = true;
            })
            .is_some(),
        "name_en" => as_text(value)
            .map(|s| p.name_en = Some(s.trim().to_string()))
            .is_some(),
        "extensions" => as_text(value)
            .map(|s| {
                p.extensions = Some(s.trim().to_string());
                d.ext_given = !s.trim().is_empty();
            })
            .is_some(),
        "enabled" => as_bool(value).map(|b| d.enabled = b).is_some(),
        "line_comment" | "line_comment2" | "line_comment3" => as_text(value)
            .map(|s| p.line_comment[line_index(key)] = Some(s.to_string()))
            .is_some(),
        "line_comment_column" | "line_comment2_column" | "line_comment3_column" => as_int(value)
            .filter(|n| (0..=i64::from(COMMENT_COLUMN_MAX)).contains(n))
            .map(|n| p.line_comment_column[line_index(key)] = Some(n as u32))
            .is_some(),
        "block_comment" | "block_comment2" => as_list(value)
            .and_then(|l| block_comment_of(l))
            .map(|b| p.block_comment[usize::from(key == "block_comment2")] = Some(b))
            .is_some(),
        "string_escape" => as_text(value)
            .and_then(StringEscape::from_name)
            .map(|e| p.string_escape = Some(e))
            .is_some(),
        "string_single_line" => as_bool(value)
            .map(|b| p.string_single_line = Some(b))
            .is_some(),
        "string_to_eol" => as_bool(value).map(|b| p.string_to_eol = Some(b)).is_some(),
        "keywords" => {
            d.keywords_line = number;
            as_list(value)
                .map(|l| p.keywords = Some(l.iter().map(|s| s.trim().to_string()).collect()))
                .is_some()
        }
        "regex_keywords" => {
            d.regex_line = number;
            as_list(value)
                .map(|l| p.regex_keywords = Some(l.clone()))
                .is_some()
        }
        "file_tree_load_folder_files" => as_bool(value)
            .map(|b| p.file_tree_load_folder_files = Some(b))
            .is_some(),
        "file_tree_default_file" => as_text(value)
            .map(|s| p.file_tree_default_file = Some(s.trim().to_string()))
            .is_some(),
        "file_tree_items" => as_list(value)
            .map(|l| p.file_tree_items = Some(l.clone()))
            .is_some(),
        "keyword_help_dicts" => as_list(value)
            .map(|l| p.keyword_help_dicts = Some(l.clone()))
            .is_some(),
        "color_comment" => as_bool(value).map(|b| p.color_comment = Some(b)).is_some(),
        "color_single_quote" => as_bool(value)
            .map(|b| p.color_single_quote = Some(b))
            .is_some(),
        "color_double_quote" => as_bool(value)
            .map(|b| p.color_double_quote = Some(b))
            .is_some(),
        "color_number" => as_bool(value).map(|b| p.color_number = Some(b)).is_some(),
        "color_url" => as_bool(value).map(|b| p.color_url = Some(b)).is_some(),
        "color_keywords" => as_bool(value).map(|b| p.color_keywords = Some(b)).is_some(),
        "color_regex" => as_bool(value).map(|b| p.color_regex = Some(b)).is_some(),
        "color_if0" => as_bool(value).map(|b| p.color_if0 = Some(b)).is_some(),
        "color_heredoc" => as_bool(value).map(|b| p.color_heredoc = Some(b)).is_some(),
        "outline" => as_text(value)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| OUTLINE_METHODS.contains(&s.as_str()))
            .map(|s| p.outline = Some(s))
            .is_some(),
        "outline_rule_file" => as_text(value)
            .filter(|s| !s.trim().is_empty())
            .map(|s| p.outline_rule_file = Some(s.trim().to_string()))
            .is_some(),
        _ => false,
    }
}

/// 正規表現キーワードが構文上有効で、色項目名が正しく、正規表現としてコンパイルできるか
pub fn regex_keyword_ok(text: &str) -> bool {
    let Some(RegexKeyword {
        color,
        pattern,
        ignore_case,
    }) = parse_regex_keyword(text)
    else {
        return false;
    };
    // 構文強調用の色項目(コメント・文字列・数値・URL・キーワード・正規表現)のみ選択可
    if Hue::from_name(&color).is_none() {
        return false;
    }
    let source = if ignore_case {
        format!("(?i){pattern}")
    } else {
        pattern
    };
    Regex::new(&source).is_ok()
}

/// 組み込みタイプの ID 一覧
fn builtin_ids() -> Vec<String> {
    TypeTable::builtin()
        .types()
        .iter()
        .map(|t| t.id.clone())
        .collect()
}

/// `[[type]]` 内の 1 行を `Draft` に適用する。未知キー・重複キー・無効値は `sink` に記録する
fn read_type_entry(d: &mut Draft, entry: &Entry, number: usize, sink: &mut Sink) {
    let name = format!("type.{}", entry.key);
    if !is_type_key(&entry.key) {
        sink.add(number, ProblemKind::UnknownKey, name);
    } else if d.seen.contains(&entry.key) {
        sink.add(number, ProblemKind::DuplicateKey, name);
    } else {
        d.seen.push(entry.key.clone());
        if !apply_type_entry(d, &entry.key, entry.value.as_ref(), number) {
            sink.add(number, ProblemKind::InvalidValue, name);
        }
    }
}

/// 配列項目から無効要素および上限超過分を除去する
fn check_type_lists(d: &mut Draft, sink: &mut Sink) {
    if let Some(list) = d.patch.regex_keywords.as_mut() {
        list.retain(|r| {
            let ok = regex_keyword_ok(r);
            if !ok {
                sink.add(
                    d.regex_line,
                    ProblemKind::InvalidValue,
                    "type.regex_keywords",
                );
            }
            ok
        });
        if list.len() > REGEX_PER_TYPE_MAX {
            sink.add(
                d.regex_line,
                ProblemKind::InvalidValue,
                "type.regex_keywords (limit)",
            );
            list.truncate(REGEX_PER_TYPE_MAX);
        }
    }
    if let Some(list) = d.patch.file_tree_items.as_mut()
        && list.len() > FILE_TREE_SETTINGS_MAX
    {
        sink.add(
            d.line,
            ProblemKind::InvalidValue,
            "type.file_tree_items (limit)",
        );
        list.truncate(FILE_TREE_SETTINGS_MAX);
    }
    if let Some(list) = d.patch.keyword_help_dicts.as_mut()
        && list.len() > KEYWORD_DICTS_MAX
    {
        sink.add(
            d.line,
            ProblemKind::InvalidValue,
            "type.keyword_help_dicts (limit)",
        );
        list.truncate(KEYWORD_DICTS_MAX);
    }
}

/// `[[type]]` 1 ブロック(範囲 `range`)のみをパースする。戻り値は `(パッチ, スキップされた無効値数)`。
/// `id` が無い・不正な場合はパッチが None。`keywords` の参照先存在チェックは行わない
pub(crate) fn read_type_block(doc: &Doc, range: &Range<usize>) -> (Option<TypePatch>, usize) {
    let mut sink = Sink {
        problems: Vec::new(),
    };
    let mut d = Draft::new(range.start + 1);
    for i in range.clone() {
        if let LineKind::Entry(entry) = &doc.lines[i].kind {
            read_type_entry(&mut d, entry, i + 1, &mut sink);
        }
    }
    check_type_lists(&mut d, &mut sink);
    if let Some(names) = d.patch.keywords.as_mut()
        && names.len() > SETS_PER_TYPE_MAX
    {
        sink.add(
            d.keywords_line,
            ProblemKind::InvalidValue,
            "type.keywords (limit)",
        );
        names.truncate(SETS_PER_TYPE_MAX);
    }
    let skipped = sink
        .problems
        .iter()
        .filter(|p| p.kind != ProblemKind::UnknownKey)
        .count();
    (d.id_given.then_some(d.patch), skipped)
}

/// `types.toml` の内容をパースする
pub fn parse_types(text: &str) -> TypesLoaded {
    let doc = Doc::parse(text);
    let mut sink = Sink {
        problems: Vec::new(),
    };
    let mut types: Vec<Draft> = Vec::new();
    let mut sets: Vec<SetDraft> = Vec::new();
    for (i, line) in doc.lines.iter().enumerate() {
        let number = i + 1;
        match (&line.kind, &line.scope) {
            (LineKind::Bad, _) => sink.add(number, ProblemKind::Unreadable, line.text.trim()),
            (LineKind::TableArray(name), _) => match name.as_str() {
                "type" => types.push(Draft::new(number)),
                "keywords" => sets.push(SetDraft {
                    line: number,
                    name: None,
                    ignore_case: false,
                    words: Vec::new(),
                    words_line: number,
                    seen: Vec::new(),
                    enabled: true,
                    builtin: None,
                }),
                other => sink.add(number, ProblemKind::UnknownKey, other),
            },
            (LineKind::Table(name), _) => sink.add(number, ProblemKind::UnknownKey, name.as_str()),
            (LineKind::Entry(entry), Scope::Array(table)) if table == "type" => {
                let Some(d) = types.last_mut() else { continue };
                read_type_entry(d, entry, number, &mut sink);
            }
            (LineKind::Entry(entry), Scope::Array(table)) if table == "keywords" => {
                let Some(s) = sets.last_mut() else { continue };
                let name = format!("keywords.{}", entry.key);
                if !["name", "ignore_case", "words", "enabled", "builtin"]
                    .contains(&entry.key.as_str())
                {
                    sink.add(number, ProblemKind::UnknownKey, name);
                } else if s.seen.contains(&entry.key) {
                    sink.add(number, ProblemKind::DuplicateKey, name);
                } else {
                    s.seen.push(entry.key.clone());
                    let v = entry.value.as_ref();
                    let ok = match entry.key.as_str() {
                        "name" => as_text(v)
                            .map(str::trim)
                            .filter(|n| !n.is_empty())
                            .map(|n| s.name = Some(n.to_string()))
                            .is_some(),
                        "ignore_case" => as_bool(v).map(|b| s.ignore_case = b).is_some(),
                        "enabled" => as_bool(v).map(|b| s.enabled = b).is_some(),
                        "builtin" => as_text(v)
                            .map(str::trim)
                            .filter(|n| !n.is_empty())
                            .map(|n| s.builtin = Some(n.to_string()))
                            .is_some(),
                        _ => {
                            s.words_line = number;
                            as_list(v).map(|l| s.words.clone_from(l)).is_some()
                        }
                    };
                    if !ok {
                        sink.add(number, ProblemKind::InvalidValue, name);
                    }
                }
            }
            (LineKind::Entry(entry), scope) => {
                let name = match scope {
                    Scope::Table(t) | Scope::Array(t) => format!("{t}.{}", entry.key),
                    Scope::None => entry.key.clone(),
                };
                sink.add(number, ProblemKind::UnknownKey, name);
            }
            _ => {}
        }
    }

    // キーワードのセット
    let mut overlay = Overlay::default();
    let builtin_set_names: Vec<String> = TypeTable::builtin()
        .sets()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    // 改名は一括適用する(名前スワップにも対応)。受理対象を先に確定しておく
    let accepted = accepted_renames(&sets, &builtin_set_names);
    let mut set_names = kept_set_names(&sets, &builtin_set_names, &accepted);
    // 参照に書かれていてもエラーにしない旧名(改名元・無効化した組み込みセット名)
    let mut alias: Vec<String> = Vec::new();
    for (index, s) in sets.into_iter().enumerate() {
        let Some(name) = s.name else {
            sink.add(s.line, ProblemKind::InvalidValue, "keywords.name");
            continue;
        };
        if !s.enabled {
            if s.builtin.is_none() && builtin_set_names.contains(&name) {
                if !overlay.removed_sets.contains(&name) {
                    alias.push(name.clone());
                    overlay.removed_sets.push(name);
                }
            } else {
                sink.add(s.line, ProblemKind::InvalidValue, "keywords.enabled");
            }
            continue;
        }
        // 組み込みセットの改名(受理されたもののみ。衝突する改名は問題として記録し無視する)
        let mut renamed_from: Option<String> = None;
        if let Some(b) = &s.builtin {
            if accepted[index] {
                renamed_from = Some(b.clone());
            } else {
                sink.add(s.line, ProblemKind::InvalidValue, "keywords.builtin");
            }
        }
        if overlay.sets.iter().any(|x| x.name == name) {
            sink.add(s.line, ProblemKind::DuplicateKey, "keywords.name");
            continue;
        }
        if let Some(b) = &renamed_from {
            alias.push(b.clone());
            overlay.renamed_sets.push((b.clone(), name.clone()));
        } else if !set_names.contains(&name) {
            if set_names.len() >= KEYWORD_SETS_MAX {
                sink.add(s.line, ProblemKind::InvalidValue, "keywords.name (limit)");
                continue;
            }
            set_names.push(name.clone());
        }
        let mut words: Vec<String> = Vec::new();
        for w in s.words {
            let w = w.trim().to_string();
            if w.is_empty() || w.chars().count() > WORD_LEN_MAX || w.contains(char::is_whitespace) {
                sink.add(s.words_line, ProblemKind::InvalidValue, "keywords.words");
                continue;
            }
            words.push(w);
        }
        if words.len() > WORDS_PER_SET_MAX {
            sink.add(
                s.words_line,
                ProblemKind::InvalidValue,
                "keywords.words (limit)",
            );
            words.truncate(WORDS_PER_SET_MAX);
        }
        let base = renamed_from
            .as_deref()
            .and_then(|b| TypeTable::builtin().set(b).cloned());
        let (ignore_case, words) = match base {
            // 改名のみの場合、未記述の語リスト・大小区別フラグは組み込み定義を引き継ぐ
            Some(b) => (
                if s.seen.iter().any(|k| k == "ignore_case") {
                    s.ignore_case
                } else {
                    b.ignore_case
                },
                if s.seen.iter().any(|k| k == "words") {
                    words
                } else {
                    b.words
                },
            ),
            None => (s.ignore_case, words),
        };
        overlay
            .sets
            .push(KeywordSet::from_text(&name, ignore_case, &words.join(" ")));
    }

    // タイプ
    let builtin = builtin_ids();
    let mut total = builtin.len();
    let mut used: Vec<String> = Vec::new();
    for mut d in types {
        let id = d.patch.id.clone();
        if !d.id_given {
            sink.add(d.line, ProblemKind::InvalidValue, "type.id");
            continue;
        }
        if used.contains(&id) {
            sink.add(d.line, ProblemKind::DuplicateKey, "type.id");
            continue;
        }
        let is_builtin = builtin.contains(&id);
        if !is_builtin {
            if !d.name_given {
                sink.add(d.line, ProblemKind::InvalidValue, "type.name");
                continue;
            }
            if !d.ext_given {
                sink.add(d.line, ProblemKind::InvalidValue, "type.extensions");
                continue;
            }
            if total >= TYPES_MAX {
                sink.add(d.line, ProblemKind::InvalidValue, "type (limit)");
                continue;
            }
            total += 1;
        }
        used.push(id.clone());
        if !d.enabled {
            if id == DEFAULT_ID {
                sink.add(d.line, ProblemKind::InvalidValue, "type.enabled");
            } else {
                overlay.disabled.push(id);
                continue;
            }
        }
        if let Some(names) = d.patch.keywords.as_mut() {
            names.retain(|n| {
                let ok = set_names.contains(n) || alias.contains(n);
                if !ok {
                    sink.add(d.keywords_line, ProblemKind::InvalidValue, "type.keywords");
                }
                ok
            });
            if names.len() > SETS_PER_TYPE_MAX {
                sink.add(
                    d.keywords_line,
                    ProblemKind::InvalidValue,
                    "type.keywords (limit)",
                );
                names.truncate(SETS_PER_TYPE_MAX);
            }
        }
        check_type_lists(&mut d, &mut sink);
        overlay.types.push(d.patch);
    }
    TypesLoaded {
        overlay,
        problems: sink.problems,
    }
}

// ---- 書き込み ----

/// 指定 `id` の `[[type]]` 見出し行番号(0 始まり)
pub fn type_block_line(text: &str, id: &str) -> Option<usize> {
    let doc = Doc::parse(text);
    find_type_block(&doc, id).map(|r| r.start)
}

/// 指定 `id` の `[[type]]` に `id` 以外の項目が記述されているか(初期化で削除すべき項目があるか)
pub fn type_block_written(text: &str, id: &str) -> bool {
    let doc = Doc::parse(text);
    find_type_block(&doc, id).is_some_and(|range| {
        range
            .into_iter()
            .any(|i| matches!(&doc.lines[i].kind, LineKind::Entry(e) if e.key != "id"))
    })
}

pub(crate) fn find_type_block(doc: &Doc, id: &str) -> Option<std::ops::Range<usize>> {
    doc.array_blocks("type").into_iter().find(|b| {
        doc.block_find(b, "id").is_some_and(|i| {
            matches!(&doc.lines[i].kind, LineKind::Entry(e)
                if matches!(&e.value, Some(Value::Text(s)) if s == id))
        })
    })
}

/// `types.toml` の `text` 内でタイプ `id` の `changes` 項目のみを更新する。
/// 既存項目は値部分のみ差し替え、未存在項目は該当 `[[type]]` の末尾に追記する。
/// 該当 `[[type]]` が無ければファイル末尾に `id` と変更項目のみのブロックを追加する。
/// 結果が同値の行には触れない。出力は UTF-8(BOM なし)・CRLF
pub fn edit_types_text(text: &str, id: &str, changes: &[(Field, Setting)]) -> String {
    let changes: Vec<TypeChange> = changes
        .iter()
        .map(|(f, s)| TypeChange::Field(*f, s.clone()))
        .collect();
    edit_type_changes(text, id, &changes)
}

/// 構文強調の ON/OFF 項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSwitch {
    Comment,
    SingleQuote,
    DoubleQuote,
    Number,
    Url,
    Keywords,
    Regex,
    If0,
    Heredoc,
}

impl ColorSwitch {
    fn key(self) -> &'static str {
        match self {
            ColorSwitch::Comment => "color_comment",
            ColorSwitch::SingleQuote => "color_single_quote",
            ColorSwitch::DoubleQuote => "color_double_quote",
            ColorSwitch::Number => "color_number",
            ColorSwitch::Url => "color_url",
            ColorSwitch::Keywords => "color_keywords",
            ColorSwitch::Regex => "color_regex",
            ColorSwitch::If0 => "color_if0",
            ColorSwitch::Heredoc => "color_heredoc",
        }
    }
}

/// `[[type]]` に書き込む項目 1 件の変更
#[derive(Clone, Debug, PartialEq)]
pub enum TypeChange {
    Field(Field, Setting),
    Name(String),
    NameEn(String),
    Extensions(String),
    /// `index` は 0〜2(行コメント 1〜3)。`column` が 0 で既存行が無ければ桁キー行は追記しない
    LineComment {
        index: usize,
        start: String,
        column: u32,
    },
    /// `index` は 0〜1。`None` は無効(`[]`)
    BlockComment {
        index: usize,
        pair: Option<(String, String)>,
    },
    StringEscape(StringEscape),
    StringSingleLine(bool),
    StringToEol(bool),
    Keywords(Vec<String>),
    RegexKeywords(Vec<String>),
    /// ファイルツリーのフォルダー設定読み込み有無・既定ファイル名・項目(1 項目 1 文字列の配列)
    FileTreeLoadFolderFiles(bool),
    FileTreeDefaultFile(String),
    FileTreeItems(Vec<String>),
    /// キーワードヘルプ辞書のパス配列
    KeywordHelpDicts(Vec<String>),
    Color(ColorSwitch, bool),
    Outline(String),
    /// `None` は該当行が存在すれば削除する
    OutlineRuleFile(Option<String>),
}

/// 書き込み項目 1 件(キーと値の表現)
enum Piece {
    /// `field` は `Field` の番号(既存値を読み込み時と同様に検証して比較する)。
    /// `skip_zero` が true の場合、未存在かつ値 0 なら追記しない
    Set {
        key: &'static str,
        value: Value,
        field: Option<usize>,
        skip_zero: bool,
    },
    List {
        key: &'static str,
        items: Vec<String>,
        literal: bool,
    },
    Remove(&'static str),
}

const LINE_COMMENT_KEYS: [(&str, &str); 3] = [
    ("line_comment", "line_comment_column"),
    ("line_comment2", "line_comment2_column"),
    ("line_comment3", "line_comment3_column"),
];
const BLOCK_COMMENT_KEYS: [&str; 2] = ["block_comment", "block_comment2"];

fn set_piece(key: &'static str, value: Value) -> Piece {
    Piece::Set {
        key,
        value,
        field: None,
        skip_zero: false,
    }
}

fn pieces_of(change: &TypeChange) -> Vec<Piece> {
    match change {
        TypeChange::Field(field, setting) => vec![Piece::Set {
            key: TYPE_ITEMS[*field as usize].name,
            value: setting_to_value(setting),
            field: Some(*field as usize),
            skip_zero: false,
        }],
        TypeChange::Name(s) => vec![set_piece("name", Value::Text(s.clone()))],
        TypeChange::NameEn(s) => vec![set_piece("name_en", Value::Text(s.clone()))],
        TypeChange::Extensions(s) => vec![set_piece("extensions", Value::Text(s.clone()))],
        TypeChange::LineComment {
            index,
            start,
            column,
        } => {
            let (key, column_key) = LINE_COMMENT_KEYS[(*index).min(2)];
            vec![
                set_piece(key, Value::Text(start.clone())),
                Piece::Set {
                    key: column_key,
                    value: Value::Int(i64::from(*column)),
                    field: None,
                    skip_zero: true,
                },
            ]
        }
        TypeChange::BlockComment { index, pair } => {
            let items = match pair {
                Some((from, to)) => vec![from.clone(), to.clone()],
                None => Vec::new(),
            };
            vec![set_piece(
                BLOCK_COMMENT_KEYS[(*index).min(1)],
                Value::List(items),
            )]
        }
        TypeChange::StringEscape(e) => {
            vec![set_piece(
                "string_escape",
                Value::Text(e.name().to_string()),
            )]
        }
        TypeChange::StringSingleLine(b) => vec![set_piece("string_single_line", Value::Bool(*b))],
        TypeChange::StringToEol(b) => vec![set_piece("string_to_eol", Value::Bool(*b))],
        TypeChange::Keywords(names) => vec![Piece::List {
            key: "keywords",
            items: names.clone(),
            literal: false,
        }],
        TypeChange::RegexKeywords(list) => vec![Piece::List {
            key: "regex_keywords",
            items: list.clone(),
            literal: true,
        }],
        TypeChange::FileTreeLoadFolderFiles(b) => {
            vec![set_piece("file_tree_load_folder_files", Value::Bool(*b))]
        }
        TypeChange::FileTreeDefaultFile(s) => {
            vec![set_piece("file_tree_default_file", Value::Text(s.clone()))]
        }
        TypeChange::FileTreeItems(list) => vec![Piece::List {
            key: "file_tree_items",
            items: list.clone(),
            literal: false,
        }],
        TypeChange::KeywordHelpDicts(list) => vec![Piece::List {
            key: "keyword_help_dicts",
            items: list.clone(),
            literal: false,
        }],
        TypeChange::Color(switch, on) => vec![set_piece(switch.key(), Value::Bool(*on))],
        TypeChange::Outline(s) => vec![set_piece("outline", Value::Text(s.clone()))],
        TypeChange::OutlineRuleFile(Some(s)) => {
            vec![set_piece("outline_rule_file", Value::Text(s.clone()))]
        }
        TypeChange::OutlineRuleFile(None) => vec![Piece::Remove("outline_rule_file")],
    }
}

/// 配列を複数行形式で整形した文字列(`key = [` 〜 `]`、改行は CRLF)
fn list_text(key: &str, items: &[String], literal: bool) -> String {
    let mut out = String::new();
    push_list(&mut out, key, items, literal);
    out
}

/// `[[type]]` の範囲 `range` に各項目を書き込む。行数増減に合わせて `range.end` も更新する
fn write_pieces(doc: &mut Doc, range: &mut std::ops::Range<usize>, pieces: &[Piece]) {
    for piece in pieces {
        let before = doc.lines.len();
        match piece {
            Piece::Set {
                key,
                value,
                field,
                skip_zero,
            } => match doc.block_find(range, key) {
                Some(i) => {
                    let same = matches!(&doc.lines[i].kind, LineKind::Entry(e)
                    if match (field, e.value.as_ref()) {
                        (Some(f), Some(v)) => TYPE_ITEMS[*f].validate(v).as_ref() == Some(value),
                        (None, Some(v)) => v == value,
                        _ => false,
                    });
                    if !same {
                        doc.replace_value(i, &value.render());
                    }
                }
                None => {
                    if !(*skip_zero && *value == Value::Int(0)) {
                        doc.block_insert(range, key, &value.render());
                    }
                }
            },
            Piece::List {
                key,
                items,
                literal,
            } => match doc.block_find(range, key) {
                Some(i) => {
                    let same = matches!(&doc.lines[i].kind, LineKind::Entry(e)
                        if matches!(&e.value, Some(Value::List(l)) if l == items));
                    if !same {
                        doc.replace_entry(i, &list_text(key, items, *literal));
                    }
                }
                None => doc.block_insert_text(range, &list_text(key, items, *literal)),
            },
            Piece::Remove(key) => {
                if let Some(i) = doc.block_find(range, key) {
                    doc.remove_entry(i);
                }
            }
        }
        let after = doc.lines.len();
        range.end = range.end + after - before;
    }
}

/// 新規 `[[type]]` ブロックの文字列(見出し・`id` の後に `pieces` を出力)
fn new_block_text(id: &str, pieces: &[Piece]) -> String {
    let mut out = format!("[[type]]{EOL}id = {}{EOL}", render_string(id));
    for piece in pieces {
        match piece {
            Piece::Set {
                key,
                value,
                skip_zero,
                ..
            } => {
                if !(*skip_zero && *value == Value::Int(0)) {
                    let _ = write!(out, "{key} = {}{EOL}", value.render());
                }
            }
            Piece::List {
                key,
                items,
                literal,
            } => out.push_str(&list_text(key, items, *literal)),
            Piece::Remove(_) => {}
        }
    }
    out
}

fn edit_pieces(text: &str, id: &str, pieces: &[Piece]) -> String {
    let mut doc = Doc::parse(text);
    match find_type_block(&doc, id) {
        Some(mut range) => write_pieces(&mut doc, &mut range, pieces),
        None => doc.append_text(&new_block_text(id, pieces)),
    }
    doc.to_text()
}

/// `types.toml` の `text` 内でタイプ `id` の `changes` 項目のみを更新する
/// (`edit_types_text` と同一仕様。`Field` 以外の項目も指定可能)。
/// 配列項目(`keywords`・`regex_keywords`・ブロックコメント)は複数行形式で出力し直す
pub fn edit_type_changes(text: &str, id: &str, changes: &[TypeChange]) -> String {
    let pieces: Vec<Piece> = changes.iter().flat_map(pieces_of).collect();
    edit_pieces(text, id, &pieces)
}

// ---- [[type]] の追加・削除・複製・並べ替え・初期化 ----

/// 「基本」を除いた、テーブル順のタイプ ID 一覧
fn listed_ids(table: &TypeTable) -> Vec<&str> {
    table
        .types()
        .iter()
        .map(|t| t.id.as_str())
        .filter(|id| *id != DEFAULT_ID)
        .collect()
}

/// 未記述の組み込みタイプにも `id` のみの `[[type]]` を現在のテーブル順で追記する
/// (判定順は「記述順 → 未記述の組み込み」なので、追記しても順序は変わらない)。
/// 並び替え操作の前に呼び出す
pub fn materialize_type_order(text: &str, table: &TypeTable) -> String {
    let mut doc = Doc::parse(text);
    for id in listed_ids(table) {
        if find_type_block(&doc, id).is_none() {
            doc.append_text(&format!("[[type]]{EOL}id = {}{EOL}", render_string(id)));
        }
    }
    doc.to_text()
}

/// 重複しない ID を得るため、`base`, `base2`, `base3`, … のうち最初に未使用のものを返す
pub fn next_type_id(table: &TypeTable, base: &str) -> String {
    let mut n = 1;
    loop {
        let candidate = if n == 1 {
            base.to_string()
        } else {
            format!("{base}{n}")
        };
        if table.index_of_id(&candidate).is_none() {
            return candidate;
        }
        n += 1;
    }
}

/// `stem1`, `stem2`, … のうちテーブル内で最初に未使用のものを返す
pub fn numbered_type_id(table: &TypeTable, stem: &str) -> String {
    (1..)
        .map(|n| format!("{stem}{n}"))
        .find(|id| table.index_of_id(id).is_none())
        .unwrap_or_else(|| stem.to_string())
}

/// 末尾に新規タイプを追加する。`id` が既存なら何もしない
pub fn add_type(text: &str, table: &TypeTable, id: &str, name: &str, extensions: &str) -> String {
    if table.index_of_id(id).is_some() || !valid_id(id) {
        return text.to_string();
    }
    let mut doc = Doc::parse(&materialize_type_order(text, table));
    doc.append_text(&format!(
        "[[type]]{EOL}id = {}{EOL}name = {}{EOL}extensions = {}{EOL}",
        render_string(id),
        render_string(name),
        render_string(extensions)
    ));
    doc.to_text()
}

/// 元タイプの現在の全値を記述した新タイプを末尾に追加する。拡張子が空の元(「基本」)の場合は拡張子を `new_id` にする
/// (読み込み側が拡張子の空を弾くため)。元が無い・`new_id` が既存なら何もしない
pub fn duplicate_type(
    text: &str,
    table: &TypeTable,
    settings: &Settings,
    source_id: &str,
    new_id: &str,
    new_name: &str,
    new_name_en: Option<&str>,
) -> String {
    let Some(source) = table.get(table.index_of_id(source_id).unwrap_or(usize::MAX)) else {
        return text.to_string();
    };
    if table.index_of_id(new_id).is_some() || !valid_id(new_id) {
        return text.to_string();
    }
    let mut def = source.clone();
    def.id = new_id.to_string();
    def.name = new_name.to_string();
    def.name_en = new_name_en.map(str::to_string);
    if def.extensions.trim().is_empty() {
        def.extensions = new_id.to_string();
    }
    let values = resolve_type(&def, settings);
    let mut doc = Doc::parse(&materialize_type_order(text, table));
    doc.append_text(&type_block_text(&def, &values));
    doc.to_text()
}

/// タイプを削除する。組み込みタイプ(`builtin`)は `enabled = false` を記録し(ブロックが無ければ作成、他項目は維持)、
/// 追加タイプは `[[type]]` ブロックを削除する。「基本」は何もしない
pub fn delete_type(text: &str, id: &str, builtin: bool) -> String {
    if id == DEFAULT_ID {
        return text.to_string();
    }
    if builtin {
        return edit_pieces(text, id, &[set_piece("enabled", Value::Bool(false))]);
    }
    let mut doc = Doc::parse(text);
    if let Some(range) = find_type_block(&doc, id) {
        doc.remove_block(range);
    }
    doc.to_text()
}

/// 判定順で隣接タイプと位置を入れ替える(`up` なら 1 つ前、false なら 1 つ後ろ)。先頭・末尾・「基本」・未知 `id` は何もしない
pub fn move_type(text: &str, table: &TypeTable, id: &str, up: bool) -> String {
    let ids = listed_ids(table);
    let Some(pos) = ids.iter().position(|i| *i == id) else {
        return text.to_string();
    };
    let neighbor = if up {
        pos.checked_sub(1)
    } else {
        Some(pos + 1).filter(|n| *n < ids.len())
    };
    let Some(other) = neighbor.map(|n| ids[n]) else {
        return text.to_string();
    };
    let mut doc = Doc::parse(&materialize_type_order(text, table));
    if let (Some(a), Some(b)) = (find_type_block(&doc, id), find_type_block(&doc, other)) {
        doc.swap_blocks(a, b);
    }
    doc.to_text()
}

/// 対象タイプの `[[type]]` から `id` 以外の行を削除する(位置保持のため `[[type]]` 自体は残す)
pub fn reset_type(text: &str, id: &str) -> String {
    let mut doc = Doc::parse(text);
    if let Some(range) = find_type_block(&doc, id) {
        let rows: Vec<usize> = range
            .filter(|&i| matches!(&doc.lines[i].kind, LineKind::Entry(e) if e.key != "id"))
            .collect();
        for i in rows.into_iter().rev() {
            doc.remove_entry(i);
        }
    }
    doc.to_text()
}

// ---- [[keywords]] ----

fn find_set_block(doc: &Doc, name: &str) -> Option<std::ops::Range<usize>> {
    doc.array_blocks("keywords").into_iter().find(|b| {
        doc.block_find(b, "name").is_some_and(|i| {
            matches!(&doc.lines[i].kind, LineKind::Entry(e)
                if matches!(&e.value, Some(Value::Text(s)) if s == name))
        })
    })
}

/// 全 `[[type]]` の `keywords` 配列を `f` で変換する(`f` が None を返したら変更しない)
fn fix_type_refs(doc: &mut Doc, f: impl Fn(&[String]) -> Option<Vec<String>>) {
    let count = doc.array_blocks("type").len();
    for k in 0..count {
        let blocks = doc.array_blocks("type");
        let Some(range) = blocks.get(k) else { break };
        let Some(i) = doc.block_find(range, "keywords") else {
            continue;
        };
        let current = match &doc.lines[i].kind {
            LineKind::Entry(e) => match &e.value {
                Some(Value::List(l)) => l.clone(),
                _ => continue,
            },
            _ => continue,
        };
        if let Some(next) = f(&current)
            && next != current
        {
            doc.replace_entry(i, &list_text("keywords", &next, false));
        }
    }
}

/// セット `name` の大小区別フラグと語リストを書き込む(語は読み込み時と同じ規則で正規化)。
/// `[[keywords]]` が無ければ末尾に追加する
pub fn edit_keyword_set(text: &str, name: &str, ignore_case: bool, words: &[String]) -> String {
    let set = KeywordSet::from_text(name, ignore_case, &words.join(" "));
    let mut doc = Doc::parse(text);
    if let Some(mut range) = find_set_block(&doc, name) {
        let pieces = [
            set_piece("ignore_case", Value::Bool(ignore_case)),
            Piece::List {
                key: "words",
                items: set.words,
                literal: false,
            },
        ];
        write_pieces(&mut doc, &mut range, &pieces);
    } else {
        let mut out = format!(
            "[[keywords]]{EOL}name = {}{EOL}ignore_case = {ignore_case}{EOL}",
            render_string(name)
        );
        push_list(&mut out, "words", &set.words, false);
        doc.append_text(&out);
    }
    doc.to_text()
}

/// セット `name` の `[[keywords]]` から `builtin` 行を削除する。`name` 以外に項目が無ければブロックごと削除する
fn drop_builtin_link(doc: &mut Doc, name: &str) {
    let Some(range) = find_set_block(doc, name) else {
        return;
    };
    if let Some(i) = doc.block_find(&range, "builtin") {
        doc.remove_entry(i);
    }
    let Some(range) = find_set_block(doc, name) else {
        return;
    };
    let others = range
        .clone()
        .any(|i| matches!(&doc.lines[i].kind, LineKind::Entry(e) if e.key != "name"));
    if !others {
        doc.remove_block(range);
    }
}

/// セット名を `old` から `new` に変更する。追加セット(`builtin` が None)は `name` を変更し、
/// 組み込みセット(`builtin` に旧組み込み名)は `name = new`・`builtin = 元名` のブロックにする(無ければ追加)。
/// いずれの場合も、記述済み `[[type]]` 内の `keywords` 参照を `old` → `new` に更新する
pub fn rename_keyword_set(text: &str, old: &str, new: &str, builtin: Option<&str>) -> String {
    let mut doc = Doc::parse(text);
    // 組み込みの元名に戻す場合は `builtin` を書かない(既存行は削除し、他に項目が無ければブロックごと削除)
    let back_to_origin = builtin == Some(new);
    match (find_set_block(&doc, old), builtin) {
        (Some(mut range), builtin) => {
            let mut pieces = vec![set_piece("name", Value::Text(new.to_string()))];
            if let Some(b) = builtin
                && !back_to_origin
                && doc.block_find(&range, "builtin").is_none()
            {
                pieces.push(set_piece("builtin", Value::Text(b.to_string())));
            }
            write_pieces(&mut doc, &mut range, &pieces);
            if back_to_origin {
                drop_builtin_link(&mut doc, new);
            }
        }
        (None, Some(_)) if back_to_origin => {}
        (None, Some(b)) => doc.append_text(&format!(
            "[[keywords]]{EOL}name = {}{EOL}builtin = {}{EOL}",
            render_string(new),
            render_string(b)
        )),
        (None, None) => {}
    }
    let (old, new) = (old.to_string(), new.to_string());
    fix_type_refs(&mut doc, |list| {
        let mut out: Vec<String> = Vec::new();
        for n in list {
            let n = if *n == old { &new } else { n };
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        Some(out)
    });
    doc.to_text()
}

/// セットを削除する。追加セット(`builtin` が None)は `[[keywords]]` を削除する。
/// 組み込みセット(`builtin` に元組み込み名)は `name = 元名`・`enabled = false` のみのブロックにする。
/// いずれの場合も、記述済み `[[type]]` 内の `keywords` 参照から除去する(空になれば `[]`)
pub fn delete_keyword_set(text: &str, name: &str, builtin: Option<&str>) -> String {
    let mut doc = Doc::parse(text);
    match (find_set_block(&doc, name), builtin) {
        (Some(range), None) => doc.remove_block(range),
        (Some(mut range), Some(b)) => {
            let rows: Vec<usize> = range
                .clone()
                .filter(|&i| matches!(&doc.lines[i].kind, LineKind::Entry(e) if e.key != "name"))
                .collect();
            for i in rows.into_iter().rev() {
                doc.remove_entry(i);
            }
            range = find_set_block(&doc, name).unwrap_or(range);
            let pieces = [
                set_piece("name", Value::Text(b.to_string())),
                set_piece("enabled", Value::Bool(false)),
            ];
            write_pieces(&mut doc, &mut range, &pieces);
        }
        (None, Some(b)) => doc.append_text(&format!(
            "[[keywords]]{EOL}name = {}{EOL}enabled = false{EOL}",
            render_string(b)
        )),
        (None, None) => {}
    }
    let (name, builtin) = (name.to_string(), builtin.map(str::to_string));
    fix_type_refs(&mut doc, |list| {
        Some(
            list.iter()
                .filter(|n| **n != name && Some(*n) != builtin.as_ref())
                .cloned()
                .collect(),
        )
    });
    doc.to_text()
}

/// 1 行あたりの折り返し目安文字数(語配列出力用)
const LIST_WIDTH: usize = 88;

fn render_literal(s: &str) -> String {
    if s.contains(['\'', '\n', '\r']) {
        render_string(s)
    } else {
        format!("'{s}'")
    }
}

/// `key = [ ... ]` を複数行形式で出力する(空配列は 1 行)
fn push_list(out: &mut String, key: &str, items: &[String], literal: bool) {
    if items.is_empty() {
        let _ = write!(out, "{key} = []{EOL}");
        return;
    }
    let _ = write!(out, "{key} = [{EOL}");
    let mut line = String::from("  ");
    for item in items {
        let piece = if literal {
            render_literal(item)
        } else {
            render_string(item)
        };
        if line.len() > 2 && line.len() + piece.len() + 2 > LIST_WIDTH {
            out.push_str(line.trim_end());
            out.push_str(EOL);
            line = String::from("  ");
        }
        line.push_str(&piece);
        line.push_str(", ");
    }
    out.push_str(line.trim_end());
    out.push_str(EOL);
    let _ = write!(out, "]{EOL}");
}

fn push_entry(out: &mut String, comment: &str, key: &str, rendered: &str) {
    let _ = write!(out, "# {comment}{EOL}{key} = {rendered}{EOL}");
}

/// タイプ別設定ファイル新規作成時の内容を返す。組み込みのタイプとキーワードセットを、
/// その時点で有効な値(`settings` の値を含む)ですべて出力する(説明言語は現在の UI 言語)
pub fn new_types_file_text(table: &TypeTable, settings: &Settings) -> String {
    new_types_file_text_in(table, settings, language())
}

/// `new_types_file_text` の本体(説明言語を `lang` で指定)
pub(crate) fn new_types_file_text_in(table: &TypeTable, settings: &Settings, lang: Lang) -> String {
    let mut out = String::new();
    for id in TYPES_FILE_HEADER {
        push_note(&mut out, lang, id);
    }
    // テーブル順(「基本」を先頭に、他は判定順)で出力する
    for t in table.types() {
        out.push_str(EOL);
        out.push_str(&type_block_text_in(t, &resolve_type(t, settings), lang));
    }
    for set in table.sets() {
        out.push_str(EOL);
        out.push_str(&keyword_block_text(set, lang));
    }
    out
}

/// タイプ別設定ファイル先頭の説明文字列 ID(新規作成時)
const TYPES_FILE_HEADER: [Id; 6] = [
    Id::NoteTypesHeader1,
    Id::NoteTypesHeader2,
    Id::NoteTypesHeader3,
    Id::NoteTypesHeader4,
    Id::NoteTypesHeader5,
    Id::NoteTypesHeader6,
];

/// `[[keywords]]` 1 ブロック分の出力文字列(説明コメント付き)
pub(crate) fn keyword_block_text(set: &KeywordSet, lang: Lang) -> String {
    let mut out = format!("[[keywords]]{EOL}");
    push_entry(
        &mut out,
        table_text(lang, Id::NoteKeywordsName),
        "name",
        &render_string(&set.name),
    );
    push_entry(
        &mut out,
        table_text(lang, Id::NoteKeywordsIgnoreCase),
        "ignore_case",
        &set.ignore_case.to_string(),
    );
    push_note(&mut out, lang, Id::NoteKeywordsWords);
    push_list(&mut out, "words", &set.words, false);
    out
}

/// `[[type]]` 1 ブロック分の出力文字列(説明コメント付き。`t.id` で出力し `values` の全値を記述。説明言語は現在の UI 言語)
pub fn type_block_text(t: &TypeDef, values: &TypeValues) -> String {
    type_block_text_in(t, values, language())
}

/// `type_block_text` の本体(説明言語を `lang` で指定)
pub(crate) fn type_block_text_in(t: &TypeDef, values: &TypeValues, lang: Lang) -> String {
    let mut out = format!("[[type]]{EOL}");
    {
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesId),
            "id",
            &render_string(&t.id),
        );
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesName),
            "name",
            &render_string(&t.name),
        );
        if let Some(en) = &t.name_en {
            push_entry(
                &mut out,
                table_text(lang, Id::NoteTypesNameEn),
                "name_en",
                &render_string(en),
            );
        }
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesExtensions),
            "extensions",
            &render_string(&t.extensions),
        );
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesLineComment),
            "line_comment",
            &render_string(&t.line_comments[0].start),
        );
        for (n, key) in [(1, "line_comment2"), (2, "line_comment3")] {
            let _ = write!(
                out,
                "{key} = {}{EOL}",
                render_string(&t.line_comments[n].start)
            );
        }
        for (n, key) in [
            (0, "line_comment_column"),
            (1, "line_comment2_column"),
            (2, "line_comment3_column"),
        ] {
            if t.line_comments[n].column != 0 {
                push_entry(
                    &mut out,
                    table_text(lang, Id::NoteTypesLineCommentColumn),
                    key,
                    &t.line_comments[n].column.to_string(),
                );
            }
        }
        for (n, key) in [(0, "block_comment"), (1, "block_comment2")] {
            let rendered = match &t.block_comments[n] {
                Some(b) => format!("[{}, {}]", render_string(&b.start), render_string(&b.end)),
                None => "[]".to_string(),
            };
            let comment = if n == 0 {
                Id::NoteTypesBlockComment
            } else {
                Id::NoteTypesBlockComment2
            };
            push_entry(&mut out, table_text(lang, comment), key, &rendered);
        }
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesStringEscape),
            "string_escape",
            &render_string(t.string_escape.name()),
        );
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesStringSingleLine),
            "string_single_line",
            &t.string_single_line.to_string(),
        );
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesStringToEol),
            "string_to_eol",
            &t.string_to_eol.to_string(),
        );
        let c = &t.colors;
        for (comment, key, on) in [
            (Id::NoteTypesColorComment, "color_comment", c.comment),
            (
                Id::NoteTypesColorSingleQuote,
                "color_single_quote",
                c.single_quote,
            ),
            (
                Id::NoteTypesColorDoubleQuote,
                "color_double_quote",
                c.double_quote,
            ),
            (Id::NoteTypesColorNumber, "color_number", c.number),
            (Id::NoteTypesColorUrl, "color_url", c.url),
            (Id::NoteTypesColorKeywords, "color_keywords", c.keywords),
            (Id::NoteTypesColorRegex, "color_regex", c.regex),
            (Id::NoteTypesColorIf0, "color_if0", c.if0),
            (Id::NoteTypesColorHeredoc, "color_heredoc", c.heredoc),
        ] {
            push_entry(&mut out, table_text(lang, comment), key, &on.to_string());
        }
        push_note(&mut out, lang, Id::NoteTypesKeywords);
        push_list(&mut out, "keywords", &t.keywords, false);
        push_note(&mut out, lang, Id::NoteTypesRegexKeywords);
        push_list(&mut out, "regex_keywords", &t.regex_keywords, true);
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesFileTreeLoadFolderFiles),
            "file_tree_load_folder_files",
            &t.file_tree_load_folder_files.to_string(),
        );
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesFileTreeDefaultFile),
            "file_tree_default_file",
            &render_string(&t.file_tree_default_file),
        );
        push_note(&mut out, lang, Id::NoteTypesFileTreeItems);
        push_list(&mut out, "file_tree_items", &t.file_tree_items, false);
        push_note(&mut out, lang, Id::NoteTypesKeywordHelpDicts);
        push_list(&mut out, "keyword_help_dicts", &t.keyword_help_dicts, false);
        push_entry(
            &mut out,
            &format_template(
                table_text(lang, Id::NoteTypesOutline),
                &[&OUTLINE_METHODS.join(" / ")],
            ),
            "outline",
            &render_string(&t.outline),
        );
        for item in &TYPE_ITEMS {
            let _ = write!(
                out,
                "# {}{EOL}# {}{}{EOL}{} = {}{EOL}",
                table_text(lang, item.comment),
                table_text(lang, Id::NoteValue),
                item.value_hint(lang),
                item.name,
                values.get(item.field).render()
            );
        }
    }
    if let Some(file) = &t.outline_rule_file {
        push_entry(
            &mut out,
            table_text(lang, Id::NoteTypesOutlineRuleFile),
            "outline_rule_file",
            &render_string(file),
        );
    }
    out
}
