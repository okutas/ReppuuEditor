//! シンタックスハイライトのコールバックと、色指定範囲の描画処理。色分けの計算は呼び出し側が担当する(`view` は知らない)。
//! 文字色と太字は `TextRun` のスパンに付与し、背景と下線は矩形塗り・線分の描画命令にする。

use std::ops::Range;

use reppuu_platform::{Cell, Color, ColorItem, DrawItem, TextSpan};

use crate::screen::{ScreenParams, UNDERLINE_OFFSET, UNDERLINE_WIDTH, col_x};

/// ハイライト要求: 本文の 1 行(または長い行のウィンドウ区間)
pub struct HighlightQuery<'a> {
    /// 論理行の番号
    pub line: usize,
    /// 行頭の本文の位置
    pub line_start: usize,
    /// `text` 先頭の本文オフセット(長い行のウィンドウ区間では行頭より後ろ)
    pub start: usize,
    pub text: &'a str,
    /// `text` が行の一部か(長い行のウィンドウ区間、または途中で切り詰めた行)
    pub partial: bool,
}

/// 色の範囲: `text` の中のバイトの範囲と、その色の項目。範囲は重ならず、先頭に近い順
pub type StyleSpan = (Range<usize>, ColorItem);

/// ハイライトのコールバック。要求に対し、着色範囲の配列を返す(無指定部分は含めない)
pub type HighlightFn<'a> = &'a dyn Fn(&HighlightQuery) -> Vec<StyleSpan>;

/// 範囲の背景を塗るか、下線を引くか
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decor {
    Background,
    Underline,
}

/// 色の範囲 `spans`(`cell.start + shift` と同じ座標のバイト範囲)を書記素インデックス範囲に変換する。
/// 書記素先頭バイトが属する範囲の色を採用するため、境界が書記素を分断しない。
/// 色・太字ともに本文と同じ範囲は含めない
pub(crate) fn style_spans(
    cells: &[Cell],
    spans: &[StyleSpan],
    shift: usize,
    text: ColorItem,
) -> Vec<TextSpan> {
    let mut out: Vec<TextSpan> = Vec::new();
    let mut at = 0;
    for (idx, cell) in cells.iter().enumerate() {
        let pos = cell.start + shift;
        while at < spans.len() && spans[at].0.end <= pos {
            at += 1;
        }
        // この書記素の色と太さ(色の範囲の外は、本文の色と太さ)
        let (color, bold) = match spans.get(at) {
            Some((range, item)) if range.start <= pos => (item.fg, item.bold),
            _ => (text.fg, text.bold),
        };
        if color == text.fg && !bold {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == idx && last.color == color && last.bold == bold => {
                last.end = idx + 1;
            }
            _ => out.push(TextSpan {
                first: idx,
                end: idx + 1,
                color,
                bold,
            }),
        }
    }
    out
}

/// 検索文字列・対括弧の強調用の太字・下線(項目に太字・下線があるときのみ蓄積。空なら描画命令は変わらない)
#[derive(Default)]
pub(crate) struct Emphasis {
    /// 太字にする、描く文字列の中のバイトの範囲
    bold: Vec<Range<usize>>,
    /// 下線を引く、(始まりの桁, 終わりの桁, 色)
    underline: Vec<(u32, u32, Color)>,
}

impl Emphasis {
    /// 色の項目 `item` の太字・下線をバイト範囲 `bytes`・桁範囲 `cols` に追加する
    pub(crate) fn add(&mut self, item: ColorItem, bytes: Range<usize>, cols: (u32, u32)) {
        if item.bold {
            self.bold.push(bytes);
        }
        if item.underline {
            self.underline.push((cols.0, cols.1, item.fg));
        }
    }

    /// 文字の範囲 `spans`(`cells` の番号)に、太字にする範囲を重ねる。`shift` は `cells` のバイトの位置に足す値
    pub(crate) fn apply_bold(
        &self,
        spans: Vec<TextSpan>,
        cells: &[Cell],
        shift: usize,
        text_fg: Color,
    ) -> Vec<TextSpan> {
        if self.bold.is_empty() {
            return spans;
        }
        let mut state = vec![(text_fg, false); cells.len()];
        for s in &spans {
            for st in &mut state[s.first..s.end.min(cells.len())] {
                *st = (s.color, s.bold);
            }
        }
        let mut out: Vec<TextSpan> = Vec::new();
        for (idx, cell) in cells.iter().enumerate() {
            let pos = cell.start + shift;
            let (color, mut bold) = state[idx];
            bold |= self.bold.iter().any(|r| r.contains(&pos));
            if color == text_fg && !bold {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.end == idx && last.color == color && last.bold == bold => {
                    last.end = idx + 1;
                }
                _ => out.push(TextSpan {
                    first: idx,
                    end: idx + 1,
                    color,
                    bold,
                }),
            }
        }
        out
    }

    /// 下線の描画命令を追加する(`y` は行上端。位置・太さはハイライト下線と同じ)
    pub(crate) fn push_underlines(&self, items: &mut Vec<DrawItem>, p: &ScreenParams, y: f32) {
        for &(ca, cb, color) in &self.underline {
            push_underline(items, p, y, ca, cb, color);
        }
    }
}

/// 桁 `ca`〜`cb` に、色 `color` の下線を引く(見えない範囲は引かない)
pub(crate) fn push_underline(
    items: &mut Vec<DrawItem>,
    p: &ScreenParams,
    y: f32,
    ca: u32,
    cb: u32,
    color: Color,
) {
    let geo = p.geometry;
    let cw = geo.metrics.cell_width;
    let (origin, left) = (geo.text_x() as f32, p.viewport.left_col);
    let stop = left + geo.visible_cols() + 1;
    if cb <= ca || cb <= left || ca >= stop {
        return;
    }
    // 文字の下線は、フォントの行の高さの下端(行の間隔は行の下に空く)
    let uy = y + geo.font.line_height - UNDERLINE_OFFSET;
    items.push(DrawItem::Line {
        x1: col_x(origin, left, ca.max(left), cw),
        y1: uy,
        x2: col_x(origin, left, cb.min(stop), cw),
        y2: uy,
        width: UNDERLINE_WIDTH,
        color,
    });
}

/// 背景または下線が必要な色指定範囲の描画命令を追加する。`y` は行上端、`col_of` はバイト位置→桁の変換関数
pub(crate) fn push_decor(
    items: &mut Vec<DrawItem>,
    p: &ScreenParams,
    spans: &[StyleSpan],
    what: Decor,
    y: f32,
    col_of: &dyn Fn(usize) -> u32,
) {
    let geo = p.geometry;
    let (cw, lh) = (geo.metrics.cell_width, geo.metrics.line_height);
    let (origin, left) = (geo.text_x() as f32, p.viewport.left_col);
    let stop = left + geo.visible_cols() + 1;
    for (range, item) in spans {
        let wanted = match what {
            Decor::Background => item.bg != p.palette.text.bg,
            Decor::Underline => item.underline,
        };
        if !wanted {
            continue;
        }
        let (ca, cb) = (col_of(range.start), col_of(range.end));
        if cb <= ca || cb <= left || ca >= stop {
            continue;
        }
        let (x1, x2) = (col_x(origin, left, ca, cw), col_x(origin, left, cb, cw));
        items.push(match what {
            Decor::Background => DrawItem::FillRect {
                x: x1,
                y,
                w: x2 - x1,
                h: lh,
                color: item.bg,
            },
            Decor::Underline => {
                // 文字の下線は、フォントの行の高さの下端(行の間隔は行の下に空く)
                let uy = y + geo.font.line_height - UNDERLINE_OFFSET;
                DrawItem::Line {
                    x1,
                    y1: uy,
                    x2,
                    y2: uy,
                    width: UNDERLINE_WIDTH,
                    color: item.fg,
                }
            }
        });
    }
}

/// `spans` を `window` 範囲に切り詰め、`window.start` を 0 とする相対座標へシフトする
pub(crate) fn clip_spans(spans: &[StyleSpan], window: Range<usize>) -> Vec<StyleSpan> {
    spans
        .iter()
        .filter_map(|(r, item)| {
            let (a, b) = (r.start.max(window.start), r.end.min(window.end));
            (a < b).then(|| ((a - window.start)..(b - window.start), *item))
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../test/view/unit/highlight/tests.rs"]
mod tests;
