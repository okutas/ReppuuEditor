//! OS 標準ツールチップ(`Tooltip`)。`TOOLTIPS_CLASS` コントロールを 1 つ作成し、
//! ツール(ホバー領域)を 1 つだけ保持して、対象ボタンに応じて領域とテキストを切り替える。
//!
//! ツールは `TTF_SUBCLASS` で登録し、マウスメッセージ監視と遅延表示をコントロール自身に委ねる。
//! 領域変更直後は新領域内のマウス移動をまだ検知していないため、`TTM_RELAYEVENT` で現在位置を再通知する
//! (再通知しないと、ボタン上で静止したまま表示されない場合がある)。
//! マニフェストで Common Controls 6.0 を有効にしているため、外観は Windows 11 標準となる。

use std::cell::Cell;
use std::ffi::c_void;

use reppuu_lang::{Id, trf};
use reppuu_platform::{NativeWindow, PlatformError, Rect, Result, Tooltip};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::{
    ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, SetWindowTheme, TOOLTIPS_CLASS,
    TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_POP, TTM_RELAYEVENT, TTM_SETMAXTIPWIDTH,
    TTM_SETTIPBKCOLOR, TTM_SETTIPTEXTCOLOR, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX,
    TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, GetCursorPos, MSG, SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_MOUSEMOVE, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::darkui;
use crate::wide::to_wide;

/// ツールの識別(ツールは 1 つだけ)
const TOOL_ID: usize = 1;
/// ツールチップの最大の幅(物理ピクセル)。改行の所でだけ折れ、長いパスは折れない大きさ
const MAX_TIP_WIDTH: isize = 4096;

/// 改行を CRLF に正規化する(コントロール側で複数行折り返しさせるため)
fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

pub struct WinTooltip {
    /// 関連付け先ウィンドウとツールチップコントロール(未設定時は 0)
    owner: Cell<isize>,
    tip: Cell<isize>,
}

impl WinTooltip {
    pub fn new() -> Self {
        Self {
            owner: Cell::new(0),
            tip: Cell::new(0),
        }
    }

    fn hwnds(&self) -> Option<(HWND, HWND)> {
        let (owner, tip) = (self.owner.get(), self.tip.get());
        (owner != 0 && tip != 0).then_some((HWND(owner as *mut c_void), HWND(tip as *mut c_void)))
    }
}

fn to_rect(r: Rect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

/// ツール情報。`text` は呼び出し中のみ有効(コントロール側がコピーする)
fn tool_info(owner: HWND, rect: RECT, text: *mut u16) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS,
        hwnd: owner,
        uId: TOOL_ID,
        rect,
        lpszText: PWSTR(text),
        ..Default::default()
    }
}

/// コントロールへメッセージを送信する(`info` は呼び出し中のみ有効)
fn send_tool(tip: HWND, msg: u32, info: &TTTOOLINFOW) {
    // SAFETY: 自前で作成したコントロール。lParam は有効な TTTOOLINFOW を指す
    unsafe {
        SendMessageW(
            tip,
            msg,
            Some(WPARAM(0)),
            Some(LPARAM(std::ptr::from_ref(info) as isize)),
        );
    }
}

impl Tooltip for WinTooltip {
    fn attach(&self, window: NativeWindow) -> Result<()> {
        let owner = HWND(window.0 as *mut c_void);
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        // SAFETY: init は有効な構造体
        let _ = unsafe { InitCommonControlsEx(&raw const init) };
        // SAFETY: owner は自ウィンドウ。作成したツールチップは親ウィンドウ破棄時に同時破棄される
        let tip = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_TOPMOST.0),
                TOOLTIPS_CLASS,
                windows::core::PCWSTR::null(),
                WINDOW_STYLE(WS_POPUP.0 | TTS_NOPREFIX | TTS_ALWAYSTIP),
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                Some(owner),
                None,
                None,
                None,
            )
        }
        .map_err(|e| PlatformError(trf(Id::ErrTooltipCreate, &[&e.message().to_string()])))?;
        // 範囲が空のツールを付けておく(`show` で範囲と文字列を決める)
        let mut empty = [0u16];
        let info = tool_info(owner, RECT::default(), empty.as_mut_ptr());
        send_tool(tip, TTM_ADDTOOLW, &info);
        // 最大幅を指定すると改行位置で複数行表示になる(未指定だと 1 行)。長いパスを折り返さない十分な幅にする
        // SAFETY: 自前で作成したコントロール
        unsafe {
            SendMessageW(
                tip,
                TTM_SETMAXTIPWIDTH,
                Some(WPARAM(0)),
                Some(LPARAM(MAX_TIP_WIDTH)),
            );
        }
        self.owner.set(window.0);
        self.tip.set(tip.0 as isize);
        self.apply_theme();
        Ok(())
    }

    fn apply_theme(&self) {
        let Some((_, tip)) = self.hwnds() else {
            return;
        };
        // ダーク時は暗いテーマを適用し、ライト時は OS 既定テーマへ戻す。
        // テーマが効かない環境(クラシック外観等)に備えて背景色・文字色も明示設定する
        let pal = darkui::palette();
        // SAFETY: 自前で作成したコントロール。テーマ名は NUL 終端で呼び出し中のみ有効
        unsafe {
            match &pal {
                Some(p) => {
                    let _ = SetWindowTheme(tip, w!("DarkMode_Explorer"), PCWSTR::null());
                    SendMessageW(
                        tip,
                        TTM_SETTIPBKCOLOR,
                        Some(WPARAM(darkui::colorref(p.menu.bg).0 as usize)),
                        Some(LPARAM(0)),
                    );
                    SendMessageW(
                        tip,
                        TTM_SETTIPTEXTCOLOR,
                        Some(WPARAM(darkui::colorref(p.menu.fg).0 as usize)),
                        Some(LPARAM(0)),
                    );
                }
                None => {
                    let _ = SetWindowTheme(tip, PCWSTR::null(), PCWSTR::null());
                }
            }
        }
    }

    fn show(&self, text: &str, area: Rect) {
        let Some((owner, tip)) = self.hwnds() else {
            return;
        };
        // 出ているものは、いったん消す(前のボタンの文字列を残さない)
        self.hide();
        let mut wide = to_wide(&to_crlf(text));
        let info = tool_info(owner, to_rect(area), wide.as_mut_ptr());
        send_tool(tip, TTM_NEWTOOLRECTW, &info);
        send_tool(tip, TTM_UPDATETIPTEXTW, &info);
        // 現在カーソル位置を再通知する(新領域内なら遅延後に表示される)
        let mut pt = POINT::default();
        // SAFETY: pt は有効な構造体、owner は自ウィンドウ
        let ok = unsafe {
            GetCursorPos(&raw mut pt).is_ok() && ScreenToClient(owner, &raw mut pt).as_bool()
        };
        if ok {
            let msg = MSG {
                hwnd: owner,
                message: WM_MOUSEMOVE,
                wParam: WPARAM(0),
                lParam: LPARAM(((pt.y as isize & 0xFFFF) << 16) | (pt.x as isize & 0xFFFF)),
                ..Default::default()
            };
            // SAFETY: 自前で作成したコントロール。lParam は有効な MSG を指す
            unsafe {
                SendMessageW(
                    tip,
                    TTM_RELAYEVENT,
                    Some(WPARAM(0)),
                    Some(LPARAM(&raw const msg as isize)),
                );
            }
        }
    }

    fn hide(&self) {
        let Some((owner, tip)) = self.hwnds() else {
            return;
        };
        // 範囲を空にして、出ているものを消す
        let mut empty = [0u16];
        let info = tool_info(owner, RECT::default(), empty.as_mut_ptr());
        send_tool(tip, TTM_NEWTOOLRECTW, &info);
        // SAFETY: 自前で作成したコントロール
        unsafe {
            SendMessageW(tip, TTM_POP, Some(WPARAM(0)), Some(LPARAM(0)));
        }
    }
}
