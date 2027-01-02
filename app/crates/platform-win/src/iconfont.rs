//! ツールバーアイコン用の OS アイコンフォント(Segoe Fluent Icons。無ければ Segoe MDL2 Assets)。
//! どちらも無ければアイコンを描画しない(他フォントでの代替描画は行わない)。
//! 1 文字ずつグリフを直接配置して描画する(本文の行レイアウトは使わない)。

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_GLYPH_METRICS, DWRITE_GLYPH_RUN, IDWriteFactory,
    IDWriteFontFace,
};
use windows::core::{BOOL, PCWSTR};

use crate::wide::to_wide;

/// アイコンフォント名(先に見つかったものを使用)
pub const ICON_FONT_FAMILIES: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];

/// アイコンフォント
pub struct IconFont {
    face: IDWriteFontFace,
    /// 設計上の単位での em の大きさ、上の高さ、下の高さ
    upem: f32,
    ascent: f32,
    descent: f32,
}

/// 枠の中に置いた 1 文字
pub struct PlacedIcon {
    pub run: DWRITE_GLYPH_RUN,
    /// ベースライン原点
    pub origin_x: f32,
    pub baseline_y: f32,
    // run が参照するグリフ番号の格納先
    _glyph: Box<u16>,
}

impl IconFont {
    /// アイコンフォントを検索して開く。どれも無ければ None
    pub fn load(factory: &IDWriteFactory) -> Option<Self> {
        let mut collection = None;
        // SAFETY: DirectWrite の COM 呼び出し。出力先は有効な参照
        unsafe { factory.GetSystemFontCollection(&raw mut collection, false) }.ok()?;
        let collection = collection?;
        for name in ICON_FONT_FAMILIES {
            let wide = to_wide(name);
            let (mut index, mut exists) = (0u32, BOOL(0));
            // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効
            let found = unsafe {
                collection.FindFamilyName(PCWSTR(wide.as_ptr()), &raw mut index, &raw mut exists)
            };
            if found.is_err() || !exists.as_bool() {
                continue;
            }
            // SAFETY: index は FindFamilyName が返した、存在するファミリーの番号
            let face = unsafe {
                collection
                    .GetFontFamily(index)
                    .and_then(|family| {
                        family.GetFirstMatchingFont(
                            DWRITE_FONT_WEIGHT_NORMAL,
                            DWRITE_FONT_STRETCH_NORMAL,
                            DWRITE_FONT_STYLE_NORMAL,
                        )
                    })
                    .and_then(|font| font.CreateFontFace())
            };
            let Ok(face) = face else { continue };
            let mut fm = DWRITE_FONT_METRICS::default();
            // SAFETY: 出力先は有効な参照
            unsafe { face.GetMetrics(&raw mut fm) };
            if fm.designUnitsPerEm == 0 {
                continue;
            }
            return Some(Self {
                face,
                upem: f32::from(fm.designUnitsPerEm),
                ascent: f32::from(fm.ascent),
                descent: f32::from(fm.descent),
            });
        }
        None
    }

    /// 文字 `ch` のグリフ番号。フォントに無ければ None
    fn glyph(&self, ch: char) -> Option<u16> {
        let code_point = ch as u32;
        let mut glyph = 0u16;
        // SAFETY: 入力・出力とも 1 要素
        unsafe {
            self.face
                .GetGlyphIndices(&raw const code_point, 1, &raw mut glyph)
        }
        .ok()?;
        (glyph != 0).then_some(glyph)
    }

    /// 左上 (`x`, `y`)・一辺 `size` の枠中央に、フォントサイズ `size` で `ch` を配置する。
    /// フォントに無ければ None。座標は整数ピクセルへ丸める(線をくっきりさせるため)
    pub fn place(&self, ch: char, x: f32, y: f32, size: f32) -> Option<PlacedIcon> {
        let glyph = self.glyph(ch)?;
        let mut gm = DWRITE_GLYPH_METRICS::default();
        // SAFETY: 入力・出力とも 1 要素
        unsafe {
            self.face
                .GetDesignGlyphMetrics(&raw const glyph, 1, &raw mut gm, false)
        }
        .ok()?;
        let k = size / self.upem;
        let advance = gm.advanceWidth as f32 * k;
        let (ascent, descent) = (self.ascent * k, self.descent * k);
        let origin_x = (x + (size - advance) / 2.0).round();
        let baseline_y = (y + (size - (ascent + descent)) / 2.0 + ascent).round();
        let glyph = Box::new(glyph);
        let run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(self.face.clone())),
            fontEmSize: size,
            glyphCount: 1,
            glyphIndices: &raw const *glyph,
            glyphAdvances: std::ptr::null(),
            glyphOffsets: std::ptr::null(),
            isSideways: BOOL(0),
            bidiLevel: 0,
        };
        Some(PlacedIcon {
            run,
            origin_x,
            baseline_y,
            _glyph: glyph,
        })
    }
}

impl Drop for PlacedIcon {
    fn drop(&mut self) {
        // SAFETY: `place` で複製して入れた参照を、ここで一度だけ返す
        unsafe { ManuallyDrop::drop(&mut self.run.fontFace) };
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/iconfont/tests.rs"]
mod tests;
