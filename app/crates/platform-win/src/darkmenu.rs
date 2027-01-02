//! ダークモード時にメニュー項目をオーナードローで描画する(`MF_OWNERDRAW` を付与し、`WM_MEASUREITEM`・`WM_DRAWITEM` で描画)。
//! ライトモード時は項目を変更せず OS 標準の描画を使う。
//!
//! 項目文字列は項目データ(`OwnerItem`)に保持する。データは `Box` の生ポインタとして項目に持たせ、
//! ライト描画への復元時や項目削除時に解放する。メニュー背景は `SetMenuInfo` の `MIM_BACKGROUND` で設定する。
//! アクセスキー(`&`)は OS が文字列を持たない代わりに `WM_MENUCHAR` で検索する。

use std::ffi::c_void;

use reppuu_platform::{Color, ICON_DISABLED_OPACITY, ICON_FULL_OPACITY, Palette};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, FrameRect, GetWindowDC, HBITMAP};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreatePen, CreateSolidBrush, DT_HIDEPREFIX, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, Ellipse, ExcludeClipRect,
    FillRect, GetDC, GetTextExtentPoint32W, GetTextMetricsW, HBRUSH, HDC, HFONT, HGDIOBJ, LineTo,
    MoveToEx, PS_SOLID, Polygon, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW,
    TRANSPARENT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, DeleteMenu, DestroyMenu, GetClassNameW, GetClientRect,
    GetMenuItemCount, GetMenuItemInfoW, GetSubMenu, GetWindowRect, HHOOK, HMENU, MENU_ITEM_FLAGS,
    MENUINFO, MENUITEMINFOW, MF_BYPOSITION, MF_OWNERDRAW, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MFT_OWNERDRAW, MFT_RADIOCHECK, MFT_SEPARATOR, MFT_STRING, MIIM_BITMAP, MIIM_DATA, MIIM_FTYPE,
    MIIM_STRING, MIIM_SUBMENU, MIM_APPLYTOSUBMENUS, MIM_BACKGROUND, NONCLIENTMETRICSW,
    SPI_GETNONCLIENTMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetMenuInfo, SetMenuItemInfoW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_CBT, WM_DRAWITEM, WM_MEASUREITEM, WM_MENUCHAR,
    WM_NCDESTROY, WM_NCPAINT,
};
use windows::core::PCWSTR;

use crate::darkui;
use crate::menuicon;
use crate::wide::to_wide;

/// `DRAWITEMSTRUCT::itemState` のフラグ
const ODS_SELECTED: u32 = 0x0001;
const ODS_GRAYED: u32 = 0x0002;
const ODS_DISABLED: u32 = 0x0004;
const ODS_CHECKED: u32 = 0x0008;
const ODS_HOTLIGHT: u32 = 0x0040;
const ODS_NOACCEL: u32 = 0x0100;
/// `DRAWITEMSTRUCT::CtlType` の「メニュー」
const ODT_MENU: u32 = 1;
/// `WM_MENUCHAR` の戻り値(上位語)
const MNC_EXECUTE: isize = 2;

thread_local! {
    /// メニューバーとは別の右クリックメニュー表示中は真(メニューバーの状態を適用しない目印)
    static POPUP_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn set_popup_active(active: bool) {
    POPUP_ACTIVE.with(|c| c.set(active));
}

pub(crate) fn popup_active() -> bool {
    POPUP_ACTIVE.with(std::cell::Cell::get)
}

/// 項目 1 件のデータ
struct OwnerItem {
    /// 文言(アクセスキーの `&` を含む)
    label: String,
    /// 右にそろえて出すキーの表示
    shortcut: String,
    separator: bool,
    /// ラジオの印で出すか
    radio: bool,
    /// メニューバーの一番上の並びの項目か
    bar: bool,
    /// 下の階層を持つか
    popup: bool,
    /// OS が項目に付けていたビットマップ(ウィンドウメニューの「閉じる」など。`HBMMENU_POPUP_*` 値または実際の HBITMAP)。
    /// ダークモードでは外して保持し、自前で線画アイコンを描く。ライトモード復元時に戻す。無ければ 0
    bitmap: isize,
}

/// 項目ビットマップの特殊値(`HBMMENU_POPUP_CLOSE` など)
const BITMAP_POPUP_CLOSE: isize = 8;
const BITMAP_POPUP_RESTORE: isize = 9;
const BITMAP_POPUP_MAXIMIZE: isize = 10;
const BITMAP_POPUP_MINIMIZE: isize = 11;

fn into_data(item: OwnerItem) -> usize {
    Box::into_raw(Box::new(item)) as usize
}

/// # Safety
/// `data` は 0、または `into_data` が返し、まだ `free_data` していない値
unsafe fn item_at<'a>(data: usize) -> Option<&'a OwnerItem> {
    if data == 0 {
        None
    } else {
        // SAFETY: 呼び出し側の約束
        Some(unsafe { &*(data as *const OwnerItem) })
    }
}

/// # Safety
/// `data` は 0、または `into_data` が返し、まだ返していない値
unsafe fn free_data(data: usize) {
    if data != 0 {
        // SAFETY: 呼び出し側の約束
        drop(unsafe { Box::from_raw(data as *mut OwnerItem) });
    }
}

/// 文言を、タブより前(文言)と後ろ(キーの表示)に分ける
fn split_label(text: &str) -> (String, String) {
    match text.split_once('\t') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (text.to_string(), String::new()),
    }
}

/// `&` のアクセスキーの記号を除いた文字(`&&` は `&` 1 つ)
fn plain_text(label: &str) -> String {
    let mut out = String::new();
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 文言のアクセスキー(`&` の次の文字を小文字にしたもの)
fn mnemonic_of(label: &str) -> Option<char> {
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => {}
                Some(n) => return n.to_lowercase().next(),
                None => return None,
            }
        }
    }
    None
}

// ---- 項目の追加 ----

thread_local! {
    /// ダークでも標準の項目で作っている間か(`with_plain_items`)
    static PLAIN_ITEMS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 項目をオーナードロー項目として作成するか(ダークモードかつ `with_plain_items` のスコープ外のとき)
fn owner_items() -> bool {
    darkui::is_dark() && !PLAIN_ITEMS.with(std::cell::Cell::get)
}

/// `f` の実行中に追加する項目を、ダークモードでも標準項目として作成する。メニューバーはウィンドウ装着前に計測されると幅が決まらないため、
/// 標準項目で構築し、装着後の `convert_tree` でオーナードロー項目へ変換する(その際に再計測される)
pub(crate) fn with_plain_items<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PLAIN_ITEMS.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(PLAIN_ITEMS.with(|c| c.replace(true)));
    f()
}

/// `menu` にテキスト項目を追加する。ダークモードではオーナードロー項目にする。`text` はタブ区切りでキー表示を続けてよい。
/// `flags` は状態フラグ(`MF_GRAYED`・`MF_CHECKED` など。`MF_STRING`・`MF_POPUP` は付けない)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn append_item(
    menu: HMENU,
    flags: MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) -> windows::core::Result<()> {
    if owner_items() {
        let (label, shortcut) = split_label(text);
        let data = into_data(OwnerItem {
            label,
            shortcut,
            separator: false,
            radio: false,
            bar: false,
            popup: false,
            bitmap: 0,
        });
        // SAFETY: 自分で描く項目では、文字列の引数は項目のデータとして保たれる
        let r = unsafe {
            AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(flags.0 | MF_OWNERDRAW.0),
                id,
                PCWSTR(data as *const u16),
            )
        };
        if r.is_err() {
            // SAFETY: 足せなかったので、データは誰にも渡っていない
            unsafe { free_data(data) };
        }
        r
    } else {
        let wide = to_wide(text);
        // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効(AppendMenuW が複製する)
        unsafe {
            AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(flags.0 | MF_STRING.0),
                id,
                PCWSTR(wide.as_ptr()),
            )
        }
    }
}

/// `menu` にセパレータを追加する
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn append_separator(menu: HMENU) -> windows::core::Result<()> {
    if owner_items() {
        let data = into_data(OwnerItem {
            label: String::new(),
            shortcut: String::new(),
            separator: true,
            radio: false,
            bar: false,
            popup: false,
            bitmap: 0,
        });
        // SAFETY: 自分で描く項目では、文字列の引数は項目のデータとして保たれる
        let r = unsafe {
            AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(MF_SEPARATOR.0 | MF_OWNERDRAW.0),
                0,
                PCWSTR(data as *const u16),
            )
        };
        if r.is_err() {
            // SAFETY: 足せなかったので、データは誰にも渡っていない
            unsafe { free_data(data) };
        }
        r
    } else {
        // SAFETY: 区切りは文字列を取らない
        unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) }
    }
}

/// `menu` にサブメニュー `sub` を持つ項目を追加する。`bar` はメニューバー最上位の項目か
///
/// # Safety
/// `menu`・`sub` は有効なメニューのハンドル
pub(crate) unsafe fn append_submenu(
    menu: HMENU,
    sub: HMENU,
    flags: MENU_ITEM_FLAGS,
    text: &str,
    bar: bool,
) -> windows::core::Result<()> {
    if owner_items() {
        let (label, shortcut) = split_label(text);
        let data = into_data(OwnerItem {
            label,
            shortcut,
            separator: false,
            radio: false,
            bar,
            popup: true,
            bitmap: 0,
        });
        // SAFETY: 自分で描く項目では、文字列の引数は項目のデータとして保たれる
        let r = unsafe {
            AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(flags.0 | MF_POPUP.0 | MF_OWNERDRAW.0),
                sub.0 as usize,
                PCWSTR(data as *const u16),
            )
        };
        if r.is_err() {
            // SAFETY: 足せなかったので、データは誰にも渡っていない
            unsafe { free_data(data) };
        }
        r
    } else {
        let wide = to_wide(text);
        // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効(AppendMenuW が複製する)
        unsafe {
            AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(flags.0 | MF_POPUP.0 | MF_STRING.0),
                sub.0 as usize,
                PCWSTR(wide.as_ptr()),
            )
        }
    }
}

// ---- 項目の変換・破棄 ----

/// 項目 `pos` の読み出し結果
struct Entry {
    ftype: u32,
    data: usize,
    sub: HMENU,
    text: String,
    /// OS が付けているビットマップ(無ければ 0)
    bitmap: isize,
}

/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn read_entry(menu: HMENU, pos: u32) -> Option<Entry> {
    // SAFETY: 構造体は大きさを書いて渡す。文字列の長さを先に求めてから読む
    unsafe {
        let size = size_of::<MENUITEMINFOW>() as u32;
        let mut info = MENUITEMINFOW {
            cbSize: size,
            fMask: MIIM_FTYPE | MIIM_DATA | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP,
            ..Default::default()
        };
        GetMenuItemInfoW(menu, pos, true, &raw mut info).ok()?;
        let mut text = String::new();
        if info.fType.0 & (MFT_OWNERDRAW.0 | MFT_SEPARATOR.0) == 0 && info.cch > 0 {
            let mut buf = vec![0u16; info.cch as usize + 1];
            let mut again = MENUITEMINFOW {
                cbSize: size,
                fMask: MIIM_STRING,
                dwTypeData: windows::core::PWSTR(buf.as_mut_ptr()),
                cch: buf.len() as u32,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, pos, true, &raw mut again).is_ok() {
                text = String::from_utf16_lossy(&buf[..again.cch as usize]);
            }
        }
        Some(Entry {
            ftype: info.fType.0,
            data: info.dwItemData,
            sub: info.hSubMenu,
            text,
            bitmap: info.hbmpItem.0 as isize,
        })
    }
}

/// `menu` とサブメニュー配下の項目をダーク(オーナードロー)またはライト(OS 標準)に統一し、背景色を設定する。
/// `bar` は `menu` がメニューバーか
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn convert_tree(menu: HMENU, dark: bool, bar: bool) {
    // SAFETY: 位置は項目の数の範囲。構造体は大きさを書いて渡す
    unsafe {
        set_background(menu, dark);
        let size = size_of::<MENUITEMINFOW>() as u32;
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let Some(entry) = read_entry(menu, pos) else {
                continue;
            };
            let owner = entry.ftype & MFT_OWNERDRAW.0 != 0;
            let separator = entry.ftype & MFT_SEPARATOR.0 != 0;
            if dark && !owner {
                let (label, shortcut) = split_label(&entry.text);
                let data = into_data(OwnerItem {
                    label,
                    shortcut,
                    separator,
                    radio: entry.ftype & MFT_RADIOCHECK.0 != 0,
                    bar,
                    popup: !entry.sub.0.is_null(),
                    // 項目のアイコン(メニュー表示時にライトモードで付与されるもの)は保持しない(ダークモードは自前描画)
                    bitmap: if menuicon::is_ours(entry.bitmap) {
                        0
                    } else {
                        entry.bitmap
                    },
                });
                // OS 標準のビットマップは外す(項目サイズに干渉させないため)。ライト復元時に戻す
                let set = MENUITEMINFOW {
                    cbSize: size,
                    fMask: MIIM_FTYPE | MIIM_DATA | MIIM_BITMAP,
                    fType: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_TYPE(
                        MFT_OWNERDRAW.0 | if separator { MFT_SEPARATOR.0 } else { 0 },
                    ),
                    dwItemData: data,
                    hbmpItem: HBITMAP::default(),
                    ..Default::default()
                };
                if SetMenuItemInfoW(menu, pos, true, &raw const set).is_err() {
                    free_data(data);
                }
            } else if !dark && owner {
                let item = item_at(entry.data);
                let bitmap = item.map_or(0, |i| i.bitmap);
                let (radio, text) = item.map_or((false, String::new()), |i| {
                    let t = if i.shortcut.is_empty() {
                        i.label.clone()
                    } else {
                        format!("{}\t{}", i.label, i.shortcut)
                    };
                    (i.radio, t)
                });
                let mut wide = to_wide(&text);
                let ftype = if separator {
                    MFT_SEPARATOR.0
                } else if radio {
                    MFT_STRING.0 | MFT_RADIOCHECK.0
                } else {
                    MFT_STRING.0
                };
                let set = MENUITEMINFOW {
                    cbSize: size,
                    fMask: MIIM_FTYPE | MIIM_DATA | MIIM_STRING | MIIM_BITMAP,
                    fType: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_TYPE(ftype),
                    dwItemData: 0,
                    hbmpItem: HBITMAP(bitmap as *mut c_void),
                    dwTypeData: windows::core::PWSTR(wide.as_mut_ptr()),
                    ..Default::default()
                };
                // 変換に失敗した場合、項目はオーナードローのまま残るためデータは解放しない
                if SetMenuItemInfoW(menu, pos, true, &raw const set).is_ok() {
                    free_data(entry.data);
                }
            }
            if !entry.sub.0.is_null() {
                convert_tree(entry.sub, dark, false);
            }
        }
    }
}

/// 無効化・チェック更新時にオーナードロー項目のラジオマーク有無を切り替える(ライト項目には何もしない)。
/// オーナードロー項目なら true
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn set_radio(menu: HMENU, pos: u32, radio: bool) -> bool {
    // SAFETY: 位置は項目の数の範囲
    unsafe {
        let Some(entry) = read_entry(menu, pos) else {
            return false;
        };
        if entry.ftype & MFT_OWNERDRAW.0 == 0 || entry.data == 0 {
            return false;
        }
        let item = &mut *(entry.data as *mut OwnerItem);
        item.radio = radio;
        true
    }
}

/// 項目 `pos` がオーナードロー項目なら表示テキストを `text` に変更する(右側のキー表示は維持)。
/// オーナードロー項目でなければ false(呼び出し側が OS の文字列として変更する)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn set_label(menu: HMENU, pos: u32, text: &str) -> bool {
    // SAFETY: 位置は項目の数の範囲
    unsafe {
        let Some(entry) = read_entry(menu, pos) else {
            return false;
        };
        if entry.ftype & MFT_OWNERDRAW.0 == 0 || entry.data == 0 {
            return false;
        }
        let item = &mut *(entry.data as *mut OwnerItem);
        item.label = split_label(text).0;
        true
    }
}

/// メニューを破棄し、オーナードロー項目のデータも解放する
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn destroy_menu(menu: HMENU) {
    // SAFETY: 位置は項目の数の範囲
    unsafe {
        free_tree(menu);
        let _ = DestroyMenu(menu);
    }
}

/// 項目データを解放する(サブメニューも再帰処理)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn free_tree(menu: HMENU) {
    // SAFETY: 位置は項目の数の範囲
    unsafe {
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let Some(entry) = read_entry(menu, pos) else {
                continue;
            };
            if entry.ftype & MFT_OWNERDRAW.0 != 0 {
                free_data(entry.data);
                let clear = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_DATA,
                    dwItemData: 0,
                    ..Default::default()
                };
                let _ = SetMenuItemInfoW(menu, pos, true, &raw const clear);
            }
            let sub = GetSubMenu(menu, pos as i32);
            if !sub.0.is_null() {
                free_tree(sub);
            }
        }
    }
}

/// 再構築前に `menu` の全項目を削除する(オーナードロー項目のデータも解放する)。サブメニューを持たない前提
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn clear_menu(menu: HMENU) {
    // SAFETY: 位置は項目の数の範囲
    unsafe {
        while GetMenuItemCount(Some(menu)) > 0 {
            if let Some(entry) = read_entry(menu, 0)
                && entry.ftype & MFT_OWNERDRAW.0 != 0
            {
                free_data(entry.data);
            }
            if DeleteMenu(menu, 0, MF_BYPOSITION).is_err() {
                break;
            }
        }
    }
}

// ---- 背景 ----

/// メニュー背景ブラシをダークモード時は配色色に、ライトモード時は OS 既定に戻す(サブメニューにも適用)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
pub(crate) unsafe fn set_background(menu: HMENU, dark: bool) {
    let brush = match darkui::palette() {
        Some(p) if dark => background_brush(p.menu.bg),
        _ => HBRUSH::default(),
    };
    let info = MENUINFO {
        cbSize: size_of::<MENUINFO>() as u32,
        fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS,
        hbrBack: brush,
        ..Default::default()
    };
    // SAFETY: 構造体サイズを設定して渡す。ブラシはメニューが使い続けるためここでは破棄しない(色ごとに 1 つキャッシュ)
    unsafe {
        let _ = SetMenuInfo(menu, &raw const info);
    }
}

thread_local! {
    /// メニュー背景用のブラシキャッシュ(色ごとに 1 つ。メニューが参照し続けるため破棄せず再利用する)
    static BACKGROUNDS: std::cell::RefCell<Vec<(Color, HBRUSH)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn background_brush(c: Color) -> HBRUSH {
    BACKGROUNDS.with(|list| {
        let mut list = list.borrow_mut();
        if let Some((_, b)) = list.iter().find(|(color, _)| *color == c) {
            return *b;
        }
        let b = solid(c);
        list.push((c, b));
        b
    })
}

fn solid(c: Color) -> HBRUSH {
    // SAFETY: 色を渡すだけ
    unsafe { CreateSolidBrush(darkui::colorref(c)) }
}

// ---- 測る・描く ----

fn scale(dpi: u32, v: i32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

fn window_dpi(hwnd: HWND) -> u32 {
    // SAFETY: hwnd は有効なウィンドウ
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    }
}

/// OS のメニューフォントを DPI `dpi` で作成する(破棄は呼び出し側の責任)
fn create_menu_font(dpi: u32) -> Option<HFONT> {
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
        let font = CreateFontIndirectW(&raw const ncm.lfMenuFont);
        (!font.is_invalid()).then_some(font)
    }
}

/// 文字列の幅(`hdc` にフォントを選択済み)
fn text_width(hdc: HDC, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: hdc は有効な DC
    unsafe {
        let _ = GetTextExtentPoint32W(hdc, &wide, &raw mut size);
    }
    size.cx
}

/// 項目の大きさを求める(`WM_MEASUREITEM`)
fn measure(hwnd: HWND, mis: &mut MEASUREITEMSTRUCT) {
    // SAFETY: `itemData` は項目に持たせたデータ
    let Some(item) = (unsafe { item_at(mis.itemData) }) else {
        return;
    };
    let dpi = window_dpi(hwnd);
    let Some(font) = create_menu_font(dpi) else {
        return;
    };
    // SAFETY: hwnd は有効なウィンドウ。DC とフォントは使用後に解放・破棄する
    unsafe {
        let hdc = GetDC(Some(hwnd));
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &raw mut tm);
        let text_h = tm.tmHeight;
        if item.separator {
            mis.itemWidth = 0;
            mis.itemHeight = scale(dpi, 9) as u32;
        } else if item.bar {
            let w = text_width(hdc, &plain_text(&item.label));
            // OS 側で項目余白が加算されるため、テキスト幅のみ返す(OS 標準描画と同じ間隔になる)
            mis.itemWidth = w as u32;
            mis.itemHeight = (text_h + scale(dpi, 6)) as u32;
        } else {
            let label = text_width(hdc, &plain_text(&item.label));
            let shortcut = text_width(hdc, &item.shortcut);
            let gap = if shortcut > 0 { scale(dpi, 28) } else { 0 };
            mis.itemWidth = (scale(dpi, 28) + label + gap + shortcut + scale(dpi, 24)) as u32;
            mis.itemHeight = (text_h + scale(dpi, 10)) as u32;
        }
        SelectObject(hdc, old);
        ReleaseDC(Some(hwnd), hdc);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

/// 項目を描く(`WM_DRAWITEM`)
fn draw(hwnd: HWND, dis: &DRAWITEMSTRUCT, pal: &Palette) {
    // SAFETY: `itemData` は項目に持たせたデータ
    let Some(item) = (unsafe { item_at(dis.itemData) }) else {
        return;
    };
    let dpi = window_dpi(hwnd);
    let state = dis.itemState.0;
    let hot = state & (ODS_SELECTED | ODS_HOTLIGHT) != 0;
    let grayed = state & (ODS_GRAYED | ODS_DISABLED) != 0;
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let back = if hot && (!grayed || item.bar) {
        pal.menu_selected.bg
    } else {
        pal.menu.bg
    };
    let fore = if grayed {
        pal.menu_disabled.fg
    } else if hot {
        pal.menu_selected.fg
    } else {
        pal.menu.fg
    };
    // SAFETY: hdc は描画中のみ有効な DC。作成したブラシ・ペン・フォントは使用後に破棄する
    unsafe {
        let brush = solid(back);
        FillRect(hdc, &raw const rc, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        if item.separator {
            let pen = CreatePen(PS_SOLID, 1, darkui::colorref(pal.menu_separator.fg));
            let old = SelectObject(hdc, HGDIOBJ(pen.0));
            let y = (rc.top + rc.bottom) / 2;
            let _ = MoveToEx(hdc, rc.left + scale(dpi, 8), y, None);
            let _ = LineTo(hdc, rc.right - scale(dpi, 8), y);
            SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(pen.0));
            return;
        }
        let Some(font) = create_menu_font(dpi) else {
            return;
        };
        let old_font = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, darkui::colorref(fore));
        let hide = if state & ODS_NOACCEL != 0 {
            DT_HIDEPREFIX
        } else {
            Default::default()
        };
        let mut label: Vec<u16> = item.label.encode_utf16().collect();
        if item.bar {
            // 中央にそろえる
            let w = text_width(hdc, &plain_text(&item.label));
            let mut r = RECT {
                left: rc.left + ((rc.right - rc.left) - w) / 2,
                ..rc
            };
            DrawTextW(
                hdc,
                &mut label,
                &raw mut r,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT | hide,
            );
        } else {
            let mut r = RECT {
                left: rc.left + scale(dpi, 28),
                right: rc.right - scale(dpi, 24),
                ..rc
            };
            DrawTextW(
                hdc,
                &mut label,
                &raw mut r,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT | hide,
            );
            if !item.shortcut.is_empty() {
                let mut sc: Vec<u16> = item.shortcut.encode_utf16().collect();
                DrawTextW(
                    hdc,
                    &mut sc,
                    &raw mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_RIGHT | DT_NOPREFIX,
                );
            }
            // チェック・ラジオ・下の階層の印
            let pen = CreatePen(PS_SOLID, scale(dpi, 2).max(1), darkui::colorref(fore));
            let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
            let mark_box = scale(dpi, 14);
            let cy = (rc.top + rc.bottom) / 2;
            let cx = rc.left + scale(dpi, 14);
            if item.bitmap != 0 {
                // ウィンドウメニューのアイコンを線画で描画する(OS 標準ビットマップは外してある)
                let u = scale(dpi, 5);
                let d = scale(dpi, 3);
                let seg = |x1: i32, y1: i32, x2: i32, y2: i32| {
                    let _ = MoveToEx(hdc, x1, y1, None);
                    let _ = LineTo(hdc, x2, y2);
                };
                let frame = |l: i32, t: i32, r: i32, b: i32| {
                    seg(l, t, r, t);
                    seg(r, t, r, b);
                    seg(r, b, l, b);
                    seg(l, b, l, t);
                };
                match item.bitmap {
                    BITMAP_POPUP_CLOSE => {
                        seg(cx - u, cy - u, cx + u + 1, cy + u + 1);
                        seg(cx + u, cy - u, cx - u - 1, cy + u + 1);
                    }
                    BITMAP_POPUP_MINIMIZE => seg(cx - u, cy + u, cx + u + 1, cy + u),
                    BITMAP_POPUP_MAXIMIZE => frame(cx - u, cy - u, cx + u, cy + u),
                    BITMAP_POPUP_RESTORE => {
                        frame(cx - u + d, cy - u, cx + u, cy + u - d);
                        frame(cx - u, cy - u + d, cx + u - d, cy + u);
                    }
                    _ => {}
                }
            } else if let Some(picture) = menuicon::icon_of(dis.itemID)
                .and_then(|icon| menuicon::drawable(&icon, menuicon::icon_px(dpi), true))
            {
                // 項目アイコン(左カラム中央)。チェック付き項目はアイコン背後に選択色の矩形を敷き、チェック線は描かない
                let size = menuicon::icon_px(dpi);
                let (left, top) = (cx - size / 2, cy - size / 2);
                let glyph = RECT {
                    left,
                    top,
                    right: left + size,
                    bottom: top + size,
                };
                if state & ODS_CHECKED != 0 {
                    let pad = scale(dpi, 2);
                    let plate = RECT {
                        left: glyph.left - pad,
                        top: glyph.top - pad,
                        right: glyph.right + pad,
                        bottom: glyph.bottom + pad,
                    };
                    let b = solid(pal.menu_selected.bg);
                    FillRect(hdc, &raw const plate, b);
                    let _ = DeleteObject(HGDIOBJ(b.0));
                }
                match picture {
                    menuicon::Drawable::Glyph(ch) => {
                        menuicon::draw_glyph(hdc, ch, glyph, darkui::colorref(fore));
                    }
                    menuicon::Drawable::Image(image) => {
                        let opacity = if grayed {
                            ICON_DISABLED_OPACITY
                        } else {
                            ICON_FULL_OPACITY
                        };
                        let x = cx - image.width as i32 / 2;
                        let y = cy - image.height as i32 / 2;
                        menuicon::draw_image(hdc, &image, x, y, opacity);
                    }
                }
            } else if state & ODS_CHECKED != 0 {
                if item.radio {
                    let b = solid(fore);
                    let old_b = SelectObject(hdc, HGDIOBJ(b.0));
                    let r = scale(dpi, 3);
                    let _ = Ellipse(hdc, cx - r, cy - r, cx + r + 1, cy + r + 1);
                    SelectObject(hdc, old_b);
                    let _ = DeleteObject(HGDIOBJ(b.0));
                } else {
                    let u = mark_box / 2;
                    let _ = MoveToEx(hdc, cx - u + u / 4, cy, None);
                    let _ = LineTo(hdc, cx - u / 8, cy + u / 2);
                    let _ = LineTo(hdc, cx + u, cy - u / 2);
                }
            }
            if item.popup {
                let b = solid(fore);
                let old_b = SelectObject(hdc, HGDIOBJ(b.0));
                let x = rc.right - scale(dpi, 14);
                let h = scale(dpi, 4);
                let pts = [
                    POINT { x, y: cy - h },
                    POINT { x: x + h, y: cy },
                    POINT { x, y: cy + h },
                ];
                let _ = Polygon(hdc, &pts);
                SelectObject(hdc, old_b);
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
        SelectObject(hdc, old_font);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

// ---- メニューウィンドウの外枠 ----

/// メニューウィンドウのサブクラス識別子
const FRAME_SUBCLASS_ID: usize = 0x5265_7090;
/// ウィンドウ作成時のフック通知コード(`HCBT_CREATEWND`)
const HCBT_CREATEWND_CODE: i32 = 3;

thread_local! {
    /// 入れてあるスレッドのフック(無ければ 0)
    static FRAME_HOOK: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// ダークモード中、メニューウィンドウ(クラス `#32768`)作成時に外枠を自前描画できるようサブクラス化するフックを登録・解除する
pub(crate) fn set_frame_hook(on: bool) {
    FRAME_HOOK.with(|cell| {
        // SAFETY: このスレッドのフックを入れる・外すだけ
        unsafe {
            if on && cell.get() == 0 {
                if let Ok(hook) =
                    SetWindowsHookExW(WH_CBT, Some(frame_hook_proc), None, GetCurrentThreadId())
                {
                    cell.set(hook.0 as isize);
                }
            } else if !on && cell.get() != 0 {
                let _ = UnhookWindowsHookEx(HHOOK(cell.get() as *mut c_void));
                cell.set(0);
            }
        }
    });
}

unsafe extern "system" fn frame_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HCBT_CREATEWND_CODE {
        let hwnd = HWND(wparam.0 as *mut c_void);
        let mut buf = [0u16; 16];
        // SAFETY: hwnd は作成中のウィンドウ
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "#32768" {
            // SAFETY: サブクラスは自前の関数
            unsafe {
                let _ = SetWindowSubclass(hwnd, Some(frame_proc), FRAME_SUBCLASS_ID, 0);
            }
        }
    }
    // SAFETY: 受け取ったメッセージをそのまま次フックへ渡す
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_NCPAINT if darkui::is_dark() => {
            paint_frame(hwnd);
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄のためサブクラスを解除する
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(frame_proc), FRAME_SUBCLASS_ID);
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// メニューウィンドウの外枠(クライアント領域の外側)を背景色で塗り、最外周の 1px を区切り線色で囲む
fn paint_frame(hwnd: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    // SAFETY: hwnd は自スレッドのウィンドウ。取得した DC は解放し、作成したブラシは削除する
    unsafe {
        let mut window = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &raw mut window).is_err()
            || GetClientRect(hwnd, &raw mut client).is_err()
        {
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(hwnd, &raw mut origin);
        let (w, h) = (window.right - window.left, window.bottom - window.top);
        let (cl, ct) = (origin.x - window.left, origin.y - window.top);
        let hdc = GetWindowDC(Some(hwnd));
        if hdc.is_invalid() {
            return;
        }
        ExcludeClipRect(hdc, cl, ct, cl + client.right, ct + client.bottom);
        let outer = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let back = solid(pal.menu.bg);
        FillRect(hdc, &raw const outer, back);
        let _ = DeleteObject(HGDIOBJ(back.0));
        let line = solid(pal.menu_separator.fg);
        FrameRect(hdc, &raw const outer, line);
        let _ = DeleteObject(HGDIOBJ(line.0));
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// ウィンドウプロシージャから呼ぶ。メニュー項目の計測・描画・アクセスキー通知を処理した場合は結果を返す
pub(crate) fn handle_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_MEASUREITEM => {
            // SAFETY: メニューの項目なら、lParam は有効な `MEASUREITEMSTRUCT`
            let mis = unsafe { (lparam.0 as *mut MEASUREITEMSTRUCT).as_mut() }?;
            if mis.CtlType.0 != ODT_MENU {
                return None;
            }
            darkui::palette()?;
            measure(hwnd, mis);
            Some(LRESULT(1))
        }
        WM_DRAWITEM => {
            // SAFETY: lParam は有効な `DRAWITEMSTRUCT`
            let dis = unsafe { (lparam.0 as *const DRAWITEMSTRUCT).as_ref() }?;
            if dis.CtlType.0 != ODT_MENU {
                return None;
            }
            let pal = darkui::palette()?;
            draw(hwnd, dis, &pal);
            // 項目の範囲は描き終えた。OS が下の階層の印などを重ねて描かないよう、描ける範囲から除く
            // SAFETY: hDC は描画の間だけ有効な DC
            unsafe {
                ExcludeClipRect(
                    dis.hDC,
                    dis.rcItem.left,
                    dis.rcItem.top,
                    dis.rcItem.right,
                    dis.rcItem.bottom,
                );
            }
            Some(LRESULT(1))
        }
        WM_MENUCHAR => {
            darkui::palette()?;
            let ch = char::from_u32((wparam.0 & 0xFFFF) as u32)?
                .to_lowercase()
                .next()?;
            let menu = HMENU(lparam.0 as *mut c_void);
            // SAFETY: メニューは OS が渡した有効なハンドル。位置は項目の数の範囲
            unsafe {
                for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
                    let Some(entry) = read_entry(menu, pos) else {
                        continue;
                    };
                    if entry.ftype & MFT_OWNERDRAW.0 == 0 {
                        continue;
                    }
                    if let Some(item) = item_at(entry.data)
                        && mnemonic_of(&item.label) == Some(ch)
                    {
                        return Some(LRESULT((MNC_EXECUTE << 16) | pos as isize));
                    }
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/darkmenu/tests.rs"]
pub(crate) mod tests;
