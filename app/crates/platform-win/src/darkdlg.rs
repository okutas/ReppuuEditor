//! ダークモード時に、烈風のダイアログ(共通設定・文字コード選択など)とアウトラインウィンドウのコントロールを暗色描画するモジュール。
//!
//! - 背景と文字は `WM_CTLCOLOR*` で塗る(`filter`)
//! - ボタン・入力欄・一覧・スピンボタン(上下ボタン)は `SetWindowTheme` に `"DarkMode_Explorer"`、コンボボックスは `"DarkMode_CFD"` を渡す
//! - チェックボックス・ラジオボタン・グループボックスはビジュアルスタイルのままでは文字色が変わらないため、
//!   ウィンドウプロシージャをサブクラス化して自前描画する(クリック・切り替え動作はコントロール本体に任せる)
//! - ツリー・リストビューは背景・文字・線の色をメッセージで指定する
//!
//! ライトモード時は何もしない(OS 標準の描画のまま)。
//! 本格的な設定ダイアログでも流用できるよう、コントロール種別ごとの分岐のみで構成している。

use std::cell::RefCell;
use std::ffi::c_void;

use reppuu_platform::{Color, Palette};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DRAW_TEXT_FORMAT, DT_BOTTOM, DT_CENTER,
    DT_END_ELLIPSIS, DT_HIDEPREFIX, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP,
    DT_VCENTER, DT_WORDBREAK, DeleteObject, DrawFocusRect, DrawTextW, Ellipse, EndPaint, FillRect,
    FrameRect, GetDC, GetStockObject, GetTextExtentPoint32W, GetTextMetricsW, GetWindowDC, HBRUSH,
    HDC, HGDIOBJ, InvalidateRect, LineTo, MoveToEx, NULL_BRUSH, PAINTSTRUCT, PS_DOT, PS_SOLID,
    Rectangle, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT,
    UpdateWindow,
};
use windows::Win32::UI::Controls::{
    DrawThemeParentBackground, LVM_GETCOLUMNWIDTH, LVM_GETHEADER, LVM_SETCOLUMNWIDTH,
    NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR, NMLVCUSTOMDRAW, SetWindowTheme, TVM_SETBKCOLOR,
    TVM_SETLINECOLOR, TVM_SETTEXTCOLOR,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_GETCHECK, BM_GETSTATE, BM_SETCHECK, BM_SETSTATE, EnumChildWindows, GWL_EXSTYLE,
    GWL_STYLE, GetClassNameW, GetClientRect, GetParent, GetPropW, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, RemovePropW, SetPropW, WM_CTLCOLORBTN, WM_CTLCOLORDLG,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_ENABLE, WM_ERASEBKGND, WM_GETFONT,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_NCPAINT, WM_NOTIFY, WM_PAINT, WM_PRINTCLIENT, WM_QUERYUISTATE, WM_SETFOCUS, WM_SETTEXT,
    WM_UPDATEUISTATE,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::darkui;

/// コントロールのサブクラス識別子
const SUBCLASS_ID: usize = 0x5265_7080;

/// `BM_GETSTATE` のフラグ(フォーカスあり)
const BST_FOCUS: isize = 0x0008;
/// マウスがコントロールから離れた通知
const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_QUERYUISTATE` のフラグ
const UISF_HIDEFOCUS: isize = 0x1;
const UISF_HIDEACCEL: isize = 0x2;

/// ボタンの種類(スタイルの下位 4 ビット)
const BS_CHECKBOX: u32 = 2;
const BS_AUTOCHECKBOX: u32 = 3;
const BS_RADIOBUTTON: u32 = 4;
const BS_3STATE: u32 = 5;
const BS_AUTO3STATE: u32 = 6;
const BS_GROUPBOX: u32 = 7;
const BS_AUTORADIOBUTTON: u32 = 9;
use crate::lvutil::{BS_OWNERDRAW, send};
const BS_PUSHBUTTON: u32 = 0;
const BS_DEFPUSHBUTTON: u32 = 1;
const BS_TYPE_MASK: u32 = 0xF;

/// ツリー・一覧の色のメッセージ
const LVM_GETBKCOLOR: u32 = 0x1000;
const LVM_SETBKCOLOR: u32 = 0x1001;
const LVM_GETTEXTCOLOR: u32 = 0x1023;
const LVM_GETTEXTBKCOLOR: u32 = 0x1025;
const LVM_SETTEXTCOLOR: u32 = 0x1024;
const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
/// 既定の色に戻す印(`CLR_DEFAULT`)
const CLR_DEFAULT: isize = 0xFF00_0000u32 as isize;

#[derive(Default)]
struct Brushes {
    dialog: Option<HBRUSH>,
    field: Option<HBRUSH>,
}

thread_local! {
    static BRUSHES: RefCell<Brushes> = RefCell::new(Brushes::default());
}

fn make_brushes(pal: &Palette) {
    BRUSHES.with(|b| {
        let mut b = b.borrow_mut();
        // SAFETY: 古いブラシはここで差し替えるまで使用されない(ダイアログはモーダルで 1 つずつ)
        unsafe {
            for old in [b.dialog.take(), b.field.take()].into_iter().flatten() {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
            b.dialog = Some(CreateSolidBrush(darkui::colorref(pal.dialog.bg)));
            b.field = Some(CreateSolidBrush(darkui::colorref(pal.dialog_field.bg)));
        }
    });
}

fn brush_of(field: bool) -> Option<HBRUSH> {
    BRUSHES.with(|b| {
        let b = b.borrow();
        if field { b.field } else { b.dialog }
    })
}

/// ダイアログプロシージャの先頭から呼ぶ。ダークモード時に背景・文字色メッセージ(`WM_CTLCOLOR*`)を処理し、
/// ダイアログプロシージャの戻り値を返す(未処理なら None)
pub(crate) fn filter(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
    let pal = darkui::palette()?;
    if msg == WM_NOTIFY {
        return disabled_custom_draw(&pal, lparam);
    }
    let hdc = HDC(wparam.0 as *mut c_void);
    let (fg, bg, field) = match msg {
        WM_CTLCOLORDLG => return brush_of(false).map(|b| b.0 as isize),
        WM_CTLCOLORSTATIC => {
            // 無効化されたコントロール(グレー文字・無効な入力欄)はウィンドウから有効状態を確認する
            let hwnd = HWND(lparam.0 as *mut c_void);
            // SAFETY: lparam は OS が渡した色要求対象のコントロールウィンドウ
            let enabled = unsafe { IsWindowEnabled(hwnd).as_bool() };
            let edit = kind_of(hwnd) == Kind::Edit;
            static_colors(&pal, enabled, edit)
        }
        WM_CTLCOLORBTN => (pal.dialog.fg, pal.dialog.bg, false),
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => (pal.dialog_field.fg, pal.dialog_field.bg, true),
        _ => return None,
    };
    let brush = brush_of(field)?;
    // SAFETY: hdc は OS が渡した、描画の間だけ有効な DC
    unsafe {
        SetTextColor(hdc, darkui::colorref(fg));
        windows::Win32::Graphics::Gdi::SetBkColor(hdc, darkui::colorref(bg));
    }
    Some(brush.0 as isize)
}

/// カスタム描画通知の段階と戻り値
const CDDS_PREPAINT: u32 = 0x0001;
const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
const CDRF_NEWFONT: isize = 0x0002;
const CDRF_SKIPDEFAULT: isize = 0x0004;
const CDRF_NOTIFYITEMDRAW: isize = 0x0020;

/// 無効化されたリストビュー行および押しボタンの `NM_CUSTOMDRAW` 通知に応答する。OS は無効なリスト行の背景を
/// ボタン色で、無効な押しボタンの文字を明るい灰色で描画するため、ダークモードでは自前で色を指定する。
/// 一覧は文字色を `dialog_disabled`・背景を `dialog_field` とし、押しボタンは背景・枠線・文字をフラットに描画する。
/// 処理した場合は結果を `DWLP_MSGRESULT` に設定し、ダイアログプロシージャの戻り値(1)を返す
fn disabled_custom_draw(pal: &Palette, lparam: LPARAM) -> Option<isize> {
    // SAFETY: WM_NOTIFY の lparam は NMHDR を指す。`NM_CUSTOMDRAW` なら NMCUSTOMDRAW(一覧は NMLVCUSTOMDRAW)
    unsafe {
        let hdr = &*(lparam.0 as *const NMHDR);
        if hdr.code != NM_CUSTOMDRAW || IsWindowEnabled(hdr.hwndFrom).as_bool() {
            return None;
        }
        let dlg = GetParent(hdr.hwndFrom).ok()?;
        let result = match kind_of(hdr.hwndFrom) {
            Kind::List => {
                let cd = &mut *(lparam.0 as *mut NMLVCUSTOMDRAW);
                match cd.nmcd.dwDrawStage.0 {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
                    CDDS_ITEMPREPAINT => {
                        cd.clrText = darkui::colorref(pal.dialog_disabled.fg);
                        cd.clrTextBk = darkui::colorref(pal.dialog_field.bg);
                        CDRF_NEWFONT
                    }
                    _ => return None,
                }
            }
            Kind::Button => {
                let cd = &*(lparam.0 as *const NMCUSTOMDRAW);
                if cd.dwDrawStage.0 != CDDS_PREPAINT {
                    return None;
                }
                paint_disabled_push_button(hdr.hwndFrom, cd.hdc, cd.rc, pal);
                CDRF_SKIPDEFAULT
            }
            _ => return None,
        };
        crate::lvutil::set_msg_result(dlg, result);
        Some(1)
    }
}

/// 無効状態の押しボタンをフラット描画する(背景はボタン色、枠線は境界色、文字は `dialog_disabled`)
fn paint_disabled_push_button(hwnd: HWND, hdc: HDC, mut rc: RECT, pal: &Palette) {
    // SAFETY: hwnd・hdc は描画中のみ有効。作成したブラシは使用後に削除する
    unsafe {
        let back = CreateSolidBrush(darkui::colorref(pal.button.bg));
        FillRect(hdc, &raw const rc, back);
        let _ = DeleteObject(HGDIOBJ(back.0));
        let line = CreateSolidBrush(darkui::colorref(pal.dialog_border.fg));
        FrameRect(hdc, &raw const rc, line);
        let _ = DeleteObject(HGDIOBJ(line.0));
        let font = send(hwnd, WM_GETFONT, 0, 0);
        let old_font = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, darkui::colorref(pal.dialog_disabled.fg));
        let hide = if send(hwnd, WM_QUERYUISTATE, 0, 0) & UISF_HIDEACCEL != 0 {
            DT_HIDEPREFIX
        } else {
            DRAW_TEXT_FORMAT(0)
        };
        let mut text = window_text(hwnd);
        DrawTextW(
            hdc,
            &mut text,
            &raw mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | hide,
        );
        if let Some(old) = old_font {
            SelectObject(hdc, old);
        }
    }
}

/// 文字色・背景色および入力欄用ブラシを使うかを返す。`WM_CTLCOLORSTATIC` 用: 無効コントロールはグレー文字、
/// 無効または読み取り専用の入力欄は入力欄の背景色
fn static_colors(pal: &Palette, enabled: bool, edit: bool) -> (Color, Color, bool) {
    let fg = if enabled {
        if edit {
            pal.dialog_field.fg
        } else {
            pal.dialog.fg
        }
    } else {
        pal.dialog_disabled.fg
    };
    if edit {
        (fg, pal.dialog_field.bg, true)
    } else {
        (fg, pal.dialog.bg, false)
    }
}

/// コントロールの種別
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Button,
    Check,
    Group,
    Edit,
    Combo,
    UpDown,
    Tree,
    List,
    /// 標準の一覧(`listbox`)。文字と背景は `WM_CTLCOLORLISTBOX` で塗る
    ListBox,
    /// 縦・横のスクロールバーの部品(`scrollbar`)。`SetWindowTheme` で暗くする
    ScrollBar,
    /// 色見本(オーナードローボタン)。オーナーの `WM_DRAWITEM` で `paint_swatch` を呼んで描画する。コントロール側は何も変更しない
    Swatch,
    /// 静的テキスト(`static`)。無効状態は OS がエンボス描画するため、ダークモードでは自前でフラット描画する
    Static,
    Other,
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: hwnd は有効なウィンドウ
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn kind_of(hwnd: HWND) -> Kind {
    // SAFETY: hwnd は有効なウィンドウ
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    kind_from(&class_name(hwnd), style)
}

/// クラス名とウィンドウスタイルからコントロール種別を判定する(ボタンはスタイルの下位ビットで分岐。ラジオはチェックと同じ描画)
fn kind_from(class: &str, style: u32) -> Kind {
    match class.to_ascii_lowercase().as_str() {
        "button" => match style & BS_TYPE_MASK {
            BS_PUSHBUTTON | BS_DEFPUSHBUTTON => Kind::Button,
            BS_CHECKBOX | BS_AUTOCHECKBOX | BS_RADIOBUTTON | BS_3STATE | BS_AUTO3STATE
            | BS_AUTORADIOBUTTON => Kind::Check,
            BS_GROUPBOX => Kind::Group,
            BS_OWNERDRAW => Kind::Swatch,
            _ => Kind::Other,
        },
        "edit" => Kind::Edit,
        "combobox" => Kind::Combo,
        "msctls_updown32" => Kind::UpDown,
        "systreeview32" => Kind::Tree,
        "syslistview32" => Kind::List,
        "listbox" => Kind::ListBox,
        "scrollbar" => Kind::ScrollBar,
        "static" => Kind::Static,
        _ => Kind::Other,
    }
}

struct Walk {
    dark: Option<Palette>,
}

unsafe extern "system" fn walk_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `style_children` が渡した `Walk`。列挙の間だけ有効
    let walk = unsafe { &*(lparam.0 as *const Walk) };
    style_one(hwnd, walk.dark.as_ref());
    BOOL(1)
}

fn set_theme(hwnd: HWND, name: Option<PCWSTR>) {
    // SAFETY: hwnd は有効なウィンドウ。名前は NUL 終端の定数文字列
    unsafe {
        let _ = SetWindowTheme(hwnd, name.unwrap_or(PCWSTR::null()), PCWSTR::null());
    }
}

/// ダークモード適用済みの印となるウィンドウプロパティ
const DARK_MARK: PCWSTR = w!("ReppuuDark");
/// リストビューのダークモード適用前の色を退避するウィンドウプロパティ
const SAVED_LV_BK: PCWSTR = w!("ReppuuLvBk");
const SAVED_LV_TEXT: PCWSTR = w!("ReppuuLvText");
const SAVED_LV_TEXTBK: PCWSTR = w!("ReppuuLvTextBk");

fn is_marked(hwnd: HWND) -> bool {
    // SAFETY: hwnd は有効なウィンドウ
    unsafe { !GetPropW(hwnd, DARK_MARK).is_invalid() }
}

fn set_mark(hwnd: HWND, on: bool) {
    // SAFETY: hwnd は有効なウィンドウ。プロパティはウィンドウ破棄までに外す(残っても無害)
    unsafe {
        if on {
            let _ = SetPropW(
                hwnd,
                DARK_MARK,
                Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
            );
        } else {
            let _ = RemovePropW(hwnd, DARK_MARK);
        }
    }
}

fn save_prop(hwnd: HWND, name: PCWSTR, value: isize) {
    // SAFETY: hwnd は有効なウィンドウ
    unsafe {
        let _ = SetPropW(hwnd, name, Some(HANDLE(value as *mut c_void)));
    }
}

fn take_prop(hwnd: HWND, name: PCWSTR) -> isize {
    // SAFETY: hwnd は有効なウィンドウ
    unsafe { RemovePropW(hwnd, name).map_or(0, |h| h.0 as isize) }
}

fn style_one(hwnd: HWND, dark: Option<&Palette>) {
    // ライトモード時はダーク化したコントロールのみ復元する(未適用のコントロールは何もしない)
    if dark.is_none() && !is_marked(hwnd) {
        return;
    }
    let kind = kind_of(hwnd);
    let theme = |name: PCWSTR| set_theme(hwnd, dark.map(|_| name));
    match kind {
        Kind::Button | Kind::ScrollBar => theme(w!("DarkMode_Explorer")),
        Kind::UpDown => {
            theme(w!("DarkMode_Explorer"));
            set_updown_paint(hwnd, dark.is_some());
        }
        Kind::Edit => {
            theme(w!("DarkMode_CFD"));
            set_border_paint(hwnd, dark.is_some());
        }
        Kind::Combo => theme(w!("DarkMode_CFD")),
        Kind::ListBox => {
            // スクロールバーを暗くし、外枠を塗る
            theme(w!("DarkMode_Explorer"));
            set_border_paint(hwnd, dark.is_some());
        }
        Kind::Check | Kind::Group => {
            // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
            unsafe {
                if dark.is_some() {
                    let _ = SetWindowSubclass(hwnd, Some(button_proc), SUBCLASS_ID, 0);
                } else {
                    let _ = RemoveWindowSubclass(hwnd, Some(button_proc), SUBCLASS_ID);
                }
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
        }
        Kind::Tree => {
            theme(w!("DarkMode_Explorer"));
            set_border_paint(hwnd, dark.is_some());
            if let Some(p) = dark {
                send(
                    hwnd,
                    TVM_SETBKCOLOR,
                    0,
                    darkui::colorref(p.dialog_field.bg).0 as isize,
                );
                send(
                    hwnd,
                    TVM_SETTEXTCOLOR,
                    0,
                    darkui::colorref(p.dialog_field.fg).0 as isize,
                );
                send(
                    hwnd,
                    TVM_SETLINECOLOR,
                    0,
                    darkui::colorref(p.dialog_border.fg).0 as isize,
                );
            } else {
                // ツリーの背景・文字は -1、線色は CLR_DEFAULT で既定に戻る
                send(hwnd, TVM_SETBKCOLOR, 0, -1);
                send(hwnd, TVM_SETTEXTCOLOR, 0, -1);
                send(hwnd, TVM_SETLINECOLOR, 0, CLR_DEFAULT);
            }
        }
        Kind::List => {
            theme(w!("DarkMode_Explorer"));
            set_border_paint(hwnd, dark.is_some());
            if let Some(p) = dark {
                if !is_marked(hwnd) {
                    save_prop(hwnd, SAVED_LV_BK, send(hwnd, LVM_GETBKCOLOR, 0, 0));
                    save_prop(hwnd, SAVED_LV_TEXT, send(hwnd, LVM_GETTEXTCOLOR, 0, 0));
                    save_prop(hwnd, SAVED_LV_TEXTBK, send(hwnd, LVM_GETTEXTBKCOLOR, 0, 0));
                }
                let bk = darkui::colorref(p.dialog_field.bg).0 as isize;
                send(hwnd, LVM_SETBKCOLOR, 0, bk);
                send(
                    hwnd,
                    LVM_SETTEXTCOLOR,
                    0,
                    darkui::colorref(p.dialog_field.fg).0 as isize,
                );
                send(hwnd, LVM_SETTEXTBKCOLOR, 0, bk);
            } else {
                send(hwnd, LVM_SETBKCOLOR, 0, take_prop(hwnd, SAVED_LV_BK));
                send(hwnd, LVM_SETTEXTCOLOR, 0, take_prop(hwnd, SAVED_LV_TEXT));
                send(
                    hwnd,
                    LVM_SETTEXTBKCOLOR,
                    0,
                    take_prop(hwnd, SAVED_LV_TEXTBK),
                );
            }
            // 無効時の背景と文字(文字色は上で設定した後に、有効状態に応じて再決定する)
            set_list_disabled_paint(hwnd, dark.is_some());
            // 列の見出し
            let header = send(hwnd, LVM_GETHEADER, 0, 0);
            if header != 0 {
                let h = HWND(header as *mut c_void);
                set_theme(h, dark.map(|_| w!("DarkMode_ItemsView")));
                // テーマだけでは見出しの文字が暗いままなので、ダークの間は自分で描く
                set_header_paint(h, dark.is_some());
            }
        }
        // 色見本はオーナーが描画するため、コントロールには何もしない(再描画のみ要求)
        Kind::Swatch => {
            // SAFETY: hwnd は有効なウィンドウ
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
        }
        Kind::Static => {
            set_static_paint(hwnd, dark.is_some());
        }
        Kind::Other => {}
    }
    set_mark(hwnd, dark.is_some());
}

/// `parent` 配下の全子コントロールをダーク(`Some(palette)`)またはライト(`None`)の外観にする。
/// ダーク時は背景・文字用ブラシも生成する(ダイアログを開くたびに呼ぶ)
pub(crate) fn style_children(parent: HWND, dark: Option<&Palette>) {
    if let Some(p) = dark {
        make_brushes(p);
    }
    style_descendants(parent, dark);
}

/// 表示中のダイアログに追加した `parent` 配下の子コントロールをダーク外観にする(ライト時は何もしない)。
/// 背景・文字用ブラシは再生成しない(`init_dialog` で作成済みのものを使う)
pub(crate) fn style_added_children(parent: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    style_descendants(parent, Some(&pal));
}

/// `parent` 配下の全子コントロールをダーク(`Some(palette)`)またはライト(`None`)の外観にする(ブラシは変更しない)
fn style_descendants(parent: HWND, dark: Option<&Palette>) {
    let walk = Walk {
        dark: dark.cloned(),
    };
    // SAFETY: parent は有効なウィンドウ。`walk` は列挙中のみ有効
    unsafe {
        let _ = EnumChildWindows(
            Some(parent),
            Some(walk_child),
            LPARAM(&raw const walk as isize),
        );
    }
}

/// ダイアログ初期化時(`WM_INITDIALOG`)に呼ぶ。ダークモード時のみコントロールとタイトルバーを暗くする
pub(crate) fn init_dialog(hdlg: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    style_children(hdlg, Some(&pal));
    set_dark_title(hdlg, true);
}

/// ウィンドウのタイトルバーを暗くする(`true`)・戻す(`false`)
pub(crate) fn set_dark_title(hwnd: HWND, dark: bool) {
    crate::darkdwm::set_immersive_dark(hwnd, dark);
}

// ---- 自前描画コントロール ----

fn dpi_of(hwnd: HWND) -> i32 {
    // SAFETY: hwnd は有効なウィンドウ
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        d => d as i32,
    }
}

fn scale(dpi: i32, v: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn window_text(hwnd: HWND) -> Vec<u16> {
    // SAFETY: hwnd は有効なウィンドウ。バッファは長さ + 1
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        buf.truncate(n);
        buf
    }
}

pub(crate) fn text_size(hdc: HDC, text: &[u16]) -> (i32, i32) {
    let mut size = windows::Win32::Foundation::SIZE::default();
    // SAFETY: hdc は有効な DC
    unsafe {
        let _ = GetTextExtentPoint32W(hdc, text, &raw mut size);
    }
    (size.cx, size.cy)
}

/// 表示される文字: アクセスキーの `&` を除く(`&&` は `&` 1 つ)
pub(crate) fn strip_accel(text: &str) -> String {
    let mut shown = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                shown.push('&');
                chars.next();
            }
        } else {
            shown.push(c);
        }
    }
    shown
}

/// チェック・ラジオ・グループボックスを描く
fn paint_button(hwnd: HWND, hdc: HDC, pal: &Palette) {
    // SAFETY: hwnd・hdc は描画中のみ有効。作成したペン・ブラシは使用後に削除する
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let kind = style & BS_TYPE_MASK;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut rc);
        let dpi = dpi_of(hwnd);
        let enabled = IsWindowEnabled(hwnd).as_bool();
        let font = send(hwnd, WM_GETFONT, 0, 0);
        let old_font = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        SetBkMode(hdc, TRANSPARENT);
        let text = window_text(hwnd);
        let ui = send(hwnd, WM_QUERYUISTATE, 0, 0);
        let hide_accel = ui & UISF_HIDEACCEL != 0;
        let fg = if enabled {
            pal.dialog.fg
        } else {
            pal.dialog_disabled.fg
        };
        let hide = if hide_accel {
            DT_HIDEPREFIX
        } else {
            windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(0)
        };
        if kind == BS_GROUPBOX {
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(hdc, &raw mut tm);
            let top = tm.tmHeight / 2;
            let pen = CreatePen(PS_SOLID, 1, darkui::colorref(pal.dialog_border.fg));
            let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
            let null_brush = windows::Win32::Graphics::Gdi::GetStockObject(
                windows::Win32::Graphics::Gdi::NULL_BRUSH,
            );
            let old_brush = SelectObject(hdc, null_brush);
            let _ = Rectangle(hdc, rc.left, rc.top + top, rc.right, rc.bottom);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
            if !text.is_empty() {
                let (w, _) = text_size(hdc, &text);
                let x = rc.left + scale(dpi, 9);
                let mut title = RECT {
                    left: x - scale(dpi, 2),
                    top: rc.top,
                    right: x + w + scale(dpi, 4),
                    bottom: rc.top + tm.tmHeight,
                };
                let back = CreateSolidBrush(darkui::colorref(pal.dialog.bg));
                FillRect(hdc, &raw const title, back);
                let _ = DeleteObject(HGDIOBJ(back.0));
                SetTextColor(hdc, darkui::colorref(fg));
                title.left = x;
                let mut t = text.clone();
                DrawTextW(
                    hdc,
                    &mut t,
                    &raw mut title,
                    DT_SINGLELINE | DT_LEFT | DT_VCENTER | hide,
                );
            }
        } else {
            // 背景(コントロール領域をダイアログ背景色で塗る)
            let back = CreateSolidBrush(darkui::colorref(pal.dialog.bg));
            FillRect(hdc, &raw const rc, back);
            let _ = DeleteObject(HGDIOBJ(back.0));
            let radio = matches!(kind, BS_RADIOBUTTON | BS_AUTORADIOBUTTON);
            let size = scale(dpi, 13);
            let top = rc.top + ((rc.bottom - rc.top) - size) / 2;
            let (bx, by) = (rc.left + scale(dpi, 1), top);
            let line = if enabled {
                pal.dialog_border.fg
            } else {
                pal.dialog_disabled.fg
            };
            let pen = CreatePen(PS_SOLID, 1, darkui::colorref(line));
            let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
            let field = CreateSolidBrush(darkui::colorref(pal.dialog_field.bg));
            let old_brush = SelectObject(hdc, HGDIOBJ(field.0));
            if radio {
                let _ = Ellipse(hdc, bx, by, bx + size, by + size);
            } else {
                let _ = Rectangle(hdc, bx, by, bx + size, by + size);
            }
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
            let _ = DeleteObject(HGDIOBJ(field.0));
            let state = send(hwnd, BM_GETCHECK, 0, 0);
            if state != 0 {
                let mark = CreatePen(
                    PS_SOLID,
                    scale(dpi, 2).max(1),
                    darkui::colorref(if enabled {
                        pal.dialog.fg
                    } else {
                        pal.dialog_disabled.fg
                    }),
                );
                let old = SelectObject(hdc, HGDIOBJ(mark.0));
                if radio {
                    let mb = CreateSolidBrush(darkui::colorref(if enabled {
                        pal.dialog.fg
                    } else {
                        pal.dialog_disabled.fg
                    }));
                    let old_b = SelectObject(hdc, HGDIOBJ(mb.0));
                    let m = size / 4 + 1;
                    let _ = Ellipse(hdc, bx + m, by + m, bx + size - m, by + size - m);
                    SelectObject(hdc, old_b);
                    let _ = DeleteObject(HGDIOBJ(mb.0));
                } else if state == 1 {
                    let _ = MoveToEx(hdc, bx + size * 2 / 10, by + size * 55 / 100, None);
                    let _ = LineTo(hdc, bx + size * 42 / 100, by + size * 78 / 100);
                    let _ = LineTo(hdc, bx + size * 82 / 100, by + size * 24 / 100);
                } else {
                    let _ = MoveToEx(hdc, bx + size / 4, by + size / 2, None);
                    let _ = LineTo(hdc, bx + size * 3 / 4, by + size / 2);
                }
                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(mark.0));
            }
            // 文字
            let mut tr = RECT {
                left: bx + size + scale(dpi, 6),
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom,
            };
            SetTextColor(hdc, darkui::colorref(fg));
            let mut t = text.clone();
            DrawTextW(
                hdc,
                &mut t,
                &raw mut tr,
                DT_SINGLELINE | DT_LEFT | DT_VCENTER | hide,
            );
            let state_flags = send(hwnd, BM_GETSTATE, 0, 0);
            if state_flags & BST_FOCUS != 0 && ui & UISF_HIDEFOCUS == 0 {
                let (w, h) = text_size(hdc, &text);
                let focus = RECT {
                    left: tr.left - scale(dpi, 2),
                    top: (rc.top + rc.bottom - h) / 2 - 1,
                    right: tr.left + w + scale(dpi, 2),
                    bottom: (rc.top + rc.bottom + h) / 2 + 1,
                };
                draw_focus_mark(hdc, &focus);
            }
        }
        if let Some(old) = old_font {
            SelectObject(hdc, old);
        }
    }
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            // グループボックスは背景を塗らない(内部コントロールと重なるため)。それ以外は描画時に塗る
            return LRESULT(1);
        }
        WM_PAINT | WM_PRINTCLIENT => {
            if let Some(pal) = darkui::palette() {
                // SAFETY: hwnd はこのウィンドウ。描画後に `EndPaint` する
                unsafe {
                    if msg == WM_PAINT {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &raw mut ps);
                        paint_button(hwnd, hdc, &pal);
                        let _ = EndPaint(hwnd, &raw const ps);
                    } else {
                        paint_button(hwnd, HDC(wparam.0 as *mut c_void), &pal);
                    }
                }
                return LRESULT(0);
            }
        }
        // コントロールが自前描画することがあるメッセージ。元プロシージャ実行後にダークモードなら再描画する
        WM_ENABLE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN | WM_KEYUP | WM_SETFOCUS
        | WM_KILLFOCUS | WM_MOUSEMOVE | WM_MOUSELEAVE | BM_SETCHECK | BM_SETSTATE | BM_CLICK
        | WM_UPDATEUISTATE | WM_SETTEXT => {
            // SAFETY: 受け取ったメッセージを元の処理へ渡してから再描画する
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if darkui::is_dark() {
                // SAFETY: hwnd はこのウィンドウ
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, msg == WM_ENABLE);
                    let _ = UpdateWindow(hwnd);
                }
            }
            return r;
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(button_proc), SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// ---- 数字の欄の上下ボタン ----

/// スピンボタン(上下ボタン)を自前描画するサブクラス識別子
const UPDOWN_SUBCLASS_ID: usize = 0x5265_7082;

/// スピンボタンをダークモード時のみ自前描画する(クリック・矢印キー動作はコントロール本体に任せる)
fn set_updown_paint(hwnd: HWND, on: bool) {
    // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
    unsafe {
        if on {
            let _ = SetWindowSubclass(hwnd, Some(updown_proc), UPDOWN_SUBCLASS_ID, 0);
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(updown_proc), UPDOWN_SUBCLASS_ID);
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// 三角(`up` なら上向き)を塗る
fn triangle(hdc: HDC, cx: i32, cy: i32, half: i32, up: bool, color: reppuu_platform::Color) {
    let (tip, base) = if up {
        (cy - half / 2 - 1, cy + half / 2)
    } else {
        (cy + half / 2 + 1, cy - half / 2)
    };
    let pts = [
        windows::Win32::Foundation::POINT { x: cx, y: tip },
        windows::Win32::Foundation::POINT {
            x: cx - half,
            y: base,
        },
        windows::Win32::Foundation::POINT {
            x: cx + half,
            y: base,
        },
    ];
    // SAFETY: hdc は描画中のみ有効な DC。作成したペン・ブラシは使用後に削除する
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, darkui::colorref(color));
        let brush = CreateSolidBrush(darkui::colorref(color));
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let old_brush = SelectObject(hdc, HGDIOBJ(brush.0));
        let _ = windows::Win32::Graphics::Gdi::Polygon(hdc, &pts);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

fn paint_updown(hwnd: HWND, hdc: HDC, pal: &Palette) {
    // SAFETY: hwnd・hdc は描画中のみ有効。作成したブラシは使用後に削除する
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut rc);
        let enabled = IsWindowEnabled(hwnd).as_bool();
        let back = CreateSolidBrush(darkui::colorref(pal.button.bg));
        FillRect(hdc, &raw const rc, back);
        let _ = DeleteObject(HGDIOBJ(back.0));
        let line = CreateSolidBrush(darkui::colorref(pal.dialog_border.fg));
        FrameRect(hdc, &raw const rc, line);
        let mid = (rc.top + rc.bottom) / 2;
        let divider = RECT {
            left: rc.left,
            top: mid,
            right: rc.right,
            bottom: mid + 1,
        };
        FillRect(hdc, &raw const divider, line);
        let _ = DeleteObject(HGDIOBJ(line.0));
        let fg = if enabled {
            pal.dialog.fg
        } else {
            pal.dialog_disabled.fg
        };
        let cx = (rc.left + rc.right) / 2;
        let half = ((rc.right - rc.left) / 4).max(2);
        triangle(hdc, cx, (rc.top + mid) / 2, half, true, fg);
        triangle(hdc, cx, (mid + rc.bottom) / 2, half, false, fg);
    }
}

unsafe extern "system" fn updown_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT | WM_PRINTCLIENT => {
            if let Some(pal) = darkui::palette() {
                // SAFETY: hwnd はこのウィンドウ。描画後に `EndPaint` する
                unsafe {
                    if msg == WM_PAINT {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &raw mut ps);
                        paint_updown(hwnd, hdc, &pal);
                        let _ = EndPaint(hwnd, &raw const ps);
                    } else {
                        paint_updown(hwnd, HDC(wparam.0 as *mut c_void), &pal);
                    }
                }
                return LRESULT(0);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(updown_proc), UPDOWN_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn fill_rect(hdc: HDC, rc: &RECT, color: Color) {
    // SAFETY: hdc は有効な DC。作成したブラシは使用後に削除する
    unsafe {
        let b = CreateSolidBrush(darkui::colorref(color));
        FillRect(hdc, rc, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

// ---- 入力欄・ツリー・一覧の外枠 ----

/// 外枠を自前描画するサブクラス識別子
const BORDER_SUBCLASS_ID: usize = 0x5265_7081;
/// ウィンドウスタイル
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;

/// コントロール外枠(`WS_EX_CLIENTEDGE` は 2px、`WS_BORDER` は 1px)をダークモード時のみ自前描画する
fn set_border_paint(hwnd: HWND, on: bool) {
    // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
    unsafe {
        if on {
            let _ = SetWindowSubclass(hwnd, Some(border_proc), BORDER_SUBCLASS_ID, 0);
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(border_proc), BORDER_SUBCLASS_ID);
        }
    }
}

fn paint_border(hwnd: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    // SAFETY: hwnd は有効なウィンドウ。取得した DC は解放し、作成したブラシは削除する
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let thickness = if ex & WS_EX_CLIENTEDGE != 0 {
            2
        } else if style & WS_BORDER != 0 {
            1
        } else {
            return;
        };
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &raw mut wr).is_err() {
            return;
        }
        let hdc = GetWindowDC(Some(hwnd));
        if hdc.is_invalid() {
            return;
        }
        let brush = CreateSolidBrush(darkui::colorref(pal.dialog_border.fg));
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: wr.right - wr.left,
            bottom: wr.bottom - wr.top,
        };
        for _ in 0..thickness {
            FrameRect(hdc, &raw const rc, brush);
            rc.left += 1;
            rc.top += 1;
            rc.right -= 1;
            rc.bottom -= 1;
        }
        let _ = DeleteObject(HGDIOBJ(brush.0));
        ReleaseDC(Some(hwnd), hdc);
    }
}

unsafe extern "system" fn border_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_NCPAINT => {
            // SAFETY: 受け取ったメッセージを元の処理へ渡してから外枠を描画する
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            paint_border(hwnd);
            return r;
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(border_proc), BORDER_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// ---- リストビュー(使えないときの地と文字) ----

/// リストビューの有効・無効に応じて色を切り替えるサブクラス識別子
const LIST_SUBCLASS_ID: usize = 0x5265_7090;

/// ダークモード時、無効状態のリストビューの背景を `dialog_field`、文字を `dialog_disabled` にするサブクラスを付け外しする。
/// OS は無効状態のリストビュー背景を、設定色ではなくボタン色で塗ってしまうため
fn set_list_disabled_paint(hwnd: HWND, on: bool) {
    // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
    unsafe {
        if on {
            let _ = SetWindowSubclass(hwnd, Some(list_proc), LIST_SUBCLASS_ID, 0);
            apply_list_text_color(hwnd);
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(list_proc), LIST_SUBCLASS_ID);
        }
    }
}

/// 有効・無効状態に合わせてリストビューの文字色を設定する(ダークモード時)
fn apply_list_text_color(hwnd: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    // SAFETY: hwnd は有効なウィンドウ
    let enabled = unsafe { IsWindowEnabled(hwnd).as_bool() };
    let color = if enabled {
        pal.dialog_field.fg
    } else {
        pal.dialog_disabled.fg
    };
    send(
        hwnd,
        LVM_SETTEXTCOLOR,
        0,
        darkui::colorref(color).0 as isize,
    );
}

unsafe extern "system" fn list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ENABLE => {
            // SAFETY: 受け取ったメッセージを元の処理へ渡してから文字色を更新し再描画する
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            apply_list_text_color(hwnd);
            // SAFETY: hwnd はこのウィンドウ
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
            return r;
        }
        WM_ERASEBKGND => {
            // 無効時は OS がボタン色で塗ってしまうため、背景を自前描画する
            // SAFETY: hwnd は有効なウィンドウ
            let enabled = unsafe { IsWindowEnabled(hwnd).as_bool() };
            if !enabled && let Some(pal) = darkui::palette() {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                // SAFETY: hwnd・hdc は有効。作成したブラシは使用後に削除する
                unsafe {
                    if GetClientRect(hwnd, &raw mut rc).is_ok() {
                        let b = CreateSolidBrush(darkui::colorref(pal.dialog_field.bg));
                        FillRect(hdc, &raw const rc, b);
                        let _ = DeleteObject(HGDIOBJ(b.0));
                        return LRESULT(1);
                    }
                }
            }
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(list_proc), LIST_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// ---- 文字のラベル(使えないときの平らな描き方) ----

/// ラベルを自前描画するサブクラス識別子
const STATIC_SUBCLASS_ID: usize = 0x5265_7084;
/// `static` のスタイル種別(下位 5 ビット)・フラグ
const SS_TYPE_MASK: u32 = 0x1F;
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_ELLIPSIS_MASK: u32 = 0xC000;

/// 静的ラベルをダークモード時の無効状態のみ自前描画する
fn set_static_paint(hwnd: HWND, on: bool) {
    // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
    unsafe {
        if on {
            let _ = SetWindowSubclass(hwnd, Some(static_proc), STATIC_SUBCLASS_ID, 0);
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(static_proc), STATIC_SUBCLASS_ID);
        }
    }
}

/// `static` のスタイルから、文字の描き方を決める。文字のラベル(左・中央・右・折り返さない)以外は None
fn static_draw_flags(style: u32) -> Option<DRAW_TEXT_FORMAT> {
    let mut flags = match style & SS_TYPE_MASK {
        0 => DT_LEFT | DT_WORDBREAK,
        1 => DT_CENTER | DT_WORDBREAK,
        2 => DT_RIGHT | DT_WORDBREAK,
        // 折り返さない左寄せ(`SS_SIMPLE`・`SS_LEFTNOWORDWRAP`)
        0xB | 0xC => DT_LEFT | DT_SINGLELINE,
        _ => return None,
    };
    if style & SS_NOPREFIX != 0 {
        flags |= DT_NOPREFIX;
    }
    if style & SS_CENTERIMAGE != 0 {
        flags = (flags & !DT_WORDBREAK) | DT_SINGLELINE | DT_VCENTER;
    }
    if style & SS_ELLIPSIS_MASK == SS_ENDELLIPSIS {
        flags |= DT_END_ELLIPSIS;
    }
    Some(flags)
}

/// 使えないラベルを、地の上に `dialog_disabled` の平らな文字で描く
fn paint_disabled_static(hwnd: HWND, hdc: HDC, pal: &Palette, flags: DRAW_TEXT_FORMAT) {
    // SAFETY: hwnd・hdc は描画の間だけ有効
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut rc);
        fill_rect(hdc, &rc, pal.dialog.bg);
        let font = send(hwnd, WM_GETFONT, 0, 0);
        let old_font = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        let hide = if send(hwnd, WM_QUERYUISTATE, 0, 0) & UISF_HIDEACCEL != 0 {
            DT_HIDEPREFIX
        } else {
            DRAW_TEXT_FORMAT(0)
        };
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, darkui::colorref(pal.dialog_disabled.fg));
        let mut text = window_text(hwnd);
        DrawTextW(hdc, &mut text, &raw mut rc, flags | hide);
        if let Some(old) = old_font {
            SelectObject(hdc, old);
        }
    }
}

unsafe extern "system" fn static_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_PAINT | WM_PRINTCLIENT => {
            // SAFETY: hwnd はこのウィンドウ
            let (enabled, style) = unsafe {
                (
                    IsWindowEnabled(hwnd).as_bool(),
                    GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
                )
            };
            if let (Some(pal), false, Some(flags)) =
                (darkui::palette(), enabled, static_draw_flags(style))
            {
                // SAFETY: hwnd はこのウィンドウ。描画後に `EndPaint` する
                unsafe {
                    if msg == WM_PAINT {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &raw mut ps);
                        paint_disabled_static(hwnd, hdc, &pal, flags);
                        let _ = EndPaint(hwnd, &raw const ps);
                    } else {
                        paint_disabled_static(hwnd, HDC(wparam.0 as *mut c_void), &pal, flags);
                    }
                }
                return LRESULT(0);
            }
        }
        WM_ENABLE => {
            // SAFETY: 受け取ったメッセージを元の処理へ渡してから再描画する
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            // SAFETY: hwnd はこのウィンドウ
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
            return r;
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(static_proc), STATIC_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// ---- 一覧の列の見出し ----

/// 見出しを自前描画するサブクラス識別子
const HEADER_SUBCLASS_ID: usize = 0x5265_7085;
const HDM_GETITEMCOUNT: u32 = 0x1200;
const HDM_GETITEMRECT: u32 = 0x1207;
const HDM_GETITEMW: u32 = 0x120B;
const HDI_FORMAT: u32 = 0x0004;
const HDI_TEXT: u32 = 0x0002;
const HDF_JUSTIFYMASK: i32 = 0x0003;
const HDF_RIGHT: i32 = 0x0001;
const HDF_CENTER: i32 = 0x0002;

/// `HDITEMW` と同じ並びの構造体(見出しの項目の文字と寄せ方を取るのに使う)
#[repr(C)]
struct HeaderItem {
    mask: u32,
    cxy: i32,
    psz_text: *mut u16,
    hbm: isize,
    cch_text_max: i32,
    fmt: i32,
    lparam: isize,
    i_image: i32,
    i_order: i32,
    type_: u32,
    pv_filter: *mut c_void,
    state: u32,
}

/// リストビューの列ヘッダをダークモード時のみ自前描画する
fn set_header_paint(hwnd: HWND, on: bool) {
    // SAFETY: サブクラスは自前の関数。ライトモード復元時は解除する
    unsafe {
        if on {
            let _ = SetWindowSubclass(hwnd, Some(header_proc), HEADER_SUBCLASS_ID, 0);
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(header_proc), HEADER_SUBCLASS_ID);
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// 見出しの区切り線の太さ(画素)
fn header_line(dpi: i32) -> i32 {
    scale(dpi, 1).max(1)
}

/// 見出しの文字を描く四角の、項目の四角からの余白(左, 右)。右は区切り線の分を含む
fn header_text_margins(dpi: i32) -> (i32, i32) {
    let pad = scale(dpi, 6);
    (pad, pad + header_line(dpi))
}

/// 見出し文字の左右に必要な余白の合計(px)。ダークモードでの見出し描画時と同じ規則
pub(crate) fn header_text_margin(header: HWND) -> i32 {
    let (left, right) = header_text_margins(dpi_of(header));
    left + right
}

/// 見出しの項目 `index` の文字と寄せ方(`HDF_*`)を読む(読めなければ None)
pub(crate) fn header_item(header: HWND, index: usize) -> Option<(Vec<u16>, i32)> {
    let mut buf = [0u16; 260];
    let mut item = HeaderItem {
        mask: HDI_TEXT | HDI_FORMAT,
        cxy: 0,
        psz_text: buf.as_mut_ptr(),
        hbm: 0,
        cch_text_max: buf.len() as i32,
        fmt: 0,
        lparam: 0,
        i_image: 0,
        i_order: 0,
        type_: 0,
        pv_filter: std::ptr::null_mut(),
        state: 0,
    };
    // item・buf は呼び出し中のみ有効で、psz_text は buf のサイズ分のバッファ
    let ok = send(header, HDM_GETITEMW, index, &raw mut item as isize);
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some((buf[..len].to_vec(), item.fmt))
}

/// 一覧の列の幅を、中身に合わせる
pub(crate) const LVSCW_AUTOSIZE: isize = -1;
/// 一覧の列の幅を、見出しに合わせる(最後の列は一覧の右端まで広げる)
const LVSCW_AUTOSIZE_USEHEADER: isize = -2;

/// 見出しの文字が切れずに収まる列 `column` の幅(px): 見出し文字の幅 + 左右余白。
/// ヘッダウィンドウのテキストとフォントで計測するため、一覧が非表示でも算出可能。計測不能時は 0
pub(crate) fn header_need(list: HWND, column: usize) -> i32 {
    let header = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut c_void);
    if header.is_invalid() {
        return 0;
    }
    let Some((text, _)) = header_item(header, column) else {
        return 0;
    };
    let font = send(header, WM_GETFONT, 0, 0);
    // SAFETY: header は一覧のヘッダウィンドウ。取得した DC は使用後に返却し、選択したフォントは復元する
    let width = unsafe {
        let hdc = GetDC(Some(header));
        let old = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        let (width, _) = text_size(hdc, &text);
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        ReleaseDC(Some(header), hdc);
        width
    };
    width + header_text_margin(header)
}

/// 列の幅を、中身・見出しに合わせた幅・見出しの文字の幅のうち一番広いものにする
/// (最後の列は、見出しに合わせたうえで一覧の右端まで広げる)
pub(crate) fn fit_columns(list: HWND, count: usize) {
    let width_of = |i: usize, mode: isize| {
        send(list, LVM_SETCOLUMNWIDTH, i, mode);
        send(list, LVM_GETCOLUMNWIDTH, i, 0) as i32
    };
    for i in 0..count {
        if i + 1 == count {
            send(list, LVM_SETCOLUMNWIDTH, i, LVSCW_AUTOSIZE_USEHEADER);
            continue;
        }
        let content = width_of(i, LVSCW_AUTOSIZE);
        let header = width_of(i, LVSCW_AUTOSIZE_USEHEADER);
        let width = content.max(header).max(header_need(list, i));
        send(list, LVM_SETCOLUMNWIDTH, i, width as isize);
    }
}

/// 見出しの項目ごとに、地・文字・右の区切り線を描く。下端に線を引く
fn paint_header(hwnd: HWND, hdc: HDC, pal: &Palette) {
    let dpi = dpi_of(hwnd);
    let line = header_line(dpi);
    let (margin_left, margin_right) = header_text_margins(dpi);
    // SAFETY: hwnd・hdc は描画の間だけ有効。項目の構造体・文字の置き場は呼び出しの間だけ使う
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut client);
        fill_rect(hdc, &client, pal.button.bg);
        let font = send(hwnd, WM_GETFONT, 0, 0);
        let old_font = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, darkui::colorref(pal.dialog.fg));
        let count = send(hwnd, HDM_GETITEMCOUNT, 0, 0).max(0) as usize;
        for i in 0..count {
            let mut rc = RECT::default();
            if send(hwnd, HDM_GETITEMRECT, i, &raw mut rc as isize) == 0 {
                continue;
            }
            let Some((mut text, fmt)) = header_item(hwnd, i) else {
                continue;
            };
            let align = match fmt & HDF_JUSTIFYMASK {
                HDF_RIGHT => DT_RIGHT,
                HDF_CENTER => DT_CENTER,
                _ => DT_LEFT,
            };
            let mut tr = RECT {
                left: rc.left + margin_left,
                right: rc.right - margin_right,
                ..rc
            };
            DrawTextW(
                hdc,
                &mut text,
                &raw mut tr,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
            );
            let sep = RECT {
                left: rc.right - line,
                ..rc
            };
            fill_rect(hdc, &sep, pal.dialog_border.fg);
        }
        let bottom = RECT {
            top: client.bottom - line,
            ..client
        };
        fill_rect(hdc, &bottom, pal.dialog_border.fg);
        if let Some(old) = old_font {
            SelectObject(hdc, old);
        }
    }
}

unsafe extern "system" fn header_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            if darkui::is_dark() {
                return LRESULT(1);
            }
        }
        WM_PAINT | WM_PRINTCLIENT => {
            if let Some(pal) = darkui::palette() {
                // SAFETY: hwnd はこのウィンドウ。描画後に `EndPaint` する
                unsafe {
                    if msg == WM_PAINT {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &raw mut ps);
                        paint_header(hwnd, hdc, &pal);
                        let _ = EndPaint(hwnd, &raw const ps);
                    } else {
                        paint_header(hwnd, HDC(wparam.0 as *mut c_void), &pal);
                    }
                }
                return LRESULT(0);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(header_proc), HEADER_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// ---- 設定ダイアログの見出し・ページの一覧の行 ----

/// ダイアログの地の色(ライトは OS の `COLOR_3DFACE`)
fn dialog_back(pal: Option<&Palette>) -> Color {
    if let Some(p) = pal {
        p.dialog.bg
    } else {
        // SAFETY: 引数は色の番号だけ(COLOR_3DFACE)
        let v = unsafe {
            windows::Win32::Graphics::Gdi::GetSysColor(
                windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX(15),
            )
        };
        Color::rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8)
    }
}

/// OS の強調色(`COLOR_HIGHLIGHT`)
fn highlight_color() -> Color {
    // SAFETY: 引数は色の番号だけ(COLOR_HIGHLIGHT)
    let v = unsafe {
        windows::Win32::Graphics::Gdi::GetSysColor(windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX(
            13,
        ))
    };
    Color::rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8)
}

/// ページの中の見出しの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeadingKind {
    /// 見出し: 太字の題と、その下の細い横線
    Section,
    /// ページの題: 大きめの太字(線は無い)
    PageTitle,
}

/// ページ内見出しを描画する(オーナーの `WM_DRAWITEM` から呼ぶ)。ダーク・ライトとも自前描画する。`text` は表示文字列
/// (アクセスキーの印は除去済み)、`font` は見出しフォント。線色は `dialog_border`、太さは表示スケールに合わせる
pub(crate) fn paint_heading(
    dis: &windows::Win32::UI::Controls::DRAWITEMSTRUCT,
    kind: HeadingKind,
    text: &str,
    font: windows::Win32::Graphics::Gdi::HFONT,
) {
    let pal = darkui::palette();
    let back = dialog_back(pal.as_ref());
    let pal = pal.unwrap_or(Palette::LIGHT);
    let (hdc, rc) = (dis.hDC, dis.rcItem);
    let dpi = dpi_of(dis.hwndItem);
    let line = scale(dpi, 1).max(1);
    fill_rect(hdc, &rc, back);
    let section = kind == HeadingKind::Section;
    let mut tr = RECT {
        bottom: rc.bottom - if section { line + scale(dpi, 2) } else { 0 },
        ..rc
    };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: hdc は描画中のみ有効な DC。選択したフォントは元に戻す
    unsafe {
        let old = (!font.is_invalid()).then(|| SelectObject(hdc, HGDIOBJ(font.0)));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, darkui::colorref(pal.dialog.fg));
        DrawTextW(
            hdc,
            &mut wide,
            &raw mut tr,
            DT_SINGLELINE | DT_LEFT | DT_BOTTOM | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
    }
    if section {
        let bar = RECT {
            top: rc.bottom - line,
            ..rc
        };
        fill_rect(hdc, &bar, pal.dialog_border.fg);
    }
}

/// ページ一覧の 1 行を描画する(オーナーの `WM_DRAWITEM` から呼ぶ)。ダーク・ライトとも自前描画する。
/// 選択行は `button` 背景で塗り、左端に OS 強調色の縦インジケータを付ける。`sub` があれば `text` の下に薄い文字で添える。
/// フォーカス矩形は一覧にフォーカスがあるとき(`ODS_FOCUS`)のみ描画する
pub(crate) fn paint_list_row(
    dis: &windows::Win32::UI::Controls::DRAWITEMSTRUCT,
    text: &str,
    sub: &str,
) {
    // 行が無いとき(`itemID` が -1)は、地だけ塗る
    let dark_pal = darkui::palette();
    let dark = dark_pal.is_some();
    let pal = dark_pal.unwrap_or(Palette::LIGHT);
    let (hdc, rc) = (dis.hDC, dis.rcItem);
    let dpi = dpi_of(dis.hwndItem);
    let state = dis.itemState.0;
    let selected = state & 0x1 != 0;
    fill_rect(
        hdc,
        &rc,
        if selected {
            pal.button.bg
        } else {
            pal.dialog_field.bg
        },
    );
    if dis.itemID == u32::MAX {
        return;
    }
    if selected {
        let inset = scale(dpi, 4);
        let bar = RECT {
            left: rc.left,
            top: rc.top + inset,
            right: rc.left + scale(dpi, 3).max(2),
            bottom: rc.bottom - inset,
        };
        fill_rect(hdc, &bar, highlight_color());
    }
    let flags = DT_SINGLELINE | DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS;
    let (left, right) = (rc.left + scale(dpi, 12), rc.right - scale(dpi, 6));
    let draw = |s: &str, mut r: RECT, extra, color: Color| {
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: hdc は描画の間だけ有効な DC
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, darkui::colorref(color));
            DrawTextW(hdc, &mut wide, &raw mut r, flags | extra);
        }
    };
    if sub.is_empty() {
        let tr = RECT { left, right, ..rc };
        draw(text, tr, DT_VCENTER, pal.dialog_field.fg);
    } else {
        let mid = (rc.top + rc.bottom) / 2;
        let upper = RECT {
            left,
            right,
            bottom: mid,
            ..rc
        };
        let lower = RECT {
            left,
            right,
            top: mid,
            ..rc
        };
        draw(text, upper, DT_BOTTOM, pal.dialog_field.fg);
        draw(sub, lower, DT_TOP, pal.dialog_disabled.fg);
    }
    // フォーカスの印(`ODS_FOCUS`)。`ODS_NOFOCUSRECT` のときは描かない
    if state & ODS_FOCUS != 0 && state & ODS_NOFOCUSRECT == 0 {
        if dark {
            // 反転(XOR)で描くと地の色によって色が変わるので、ダークでは配色の文字の色の点線で描く
            let inner = RECT {
                left: rc.left + 1,
                top: rc.top + 1,
                right: rc.right - 1,
                bottom: rc.bottom - 1,
            };
            draw_dotted_frame(hdc, &inner, pal.dialog_field.fg);
        } else {
            // SAFETY: hdc は描画の間だけ有効な DC
            unsafe {
                let _ = DrawFocusRect(hdc, &raw const rc);
            }
        }
    }
}

/// `DRAWITEMSTRUCT::itemState` のフラグ(フォーカスあり・フォーカス矩形を描画しない)
const ODS_FOCUS: u32 = 0x10;
const ODS_NOFOCUSRECT: u32 = 0x200;

/// フォーカス矩形を描画する。ダーク時は XOR 反転を避けて配色文字色の点線、ライト時は OS 標準の描画を使う
fn draw_focus_mark(hdc: HDC, rc: &RECT) {
    match darkui::palette() {
        Some(pal) => draw_dotted_frame(hdc, rc, pal.dialog_field.fg),
        None => {
            // SAFETY: hdc は描画の間だけ有効な DC
            unsafe {
                let _ = DrawFocusRect(hdc, rc);
            }
        }
    }
}

/// 指定の色の点線で、四角の枠を描く(中は塗らない)
fn draw_dotted_frame(hdc: HDC, rc: &RECT, color: Color) {
    // SAFETY: hdc は描画中のみ有効な DC。作成したペンは使用後に削除する
    unsafe {
        let pen = CreatePen(PS_DOT, 1, darkui::colorref(color));
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let null_brush = GetStockObject(NULL_BRUSH);
        let old_brush = SelectObject(hdc, null_brush);
        // 点の間を地で塗りつぶさない
        SetBkMode(hdc, TRANSPARENT);
        let _ = Rectangle(hdc, rc.left, rc.top, rc.right, rc.bottom);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }
}

// ---- 色の見本 ----

/// 色の見本の色の決め: (縁, 四角, 地)。使えないときは縁を `dialog_disabled`、四角を地と混ぜて薄くする
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SwatchColors {
    border: Color,
    fill: Color,
    back: Color,
}

/// 2 つの色の真ん中
fn fade(a: Color, b: Color) -> Color {
    let mid = |x: u8, y: u8| ((u16::from(x) + u16::from(y)) / 2) as u8;
    Color::rgb(mid(a.r, b.r), mid(a.g, b.g), mid(a.b, b.b))
}

fn swatch_colors(pal: &Palette, back: Color, color: Color, enabled: bool) -> SwatchColors {
    if enabled {
        SwatchColors {
            border: pal.dialog_border.fg,
            fill: color,
            back,
        }
    } else {
        SwatchColors {
            border: pal.dialog_disabled.fg,
            fill: fade(color, back),
            back,
        }
    }
}

/// 色見本ボタンを描画する(オーナーの `WM_DRAWITEM` から呼ぶ)。ダーク・ライトとも自前描画する。
/// ライト時はダイアログ背景色(システムカラー)、枠線はライトの `dialog_border`
pub(crate) fn paint_swatch(dis: &windows::Win32::UI::Controls::DRAWITEMSTRUCT, color: Color) {
    let state = dis.itemState.0;
    let (pressed, disabled, focused) = (state & 0x1 != 0, state & 0x4 != 0, state & 0x10 != 0);
    let pal = darkui::palette();
    let pal_is_none = pal.is_none();
    let back = dialog_back(pal.as_ref());
    let c = swatch_colors(&pal.unwrap_or(Palette::LIGHT), back, color, !disabled);
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let dpi = dpi_of(dis.hwndItem);
    let line = scale(dpi, 1).max(1);
    let inset = scale(dpi, if pressed { 4 } else { 3 });
    // ライトは親の地で塗る。塗れなければ、システムの色で塗る
    // SAFETY: hwndItem は描画中のコントロール、hdc は描画中のみ有効な DC、rc は DC 座標の矩形
    let themed = pal_is_none
        && unsafe { DrawThemeParentBackground(dis.hwndItem, hdc, Some(&raw const rc)).is_ok() };
    if !themed {
        fill_rect(hdc, &rc, c.back);
    }
    // 縁(押している間は 1 画素ぶん太く)
    let mut edge = rc;
    for _ in 0..(line + i32::from(pressed)) {
        // SAFETY: hdc は描画中のみ有効。作成したブラシは使用後に削除する
        unsafe {
            let b = CreateSolidBrush(darkui::colorref(c.border));
            FrameRect(hdc, &raw const edge, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
        edge = RECT {
            left: edge.left + 1,
            top: edge.top + 1,
            right: edge.right - 1,
            bottom: edge.bottom - 1,
        };
    }
    let inner = RECT {
        left: rc.left + inset,
        top: rc.top + inset,
        right: rc.right - inset,
        bottom: rc.bottom - inset,
    };
    fill_rect(hdc, &inner, c.fill);
    if focused {
        let f = RECT {
            left: rc.left + inset - 1,
            top: rc.top + inset - 1,
            right: rc.right - inset + 1,
            bottom: rc.bottom - inset + 1,
        };
        draw_focus_mark(hdc, &f);
    }
}

/// ウィンドウ全体を背景色で塗る(アウトラインウィンドウの背景など)。`WM_ERASEBKGND` から呼ぶ
pub(crate) fn erase_background(hwnd: HWND, hdc: HDC) -> bool {
    let Some(pal) = darkui::palette() else {
        return false;
    };
    let mut rc = RECT::default();
    // SAFETY: hwnd・hdc は有効。作成したブラシは使用後に削除する
    unsafe {
        if GetClientRect(hwnd, &raw mut rc).is_err() {
            return false;
        }
        let b = CreateSolidBrush(darkui::colorref(pal.dialog.bg));
        FillRect(hdc, &raw const rc, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
    true
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/darkdlg/tests.rs"]
mod tests;
