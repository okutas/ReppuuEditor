//! 編集に合わせて本文内のバイト位置を更新する。
//!
//! 書き換えの範囲 `[s, e)` より前はそのまま、`e` 以降は増えた長さだけずらし、範囲の中は `s` にする。
//! 一括の書き換えは、置換の並びを前から順に当てる(位置を並べ替えて一度だけ歩く)。

use std::ops::Range;

/// 1 回の書き換え(`range` を長さ `new_len` の文字列に置き換える)のあとの `pos`
pub fn shift_position(pos: usize, range: &Range<usize>, new_len: usize) -> usize {
    if pos < range.start {
        pos
    } else if pos >= range.end {
        pos - range.len() + new_len
    } else {
        range.start
    }
}

/// 置換リスト(編集前範囲と挿入文字列長の組。位置順・重複なし)を先頭から適用し、`positions` を一括更新する
pub fn shift_positions(
    positions: &mut [usize],
    pieces: impl IntoIterator<Item = (Range<usize>, usize)>,
) {
    if positions.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..positions.len()).collect();
    order.sort_by_key(|&i| positions[i]);
    let mut next = 0;
    let mut shift: isize = 0;
    let moved = |pos: usize, shift: isize| pos.saturating_add_signed(shift);
    for (range, new_len) in pieces {
        while next < order.len() && positions[order[next]] < range.start {
            let p = &mut positions[order[next]];
            *p = moved(*p, shift);
            next += 1;
        }
        while next < order.len() && positions[order[next]] < range.end {
            positions[order[next]] = moved(range.start, shift);
            next += 1;
        }
        shift += new_len as isize - range.len() as isize;
    }
    for &i in &order[next..] {
        positions[i] = moved(positions[i], shift);
    }
}

/// 置換の並びが分からない一括の書き換えのあと、位置を本文の長さ `len` で切る
pub fn clamp_positions(positions: &mut [usize], len: usize) {
    for p in positions {
        *p = (*p).min(len);
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/track/tests.rs"]
mod tests;
