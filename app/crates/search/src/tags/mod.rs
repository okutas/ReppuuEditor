//! タグファイル（ctags が出力する、名前と定義位置の一覧）を読むモジュール。UI ウィンドウを作成せずにテストできる
//! （ファイル存在確認・オープン・ANSI デコードは関数・トレイトで受け取る）。
//!
//! - `entry`: 1 行の解析（名前・ファイル・場所・拡張フィールド、メタデータ行の判別）
//! - `charset`: タグファイルの文字コード判定、バイト列から文字列へのデコード
//! - `matching`: 名前の照合（完全一致・前方一致・部分一致、大文字小文字区別）
//! - `locate`: 検索パターンから定義ファイルの行番号を特定（バイト列のまま照合）
//! - `search`: 探索範囲の走査、各タグファイルの読み込み、一覧表示用ヒット情報
//! - `ctags`: タグファイル生成プログラムへの引数と、標準入力用ファイルリストの組み立て
//! - `lines`: バイト列の行分割ユーティリティ

mod charset;
mod ctags;
mod entry;
mod lines;
mod locate;
mod matching;
mod search;

pub use self::charset::AnsiDecoder;
pub use self::ctags::{FolderEntry, ctags_arguments, ctags_file_list};
pub use self::entry::{
    EntryReader, LinePattern, RawEntry, TagEntry, TagLine, TagPlace, parse_tag_entry,
};
pub use self::locate::Located;
pub use self::matching::{TagMatch, TagMatcher, TagQuery};
pub use self::search::{
    FsTagFiles, TagFiles, TagHit, TagRange, TagSearch, TagSearchSummary, resolve_tag_path,
    search_tags,
};

/// タグファイルの名前
pub const TAG_FILE_NAME: &str = "tags";
/// 1 回に読むタグファイル数の上限（同一ファイルは 1 回のみ）
pub const TAG_FILES_MAX: usize = 16;
/// 一覧に出力するタグ数の上限（超えたら探索を終了する）
pub const TAG_HITS_MAX: usize = 1000;
/// タグファイル 1 行の最大長（バイト。超える行はタグとして扱わない）
pub const TAG_LINE_MAX_BYTES: usize = 64 * 1024;
/// タグファイルの文字コード判定のため先頭から読む量（バイト）
pub const TAG_ENCODING_PROBE_BYTES: usize = 64 * 1024;
/// 検索パターンの行番号特定のため、定義ファイルを先頭から読む上限（バイト）
pub const LOCATE_READ_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// 検索パターン照合で 1 行あたり保持する最大長（バイト。超過分は照合しない）
const LOCATE_LINE_MAX_BYTES: usize = 1024 * 1024;
/// ファイル読み込みの 1 チャンクサイズ（バイト）
const READ_CHUNK_BYTES: usize = 64 * 1024;
const TAB: u8 = b'\t';
const LINE_FEED: u8 = b'\n';
