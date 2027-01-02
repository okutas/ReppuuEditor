//! 設定ファイル(`settings.toml`)、履歴ファイル(`history.toml`)、タイプ別設定ファイル(`types.toml`)を扱うクレート。
//! OS に依存しない(`windows` crate は使わない)。配置先のベースフォルダーは呼び出し側が渡し、
//! ファイル書き込み時の OS 依存処理は `reppuu_platform::FileStore` を経由する。
//!
//! - `items`: 設定項目の定義(キー・型・既定値・選択肢・範囲)と共通設定ダイアログの構成。ダイアログも検証もここを参照する
//! - `lang`: UI の言語と、ID と文字列のテーブル(日本語・英語)
//! - `toml`: TOML サブセットの独自読み書き(変更した行のみを書き換える)
//! - `settings`: 設定値、読み込み、書き換え
//! - `types`: タイプ別設定ファイルの読み書きと、タイプごとの項目定義・値の解決ルール
//! - `location`: 設定ファイル等の配置先決定
//! - `profiles`: プロファイル一覧ファイル(`profiles.toml`)とプロファイル名の規則
//! - `history`: 履歴の型、読み書き、マージ
//! - `files`: ファイルの読み書き(安全な保存手順)
//! - `langfile`: 言語ファイルの一覧・読み込み・文言の検証と、ひな形生成

mod dock;
mod files;
mod filetree;
mod guides;
mod history;
mod history_edit;
mod items;
mod lang;
mod langfile;
mod location;
mod macrofile;
mod meta;
mod profiles;
mod settings;
#[cfg(test)]
#[path = "../../../test/config/unit/test_support.rs"]
mod test_support;
mod toml;
mod type_file;
mod types;
#[cfg(test)]
#[path = "../../../test/config/unit/types_tests.rs"]
mod types_tests;

pub use crate::dock::{DockLayout, DockSettings, dock_size_valid, place_from_name, place_name};
pub use crate::files::{
    KeyFileEntries, MENU_TABLE_NAMES, MenuFileEntries, MenuFileTable, has_main_menu_table,
    key_file_text, key_file_text_in, list_file_text, load_history, load_keys, load_main_menu,
    load_menus, load_settings, load_toolbar, load_types, main_menu_file_text,
    main_menu_file_text_in, menu_file_text, menu_file_text_in, parse_key_file, parse_list_file,
    parse_main_menu_file, parse_menu_file, parse_toolbar_file, read_text, same_file, save_history,
    save_history_edited, save_history_without, save_keys_text, save_main_menu_text,
    save_menus_text, save_settings_text, save_toolbar_text, save_types_text, toolbar_file_text,
    toolbar_file_text_in, write_atomic,
};
pub use crate::filetree::{
    FILE_TREE_FILE_NAME, edit_file_tree_file, file_tree_items_of, parse_file_tree_file,
};
pub use crate::guides::{
    TAB_MARK_TEXT_DEFAULT, TAB_MARK_TEXT_MAX, VERTICAL_COLUMN_MAX, VERTICAL_COLUMN_MIN,
    VERTICAL_LINES_MAX, VERTICAL_LINES_TEXT_MAX, VerticalLinesError, parse_vertical_lines,
    valid_tab_mark_text,
};
pub use crate::history::{
    Clears, DiffSettings, EXEC_ENCODING_DEFAULT, ExecHistory, ExecSettings, FileRecord,
    GrepHistory, GrepSettings, History, OutlineRect, REMEMBER_SIZE_MAX, REMEMBER_SIZE_MIN,
    TagSettings, TagsHistory, WindowSize, merge, merge_edited, merge_without, push_word, same_path,
    word_fits_history,
};
pub use crate::history::{parse as parse_history, to_text as history_to_text};
pub use crate::history_edit::{
    EXCLUDE_MAX, FAVORITE_MAX, FavoriteKind, Favorites, HistoryEdit, WordList, exclude_matches,
    path_excluded, truncate_keeping,
};
pub use crate::items::*;
pub use crate::lang::{
    ID_COUNT, Id, Lang, all_names, all_texts, format_template, language, plain_label,
    resolve_language, set_language, text, tr, trf,
};
pub use crate::langfile::{
    AddedLanguage, LanguageLoad, LanguageReport, language_file_name, language_in_use,
    language_template, list_languages, load_language,
};
pub use crate::location::{
    APP_DIR, HELP_DIR, HISTORY_FILE, KEYS_FILE, Location, MAIN_MENU_FILE, MENUS_FILE,
    PROFILES_FILE, RECOVERY_DIR, SETTINGS_FILE, TOOLBAR_FILE, TYPES_FILE,
};
pub use crate::macrofile::{
    MacroLine, macro_file_text, macro_file_text_in, parse_macro_file, parse_macro_line,
    render_macro_line,
};
pub use crate::meta::expand_meta;
pub use crate::profiles::{
    NameProblem, PROFILE_NAME_MAX_CHARS, ProfileList, check_profile_name, edit_profiles_text,
    load_profiles, parse_profiles, profile_name_usable, safe_file_name, same_profile_name,
    save_profiles,
};
pub use crate::settings::{
    ColorFile, InvalidChange, Loaded, NameRule, Problem, ProblemKind, Settings, color_file_text,
    edit_color_text, edit_name_replace, edit_text, new_file_text, parse, parse_color_file,
};
pub use crate::toml::Value;
pub use crate::type_file::{
    ImportTarget, TypeFile, TypeFileError, TypeImport, can_add_type, import_type, read_type_file,
    type_export_text,
};
pub use crate::types::{
    BACKGROUND_BOTTOM, BACKGROUND_BOTTOM_LEFT, BACKGROUND_BOTTOM_RIGHT, BACKGROUND_CENTER,
    BACKGROUND_LEFT, BACKGROUND_OPACITY_MAX, BACKGROUND_RIGHT, BACKGROUND_TOP, BACKGROUND_TOP_LEFT,
    BACKGROUND_TOP_RIGHT, CHAR_SPACING_MAX, ColorSwitch, IME_STATE_DEFAULT, IME_STATE_FULL,
    IME_STATE_FULL_HIRA, IME_STATE_FULL_KATA, IME_STATE_NO_CONV, IME_SWITCH_AS_IS, IME_SWITCH_OFF,
    IME_SWITCH_ON, KINSOKU_CHARS_MAX_LEN, KINSOKU_HEAD_DEFAULT, KINSOKU_TAIL_DEFAULT,
    LINE_NUMBER_DIGITS_DEFAULT, LINE_NUMBER_DIGITS_MAX, LINE_NUMBER_DIGITS_MIN,
    LINE_NUMBER_UNIT_LOGICAL, LINE_NUMBER_UNIT_ROW, LINE_SPACING_MAX, SEPARATOR_CHAR,
    SEPARATOR_CHAR_DEFAULT, SEPARATOR_LINE, SEPARATOR_NONE, SMART_INDENT_CPP, SMART_INDENT_NONE,
    TAB_MARK_LONG_ARROW, TAB_MARK_SHORT_ARROW, TAB_MARK_TEXT, TYPE_ITEMS, TypeChange, TypeItem,
    TypeValues, TypesLoaded, WRAP_INDENT_LINE_START, WRAP_INDENT_NONE, WRAP_INDENT_TAB, add_type,
    delete_keyword_set, delete_type, duplicate_type, edit_keyword_set, edit_type_changes,
    edit_types_text, materialize_type_order, move_type, new_types_file_text, next_type_id,
    numbered_type_id, option_label_base, parse_types, regex_keyword_ok, rename_keyword_set,
    reset_type, resolve_type, setting_to_value, type_block_line, type_block_text,
    type_block_written, valid_separator_char, value_to_setting,
};
