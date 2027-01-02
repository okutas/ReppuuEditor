//! OS コントロール(メニュー・ツールチップ・アウトラインウィンドウ・烈風のダイアログ)のダーク描画用、プロセス内単一の配色(`UiTheme`)。
//! UI スレッドからのみ読み書きする。ダークモード時は `Some(palette)`、OS 標準時は `None`。

use std::cell::RefCell;
use std::ffi::c_void;

use reppuu_platform::{Color, NativeWindow, Palette, UiTheme};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH, HGDIOBJ};
use windows::Win32::UI::WindowsAndMessaging::{
    GCLP_HBRBACKGROUND, GetClassLongPtrW, SetClassLongPtrW,
};

#[derive(Default)]
struct State {
    palette: Option<Palette>,
    /// ウィンドウクラス背景に設定したブラシ(差し替え時に破棄)
    window_brush: Option<HBRUSH>,
    /// 差し替え前のウィンドウクラス背景ブラシ
    original_brush: Option<usize>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// 現在のダークモード配色。OS 標準なら None
pub(crate) fn palette() -> Option<Palette> {
    STATE.with(|s| s.borrow().palette.clone())
}

pub(crate) fn is_dark() -> bool {
    STATE.with(|s| s.borrow().palette.is_some())
}

pub(crate) fn colorref(c: Color) -> COLORREF {
    COLORREF(c.to_bgr())
}

/// 指定色のソリッドブラシを作成する(破棄は呼び出し側の責任)
pub(crate) fn solid_brush(c: Color) -> HBRUSH {
    // SAFETY: 色を渡すだけ
    unsafe { CreateSolidBrush(colorref(c)) }
}

pub struct WinUiTheme;

impl UiTheme for WinUiTheme {
    fn set_dark(&self, palette: Option<&Palette>) {
        STATE.with(|s| s.borrow_mut().palette = palette.cloned());
        // ダークモード中はメニューウィンドウの外枠を自前描画する
        crate::darkmenu::set_frame_hook(palette.is_some());
    }

    fn set_window_background(&self, window: NativeWindow, color: Color) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let hwnd = HWND(window.0 as *mut c_void);
            // SAFETY: hwnd は自分のウィンドウ。クラス背景ブラシを差し替える(古いブラシは直後に破棄する)
            unsafe {
                if s.palette.is_some() {
                    // ダーク時のみ暗いブラシを設定する。初回に元のブラシを退避する
                    if s.original_brush.is_none() {
                        s.original_brush = Some(GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND));
                    }
                    let brush = solid_brush(color);
                    SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush.0 as isize);
                    if let Some(old) = s.window_brush.replace(brush) {
                        let _ = DeleteObject(HGDIOBJ(old.0));
                    }
                } else if let Some(original) = s.original_brush.take() {
                    // ライトに戻すときは元のブラシへ復元する
                    SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, original as isize);
                    if let Some(old) = s.window_brush.take() {
                        let _ = DeleteObject(HGDIOBJ(old.0));
                    }
                }
            }
        });
    }
}
