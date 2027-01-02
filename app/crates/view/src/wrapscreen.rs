//! 折り返し有効時の本文描画と縦スクロール範囲の計算。
//! 折り返し無効時(既定)の経路は `screen.rs` のまま変更しない。ここは表示行単位で描画する。
//! 表示行の桁は、表示行先頭を 0 とする(タブ計算ルールと同様)。

use reppuu_core::{
    CURRENT_RULES, Document, Line, RowLayout, RowRef, RowSpan, Selection, WrapRules, WrapSpec,
    line_rows_with,
};
use reppuu_platform::{Cell, DrawItem, Rect};

use crate::geometry::{Geometry, ViewLimits, Viewport};
use crate::guides::{Guides, caret_color, even_line_background, is_even_line, push_guides};
use crate::highlight::{
    Decor, Emphasis, HighlightQuery, StyleSpan, clip_spans, push_decor, push_underline, style_spans,
};
use crate::rowindex::RowIndex;
use crate::ruler::{EndMark, eol_kind_at, hide_control_glyphs, push_symbols};
use crate::screen::{
    ScreenParams, UNDERLINE_OFFSET, UNDERLINE_WIDTH, brackets_in, caret_cols, caret_for, col_x,
    cursor_line_background, cursor_line_underline, cursors_on_line, floor_char_boundary,
    line_columns, mark_color_of, push_line_number, push_line_number_as, push_runs,
};
use crate::scroll::Scroll;

/// 折り返しの指定と、表示行の数の表(縦スクロールバー用)。折り返しの決まりは、表の決まりと同じ
#[derive(Clone, Copy)]
pub struct WrapView<'a> {
    pub spec: WrapSpec,
    pub index: Option<&'a RowIndex>,
    /// 折り返しの決まり(表示行を数える表と同じもの)
    pub rules: &'a WrapRules,
    /// 行番号を表示行ごとに出すか(文書の先頭から数えた表示行の番号。表の見込みを含む)
    pub row_numbers: bool,
}

impl<'a> WrapView<'a> {
    /// 折り返さない
    pub const fn off() -> Self {
        Self {
            spec: WrapSpec::OFF,
            index: None,
            rules: &CURRENT_RULES,
            row_numbers: false,
        }
    }

    /// 決まりは、表 `index` が数えている決まり
    pub fn new(spec: WrapSpec, index: &'a RowIndex) -> Self {
        Self {
            spec,
            index: Some(index),
            rules: index.rules(),
            row_numbers: false,
        }
    }

    /// 行番号を表示行ごとに出すか指定する
    pub fn with_row_numbers(mut self, on: bool) -> Self {
        self.row_numbers = on;
        self
    }

    /// 表示行を歩く `RowLayout`(この折り返しの決まりで)
    pub fn layout(
        &self,
        buf: &'a reppuu_core::TextBuffer,
        metric: &'a dyn reppuu_core::ColumnMetric,
    ) -> RowLayout<'a> {
        RowLayout::new(buf, metric, self.spec).with_rules(self.rules)
    }

    /// `layout` の、長い行を歩かず見積もる版
    pub fn layout_estimate(
        &self,
        buf: &'a reppuu_core::TextBuffer,
        metric: &'a dyn reppuu_core::ColumnMetric,
    ) -> RowLayout<'a> {
        RowLayout::with_estimate(buf, metric, self.spec).with_rules(self.rules)
    }
}

/// 画面先頭の表示行: (先頭手前の空き行数, 本文先頭の表示行)
pub(crate) fn top_of(geo: &Geometry, vp: &Viewport) -> (usize, RowRef) {
    let pad_left = geo.top_pad.saturating_sub(vp.top_line);
    let base = if vp.top_line >= geo.top_pad {
        RowRef {
            line: vp.top_line - geo.top_pad,
            row: vp.top_row,
        }
    } else {
        RowRef::default()
    };
    (pad_left, base)
}

/// 表示行の並びの中で、行内容の位置 `off` を含む表示行の番号(境目は次の表示行。行末は最後)
fn row_index_of(spans: &[RowSpan], off: usize) -> usize {
    let last = spans.len().saturating_sub(1);
    spans
        .iter()
        .position(|s| off < s.end)
        .map_or(last, |i| i.min(last))
}

/// 行内の位置 `rel` のキャレットを、表示行 `span` に描くか(表示行の境目は、`upstream` なら前の表示行の終わり)。
/// `first`・`last` は論理行の最初・最後の表示行。`empty_next` は、次が行末のキャレットを置くための空の表示行
fn caret_on_span(
    span: &RowSpan,
    (first, last, empty_next): (bool, bool, bool),
    rel: usize,
    upstream: bool,
) -> bool {
    let after_start =
        rel > span.start || (rel == span.start && (first || !upstream || span.start == span.end));
    let before_end = rel < span.end || (rel == span.end && (last || (upstream && !empty_next)));
    after_start && before_end
}

/// 行の読み込みの上限(バイト)。区間に分ける長さ L(普通の行は L 未満)。区間に分けていなければ制限しない
fn line_cap(p: &ScreenParams) -> usize {
    p.doc
        .buffer
        .long_index()
        .config()
        .map_or(usize::MAX, |c| c.seg_len)
}

/// キャレットの行に変換中の文字列(IME)を差し込んだもの。変換中の文字列を含めて折り返す
struct PreLine {
    text: String,
    /// 差し込んだ文字列の中のカーソルの位置(行の文字列の中)
    caret_off: usize,
    /// 変換中の文字列の範囲(下線)
    underline: (usize, usize),
}

fn preedit_line(p: &ScreenParams, line: &Line) -> Option<PreLine> {
    let pre = p.edit.preedit?;
    if pre.text.is_empty() || line.long {
        return None;
    }
    let off = p.edit.selection.caret.checked_sub(line.start)?;
    if off > line.text.len() || !line.text.is_char_boundary(off) {
        return None;
    }
    let mut text = line.text.clone();
    text.insert_str(off, &pre.text);
    let cursor = pre
        .cursor
        .map_or(pre.text.len(), |c| floor_char_boundary(&pre.text, c.0));
    Some(PreLine {
        text,
        caret_off: off + cursor,
        underline: (off, off + pre.text.len()),
    })
}

/// キャレットのある表示行と、その中の桁
fn caret_target(p: &ScreenParams, layout: &RowLayout) -> Option<(RowRef, u32)> {
    let buf = &p.doc.buffer;
    let caret = p.edit.selection.caret;
    if p.edit.preedit.is_some_and(|pre| !pre.text.is_empty()) {
        let line_no = buf.line_of(caret);
        let line = buf.lines_from(line_no, 1, line_cap(p)).pop()?;
        if let Some(pl) = preedit_line(p, &line) {
            let spans = line_rows_with(
                &pl.text,
                layout.spec,
                p.columns,
                layout.rules,
                line_no + 1 < buf.len_lines(),
            );
            let idx = row_index_of(&spans, pl.caret_off);
            let s = spans[idx];
            let off = pl.caret_off.max(s.start);
            let col = s.indent
                + p.columns
                    .col_at_byte_from(&pl.text[s.start..], 0, off - s.start)
                    .min(s.cols);
            return Some((
                RowRef {
                    line: line_no,
                    row: u32::try_from(idx).unwrap_or(u32::MAX),
                },
                col,
            ));
        }
    }
    // 矩形選択のキャレットは、行の終わりより右の桁にも置ける
    if let Some(bs) = p.edit.box_sel {
        return Some((bs.caret.row, bs.caret.col));
    }
    let (row, col) = layout.locate(caret, p.edit.caret_upstream);
    // フリーカーソルのキャレットは、行の終わりより右の桁に描く
    Some((row, p.edit.free_col.unwrap_or(col)))
}

/// キャレットのある表示行と、その中の桁(変換中の文字列を含めて折り返した場合)。折り返しているときだけ意味がある
pub fn caret_row(p: &ScreenParams) -> Option<(RowRef, u32)> {
    let layout = p.wrap.layout(&p.doc.buffer, p.columns);
    caret_target(p, &layout)
}

/// キャレットの画面上の矩形(物理ピクセル)。画面の外なら None
pub(crate) fn caret_rect(p: &ScreenParams) -> Option<Rect> {
    let geo = p.geometry;
    let layout = p.wrap.layout(&p.doc.buffer, p.columns);
    let (pad_left, base) = top_of(geo, p.viewport);
    let (target, col) = caret_target(p, &layout)?;
    if target < base {
        return None;
    }
    let d = layout.distance(base, target, geo.visible_rows() as u64 + 1)?;
    let row = pad_left as i64 + d;
    if row < 0 || row as usize >= geo.visible_rows() {
        return None;
    }
    let cw = geo.metrics.cell_width;
    let x = col_x(geo.text_x() as f32, p.viewport.left_col, col, cw);
    Some(Rect::new(
        x.round() as i32,
        geo.row_y(row as usize),
        cw.round() as i32,
        geo.line_height(),
    ))
}

/// 表示行 1 行分のテキストを描画命令に変換する(左に隠れる書記素を除外し、残りを先頭から再計算)
#[allow(clippy::too_many_arguments)]
fn push_text(
    items: &mut Vec<DrawItem>,
    p: &ScreenParams,
    rt: &str,
    origin: f32,
    y: f32,
    mut cells: Vec<Cell>,
    styled: &[StyleSpan],
    emph: &Emphasis,
) {
    let (cw, left) = (p.geometry.metrics.cell_width, p.viewport.left_col);
    let skip = cells.iter().take_while(|c| c.col + c.cols <= left).count();
    if skip >= cells.len() {
        return;
    }
    let base = cells[skip].start;
    let first_col = cells[skip].col;
    let end = cells.last().map_or(base, |c| c.end);
    let last_col = cells.last().map_or(first_col, |c| c.col + c.cols);
    let slice = hide_control_glyphs(rt[base..end].to_string(), p.edit.symbols.control_codes);
    let rebased: Vec<Cell> = cells
        .drain(skip..)
        .map(|c| Cell {
            start: c.start - base,
            end: c.end - base,
            col: c.col - first_col,
            ..c
        })
        .collect();
    let spans = style_spans(&rebased, styled, base, p.palette.text);
    let spans = emph.apply_bold(spans, &rebased, base, p.palette.text.fg);
    push_runs(
        items,
        p.palette,
        col_x(origin, left, first_col, cw),
        y,
        cw,
        slice,
        rebased,
        spans,
    );
    // 本文の下線(本文の色の項目に入っているとき)
    if p.palette.text.underline {
        push_underline(items, p, y, first_col, last_col, p.palette.text.fg);
    }
}

/// 折り返しているときの本文(行番号の欄を含む)の描画命令。`d` は描き直す範囲(本文の領域の中)
pub(crate) fn body(
    p: &ScreenParams,
    d: Rect,
    items: &mut Vec<DrawItem>,
    numbers: &mut Vec<DrawItem>,
) {
    let geo = p.geometry;
    let pal = p.palette;
    let (cw, lh) = (geo.metrics.cell_width, geo.metrics.line_height);
    let lh_px = geo.line_height().max(1);
    let vp = p.viewport;
    // 画面の行の番号は、本文の領域(ルーラーの下)の上端から数える
    let top = geo.rows_top();
    let first_row = ((d.y - top) / lh_px) as usize;
    let last_row = ((d.bottom() - 1 - top) / lh_px) as usize;
    let rows = last_row - first_row + 1;
    let buf = &p.doc.buffer;
    let layout = p.wrap.layout(buf, p.columns);
    let (pad_left, base) = top_of(geo, vp);
    // 先頭の空き行(本文の無い行。背景だけ)を飛ばす
    let blank = pad_left.saturating_sub(first_row).min(rows);
    let offset = first_row.saturating_sub(pad_left) as i64;
    let Some(mut cur) = layout.try_step(base, offset) else {
        return;
    };
    let total_lines = buf.len_lines();
    let origin = geo.text_x() as f32;
    let stop_col = vp.left_col + geo.visible_cols() + 1;
    let caret = p.edit.selection.caret;
    let caret_line = buf.line_of(caret);
    let target = caret_target(p, &layout);
    let (mut screen_row, mut remaining) = (first_row + blank, rows - blank);
    let cap = line_cap(p);
    // 行番号を表示行ごとに出すとき、描き始める論理行の最初の表示行の通し番号(0 から。数え終わるまでは見込み)
    // カーソル位置縦線を引く桁(キャレットの表示行の中の桁)
    let guide_caret_col = if p.edit.guides.cursor_column {
        target.map(|(_, col)| col)
    } else {
        None
    };
    let row_numbers = p.wrap.row_numbers && p.wrap.index.is_some();
    let mut line_base = match p.wrap.index {
        Some(index) if row_numbers => index.row_of_line(cur.line, &layout).value,
        _ => 0,
    };
    let sel = p.edit.selection;
    let composing = p.edit.preedit.is_some_and(|pre| !pre.text.is_empty());
    for line in buf.lines_from(cur.line, remaining, cap) {
        if remaining == 0 {
            break;
        }
        let pre = (line.number == caret_line)
            .then(|| preedit_line(p, &line))
            .flatten();
        // 区間に分けた長い行は、桁そろえをしない
        let columns = line_columns(p.columns, line.long);
        let line_text: &str = pre.as_ref().map_or(line.text.as_str(), |x| x.text.as_str());
        let line_len = if line.long {
            buf.line_end(line.number) - line.start
        } else {
            line_text.len()
        };
        // この行の、描く表示行
        // (最初の表示行の番号, 描く表示行, 論理行の表示行の数。長い行は求めない)
        let want = remaining.min(u32::MAX as usize);
        let (first_no, spans, row_count): (u32, Vec<RowSpan>, Option<usize>) = if line.long {
            (
                cur.row,
                layout.rows(line.number, cur.row, want as u32),
                None,
            )
        } else {
            let all = line_rows_with(
                line_text,
                layout.spec,
                p.columns,
                layout.rules,
                line.number + 1 < total_lines,
            );
            let skip = (cur.row as usize).min(all.len());
            let count = all.len();
            (
                cur.row,
                all.into_iter().skip(skip).take(remaining).collect(),
                Some(count),
            )
        };
        // 検索マーク: 普通の行は、行全体で探して表示行ごとに切る(表示行の境目をまたぐ一致のため)
        let line_marks = match p.edit.marks {
            Some(marks) if !line.long && pre.is_none() => {
                Some(marks(line.start..line.start + line.text.len(), false))
            }
            _ => None,
        };
        // 色分け: 普通の行は、行全体で求めて表示行ごとに切る。長い行は表示行ごとに求める(変換中の行は付けない)
        let line_styled: Option<Vec<StyleSpan>> = match p.edit.highlight {
            Some(highlight) if !line.long && pre.is_none() => Some(highlight(&HighlightQuery {
                line: line.number,
                line_start: line.start,
                start: line.start,
                text: &line.text,
                partial: line.truncated,
            })),
            _ => None,
        };
        // 変換中の行のキャレットの表示行
        let pre_caret_row = pre.as_ref().map(|x| {
            let all = line_rows_with(
                &x.text,
                layout.spec,
                p.columns,
                layout.rules,
                line.number + 1 < total_lines,
            );
            u32::try_from(row_index_of(&all, x.caret_off)).unwrap_or(u32::MAX)
        });
        for (i, span) in spans.iter().enumerate() {
            if remaining == 0 {
                break;
            }
            let row_no = first_no + u32::try_from(i).unwrap_or(u32::MAX);
            let y = geo.row_y(screen_row) as f32;
            let rt: String = if line.long {
                buf.slice(line.start + span.start..line.start + span.end)
            } else {
                line_text[span.start..span.end].to_string()
            };
            let (abs_start, abs_end) = (line.start + span.start, line.start + span.end);
            let here = RowRef {
                line: line.number,
                row: row_no,
            };
            // 論理行の最後の表示行か(改行ぶら下げが切で足した空の表示行があるときは、その行だけが最後。
            // 表示行の終わりが行の終わりかでは決めない)
            let last_in_line = match row_count {
                Some(n) => row_no as usize + 1 >= n,
                None => i + 1 == spans.len() && (spans.len() < want || layout.is_last_row(here)),
            };
            // 字下げのある表示行は、本文の桁に字下げを足した桁(字下げの部分には何も描かない)
            let ind = span.indent;
            let colb = |byte: usize| {
                ind + columns
                    .col_at_byte_from(&rt, 0, byte.min(rt.len()))
                    .min(span.cols)
            };
            // 偶数行の背景(カーソル行の背景より下。論理行の番号で決め、すべての表示行を塗る)
            if p.edit.guides.even_lines && is_even_line(line.number) {
                items.push(even_line_background(p, y, lh));
            }
            // カーソル行の背景
            let on_cursor_line = target.is_some_and(|(r, _)| r == here);
            if on_cursor_line && p.edit.cursor_line.background {
                items.push(cursor_line_background(p, y, lh));
            }
            // 色分け(表示行の中の位置にそろえる)。背景が本文と違う範囲は、検索マークの下に塗る
            let styled: Vec<StyleSpan> = match (&line_styled, p.edit.highlight) {
                (Some(all), _) => clip_spans(all, span.start..span.end),
                (None, Some(highlight)) if line.long && pre.is_none() => {
                    highlight(&HighlightQuery {
                        line: line.number,
                        line_start: line.start,
                        start: abs_start,
                        text: &rt,
                        partial: true,
                    })
                }
                _ => Vec::new(),
            };
            push_decor(items, p, &styled, Decor::Background, y, &colb);
            // 検索文字列・対括弧の太字と下線(色の項目に入っているとき)
            let mut emph = Emphasis::default();
            // 検索マークの背景
            if pre.is_none() {
                let ranges: Vec<std::ops::Range<usize>> = match (&line_marks, p.edit.marks) {
                    (Some(m), _) => m.clone(),
                    (None, Some(marks)) => marks(abs_start..abs_end, line.long),
                    _ => Vec::new(),
                };
                for m in ranges {
                    let (a, b) = (m.start.max(abs_start), m.end.min(abs_end));
                    if a >= b {
                        continue;
                    }
                    let (ca, cb) = (colb(a - abs_start), colb(b - abs_start));
                    if cb > ca && cb > vp.left_col && ca < stop_col {
                        let item = pal.search_item(mark_color_of(p, &m));
                        items.push(DrawItem::FillRect {
                            x: col_x(origin, vp.left_col, ca, cw),
                            y,
                            w: (cb - ca) as f32 * cw,
                            h: lh,
                            color: item.bg,
                        });
                        emph.add(*item, (a - abs_start)..(b - abs_start), (ca, cb));
                    }
                }
            }
            // 対括弧の強調(検索マークの上、選択の下)
            if pre.is_none() {
                for (a, b) in brackets_in(p, abs_start, abs_end) {
                    let (ca, cb) = (colb(a - abs_start), colb(b - abs_start));
                    if cb > ca && cb > vp.left_col && ca < stop_col {
                        items.push(DrawItem::FillRect {
                            x: col_x(origin, vp.left_col, ca, cw),
                            y,
                            w: (cb - ca) as f32 * cw,
                            h: lh,
                            color: pal.bracket.bg,
                        });
                        emph.add(pal.bracket, (a - abs_start)..(b - abs_start), (ca, cb));
                    }
                }
            }
            // ほかのカーソルのうち、この表示行にかかるもの
            let extras = cursors_on_line(p, line.number, abs_start, abs_end);
            // 選択範囲の背景。行の終わりまで選んでいれば、最後の表示行だけ改行の分を1桁広げる
            if let Some(bs) = p.edit.box_sel {
                // 矩形選択: 表示行の [左, 右) を、行の終わりより右も含めて塗る
                let (ca, cb) = (
                    bs.left().max(vp.left_col).max(ind),
                    bs.right().min(stop_col),
                );
                if pre.is_none() && here >= bs.top() && here <= bs.bottom() && ca < cb {
                    items.push(DrawItem::FillRect {
                        x: col_x(origin, vp.left_col, ca, cw),
                        y,
                        w: (cb - ca) as f32 * cw,
                        h: lh,
                        color: pal.selection.bg,
                    });
                }
            } else {
                // この表示行で、選択 `sel` がかかる桁の範囲
                let span_cols = |sel: Selection| {
                    let (s, e) = (sel.start(), sel.end());
                    let inside = s < e
                        && e > abs_start
                        && if last_in_line {
                            s <= abs_end
                        } else {
                            s < abs_end
                        };
                    if !inside {
                        return None;
                    }
                    let (a, b) = (s.max(abs_start), e.min(abs_end));
                    let covers_eol = last_in_line && e > abs_end && line.number + 1 < total_lines;
                    let ca = colb(a - abs_start);
                    let cb = colb(b - abs_start) + u32::from(covers_eol);
                    (ca < cb).then_some((ca, cb))
                };
                let primary = (pre.is_none() && !composing)
                    .then(|| span_cols(sel))
                    .flatten();
                let selected = primary
                    .into_iter()
                    .chain(extras.iter().filter_map(|c| span_cols(c.sel)));
                for (ca, cb) in selected {
                    items.push(DrawItem::FillRect {
                        x: col_x(origin, vp.left_col, ca, cw),
                        y,
                        w: (cb - ca) as f32 * cw,
                        h: lh,
                        color: pal.selection.bg,
                    });
                }
            }
            // カーソル行の下線(背景・選択の上、文字の下)
            if on_cursor_line && p.edit.cursor_line.underline {
                items.push(cursor_line_underline(p, y));
            }
            // 指定桁縦線・カーソル位置縦線・ノート線(背景の上、文字の下)
            push_guides(items, p, y, lh, guide_caret_col);
            let mut cells = columns.layout_from(&rt, 0, stop_col.saturating_sub(ind));
            if ind > 0 {
                for c in &mut cells {
                    c.col += ind;
                }
            }
            // 空白などの記号(変換中の行は桁がずれるので出さない)。選択・検索マークの背景の上に描く
            if pre.is_none() {
                let end = EndMark {
                    col: span.cols + ind,
                    eol: if last_in_line {
                        eol_kind_at(p.doc, line.start + line_len)
                    } else {
                        None
                    },
                    eof: last_in_line
                        && line.number + 1 == total_lines
                        && eol_kind_at(p.doc, line.start + line_len).is_none()
                        && !p.doc.is_loading(),
                    wrapped: !last_in_line,
                };
                push_symbols(items, p, y, origin, &rt, &cells, end);
            }
            push_text(items, p, &rt, origin, y, cells, &styled, &emph);
            // 色分けの下線(文字の上に引く)
            push_decor(items, p, &styled, Decor::Underline, y, &colb);
            emph.push_underlines(items, p, y);
            // 変換中の文字列の下線
            if let Some(pl) = &pre {
                let (a, b) = (pl.underline.0.max(span.start), pl.underline.1.min(span.end));
                if a < b {
                    let (ca, cb) = (colb(a - span.start), colb(b - span.start));
                    let uy = y + geo.font.line_height - UNDERLINE_OFFSET;
                    items.push(DrawItem::Line {
                        x1: col_x(origin, vp.left_col, ca, cw),
                        y1: uy,
                        x2: col_x(origin, vp.left_col, cb, cw),
                        y2: uy,
                        width: UNDERLINE_WIDTH,
                        color: pal.text.fg,
                    });
                }
            }
            // キャレット(点滅の消えている間は描かない)
            let caret_col = match (&pre, pre_caret_row) {
                (Some(pl), Some(r)) if r == row_no => {
                    Some(colb(pl.caret_off.max(span.start) - span.start))
                }
                (Some(_), _) => None,
                (None, _) => target.filter(|(r, _)| *r == here).map(|(_, c)| c),
            };
            if let Some(col) = caret_col
                && p.edit.caret_visible
            {
                let x = col_x(origin, vp.left_col, col, cw);
                let byte = pre
                    .as_ref()
                    .map_or(caret.saturating_sub(abs_start), |pl| {
                        pl.caret_off.saturating_sub(span.start)
                    })
                    .min(rt.len());
                let cols = caret_cols(columns, &rt[byte..], col.saturating_sub(ind));
                items.push(DrawItem::Caret(caret_for(
                    p.edit.caret_style,
                    p.edit.overwrite,
                    (x, y),
                    (cw, lh),
                    cols,
                    caret_color(pal, p.edit.ime_on),
                )));
            }
            // ほかのカーソルのキャレット(主なカーソルと同じ形・色で、一緒に点滅する)
            if p.edit.caret_visible && !extras.is_empty() {
                let place = (
                    row_no == 0,
                    last_in_line,
                    spans.get(i + 1).is_some_and(|n| n.start == n.end),
                );
                for c in extras {
                    let Some(rel) = c.sel.caret.checked_sub(line.start) else {
                        continue;
                    };
                    if !caret_on_span(span, place, rel, c.caret_upstream) {
                        continue;
                    }
                    let byte = rel.saturating_sub(span.start).min(rt.len());
                    let col = colb(byte);
                    let cols = caret_cols(columns, &rt[byte..], col.saturating_sub(ind));
                    items.push(DrawItem::Caret(caret_for(
                        p.edit.caret_style,
                        p.edit.overwrite,
                        (col_x(origin, vp.left_col, col, cw), y),
                        (cw, lh),
                        cols,
                        caret_color(pal, p.edit.ime_on),
                    )));
                }
            }
            // 行番号: 論理行の最初の表示行だけ。表示行ごとに出すときは、2 つ目以降の表示行にも番号だけを出す
            // (印は論理行の最初の表示行だけ)
            if row_numbers {
                let number = line_base + u64::from(row_no) + 1;
                push_line_number_as(p, numbers, line.number, number, row_no == 0, y, lh);
            } else if row_no == 0 {
                push_line_number(p, numbers, line.number, y, lh);
            }
            screen_row += 1;
            remaining -= 1;
        }
        if row_numbers {
            line_base += u64::from(layout.rows_in_line(line.number));
        }
        cur = RowRef {
            line: line.number + 1,
            row: 0,
        };
    }
    // 文書の終わりより下の行にも、線を引く(紙のノートのように)
    if p.edit.guides != Guides::default() {
        for row in screen_row..=last_row {
            push_guides(items, p, geo.row_y(row) as f32, lh, guide_caret_col);
        }
    }
}

/// 縦スクロールバーの状態(折り返しているときは表の見込み、そうでなければ論理行)
pub(crate) fn vertical_scroll_for(p: &ScreenParams) -> Scroll {
    match p.wrap.index {
        Some(ix) if p.wrap.spec.is_on() => {
            let layout = p.wrap.layout_estimate(&p.doc.buffer, p.columns);
            vertical_scroll_wrapped(p.doc, p.geometry, p.viewport, &layout, ix)
        }
        _ => crate::screen::vertical_scroll(p.doc, p.geometry, p.viewport),
    }
}

/// 折り返し時の縦スクロールバー状態。総表示行数は未計算ブロックがある場合 `RowIndex` の見積もり値を含む
pub fn vertical_scroll_wrapped(
    doc: &Document,
    geo: &Geometry,
    vp: &Viewport,
    layout: &RowLayout,
    index: &RowIndex,
) -> Scroll {
    let page = geo.full_rows();
    let pad = geo.top_pad;
    let mut total = index.total_rows().value;
    // 読み込み中は、ここまでの行数をファイルの大きさへ伸ばして見積もる
    let (known, est) = (doc.buffer.len_lines(), doc.estimated_lines());
    if est > known && known > 0 {
        total = u64::try_from(u128::from(total) * est as u128 / known as u128).unwrap_or(u64::MAX);
    }
    let total = total as usize + pad;
    let pos = if vp.top_line < pad {
        vp.top_line
    } else {
        pad + index.row_of_line(vp.top_line - pad, layout).value as usize + vp.top_row as usize
    };
    Scroll {
        pos,
        max: total
            .saturating_sub(if geo.scroll_past_end { 1 } else { page })
            .max(pad),
        page,
    }
}

/// 折り返しているときの、スクロール位置の上限。`layout` は見積もり版(`RowLayout::with_estimate`)にする
/// (長い行の末尾まで歩かないため。数え終わるまでは、わずかに手前で止まる)
pub fn limits_wrapped(
    doc: &Document,
    geo: &Geometry,
    max_cols: u32,
    layout: &RowLayout,
) -> ViewLimits {
    let last = layout.last_row();
    let max = if geo.scroll_past_end {
        last
    } else {
        layout.step(last, -(geo.full_rows() as i64 - 1))
    };
    ViewLimits {
        total_lines: doc.buffer.len_lines(),
        full_rows: geo.full_rows(),
        max_cols,
        visible_cols: geo.visible_cols(),
        scroll_past_end: geo.scroll_past_end,
        top_pad: geo.top_pad,
        wrap_max: Some((max.line + geo.top_pad, max.row)),
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/wrapscreen/tests.rs"]
mod tests;
