//! 外部 DLL(正規表現ライブラリ・MIGEMO)を読み込んで関数を呼び出すインターフェース。OS に依存するコードは持たない。
//! 読み込みと呼び出しは platform-win が実装する。

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// 外部 DLL を読み込めなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryError {
    /// ファイルが無い
    NotFound,
    /// 64 ビット版の DLL ではない
    Not64Bit,
    /// 必要な関数が無い
    MissingFunctions,
    /// その他の理由(OS のエラーメッセージ)
    Os(String),
}

/// 正規表現ライブラリが生成したパターンの識別子
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PatternId(pub u64);

/// 読み込んだ正規表現ライブラリ 1 つ(プロセス終了まで解放しない)
pub trait RegexLibrary: Send + Sync {
    /// バージョン文字列
    fn version(&self) -> String;
    /// パターンをコンパイルする。成功時は識別子とキャプチャ数(全体を表す 0 を含む)。構文エラー時は DLL のエラーメッセージ
    fn compile(&self, pattern: &str, options: &str) -> Result<(PatternId, usize), String>;
    /// コンパイル済みパターンで、`text`(UTF-16、NUL なし)の `from`(UTF-16 位置)から検索する。
    /// 一致時は部分ごとの範囲(UTF-16 位置。0 は全体、不一致部分は None)、不一致時は None。実行時エラーは Err(DLL のエラーメッセージ)
    fn find(
        &self,
        id: PatternId,
        text: &[u16],
        from: usize,
    ) -> Result<Option<Vec<Option<Range<usize>>>>, String>;
    /// コンパイル済みパターンを解放する
    fn free(&self, id: PatternId);
}

/// 照合器やアウトライン指定などが `Debug` を実装できるよう、中身は出力しない
impl std::fmt::Debug for dyn RegexLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RegexLibrary")
    }
}

/// MIGEMO の演算子番号(`migemo_set_operator` の引数)
pub const MIGEMO_OP_OR: i32 = 0;
pub const MIGEMO_OP_NEST_IN: i32 = 1;
pub const MIGEMO_OP_NEST_OUT: i32 = 2;
pub const MIGEMO_OP_SELECT_IN: i32 = 3;
pub const MIGEMO_OP_SELECT_OUT: i32 = 4;
pub const MIGEMO_OP_NEWLINE: i32 = 5;

/// 読み込んだ MIGEMO DLL 1 つ(プロセス終了まで解放しない)
pub trait MigemoLibrary: Send + Sync {
    /// 辞書ファイルを開く(`migemo_open` の後に `migemo_is_enable` を確認し、0 なら閉じて CannotLoad)
    fn open(&self, dict: &Path) -> Result<Box<dyn MigemoDict>, MigemoOpenError>;
}

/// 辞書を開けなかった理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigemoOpenError {
    /// パスに OS の ANSI コードページで表現できない文字が含まれている
    PathChars,
    /// 辞書を読み込めない
    CannotLoad,
}

/// 開いた辞書(UI スレッド専用。破棄時に `migemo_close` を呼ぶ)
pub trait MigemoDict {
    /// `migemo_set_operator`(成功なら true)
    fn set_operator(&self, index: i32, op: &[u8]) -> bool;
    /// `migemo_query`。語・戻り値の正規表現とも辞書の文字コードのバイト列(NUL なし)。NULL ポインターなら None。
    /// 返された文字列はコピーしてから `migemo_release` する
    fn query(&self, word: &[u8]) -> Option<Vec<u8>>;
}

/// 外部 DLL の読み込みインターフェース
pub trait ExternalLibraries: Send + Sync {
    /// `path`(フルパス)の正規表現ライブラリを読み込む。ファイルが無ければ NotFound
    fn load_regex(&self, path: &Path) -> Result<Arc<dyn RegexLibrary>, LibraryError>;
    /// `path`(フルパス)の MIGEMO DLL を読み込む。ファイルが無ければ NotFound
    fn load_migemo(&self, path: &Path) -> Result<Arc<dyn MigemoLibrary>, LibraryError>;
}
