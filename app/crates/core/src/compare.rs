//! 2 つの本文をそれぞれの位置から前方へ比較し、最初に異なる箇所を求める(純粋関数。バックグラウンドスレッドで実行可能)。
//!
//! 文字(UTF-8 のバイト列)を 1 つずつ比べる。改行は、CR・LF・CRLF のどれも同じ 1 つの改行として扱う。
//! 片方が先に終わったら、終わった側の末尾と、もう片方の同じ所が違う所になる(もう片方に残りがあるとき)。
//! チャンクを直接読み、改行を含まない所はバイトのまま比べる。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::buffer::TextBuffer;
use crate::diff::Canceled;
use crate::eol::find_eol_with;

/// `buf` の位置 `pos` から、そのチャンクの終わりまで(本文の終わりなら空)
fn rest_of(buf: &TextBuffer, pos: usize) -> &[u8] {
    if pos >= buf.len_bytes() {
        return &[];
    }
    let ci = buf.chunk_index_at(pos);
    match (buf.chunk_start(ci), buf.chunk_str(ci)) {
        (Some(cs), Some(text)) => text.as_bytes().get(pos - cs..).unwrap_or(&[]),
        _ => &[],
    }
}

/// 同じ長さの 2 つの並びの、最初に違うバイトの位置
fn mismatch(a: &[u8], b: &[u8]) -> Option<usize> {
    let n = a.len().min(b.len());
    let mut i = 0;
    while i + 64 <= n && a[i..i + 64] == b[i..i + 64] {
        i += 64;
    }
    (i..n).find(|&k| a[k] != b[k])
}

/// バイト `k` が文字の途中(続きのバイト)なら、その文字の先頭まで戻した位置
fn char_start(a: &[u8], b: &[u8], mut k: usize) -> usize {
    while k > 0 && (a[k] & 0xC0 == 0x80 || b[k] & 0xC0 == 0x80) {
        k -= 1;
    }
    k
}

/// `a` の `a_pos`、`b` の `b_pos` から前方へ比較し、最初に異なる箇所(`a` 側の位置, `b` 側の位置)を返す。
/// 最後まで一致すれば `Ok(None)`。`cancel` が立ったら Err。`progress` には比較済みの改行数を加算する
pub fn compare_from(
    a: &TextBuffer,
    a_pos: usize,
    b: &TextBuffer,
    b_pos: usize,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Option<(usize, usize)>, Canceled> {
    const CHECK_STEPS: usize = 1024;
    let (len_a, len_b) = (a.len_bytes(), b.len_bytes());
    let (mut pa, mut pb) = (a_pos.min(len_a), b_pos.min(len_b));
    let (mut steps, mut lines) = (0usize, 0usize);
    loop {
        steps += 1;
        if steps.is_multiple_of(CHECK_STEPS) {
            progress.fetch_add(std::mem::take(&mut lines), Ordering::Relaxed);
            if cancel.load(Ordering::Relaxed) {
                return Err(Canceled);
            }
        }
        let (ra, rb) = (rest_of(a, pa), rest_of(b, pb));
        if ra.is_empty() || rb.is_empty() {
            progress.fetch_add(lines, Ordering::Relaxed);
            // 両方が同時に終わったときだけ、違いが無い
            return Ok((pa < len_a || pb < len_b).then_some((pa, pb)));
        }
        // 改行は、それぞれの本文の指定で見る(指定が `Unicode` の本文では NEL・LS・PS も改行)
        let ea = find_eol_with(ra, a.eol_mode()).map_or(ra.len(), |(p, _)| p);
        let eb = find_eol_with(rb, b.eol_mode()).map_or(rb.len(), |(p, _)| p);
        let m = ea.min(eb);
        if let Some(k) = mismatch(&ra[..m], &rb[..m]) {
            let k = char_start(ra, rb, k);
            progress.fetch_add(lines, Ordering::Relaxed);
            return Ok(Some((pa + k, pb + k)));
        }
        pa += m;
        pb += m;
        // 比べ終えた所が、改行か(このチャンクの終わりは改行ではない)
        let a_eol = ea == m && ea < ra.len();
        let b_eol = eb == m && eb < rb.len();
        match (a_eol, b_eol) {
            (true, true) => {
                pa += a.eol_len_at(pa);
                pb += b.eol_len_at(pb);
                lines += 1;
            }
            (true, false) if eb > m => {
                progress.fetch_add(lines, Ordering::Relaxed);
                return Ok(Some((pa, pb)));
            }
            (false, true) if ea > m => {
                progress.fetch_add(lines, Ordering::Relaxed);
                return Ok(Some((pa, pb)));
            }
            // どちらかがチャンクの終わり: 次のチャンクから続ける
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/compare/tests.rs"]
mod tests;
