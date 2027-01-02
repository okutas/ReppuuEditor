//! アウトラインウィンドウのドッキング機能(`outline_window` サブモジュール)。
//!
//! ドッキング状態は同一ウィンドウの親とスタイルを切り替えて実現する(フローティング: オーナー付きトップレベルウィンドウ、
//! ドッキング: 主ウィンドウの子ウィンドウ)。内部コントロール(ツリー・一覧・テキスト)はそのまま使い回し、
//! ウィンドウ種別・親・配置・タイトル帯描画のみを切り替える。
//! タイトル帯は自前描画する(更新・[▼]・[×] ボタン、ホバー色、ツールチップ、コンテキストメニュー、ドラッグ分離)。
//! フローティング時のドラッグ(OS の移動ループ)中は app イベントが滞留するため、事前配布済みの
//! ドッキング可能領域(`DockRanges`)を使ってウィンドウ側のみで判定する。プレビューはマウス透過の半透明ウィンドウ。

use std::cell::Cell;

use reppuu_platform::{
    DOCK_PREVIEW_ALPHA, DockCommand, DockPlace, DockedLayout, Palette, Tooltip,
    float_menu_button_rect, float_rect_at,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DrawTextW, EndPaint, FillRect, HDC, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWL_STYLE,
    GetSystemMetrics, GetWindowTextW, HWND_TOP, LWA_ALPHA, MENU_ITEM_FLAGS, MF_CHECKED,
    RegisterClassExW, SM_CXDRAG, SM_CYDRAG, SWP_FRAMECHANGED, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetParent, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TRACK_POPUP_MENU_FLAGS, WM_ERASEBKGND, WNDCLASSEXW,
};
use windows::core::PCWSTR;

use super::*;

/// 最前面(`SetWindowPos` の挿入位置)
const HWND_TOPMOST: HWND = HWND(-1isize as *mut c_void);

/// フローティング時の [▼] ボタン ID
pub(super) const ID_DOCK_MENU: i32 = 107;
/// 「ウィンドウの位置」メニューの項目 ID
const MENU_LEFT: usize = 201;
const MENU_RIGHT: usize = 202;
const MENU_TOP: usize = 203;
const MENU_BOTTOM: usize = 204;
const MENU_FLOAT: usize = 205;
const MENU_NODOCK: usize = 206;
const MENU_SYNC: usize = 207;
const MENU_INHERIT_COMMON: usize = 208;
const MENU_INHERIT_TYPE: usize = 209;
const MENU_UNIFY: usize = 210;
const MENU_REMEMBER: usize = 211;
/// タイトル帯コンテキストメニューの項目 ID
const BAND_UPDATE: usize = 221;
const BAND_COPY: usize = 222;
const BAND_CLOSE: usize = 223;
const BAND_SETTINGS: usize = 224;
/// タイトル帯ボタンのインデックス(左から)
const BTN_UPDATE: usize = 0;
const BTN_MENU: usize = 1;
const BTN_CLOSE: usize = 2;
/// ボタン記号(記号フォントに含まれる文字を使用)
const GLYPHS: [&str; 3] = ["\u{21BB}", "\u{25BC}", "\u{00D7}"];
/// ドッキングプレビューウィンドウのクラス名
const PREVIEW_CLASS: &str = "ReppuuDockPreview";

static PREVIEW_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// ドッキングプレビューウィンドウ(未作成時は 0)
    static PREVIEW: Cell<isize> = const { Cell::new(0) };
    /// プレビュー表示色(BGR)
    static PREVIEW_COLOR: Cell<u32> = const { Cell::new(0) };
}

/// タイトル帯ドラッグの状態
#[derive(Clone, Copy)]
pub(super) struct BandDrag {
    /// 押下開始位置(スクリーン座標)
    start: POINT,
    /// ドラッグ開始済み(プレビュー表示中)
    active: bool,
}

// ---- 座標 ----

fn owner_origin(owner: HWND) -> POINT {
    let mut p = POINT::default();
    // SAFETY: owner は主ウィンドウ
    unsafe {
        let _ = ClientToScreen(owner, &raw mut p);
    }
    p
}

/// オーナーのクライアント座標の矩形をスクリーン座標へ変換する
fn to_screen(owner: HWND, r: Rect) -> Rect {
    let o = owner_origin(owner);
    Rect::new(r.x + o.x, r.y + o.y, r.w, r.h)
}

/// カーソル位置(スクリーン座標)
fn cursor() -> Option<POINT> {
    let mut p = POINT::default();
    // SAFETY: p は有効な構造体
    unsafe { GetCursorPos(&raw mut p) }.ok().map(|()| p)
}

/// スクリーン座標の点をオーナークライアント座標へ変換する
fn in_owner(owner: HWND, p: POINT) -> (i32, i32) {
    let o = owner_origin(owner);
    (p.x - o.x, p.y - o.y)
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        let _ = GetClientRect(hwnd, &raw mut rc);
    }
    (rc.right - rc.left, rc.bottom - rc.top)
}

// ---- ドッキング・ドッキング解除 ----

/// ドッキング状態にし、オーナーのクライアント領域内の矩形 `rect` に配置する
pub(super) fn dock_window(shared: &Shared, rect: Rect) {
    let (hwnd, owner) = (shared.hwnd.get(), shared.owner.get());
    if owner.0.is_null() {
        return;
    }
    if !shared.docked.get() {
        // 次回フローティング化する際のために現在位置・サイズを記憶する
        remember_rect(shared);
        // SAFETY: hwnd・owner は自プロセスのウィンドウ。子ウィンドウ化し、親を主ウィンドウへ設定する。
        // 主ウィンドウが子ウィンドウ上へ上書き描画しないよう WS_CLIPCHILDREN を付与する
        unsafe {
            // 解除時に復元できるよう現在のフローティング時スタイルを保存する
            shared.float_style.set(Some((
                GetWindowLongPtrW(hwnd, GWL_STYLE),
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            )));
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE) as isize,
            );
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, 0);
            let _ = SetParent(hwnd, Some(owner));
            let style = GetWindowLongPtrW(owner, GWL_STYLE);
            SetWindowLongPtrW(owner, GWL_STYLE, style | WS_CLIPCHILDREN as isize);
        }
        shared.docked.set(true);
        ensure_tooltip(shared);
    }
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
    }
    super::layout(shared);
    invalidate(hwnd);
}

/// フローティング状態に戻し、スクリーン座標の矩形 `rect` に配置する
pub(super) fn undock_window(shared: &Shared, rect: Rect) {
    let (hwnd, owner) = (shared.hwnd.get(), shared.owner.get());
    if shared.docked.get() {
        detach(shared);
        // SAFETY: hwnd・owner は自プロセスのウィンドウ。オーナー関係を GWLP_HWNDPARENT で復元する
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        }
    }
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
    }
    super::layout(shared);
    invalidate(hwnd);
}

/// ドッキング状態を解除してフローティング時スタイル・親なしに戻す(非表示にはしない。クローズ処理中の切り離しにも使用)
pub(super) fn detach(shared: &Shared) {
    if !shared.docked.get() {
        return;
    }
    let hwnd = shared.hwnd.get();
    // ドッキング前に保存したスタイルを復元する(未保存時のみ作成時既定値を使用)
    let (style, ex_style) = shared.float_style.take().unwrap_or((
        (WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN) as isize,
        WS_EX_TOOLWINDOW as isize,
    ));
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);
        let _ = SetParent(hwnd, None);
    }
    // タイトルバーのダーク配色はウィンドウ作成後適用設定のため、解除後に再適用する
    crate::darkdlg::set_dark_title(hwnd, crate::darkui::is_dark());
    shared.docked.set(false);
    shared.hover.set(None);
    shared.pressed.set(None);
    shared.band_drag.set(None);
    hide_tip(shared);
}

fn invalidate(hwnd: HWND) {
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
    }
}

// ---- レイアウト(ドッキング時) ----

/// ドッキング時のレイアウトを各コントロールへ適用する
pub(super) fn layout_docked(shared: &Shared, dl: &DockedLayout) {
    let place = |h: HWND, r: Rect| {
        if h.0.is_null() {
            return;
        }
        // SAFETY: h は自分で作成したコントロール
        unsafe {
            let _ = SetWindowPos(h, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    };
    place(shared.tree.get(), dl.content);
    place(shared.list.get(), dl.content);
    place(shared.message.get(), dl.content);
    place(shared.ft_tree.get(), dl.content);
    // 下段のチェックボックス・ボタンは非表示にする(タイトル帯のボタンとメニューが代替)
    for h in [
        shared.check_close.get(),
        shared.check_focus.get(),
        shared.copy.get(),
        shared.jump.get(),
        shared.cancel.get(),
        shared.menu_btn.get(),
        shared.settings_btn.get(),
    ] {
        set_visible(h, false);
    }
}

/// フローティング時の [▼] ボタンを配置して表示する(下段ボタン列の左端)
pub(super) fn layout_float_menu(shared: &Shared, copy: Rect, margin: i32) {
    let h = shared.menu_btn.get();
    if h.0.is_null() {
        return;
    }
    let r = float_menu_button_rect(copy, margin);
    // SAFETY: h は自分で作成したコントロール
    unsafe {
        let _ = SetWindowPos(h, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    set_visible(h, true);
}

// ---- タイトル帯 ----

fn palette() -> Palette {
    crate::darkui::palette().unwrap_or(Palette::LIGHT)
}

fn fill(hdc: HDC, r: Rect, color: reppuu_platform::Color) {
    let rc = RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    };
    let brush = crate::darkui::solid_brush(color);
    // SAFETY: hdc は描画中の DC。ブラシは自分で作成したものを破棄する
    unsafe {
        FillRect(hdc, &raw const rc, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

fn window_text(hwnd: HWND) -> Vec<u16> {
    let mut buf = [0u16; 512];
    // SAFETY: buf は有効な配列
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    buf[..n.min(buf.len())].to_vec()
}

/// タイトル帯を描画する(ドッキング時の `WM_PAINT`)
pub(super) fn paint_band(shared: &Shared) {
    let hwnd = shared.hwnd.get();
    let (w, h) = client_size(hwnd);
    let dl = reppuu_platform::docked_layout(w, h, scale_of(hwnd));
    let pal = palette();
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: hwnd は自分で作成したウィンドウ。BeginPaint と EndPaint を対で呼ぶ
    unsafe {
        let hdc = BeginPaint(hwnd, &raw mut ps);
        fill(hdc, dl.band, pal.dialog.bg);
        // 帯下端の境界線
        fill(
            hdc,
            Rect::new(0, (dl.band.h - 1).max(0), dl.band.w, 1),
            pal.panel_border.fg,
        );
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, crate::darkui::colorref(pal.dialog.fg));
        // タイトル文字列
        let font = shared.font.get();
        if !font.is_invalid() {
            SelectObject(hdc, HGDIOBJ(font.0));
        }
        let pad = (6.0 * scale_of(hwnd)).round() as i32;
        let mut title_rc = RECT {
            left: pad,
            top: 0,
            right: (dl.buttons[0].x - pad).max(pad),
            bottom: dl.band.h,
        };
        let mut text = window_text(hwnd);
        DrawTextW(
            hdc,
            &mut text,
            &raw mut title_rc,
            DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        // ボタン(ホバー・押下色と記号)
        let glyph_font = shared.glyph_font.get();
        if !glyph_font.is_invalid() {
            SelectObject(hdc, HGDIOBJ(glyph_font.0));
        }
        for (i, r) in dl.buttons.iter().enumerate() {
            if shared.pressed.get() == Some(i) {
                fill(hdc, *r, pal.toolbar_pressed.bg);
            } else if shared.hover.get() == Some(i) && shared.pressed.get().is_none() {
                fill(hdc, *r, pal.toolbar_hover.bg);
            }
            let mut rc = RECT {
                left: r.x,
                top: r.y,
                right: r.right(),
                bottom: r.bottom(),
            };
            let mut glyph: Vec<u16> = GLYPHS[i].encode_utf16().collect();
            DrawTextW(
                hdc,
                &mut glyph,
                &raw mut rc,
                DT_SINGLELINE | DT_VCENTER | windows::Win32::Graphics::Gdi::DT_CENTER | DT_NOPREFIX,
            );
        }
        let _ = EndPaint(hwnd, &raw const ps);
    }
}

fn layout_now(shared: &Shared) -> DockedLayout {
    let hwnd = shared.hwnd.get();
    let (w, h) = client_size(hwnd);
    reppuu_platform::docked_layout(w, h, scale_of(hwnd))
}

fn button_at(dl: &DockedLayout, x: i32, y: i32) -> Option<usize> {
    dl.buttons.iter().position(|r| r.contains_point(x, y))
}

// ---- ツールチップ ----

fn ensure_tooltip(shared: &Shared) {
    if !shared.tip_attached.get() {
        let _ = shared
            .tip
            .attach(NativeWindow(shared.hwnd.get().0 as isize));
        shared.tip_attached.set(true);
    }
}

fn hide_tip(shared: &Shared) {
    if shared.tip_attached.get() {
        shared.tip.hide();
    }
}

/// ボタン `i` のツールチップを表示する(ホバー解除時は非表示)
fn show_tip(shared: &Shared, hover: Option<usize>, dl: &DockedLayout) {
    let Some(i) = hover else {
        hide_tip(shared);
        return;
    };
    let l = &shared.labels.dock;
    let text = [&l.tip_update, &l.tip_window, &l.tip_close][i];
    shared.tip.show(text, dl.buttons[i]);
}

fn set_hover(shared: &Shared, hover: Option<usize>) {
    if shared.hover.get() == hover {
        return;
    }
    shared.hover.set(hover);
    let dl = layout_now(shared);
    show_tip(shared, hover, &dl);
    invalidate(shared.hwnd.get());
}

// ---- マウス ----

fn point_of(lparam: LPARAM) -> (i32, i32) {
    (
        i32::from(lparam.0 as i16),
        i32::from((lparam.0 >> 16) as i16),
    )
}

/// ドッキング時のタイトル帯のマウス処理。処理したら true
pub(super) fn on_mouse(shared: &Shared, msg: u32, lparam: LPARAM) -> bool {
    if !shared.docked.get() {
        return false;
    }
    let hwnd = shared.hwnd.get();
    let dl = layout_now(shared);
    let (x, y) = point_of(lparam);
    match msg {
        WM_MOUSEMOVE => {
            if shared.band_drag.get().is_some() {
                band_drag_move(shared);
                return true;
            }
            let hit = button_at(&dl, x, y);
            set_hover(shared, hit);
            // 帯領域から離れた際の通知を要求する(ホバー色を戻すため)
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: track は有効な構造体
            unsafe {
                let _ = TrackMouseEvent(&raw mut track);
            }
            true
        }
        WM_MOUSELEAVE => {
            if shared.pressed.get().is_none() {
                set_hover(shared, None);
            }
            true
        }
        WM_LBUTTONDOWN if dl.band.contains_point(x, y) => {
            hide_tip(shared);
            match button_at(&dl, x, y) {
                Some(i) => shared.pressed.set(Some(i)),
                None => {
                    if let Some(p) = cursor() {
                        shared.band_drag.set(Some(BandDrag {
                            start: p,
                            active: false,
                        }));
                    }
                }
            }
            // SAFETY: hwnd は自分で作成したウィンドウ
            unsafe {
                SetCapture(hwnd);
            }
            invalidate(hwnd);
            true
        }
        WM_LBUTTONUP => {
            let pressed = shared.pressed.take();
            let drag = shared.band_drag.get();
            if pressed.is_some() || drag.is_some() {
                // SAFETY: キャプチャ中のマウスを解放する
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            if let Some(i) = pressed {
                if button_at(&dl, x, y) == Some(i) {
                    press_button(shared, i, &dl);
                }
                invalidate(hwnd);
                return true;
            }
            if let Some(d) = drag {
                finish_band_drag(shared, d, false);
                return true;
            }
            false
        }
        WM_CAPTURECHANGED => {
            // キャプチャを他ウィンドウに奪われた(または Esc): ドラッグをキャンセルする
            if let Some(d) = shared.band_drag.get() {
                finish_band_drag(shared, d, true);
            }
            shared.pressed.set(None);
            invalidate(hwnd);
            false
        }
        WM_RBUTTONUP if dl.band.contains_point(x, y) => {
            band_context_menu(shared);
            true
        }
        _ => false,
    }
}

/// タイトル帯「更新」ボタン押下時の通知イベント: ファイルツリー時は再読み込み、それ以外は見出し再解析
fn update_event(shared: &Shared) -> OutlineEvent {
    if shared.tab_sel.get() == reppuu_platform::OutlineTab::FileTree {
        OutlineEvent::ShowFileTree
    } else {
        OutlineEvent::ShowOutline
    }
}

/// タイトル帯ボタンのクリック完了
fn press_button(shared: &Shared, i: usize, dl: &DockedLayout) {
    match i {
        BTN_UPDATE => shared.emit(update_event(shared)),
        BTN_MENU => {
            // クライアント座標をスクリーン座標へ変換(帯ボタンの左下)
            let mut p = POINT {
                x: dl.buttons[BTN_MENU].x,
                y: dl.buttons[BTN_MENU].bottom(),
            };
            // SAFETY: hwnd は自分で作成したウィンドウ
            unsafe {
                let _ = ClientToScreen(shared.hwnd.get(), &raw mut p);
            }
            show_position_menu(shared, p.x, p.y);
        }
        BTN_CLOSE => shared.emit(OutlineEvent::DockClose),
        _ => {}
    }
}

// ---- タイトル帯ドラッグ(ドッキング解除・他辺への移動) ----

/// ドラッグ中: カーソルが他辺領域ならドッキング後の矩形、領域外ならフローティング時の矩形をプレビュー表示する
fn band_drag_move(shared: &Shared) {
    let Some(mut d) = shared.band_drag.get() else {
        return;
    };
    let Some(p) = cursor() else {
        return;
    };
    if !d.active {
        // SAFETY: 値を読むだけ
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        if (p.x - d.start.x).abs() < w.max(1) && (p.y - d.start.y).abs() < h.max(1) {
            return;
        }
        d.active = true;
        shared.band_drag.set(Some(d));
    }
    let owner = shared.owner.get();
    let Some(ranges) = shared.ranges.get() else {
        hide_preview();
        return;
    };
    let rect = match ranges.target(in_owner(owner, p)) {
        Some((_, window)) => to_screen(owner, window),
        None => float_rect_at((p.x, p.y), ranges.float_size, band_height(shared)),
    };
    show_preview(rect);
}

fn band_height(shared: &Shared) -> i32 {
    layout_now(shared).band.h
}

/// ドラッグを完了する。`cancelled` または未移動(単なるクリック)時は何もしない
fn finish_band_drag(shared: &Shared, d: BandDrag, cancelled: bool) {
    shared.band_drag.set(None);
    hide_preview();
    if cancelled || !d.active {
        return;
    }
    let (Some(p), Some(ranges)) = (cursor(), shared.ranges.get()) else {
        return;
    };
    let owner = shared.owner.get();
    if let Some((side, _)) = ranges.target(in_owner(owner, p)) {
        // 同一辺へのドロップは無視する
        if shared.menu_state.get().place.side() != Some(side) {
            shared.emit(OutlineEvent::Dock(DockCommand::Place(DockPlace::of_side(
                side,
            ))));
        }
    } else {
        let rect = float_rect_at((p.x, p.y), ranges.float_size, band_height(shared));
        shared.emit(OutlineEvent::Undock(rect));
    }
}

/// Esc: タイトル帯ドラッグ中ならキャンセルして true を返す
pub(super) fn cancel_band_drag(shared: &Shared) -> bool {
    let Some(d) = shared.band_drag.get() else {
        return false;
    };
    finish_band_drag(shared, d, true);
    // SAFETY: キャプチャ中のマウスを解放する
    unsafe {
        let _ = ReleaseCapture();
    }
    true
}

// ---- フローティングウィンドウのドラッグ(OS の移動ループ中) ----

/// タイトルバードラッグ開始(`WM_NCLBUTTONDOWN` の `HTCAPTION`)
pub(super) fn caption_drag_begin(shared: &Shared) {
    shared.caption_drag.set(true);
}

/// 移動中(`WM_MOVING`): ドッキング可能領域に入ったらドッキング後の矩形をプレビュー表示する
pub(super) fn caption_drag_move(shared: &Shared) {
    if !shared.caption_drag.get() || shared.docked.get() {
        return;
    }
    let (Some(p), Some(ranges)) = (cursor(), shared.ranges.get()) else {
        return;
    };
    let owner = shared.owner.get();
    match ranges.target(in_owner(owner, p)) {
        Some((_, window)) => show_preview(to_screen(owner, window)),
        None => hide_preview(),
    }
}

/// 移動終了(`WM_EXITSIZEMOVE`): ドッキング可能領域でドロップされたらその辺へドッキングする(Esc キャンセル時は無効)
pub(super) fn caption_drag_end(shared: &Shared) {
    if !shared.caption_drag.replace(false) {
        return;
    }
    hide_preview();
    // SAFETY: キー状態の読み取りのみ
    let escaped = unsafe { GetKeyState(i32::from(VK_ESCAPE.0)) } < 0;
    if escaped || shared.docked.get() {
        return;
    }
    let (Some(p), Some(ranges)) = (cursor(), shared.ranges.get()) else {
        return;
    };
    if let Some((side, _)) = ranges.target(in_owner(shared.owner.get(), p)) {
        shared.emit(OutlineEvent::Dock(DockCommand::Place(DockPlace::of_side(
            side,
        ))));
    }
}

// ---- ドッキングプレビューウィンドウ ----

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        let hdc = HDC(wparam.0 as *mut c_void);
        let mut rc = RECT::default();
        // SAFETY: hwnd は自分で作成したウィンドウ。ブラシは作成後に必ず破棄する
        unsafe {
            let _ = GetClientRect(hwnd, &raw mut rc);
            let brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(COLORREF(
                PREVIEW_COLOR.with(Cell::get),
            ));
            FillRect(hdc, &raw const rc, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        return LRESULT(1);
    }
    // SAFETY: 受け取ったメッセージをそのまま渡す
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// ドッキングプレビューをスクリーン矩形 `rect` に表示する(マウス透過の半透明ウィンドウ。テーマの選択色)
pub(super) fn show_preview(rect: Rect) {
    const WS_EX_LAYERED: u32 = 0x0008_0000;
    const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    let color = palette().selection.bg;
    PREVIEW_COLOR.with(|c| c.set(color.to_bgr()));
    let mut hwnd = HWND(PREVIEW.with(Cell::get) as *mut c_void);
    if hwnd.0.is_null() {
        if !PREVIEW_CLASS_REGISTERED.load(Ordering::Acquire) {
            let name = to_wide(PREVIEW_CLASS);
            // SAFETY: クラス名は NUL 終端で、登録の間だけ有効(OS が複製する)
            let atom = unsafe {
                RegisterClassExW(&WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(preview_proc),
                    lpszClassName: PCWSTR(name.as_ptr()),
                    ..Default::default()
                })
            };
            if atom == 0 {
                return;
            }
            PREVIEW_CLASS_REGISTERED.store(true, Ordering::Release);
        }
        let name = to_wide(PREVIEW_CLASS);
        // SAFETY: オーナーなしのプレビューウィンドウ。文字列は NUL 終端で呼び出しの間だけ有効
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOPMOST
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOOLWINDOW,
                ),
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(WS_POPUP),
                rect.x,
                rect.y,
                rect.w.max(1),
                rect.h.max(1),
                None,
                None,
                None,
                None,
            )
        };
        let Ok(h) = created else {
            return;
        };
        // SAFETY: h は自分で作成したウィンドウ
        unsafe {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), DOCK_PREVIEW_ALPHA, LWA_ALPHA);
        }
        PREVIEW.with(|p| p.set(h.0 as isize));
        hwnd = h;
    }
    // SAFETY: hwnd は自分で作成したウィンドウ。アクティブ化せずに配置する
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            rect.x,
            rect.y,
            rect.w.max(1),
            rect.h.max(1),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        invalidate(hwnd);
    }
}

/// ドッキングプレビューを非表示にする
pub(super) fn hide_preview() {
    let h = PREVIEW.with(Cell::get);
    if h != 0 {
        // SAFETY: 自分で作成したウィンドウ
        unsafe {
            let _ = ShowWindow(HWND(h as *mut c_void), SW_HIDE);
        }
    }
}

/// ドッキングプレビューウィンドウを破棄する(アウトラインウィンドウ終了時)
pub(super) fn destroy_preview() {
    let h = PREVIEW.with(|p| p.replace(0));
    if h != 0 {
        // SAFETY: 自分で作成したウィンドウ
        unsafe {
            let _ = DestroyWindow(HWND(h as *mut c_void));
        }
    }
}

// ---- メニュー ----

/// 「ウィンドウの位置」メニュー項目を `menu` に追加する。チェック状態は現在状態 `state` に基づく
///
/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn build_position_items(menu: HMENU, shared: &Shared) {
    let l = &shared.labels.dock;
    let state = shared.menu_state.get();
    let items: [(usize, &str, DockPlace); 6] = [
        (MENU_LEFT, &l.left, DockPlace::Left),
        (MENU_RIGHT, &l.right, DockPlace::Right),
        (MENU_TOP, &l.top, DockPlace::Top),
        (MENU_BOTTOM, &l.bottom, DockPlace::Bottom),
        (MENU_FLOAT, &l.floating, DockPlace::Float),
        (MENU_NODOCK, &l.no_dock, DockPlace::NoDock),
    ];
    let none = MENU_ITEM_FLAGS(0);
    // SAFETY: menu は有効なメニュー
    unsafe {
        for (pos, (id, text, place)) in items.iter().enumerate() {
            let _ = crate::darkmenu::append_item(menu, none, *id, text);
            if *place == state.place {
                let owner = crate::darkmenu::set_radio(menu, pos as u32, true);
                let info = windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW {
                    cbSize: size_of::<windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW>()
                        as u32,
                    fMask: if owner {
                        windows::Win32::UI::WindowsAndMessaging::MIIM_STATE
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::MIIM_STATE
                            | windows::Win32::UI::WindowsAndMessaging::MIIM_FTYPE
                    },
                    fType: windows::Win32::UI::WindowsAndMessaging::MFT_RADIOCHECK,
                    fState: windows::Win32::UI::WindowsAndMessaging::MFS_CHECKED,
                    ..Default::default()
                };
                let _ = windows::Win32::UI::WindowsAndMessaging::SetMenuItemInfoW(
                    menu,
                    pos as u32,
                    true,
                    &raw const info,
                );
            }
        }
        let _ = crate::darkmenu::append_separator(menu);
        let flag = |on: bool| if on { MF_CHECKED } else { none };
        let _ = crate::darkmenu::append_item(menu, flag(state.sync), MENU_SYNC, &l.sync);
        let base = items.len() as u32 + 1 + 1;
        let _ = crate::darkmenu::append_item(menu, none, MENU_INHERIT_COMMON, &l.inherit_common);
        let _ = crate::darkmenu::append_item(menu, none, MENU_INHERIT_TYPE, &l.inherit_type);
        for (k, on) in [(0u32, !state.type_level), (1, state.type_level)] {
            if on {
                let owner = crate::darkmenu::set_radio(menu, base + k, true);
                let info = windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW {
                    cbSize: size_of::<windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW>()
                        as u32,
                    fMask: if owner {
                        windows::Win32::UI::WindowsAndMessaging::MIIM_STATE
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::MIIM_STATE
                            | windows::Win32::UI::WindowsAndMessaging::MIIM_FTYPE
                    },
                    fType: windows::Win32::UI::WindowsAndMessaging::MFT_RADIOCHECK,
                    fState: windows::Win32::UI::WindowsAndMessaging::MFS_CHECKED,
                    ..Default::default()
                };
                let _ = windows::Win32::UI::WindowsAndMessaging::SetMenuItemInfoW(
                    menu,
                    base + k,
                    true,
                    &raw const info,
                );
            }
        }
        let _ = crate::darkmenu::append_separator(menu);
        let _ = crate::darkmenu::append_item(menu, none, MENU_UNIFY, &l.unify);
        let _ = crate::darkmenu::append_separator(menu);
        let _ = crate::darkmenu::append_item(
            menu,
            flag(state.remember_geometry),
            MENU_REMEMBER,
            &l.remember_geometry,
        );
    }
}

/// メニュー項目 ID に対応する `DockCommand`
fn command_of(id: usize) -> Option<DockCommand> {
    Some(match id {
        MENU_LEFT => DockCommand::Place(DockPlace::Left),
        MENU_RIGHT => DockCommand::Place(DockPlace::Right),
        MENU_TOP => DockCommand::Place(DockPlace::Top),
        MENU_BOTTOM => DockCommand::Place(DockPlace::Bottom),
        MENU_FLOAT => DockCommand::Place(DockPlace::Float),
        MENU_NODOCK => DockCommand::Place(DockPlace::NoDock),
        MENU_SYNC => DockCommand::Sync,
        MENU_INHERIT_COMMON => DockCommand::InheritCommon,
        MENU_INHERIT_TYPE => DockCommand::InheritType,
        MENU_UNIFY => DockCommand::Unify,
        MENU_REMEMBER => DockCommand::RememberGeometry,
        _ => return None,
    })
}

/// 「ウィンドウの位置」メニューをスクリーン座標 (x, y) に表示し、選択結果を app へ通知する
pub(super) fn show_position_menu(shared: &Shared, x: i32, y: i32) {
    let hwnd = shared.hwnd.get();
    // SAFETY: メニューはこの関数内で作成・破棄する。hwnd は自分で作成したウィンドウ
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        build_position_items(menu, shared);
        crate::darkmenu::set_background(menu, crate::darkui::is_dark());
        let cmd = TrackPopupMenu(
            menu,
            TRACK_POPUP_MENU_FLAGS(TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0),
            x,
            y,
            None,
            hwnd,
            None,
        );
        crate::darkmenu::destroy_menu(menu);
        cmd
    };
    if let Some(c) = command_of(cmd.0 as usize) {
        shared.emit(OutlineEvent::Dock(c));
    }
}

/// タイトル帯のコンテキストメニュー: 更新・コピー・セパレーター・ウィンドウの位置 ▶・セパレーター・閉じる
fn band_context_menu(shared: &Shared) {
    let hwnd = shared.hwnd.get();
    let Some(p) = cursor() else {
        return;
    };
    let l = &shared.labels.dock;
    let none = MENU_ITEM_FLAGS(0);
    // SAFETY: メニューはここで作成・破棄する(サブメニューは親と一緒に破棄される)。hwnd は自分で作成したウィンドウ
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = crate::darkmenu::append_item(menu, none, BAND_UPDATE, &l.band_update);
        let _ = crate::darkmenu::append_item(menu, none, BAND_COPY, &l.band_copy);
        // ファイルツリー時は下部ボタンが非表示のため、「設定」をここから開く
        if shared.mode.get() == Mode::FileTree {
            let _ =
                crate::darkmenu::append_item(menu, none, BAND_SETTINGS, &shared.labels.settings);
        }
        let _ = crate::darkmenu::append_separator(menu);
        if let Ok(sub) = CreatePopupMenu() {
            build_position_items(sub, shared);
            let _ = crate::darkmenu::append_submenu(menu, sub, none, &l.band_window, false);
        }
        let _ = crate::darkmenu::append_separator(menu);
        let _ = crate::darkmenu::append_item(menu, none, BAND_CLOSE, &l.band_close);
        crate::darkmenu::set_background(menu, crate::darkui::is_dark());
        let cmd = TrackPopupMenu(
            menu,
            TRACK_POPUP_MENU_FLAGS(TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0),
            p.x,
            p.y,
            None,
            hwnd,
            None,
        );
        crate::darkmenu::destroy_menu(menu);
        cmd.0 as usize
    };
    match cmd {
        BAND_UPDATE => shared.emit(update_event(shared)),
        BAND_SETTINGS => shared.emit(OutlineEvent::FileTreeSettings),
        BAND_COPY => shared.emit(OutlineEvent::Copy),
        BAND_CLOSE => shared.emit(OutlineEvent::DockClose),
        id => {
            if let Some(c) = command_of(id) {
                shared.emit(OutlineEvent::Dock(c));
            }
        }
    }
}

/// フローティング時の [▼] ボタン押下: ボタンの左下にメニューを表示する
pub(super) fn float_menu_clicked(shared: &Shared) {
    let h = shared.menu_btn.get();
    let mut rc = RECT::default();
    // SAFETY: h は自分で作成したコントロール
    let ok = unsafe { GetWindowRect(h, &raw mut rc) }.is_ok();
    if ok {
        show_position_menu(shared, rc.left, rc.bottom);
    }
}

/// ウィンドウ内の `Esc`: ドッキング時はエディタ本体へフォーカスを戻す(閉じない)
pub(super) fn escape_in_docked(shared: &Shared) -> bool {
    if shared.docked.get() {
        shared.emit(OutlineEvent::FocusEditor);
        return true;
    }
    false
}
