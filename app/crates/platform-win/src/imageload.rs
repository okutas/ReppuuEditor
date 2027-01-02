//! 画像(背景画像・差し替えアイコン)を WIC で読み込む。対応形式は WIC に準拠(BMP・PNG・JPEG・GIF・TIFF・ICO など。アニメーション画像は先頭フレームのみ)。
//!
//! COM の初期化は行わない: UI スレッドは最初のウィンドウ作成前に app が `init_ole`(STA)を済ませている。
//! 画像を指定した文書タイプを開く・設定を変更する・差し替えアイコンを初回描画するときのみ UI スレッドで呼ぶ(未指定なら呼ばない)。

use std::path::Path;

use reppuu_platform::{IMAGE_SIDE_MAX, ImageBuf};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::PCWSTR;

use crate::wide::path_wide;

/// 1 画素のバイト数(BGRA)
const BYTES_PER_PIXEL: u32 = 4;

/// 画像ファイルを読み込む。先頭フレームを透過付き 32 ビット BGRA へ変換する。
/// 読み込み失敗・一辺が `IMAGE_SIDE_MAX` 超過・サイズ 0 の場合はエラー文字列を返す
pub fn load_image(path: &Path) -> Result<ImageBuf, String> {
    let wide = path_wide(path);
    // SAFETY: COM は UI のスレッドで初期化済み(上の説明)。以降の呼び出しは、ここで作った有効な COM のオブジェクトだけを使う
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("画像の部品(WIC)を作れない: {e}"))?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| format!("画像を開けない: {e}"))?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|e| format!("画像の最初の 1 枚を読めない: {e}"))?;
        let (mut width, mut height) = (0u32, 0u32);
        frame
            .GetSize(&raw mut width, &raw mut height)
            .map_err(|e| format!("画像の大きさを読めない: {e}"))?;
        if width == 0 || height == 0 {
            return Err("画像の大きさが 0".to_string());
        }
        if width > IMAGE_SIDE_MAX || height > IMAGE_SIDE_MAX {
            return Err(format!(
                "画像が大きすぎる({width}×{height}。一辺 {IMAGE_SIDE_MAX} 画素まで)"
            ));
        }
        let converter = factory
            .CreateFormatConverter()
            .map_err(|e| format!("画素の形式を直す部品を作れない: {e}"))?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| format!("画素の形式を直せない: {e}"))?;
        let stride = width * BYTES_PER_PIXEL;
        let mut bgra = vec![0u8; stride as usize * height as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut bgra)
            .map_err(|e| format!("画素を読めない: {e}"))?;
        Ok(ImageBuf {
            width,
            height,
            bgra,
        })
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/imageload/tests.rs"]
mod tests;
