//! OS 標準のフォントのダイアログ(`FontDialog`。`ChooseFontW`)。
//! 共通設定のダイアログの「フォント...」のボタンも、同じ `choose_font` を使う。
//!
//! `CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOVERTFONTS`。固定幅に限らない(マス目に描くので桁はそろう)。
//! 下線・色などの「効果」は出さない(`CF_EFFECTS` を付けない)。

use std::ffi::c_void;

use reppuu_lang::{Id, trf};
use reppuu_platform::{FontChoice, FontDialog, NativeWindow, PlatformError, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{DEFAULT_CHARSET, LOGFONTW};
use windows::Win32::UI::Controls::Dialogs::{
    CF_INITTOLOGFONTSTRUCT, CF_NOVERTFONTS, CF_SCREENFONTS, CHOOSEFONTW, ChooseFontW,
    CommDlgExtendedError,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

pub struct WinFontDialog;

/// 96dpi の画面で 1pt = 96/72 px
const POINTS_PER_INCH: f32 = 72.0;
/// `iPointSize` は 1/10 pt の単位
const TENTHS_PER_POINT: f32 = 10.0;
/// DPI が取れないときの値
const DEFAULT_DPI: u32 = 96;
/// `LOGFONTW::lfFaceName` の文字数(終端の NUL を含む)
const FACE_NAME_LEN: usize = 32;

/// 名前を `lfFaceName` に入れる(長すぎる分は捨てる。終端は NUL)
fn set_face_name(lf: &mut LOGFONTW, face: &str) {
    for (slot, unit) in lf
        .lfFaceName
        .iter_mut()
        .zip(face.encode_utf16().take(FACE_NAME_LEN - 1))
    {
        *slot = unit;
    }
}

/// `lfFaceName` から名前を取り出す(NUL まで)
fn face_name(lf: &LOGFONTW) -> String {
    let len = lf
        .lfFaceName
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(FACE_NAME_LEN);
    String::from_utf16_lossy(&lf.lfFaceName[..len])
}

/// フォントダイアログを表示する(`owner` が親)。OK なら選択フォント、キャンセルなら None
pub(crate) fn choose_font(owner: HWND, current: &FontChoice) -> Result<Option<FontChoice>> {
    // SAFETY: owner は自分のウィンドウ
    let dpi = match unsafe { GetDpiForWindow(owner) } {
        0 => DEFAULT_DPI,
        d => d,
    };
    let mut lf = LOGFONTW {
        // 負の値は「文字の高さ」(行間を含まない)で指定する
        lfHeight: -((current.size_pt * dpi as f32 / POINTS_PER_INCH).round() as i32),
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    set_face_name(&mut lf, &current.face);
    let mut cf = CHOOSEFONTW {
        lStructSize: size_of::<CHOOSEFONTW>() as u32,
        hwndOwner: owner,
        lpLogFont: &raw mut lf,
        Flags: CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOVERTFONTS,
        ..Default::default()
    };
    // SAFETY: cf は有効な構造体で、lpLogFont は lf を指す(ダイアログが閉じるまで有効)
    let ok = unsafe { ChooseFontW(&raw mut cf) };
    if !ok.as_bool() {
        // SAFETY: 引数なし。0 はキャンセル
        let code = unsafe { CommDlgExtendedError() };
        return if code.0 == 0 {
            Ok(None)
        } else {
            Err(PlatformError(trf(
                Id::ErrFontDialogShow,
                &[&code.0.to_string()],
            )))
        };
    }
    let size_pt = cf.iPointSize as f32 / TENTHS_PER_POINT;
    let face = face_name(&lf);
    if face.is_empty() || size_pt <= 0.0 {
        return Ok(None);
    }
    Ok(Some(FontChoice { face, size_pt }))
}

impl FontDialog for WinFontDialog {
    fn choose(&self, owner: NativeWindow, current: &FontChoice) -> Result<Option<FontChoice>> {
        choose_font(HWND(owner.0 as *mut c_void), current)
    }
}
