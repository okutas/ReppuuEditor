//! ルーラーと、空白などの記号の描画命令。

use reppuu_core::{Document, EolKind, col_at};
use reppuu_platform::{Cell, DrawItem, GlyphKind};

use crate::screen::{ScreenParams, col_x};

/// ルーラーに数字を出すのに要る高さ(行の高さに対する割合)
const RULER_NUMBER_MIN_RATIO: f32 = 0.8;

/// 「[EOF]」の文字
const EOF_TEXT: &str = "[EOF]";

/// 表示する記号(見た目のみ。桁・選択・コピー内容には影響しない)。既定はすべて非表示
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Symbols {
    /// 半角空白
    pub space: bool,
    pub tab: bool,
    /// 全角空白
    pub full_width_space: bool,
    /// 改行(CRLF・LF・CR で形が違う)
    pub eol: bool,
    /// 文書の最後の「[EOF]」
    pub eof: bool,
    /// 折り返し記号(論理行の最後でない表示行の終わり)
    pub wrap_mark: bool,
    /// TAB 記号の見せ方(`tab` が入のとき)
    pub tab_mark: TabMark,
    /// `tab_mark` が文字のときに描く文字
    pub tab_text: TabText,
    /// 制御文字(タブ以外)を枠で描き、字形は描かない
    pub control_codes: bool,
}

/// TAB 記号の見せ方
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabMark {
    /// 指定した文字(タブの先頭の桁から)
    #[default]
    Text,
    /// 先頭の 1 桁の右向きの矢印
    ShortArrow,
    /// タブの桁の全体の右向きの矢印
    LongArrow,
}

/// TAB 記号の文字の最大の文字数
pub const TAB_TEXT_MAX: usize = 8;

/// TAB 記号に描く文字(半角の文字を `TAB_TEXT_MAX` 文字まで)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabText {
    chars: [char; TAB_TEXT_MAX],
    len: usize,
}

impl TabText {
    /// `text` の先頭から `TAB_TEXT_MAX` 文字まで
    pub fn new(text: &str) -> Self {
        let mut v = Self {
            chars: ['\0'; TAB_TEXT_MAX],
            len: 0,
        };
        for c in text.chars().take(TAB_TEXT_MAX) {
            v.chars[v.len] = c;
            v.len += 1;
        }
        v
    }

    pub fn chars(&self) -> &[char] {
        &self.chars[..self.len]
    }
}

/// 既定は「^」
impl Default for TabText {
    fn default() -> Self {
        Self::new("^")
    }
}

/// 制御文字(タブ以外の U+0000〜U+001F と U+007F)か
pub(crate) fn is_control_code(c: char) -> bool {
    (c.is_ascii_control() && c != '\t') || c == '\u{7F}'
}

/// 描画文字列 `text` の制御文字を同じ長さの空白に置き換える(`on` のとき。字形を描画せず枠だけにするため。
/// 制御文字は 1 バイトなので書記素の位置は変わらない)
pub(crate) fn hide_control_glyphs(text: String, on: bool) -> String {
    if !on || !text.chars().any(is_control_code) {
        return text;
    }
    text.chars()
        .map(|c| if is_control_code(c) { ' ' } else { c })
        .collect()
}

/// 表示行(または行)の終わりに出す記号
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EndMark {
    /// 終わりの桁(表示行の先頭、または行頭から数えた桁)
    pub col: u32,
    /// 改行の形(改行の無い行・行の途中の表示行は None)
    pub eol: Option<GlyphKind>,
    /// 文書の最後か(「[EOF]」を出す)
    pub eof: bool,
    /// 折り返しで続く表示行か(論理行の最後でない表示行。折り返し記号を出す)
    pub wrapped: bool,
}

/// 改行の種類の記号の形。NEL・LS・PS は LF と同じ形
pub fn eol_glyph(kind: EolKind) -> GlyphKind {
    match kind {
        EolKind::Crlf => GlyphKind::LineEnd,
        EolKind::Lf | EolKind::Nel | EolKind::Ls | EolKind::Ps => GlyphKind::LineEndLf,
        EolKind::Cr => GlyphKind::LineEndCr,
    }
}

/// 位置 `end`(行の内容の終わり)から始まる改行の形。改行が無ければ None
/// (NEL・LS・PS は、文書の指定が `Unicode` のときだけ改行)
pub(crate) fn eol_kind_at(doc: &Document, end: usize) -> Option<GlyphKind> {
    doc.buffer.eol_kind_at(end).map(eol_glyph)
}

/// タブの先頭の桁に、`text` の文字を並べる(タブの桁数 `cols` を超える分は描かない。空なら何も描かない)
fn push_tab_text(
    items: &mut Vec<DrawItem>,
    text: TabText,
    x: f32,
    y: f32,
    cols: u32,
    color: reppuu_platform::Color,
) {
    let mut s = String::new();
    let mut cells = Vec::new();
    for (i, &ch) in text.chars().iter().take(cols.max(1) as usize).enumerate() {
        let start = s.len();
        s.push(ch);
        cells.push(Cell {
            start,
            end: s.len(),
            col: i as u32,
            cols: 1,
            is_tab: false,
        });
    }
    if cells.is_empty() {
        return;
    }
    items.push(DrawItem::TextRun {
        x,
        y,
        text: s,
        cells,
        color,
        spans: Vec::new(),
    });
}

fn visible(col: u32, cols: u32, left: u32, stop: u32) -> bool {
    col + cols > left && col < stop
}

/// 1行(または表示行)の記号の描画命令。`text` は描く文字列、`cells` はその書記素の桁(`text` の先頭の桁から。
/// 見える範囲だけ)、`origin` は桁 0 の左端の x、`y` は行の上端。`end` は行の終わりに出す記号
pub(crate) fn push_symbols(
    items: &mut Vec<DrawItem>,
    p: &ScreenParams,
    y: f32,
    origin: f32,
    text: &str,
    cells: &[Cell],
    end: EndMark,
) {
    let sym = p.edit.symbols;
    if sym == Symbols::default() {
        return;
    }
    let pal = p.palette;
    let (cw, left) = (p.geometry.metrics.cell_width, p.viewport.left_col);
    let stop = left + p.geometry.visible_cols() + 1;
    if sym.space || sym.tab || sym.full_width_space || sym.control_codes {
        for c in cells {
            if !visible(c.col, c.cols, left, stop) {
                continue;
            }
            let g = &text[c.start..c.end];
            let x = col_x(origin, left, c.col, cw);
            if sym.space && g == " " {
                items.push(DrawItem::Glyph {
                    kind: GlyphKind::Space,
                    x,
                    y,
                    cols: 1,
                    color: pal.space.fg,
                });
            } else if sym.tab && c.is_tab && g.starts_with('\t') {
                // タブの先頭の桁に、指定の文字(既定は「^」)か矢印。桁をそろえるために広げた区切りの字は除く
                if c.col >= left {
                    match sym.tab_mark {
                        TabMark::Text => {
                            push_tab_text(items, sym.tab_text, x, y, c.cols, pal.tab.fg);
                        }
                        TabMark::ShortArrow => items.push(DrawItem::Glyph {
                            kind: GlyphKind::TabShortArrow,
                            x,
                            y,
                            cols: 1,
                            color: pal.tab.fg,
                        }),
                        TabMark::LongArrow => items.push(DrawItem::Glyph {
                            kind: GlyphKind::TabLongArrow,
                            x,
                            y,
                            cols: c.cols.max(1),
                            color: pal.tab.fg,
                        }),
                    }
                }
            } else if sym.control_codes && g.chars().next().is_some_and(is_control_code) {
                items.push(DrawItem::Glyph {
                    kind: GlyphKind::ControlCode,
                    x,
                    y,
                    cols: 1,
                    color: pal.control_code.fg,
                });
            } else if sym.full_width_space && g == "\u{3000}" {
                items.push(DrawItem::Glyph {
                    kind: GlyphKind::FullWidthSpace,
                    x,
                    y,
                    cols: c.cols.max(1),
                    color: pal.zenkaku_space.fg,
                });
            }
        }
    }
    let x = col_x(origin, left, end.col, cw);
    if sym.eol
        && let Some(kind) = end.eol
        && visible(end.col, 1, left, stop)
    {
        items.push(DrawItem::Glyph {
            kind,
            x,
            y,
            cols: 1,
            color: pal.eol.fg,
        });
    }
    if sym.wrap_mark && end.wrapped && visible(end.col, 1, left, stop) {
        items.push(DrawItem::Glyph {
            kind: GlyphKind::WrapMark,
            x,
            y,
            cols: 1,
            color: pal.wrap_mark.fg,
        });
    }
    if sym.eof && end.eof && visible(end.col, EOF_TEXT.len() as u32, left, stop) {
        items.push(DrawItem::FillRect {
            x,
            y,
            w: EOF_TEXT.len() as f32 * cw,
            h: p.geometry.metrics.line_height,
            color: pal.eof.bg,
        });
        items.push(DrawItem::TextRun {
            x,
            y,
            text: EOF_TEXT.to_string(),
            cells: (0..EOF_TEXT.len())
                .map(|i| Cell {
                    start: i,
                    end: i + 1,
                    col: i as u32,
                    cols: 1,
                    is_tab: false,
                })
                .collect(),
            color: pal.eof.fg,
            spans: Vec::new(),
        });
    }
}

/// キャレットの桁(ルーラーの印用)。折り返しているときは表示行の中の桁、そうでなければ行頭からの桁
fn caret_col(p: &ScreenParams) -> u32 {
    if p.wrap.spec.is_on() {
        return crate::wrapscreen::caret_row(p).map_or(0, |(_, col)| col);
    }
    if let Some(bs) = p.edit.box_sel {
        return bs.caret.col;
    }
    let buf = &p.doc.buffer;
    let caret = p.edit.selection.caret;
    col_at(buf, p.columns, buf.line_of(caret), caret)
}

/// ルーラーの描画命令(本文上端、横幅いっぱい)。目盛りは 1 桁ごとに短線、5 桁ごとに中線、
/// 10 桁ごとに長線と数字(桁 ÷ 10)。キャレット桁のマークと折り返し桁の線も引く。桁は表示行先頭基準
pub(crate) fn push_ruler(items: &mut Vec<DrawItem>, p: &ScreenParams) {
    let geo = p.geometry;
    let area = geo.ruler_area();
    if area.h <= 0 {
        return;
    }
    let pal = p.palette;
    items.push(DrawItem::FillRect {
        x: area.x as f32,
        y: area.y as f32,
        w: area.w as f32,
        h: area.h as f32,
        color: pal.ruler.bg,
    });
    let cw = geo.metrics.cell_width;
    let (text_x, right) = (geo.text_x() as f32, geo.rows_area().right() as f32);
    let (origin, left) = (text_x, p.viewport.left_col);
    let rh = area.h as f32;
    // ルーラーの上端(ツールバーを出していれば、その下)
    let oy = area.y as f32;
    let in_text = |x: f32| x >= text_x && x < right;
    // 数字は、帯が行の高さの 8 割以上あるときだけ出す(低いと目盛りの線だけ)
    let show_numbers = area.h as f32 >= geo.font.line_height * RULER_NUMBER_MIN_RATIO;
    // キャレットの桁の印
    let cx = col_x(origin, left, caret_col(p), cw);
    let (x0, x1) = (cx.max(text_x), (cx + cw).min(right));
    if x1 > x0 {
        items.push(DrawItem::FillRect {
            x: x0,
            y: oy,
            w: x1 - x0,
            h: rh,
            color: pal.ruler_caret.fg,
        });
    }
    // 目盛り(1・5・10 桁)と数字
    let cols = geo.visible_cols() + 2;
    for col in left..left.saturating_add(cols) {
        let x = col_x(origin, left, col, cw).round();
        if !in_text(x) {
            continue;
        }
        let len = if col % 10 == 0 {
            rh
        } else if col % 5 == 0 {
            (rh * 0.6).round()
        } else {
            (rh * 0.3).round()
        };
        items.push(DrawItem::Line {
            x1: x,
            y1: oy + rh - len,
            x2: x,
            y2: oy + rh,
            width: 1.0,
            color: pal.ruler.fg,
        });
        if col % 10 == 0 && show_numbers && x + 2.0 < right {
            items.push(DrawItem::SmallText {
                x: x + 2.0,
                y: oy,
                text: (col / 10).to_string(),
                color: pal.ruler.fg,
            });
        }
    }
    // 折り返し桁の線(指定桁・右端): 折り返し桁の位置に、ルーラーの高さいっぱいの線
    if let Some(w) = p.wrap.spec.width() {
        let x = col_x(origin, left, w, cw).round();
        if in_text(x) {
            items.push(DrawItem::Line {
                x1: x,
                y1: oy,
                x2: x,
                y2: oy + rh,
                width: 2.0,
                color: pal.ruler.fg,
            });
        }
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/ruler/tests.rs"]
mod tests;
