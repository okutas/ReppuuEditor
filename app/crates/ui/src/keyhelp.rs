//! キーワードヘルプ説明ウィンドウの配置・折り返し・スクロール・描画命令・当たり判定。
//! 本文の上に重ねるポップアップ(OS 非依存の純粋な UI コンポーネント)。
//! 対象語のすぐ下(入らなければ上)、または入力補完ウィンドウの右(入らなければ左)に表示する。
//! 幅は内容に応じて本文幅の 2/3 までとし、テキストは枠幅で折り返す。高さは `ROWS_MAX` 行までで、
//! 超える場合は縦スクロールバーを表示する。配色は入力補完ウィンドウと同じ。

use reppuu_platform::{Color, DrawItem, Rect, UiFont};

use crate::input::Env;
use crate::theme::Dims;

/// 表示行数の上限(超過時はスクロールバーを表示)
pub const ROWS_MAX: usize = 15;

/// 枠幅の上限(本文幅に対する比率: 2/3)
const WIDTH_NUM: i32 = 2;
const WIDTH_DEN: i32 = 3;

/// 入力補完ウィンドウの脇に配置するときの隙間(線の太さの倍数)
const BESIDE_GAP_LINES: i32 = 2;

/// 行の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpLineKind {
    /// 訳語の行
    Plain,
    /// 当たった語の行(太字)
    Word,
    /// 辞書の名前の行
    DictName,
}

/// 枠に出す 1 行(折り返す前)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpLine {
    pub kind: HelpLineKind,
    pub text: String,
}

/// 折り返したあとの 1 行
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpRow {
    pub kind: HelpLineKind,
    pub text: String,
}

/// ヘルプウィンドウのフォント計測関数
pub struct HelpMeasure<'a> {
    /// 1 行の文字列幅(物理ピクセル)。第 2 引数が true なら太字の幅
    pub width: &'a dyn Fn(&str, bool) -> i32,
    /// フォントの高さ
    pub height: i32,
}

/// 枠を置く場所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpPlace {
    /// 対象語の矩形のすぐ下。入らなければ上
    Below(Rect),
    /// 入力補完ウィンドウの矩形の右。入らなければ左
    Beside(Rect),
}

/// 枠の配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HelpGeom {
    /// 枠を含む全体
    pub rect: Rect,
    /// 表示行数(折り返し後の行数がこれを超える場合はスクロールバーを表示)
    pub rows: usize,
    /// 1 行の高さ
    pub row_h: i32,
    /// 枠の太さ
    pub border: i32,
    /// 文字の左右の余白
    pub pad: i32,
    /// スクロールバーの幅(出さないときは 0)
    pub bar_w: i32,
}

/// 配置と折り返し後の行一覧
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpLayout {
    pub geom: HelpGeom,
    pub rows: Vec<HelpRow>,
}

fn is_bold(kind: HelpLineKind) -> bool {
    kind == HelpLineKind::Word
}

/// 1 行 `text` を、幅 `max_w` に収まるように折り返す。空白の後ろで切れるときはそこで、無ければ文字の途中で切る。
/// 1 文字が `max_w` より広くても、1 行に 1 文字は置く。空の行は空の 1 行
pub fn wrap_text(
    text: &str,
    max_w: i32,
    bold: bool,
    width: &dyn Fn(&str, bool) -> i32,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut line_w = 0;
    // 今の行の中で、最後の空白の後ろの位置(バイト)
    let mut after_space: Option<usize> = None;
    let mut buf = [0u8; 4];
    for c in text.chars() {
        let cw = width(c.encode_utf8(&mut buf), bold);
        if line_w + cw > max_w && !line.is_empty() {
            match after_space.filter(|&at| at < line.len()) {
                Some(at) => {
                    let rest = line.split_off(at);
                    out.push(std::mem::take(&mut line).trim_end().to_string());
                    line = rest;
                }
                None => out.push(std::mem::take(&mut line)),
            }
            line_w = width(&line, bold);
            after_space = None;
        }
        line.push(c);
        line_w += cw;
        if c == ' ' {
            after_space = Some(line.len());
        }
    }
    out.push(line);
    out
}

/// 配置を算出する。`place` は表示位置、`bounds` は表示可能領域(本文領域)。
/// 折り返し後の行数が `ROWS_MAX` を超える場合は、スクロールバー幅を引いた幅で再折り返しする
pub fn help_layout(
    env: &Env,
    m: &HelpMeasure,
    lines: &[HelpLine],
    place: HelpPlace,
    bounds: Rect,
) -> HelpLayout {
    let d = Dims::new(env);
    let border = d.line;
    let pad = d.cw;
    let row_h = m.height + 2 * d.line;
    let max_w = (bounds.w * WIDTH_NUM / WIDTH_DEN).max(d.cw * 8);
    let natural = lines
        .iter()
        .map(|l| (m.width)(&l.text, is_bold(l.kind)))
        .max()
        .unwrap_or(0);
    let wrap_all = |text_w: i32| -> Vec<HelpRow> {
        lines
            .iter()
            .flat_map(|l| {
                wrap_text(&l.text, text_w, is_bold(l.kind), m.width)
                    .into_iter()
                    .map(|text| HelpRow { kind: l.kind, text })
            })
            .collect()
    };
    let chrome = 2 * border + 2 * pad;
    let mut bar_w = 0;
    let mut text_w = natural.min(max_w - chrome).max(d.cw);
    let mut rows = wrap_all(text_w);
    if rows.len() > ROWS_MAX {
        bar_w = d.cw;
        text_w = natural.min(max_w - chrome - bar_w).max(d.cw);
        rows = wrap_all(text_w);
    }
    let shown = rows.len().clamp(1, ROWS_MAX);
    // 折り返したあとの最も長い行に幅を合わせる
    let used = rows
        .iter()
        .map(|r| (m.width)(&r.text, is_bold(r.kind)))
        .max()
        .unwrap_or(0)
        .min(text_w);
    let w = (used + chrome + bar_w).min(bounds.w).max(d.cw * 4);
    let h = shown as i32 * row_h + 2 * border;
    let rect = place_rect(place, w, h, d.line * BESIDE_GAP_LINES, bounds);
    HelpLayout {
        geom: HelpGeom {
            rect,
            rows: shown,
            row_h,
            border,
            pad,
            bar_w,
        },
        rows,
    }
}

/// サイズ (w, h) の枠の矩形を算出する。`gap` は補完ウィンドウ脇に置くときの隙間
fn place_rect(place: HelpPlace, w: i32, h: i32, gap: i32, bounds: Rect) -> Rect {
    match place {
        HelpPlace::Below(anchor) => {
            // 右にはみ出すときは、左へ寄せる
            let x = anchor.x.min(bounds.right() - w).max(bounds.x);
            let below = anchor.bottom();
            let y = if below + h <= bounds.bottom() || anchor.y - h < bounds.y {
                below
            } else {
                anchor.y - h
            };
            Rect::new(x, y, w, h)
        }
        HelpPlace::Beside(popup) => {
            let right = popup.right() + gap;
            let x = if right + w <= bounds.right() {
                right
            } else {
                (popup.x - gap - w).max(bounds.x)
            };
            let y = popup.y.min(bounds.bottom() - h).max(bounds.y);
            Rect::new(x, y, w, h)
        }
    }
}

/// 枠の中身の範囲(枠の内側)
fn inner(g: &HelpGeom) -> Rect {
    let r = g.rect;
    Rect::new(
        r.x + g.border,
        r.y + g.border,
        r.w - 2 * g.border,
        r.h - 2 * g.border,
    )
}

/// 点 (x, y) が枠の中か
pub fn help_contains(g: &HelpGeom, x: i32, y: i32) -> bool {
    g.rect.contains_point(x, y)
}

/// 先頭スクロール行番号の上限(折り返し後の総行数 `total` から算出)
pub fn help_max_top(g: &HelpGeom, total: usize) -> usize {
    total.saturating_sub(g.rows)
}

/// ホイール回転(上方向が負の行数 `delta`)適用後の先頭行番号
pub fn help_scrolled(g: &HelpGeom, total: usize, top: usize, delta: i64) -> usize {
    let max = help_max_top(g, total);
    (top as i64 + delta).clamp(0, max as i64) as usize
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

/// 枠を描画する。`top` は先頭に表示する折り返し後の行番号
pub fn draw_help(items: &mut Vec<DrawItem>, env: &Env, layout: &HelpLayout, top: usize) {
    let pal = env.palette;
    let d = Dims::new(env);
    let g = &layout.geom;
    fill(items, g.rect, pal.completion_border.fg);
    let inn = inner(g);
    fill(items, inn, pal.completion.bg);
    items.push(DrawItem::PushClip(inn));
    let total = layout.rows.len();
    let top = top.min(help_max_top(g, total));
    for (index, row) in layout.rows.iter().enumerate().skip(top).take(g.rows) {
        let y = inn.y + (index - top) as i32 * g.row_h;
        let (font, color) = match row.kind {
            HelpLineKind::Plain => (UiFont::Help, pal.completion.fg),
            HelpLineKind::Word => (UiFont::HelpBold, pal.completion.fg),
            HelpLineKind::DictName => (UiFont::Help, pal.completion_border.fg),
        };
        if !row.text.is_empty() {
            items.push(DrawItem::UiText {
                font,
                x: (inn.x + g.pad) as f32,
                y: y as f32,
                h: g.row_h as f32,
                text: row.text.clone(),
                color,
            });
        }
    }
    // スクロールバー
    if g.bar_w > 0 && total > g.rows {
        let track = Rect::new(inn.right() - g.bar_w, inn.y, g.bar_w, inn.h);
        fill(items, track, pal.scroll_bar.bg);
        let thumb_h =
            ((i64::from(inn.h) * g.rows as i64) / total as i64).max(i64::from(d.lh) / 2) as i32;
        let span = i64::from((inn.h - thumb_h).max(0));
        let max_top = help_max_top(g, total).max(1);
        let thumb_y = inn.y + (span * top as i64 / max_top as i64) as i32;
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
#[path = "../../../test/ui/unit/keyhelp/tests.rs"]
mod tests;
