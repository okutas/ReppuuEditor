//! 本文の線(指定桁縦線・カーソル位置縦線・ノート線)・偶数行の背景色・キャレットの色。
//! 線は 1 画素で、表示行ごとに、背景(偶数行・カーソル行・検索の印・選択)の上、文字の下に描く。

use reppuu_platform::{Color, DrawItem, Palette};

use crate::screen::{ScreenParams, col_x, cursor_line_span};

/// 指定桁縦線の本数の上限
pub const VERTICAL_LINES_MAX: usize = 16;

/// 指定桁縦線の桁(1 から数える。桁 N の右端に引く)。小さい順
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerticalCols {
    cols: [u32; VERTICAL_LINES_MAX],
    len: usize,
}

impl VerticalCols {
    /// `cols` から生成する(`VERTICAL_LINES_MAX` 本を超えた分は破棄する)
    pub fn new(cols: &[u32]) -> Self {
        let mut v = Self::default();
        for &c in cols.iter().take(VERTICAL_LINES_MAX) {
            v.cols[v.len] = c;
            v.len += 1;
        }
        v
    }

    pub fn as_slice(&self) -> &[u32] {
        &self.cols[..self.len]
    }
}

/// 本文の線と偶数行の背景色の入り切り(タイプごとの設定)。既定は何も描かない
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Guides {
    /// 指定桁縦線(出さないときは空)
    pub vertical: VerticalCols,
    /// カーソル位置縦線
    pub cursor_column: bool,
    /// ノート線
    pub note_lines: bool,
    /// 偶数行の背景色
    pub even_lines: bool,
}

/// 論理行 `line`(0 から)が、偶数番目(2・4・…番目)の行か
pub(crate) fn is_even_line(line: usize) -> bool {
    line % 2 == 1
}

/// 偶数行の背景(表示行 1 つぶん。`y` は表示行の上端)
pub(crate) fn even_line_background(p: &ScreenParams, y: f32, lh: f32) -> DrawItem {
    let (x, w) = cursor_line_span(p.geometry);
    DrawItem::FillRect {
        x,
        y,
        w,
        h: lh,
        color: p.palette.even_line.bg,
    }
}

/// キャレットの色。IME が開いている(`ime_on`)ときは `caret_ime_on`、閉じていれば `caret`
pub fn caret_color(pal: &Palette, ime_on: bool) -> Color {
    if ime_on {
        pal.caret_ime_on.fg
    } else {
        pal.caret.fg
    }
}

/// 表示行 1 行分(`y` は上端、`lh` は高さ)の指定桁縦線・カーソル位置縦線・ノート線を追加する。
/// `caret_col` はカーソル位置縦線を引く表示行内桁(引かない場合は None)
pub(crate) fn push_guides(
    items: &mut Vec<DrawItem>,
    p: &ScreenParams,
    y: f32,
    lh: f32,
    caret_col: Option<u32>,
) {
    let g = p.edit.guides;
    let pal = p.palette;
    let geo = p.geometry;
    let (x0, w) = cursor_line_span(geo);
    let (origin, left, cw) = (
        geo.text_x() as f32,
        p.viewport.left_col,
        geo.metrics.cell_width,
    );
    let mut vline = |col: u32, color: Color| {
        let x = col_x(origin, left, col, cw).round();
        if x >= x0 && x < x0 + w {
            items.push(DrawItem::FillRect {
                x,
                y,
                w: 1.0,
                h: lh,
                color,
            });
        }
    };
    for &n in g.vertical.as_slice() {
        vline(n, pal.vertical_line.fg);
    }
    if let Some(col) = caret_col {
        vline(col, pal.cursor_column.fg);
    }
    if g.note_lines {
        items.push(DrawItem::FillRect {
            x: x0,
            y: y + lh - 1.0,
            w,
            h: 1.0,
            color: pal.note_line.fg,
        });
    }
}
