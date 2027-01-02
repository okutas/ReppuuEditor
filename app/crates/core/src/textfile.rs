//! 文字コードを判定してファイルを `TextBuffer` として読み込む(エディタで開かず内容だけ必要な場合向け)。
//! バイナリファイルは除外する。Grep やファイル比較で使用する。

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_encoding::CharCode;

use crate::buffer::TextBuffer;
use crate::chunk::Chunk;
use crate::eol::EolMode;
use crate::reader::{OpenMode, ReadError, read_chunks_full_eol};

/// バイナリ判定に使う先頭サイズ(デコード後バイト数)
pub const NON_TEXT_PROBE_BYTES: usize = 64 * 1024;

/// ファイルの先頭の本文 `head`(デコードした文字列)から、文字でないファイルか見分ける。
/// 先頭 `NON_TEXT_PROBE_BYTES` までに NUL(U+0000)があれば、文字でない。
/// UTF-16 の文字コード(判定されたもの・指定されたもの)は、NUL を含まないので見分けない
pub fn is_non_text(head: &str, code: CharCode) -> bool {
    if matches!(code, CharCode::Utf16Le | CharCode::Utf16Be) {
        return false;
    }
    let mut end = head.len().min(NON_TEXT_PROBE_BYTES);
    // 文字の途中で切らない
    while !head.is_char_boundary(end) {
        end -= 1;
    }
    memchr::memchr(0, &head.as_bytes()[..end]).is_some()
}

/// ファイルを読んだ結果
pub enum TextRead {
    /// 本文と、文字コード・BOM
    Body {
        buffer: TextBuffer,
        code: CharCode,
        bom: bool,
    },
    /// 非テキスト(バイナリ)
    NonText,
    /// 開けない・読めない(理由の文字列つき)
    Unreadable(String),
    /// 途中で中止された
    Canceled,
}

/// `path` のファイルを、`mode` の文字コード(`Auto` なら自動判定)で読んで本文にする。
/// `cancel` が立ったら、読むのをやめて `Canceled`
pub fn read_text_file(path: &Path, mode: OpenMode, cancel: &AtomicBool) -> TextRead {
    read_text_file_eol(path, mode, EolMode::Ascii, cancel)
}

/// `read_text_file` の、改行として見る範囲の指定つき。できた本文は `eol_mode` で改行を数える
pub fn read_text_file_eol(
    path: &Path,
    mode: OpenMode,
    eol_mode: EolMode,
    cancel: &AtomicBool,
) -> TextRead {
    let handle = match File::open(path) {
        Ok(handle) => handle,
        Err(e) => return TextRead::Unreadable(e.to_string()),
    };
    let header = std::cell::Cell::new(None::<(CharCode, bool)>);
    let (mut non_text, mut canceled, mut first) = (false, false, true);
    let mut buffer = TextBuffer::new_with(eol_mode);
    let read = read_chunks_full_eol(
        handle,
        mode,
        false,
        false,
        eol_mode,
        |code, bom| header.set(Some((code, bom))),
        |chunk: Chunk, _| {
            if cancel.load(Ordering::Relaxed) {
                canceled = true;
                return false;
            }
            if first {
                first = false;
                let code = header.get().map_or(CharCode::DEFAULT, |h| h.0);
                if is_non_text(chunk.as_str(), code) {
                    non_text = true;
                    return false;
                }
            }
            buffer.push_chunk(Arc::new(chunk));
            true
        },
    );
    if canceled {
        return TextRead::Canceled;
    }
    if non_text {
        return TextRead::NonText;
    }
    match read {
        Ok(_) => {}
        Err(ReadError::Io(reason)) => return TextRead::Unreadable(reason),
        Err(ReadError::Cancelled) => return TextRead::Canceled,
    }
    let (code, bom) = header.get().unwrap_or((CharCode::DEFAULT, false));
    TextRead::Body { buffer, code, bom }
}

#[cfg(test)]
#[path = "../../../test/core/unit/textfile/tests.rs"]
mod tests;
