//! 1 行分のテキストを DirectWrite でレイアウトし、グリフを `GlyphSink` へ描画する。
//! レイアウトと描画を分離しているのは、行の高さの外へはみ出す量(オーバーハング)を
//! 描画前に把握し、隣接する帯にも描画するため。

use std::cell::RefCell;
use std::ffi::c_void;

use reppuu_platform::{Cell, TextSpan};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    IDWriteFactory, IDWriteTextLayout, IDWriteTextRenderer,
};
use windows::core::{BOOL, IUnknown, PCWSTR};

use crate::font::{FontSet, win_err};
use crate::glyph::{self, DrawContext, EffectStyle, GlyphSink};
use crate::wide::to_wide;

/// 描画エフェクトのキャッシュ上限(色数はテーマのテーブル数に収まるため通常は超えない)
const EFFECT_CACHE_MAX: usize = 256;

/// TextLayout の最大の幅・高さ(折り返さないので十分に大きければよい)
pub const LAYOUT_MAX_SIZE: f32 = 100_000.0;

/// レイアウトを済ませた1行
pub struct PreparedLine {
    layout: IDWriteTextLayout,
    /// utf16 の各位置 → Cell 番号
    cell_map: Vec<u32>,
    /// 範囲に付けた描画エフェクトとそのスタイル
    effects: Vec<(IUnknown, EffectStyle)>,
    /// 行の高さ(上端 y から y + 行の高さ)の上にはみ出す量(ピクセル、0以上)
    pub above: f32,
    /// 行の高さの下にはみ出す量(ピクセル、0以上)
    pub below: f32,
}

/// 1回の描画に必要な位置とメトリクス
pub struct LinePlace {
    /// 桁0 の左端
    pub x: f32,
    /// 行の上端
    pub y: f32,
    /// 行の上端からベースラインまで
    pub baseline: f32,
    pub cell_width: f32,
}

/// DirectWrite がレイアウト幅に関係なく強制改行する文字か(VT・FF・NEL・LS・PS。CR・LF も改行扱いだが
/// 行文字列には含まれない)。1 行レイアウトが複数行に分裂するのを防ぐため、描画時は空白に置換する
fn is_forced_break(ch: char) -> bool {
    matches!(
        ch,
        '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// `text` を UTF-16 に変換し、UTF-16 位置 → Cell 番号の対応表と、Cell 番号 → UTF-16 位置の対応表(`cells.len() + 1` 個)を作成する。
/// タブは空白に置換する(位置は Cell の桁で決まるためタブストップ設定は不要)。
/// DirectWrite が強制改行する文字(`is_forced_break`)も空白に置換する(いずれも UTF-16 で 1 単位のため位置は変わらない)
fn to_utf16(text: &str, cells: &[Cell]) -> (Vec<u16>, Vec<u32>, Vec<u32>) {
    let mut utf16 = Vec::with_capacity(text.len());
    let mut cell_map = Vec::with_capacity(text.len());
    let mut cell_pos = Vec::with_capacity(cells.len() + 1);
    for (index, cell) in cells.iter().enumerate() {
        cell_pos.push(utf16.len() as u32);
        for ch in text[cell.start..cell.end].chars() {
            let ch = if ch == '\t' || is_forced_break(ch) {
                ' '
            } else {
                ch
            };
            let mut buf = [0u16; 2];
            for &unit in ch.encode_utf16(&mut buf).iter() {
                utf16.push(unit);
                cell_map.push(index as u32);
            }
        }
    }
    cell_pos.push(utf16.len() as u32);
    (utf16, cell_map, cell_pos)
}

/// 絵文字として描画するセレクタ(異体字セレクタ 16)。書記素に含まれる場合、本文フォントがグリフを持っていても絵文字フォントで描画する
const VS_EMOJI: char = '\u{FE0F}';
/// モノクロ文字として描画するセレクタ(異体字セレクタ 15)。書記素に含まれる場合、カラーレイヤーを使わずに描画する
const VS_TEXT: char = '\u{FE0E}';
/// 絵文字フォント名
const EMOJI_FONT_FAMILY: &str = "Segoe UI Emoji";

pub struct LineDrawer {
    factory: IDWriteFactory,
    text_renderer: IDWriteTextRenderer,
    /// 絵文字フォントがこの PC に存在するか(無ければ U+FE0F の書記素も従来どおり描画)
    emoji_font: bool,
    /// 生成済み描画エフェクトのキャッシュ(同一スタイルには同じエフェクトを使い回す)
    effect_cache: RefCell<Vec<(EffectStyle, IUnknown)>>,
}

/// システムのフォントに、ファミリー `name` があるか
fn has_family(factory: &IDWriteFactory, name: &str) -> bool {
    let mut collection = None;
    // SAFETY: factory は有効なファクトリー。collection は呼び出しの間だけ有効な書き込み先
    if unsafe { factory.GetSystemFontCollection(&raw mut collection, false) }.is_err() {
        return false;
    }
    let Some(collection) = collection else {
        return false;
    };
    let wide = to_wide(name);
    let (mut index, mut exists) = (0u32, BOOL(0));
    // SAFETY: wide は NUL 終端で、呼び出しの間だけ有効。index と exists も同じ間だけ有効な書き込み先
    unsafe { collection.FindFamilyName(PCWSTR(wide.as_ptr()), &raw mut index, &raw mut exists) }
        .is_ok()
        && exists.as_bool()
}

/// 異体字セレクタを含む書記素の UTF-16 範囲: `(U+FE0F の書記素, U+FE0E の書記素)`。
/// 位置は `to_utf16` が生成する UTF-16 列のもの(タブ等は空白に置換するだけで長さは同じ)。
/// どちらも無ければ空(大半の行は文字列を 1 回走査するだけで終わる)
fn selector_ranges(text: &str, cells: &[Cell]) -> (Vec<DWRITE_TEXT_RANGE>, Vec<DWRITE_TEXT_RANGE>) {
    let (mut emoji, mut mono) = (Vec::new(), Vec::new());
    if !text.contains([VS_EMOJI, VS_TEXT]) {
        return (emoji, mono);
    }
    let mut pos = 0u32;
    for cell in cells {
        let g = &text[cell.start..cell.end];
        let len = g.encode_utf16().count() as u32;
        let range = DWRITE_TEXT_RANGE {
            startPosition: pos,
            length: len,
        };
        // 両方ある場合は絵文字指定を優先する
        if g.contains(VS_EMOJI) {
            emoji.push(range);
        } else if g.contains(VS_TEXT) {
            mono.push(range);
        }
        pos += len;
    }
    (emoji, mono)
}

/// モノクロ指定(U+FE0E)のみの書記素か
fn is_mono_cell(g: &str) -> bool {
    g.contains(VS_TEXT) && !g.contains(VS_EMOJI)
}

impl LineDrawer {
    pub fn new(factory: &IDWriteFactory) -> Self {
        Self {
            factory: factory.clone(),
            text_renderer: glyph::create_text_renderer(),
            emoji_font: has_family(factory, EMOJI_FONT_FAMILY),
            effect_cache: RefCell::new(Vec::new()),
        }
    }

    /// キャッシュした描画エフェクトをクリアする(次回必要時に再生成する)
    pub fn clear_effect_cache(&self) {
        self.effect_cache.borrow_mut().clear();
    }

    /// `style` に対応する描画エフェクトを返す(同一スタイルならキャッシュを再利用する)
    fn effect_for(&self, style: EffectStyle) -> IUnknown {
        let mut cache = self.effect_cache.borrow_mut();
        if let Some((_, tag)) = cache.iter().find(|(s, _)| *s == style) {
            return tag.clone();
        }
        if cache.len() >= EFFECT_CACHE_MAX {
            cache.clear();
        }
        let tag = glyph::create_effect();
        cache.push((style, tag.clone()));
        tag
    }

    /// `range`(書記素インデックスの範囲)に描画エフェクトを設定し、`effects` に記録する
    fn set_effect(
        &self,
        layout: &IDWriteTextLayout,
        cell_pos: &[u32],
        range: (usize, usize),
        style: EffectStyle,
        effects: &mut Vec<(IUnknown, EffectStyle)>,
    ) -> Result<(), String> {
        let tag = self.effect_for(style);
        let r = DWRITE_TEXT_RANGE {
            startPosition: cell_pos[range.0],
            length: cell_pos[range.1] - cell_pos[range.0],
        };
        // SAFETY: layout と tag は有効なオブジェクトで、範囲 r は cell_pos から作った文字列の中の範囲
        unsafe { layout.SetDrawingEffect(&tag, r) }.map_err(win_err("SetDrawingEffect"))?;
        if !effects.iter().any(|(_, s)| *s == style) {
            effects.push((tag, style));
        }
        Ok(())
    }

    /// 範囲ごとの色・太字(`spans`)とモノクロ指定(U+FE0E)をレイアウトへ適用する。
    /// モノクロ書記素に色の範囲が重なっても両方が有効になる
    fn apply_styles(
        &self,
        layout: &IDWriteTextLayout,
        text: &str,
        cells: &[Cell],
        cell_pos: &[u32],
        spans: &[TextSpan],
    ) -> Result<Vec<(IUnknown, EffectStyle)>, String> {
        let mut effects = Vec::new();
        let has_selector = text.contains(VS_TEXT);
        if spans.is_empty() && !has_selector {
            return Ok(effects);
        }
        for s in spans.iter().filter(|s| s.bold && s.first < s.end) {
            let r = DWRITE_TEXT_RANGE {
                startPosition: cell_pos[s.first],
                length: cell_pos[s.end.min(cells.len())] - cell_pos[s.first],
            };
            // SAFETY: layout は有効なレイアウトで、範囲 r は cell_pos から作った文字列の中の範囲
            unsafe { layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, r) }
                .map_err(win_err("SetFontWeight"))?;
        }
        // 書記素ごとにエフェクト内容を決定し、同一内容が連続する範囲に 1 つのエフェクトを適用する
        let none = EffectStyle {
            color: None,
            mono: false,
        };
        let mut sp = 0;
        let mut run: Option<(usize, EffectStyle)> = None;
        for idx in 0..=cells.len() {
            let style = (idx < cells.len()).then(|| {
                while sp < spans.len() && spans[sp].end <= idx {
                    sp += 1;
                }
                EffectStyle {
                    color: (sp < spans.len() && spans[sp].first <= idx)
                        .then(|| spans[sp].color.to_bgr()),
                    mono: has_selector && is_mono_cell(&text[cells[idx].start..cells[idx].end]),
                }
            });
            if run.map(|(_, s)| s) == style {
                continue;
            }
            if let Some((from, s)) = run.take()
                && s != none
            {
                self.set_effect(layout, cell_pos, (from, idx), s, &mut effects)?;
            }
            run = style.map(|s| (idx, s));
        }
        Ok(effects)
    }

    /// 1行をレイアウトし、行の外へはみ出す量を調べる。描く文字が無ければ None
    pub fn prepare(
        &self,
        font: &FontSet,
        text: &str,
        cells: &[Cell],
    ) -> Result<Option<PreparedLine>, String> {
        self.prepare_styled(font, text, cells, &[])
    }

    /// `prepare` に範囲ごとの色・太字(`spans`)を適用する版
    pub fn prepare_styled(
        &self,
        font: &FontSet,
        text: &str,
        cells: &[Cell],
        spans: &[TextSpan],
    ) -> Result<Option<PreparedLine>, String> {
        let (utf16, cell_map, cell_pos) = to_utf16(text, cells);
        if utf16.is_empty() {
            return Ok(None);
        }
        // SAFETY: utf16 は空でない文字列で、呼び出しの間だけ有効。factory と font.format は有効
        let layout = unsafe {
            self.factory
                .CreateTextLayout(&utf16, &font.format, LAYOUT_MAX_SIZE, LAYOUT_MAX_SIZE)
        }
        .map_err(win_err("CreateTextLayout"))?;
        // 異体字セレクタ: U+FE0F の書記素は絵文字フォントで(カラーレイヤーがあればカラーで)、
        // U+FE0E の書記素はモノクロで描画する。指定のない書記素はフォント選択を変更しない
        let (emoji, _) = selector_ranges(text, cells);
        if self.emoji_font {
            let family = to_wide(EMOJI_FONT_FAMILY);
            for r in emoji {
                // SAFETY: family は NUL 終端で、呼び出しの間だけ有効。範囲 r は文字列の中の範囲
                unsafe { layout.SetFontFamilyName(PCWSTR(family.as_ptr()), r) }
                    .map_err(win_err("SetFontFamilyName"))?;
            }
        }
        // 範囲ごとの色・太字とモノクロ書記素の適用
        let effects = self.apply_styles(&layout, text, cells, &cell_pos, spans)?;

        // GetOverhangMetrics はレイアウトボックス端からの距離を返す。ボックスの高さが大きすぎると
        // 下側の値が意味を持たなくなるため、文字の高さに合わせてから計測する
        let mut text_metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: layout は有効で、text_metrics は呼び出しの間だけ有効な書き込み先
        unsafe { layout.GetMetrics(&raw mut text_metrics) }.map_err(win_err("GetMetrics"))?;
        let box_height = text_metrics.height;
        // SAFETY: layout は有効なレイアウト
        unsafe { layout.SetMaxHeight(box_height) }.map_err(win_err("SetMaxHeight"))?;
        // SAFETY: layout は有効なレイアウトで、ボックスの高さを合わせ終えている
        let overhang =
            unsafe { layout.GetOverhangMetrics() }.map_err(win_err("GetOverhangMetrics"))?;
        // 行数は 1 とは限らないため、まず件数を受け取り、足りなければその件数のバッファで再取得する(使用するのは先頭行)
        let mut line = vec![DWRITE_LINE_METRICS::default(); 1];
        let mut count = 0u32;
        // SAFETY: layout は有効で、line は 1 行分のバッファ。count は呼び出しの間だけ有効な書き込み先
        if let Err(e) = unsafe { layout.GetLineMetrics(Some(&mut line), &raw mut count) } {
            // バッファ不足(2 行以上)のときだけ件数が返るため再取得する。それ以外の失敗はそのまま返す
            if count <= 1 {
                return Err(format!("GetLineMetrics: {e}"));
            }
            line = vec![DWRITE_LINE_METRICS::default(); count as usize];
            // SAFETY: line は count 行分に確保し直したバッファ。layout は有効
            unsafe { layout.GetLineMetrics(Some(&mut line), &raw mut count) }
                .map_err(|e| format!("GetLineMetrics: {e}"))?;
        }
        // 描画時のベースラインは固定するため、レイアウト自身のベースラインとの差(shift)だけ
        // グリフが移動する。レイアウト上端を 0 とするとインクは [-top, height + bottom] にあり、
        // 描画位置では shift を加算した範囲になる
        let shift = font.metrics.baseline - line[0].baseline;
        let ink_top = -overhang.top + shift;
        let ink_bottom = box_height + overhang.bottom + shift;
        let above = (-ink_top).max(0.0).ceil();
        let below = (ink_bottom - font.metrics.line_height).max(0.0).ceil();
        Ok(Some(PreparedLine {
            layout,
            cell_map,
            effects,
            above,
            below,
        }))
    }

    /// レイアウト済みの1行を描く。ベースラインは `place.y + place.baseline` に固定し、
    /// グリフを Cell のマス目に合わせる。色は `sink` が持つ
    pub fn draw(
        &self,
        line: &PreparedLine,
        sink: &dyn GlyphSink,
        place: &LinePlace,
        cells: &[Cell],
    ) -> Result<(), String> {
        let ctx = DrawContext {
            sink,
            x: place.x,
            y: place.y,
            baseline: place.baseline,
            cell_width: place.cell_width,
            cells,
            utf16_to_cell: &line.cell_map,
            effects: &line.effects,
            last_end: std::cell::Cell::new(None),
        };
        // SAFETY: ctx は、この呼び出しが終わるまで生きる。描画の中で受け取る側が DrawContext として読む
        unsafe {
            line.layout.Draw(
                Some((&raw const ctx).cast::<c_void>()),
                &self.text_renderer,
                place.x,
                place.y,
            )
        }
        .map_err(win_err("IDWriteTextLayout::Draw"))
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/line/tests.rs"]
mod tests;
