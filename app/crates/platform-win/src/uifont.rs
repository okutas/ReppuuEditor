//! タブバーのテキストとアイコン: OS の UI フォント(メッセージフォント)で 1 行テキストの計測・描画を行い、
//! 拡張子に関連付けられたアイコンを取得して描画する。いずれも描画層ビットマップの DC(GDI)へ直接描画する。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;

use reppuu_platform::Color;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DEFAULT_CHARSET, DeleteObject, ETO_CLIPPED, EnumFontFamiliesExW,
    ExtTextOutW, GetDC, GetTextExtentPoint32W, GetTextMetricsW, HDC, HFONT, HGDIOBJ, LOGFONTW,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::UI::HiDpi::SystemParametersInfoForDpi;
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES,
    SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, GetSystemMetrics, HICON, ICON_BIG, ICON_SMALL,
    NONCLIENTMETRICSW, SM_CXICON, SM_CXSMICON, SPI_GETNONCLIENTMETRICS,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, WM_SETICON,
};
use windows::core::PCWSTR;

use crate::wide::to_wide;

/// 枠の一辺 `side` に使うアイコンが、大きいほうか。小さいほう(`small_px` 四方)・大きいほう(`large_px` 四方)のうち、
/// 枠以上で最も小さいものを選ぶ(枠と同じ大きさなら縮めずに描ける)。どちらも枠に足りなければ大きいほう
pub(crate) fn use_large_icon(side: i32, small_px: i32, large_px: i32) -> bool {
    small_px < side && large_px > small_px
}

/// 太字ウェイト(`LOGFONTW::lfWeight`)
const FONT_WEIGHT_BOLD: i32 = 700;

/// UI フォントと拡張子アイコンのキャッシュ
pub struct UiGdi {
    /// UI フォント(作成失敗時は None。テキスト描画・計測をスキップ)
    font: Option<HFONT>,
    /// フォント高(物理ピクセル。0 は未計測)
    height: Cell<i32>,
    /// `(小文字拡張子, 大サイズか)` をキーにしたアイコンキャッシュ(取得失敗は None で記録)
    icons: RefCell<HashMap<(String, bool), Option<HICON>>>,
    /// フォント名・サイズ(ポイント)。空名・サイズ 0 の項目は OS 既定 UI フォントを使う
    face: String,
    size_pt: f32,
    /// 太字フラグ
    bold: bool,
    /// 現在の表示スケール
    scale: f64,
}

impl UiGdi {
    /// 表示スケール `scale` に合うフォントを作成する
    pub fn new(scale: f64) -> Self {
        let mut ui = Self {
            font: None,
            height: Cell::new(0),
            icons: RefCell::new(HashMap::new()),
            face: String::new(),
            size_pt: 0.0,
            bold: false,
            scale,
        };
        ui.rebuild(scale);
        ui
    }

    /// 表示スケール `scale` に合う太字フォントを作成する
    pub fn new_bold(scale: f64) -> Self {
        let mut ui = Self::new(scale);
        ui.bold = true;
        ui.rebuild(scale);
        ui
    }

    /// 表示スケール変更に伴いフォントを再構築する(アイコンは枠サイズへ合わせて描画するため維持)
    pub fn rebuild(&mut self, scale: f64) {
        if let Some(old) = self.font.take() {
            // SAFETY: 自前で作成したフォント。どの DC にも選択されていない(描画時のみ一時選択して復元する)
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
        self.scale = scale;
        self.font = create_ui_font(scale, &self.face, self.size_pt, self.bold);
        self.height.set(0);
    }

    /// キャッシュ済み拡張子アイコンを破棄する(次回必要時に再取得する)
    pub fn discard_icons(&self) {
        for (_, icon) in self.icons.borrow_mut().drain() {
            if let Some(icon) = icon {
                // SAFETY: 自身が取得して保持していたアイコン。キャッシュから取り除いたためここで 1 度だけ破棄する
                unsafe {
                    let _ = DestroyIcon(icon);
                }
            }
        }
    }

    /// フォント名とサイズ(ポイント)を変更する。空名・サイズ 0 の項目は OS 既定 UI フォントのままにする
    pub fn set_face(&mut self, face: &str, size_pt: f32) {
        self.face = face.to_string();
        self.size_pt = size_pt;
        self.rebuild(self.scale);
    }

    /// フォント高(物理ピクセル)。フォントがなければ None
    pub fn font_height(&self, hdc: HDC) -> Option<i32> {
        Some(self.text_height(hdc)).filter(|&h| h > 0)
    }

    /// フォントを保持しているか
    pub fn has_font(&self) -> bool {
        self.font.is_some()
    }

    /// `hdc` にフォントを選択して `f` を実行し、元のフォントへ復元する
    fn with_font<R>(&self, hdc: HDC, f: impl FnOnce() -> R) -> Option<R> {
        let font = self.font?;
        // SAFETY: hdc は有効な DC。フォントは自前で所有。元のフォントを必ず復元する
        unsafe {
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let out = f();
            SelectObject(hdc, old);
            Some(out)
        }
    }

    /// 文字列幅(物理ピクセル)。フォントがなければ None
    pub fn text_width(&self, hdc: HDC, text: &str) -> Option<f32> {
        if text.is_empty() {
            return Some(0.0);
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.with_font(hdc, || {
            let mut size = SIZE::default();
            // SAFETY: hdc は有効な DC
            unsafe {
                let _ = GetTextExtentPoint32W(hdc, &wide, &raw mut size);
            }
            size.cx as f32
        })
    }

    /// フォント高(物理ピクセル。未計測なら計測する)。フォントがなければ 0
    fn text_height(&self, hdc: HDC) -> i32 {
        if self.height.get() == 0 {
            let height = self
                .with_font(hdc, || {
                    let mut tm = TEXTMETRICW::default();
                    // SAFETY: hdc は有効な DC
                    unsafe {
                        let _ = GetTextMetricsW(hdc, &raw mut tm);
                    }
                    tm.tmHeight
                })
                .unwrap_or(0);
            self.height.set(height);
        }
        self.height.get()
    }

    /// 文字を描く。`origin_y` は枠(高さ `box_h`)の上端の y(DC の座標)。文字は枠の縦の真ん中に置く。
    /// `clip` は描いてよい範囲(DC の座標)
    pub fn draw_text(
        &self,
        hdc: HDC,
        (x, origin_y, box_h): (i32, i32, i32),
        text: &str,
        color: Color,
        clip: RECT,
    ) {
        if text.is_empty() {
            return;
        }
        let th = self.text_height(hdc);
        let y = origin_y + (box_h - th) / 2;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let color = COLORREF(color.to_bgr());
        self.with_font(hdc, || {
            // SAFETY: hdc は有効な DC。文字列は呼び出しの間だけ有効
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, color);
                let _ = ExtTextOutW(
                    hdc,
                    x,
                    y,
                    ETO_CLIPPED,
                    Some(&raw const clip),
                    PCWSTR(wide.as_ptr()),
                    wide.len() as u32,
                    None,
                );
            }
        });
    }

    /// 拡張子 `ext` のアイコンを、左上 (x, y)・一辺 `side` の枠に描く。引けなければ描かない
    pub fn draw_file_icon(&self, hdc: HDC, ext: &str, (x, y): (i32, i32), side: i32) {
        // SAFETY: 引数はシステムの寸法の番号だけ
        let (small_px, large_px) =
            unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CXICON)) };
        let large = use_large_icon(side, small_px, large_px);
        let Some(icon) = self.file_icon(ext, large) else {
            return;
        };
        // SAFETY: hdc は有効な DC。アイコンは自分が引いて持っているもの
        unsafe {
            let _ = DrawIconEx(hdc, x, y, icon, side, side, 0, None, DI_NORMAL);
        }
    }

    /// 拡張子から引いたアイコン(同じ拡張子は 1 度だけ引く)
    fn file_icon(&self, ext: &str, large: bool) -> Option<HICON> {
        let key = (ext.to_ascii_lowercase(), large);
        if let Some(found) = self.icons.borrow().get(&key) {
            return *found;
        }
        let icon = query_file_icon(&key.0, large);
        self.icons.borrow_mut().insert(key, icon);
        icon
    }
}

impl Drop for UiGdi {
    fn drop(&mut self) {
        // SAFETY: 自前で作成したフォント。ここで 1 度だけ破棄する
        unsafe {
            if let Some(font) = self.font.take() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
        self.discard_icons();
    }
}

/// フォント名を `LOGFONTW::lfFaceName`(NUL 終端 32 要素)へコピーする。超過分は切り捨てる
pub(crate) fn copy_face(dst: &mut [u16; 32], face: &str) {
    let mut n = 0;
    for unit in face.encode_utf16().take(31) {
        dst[n] = unit;
        n += 1;
    }
    dst[n..].fill(0);
}

/// 大きさ(ポイント)を、DPI `dpi` での `LOGFONTW::lfHeight`(文字の高さ。負の値)にする
fn logfont_height(size_pt: f32, dpi: u32) -> i32 {
    -((f64::from(size_pt) * f64::from(dpi) / 72.0).round() as i32).max(1)
}

/// 指定フォント名のうち利用可能なものを返す: 空白のみではなく、この PC に存在する(`exists` で判定)場合のみトリム後の名前。
/// 存在しない名前は None(GDI の代替フォントに任せず、OS 既定 UI フォントを使う)
fn usable_face(face: &str, exists: impl Fn(&str) -> bool) -> Option<&str> {
    let face = face.trim();
    (!face.is_empty() && exists(face)).then_some(face)
}

/// `EnumFontFamiliesExW` コールバック: 見つかったフォントをカウントし、1 件で停止する
unsafe extern "system" fn count_face(
    _lf: *const LOGFONTW,
    _tm: *const TEXTMETRICW,
    _kind: u32,
    lparam: LPARAM,
) -> i32 {
    // SAFETY: lparam は呼び出し側が渡した、生きている `u32` を指す
    unsafe {
        *(lparam.0 as *mut u32) += 1;
    }
    0
}

/// この PC に `face` というフォントが存在するか調べる(文字セット不問。画面 DC へ問い合わせる)
pub(crate) fn face_exists(face: &str) -> bool {
    let mut lf = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    copy_face(&mut lf.lfFaceName, face);
    let mut found = 0u32;
    // SAFETY: 画面 DC を取得して解放する。コールバックは呼び出し内で完了し、found はその間有効
    unsafe {
        let hdc = GetDC(None);
        EnumFontFamiliesExW(
            hdc,
            &raw const lf,
            Some(count_face),
            LPARAM(&raw mut found as isize),
            0,
        );
        ReleaseDC(None, hdc);
    }
    found > 0
}

/// OS メッセージフォント(名前・サイズの指定があれば差し替え)を表示スケールに応じた DPI で作成する。
/// この PC に存在しない名前は無視する(OS 既定 UI フォントのまま)
fn create_ui_font(scale: f64, face: &str, size_pt: f32, bold: bool) -> Option<HFONT> {
    let dpi = ((96.0 * scale).round() as u32).max(96);
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: ncm は大きさを書いた有効な構造体
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            size_of::<NONCLIENTMETRICSW>() as u32,
            Some((&raw mut ncm).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0).0,
            dpi,
        )
        .ok()?;
        let mut lf = ncm.lfMessageFont;
        if let Some(face) = usable_face(face, face_exists) {
            copy_face(&mut lf.lfFaceName, face);
        }
        if size_pt > 0.0 {
            lf.lfHeight = logfont_height(size_pt, dpi);
        }
        if bold {
            lf.lfWeight = FONT_WEIGHT_BOLD;
        }
        let font = CreateFontIndirectW(&raw const lf);
        (!font.is_invalid()).then_some(font)
    }
}

/// 拡張子 `ext`(ドットなし)に OS が当てているアイコンを引く(ファイルは読まない)。
/// 呼び出し側が `DestroyIcon` で返す
pub(crate) fn query_file_icon(ext: &str, large: bool) -> Option<HICON> {
    let name = to_wide(&format!(".{ext}"));
    let mut info = SHFILEINFOW::default();
    let size = if large {
        SHGFI_LARGEICON
    } else {
        SHGFI_SMALLICON
    };
    // SAFETY: 名前は NUL 終端で呼び出しの間だけ有効。info は大きさを渡した有効な構造体
    unsafe {
        let ok = SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&raw mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_USEFILEATTRIBUTES | size,
        );
        (ok != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
    }
}

thread_local! {
    /// 拡張子(小文字)・大小種別ごとのウィンドウアイコンキャッシュ。
    /// ウィンドウが参照し続けるため解放せずに保持する(拡張子数分のみ)。`UiGdi` のキャッシュとは別管理
    static WINDOW_ICONS: RefCell<HashMap<(String, bool), Option<HICON>>> =
        RefCell::new(HashMap::new());
}

fn window_icon(ext: &str, large: bool) -> Option<HICON> {
    let key = (ext.to_ascii_lowercase(), large);
    WINDOW_ICONS.with(|icons| {
        *icons
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| query_file_icon(&key.0, large))
    })
}

/// `hwnd` のウィンドウアイコン(小・大)を拡張子 `ext` のアイコンへ設定する。取得失敗時は何もしない(false)
pub(crate) fn set_window_file_icon(hwnd: HWND, ext: &str) -> bool {
    let (Some(small), Some(big)) = (window_icon(ext, false), window_icon(ext, true)) else {
        return false;
    };
    // SAFETY: hwnd は自ウィンドウハンドル。アイコンは解放せず保持しているため、ウィンドウが参照し続けて問題ない
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small.0 as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(big.0 as isize)),
        );
    }
    true
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/uifont/tests.rs"]
mod tests;
