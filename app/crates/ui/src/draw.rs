//! パネルの配置と描画命令の生成。
//! 入力欄内の文字は、本文と同じ `Columns` で桁を割り当てて `TextRun` で描画する。
//! 見出し・ボタン・チェック・ラジオの文字は、パネルの UI フォント(`UiText`)で描画する。
//! チェックボックス・ラジオボタンの記号などは線と塗りで描画する。

use reppuu_platform::{Caret, CaretShape, Cell, Color, DrawItem, GlyphKind, Rect, UiFont};

use crate::field::TextField;
use crate::grid::{GridItem, GridKind, Slot, plan_grid};
use crate::input::Env;
use crate::panel::{Kind, Panel, field_inner};
use crate::theme::Dims;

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

/// 太さ `t` の枠線(内側に向かって)
fn outline(items: &mut Vec<DrawItem>, r: Rect, t: i32, color: Color) {
    fill(items, Rect::new(r.x, r.y, r.w, t), color);
    fill(items, Rect::new(r.x, r.bottom() - t, r.w, t), color);
    fill(items, Rect::new(r.x, r.y + t, t, r.h - 2 * t), color);
    fill(
        items,
        Rect::new(r.right() - t, r.y + t, t, r.h - 2 * t),
        color,
    );
}

fn inset(r: Rect, t: i32) -> Rect {
    Rect::new(r.x + t, r.y + t, (r.w - 2 * t).max(0), (r.h - 2 * t).max(0))
}

/// コントロールのラベル(パネルの UI フォント。枠の縦中央に配置)
fn label_text(items: &mut Vec<DrawItem>, slot: &Slot, s: &str, color: Color) {
    if !s.is_empty() {
        items.push(DrawItem::UiText {
            font: UiFont::Panel,
            x: slot.label_x as f32,
            y: slot.label_y as f32,
            h: slot.label_h as f32,
            text: s.to_string(),
            color,
        });
    }
}

/// 入力欄の色と状態
pub(crate) struct FieldLook {
    pub border: Color,
    pub background: Color,
    pub text: Color,
    /// フォーカスを受け持つ入力欄か(選択・変換中の下線・キャレットを描画する)
    pub active: bool,
    pub caret_visible: bool,
}

/// 入力欄 1 つ(枠・背景・選択・文字・変換中の下線・キャレット)を描く。`boxr` は枠、`inner` は文字を置く範囲
pub(crate) fn field_box(
    items: &mut Vec<DrawItem>,
    env: &Env,
    f: &TextField,
    boxr: Rect,
    inner: Rect,
    look: &FieldLook,
) {
    let d = Dims::new(env);
    let pal = env.palette;
    fill(items, boxr, look.border);
    fill(items, inset(boxr, d.line), look.background);
    let scroll = f.scroll_for(env, inner.w);
    let v = f.view();
    let x0 = inner.x - scroll;
    items.push(DrawItem::PushClip(inner));
    if look.active
        && let Some((a, e)) = v.selection
    {
        let ca = i32::try_from(env.columns.col_at_byte(&v.display, a)).unwrap_or(i32::MAX);
        let ce = i32::try_from(env.columns.col_at_byte(&v.display, e)).unwrap_or(i32::MAX);
        // 内側の範囲に収める
        let (l, r) = (
            (x0 + ca * d.cw).max(inner.x),
            (x0 + ce * d.cw).min(inner.right()),
        );
        fill(items, Rect::new(l, inner.y, r - l, d.lh), pal.selection.bg);
    }
    field_text(
        items, env, &v.display, &v.symbols, x0, scroll, inner, look.text, &d,
    );
    if look.active
        && let Some((a, e)) = v.underline
    {
        let ca = i32::try_from(env.columns.col_at_byte(&v.display, a)).unwrap_or(i32::MAX);
        let ce = i32::try_from(env.columns.col_at_byte(&v.display, e)).unwrap_or(i32::MAX);
        let y = (inner.y + d.lh) as f32 - d.line as f32 * 1.5;
        let (l, r) = (
            (x0 + ca * d.cw).max(inner.x),
            (x0 + ce * d.cw).min(inner.right()),
        );
        if r > l {
            items.push(DrawItem::Line {
                x1: l as f32,
                y1: y,
                x2: r as f32,
                y2: y,
                width: d.line as f32,
                color: look.text,
            });
        }
    }
    if look.active && look.caret_visible {
        let caret_col =
            i32::try_from(env.columns.col_at_byte(&v.display, v.caret)).unwrap_or(i32::MAX);
        let cx = caret_col * d.cw;
        items.push(DrawItem::Caret(Caret {
            x: (x0 + cx) as f32,
            y: inner.y as f32,
            w: d.caret_w as f32,
            h: d.lh as f32,
            shape: CaretShape::Bar,
            color: pal.caret.fg,
        }));
    }
    items.push(DrawItem::PopClip);
}

/// 表のセルの入力欄を描く。`boxr` はセルの上に重ねる枠、`inner` は文字を置く範囲(セルの文字と同じ左端・高さ)。
/// 枠は今のセルの枠の色
pub fn draw_cell_field(
    items: &mut Vec<DrawItem>,
    env: &Env,
    f: &TextField,
    boxr: Rect,
    inner: Rect,
    caret_visible: bool,
) {
    let pal = env.palette;
    let look = FieldLook {
        border: pal.table_cursor.fg,
        background: pal.field.bg,
        text: pal.text.fg,
        active: true,
        caret_visible,
    };
    field_box(items, env, f, boxr, inner, &look);
}

/// 入力欄内の文字。内側(`inner`)に全体が収まる書記素だけを描画する(端にかかる書記素は描かない)。
/// `x0` は桁 0 の左端、`scroll` は横スクロール量。本文と同じ見た目にする
/// (往復変換しない SJIS コードを表す文字は本来の文字、退避した文字は灰色の「?」)。
/// `symbols` の位置(`display` のバイト位置)の改行・タブは、文字でなく本文と同じ記号で描画する
#[allow(clippy::too_many_arguments)]
fn field_text(
    items: &mut Vec<DrawItem>,
    env: &Env,
    display: &str,
    symbols: &[(usize, GlyphKind)],
    x0: i32,
    scroll: i32,
    inner: Rect,
    color: Color,
    d: &Dims,
) {
    /// 通常の文字が続く区間の描画命令を出力する
    fn flush(
        items: &mut Vec<DrawItem>,
        x: i32,
        y: i32,
        text: &mut String,
        cells: &mut Vec<Cell>,
        color: Color,
    ) {
        if !cells.is_empty() {
            items.push(DrawItem::TextRun {
                x: x as f32,
                y: y as f32,
                text: std::mem::take(text),
                cells: std::mem::take(cells),
                color,
                spans: Vec::new(),
            });
        }
    }
    let (mut run_text, mut run_cells) = (String::new(), Vec::new());
    let mut run_col0 = 0u32;
    for c in env.columns.layout(display, u32::MAX) {
        let col = i32::try_from(c.col).unwrap_or(i32::MAX);
        let end_col = i32::try_from(c.col + c.cols).unwrap_or(i32::MAX);
        let (left, right) = (col * d.cw, end_col * d.cw);
        let run_x = x0 + i32::try_from(run_col0).unwrap_or(i32::MAX) * d.cw;
        if left < scroll || right > scroll + inner.w {
            flush(items, run_x, inner.y, &mut run_text, &mut run_cells, color);
            continue;
        }
        if let Some(&(_, kind)) = symbols.iter().find(|(at, _)| *at == c.start) {
            flush(items, run_x, inner.y, &mut run_text, &mut run_cells, color);
            items.push(DrawItem::Glyph {
                kind,
                x: (x0 + left) as f32,
                y: inner.y as f32,
                cols: 1,
                color: if kind == GlyphKind::Tab {
                    env.palette.tab.fg
                } else {
                    env.palette.eol.fg
                },
            });
            continue;
        }
        let g = &display[c.start..c.end];
        let Some(first) = g.chars().next() else {
            continue;
        };
        if reppuu_encoding::is_escaped(first) {
            flush(items, run_x, inner.y, &mut run_text, &mut run_cells, color);
            items.push(DrawItem::TextRun {
                x: (x0 + left) as f32,
                y: inner.y as f32,
                text: "?".to_string(),
                cells: vec![Cell {
                    start: 0,
                    end: 1,
                    col: 0,
                    cols: 1,
                    is_tab: false,
                }],
                color: env.palette.text_disabled.fg,
                spans: Vec::new(),
            });
            continue;
        }
        if run_cells.is_empty() {
            run_col0 = c.col;
        }
        let start = run_text.len();
        let base = reppuu_encoding::base_char(first);
        if base != first {
            run_text.push(base);
            run_text.push_str(&g[first.len_utf8()..]);
        } else {
            run_text.push_str(g);
        }
        run_cells.push(Cell {
            start,
            end: run_text.len(),
            col: c.col - run_col0,
            cols: c.cols,
            is_tab: c.is_tab,
        });
    }
    flush(
        items,
        x0 + i32::try_from(run_col0).unwrap_or(i32::MAX) * d.cw,
        inner.y,
        &mut run_text,
        &mut run_cells,
        color,
    );
}

/// 太さ `width` の斜めの線を、物理ピクセルの行ごとの `FillRect` で塗る(`Line` は縦横しか描けないため)
fn fill_diagonal(
    items: &mut Vec<DrawItem>,
    p0: (f32, f32),
    p1: (f32, f32),
    width: f32,
    color: Color,
) {
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    if dy.abs() < f32::EPSILON {
        return;
    }
    let len = (dx * dx + dy * dy).sqrt();
    // 行ごとの横方向の太さ
    let hw = (width * len / (2.0 * dy.abs())).max(0.5);
    let (top, bottom) = (p0.1.min(p1.1).floor() as i32, p0.1.max(p1.1).ceil() as i32);
    for row in top..bottom {
        let yc = row as f32 + 0.5;
        let t = (yc - p0.1) / dy;
        if !(0.0..=1.0).contains(&t) {
            continue;
        }
        let xc = p0.0 + t * dx;
        let (x0, x1) = ((xc - hw).round() as i32, (xc + hw).round() as i32);
        fill(items, Rect::new(x0, row, (x1 - x0).max(1), 1), color);
    }
}

/// 中心 (cx, cy)・半径 r の円を、物理ピクセルの行ごとの `FillRect` で塗る
fn fill_circle(items: &mut Vec<DrawItem>, cx: f32, cy: f32, r: f32, color: Color) {
    let (top, bottom) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
    for row in top..bottom {
        let dy = row as f32 + 0.5 - cy;
        if dy.abs() > r {
            continue;
        }
        let hw = (r * r - dy * dy).sqrt();
        let (x0, x1) = ((cx - hw).round() as i32, (cx + hw).round() as i32);
        if x1 > x0 {
            fill(items, Rect::new(x0, row, x1 - x0, 1), color);
        }
    }
}

impl Panel {
    /// パネル領域を (x, y) から幅 `width` で再レイアウトする。高さ(物理ピクセル)を返す。
    /// 位置・幅・フォント・表示スケールが変わったときに呼ぶ
    pub fn layout(&mut self, x: i32, y: i32, width: i32, env: &Env) -> i32 {
        let d = Dims::new(env);
        let items: Vec<GridItem> = self
            .controls
            .iter()
            .map(|c| GridItem {
                id: c.id,
                kind: match c.kind {
                    Kind::Field(_) => GridKind::Field,
                    Kind::Check(_) => GridKind::Check,
                    Kind::Radio(_) => GridKind::Radio,
                    Kind::Button { .. } => GridKind::Button,
                    Kind::Label => GridKind::Label,
                },
                labels: &c.labels,
            })
            .collect();
        let plan = plan_grid(&self.layout, &items, x, y, width, env);
        for (c, slots) in self.controls.iter_mut().zip(plan.slots) {
            if let (Kind::Field(f), Some(s)) = (&mut c.kind, slots.first()) {
                f.sync_scroll(env, field_inner(s.boxr, &d).w);
            }
            c.slots = slots;
        }
        self.rules = plan.rules;
        self.band = Rect::new(x, y, width, plan.height);
        plan.height
    }

    /// コントロールの `slot` 番目(ラジオは選択肢番号、ほかは 0)の当たり判定矩形(`layout` で決定)
    pub fn control_rect(&self, id: crate::input::ControlId, slot: usize) -> Option<Rect> {
        let c = self.controls.iter().find(|c| c.id == id)?;
        c.slots.get(slot).map(|s| s.hit)
    }

    /// 入力欄の枠の矩形(`layout` で決定。ラベルは含まない)
    pub fn field_rect(&self, id: crate::input::ControlId) -> Option<Rect> {
        let c = self
            .controls
            .iter()
            .find(|c| c.id == id && matches!(c.kind, Kind::Field(_)))?;
        c.slots.first().map(|s| s.boxr)
    }

    /// パネル領域の矩形(`layout` で決定)
    pub fn band(&self) -> Rect {
        self.band
    }

    /// パネル領域の高さ(物理ピクセル。`layout` で決定)
    pub fn height(&self) -> i32 {
        self.band.h
    }

    /// 描画命令を `items` に追加する。パネル領域内のみに描画する。`caret_visible` はキャレット点滅の表示状態
    pub fn draw(&self, items: &mut Vec<DrawItem>, env: &Env, caret_visible: bool) {
        let d = Dims::new(env);
        let pal = env.palette;
        let band = self.band;
        items.push(DrawItem::PushClip(band));
        fill(items, band, pal.panel.bg);
        fill(
            items,
            Rect::new(band.x, band.bottom() - d.line, band.w, d.line),
            pal.panel_border.fg,
        );
        for r in &self.rules {
            fill(items, *r, pal.panel_border.fg);
        }
        for (i, c) in self.controls.iter().enumerate() {
            let focused = self.focus == Some(i);
            let text_color = if c.enabled {
                pal.text.fg
            } else {
                pal.text_disabled.fg
            };
            let border = if c.enabled {
                pal.control_border.fg
            } else {
                pal.control_border_disabled.fg
            };
            let mark = if c.enabled {
                pal.check_mark.fg
            } else {
                pal.check_mark_disabled.fg
            };
            for (s, slot) in c.slots.iter().enumerate() {
                let label = &c.labels[s];
                match &c.kind {
                    Kind::Label => label_text(items, slot, label, text_color),
                    Kind::Field(f) => {
                        label_text(items, slot, label, text_color);
                        let (b, bg) = if !c.enabled {
                            (border, pal.field_disabled.bg)
                        } else if focused {
                            (pal.focus_border.fg, pal.field.bg)
                        } else {
                            (border, pal.field.bg)
                        };
                        let inner = field_inner(slot.boxr, &d);
                        let look = FieldLook {
                            border: b,
                            background: bg,
                            text: text_color,
                            active: focused && c.enabled,
                            caret_visible,
                        };
                        field_box(items, env, f, slot.boxr, inner, &look);
                    }
                    Kind::Check(checked) => {
                        let b = slot.boxr;
                        fill(items, b, border);
                        fill(
                            items,
                            inset(b, d.line),
                            if c.enabled {
                                pal.field.bg
                            } else {
                                pal.field_disabled.bg
                            },
                        );
                        if *checked {
                            // レ点
                            let sz = b.w as f32;
                            let p = |fx: f32, fy: f32| (b.x as f32 + fx * sz, b.y as f32 + fy * sz);
                            let (a, m, e) = (p(0.22, 0.52), p(0.43, 0.74), p(0.80, 0.26));
                            let width = (sz / 7.0).max(d.line as f32);
                            for (from, to) in [(a, m), (m, e)] {
                                fill_diagonal(items, from, to, width, mark);
                            }
                        }
                        label_text(items, slot, label, text_color);
                        if focused {
                            outline(items, slot.hit, d.line, pal.focus_border.fg);
                        }
                    }
                    Kind::Radio(sel) => {
                        let b = slot.boxr;
                        let r = b.w as f32 / 2.0;
                        let (cx, cy) = (b.x as f32 + r, b.y as f32 + r);
                        // 外の丸 → 内の丸 → 点の順
                        fill_circle(items, cx, cy, r, border);
                        let inner_bg = if c.enabled {
                            pal.field.bg
                        } else {
                            pal.field_disabled.bg
                        };
                        fill_circle(items, cx, cy, r - d.line as f32, inner_bg);
                        if *sel == s {
                            fill_circle(items, cx, cy, r * 0.5, mark);
                        }
                        label_text(items, slot, label, text_color);
                        if focused && *sel == s {
                            outline(items, slot.hit, d.line, pal.focus_border.fg);
                        }
                    }
                    Kind::Button { default } => {
                        let t = if *default { 2 * d.line } else { d.line };
                        let b = if focused && c.enabled {
                            pal.focus_border.fg
                        } else {
                            border
                        };
                        fill(items, slot.boxr, b);
                        fill(
                            items,
                            inset(slot.boxr, t),
                            if c.enabled {
                                pal.button.bg
                            } else {
                                pal.field_disabled.bg
                            },
                        );
                        label_text(items, slot, label, text_color);
                    }
                }
            }
        }
        items.push(DrawItem::PopClip);
    }
}
