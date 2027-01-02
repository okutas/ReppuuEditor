//! 検索パターンから定義ファイルの行番号を特定する。
//!
//! 定義ファイルをバイト列のまま先頭から読み込み、CR・LF・CRLF をそれぞれ 1 つの改行として行分割し、
//! パターンに一致する最初の行番号（1 始まり）を返す。文字コードは判定しない（ctags が定義行のバイト列をそのままコピーするため）。
//! 読み込み上限は `LOCATE_READ_MAX_BYTES`。超過時は未検出と同じ扱いになる。

use std::io::{ErrorKind, Read};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};

use memchr::memchr;

use super::entry::LinePattern;
use super::lines::{LineSplitter, Terminators};
use super::{LOCATE_LINE_MAX_BYTES, LOCATE_READ_MAX_BYTES, READ_CHUNK_BYTES};

/// 行番号特定の判定結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Located {
    /// 一致した最初の行番号（1 始まり）
    Found(usize),
    /// 未検出（最後まで読んだ・読み込み上限超過・読み込みエラー）
    NotFound,
    /// キャンセルフラグが立った
    Canceled,
}

impl LinePattern {
    /// 行 `line`（改行を含まない）が一致するか。`cut` は行が長すぎて途中までしか保持していないことを示す
    /// （切り詰められた行は行末アンカー付きのパターンとは照合しない）
    fn matches(&self, line: &[u8], cut: bool) -> bool {
        let p = self.bytes.as_slice();
        match (self.at_start, self.at_end) {
            (true, true) => !cut && line == p,
            (true, false) => line.starts_with(p),
            (false, true) => !cut && line.ends_with(p),
            (false, false) => contains_bytes(line, p),
        }
    }

    /// `reader` の内容から、このパターンに一致する最初の行を検索する
    pub fn locate(&self, reader: &mut dyn Read, cancel: &AtomicBool) -> Located {
        let mut splitter = LineSplitter::new(Terminators::Any, LOCATE_LINE_MAX_BYTES);
        let mut number = 0usize;
        let mut found = None;
        let mut sink = |line: &[u8], cut: bool| {
            number += 1;
            if self.matches(line, cut) {
                found = Some(number);
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let mut buf = vec![0u8; READ_CHUNK_BYTES];
        let mut total = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Located::Canceled;
            }
            let room = LOCATE_READ_MAX_BYTES - total;
            if room == 0 {
                // 上限まで読んで未検出。途中で切れた最終行は照合しない
                break;
            }
            let want = buf.len().min(usize::try_from(room).unwrap_or(usize::MAX));
            let n = match reader.read(&mut buf[..want]) {
                Ok(0) => {
                    let _ = splitter.finish(&mut sink);
                    break;
                }
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            total += n as u64;
            if splitter.feed(&buf[..n], &mut sink).is_break() {
                break;
            }
        }
        match found {
            Some(n) => Located::Found(n),
            None => Located::NotFound,
        }
    }
}

/// `hay` に `needle` が含まれるか（空の `needle` は常に一致）
fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else {
        return true;
    };
    let mut from = 0;
    while let Some(i) = memchr(first, &hay[from..]) {
        let start = from + i;
        if hay[start..].starts_with(needle) {
            return true;
        }
        from = start + 1;
    }
    false
}
