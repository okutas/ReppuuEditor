//! 代替フォントの組み立て。
//! 私用領域では、Windows に登録された外字フォントを、システムの代替フォントより先に使う。
//! (私用領域に別の記号を持つフォント(Segoe UI Symbol など)が先に使われるのを防ぐ)

use std::path::{Path, PathBuf};

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_SIMULATIONS_NONE, DWRITE_UNICODE_RANGE, IDWriteFactory, IDWriteFactory2,
    IDWriteFactory3, IDWriteFontCollection, IDWriteFontFallback,
};
use windows::core::{Interface, PCWSTR};

use crate::font::win_err;
use crate::wide::{path_wide, to_wide};

/// 外字を割り当てる範囲(私用領域。外字エディターの U+E000〜E757 を含む)
const PRIVATE_USE_RANGE: DWRITE_UNICODE_RANGE = DWRITE_UNICODE_RANGE {
    first: 0xE000,
    last: 0xF8FF,
};

/// 外字フォントのファイルから、フォントのコレクションと先頭のファミリー名を作る
fn collection_of(
    factory3: &IDWriteFactory3,
    file: &Path,
) -> Result<(IDWriteFontCollection, String), String> {
    let wide = path_wide(file);
    // SAFETY: factory3 は有効なファクトリー。wide は NUL 終端で、呼び出しの間だけ有効
    let face_ref = unsafe {
        factory3.CreateFontFaceReference2(
            PCWSTR(wide.as_ptr()),
            None,
            0,
            DWRITE_FONT_SIMULATIONS_NONE,
        )
    }
    .map_err(win_err("CreateFontFaceReference"))?;
    // SAFETY: factory3 は有効なファクトリー。引数なしの呼び出し
    let builder =
        unsafe { factory3.CreateFontSetBuilder() }.map_err(win_err("CreateFontSetBuilder"))?;
    // SAFETY: builder と face_ref は、いま作った有効なオブジェクト
    unsafe { builder.AddFontFaceReference2(&face_ref) }.map_err(win_err("AddFontFaceReference"))?;
    // SAFETY: builder は有効で、フォントの参照を追加済み
    let set = unsafe { builder.CreateFontSet() }.map_err(win_err("CreateFontSet"))?;
    // SAFETY: factory3 と set は有効なオブジェクト
    let collection1 = unsafe { factory3.CreateFontCollectionFromFontSet(&set) }
        .map_err(win_err("CreateFontCollectionFromFontSet"))?;
    let collection: IDWriteFontCollection = collection1.cast().map_err(win_err("cast"))?;
    // SAFETY: collection は有効で、フォントを 1 つ入れて作ったので 0 番のファミリーがある
    let family = unsafe { collection.GetFontFamily(0) }.map_err(win_err("GetFontFamily"))?;
    // SAFETY: family は、いま取った有効なファミリー
    let names = unsafe { family.GetFamilyNames() }.map_err(win_err("GetFamilyNames"))?;
    // SAFETY: names は有効な文字列の組で、0 番の名前を問い合わせる
    let len = unsafe { names.GetStringLength(0) }.map_err(win_err("GetStringLength"))?;
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: buf は、名前の長さ + 終端の分を確保した書き込み先
    unsafe { names.GetString(0, &mut buf) }.map_err(win_err("GetString"))?;
    buf.truncate(len as usize);
    Ok((collection, String::from_utf16_lossy(&buf)))
}

/// `files`(外字フォント。優先順)を私用領域の先頭に置き、そのあとにシステムの代替フォントを置く。
/// `files` が空なら None(通常の代替フォントのまま)
pub fn build(
    factory: &IDWriteFactory,
    files: &[PathBuf],
) -> Result<Option<IDWriteFontFallback>, String> {
    if files.is_empty() {
        return Ok(None);
    }
    let factory2: IDWriteFactory2 = factory.cast().map_err(win_err("IDWriteFactory2"))?;
    let factory3: IDWriteFactory3 = factory.cast().map_err(win_err("IDWriteFactory3"))?;
    // SAFETY: factory2 は有効なファクトリー。引数なしの呼び出し
    let builder = unsafe { factory2.CreateFontFallbackBuilder() }
        .map_err(win_err("CreateFontFallbackBuilder"))?;
    let mut added = 0;
    for file in files {
        // 1つのファイルが読めなくても、ほかのファイルで続ける
        let Ok((collection, family)) = collection_of(&factory3, file.as_path()) else {
            continue;
        };
        let family = to_wide(&family);
        let names = [family.as_ptr()];
        // SAFETY: names の指す family は NUL 終端で、この呼び出しの間だけ有効。collection も有効
        unsafe {
            builder.AddMapping(
                &[PRIVATE_USE_RANGE],
                &names,
                &collection,
                PCWSTR::null(),
                PCWSTR::null(),
                1.0,
            )
        }
        .map_err(win_err("AddMapping"))?;
        added += 1;
    }
    if added == 0 {
        return Ok(None);
    }
    // SAFETY: factory2 は有効なファクトリー。引数なしの呼び出し
    let system =
        unsafe { factory2.GetSystemFontFallback() }.map_err(win_err("GetSystemFontFallback"))?;
    // SAFETY: builder と system は有効なオブジェクト
    unsafe { builder.AddMappings(&system) }.map_err(win_err("AddMappings"))?;
    // SAFETY: builder は有効で、対応づけを追加済み
    let fallback =
        unsafe { builder.CreateFontFallback() }.map_err(win_err("CreateFontFallback"))?;
    Ok(Some(fallback))
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/fallback/tests.rs"]
mod tests;
