//! 検索・置換の照合、行単位の走査、上下・折り返し検索、置換後文字列の展開（OS 非依存）。
//!
//! - `matcher`: 検索語と条件から照合器を構築する（`fancy-regex` の `Regex` 1 つ。正規表現ライブラリがあれば利用可能）
//! - `library`: 正規表現ライブラリ（外部 DLL）でコンパイルしたパターンと、UTF-8 / UTF-16 位置の変換
//! - `scan`: 本文（チャンク列）の行単位の走査、超長大行のウィンドウ、ラウンドトリップしない SJIS の符号を表す文字の読み替え
//! - `find`: 上下・折り返し検索（中断・再開可能）と、範囲内の一致を順に返す処理
//! - `replace`: 置換後文字列の解析と展開
//! - `iterate`: 置換の繰返し（置換後の文字列から再検索して置換する）
//! - `grep`: Grep の構成要素（フォルダ走査、パターン、結果文字列、タグジャンプの行解析など）
//! - `tags`: タグファイルの処理（1 行解析、探索範囲の走査、照合、検索パターンからの行番号特定、生成用引数）

mod find;
pub mod grep;
mod iterate;
mod library;
mod matcher;
mod names;
mod replace;
mod scan;
pub mod tags;

pub use crate::find::{
    Direction, FindJob, FindRequest, ScanEnd, Step, for_each_match, matching_lines,
};
pub use crate::iterate::{IterHit, for_each_iterative, replace_iteratively};
pub use crate::library::LibraryRegex;
pub use crate::matcher::{Matcher, PatternError, SearchOptions};
pub use crate::replace::Replacement;
pub use crate::scan::{Match, WindowConfig};

#[cfg(test)]
#[path = "../../../test/search/unit/tests.rs"]
mod tests;
