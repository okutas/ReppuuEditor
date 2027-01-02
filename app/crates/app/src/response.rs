//! レスポンスファイル(起動引数 `-@=<ファイル>`)の展開。UI 非依存の純粋関数のみを置く(ファイル読み込みは引数で注入する)。
//!
//! 起動引数解析の前に、並びの中の `-@=<ファイル>` をファイル内の引数リストに展開する(出現位置へ挿入)。
//! `--` より後ろの `-@` はファイル名扱いのため展開しない。ファイル内の `-@` は無視する(ネスト禁止)。

use std::ffi::OsString;
use std::path::Path;

use reppuu_core::{CharCode, Decoder};

use crate::args::{OPT_RESPONSE, single_dash_option};

/// 読み込みファイルのサイズ上限(バイト。1MB)
pub const RESPONSE_MAX_BYTES: u64 = 1_048_576;
/// 引数の並びの終わりを示す引数(これより後ろはファイル名)
const END_OF_OPTIONS: &str = "--";
/// UTF-8 の BOM
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
/// 引数を囲む引用符
const QUOTE: char = '"';

/// 実ファイルを読み込む(サイズ上限を超える場合は読み込み前にエラーにする)
pub fn read_response_file(path: &Path) -> std::io::Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > RESPONSE_MAX_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "レスポンスファイルが大きすぎる",
        ));
    }
    std::fs::read(path)
}

/// 引数列 `args` 中の `-@=<ファイル>` をファイル内の引数列に展開する。
/// `read` でファイル内容を取得する(相対パスはカレントディレクトリ基準)。1MB 超または読み込み失敗時は該当 `-@` のみ破棄する
pub fn expand_response_files(
    args: impl IntoIterator<Item = OsString>,
    read: impl Fn(&Path) -> std::io::Result<Vec<u8>>,
) -> Vec<OsString> {
    let mut out = Vec::new();
    // `--` 以降は `-` で始まっていてもファイル名(展開しない)
    let mut files_only = false;
    for arg in args {
        if files_only {
            out.push(arg);
            continue;
        }
        let text = arg.to_string_lossy();
        if text == END_OF_OPTIONS {
            files_only = true;
            out.push(arg);
            continue;
        }
        let Some(file) = response_file_of(&text) else {
            out.push(arg);
            continue;
        };
        let Some(bytes) = read(Path::new(file))
            .ok()
            .filter(|b| b.len() as u64 <= RESPONSE_MAX_BYTES)
        else {
            continue;
        };
        for item in split_response_text(&decode_response(&bytes)) {
            if files_only {
                out.push(OsString::from(item));
            } else if item == END_OF_OPTIONS {
                files_only = true;
                out.push(OsString::from(item));
            } else if !is_response_option(&item) {
                out.push(OsString::from(item));
            }
        }
    }
    out
}

/// `-@=<ファイル>` 引数ならファイル名部分を返す(空文字列は None)
fn response_file_of(arg: &str) -> Option<&str> {
    match single_dash_option(arg)? {
        (name, Some(file)) if name == OPT_RESPONSE && !file.is_empty() => Some(file),
        _ => None,
    }
}

/// `-@` 引数か(値の有無を問わない)。ファイル内では無視する
fn is_response_option(arg: &str) -> bool {
    single_dash_option(arg).is_some_and(|(name, _)| name == OPT_RESPONSE)
}

/// ファイル内容を文字列へデコードする。先頭に UTF-8 BOM があれば除去して UTF-8(不正バイトは置換文字)、
/// それ以外は SJIS としてデコードする
pub fn decode_response(bytes: &[u8]) -> String {
    if let Some(body) = bytes.strip_prefix(&UTF8_BOM) {
        String::from_utf8_lossy(body).into_owned()
    } else {
        let mut text = String::new();
        Decoder::new(CharCode::Sjis).decode(bytes, true, &mut text);
        text
    }
}

/// 文字列を引数列に分割する。空白(半角空白・タブ・CR・LF)区切りで、`"` で囲むと空白を含めて 1 引数になる。
/// 引用符内の `""` は `"` 1 文字、`\` は特別扱いしない。閉じられていない `"` は末尾までを囲み範囲として扱う
pub fn split_response_text(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    // 引数の構築中か(`""` だけの空引数も 1 つの引数として扱う)
    let mut started = false;
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == QUOTE {
                if chars.peek() == Some(&QUOTE) {
                    chars.next();
                    cur.push(QUOTE);
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == QUOTE {
            quoted = true;
            started = true;
        } else if matches!(c, ' ' | '\t' | '\r' | '\n') {
            if started {
                items.push(std::mem::take(&mut cur));
                started = false;
            }
        } else {
            cur.push(c);
            started = true;
        }
    }
    if started {
        items.push(cur);
    }
    items
}

#[cfg(test)]
#[path = "../../../test/app/unit/response/tests.rs"]
mod tests;
