//! 自前の IDWriteTextRenderer: グリフ列をマス目に合わせ、`GlyphSink` へ渡す。
//! 色の層を持つグリフ列(カラー絵文字)は、描画先(`GlyphSink`)が `color.rs` を使って層ごとに描く。

use std::ffi::c_void;
use std::slice;

use reppuu_platform::Cell;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_MATRIX, DWRITE_MEASURING_MODE,
    DWRITE_STRIKETHROUGH, DWRITE_UNDERLINE, IDWriteInlineObject, IDWritePixelSnapping_Impl,
    IDWriteTextRenderer, IDWriteTextRenderer_Impl,
};
use windows::core::BOOL;
use windows::core::{IUnknown, Interface, Ref, Result, implement};

use crate::grid::{self, RunInput};

/// グリフ列の描き先(GDI 互換のビットマップなど)
pub trait GlyphSink {
    /// 1つの run を描く。`origin_x` / `baseline_y` はベースライン原点(物理ピクセル)。
    /// `monochrome` が true なら、色の層を使わずに白黒(本文の文字の色)で描く(書記素に U+FE0E があるとき)。
    /// `color` があれば、描き先が持つ文字の色の代わりにその色(COLORREF の値)で描く
    fn draw_glyph_run(
        &self,
        origin_x: f32,
        baseline_y: f32,
        run: &DWRITE_GLYPH_RUN,
        mode: DWRITE_MEASURING_MODE,
        monochrome: bool,
        color: Option<u32>,
    ) -> Result<()>;
}

/// 範囲に付ける描画の印の中身
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectStyle {
    /// 文字の色(COLORREF の値)。None なら描き先の色
    pub color: Option<u32>,
    /// 色の層を使わずに白黒で描く
    pub mono: bool,
}

/// 描画エフェクトタグのコンテナ(内容は `EffectStyle` テーブルで引くため、COM オブジェクト自体は空)
#[implement()]
struct EffectTag;

/// 互いに区別できる新しい描画エフェクトタグを生成する
pub fn create_effect() -> IUnknown {
    EffectTag.into()
}

/// 1行(1回の `IDWriteTextLayout::Draw`)の間だけ有効な描画の文脈。
/// `Draw` の clientdrawingcontext としてポインタで渡す
pub struct DrawContext<'a> {
    pub sink: &'a dyn GlyphSink,
    /// 桁0 の左端
    pub x: f32,
    /// 行の上端
    pub y: f32,
    /// 行の上端からベースラインまで
    pub baseline: f32,
    pub cell_width: f32,
    pub cells: &'a [Cell],
    /// 行の text の各 UTF-16 位置 → Cell 番号
    pub utf16_to_cell: &'a [u32],
    /// 範囲に付けた描画エフェクトタグと、そのスタイル
    pub effects: &'a [(IUnknown, EffectStyle)],
    /// 直前の run の最後に置いた (Cell 番号, 右端の x)(Draw の間だけ使う)
    pub last_end: std::cell::Cell<Option<(usize, f32)>>,
}

#[implement(IDWriteTextRenderer)]
struct GlyphRenderer;

pub fn create_text_renderer() -> IDWriteTextRenderer {
    GlyphRenderer.into()
}

impl IDWritePixelSnapping_Impl for GlyphRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _context: *const c_void) -> Result<BOOL> {
        Ok(BOOL(0))
    }

    fn GetCurrentTransform(
        &self,
        _context: *const c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> Result<()> {
        // 単位行列
        // SAFETY: transform は DirectWrite が渡す書き込み可能な DWRITE_MATRIX 出力先
        unsafe {
            *transform = DWRITE_MATRIX {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            };
        }
        Ok(())
    }

    fn GetPixelsPerDip(&self, _context: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for GlyphRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        context: *const c_void,
        _baseline_x: f32,
        _baseline_y: f32,
        measuring_mode: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        effect: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: context は `DrawContext` を指す(呼び出し側が Draw の間だけ有効にしている)。
        // run と description は DirectWrite が有効な値を渡す
        unsafe {
            let ctx = &*context.cast::<DrawContext>();
            // 範囲に付けた描画の印(`line.rs` が色の範囲と U+FE0E の書記素の範囲に付ける)の中身
            let style = effect.as_ref().and_then(|e| {
                ctx.effects
                    .iter()
                    .find(|(tag, _)| tag.as_raw() == e.as_raw())
                    .map(|(_, style)| *style)
            });
            let monochrome = style.is_some_and(|s| s.mono);
            let color = style.and_then(|s| s.color);
            let run = &*run;
            // フォールバックのフォントで行ごとにベースラインがずれないよう、y は DirectWrite の値を使わない
            let baseline_y = ctx.y + ctx.baseline;
            let n = run.glyphCount as usize;
            if n == 0 || description.is_null() || (*description).clusterMap.is_null() {
                return Ok(());
            }
            let d = &*description;
            let placed = grid::place_run(&RunInput {
                advances: slice::from_raw_parts(run.glyphAdvances, n),
                cluster_map: slice::from_raw_parts(d.clusterMap, d.stringLength as usize),
                text_pos: d.textPosition as usize,
                utf16_to_cell: ctx.utf16_to_cell,
                cells: ctx.cells,
                x: ctx.x,
                cell_width: ctx.cell_width,
                after: ctx.last_end.get(),
            });
            ctx.last_end.set(Some(placed.end));
            let placed_run = DWRITE_GLYPH_RUN {
                // 参照カウントを増やさずビット単位で複製する(ManuallyDrop なので解放もされない)
                fontFace: std::ptr::read(&raw const run.fontFace),
                fontEmSize: run.fontEmSize,
                glyphCount: run.glyphCount,
                glyphIndices: run.glyphIndices,
                glyphAdvances: placed.advances.as_ptr(),
                glyphOffsets: run.glyphOffsets,
                isSideways: run.isSideways,
                bidiLevel: run.bidiLevel,
            };
            ctx.sink.draw_glyph_run(
                placed.origin_x,
                baseline_y,
                &placed_run,
                measuring_mode,
                monochrome,
                color,
            )
        }
    }

    // アンダーラインは描画命令リストの Line で描くため、以下は何もしない
    fn DrawUnderline(
        &self,
        _context: *const c_void,
        _x: f32,
        _y: f32,
        _underline: *const DWRITE_UNDERLINE,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _context: *const c_void,
        _x: f32,
        _y: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _context: *const c_void,
        _x: f32,
        _y: f32,
        _object: Ref<IDWriteInlineObject>,
        _is_sideways: BOOL,
        _is_right_to_left: BOOL,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}
