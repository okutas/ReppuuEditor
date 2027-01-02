//! タグファイル生成プログラム（外部コマンド）へ渡す引数と、標準入力へ渡すファイルリストの組み立て。
//!
//! 引数の順序は、位置を行番号形式にする指定、オプション欄の文字列（そのまま）、出力ファイル名、
//! 最後にサブフォルダも対象にする指定（`-R`）または標準入力からファイル名を読む指定（`-L -`）。

use crate::names::name_sort_key;

use super::TAG_FILE_NAME;

/// 位置を行番号形式にする引数
const ARG_NUMBER_LINES: &str = "--excmd=number";
/// 出力ファイル名指定のプレフィックス
const ARG_OUTPUT: &str = "-f";
/// サブフォルダ再帰指定
const ARG_RECURSIVE: &str = "-R";
/// 標準入力からファイル名を読み込む指定
const ARG_FILES_FROM_STDIN: &str = "-L -";
/// 引数の区切り
const ARG_SEPARATOR: char = ' ';
/// ファイル名リストの区切り文字
const NAME_SEPARATOR: u8 = b'\n';
const CARRIAGE_RETURN: u8 = b'\r';

/// フォルダ内の 1 エントリ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
}

/// 外部コマンドに渡す引数文字列を生成する。`options` はオプション欄の文字列（空白のみなら含めない）。
/// `subfolders` が真なら `-R`、偽なら `-L -`（標準入力に `file_list` の内容を渡す）
pub fn ctags_arguments(options: &str, subfolders: bool) -> String {
    let mut parts: Vec<String> = vec![ARG_NUMBER_LINES.to_string()];
    if !options.trim().is_empty() {
        parts.push(options.to_string());
    }
    parts.push(format!("{ARG_OUTPUT} {TAG_FILE_NAME}"));
    parts.push(
        if subfolders {
            ARG_RECURSIVE
        } else {
            ARG_FILES_FROM_STDIN
        }
        .to_string(),
    );
    parts.join(&ARG_SEPARATOR.to_string())
}

/// 標準入力に渡すバイト列を生成する。フォルダ内のファイル名（ディレクトリは除く）を名前順（大小無視、
/// 同じなら元の名前順）に 1 行 1 件（LF 区切り）で並べる。`to_ansi` は名前を ANSI コードページのバイト列へ変換する関数で、
/// 変換できない名前は `None` を返し、そのファイルは除外する
pub fn ctags_file_list(
    entries: &[FolderEntry],
    to_ansi: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let mut names: Vec<&str> = entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.name.as_str())
        .collect();
    names.sort_by_cached_key(|n| name_sort_key(n));
    let mut out = Vec::new();
    for name in names {
        let Some(bytes) = to_ansi(name) else {
            continue;
        };
        // 改行を含む名前はリスト形式を壊すため除外する
        if bytes.contains(&NAME_SEPARATOR) || bytes.contains(&CARRIAGE_RETURN) {
            continue;
        }
        out.extend_from_slice(&bytes);
        out.push(NAME_SEPARATOR);
    }
    out
}
