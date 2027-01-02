//! 烈風のダイアログのタイトルバーを暗くする(ウィンドウ属性 `DWMWA_USE_IMMERSIVE_DARK_MODE`)。

use std::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

/// ウィンドウのタイトルバーを暗く(`true`)、または明るく(`false`)する。非対応の OS では何も起きない
pub(crate) fn set_immersive_dark(hwnd: HWND, dark: bool) {
    let value: i32 = i32::from(dark);
    // SAFETY: hwnd は有効なウィンドウ。値は 4 バイト整数
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const value).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
    }
}
