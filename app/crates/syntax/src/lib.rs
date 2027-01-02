//! タイプ(ファイル種別)の定義、組み込みタイプとキーワードセット、ファイル名からのタイプ判定、
//! 対応括弧のペア定義と探索、行の色分け計算、言語ごとのアウトライン解析とルールファイル読み込み。
//! OS にも画面にも依存しない。

mod bracket;
mod builtin;
mod highlight;
#[cfg(test)]
#[path = "../../../test/syntax/unit/highlight_tests.rs"]
mod highlight_tests;
mod marks;
#[cfg(test)]
#[path = "../../../test/syntax/unit/marks_tests.rs"]
mod marks_tests;
mod name_match;
mod outline;
mod regexkw;
mod scan;
mod state;
mod table;
#[cfg(test)]
#[path = "../../../test/syntax/unit/tests.rs"]
mod tests;
mod typedef;
mod words;

pub use bracket::{BRACKET_PAIRS, BracketScan, ScanDir, bracket_of};
pub use highlight::{Highlighter, Highlighters};
pub use marks::{
    CountEvent, MARK_BYTES, Mark, Scanner, StateTable, TAIL_SLACK, TableState, TextSource, count,
    recount,
};
pub use name_match::{extension_matches, has_output_token};
pub use outline::{
    ITEM_TEXT_MAX_BYTES, Item, Items, OutlineMethod, OutlineScanner, RuleRegex, RuleSet,
    ScanOptions, builtin_rule_regex,
};
pub use regexkw::{RegexKeyword, parse_regex_keyword};
pub use scan::UrlHit;
pub use state::{
    HUE_COUNT, HUE_GROUP, Heredoc, HeredocEnd, Hue, LineState, Quote, QuoteKind, Scan, Span,
};
pub use table::{Overlay, TypePatch, TypeTable};
pub use typedef::{
    BlockComment, ColorSwitches, FIELD_COUNT, Field, HEREDOC_NONE, HEREDOC_PHP, HEREDOC_SHELL,
    KEYWORD_DICTS_MAX, KEYWORD_HELP_MENU_BOTTOM, KEYWORD_HELP_MENU_NONE, KEYWORD_HELP_MENU_TOP,
    LineComment, Setting, StringEscape, TypeDef, valid_id,
};
pub use words::KeywordSet;

/// タイプ数の上限
pub const TYPES_MAX: usize = 60;
/// キーワードセット数の上限
pub const KEYWORD_SETS_MAX: usize = 100;
/// キーワードセット名の最大文字数
pub const KEYWORD_SET_NAME_MAX: usize = 64;
/// 1 セットあたりの最大単語数
pub const WORDS_PER_SET_MAX: usize = 15_000;
/// 1 単語の最大文字数
pub const WORD_LEN_MAX: usize = 63;
/// 1 タイプで使用できるキーワードセット数の上限
pub const SETS_PER_TYPE_MAX: usize = 10;
/// 1 タイプあたりの正規表現キーワード数の上限
pub const REGEX_PER_TYPE_MAX: usize = 100;
/// 行コメントの桁の指定の上限
pub const COMMENT_COLUMN_MAX: u32 = 1000;
/// アウトライン解析方式の識別名
pub const OUTLINE_METHODS: [&str; 14] = [
    "text", "wz", "cpp", "java", "python", "cobol", "vb", "plsql", "perl", "asm", "html", "tex",
    "erlang", "rule",
];
/// 拡張子欄で Grep 結果ウィンドウを表すトークン
pub const OUTPUT_TOKEN: &str = "output";
/// 「基本」タイプの識別名
pub const DEFAULT_ID: &str = "default";
/// CSV・TSV タイプの識別名
pub const CSV_ID: &str = "csv";
/// Grep 結果ウィンドウの識別名
pub const GREP_ID: &str = "grep";
