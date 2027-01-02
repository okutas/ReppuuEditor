//! OS の設定の読み取りと、メッセージボックス

use std::ffi::c_void;

use reppuu_lang::{Id, tr};
use reppuu_platform::{
    FontChoice, MainWindowOps, MessageBox, MessageButtons, MessageKind, MessageResult,
    MouseCapture, NativeWindow, PlatformError, Result, SystemSettings,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, POINT, RECT};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::{
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED, DwmGetWindowAttribute,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    RDW_NOINTERNALPAINT, RDW_VALIDATE, RedrawWindow, ScreenToClient,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetDoubleClickTime, ReleaseCapture, SetCapture, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CASCADE_WINDOWS_HOW, CascadeWindows, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GetAncestor,
    GetCaretBlinkTime, GetMenu, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
    HWND_NOTOPMOST, HWND_TOPMOST, IDCANCEL, IDNO, IDOK, IDYES, IsIconic, IsWindowVisible, IsZoomed,
    MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_OKCANCEL,
    MB_SETFOREGROUND, MB_YESNO, MB_YESNOCANCEL, MDITILE_HORIZONTAL, MDITILE_VERTICAL,
    MESSAGEBOX_STYLE, MessageBoxW, NONCLIENTMETRICSW, SM_CXDRAG, SM_CXICON, SM_CXSMICON, SM_CYDRAG,
    SPI_GETNONCLIENTMETRICS, SPI_GETWHEELSCROLLLINES, SPI_GETWORKAREA, SW_HIDE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow,
    SetWindowPlacement, SetWindowPos, ShowWindow, SystemParametersInfoW, TileWindows,
    WINDOW_EX_STYLE, WINDOW_STYLE, WINDOWPLACEMENT, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW,
    WindowFromPoint,
};
use windows::core::{PCWSTR, w};

use crate::wide::to_wide;

/// ホイールの既定の行数(OS の設定が読めないとき)
const DEFAULT_WHEEL_LINES: u32 = 3;

pub struct WinSettings;

impl SystemSettings for WinSettings {
    fn wheel_scroll_lines(&self) -> u32 {
        let mut lines = DEFAULT_WHEEL_LINES;
        // SAFETY: pvParam は u32 を指す(SPI_GETWHEELSCROLLLINES の出力先)
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&raw mut lines).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() {
            lines
        } else {
            DEFAULT_WHEEL_LINES
        }
    }

    fn caret_blink_ms(&self) -> Option<u32> {
        // SAFETY: 引数なし
        let ms = unsafe { GetCaretBlinkTime() };
        // 0 は取得に失敗、INFINITE は点滅しない設定
        (ms != 0 && ms != u32::MAX).then_some(ms)
    }

    fn double_click_ms(&self) -> u32 {
        // SAFETY: 引数なし
        unsafe { GetDoubleClickTime() }
    }

    fn window_icon_sizes(&self, scale: f64) -> (u32, u32) {
        window_icon_sizes(scale)
    }

    fn ui_language_is_japanese(&self) -> bool {
        // SAFETY: 引数なし
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        // 言語 ID の下位 10 ビットが主言語
        lang_id & PRIMARY_LANGUAGE_MASK == PRIMARY_LANGUAGE_JAPANESE
    }

    fn prefers_dark(&self) -> Option<bool> {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: 出力先は u32 とその大きさ。読むだけで、書き込まない
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast::<c_void>()),
                Some(&raw mut size),
            )
        };
        (status == ERROR_SUCCESS).then_some(value == 0)
    }

    fn drag_threshold(&self, scale: f64) -> (u32, u32) {
        let dpi = (scale * 96.0).round().max(96.0) as u32;
        // SAFETY: 引数は値だけ
        let (w, h) = unsafe {
            (
                GetSystemMetricsForDpi(SM_CXDRAG, dpi),
                GetSystemMetricsForDpi(SM_CYDRAG, dpi),
            )
        };
        (w.max(1) as u32, h.max(1) as u32)
    }

    fn local_clock(&self) -> String {
        // SAFETY: 引数なしで SYSTEMTIME を返すだけ
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }

    fn ui_font(&self) -> Option<FontChoice> {
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        // SAFETY: ncm は大きさを書いた有効な構造体。システムの DPI を読むだけ
        let dpi = unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                size_of::<NONCLIENTMETRICSW>() as u32,
                Some((&raw mut ncm).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .ok()?;
            GetDpiForSystem().max(96)
        };
        let lf = ncm.lfMessageFont;
        let end = lf.lfFaceName.iter().position(|&u| u == 0).unwrap_or(32);
        let face = String::from_utf16_lossy(&lf.lfFaceName[..end]);
        (!face.is_empty()).then(|| FontChoice {
            face,
            size_pt: ui_font_size_pt(lf.lfHeight, dpi),
        })
    }
}

/// `LOGFONTW::lfHeight`(負の値は文字の高さ)と DPI から、ポイントの大きさ(0.5 ポイント単位に丸める)
fn ui_font_size_pt(height: i32, dpi: u32) -> f32 {
    let pt = f64::from(height.unsigned_abs()) * 72.0 / f64::from(dpi.max(1));
    ((pt * 2.0).round() / 2.0) as f32
}

/// 言語 ID から主言語を取り出すマスクと、日本語の主言語(`LANG_JAPANESE`)
const PRIMARY_LANGUAGE_MASK: u16 = 0x3FF;
const PRIMARY_LANGUAGE_JAPANESE: u16 = 0x11;

pub struct WinMouseCapture;

impl MouseCapture for WinMouseCapture {
    fn capture(&self, window: NativeWindow) {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe {
            SetCapture(HWND(window.0 as *mut c_void));
        }
    }

    fn release(&self) {
        // SAFETY: 引数なし
        unsafe {
            let _ = ReleaseCapture();
        }
    }
}

/// メインウィンドウ操作(前面化、有効・無効の切り替え等)
pub struct WinMainWindowOps;

impl MainWindowOps for WinMainWindowOps {
    fn bring_to_front(&self, window: NativeWindow) {
        let hwnd = HWND(window.0 as *mut c_void);
        // SAFETY: 自分のウィンドウのハンドル。前に出せなかったとき(OS の制限)は、何もしない
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    fn set_enabled(&self, window: NativeWindow, enabled: bool) {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe {
            let _ = EnableWindow(HWND(window.0 as *mut c_void), enabled);
        }
    }

    fn validate_window(&self, window: NativeWindow) {
        // SAFETY: 自ウィンドウハンドル。範囲 None は全体。更新リージョンと内部再描画フラグの両方を検証済みにする
        unsafe {
            let _ = RedrawWindow(
                Some(HWND(window.0 as *mut c_void)),
                None,
                None,
                RDW_VALIDATE | RDW_NOINTERNALPAINT,
            );
        }
    }

    fn set_topmost(&self, window: NativeWindow, topmost: bool) {
        let after = if topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        // SAFETY: 自分のウィンドウのハンドル。位置・大きさは変えず、前に出さない
        unsafe {
            let _ = SetWindowPos(
                HWND(window.0 as *mut c_void),
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn cascade(&self, windows: &[NativeWindow], reference: NativeWindow) {
        let kids = arrangeable(windows);
        if kids.is_empty() {
            return;
        }
        let work = work_area(hwnd_of(reference));
        // SAFETY: kids は自ウィンドウハンドル群。親なしはデスクトップ上のウィンドウを並べる
        unsafe {
            CascadeWindows(
                None,
                CASCADE_WINDOWS_HOW(0),
                work.as_ref().map(std::ptr::from_ref),
                Some(&kids),
            );
        }
    }

    fn tile(&self, windows: &[NativeWindow], reference: NativeWindow, stacked: bool) {
        let kids = arrangeable(windows);
        if kids.is_empty() {
            return;
        }
        let work = work_area(hwnd_of(reference));
        let how = if stacked {
            MDITILE_HORIZONTAL
        } else {
            MDITILE_VERTICAL
        };
        // SAFETY: kids は自ウィンドウハンドル群。親なしはデスクトップ上のウィンドウを並べる
        unsafe {
            TileWindows(
                None,
                how,
                work.as_ref().map(std::ptr::from_ref),
                Some(&kids),
            );
        }
    }

    fn maximize_vertically(&self, window: NativeWindow) {
        let hwnd = hwnd_of(window);
        restore_if_zoomed(hwnd);
        let (Some(rect), Some(work)) = (window_rect(hwnd), work_area(hwnd)) else {
            return;
        };
        // SAFETY: 自分のウィンドウのハンドル。横の位置と幅はそのまま
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                work.top,
                rect.right - rect.left,
                work.bottom - work.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn maximize_horizontally(&self, window: NativeWindow) {
        let hwnd = hwnd_of(window);
        restore_if_zoomed(hwnd);
        let (Some(rect), Some(work)) = (window_rect(hwnd), work_area(hwnd)) else {
            return;
        };
        // SAFETY: 自分のウィンドウのハンドル。縦の位置と高さはそのまま
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                work.left,
                rect.top,
                work.right - work.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn place_side_by_side(&self, left: NativeWindow, right: NativeWindow) {
        let (hl, hr) = (hwnd_of(left), hwnd_of(right));
        let Some(work) = work_area(hl) else {
            return;
        };
        let (left_half, right_half) = halves(work);
        for (hwnd, target) in [(hl, left_half), (hr, right_half)] {
            // 最小化・最大化は解いてから置く
            // SAFETY: 自分のウィンドウのハンドル
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
            }
            restore_if_zoomed(hwnd);
            place_visible_frame(hwnd, target);
        }
    }

    fn minimize(&self, window: NativeWindow) {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe {
            let _ = ShowWindow(hwnd_of(window), SW_MINIMIZE);
        }
    }

    fn apply_ime(&self, window: NativeWindow, plan: reppuu_platform::ImePlan) {
        crate::imestate::apply_ime(hwnd_of(window), plan);
    }

    fn ime_open(&self, window: NativeWindow) -> bool {
        crate::imestate::is_ime_open(hwnd_of(window))
    }

    fn set_window_file_icon(&self, window: NativeWindow, ext: &str) -> bool {
        crate::uifont::set_window_file_icon(hwnd_of(window), ext)
    }

    fn restored_inner_size(&self, window: NativeWindow) -> Option<(u32, u32)> {
        let hwnd = hwnd_of(window);
        // SAFETY: 自分のウィンドウのハンドル。placement は大きさを書いて渡す書き込み先
        let (iconic, placement, style, ex_style, has_menu, dpi) = unsafe {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(hwnd, &raw mut placement).ok()?;
            (
                IsIconic(hwnd).as_bool(),
                placement,
                GetWindowLongPtrW(hwnd, GWL_STYLE),
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
                !GetMenu(hwnd).is_invalid(),
                GetDpiForWindow(hwnd),
            )
        };
        if iconic || dpi == 0 {
            return None;
        }
        // 外側(元に戻したときの矩形)から、枠・タイトル・メニューバーの分を引く
        let (frame_w, frame_h) = frame_overhead(
            WINDOW_STYLE(style as u32),
            WINDOW_EX_STYLE(ex_style as u32),
            has_menu,
            dpi,
        )?;
        let normal = placement.rcNormalPosition;
        positive_size(
            normal.right - normal.left - frame_w,
            normal.bottom - normal.top - frame_h,
        )
    }

    fn is_visible(&self, window: NativeWindow) -> bool {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe { IsWindowVisible(hwnd_of(window)) }.as_bool()
    }

    fn hide(&self, window: NativeWindow) {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe {
            let _ = ShowWindow(hwnd_of(window), SW_HIDE);
        }
    }

    fn show_inactive(&self, window: NativeWindow) {
        let hwnd = hwnd_of(window);
        // SAFETY: 自ウィンドウハンドル。最大化・最小化状態はコピー元のまま維持する
        unsafe {
            let cmd = if IsZoomed(hwnd).as_bool() {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNOACTIVATE
            };
            let _ = ShowWindow(hwnd, cmd);
        }
    }

    fn is_minimized(&self, window: NativeWindow) -> bool {
        // SAFETY: 自分のウィンドウのハンドル
        unsafe { IsIconic(hwnd_of(window)) }.as_bool()
    }

    fn copy_frame(&self, from: NativeWindow, to: NativeWindow) {
        let (src, dst) = (hwnd_of(from), hwnd_of(to));
        let Some(outer) = window_rect(src) else {
            return;
        };
        // SAFETY: どちらも自分のウィンドウのハンドル。placement は大きさを書いて渡す書き込み先
        unsafe {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(src, &raw mut placement).is_err() {
                return;
            }
            let zoomed = IsZoomed(src).as_bool();
            let visible = IsWindowVisible(dst).as_bool();
            if zoomed || IsZoomed(dst).as_bool() {
                // 最大化の状態を変えるには、表示の命令が要る(隠したままでは変えられない)。
                // 見える状態で変えるので、呼び出し側が、このあと前に出す
                placement.showCmd = if zoomed {
                    SW_SHOWMAXIMIZED.0 as u32
                } else {
                    SW_SHOWNOACTIVATE.0 as u32
                };
                let _ = SetWindowPlacement(dst, &raw const placement);
                if !zoomed {
                    // 元が最大化でないとき(スナップで寄せた形を含む)は、見えている外側の矩形に合わせる
                    let _ = SetWindowPos(
                        dst,
                        None,
                        outer.left,
                        outer.top,
                        outer.right - outer.left,
                        outer.bottom - outer.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                return;
            }
            // 元に戻したときの位置と大きさを入れ(隠したまま。見えているときは今の状態のまま)、見えている枠を外側の矩形で合わせる
            if !visible {
                placement.showCmd = SW_HIDE.0 as u32;
                let _ = SetWindowPlacement(dst, &raw const placement);
            }
            let _ = SetWindowPos(
                dst,
                None,
                outer.left,
                outer.top,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn window_at(&self, x: i32, y: i32) -> Option<(NativeWindow, i32, i32)> {
        let mut point = POINT { x, y };
        // SAFETY: 画面の座標を渡すだけ。point は書き込み先
        unsafe {
            let hit = WindowFromPoint(point);
            if hit.is_invalid() {
                return None;
            }
            let root = GetAncestor(hit, GA_ROOT);
            if root.is_invalid() || !ScreenToClient(root, &raw mut point).as_bool() {
                return None;
            }
            Some((NativeWindow(root.0 as isize), point.x, point.y))
        }
    }

    fn client_to_screen(&self, window: NativeWindow, x: i32, y: i32) -> (i32, i32) {
        let mut point = POINT { x, y };
        // SAFETY: 自分のウィンドウのハンドル。point は書き込み先
        if unsafe { ClientToScreen(hwnd_of(window), &raw mut point) }.as_bool() {
            (point.x, point.y)
        } else {
            (x, y)
        }
    }

    fn place_client_at(&self, window: NativeWindow, x: i32, y: i32) {
        let hwnd = hwnd_of(window);
        // SAFETY: 自分のウィンドウのハンドル。placement は大きさを書いて渡す書き込み先
        unsafe {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &raw mut placement).is_err() {
                return;
            }
            let dpi = GetDpiForWindow(hwnd);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & !WS_MAXIMIZE.0;
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            // 外側の左上から内側の左上までの、枠・タイトル・メニューバーの分
            let mut nc = RECT::default();
            if dpi == 0
                || AdjustWindowRectExForDpi(
                    &raw mut nc,
                    WINDOW_STYLE(style),
                    !GetMenu(hwnd).is_invalid(),
                    WINDOW_EX_STYLE(ex_style),
                    dpi,
                )
                .is_err()
            {
                nc = RECT::default();
            }
            let normal = placement.rcNormalPosition;
            let (w, h) = (normal.right - normal.left, normal.bottom - normal.top);
            let (left, top) = (x + nc.left, y + nc.top);
            placement.rcNormalPosition = RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            };
            placement.showCmd = SW_SHOWNORMAL.0 as u32;
            let _ = SetWindowPlacement(hwnd, &raw const placement);
        }
    }

    fn set_outer_rect(
        &self,
        window: NativeWindow,
        position: (Option<i32>, Option<i32>),
        size: (Option<u32>, Option<u32>),
    ) {
        let hwnd = hwnd_of(window);
        // 指定の無い値は、今の外側の矩形のまま
        let Some(now) = window_rect(hwnd) else {
            return;
        };
        let left = position.0.unwrap_or(now.left);
        let top = position.1.unwrap_or(now.top);
        let width = size.0.map_or(now.right - now.left, |w| {
            i32::try_from(w).unwrap_or(i32::MAX)
        });
        let height = size.1.map_or(now.bottom - now.top, |h| {
            i32::try_from(h).unwrap_or(i32::MAX)
        });
        // SAFETY: 自分のウィンドウのハンドル。前に出さず、重なりの順も変えない
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                left,
                top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn set_transitions_disabled(&self, window: NativeWindow, disabled: bool) {
        let value: i32 = i32::from(disabled);
        // SAFETY: 自分のウィンドウのハンドル。値は 4 バイトの整数
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd_of(window),
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const value).cast::<c_void>(),
                size_of::<i32>() as u32,
            );
        }
    }

    fn monitor_work_areas(&self) -> Vec<reppuu_platform::Rect> {
        use windows::Win32::Foundation::{LPARAM, TRUE};
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};

        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            data: LPARAM,
        ) -> windows::core::BOOL {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: data は呼び出し元の Vec を指し、列挙の間だけ有効。info は書き込み先
            unsafe {
                if GetMonitorInfoW(monitor, &raw mut info).as_bool() {
                    let list = &mut *(data.0 as *mut Vec<reppuu_platform::Rect>);
                    let w = info.rcWork;
                    list.push(reppuu_platform::Rect::new(
                        w.left,
                        w.top,
                        w.right - w.left,
                        w.bottom - w.top,
                    ));
                }
            }
            TRUE
        }

        let mut list: Vec<reppuu_platform::Rect> = Vec::new();
        // SAFETY: コールバックは列挙の間だけ呼ばれ、list はその間生きている
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut list as isize));
        }
        list
    }

    fn primary_inner_limit(&self, scale: f64) -> Option<(u32, u32)> {
        let mut work = RECT::default();
        // SAFETY: pvParam は RECT を指す(SPI_GETWORKAREA の出力先)
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()?;
        let dpi = (scale * f64::from(STANDARD_DPI)).round() as u32;
        let (frame_w, frame_h) =
            frame_overhead(WS_OVERLAPPEDWINDOW, WINDOW_EX_STYLE(0), true, dpi)?;
        positive_size(
            work.right - work.left - frame_w,
            work.bottom - work.top - frame_h,
        )
    }
}

/// 表示スケール 100% の DPI
const STANDARD_DPI: u32 = 96;

/// 幅・高さがどちらも正なら、その大きさ
fn positive_size(w: i32, h: i32) -> Option<(u32, u32)> {
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

/// 内側の大きさに足すと外側の大きさになる、枠・タイトル・メニューバーの分(物理ピクセル。幅・高さ。メニューバーは 1 段として)
fn frame_overhead(
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    has_menu: bool,
    dpi: u32,
) -> Option<(i32, i32)> {
    let mut rect = RECT::default();
    // SAFETY: rect は書き込み先
    unsafe { AdjustWindowRectExForDpi(&raw mut rect, style, has_menu, ex_style, dpi) }.ok()?;
    Some((rect.right - rect.left, rect.bottom - rect.top))
}

fn hwnd_of(window: NativeWindow) -> HWND {
    HWND(window.0 as *mut c_void)
}

/// ウィンドウの外側の矩形(画面の座標)
fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: 自分のウィンドウのハンドル。rect は書き込み先
    unsafe { GetWindowRect(hwnd, &raw mut rect) }
        .ok()
        .map(|()| rect)
}

/// 見えている枠の矩形(影など、見えない枠を除く。画面の座標)
fn visible_frame(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: 自分のウィンドウのハンドル。rect は書き込み先(大きさを渡す)
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut rect).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()
    .map(|()| rect)
}

/// 見えている枠が `target` になるようにウィンドウを置く(見えない枠の分は外側へ広げる。取れなければ外側の矩形を `target` にする)
fn place_visible_frame(hwnd: HWND, target: RECT) {
    let insets = match (window_rect(hwnd), visible_frame(hwnd)) {
        (Some(outer), Some(vis)) => Insets {
            left: vis.left - outer.left,
            top: vis.top - outer.top,
            right: outer.right - vis.right,
            bottom: outer.bottom - vis.bottom,
        },
        _ => Insets::default(),
    };
    let (x, y, w, h) = outer_for_visible(target, insets);
    // SAFETY: 自分のウィンドウのハンドル
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// 外側の矩形と見えている枠の矩形の差(見えない枠。影など)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Insets {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// 作業領域 `work` の左半分と右半分。幅が奇数のときは、右半分が 1 だけ広い(左は幅の半分を切り捨てた幅)
fn halves(work: RECT) -> (RECT, RECT) {
    let mid = work.left + (work.right - work.left) / 2;
    (RECT { right: mid, ..work }, RECT { left: mid, ..work })
}

/// 見えている枠が `target` になるように、`SetWindowPos` に渡す外側の矩形 (x, y, 幅, 高さ)。見えない枠の分だけ外へ広げる
fn outer_for_visible(target: RECT, insets: Insets) -> (i32, i32, i32, i32) {
    (
        target.left - insets.left,
        target.top - insets.top,
        target.right - target.left + insets.left + insets.right,
        target.bottom - target.top + insets.top + insets.bottom,
    )
}

/// そのウィンドウがある画面(いちばん近い画面)の作業領域
fn work_area(hwnd: HWND) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: hwnd は自分のウィンドウのハンドル。info は大きさを書いて渡す
    let ok = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &raw mut info)
    };
    ok.as_bool().then_some(info.rcWork)
}

/// 最大化していれば、元に戻す
fn restore_if_zoomed(hwnd: HWND) {
    // SAFETY: 自分のウィンドウのハンドル
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
}

/// 並べる対象のウィンドウ: 最小化していないもの(最大化していれば、元に戻す)
fn arrangeable(windows: &[NativeWindow]) -> Vec<HWND> {
    windows
        .iter()
        .map(|w| hwnd_of(*w))
        // SAFETY: 自分のウィンドウのハンドル
        .filter(|h| !unsafe { IsIconic(*h) }.as_bool())
        .inspect(|h| restore_if_zoomed(*h))
        .collect()
}

pub struct WinMessageBox;

impl MessageBox for WinMessageBox {
    fn show(
        &self,
        owner: NativeWindow,
        kind: MessageKind,
        buttons: MessageButtons,
        title: &str,
        message: &str,
    ) -> Result<MessageResult> {
        let icon = match kind {
            MessageKind::Info => MB_ICONINFORMATION,
            MessageKind::Question => MB_ICONQUESTION,
            MessageKind::Error => MB_ICONERROR,
        };
        let button = match buttons {
            MessageButtons::Ok => MB_OK,
            MessageButtons::OkCancel => MB_OKCANCEL,
            MessageButtons::OkCancelDefaultCancel => {
                MESSAGEBOX_STYLE(MB_OKCANCEL.0 | MB_DEFBUTTON2.0)
            }
            MessageButtons::YesNo => MB_YESNO,
            MessageButtons::YesNoDefaultNo => MESSAGEBOX_STYLE(MB_YESNO.0 | MB_DEFBUTTON2.0),
            MessageButtons::YesNoCancel => MB_YESNOCANCEL,
        };
        let (title, message) = (to_wide(title), to_wide(message));
        // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効
        let id = unsafe {
            MessageBoxW(
                Some(HWND(owner.0 as *mut c_void)),
                PCWSTR(message.as_ptr()),
                PCWSTR(title.as_ptr()),
                MESSAGEBOX_STYLE(icon.0 | button.0 | MB_SETFOREGROUND.0),
            )
        };
        match id {
            x if x == IDOK => Ok(MessageResult::Ok),
            x if x == IDYES => Ok(MessageResult::Yes),
            x if x == IDNO => Ok(MessageResult::No),
            x if x == IDCANCEL => Ok(MessageResult::Cancel),
            _ => Err(PlatformError(tr(Id::ErrMessageBox).into())),
        }
    }

    fn beep(&self) {
        // SAFETY: 引数は音の種類だけ
        unsafe {
            let _ = MessageBeep(MB_OK);
        }
    }
}

/// ウィンドウのアイコンサイズ(小 = タイトルバー、大 = タスクバー・Alt+Tab)。
/// 表示スケール `scale`(1.0 = 100%)に応じた OS の値(SM_CXSMICON、SM_CXICON)
fn window_icon_sizes(scale: f64) -> (u32, u32) {
    let dpi = (96.0 * scale).round().max(96.0) as u32;
    // SAFETY: 引数は定数と DPI だけ
    let (small, big) = unsafe {
        (
            GetSystemMetricsForDpi(SM_CXSMICON, dpi),
            GetSystemMetricsForDpi(SM_CXICON, dpi),
        )
    };
    let fix = |v: i32, default: u32| if v > 0 { v as u32 } else { default };
    (fix(small, 16), fix(big, 32))
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/system/tests.rs"]
mod tests;
