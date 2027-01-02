//! Grep の OS 非依存モジュール。
//!
//! - `pattern`: 対象ファイル・除外ファイル・除外フォルダ欄の解析とファイル名照合
//! - `places`: 検索場所欄の解析
//! - `walk`: フォルダを走査し、対象ファイルを順に列挙する
//! - `output`: 結果文書用の文字列生成（見出し・結果行・フォルダ行・末尾）
//! - `tagjump`: タグジャンプ行の解析
//! - `tagbuf`: タグジャンプ用に見出し行を探索する処理（記録済みの行と、上限付きの遡り検索）
//! - `reorder`: 通し番号順への並べ替え
//! - `run`: 走査・検索・集約の 3 スレッドによる Grep 実行
//! - `rewrite`: Grep 置換における本文置換と書き戻し（バックアップ、スキップ理由）
//! - `nontext`: 非テキストファイルの判定
//! - `list`: 末尾に出力するパスの一覧

mod fields;
mod list;
mod nontext;
mod output;
mod pattern;
mod places;
mod reorder;
mod rewrite;
mod run;
mod tagbuf;
mod tagjump;
mod walk;

pub use self::list::{LISTED_PATHS_MAX, PathList};
pub use self::nontext::{NON_TEXT_PROBE_BYTES, is_non_text};
pub use self::output::{
    Assembler, CONTENT_LEAD_CHARS, CONTENT_MAX_CHARS, FOLDER_MARK, FileOutput, FileWriter, Heading,
    Layout, OutputFormat, OutputKind, QUOTE, RESULT_LINES_MAX, ReplaceReport, ReplaceTo,
    SkipReason, Trailer, char_col, charset_label, clip_content, clip_content_in, group_digits,
    heading, trailer,
};
pub use self::pattern::{DEFAULT_TARGET, FileFilter, FilterError};
pub use self::places::{PlacesError, first_invalid_place, parse_places};
pub use self::reorder::Reorder;
pub use self::rewrite::{
    OpenState, ReplaceSpec, backup_path, is_backup_name, is_iterative_replace,
};
pub use self::run::{
    BODY_BUDGET_BYTES, GrepHandle, GrepMsg, GrepProgress, GrepSpec, GrepSummary, OnlyFile,
};
pub use self::tagbuf::{BufferContext, TAG_SCAN_LINES_MAX, TagMarks};
pub use self::tagjump::{
    ScanUp, TAG_LINE_MAX_CHARS, TagContext, TagTarget, parse_tag_line, parse_tag_line_with,
};
pub use self::walk::{FoundFile, WalkEnd, WalkOptions, WalkSummary, walk_files};
