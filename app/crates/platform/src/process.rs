//! 外部プログラムを起動し、出力を取得するインターフェース(`ProcessRunner`)。
//! OS に依存するコードは持たない。実装は platform-win が行う。

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::types::Result;

/// 起動の指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessSpec {
    /// 起動するプログラム(`cmd.exe` など)
    pub program: String,
    /// プログラムに渡す引数の全体(引用符も含めて、そのまま渡す文字列)
    pub arguments: String,
    /// 作業フォルダー(None は今のプロセスと同じ)
    pub work_dir: Option<PathBuf>,
    /// 出力(標準出力と標準エラー出力)を取得するか。false の場合は新しいコンソールウィンドウで起動し終了を待たない
    pub capture: bool,
    /// 標準入力へ渡すバイト列。None の場合、取得ありなら空入力、取得なしなら新コンソールの標準入力を使用
    pub stdin: Option<Vec<u8>>,
}

/// 起動済みプロセスの制御ハンドル
pub struct ProcessRun {
    /// 出力(標準出力と標準エラー出力を統合)のリーダー。取得なし起動時は None。
    /// EOF(プロセスと子プロセスがパイプを閉じた)で 0 バイトを返す
    pub output: Option<Box<dyn Read + Send>>,
    /// 終了待機・強制終了ハンドル(読み取りスレッドと停止側スレッドで共有)
    pub control: Arc<dyn ProcessControl>,
}

/// 起動済みプロセスの終了待機・強制終了
pub trait ProcessControl: Send + Sync {
    /// プロセスツリーごと強制終了する(終了済みや複数回呼び出しでも安全)
    fn kill(&self);
    /// プロセス終了を待機し終了コードを返す。取得不可なら None。
    /// 出力取得なし(待機しない)の場合は即座に None を返す
    fn wait(&self) -> Option<i32>;
}

/// 外部プログラム起動インターフェース
pub trait ProcessRunner: Send + Sync {
    /// `spec` に従って起動する。失敗時は OS エラーメッセージを含むエラーを返す
    fn start(&self, spec: &ProcessSpec) -> Result<ProcessRun>;

    /// プログラム `name` のファイルを探す。この EXE のフォルダー、次に環境変数 `PATH` のフォルダーの順に探し、
    /// 最初に見つかったファイルのパスを返す(今のフォルダーは探さない)。無ければ None
    fn find_program(&self, name: &str) -> Option<PathBuf> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let path_var = std::env::var_os(PATH_VARIABLE).unwrap_or_default();
        program_candidates(name, exe_dir.as_deref(), &path_var)
            .into_iter()
            .find(|candidate| candidate.is_file())
    }
}

/// プログラムを探すフォルダーの並びを決める環境変数の名前
const PATH_VARIABLE: &str = "PATH";

/// プログラム `name` を探す場所を、探す順に並べる。先頭は EXE のフォルダー `exe_dir`(あれば)、
/// 続けて `path_var`(`PATH` の値。OS の区切りで分ける)の各フォルダー。
/// 空の項目と、相対パスの項目(今のフォルダーからの位置になる)は入れない。同じフォルダーは 1 度だけ
pub fn program_candidates(name: &str, exe_dir: Option<&Path>, path_var: &OsStr) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let from_path = std::env::split_paths(path_var);
    for folder in exe_dir.map(Path::to_path_buf).into_iter().chain(from_path) {
        if folder.is_absolute() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders.into_iter().map(|f| f.join(name)).collect()
}

#[cfg(test)]
#[path = "../../../test/platform/unit/process/tests.rs"]
mod tests;
