//! メニュー項目のアイコン(アイコンフォントの 1 文字または差し替え画像)と、差し替え画像の描画処理。
//! ライトモードでは OS 描画項目にビットマップ(32 ビット・アルファ付き)を設定する。
//! ダークモードでは `darkmenu` が項目の左列に描画する。どちらも項目 ID からアイコンを引く表を使用する。
//! アイコンフォントが無い PC ではグリフアイコンを表示しない。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use reppuu_platform::{ICON_DISABLED_OPACITY, ICON_FULL_OPACITY, ImageBuf, MenuIcon};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, AlphaBlend, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, COLOR_GRAYTEXT, COLOR_MENUTEXT, CreateCompatibleDC,
    CreateDIBSection, CreateFontIndirectW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, GdiFlush, GetSysColor, HBITMAP,
    HDC, HFONT, HGDIOBJ, LOGFONTW, OPAQUE, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT,
};

use crate::iconfont::ICON_FONT_FAMILIES;
use crate::uifont::{copy_face, face_exists};

/// アイコンサイズ(論理ピクセル。DPI を掛けて物理ピクセルへ変換する)
const ICON_LOGICAL_PX: i32 = 16;

/// ビットマップ化したアイコンの識別キー(画像は画素バッファのアドレスで区別する)
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Picture {
    Glyph(char),
    Image(usize),
}

/// キャッシュしているビットマップ。画像の場合はアドレス再利用を防ぐため `Arc<ImageBuf>` も保持する
struct Kept {
    bitmap: isize,
    _image: Option<Arc<ImageBuf>>,
}

/// 実際に描画するアイコン
pub(crate) enum Drawable {
    Glyph(char),
    Image(Arc<ImageBuf>),
}

thread_local! {
    /// 項目 ID → アイコン
    static ICONS: RefCell<HashMap<u32, MenuIcon>> = RefCell::new(HashMap::new());
    /// コンテキストメニューの項目 ID → アイコン
    static POPUP_ICONS: RefCell<HashMap<u32, MenuIcon>> = RefCell::new(HashMap::new());
    /// 生成済みビットマップ(アイコン, グレー表示か, サイズ)。メニューが参照し続けるため破棄せず再利用する
    static BITMAPS: RefCell<HashMap<(Picture, bool, i32), Kept>> = RefCell::new(HashMap::new());
    /// 現在メニューを開いているウィンドウの DPI
    static DPI: Cell<u32> = const { Cell::new(96) };
    /// アイコンフォント名(未調査なら None、存在しなければ Some(None))
    static FACE: Cell<Option<Option<&'static str>>> = const { Cell::new(None) };
}

/// 項目 `id` のアイコンを設定する(None なら解除)
pub(crate) fn set_icon(id: u32, icon: Option<MenuIcon>) {
    ICONS.with(|m| {
        let mut m = m.borrow_mut();
        match icon {
            Some(icon) => m.insert(id, icon),
            None => m.remove(&id),
        };
    });
}

/// 項目 `id` のアイコンを返す。コンテキストメニュー表示中は専用の表を参照する
/// (メニューバーとは項目 ID の採番が異なるため)
pub(crate) fn icon_of(id: u32) -> Option<MenuIcon> {
    let table = if crate::darkmenu::popup_active() {
        &POPUP_ICONS
    } else {
        &ICONS
    };
    table.with(|m| m.borrow().get(&id).cloned())
}

/// コンテキストメニュー用のアイコン表をクリアする(メニュー構築前)
pub(crate) fn clear_popup_icons() {
    POPUP_ICONS.with(|m| m.borrow_mut().clear());
}

/// コンテキストメニューの項目 `id` のアイコンを設定する
pub(crate) fn set_popup_icon(id: u32, icon: MenuIcon) {
    POPUP_ICONS.with(|m| m.borrow_mut().insert(id, icon));
}

/// `icon` を一辺 `px` で描画する際の実体を返す。画像が出せない場合は代替グリフ、それも無ければ None。
/// `dark` はダークモードのメニューか
pub(crate) fn drawable(icon: &MenuIcon, px: i32, dark: bool) -> Option<Drawable> {
    match icon {
        MenuIcon::Glyph(ch) => Some(Drawable::Glyph(*ch)),
        MenuIcon::Image(image) => image
            .source
            .image(u32::try_from(px).ok()?, dark)
            .map(Drawable::Image)
            .or_else(|| image.fallback.map(Drawable::Glyph)),
    }
}

/// メニューを開くウィンドウの DPI を記録する(ビットマップサイズの算出に使用)
pub(crate) fn set_dpi(dpi: u32) {
    DPI.with(|d| d.set(dpi.max(96)));
}

/// アイコンサイズ(物理ピクセル)。DPI を掛けて丸める
pub(crate) fn icon_px(dpi: u32) -> i32 {
    (ICON_LOGICAL_PX * dpi as i32 + 48) / 96
}

/// この PC で利用可能なアイコンフォント名。無ければ None(初回のみ探索)
fn face() -> Option<&'static str> {
    FACE.with(|cell| {
        if let Some(found) = cell.get() {
            return found;
        }
        let found = ICON_FONT_FAMILIES.iter().copied().find(|f| face_exists(f));
        cell.set(Some(found));
        found
    })
}

/// アイコンフォントを高さ `px` ピクセルで作成する(破棄は呼び出し側の責任)。フォントが無ければ None
pub(crate) fn create_font(px: i32) -> Option<HFONT> {
    let name = face()?;
    let mut lf = LOGFONTW {
        lfHeight: -px.max(1),
        lfCharSet: DEFAULT_CHARSET,
        lfQuality: ANTIALIASED_QUALITY,
        ..Default::default()
    };
    copy_face(&mut lf.lfFaceName, name);
    // SAFETY: 構造体は有効
    let font = unsafe { CreateFontIndirectW(&raw const lf) };
    (!font.is_invalid()).then_some(font)
}

/// 文字カバレッジ `coverage`(0〜255)と色 `rgb` から、乗算済みアルファの BGRA 画素を生成する
pub(crate) fn premultiply(coverage: u8, (r, g, b): (u8, u8, u8)) -> [u8; 4] {
    let a = u32::from(coverage);
    let mul = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
    [mul(b), mul(g), mul(r), coverage]
}

/// システムカラー `index`(`COLOR_MENUTEXT` など)を (R, G, B) で返す
fn sys_rgb(index: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> (u8, u8, u8) {
    // SAFETY: 色の番号を渡すだけ
    let c = unsafe { GetSysColor(index) };
    (
        (c & 0xFF) as u8,
        ((c >> 8) & 0xFF) as u8,
        ((c >> 16) & 0xFF) as u8,
    )
}

/// `width` × `height` の 32 ビット DIB(トップダウン、0 初期化)とその画素スライスを作成する。
/// ビットマップの破棄は呼び出し側の責任。画素スライスはビットマップが有効な間だけ使用する
fn create_dib<'a>(hdc: HDC, width: i32, height: i32) -> Option<(HBITMAP, &'a mut [u8])> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // 上から下の並び
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: 構造体は有効。画素の領域は width × height × 4 バイトで、ビットマップと同じ間だけ有効
    unsafe {
        let bitmap = CreateDIBSection(
            Some(hdc),
            &raw const info,
            DIB_RGB_COLORS,
            &raw mut bits,
            None,
            0,
        )
        .ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let pixels =
            std::slice::from_raw_parts_mut(bits.cast::<u8>(), (width * height * 4) as usize);
        pixels.fill(0);
        Some((bitmap, pixels))
    }
}

/// グリフ `ch` のビットマップ(一辺 `px`・文字色 `rgb`)を生成する。失敗時は None
fn render(ch: char, px: i32, rgb: (u8, u8, u8)) -> Option<HBITMAP> {
    let font = create_font(px)?;
    // SAFETY: DC・ビットマップ・フォントはここで作成したもののみを使い、最後に解放/破棄する(ビットマップは呼び出し側へ移譲)。
    // 画素バッファは描画完了後に読み取る
    unsafe {
        let hdc: HDC = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(font.0));
            return None;
        }
        let Some((bitmap, pixels)) = create_dib(hdc, px, px) else {
            let _ = DeleteDC(hdc);
            let _ = DeleteObject(HGDIOBJ(font.0));
            return None;
        };
        let old_bitmap = SelectObject(hdc, HGDIOBJ(bitmap.0));
        let old_font = SelectObject(hdc, HGDIOBJ(font.0));
        // 黒背景に白文字を描画し、その輝度をアルファ値として使う
        SetBkMode(hdc, OPAQUE);
        SetBkColor(hdc, COLORREF(0));
        SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        let mut text: Vec<u16> = ch.to_string().encode_utf16().collect();
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: px,
            bottom: px,
        };
        DrawTextW(
            hdc,
            &mut text,
            &raw mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = GdiFlush();
        let (chunks, _) = pixels.as_chunks_mut::<4>();
        for pixel in chunks {
            *pixel = premultiply(pixel[1], rgb);
        }
        SelectObject(hdc, old_font);
        SelectObject(hdc, old_bitmap);
        let _ = DeleteDC(hdc);
        let _ = DeleteObject(HGDIOBJ(font.0));
        Some(bitmap)
    }
}

/// 乗算済みアルファ画像を `width` × `height` ビットマップの中央へ描画し、`opacity`(%) を乗算する。
/// はみ出す部分はクリップする。作成失敗時は None
fn image_bitmap(
    hdc: HDC,
    image: &ImageBuf,
    (width, height): (i32, i32),
    opacity: u32,
) -> Option<HBITMAP> {
    let (bitmap, pixels) = create_dib(hdc, width, height)?;
    let (image_w, image_h) = (image.width as usize, image.height as usize);
    let (w, h) = (width as usize, height as usize);
    let (left, top) = (w.saturating_sub(image_w) / 2, h.saturating_sub(image_h) / 2);
    let row = image_w.min(w) * 4;
    let opacity = opacity.min(ICON_FULL_OPACITY);
    for y in 0..image_h.min(h) {
        let Some(from) = image.bgra.get(y * image_w * 4..y * image_w * 4 + row) else {
            break;
        };
        let at = ((top + y) * w + left) * 4;
        for (to, &v) in pixels[at..at + row].iter_mut().zip(from) {
            *to = ((u32::from(v) * opacity + ICON_FULL_OPACITY / 2) / ICON_FULL_OPACITY) as u8;
        }
    }
    Some(bitmap)
}

/// 乗算済みアルファ画像 `image` を `hdc` の (x, y) に `opacity`(%) を掛けて合成描画する
pub(crate) fn draw_image(hdc: HDC, image: &ImageBuf, x: i32, y: i32, opacity: u32) {
    let (width, height) = (image.width as i32, image.height as i32);
    // SAFETY: hdc は描画の間だけ有効な DC。作成した DC とビットマップは使用後に破棄する
    unsafe {
        let source = CreateCompatibleDC(Some(hdc));
        if source.is_invalid() {
            return;
        }
        if let Some(bitmap) = image_bitmap(source, image, (width, height), opacity) {
            let old = SelectObject(source, HGDIOBJ(bitmap.0));
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: u8::MAX,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = AlphaBlend(hdc, x, y, width, height, source, 0, 0, width, height, blend);
            SelectObject(source, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
        let _ = DeleteDC(source);
    }
}

/// 項目左に設定するビットマップを返す。`gray` は無効項目(グリフは灰色文字、画像は半透明)。
/// DPI は `set_dpi` で記録した値を使用する。生成済みのものはキャッシュして再利用する
pub(crate) fn bitmap_for(icon: &MenuIcon, gray: bool) -> Option<HBITMAP> {
    let px = icon_px(DPI.with(Cell::get));
    // OS 標準描画の項目はライトモードのみ
    let drawn = drawable(icon, px, false)?;
    let picture = match &drawn {
        Drawable::Glyph(ch) => Picture::Glyph(*ch),
        Drawable::Image(image) => Picture::Image(Arc::as_ptr(image) as usize),
    };
    let key = (picture, gray, px);
    if let Some(found) = BITMAPS.with(|m| m.borrow().get(&key).map(|k| k.bitmap)) {
        return Some(HBITMAP(found as *mut c_void));
    }
    let (bitmap, image) = match drawn {
        Drawable::Glyph(ch) => {
            let color = sys_rgb(if gray { COLOR_GRAYTEXT } else { COLOR_MENUTEXT });
            (render(ch, px, color)?, None)
        }
        Drawable::Image(image) => {
            let opacity = if gray {
                ICON_DISABLED_OPACITY
            } else {
                ICON_FULL_OPACITY
            };
            (square_image_bitmap(&image, px, opacity)?, Some(image))
        }
    };
    let kept = Kept {
        bitmap: bitmap.0 as isize,
        _image: image,
    };
    BITMAPS.with(|m| m.borrow_mut().insert(key, kept));
    Some(bitmap)
}

/// 画像を一辺 `px` のビットマップ中央へ配置して作成する(破棄は呼び出し側の責任)。失敗時は None
fn square_image_bitmap(image: &ImageBuf, px: i32, opacity: u32) -> Option<HBITMAP> {
    // SAFETY: 作成した DC はビットマップ作成後に破棄する
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let bitmap = image_bitmap(hdc, image, (px, px), opacity);
        let _ = DeleteDC(hdc);
        bitmap
    }
}

/// リストビューの行左端に表示するアイコンビットマップ(一辺 `px`)を作成する。
/// `dark` はダーク用画像の使用有無、`rgb` はグリフアイコンの色。
/// キャッシュしないため破棄は呼び出し側の責任。表示可能なアイコンが無い・作成失敗時は None
pub(crate) fn list_bitmap(
    icon: &MenuIcon,
    px: i32,
    dark: bool,
    rgb: (u8, u8, u8),
) -> Option<HBITMAP> {
    match drawable(icon, px, dark)? {
        Drawable::Glyph(ch) => render(ch, px, rgb),
        Drawable::Image(image) => square_image_bitmap(&image, px, ICON_FULL_OPACITY),
    }
}

/// `bitmap` がこのモジュールでキャッシュ管理しているビットマップか
pub(crate) fn is_ours(bitmap: isize) -> bool {
    bitmap != 0 && BITMAPS.with(|m| m.borrow().values().any(|k| k.bitmap == bitmap))
}

/// ダークモードのメニュー項目の左列に、グリフ `ch` を `rect`(正方形)の中央に色 `color` で描画する
pub(crate) fn draw_glyph(hdc: HDC, ch: char, rect: RECT, color: COLORREF) {
    let Some(font) = create_font(rect.bottom - rect.top) else {
        return;
    };
    let mut text: Vec<u16> = ch.to_string().encode_utf16().collect();
    let mut rect = rect;
    // SAFETY: hdc は描画の間だけ有効な DC。作成したフォントは使用後に破棄する
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            &mut text,
            &raw mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/menuicon/tests.rs"]
mod tests;
