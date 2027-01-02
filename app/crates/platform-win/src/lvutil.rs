//! 設定ダイアログのリストビュー・色選択・カラーテーブル描画のための共通ユーティリティ。
//! 一覧ダイアログ・小ダイアログ・ダークモード描画から利用する。

use std::ffi::c_void;

use reppuu_platform::{Color, ColorItem, Palette};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, FillRect, FrameRect, GetObjectW, GetSysColor, HFONT,
    HGDIOBJ, LOGFONTW, SYS_COLOR_INDEX, SelectObject,
};
use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
use windows::Win32::UI::Controls::{
    HIMAGELIST, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    LIST_VIEW_ITEM_FLAGS, LIST_VIEW_ITEM_STATE_FLAGS, LVCOLUMNW, LVCOLUMNW_FORMAT, LVCOLUMNW_MASK,
    LVHITTESTINFO, LVITEMW, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW, NMITEMACTIVATE, NMLISTVIEW,
    NMLVCUSTOMDRAW, NMLVDISPINFOW, NMLVFINDITEMW, NMLVKEYDOWN,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    DWLP_MSGRESULT, GetClientRect, SM_CXVSCROLL, SendMessageW, SetWindowLongPtrW,
    WINDOW_LONG_PTR_INDEX, WM_GETFONT,
};
use windows::core::PWSTR;

use crate::darkui;
use crate::wide::to_wide;

pub(crate) const LVS_REPORT: u32 = 0x0001;
pub(crate) const LVS_LIST: u32 = 0x0003;
pub(crate) const LVS_SINGLESEL: u32 = 0x0004;
pub(crate) const LVS_SHOWSELALWAYS: u32 = 0x0008;
pub(crate) const LVS_NOCOLUMNHEADER: u32 = 0x4000;
pub(crate) const LVS_OWNERDATA: u32 = 0x1000;
pub(crate) const LVS_EX_CHECKBOXES: isize = 0x0004;
pub(crate) const LVS_EX_FULLROWSELECT: isize = 0x0020;

const LVM_DELETEALLITEMS: u32 = 0x1009;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const LVM_GETITEMSTATE: u32 = 0x102C;
const LVM_SUBITEMHITTEST: u32 = 0x1039;
const LVM_GETSUBITEMRECT: u32 = 0x1038;
const LVM_SETITEMCOUNT: u32 = 0x102F;
const LVM_REDRAWITEMS: u32 = 0x1015;
const LVM_SETCALLBACKMASK: u32 = 0x100B;
const LVM_GETITEMCOUNT: u32 = 0x1004;
const LVM_GETCOLUMNWIDTH: u32 = 0x101D;
const LVM_GETSTRINGWIDTHW: u32 = 0x1057;
const LVM_SETIMAGELIST: u32 = 0x1003;
const LVSIL_SMALL: usize = 1;
const LVIF_IMAGE: u32 = 0x0002;
/// 一覧のセルにある文字の左右余白の合計(表示倍率 100% 時の画素)と、その倍率における基準 dpi
const CELL_PADDING: i32 = 12;
const BASE_DPI: u32 = 96;
const LVNI_SELECTED: isize = 0x0002;
const LVCF_FMT: u32 = 0x0001;
const LVCF_WIDTH: u32 = 0x0002;
const LVCF_TEXT: u32 = 0x0004;
const LVIF_TEXT: u32 = 0x0001;
const LVIF_STATE: u32 = 0x0008;
const LVIS_FOCUSED: u32 = 0x0001;
const LVIS_SELECTED: u32 = 0x0002;
/// 状態アイコン(チェックボックス)のインデックスを格納する 4 ビット
const LVIS_STATEIMAGEMASK: u32 = 0xF000;
/// 状態アイコン上のクリック
const LVHT_ONITEMSTATEICON: u32 = 0x0008;
/// 項目全体の外接矩形(`LVM_GETSUBITEMRECT`)
const LVIR_BOUNDS: i32 = 0;

/// カスタム描画の段階・戻り値
const CDDS_PREPAINT: u32 = 0x0001;
const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
const CDDS_SUBITEM_ITEMPREPAINT: u32 = 0x0003_0001;
const CDRF_NEWFONT: isize = 0x0002;
const CDRF_SKIPDEFAULT: isize = 0x0004;
const CDRF_NOTIFYITEMDRAW: isize = 0x0020;
const CDRF_NOTIFYSUBITEMDRAW: isize = 0x0020;
const COLOR_WINDOW: SYS_COLOR_INDEX = SYS_COLOR_INDEX(5);
const COLOR_HIGHLIGHT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(13);

pub(crate) fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: 有効なウィンドウにメッセージを送る。lparam が指すメモリは呼び出し側が有効を保証する
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))).0 }
}

/// 一覧・上下ボタンのクラスを使えるようにする(ダイアログを作る前に呼ぶ。重ねて呼んでよい)
pub(crate) fn init_common_controls() {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_WIN95_CLASSES,
    };
    // SAFETY: init は有効な構造体
    let _ = unsafe { InitCommonControlsEx(&raw const init) };
}

/// オーナー描画ボタンのスタイル(`BS_OWNERDRAW`)
pub(crate) const BS_OWNERDRAW: u32 = 0x000B;
/// 一覧で扱うキー(Delete・Space)
pub(crate) const VK_DELETE_KEY: u16 = 0x2E;
pub(crate) const VK_SPACE_KEY: u16 = 0x20;

/// リストビューの拡張スタイルを追加する(`flags` で指定したビットのみ有効にする)
pub(crate) fn add_ext_style(list: HWND, flags: isize) {
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, flags as usize, flags);
}

/// 列を追加する(幅はピクセル)
pub(crate) fn add_column(list: HWND, index: usize, title: &str, width: i32) {
    let mut wide = to_wide(title);
    let col = LVCOLUMNW {
        mask: LVCOLUMNW_MASK(LVCF_FMT | LVCF_TEXT | LVCF_WIDTH),
        fmt: LVCOLUMNW_FORMAT(0),
        cx: width,
        pszText: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    send(list, LVM_INSERTCOLUMNW, index, &raw const col as isize);
}

/// リストビューのクライアント領域の幅(ピクセル)
pub(crate) fn client_width(list: HWND) -> i32 {
    let mut rc = RECT::default();
    // SAFETY: list は有効なウィンドウ
    let _ = unsafe { GetClientRect(list, &raw mut rc) };
    rc.right - rc.left
}

/// 列幅の合計に使える幅(ピクセル)。行が増えて縦スクロールバーが出ても横スクロールバーが出ないよう、
/// 縦スクロールバー幅を差し引く
pub(crate) fn column_total(list: HWND) -> i32 {
    // SAFETY: list は有効なウィンドウ。引数はメトリクス ID と DPI のみ
    let bar = unsafe {
        let dpi = GetDpiForWindow(list);
        GetSystemMetricsForDpi(SM_CXVSCROLL, if dpi == 0 { 96 } else { dpi })
    };
    usable_width(client_width(list), bar)
}

/// 表示の幅から縦のスクロールバーの幅を引いた、列に使える幅(1 未満にはしない)
fn usable_width(client: i32, bar: i32) -> i32 {
    (client - bar).max(1)
}

/// 割合(%)の列の幅を、一覧の幅から決める(画素)
pub(crate) fn column_width(total: i32, pct: u8) -> i32 {
    total * i32::from(pct) / 100
}

/// 列 `column` の幅(画素)
fn column_pixel_width(list: HWND, column: usize) -> i32 {
    send(list, LVM_GETCOLUMNWIDTH, column, 0) as i32
}

/// 文字列 `text` がリストビューの列 `column` のセルに入りきらないか。
/// 文字列幅はリストビューの現在のフォントで計測し、左右余白(論理 `CELL_PADDING` px × 表示倍率)を加えて列幅と比較する
pub(crate) fn text_overflows_cell(list: HWND, column: usize, text: &str) -> bool {
    let wide = to_wide(text);
    let text_w = send(list, LVM_GETSTRINGWIDTHW, 0, wide.as_ptr() as isize) as i32;
    // SAFETY: list は有効なウィンドウ。引数はウィンドウハンドルのみ
    let dpi = match unsafe { GetDpiForWindow(list) } {
        0 => BASE_DPI,
        d => d,
    } as i32;
    let padding = CELL_PADDING * dpi / BASE_DPI as i32;
    text_w + padding > column_pixel_width(list, column)
}

/// 行 `row` を最後に入れる(`cells` は列ごとの文字)
pub(crate) fn add_row(list: HWND, row: usize, cells: &[String]) {
    for (sub, cell) in cells.iter().enumerate() {
        let mut wide = to_wide(cell);
        let item = LVITEMW {
            mask: LIST_VIEW_ITEM_FLAGS(LVIF_TEXT),
            iItem: row as i32,
            iSubItem: sub as i32,
            pszText: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        let (msg, wparam) = if sub == 0 {
            (LVM_INSERTITEMW, 0)
        } else {
            (LVM_SETITEMTEXTW, row)
        };
        send(list, msg, wparam, &raw const item as isize);
    }
}

/// 仮想リストビューで、チェック状態アイコンを描画時に `LVN_GETDISPINFOW` で問い合わせるようにする
pub(crate) fn ask_state_image(list: HWND) {
    send(list, LVM_SETCALLBACKMASK, LVIS_STATEIMAGEMASK as usize, 0);
}

/// 仮想リストビューの `LVN_GETDISPINFOW` に応答し、状態アイコンの問い合わせにチェック状態(`checked`)を設定する
///
/// # Safety
/// `lparam` は `LVN_GETDISPINFOW` の通知で渡された `NMLVDISPINFOW` を指す
pub(crate) unsafe fn answer_disp_check(lparam: LPARAM, checked: impl Fn(usize) -> bool) {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let nm = &mut *(lparam.0 as *mut NMLVDISPINFOW);
        if nm.item.mask.0 & LVIF_STATE == 0 || nm.item.iItem < 0 {
            return;
        }
        let image = if checked(nm.item.iItem as usize) {
            2
        } else {
            1
        };
        nm.item.state =
            LIST_VIEW_ITEM_STATE_FLAGS((nm.item.state.0 & !LVIS_STATEIMAGEMASK) | (image << 12));
        nm.item.stateMask = LIST_VIEW_ITEM_STATE_FLAGS(nm.item.stateMask.0 | LVIS_STATEIMAGEMASK);
    }
}

/// リストビューの行左端に表示する小さいアイコンのイメージリストを設定する(破棄はリストビュー破棄時に OS が行う)
pub(crate) fn set_small_images(list: HWND, images: HIMAGELIST) {
    send(list, LVM_SETIMAGELIST, LVSIL_SMALL, images.0);
}

/// 仮想リストビューの `LVN_GETDISPINFOW` に応答し、アイコンの問い合わせにアイコン番号(`image_of`。負の値はアイコンなし)を設定する
///
/// # Safety
/// `lparam` は `LVN_GETDISPINFOW` の通知で渡された `NMLVDISPINFOW` を指す
pub(crate) unsafe fn answer_disp_image(lparam: LPARAM, image_of: impl Fn(usize) -> Option<i32>) {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let nm = &mut *(lparam.0 as *mut NMLVDISPINFOW);
        if nm.item.mask.0 & LVIF_IMAGE == 0 || nm.item.iItem < 0 {
            return;
        }
        nm.item.iImage = image_of(nm.item.iItem as usize).unwrap_or(-1);
    }
}

/// 行 `first` から `last` を再描画させる
pub(crate) fn redraw_rows(list: HWND, first: usize, last: usize) {
    send(list, LVM_REDRAWITEMS, first, last as isize);
}

/// すべての行を削除する
pub(crate) fn clear_rows(list: HWND) {
    send(list, LVM_DELETEALLITEMS, 0, 0);
}

/// 行数
pub(crate) fn row_count(list: HWND) -> usize {
    send(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize
}

/// 仮想リストビューの行数を設定する
pub(crate) fn set_item_count(list: HWND, count: usize) {
    send(list, LVM_SETITEMCOUNT, count, 0);
}

/// 全体を再描画させる(仮想リストビューやカラーテーブルの行色が変わったとき)
pub(crate) fn redraw_all(list: HWND) {
    let n = row_count(list);
    if n > 0 {
        send(list, LVM_REDRAWITEMS, 0, n as isize - 1);
    }
    // SAFETY: list は有効なウィンドウ
    let _ = unsafe { windows::Win32::Graphics::Gdi::InvalidateRect(Some(list), None, true) };
}

/// 選択中の行
pub(crate) fn selected_row(list: HWND) -> Option<usize> {
    usize::try_from(send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED)).ok()
}

/// 選択中の行すべて(上から順)
pub(crate) fn selected_rows(list: HWND) -> Vec<usize> {
    let mut rows = Vec::new();
    // 最初は「先頭の前」(-1)から探す
    let mut from = usize::MAX;
    while let Ok(row) = usize::try_from(send(list, LVM_GETNEXTITEM, from, LVNI_SELECTED)) {
        rows.push(row);
        from = row;
    }
    rows
}

/// 行を選択し、表示範囲にスクロールする(None なら選択解除)
pub(crate) fn select_row(list: HWND, row: Option<usize>) {
    let clear = LVITEMW {
        stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED | LVIS_FOCUSED),
        state: LIST_VIEW_ITEM_STATE_FLAGS(0),
        ..Default::default()
    };
    send(
        list,
        LVM_SETITEMSTATE,
        usize::MAX,
        &raw const clear as isize,
    );
    if let Some(r) = row {
        let item = LVITEMW {
            stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED | LVIS_FOCUSED),
            state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED | LVIS_FOCUSED),
            ..Default::default()
        };
        send(list, LVM_SETITEMSTATE, r, &raw const item as isize);
        send(list, LVM_ENSUREVISIBLE, r, 0);
    }
}

/// 行のチェック状態アイコン番号を設定する: 0 = なし、1 = 未チェック、2 = チェック済み
pub(crate) fn set_check_image(list: HWND, row: usize, image: u32) {
    let item = LVITEMW {
        stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_STATEIMAGEMASK),
        state: LIST_VIEW_ITEM_STATE_FLAGS(image << 12),
        ..Default::default()
    };
    send(list, LVM_SETITEMSTATE, row, &raw const item as isize);
}

/// 行のチェックが入っているか
pub(crate) fn is_checked(list: HWND, row: usize) -> bool {
    let state = send(list, LVM_GETITEMSTATE, row, LVIS_STATEIMAGEMASK as isize) as u32;
    (state & LVIS_STATEIMAGEMASK) >> 12 == 2
}

/// クリック位置の (行, 列, チェックアイコン上か) を返す
pub(crate) fn hit_test(list: HWND, x: i32, y: i32) -> Option<(usize, usize, bool)> {
    let mut info = LVHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let r = send(list, LVM_SUBITEMHITTEST, 0, &raw mut info as isize);
    usize::try_from(r).ok().map(|row| {
        (
            row,
            info.iSubItem.max(0) as usize,
            info.flags.0 & LVHT_ONITEMSTATEICON != 0,
        )
    })
}

/// 通知 `LVN_ITEMCHANGED` の内容: 変化した行と、選択・チェック状態が変わったかのフラグ
pub(crate) struct ItemChange {
    pub row: usize,
    pub selection: bool,
    pub check: bool,
}

/// `LVN_ITEMCHANGED` の通知から、状態の変化を読む(状態以外の変化は None)
///
/// # Safety
/// `lparam` は `LVN_ITEMCHANGED` の通知で渡された `NMLISTVIEW` を指す
pub(crate) unsafe fn item_change(lparam: LPARAM) -> Option<ItemChange> {
    // SAFETY: 呼び出し側が保証する
    let nm = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
    if nm.uChanged.0 & LVIF_STATE == 0 || nm.iItem < 0 {
        return None;
    }
    let diff = nm.uNewState ^ nm.uOldState;
    Some(ItemChange {
        row: nm.iItem as usize,
        selection: diff & LVIS_SELECTED != 0,
        check: diff & LVIS_STATEIMAGEMASK != 0,
    })
}

/// `LVN_ITEMCHANGED` の通知が行の選択変化か
///
/// # Safety
/// `lparam` は `LVN_ITEMCHANGED` の通知で渡された `NMLISTVIEW` を指す
pub(crate) unsafe fn selection_changed(lparam: LPARAM) -> bool {
    // SAFETY: 呼び出し側が保証する
    unsafe { item_change(lparam) }.is_some_and(|c| c.selection)
}

/// `LVN_KEYDOWN` の通知の、押されたキー
///
/// # Safety
/// `lparam` は `LVN_KEYDOWN` の通知で渡された `NMLVKEYDOWN` を指す
pub(crate) unsafe fn key_of(lparam: LPARAM) -> u16 {
    // SAFETY: 呼び出し側が保証する
    unsafe { (*(lparam.0 as *const NMLVKEYDOWN)).wVKey }
}

/// `NM_CLICK`・`NM_DBLCLK`・`NM_RCLICK` の通知の、押された位置(一覧の中の座標)
///
/// # Safety
/// `lparam` は一覧の通知で渡された `NMITEMACTIVATE` を指す
pub(crate) unsafe fn click_point(lparam: LPARAM) -> POINT {
    // SAFETY: 呼び出し側が保証する
    unsafe { (*(lparam.0 as *const NMITEMACTIVATE)).ptAction }
}

/// 仮想リストビューの `LVN_GETDISPINFOW` に応答し、行 `row` の文字列として `text_of(row)` をバッファへ書き込む
///
/// # Safety
/// `lparam` は `LVN_GETDISPINFOW` の通知で渡された `NMLVDISPINFOW` を指す
pub(crate) unsafe fn answer_disp_info(lparam: LPARAM, text_of: impl Fn(usize) -> Option<String>) {
    // SAFETY: 呼び出し側が保証する
    unsafe { answer_disp_cell(lparam, |row, _| text_of(row)) }
}

/// 仮想リストビューの `LVN_GETDISPINFOW` に応答し、行 `row`・列 `sub` の文字列として `text_of(row, sub)` をバッファへ書き込む
///
/// # Safety
/// `lparam` は `LVN_GETDISPINFOW` の通知で渡された `NMLVDISPINFOW` を指す
pub(crate) unsafe fn answer_disp_cell(
    lparam: LPARAM,
    text_of: impl Fn(usize, usize) -> Option<String>,
) {
    // SAFETY: 呼び出し側が保証する。pszText は cchTextMax 文字分のバッファ
    unsafe {
        let nm = &mut *(lparam.0 as *mut NMLVDISPINFOW);
        if nm.item.mask.0 & LVIF_TEXT == 0 || nm.item.iItem < 0 || nm.item.pszText.is_null() {
            return;
        }
        let max = nm.item.cchTextMax.max(0) as usize;
        if max == 0 {
            return;
        }
        let text =
            text_of(nm.item.iItem as usize, nm.item.iSubItem.max(0) as usize).unwrap_or_default();
        let wide: Vec<u16> = text.encode_utf16().take(max - 1).collect();
        let buf = std::slice::from_raw_parts_mut(nm.item.pszText.0, max);
        buf[..wide.len()].copy_from_slice(&wide);
        buf[wide.len()] = 0;
    }
}

/// 文字検索の指定(`LVFINDINFOW::flags`)
const LVFI_STRING: u32 = 0x0002;
const LVFI_PARTIAL: u32 = 0x0008;
const LVFI_WRAP: u32 = 0x0020;

/// 入力文字列 `text` で始まる(`partial` が false なら完全一致)語を `start` の次の行から検索する。
/// `start` が None なら先頭から、`wrap` なら末尾から先頭へ折り返す(`start` 行は最後に見る)。
/// 大文字小文字は区別しない。見つからなければ None
pub(crate) fn find_word(
    words: &[String],
    start: Option<usize>,
    text: &str,
    (partial, wrap): (bool, bool),
) -> Option<usize> {
    let n = words.len();
    let first = start.map_or(0, |s| s + 1);
    let needle = text.to_lowercase();
    let hit = |i: usize| {
        let w = words[i].to_lowercase();
        if partial {
            w.starts_with(&needle)
        } else {
            w == needle
        }
    };
    let ahead = (first..n).find(|&i| hit(i));
    if ahead.is_some() || !wrap {
        return ahead;
    }
    // 回って、先頭から `start`(含む)まで
    let end = start.map_or(0, |s| (s + 1).min(n));
    (0..end).find(|&i| hit(i))
}

/// 仮想リストビューの `LVN_ODFINDITEMW` に応答し、入力文字列に一致する行番号を返す(無ければ -1)
///
/// # Safety
/// `lparam` は `LVN_ODFINDITEMW` の通知で渡された `NMLVFINDITEMW` を指す
pub(crate) unsafe fn answer_find_item(lparam: LPARAM, words: &[String]) -> isize {
    // SAFETY: 呼び出し側が保証する。psz は NUL で終わる文字列
    unsafe {
        let nm = &*(lparam.0 as *const NMLVFINDITEMW);
        let find = &nm.lvfi;
        if find.flags.0 & LVFI_STRING == 0 || find.psz.is_null() {
            return -1;
        }
        let text = find.psz.to_string().unwrap_or_default();
        let start = usize::try_from(nm.iStart).ok();
        let flags = find.flags.0;
        find_word(
            words,
            start,
            &text,
            (flags & LVFI_PARTIAL != 0, flags & LVFI_WRAP != 0),
        )
        .map_or(-1, |i| i as isize)
    }
}

/// 通知の戻り値をダイアログプロシージャから返す(`DWLP_MSGRESULT`)
pub(crate) fn set_msg_result(dlg: HWND, value: isize) {
    // SAFETY: dlg は処理中のダイアログ
    unsafe {
        SetWindowLongPtrW(dlg, WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32), value);
    }
}

/// 色選択ダイアログを表示する(`current` を初期選択し、カスタム色パネルも開く)。OK なら選択色、キャンセルなら None。
/// `custom` はカスタム色 16 個の配列(ダイアログ表示中は呼び出し側が保持する)
pub(crate) fn pick_color(
    owner: HWND,
    current: Color,
    custom: &mut [COLORREF; 16],
) -> Option<Color> {
    let mut cc = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: darkui::colorref(current),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    // SAFETY: cc は有効な構造体で、lpCustColors は custom の 16 個を指す(ダイアログが閉じるまで有効)
    let ok = unsafe { ChooseColorW(&raw mut cc) };
    ok.as_bool().then(|| {
        let v = cc.rgbResult.0;
        Color::rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8)
    })
}

/// リストビュー用フォントの 4 変種(通常・太字・下線・太字＋下線)。リストビューのフォントから派生させる
pub(crate) struct RowFonts {
    fonts: [HFONT; 4],
}

impl RowFonts {
    pub(crate) fn new(list: HWND) -> Self {
        let base = HFONT(send(list, WM_GETFONT, 0, 0) as *mut c_void);
        let mut lf = LOGFONTW::default();
        // SAFETY: base はリストビューのフォント。lf は LOGFONTW のサイズを持つ
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(base.0),
                size_of::<LOGFONTW>() as i32,
                Some((&raw mut lf).cast::<c_void>()),
            )
        };
        let make = |bold: bool, underline: bool| {
            if got == 0 {
                return HFONT::default();
            }
            let mut f = lf;
            if bold {
                f.lfWeight = 700;
            }
            f.lfUnderline = u8::from(underline);
            // SAFETY: f は有効な LOGFONTW。作成したフォントは `Drop` で破棄する
            unsafe { CreateFontIndirectW(&raw const f) }
        };
        Self {
            fonts: [
                make(false, false),
                make(true, false),
                make(false, true),
                make(true, true),
            ],
        }
    }

    /// 太字・下線のフォント(作成失敗時は無効ハンドル。選択しないこと)
    fn font(&self, bold: bool, underline: bool) -> HFONT {
        self.fonts[usize::from(bold) + 2 * usize::from(underline)]
    }
}

impl Drop for RowFonts {
    fn drop(&mut self) {
        for f in self.fonts {
            if !f.is_invalid() {
                // SAFETY: 自分で作成したフォント
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(f.0));
                }
            }
        }
    }
}

/// リストビューの背景色(ダーク時は入力欄背景、ライト時はウィンドウ背景)
fn list_back() -> COLORREF {
    match darkui::palette() {
        Some(p) => darkui::colorref(p.dialog_field.bg),
        // SAFETY: 引数は色の番号だけ
        None => COLORREF(unsafe { GetSysColor(COLOR_WINDOW) }),
    }
}

/// 色の見本の縁の色
pub(crate) fn swatch_border() -> Color {
    darkui::palette().unwrap_or(Palette::LIGHT).dialog_border.fg
}

/// 色列のセルを描画する: 背景(選択中は選択色)と色見本の矩形
fn draw_color_cell(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rc: RECT,
    color: Color,
    selected: bool,
) {
    let back = if selected {
        // SAFETY: 引数は色の番号だけ
        COLORREF(unsafe { GetSysColor(COLOR_HIGHLIGHT) })
    } else {
        list_back()
    };
    let h = rc.bottom - rc.top;
    let pad = (h / 6).max(1);
    let square = RECT {
        left: rc.left + pad,
        top: rc.top + pad,
        right: (rc.left + pad + 3 * h).min(rc.right - pad),
        bottom: rc.bottom - pad,
    };
    // SAFETY: hdc は描画の間だけ有効な DC。作成したブラシは必ず破棄する
    unsafe {
        let b = windows::Win32::Graphics::Gdi::CreateSolidBrush(back);
        FillRect(hdc, &raw const rc, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
        let fill = darkui::solid_brush(color);
        FillRect(hdc, &raw const square, fill);
        let _ = DeleteObject(HGDIOBJ(fill.0));
        let line = darkui::solid_brush(swatch_border());
        FrameRect(hdc, &raw const square, line);
        let _ = DeleteObject(HGDIOBJ(line.0));
    }
}

/// カラーテーブル(1 列目に名前、2・3 列目に文字色・背景色)のカスタム描画。
/// 名前列は行の文字色・背景色・太字・下線で、色列は色見本の矩形で描画する。
/// 選択中の名前列は選択色を保ったままフォントのみ切り替える。戻り値は `DWLP_MSGRESULT` に設定する値
///
/// # Safety
/// `nm` は `NM_CUSTOMDRAW` の通知で渡された `NMLVCUSTOMDRAW` を指す
pub(crate) unsafe fn color_list_draw(
    list: HWND,
    nm: *mut NMLVCUSTOMDRAW,
    items: &[ColorItem],
    fonts: &RowFonts,
) -> isize {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let nm = &mut *nm;
        let stage = nm.nmcd.dwDrawStage.0;
        if stage == CDDS_PREPAINT {
            return CDRF_NOTIFYITEMDRAW;
        }
        if stage == CDDS_ITEMPREPAINT {
            return CDRF_NOTIFYSUBITEMDRAW;
        }
        if stage != CDDS_SUBITEM_ITEMPREPAINT {
            return 0;
        }
        let row = nm.nmcd.dwItemSpec;
        let Some(item) = items.get(row) else {
            return 0;
        };
        // 選択状態は描画状態フラグ(サブ項目では立たない場合がある)ではなく行状態から判定する
        let selected =
            send(list, LVM_GETITEMSTATE, row, LVIS_SELECTED as isize) as u32 & LVIS_SELECTED != 0;
        if nm.iSubItem == 0 {
            if !selected {
                nm.clrText = darkui::colorref(item.fg);
                nm.clrTextBk = darkui::colorref(item.bg);
            }
            let font = fonts.font(item.bold, item.underline);
            if !font.is_invalid() {
                SelectObject(nm.nmcd.hdc, HGDIOBJ(font.0));
                return CDRF_NEWFONT;
            }
            return 0;
        }
        let mut rc = RECT {
            left: LVIR_BOUNDS,
            top: nm.iSubItem,
            ..Default::default()
        };
        send(list, LVM_GETSUBITEMRECT, row, &raw mut rc as isize);
        let color = if nm.iSubItem == 1 { item.fg } else { item.bg };
        draw_color_cell(nm.nmcd.hdc, rc, color, selected);
        CDRF_SKIPDEFAULT
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/lvutil/tests.rs"]
mod tests;
