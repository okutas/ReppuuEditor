//! 単語補完の候補ウィンドウの配置・描画命令・当たり判定。本文の上に重ねる縦 1 列の一覧(OS 非依存の純粋な UI コンポーネント)。
//!
//! ウィンドウはキャレット行のすぐ下(入らなければ上)に表示する。高さは候補数(`ROWS_MAX` まで)、幅は最長の候補に合わせる。
//! 候補がウィンドウの行数を超える場合は、右端に縦スクロールバーを描画する。

use reppuu_platform::{Color, DrawItem, Rect};

use crate::input::Env;
use crate::theme::Dims;

/// ウィンドウに並べる行数の上限
pub const ROWS_MAX: usize = 10;

/// ウィンドウの配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletionGeom {
    /// 枠を含むウィンドウ全体
    pub rect: Rect,
    /// 並べる行の数(候補がこれより多ければ、スクロールバーを出す)
    pub rows: usize,
    /// 1 行の高さ
    pub row_h: i32,
    /// 枠の太さ
    pub border: i32,
    /// スクロールバーの幅(出さないときは 0)
    pub bar_w: i32,
}

/// ウィンドウ内で点が当たった箇所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionHit {
    /// ウィンドウの外
    Outside,
    /// 候補の行(候補の通し番号)
    Row(usize),
    /// ウィンドウ内の候補行以外の箇所(枠・スクロールバー・余白)
    Inside,
}

/// ウィンドウの配置を算出する。`anchor` はキャレットのある行の矩形、`bounds` は表示可能領域(本文領域)
pub fn completion_geom(env: &Env, words: &[String], anchor: Rect, bounds: Rect) -> CompletionGeom {
    let d = Dims::new(env);
    let border = d.line;
    let rows = words.len().clamp(1, ROWS_MAX);
    let bar_w = if words.len() > ROWS_MAX { d.cw } else { 0 };
    let widest = i32::try_from(
        words
            .iter()
            .map(|w| env.columns.plain().total_cols(w))
            .max()
            .unwrap_or(1),
    )
    .unwrap_or(i32::MAX);
    // 文字の左右に半角 1 桁ぶんずつの余白
    let want_w = (widest + 2) * d.cw + bar_w + 2 * border;
    let w = want_w.min(bounds.w).max(d.cw * 4);
    let h = rows as i32 * d.lh + 2 * border;
    // 右にはみ出すときは、左へ寄せる
    let x = anchor.x.min(bounds.right() - w).max(bounds.x);
    // キャレットの行のすぐ下。下に入らなければ上
    let below = anchor.bottom();
    let y = if below + h <= bounds.bottom() || anchor.y - h < bounds.y {
        below
    } else {
        anchor.y - h
    };
    CompletionGeom {
        rect: Rect::new(x, y, w, h),
        rows,
        row_h: d.lh,
        border,
        bar_w,
    }
}

/// ウィンドウ内容の領域(枠の内側)
fn inner(g: &CompletionGeom) -> Rect {
    let r = g.rect;
    Rect::new(
        r.x + g.border,
        r.y + g.border,
        r.w - 2 * g.border,
        r.h - 2 * g.border,
    )
}

/// 点 (x, y) の当たり判定。`top` は先頭に表示中の候補番号、`count` は候補総数
pub fn completion_hit(
    g: &CompletionGeom,
    top: usize,
    count: usize,
    x: i32,
    y: i32,
) -> CompletionHit {
    if !g.rect.contains_point(x, y) {
        return CompletionHit::Outside;
    }
    let inn = inner(g);
    let text_right = inn.right() - g.bar_w;
    if x >= inn.x && x < text_right && y >= inn.y && g.row_h > 0 {
        let row = ((y - inn.y) / g.row_h) as usize;
        let index = top + row;
        if row < g.rows && index < count {
            return CompletionHit::Row(index);
        }
    }
    CompletionHit::Inside
}

fn fill(items: &mut Vec<DrawItem>, r: Rect, color: Color) {
    if r.w > 0 && r.h > 0 {
        items.push(DrawItem::FillRect {
            x: r.x as f32,
            y: r.y as f32,
            w: r.w as f32,
            h: r.h as f32,
            color,
        });
    }
}

/// ウィンドウを描画する。`top` は先頭に表示する候補番号、`selected` は選択中の候補番号
pub fn draw_completion(
    items: &mut Vec<DrawItem>,
    env: &Env,
    words: &[String],
    g: &CompletionGeom,
    top: usize,
    selected: usize,
) {
    let pal = env.palette;
    let d = Dims::new(env);
    // 枠と背景
    fill(items, g.rect, pal.completion_border.fg);
    let inn = inner(g);
    fill(items, inn, pal.completion.bg);
    items.push(DrawItem::PushClip(inn));
    let text_w = inn.w - g.bar_w;
    for (index, word) in words.iter().enumerate().skip(top).take(g.rows) {
        let y = inn.y + (index - top) as i32 * g.row_h;
        let color = if index == selected {
            fill(
                items,
                Rect::new(inn.x, y, text_w, g.row_h),
                pal.selection.bg,
            );
            pal.selection.fg
        } else {
            pal.completion.fg
        };
        let cells = env.columns.layout(word, u32::MAX);
        if !cells.is_empty() {
            items.push(DrawItem::TextRun {
                x: (inn.x + d.cw) as f32,
                y: y as f32,
                text: word.clone(),
                cells,
                color,
                spans: Vec::new(),
            });
        }
    }
    // スクロールバー
    if g.bar_w > 0 && words.len() > g.rows {
        let track = Rect::new(inn.right() - g.bar_w, inn.y, g.bar_w, inn.h);
        fill(items, track, pal.scroll_bar.bg);
        let total = words.len() as i64;
        let thumb_h = ((i64::from(inn.h) * g.rows as i64) / total).max(i64::from(d.lh) / 2) as i32;
        let span = i64::from((inn.h - thumb_h).max(0));
        let max_top = (words.len() - g.rows).max(1);
        let thumb_y = inn.y + (span * top.min(max_top) as i64 / max_top as i64) as i32;
        let inset = (d.line * 2).min(g.bar_w / 3);
        fill(
            items,
            Rect::new(track.x + inset, thumb_y, track.w - 2 * inset, thumb_h),
            pal.scroll_bar.fg,
        );
    }
    items.push(DrawItem::PopClip);
}

#[cfg(test)]
#[path = "../../../test/ui/unit/completion/tests.rs"]
mod tests;
