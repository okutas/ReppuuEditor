//! カラー絵文字: マス目に置き直したグリフ列を `TranslateColorGlyphRun` に通し、
//! 色の層(COLR)があれば層ごとに描く。色が無いグリフ列は呼び出し側が今までどおり描く。
//!
//! `IDWriteFactory2::TranslateColorGlyphRun` は、`IDWriteFactory4::TranslateColorGlyphRun` に
//! `TRUETYPE | CFF | COLR` を指定したものと同じ(Microsoft のドキュメント)。COLR v1(グラデーション)・
//! PNG・SVG の絵文字は描かない(Direct2D のデバイスコンテキストが要り、メモリの目標に響くため)。

use std::cell::Cell;

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_GLYPH_RUN, DWRITE_MEASURING_MODE, IDWriteFactory, IDWriteFactory2, IDWriteFontFace2,
};
use windows::core::{HRESULT, Interface};

/// 色の層が無いときに `TranslateColorGlyphRun` が返すエラー(DWRITE_E_NOCOLOR)
const DWRITE_E_NOCOLOR: HRESULT = HRESULT(0x8898_500Cu32 as i32);
/// パレットの番号がこれなら、前景の色で描く
const FOREGROUND_PALETTE: u16 = 0xFFFF;

/// 色の層の色。`None` は前景の色(本文の文字の色)
pub type LayerColor = Option<(f32, f32, f32)>;

/// カラー絵文字描画用コンテキスト
pub struct ColorCtx {
    factory: IDWriteFactory2,
    /// 直前に調べたフォントフェイスと、それがカラーフォントか(run ごとに調べる手間を省く)
    last_face: Cell<usize>,
    last_is_color: Cell<bool>,
}

impl ColorCtx {
    /// `IDWriteFactory2` が使えなければ None(単色のまま描く)
    pub fn new(factory: &IDWriteFactory) -> Option<Self> {
        factory.cast::<IDWriteFactory2>().ok().map(|factory| Self {
            factory,
            last_face: Cell::new(0),
            last_is_color: Cell::new(false),
        })
    }

    /// run のフォントがカラーフォントか
    fn is_color_font(&self, run: &DWRITE_GLYPH_RUN) -> bool {
        let Some(face) = (*run.fontFace).as_ref() else {
            return false;
        };
        let key = face.as_raw() as usize;
        if self.last_face.get() == key {
            return self.last_is_color.get();
        }
        // SAFETY: face は有効な IDWriteFontFace
        let color = face
            .cast::<IDWriteFontFace2>()
            .is_ok_and(|f| unsafe { f.IsColorFont() }.as_bool());
        self.last_face.set(key);
        self.last_is_color.set(color);
        color
    }

    /// run を色の層に分けて、層ごとに `each(層のグリフ列, 原点 x, 原点 y, 色)` を呼ぶ。
    /// 色の層が無ければ何も呼ばずに `Ok(false)`(呼び出し側が単色で描く)
    pub fn draw_layers(
        &self,
        x: f32,
        y: f32,
        run: &DWRITE_GLYPH_RUN,
        mode: DWRITE_MEASURING_MODE,
        each: &mut dyn FnMut(&DWRITE_GLYPH_RUN, f32, f32, LayerColor) -> windows::core::Result<()>,
    ) -> windows::core::Result<bool> {
        if !self.is_color_font(run) {
            return Ok(false);
        }
        // SAFETY: run は有効なグリフ列。変換行列とパレットは既定(None、0)
        let layers = unsafe {
            self.factory
                .TranslateColorGlyphRun(x, y, run, None, mode, None, 0)
        };
        let layers = match layers {
            Ok(l) => l,
            Err(e) if e.code() == DWRITE_E_NOCOLOR => return Ok(false),
            Err(e) => return Err(e),
        };
        loop {
            // SAFETY: 列挙子は有効。GetCurrentRun の戻りは次の MoveNext まで有効
            let more = unsafe { layers.MoveNext() }?;
            if !more.as_bool() {
                break;
            }
            // SAFETY: 直前の MoveNext が true を返したので、現在の層がある
            let current = unsafe { layers.GetCurrentRun() }?;
            // SAFETY: 戻りのポインタは列挙子が持つ有効な構造体
            let c = unsafe { &*current };
            let c4 = c.runColor;
            let foreground = c.paletteIndex == FOREGROUND_PALETTE
                || (c4.r == 0.0 && c4.g == 0.0 && c4.b == 0.0 && c4.a == 0.0);
            let color = (!foreground).then_some((c4.r, c4.g, c4.b));
            each(&c.glyphRun, c.baselineOriginX, c.baselineOriginY, color)?;
        }
        Ok(true)
    }
}

/// 0.0〜1.0 の色成分を 0〜255 へ変換する(GDI の色形式用)
pub fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/color/tests.rs"]
mod tests;
