//! 画面に見えている範囲と位置の問い合わせ(対括弧の強調で、探す範囲と、括弧が見えているかを決めるのに使う)。

use std::ops::Range;

use reppuu_core::col_at;

use crate::screen::ScreenParams;
use crate::wrapscreen::top_of;

/// 画面に見えている本文の範囲: 最初の表示行の先頭から、最後の表示行の終わり(改行の手前)まで。
/// 本文の行が画面に無ければ None
pub fn visible_text_range(p: &ScreenParams) -> Option<Range<usize>> {
    let geo = p.geometry;
    let buf = &p.doc.buffer;
    let (pad_left, base) = top_of(geo, p.viewport);
    // 先頭の空き行(本文の無い行)を除いた、本文を描く画面の行の数
    let body_rows = geo
        .visible_rows()
        .checked_sub(pad_left)
        .filter(|&n| n > 0)?;
    if p.wrap.spec.is_on() {
        let layout = p.wrap.layout(buf, p.columns);
        let last = layout.step(base, body_rows as i64 - 1);
        return Some(layout.row_range(base).start..layout.row_range(last).end);
    }
    let first = base.line;
    if first >= buf.len_lines() {
        return None;
    }
    let last = (first + body_rows - 1).min(buf.len_lines() - 1);
    Some(buf.line_start(first)..buf.line_end(last))
}

/// 本文の位置 `pos` の文字が画面に見えているとき、(画面の行, 本文の領域の左端から数えた桁)。
/// 画面の行の外、折り返さないとき横に隠れた桁は None
pub fn visible_cell(p: &ScreenParams, pos: usize) -> Option<(usize, u32)> {
    let geo = p.geometry;
    let buf = &p.doc.buffer;
    let (row, col) = if p.wrap.spec.is_on() {
        let layout = p.wrap.layout(buf, p.columns);
        let (pad_left, base) = top_of(geo, p.viewport);
        let (target, col) = layout.locate(pos, false);
        if target < base {
            return None;
        }
        let d = layout.distance(base, target, geo.visible_rows() as u64 + 1)?;
        (usize::try_from(pad_left as i64 + d).ok()?, col)
    } else {
        let line = buf.line_of(pos);
        let row = (line + geo.top_pad).checked_sub(p.viewport.top_line)?;
        (row, col_at(buf, p.columns, line, pos))
    };
    if row >= geo.visible_rows() {
        return None;
    }
    let left = p.viewport.left_col;
    (col >= left && col < left + geo.visible_cols()).then(|| (row, col - left))
}

#[cfg(test)]
#[path = "../../../test/view/unit/visible/tests.rs"]
mod tests;
