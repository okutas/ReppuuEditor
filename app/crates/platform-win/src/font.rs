//! DirectWrite: フォントの選択、TextFormat、基本メトリクス(描画先に依存しない)

use reppuu_platform::FontMetrics;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_GLYPH_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteFactory,
    IDWriteFontCollection, IDWriteFontFallback, IDWriteTextFormat, IDWriteTextFormat1,
};
use windows::core::BOOL;
use windows::core::{PCWSTR, w};

use crate::grid;
use crate::wide::to_wide;
use crate::{eudc, fallback};
use std::path::PathBuf;
use windows::core::Interface;

/// 96dpi でのサイズ換算(px = pt × 96 / 72)
const DPI_BASE: f32 = 96.0;
const POINTS_PER_INCH: f32 = 72.0;
/// 半角1桁の幅を測る文字
const CELL_WIDTH_CHAR: char = '0';
/// 小さい字(ルーラーの数字)の、本文に対する大きさの比
pub const SMALL_FONT_RATIO: f32 = 0.7;

/// 選んだフォントファミリー
pub struct FontSource {
    factory: IDWriteFactory,
    collection: IDWriteFontCollection,
    family_index: u32,
    pub family_name: String,
    /// 私用領域で外字フォントを先頭に置いた代替フォント。外字が登録されていなければ None
    fallback: Option<IDWriteFontFallback>,
}

/// 特定のサイズで作ったフォント
pub struct FontSet {
    pub format: IDWriteTextFormat,
    pub metrics: FontMetrics,
}

pub fn win_err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("{what}: {e}")
}

impl FontSource {
    /// システムのフォントコレクションから、候補を先頭から試して最初に見つかったものを使う。
    /// 外字(レジストリ `HKEY_CURRENT_USER\EUDC\932`。読むだけ)が登録されていれば、
    /// 私用領域で先に使う代替フォントを組む
    pub fn find(factory: &IDWriteFactory, families: &[String]) -> Result<Self, String> {
        Self::find_with_eudc(factory, families, None)
    }

    /// `eudc_files` は外字フォントのファイル(優先順)。None なら、レジストリから調べる
    pub fn find_with_eudc(
        factory: &IDWriteFactory,
        families: &[String],
        eudc_files: Option<&[PathBuf]>,
    ) -> Result<Self, String> {
        let mut collection = None;
        // SAFETY: factory は有効なファクトリ。collection は呼び出し中のみ有効な出力先
        unsafe { factory.GetSystemFontCollection(&raw mut collection, false) }
            .map_err(win_err("GetSystemFontCollection"))?;
        let collection = collection.ok_or("フォントコレクションを取得できない")?;
        for name in families {
            let wide = to_wide(name);
            let mut index = 0u32;
            let mut exists = BOOL(0);
            // SAFETY: wide は NUL 終端で呼び出し中のみ有効。index と exists も同じく呼び出し中のみ有効な出力先
            unsafe {
                collection.FindFamilyName(PCWSTR(wide.as_ptr()), &raw mut index, &raw mut exists)
            }
            .map_err(win_err("FindFamilyName"))?;
            if exists.as_bool() {
                let files = match eudc_files {
                    Some(f) => f.to_vec(),
                    None => eudc::eudc_files_for(
                        &eudc::read_eudc_932(),
                        &family_names(&collection, index),
                    ),
                };
                // 外字フォントを読めなくても、通常の代替フォントで続ける
                let fallback = fallback::build(factory, &files).unwrap_or(None);
                return Ok(Self {
                    factory: factory.clone(),
                    collection,
                    family_index: index,
                    family_name: name.clone(),
                    fallback,
                });
            }
        }
        Err(format!("フォントが見つからない: {}", families.join(", ")))
    }

    /// フォント全体のメトリクスと、基準文字('0')の送り幅(どちらも設計上の単位)
    fn design_metrics(&self) -> Result<(DWRITE_FONT_METRICS, u16), String> {
        // SAFETY: collection は有効で、family_index は FindFamilyName で見つけた番号。
        // glyph・fm・gm はこの関数の中の変数で、渡す個数(1)と大きさが合っている
        unsafe {
            let family = self
                .collection
                .GetFontFamily(self.family_index)
                .map_err(win_err("GetFontFamily"))?;
            let font = family
                .GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )
                .map_err(win_err("GetFirstMatchingFont"))?;
            let face = font.CreateFontFace().map_err(win_err("CreateFontFace"))?;
            let mut fm = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&raw mut fm);
            let code_point = CELL_WIDTH_CHAR as u32;
            let mut glyph = 0u16;
            face.GetGlyphIndices(&raw const code_point, 1, &raw mut glyph)
                .map_err(win_err("GetGlyphIndices"))?;
            let mut gm = DWRITE_GLYPH_METRICS::default();
            face.GetDesignGlyphMetrics(&raw const glyph, 1, &raw mut gm, false)
                .map_err(win_err("GetDesignGlyphMetrics"))?;
            Ok((fm, gm.advanceWidth as u16))
        }
    }

    fn text_format(&self, size_px: f32) -> Result<IDWriteTextFormat, String> {
        let family = to_wide(&self.family_name);
        // SAFETY: family は NUL 終端で、呼び出しの間だけ有効。factory と collection は有効
        let format = unsafe {
            self.factory
                .CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    &self.collection,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size_px,
                    w!("ja-JP"),
                )
                .map_err(win_err("CreateTextFormat"))?
        };
        if let Some(fallback) = &self.fallback {
            let format1: IDWriteTextFormat1 =
                format.cast().map_err(win_err("IDWriteTextFormat1"))?;
            // SAFETY: format1 と fallback は有効なオブジェクト
            unsafe { format1.SetFontFallback(fallback) }.map_err(win_err("SetFontFallback"))?;
        }
        // SAFETY: format は直前に生成した有効なテキスト書式
        unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) }
            .map_err(win_err("SetWordWrapping"))?;
        Ok(format)
    }

    /// 指定のサイズ(pt)とスケールで TextFormat とメトリクスを作る。
    /// 1桁の幅が整数ピクセルになるよう、フォントサイズを要求値から調整する。
    /// サイズは DIP = 物理ピクセル(描画先の dpi を 96 にしているため)
    pub fn build(&self, size_pt: f32, scale: f64) -> Result<FontSet, String> {
        let requested = size_pt * scale as f32 * DPI_BASE / POINTS_PER_INCH;
        let (fm, advance) = self.design_metrics()?;
        let per_em = f32::from(fm.designUnitsPerEm);
        let (size, cell_width) =
            grid::fit_size_to_cell(requested, f32::from(advance) * requested / per_em);
        let to_px = |design_units: f32| design_units * size / per_em;
        let ascent = to_px(f32::from(fm.ascent));
        let descent = to_px(f32::from(fm.descent));
        let gap = to_px(f32::from(fm.lineGap));
        let metrics = FontMetrics {
            cell_width,
            line_height: (ascent + descent + gap).ceil(),
            baseline: ascent.round(),
        };
        Ok(FontSet {
            format: self.text_format(size)?,
            metrics,
        })
    }

    /// 調整せずに、指定のサイズ(px)で作った TextFormat と、そのサイズでの半角1桁の幅。
    /// あいまい幅の判定など、フォント本来の大きさで測るときに使う
    pub fn build_exact(&self, size_px: f32) -> Result<(IDWriteTextFormat, f32), String> {
        let (fm, advance) = self.design_metrics()?;
        let cell_width = f32::from(advance) * size_px / f32::from(fm.designUnitsPerEm);
        Ok((self.text_format(size_px)?, cell_width))
    }
}

/// ファミリー `index` のすべての言語の名前(日本語名・英語名など)
pub fn family_names(collection: &IDWriteFontCollection, index: u32) -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: DirectWrite の COM 呼び出し。範囲は GetStringLength / GetCount で確かめている
    unsafe {
        let Ok(family) = collection.GetFontFamily(index) else {
            return out;
        };
        let Ok(names) = family.GetFamilyNames() else {
            return out;
        };
        for i in 0..names.GetCount() {
            let Ok(len) = names.GetStringLength(i) else {
                continue;
            };
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(i, &mut buf).is_ok() {
                buf.truncate(len as usize);
                out.push(String::from_utf16_lossy(&buf));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/font/tests.rs"]
pub(crate) mod tests;
