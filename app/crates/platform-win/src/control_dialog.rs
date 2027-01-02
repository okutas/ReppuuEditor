//! 「コントロールコードの入力」のダイアログ: 4 列の一覧から 1 行選ぶ。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作る(組み立ては `dlgtemplate.rs`)。
//! 一覧にフォーカスがあるとき、表記の文字を押すと、その行を選んですぐ閉じる。
//! モーダルのループを回すので、winit のイベント処理の中からは呼ばないこと(app の `Notice` の流れで出す)。

use reppuu_platform::{ControlCodeDialog, ControlCodeDialogSpec, NativeWindow, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LIST_VIEW_ITEM_FLAGS,
    LIST_VIEW_ITEM_STATE_FLAGS, LVCOLUMNW, LVCOLUMNW_FORMAT, LVCOLUMNW_MASK, LVITEMW,
    LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETITEMSTATE, LVM_SETITEMTEXTW, NM_DBLCLK, NMHDR,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EndDialog, GetParent, IDCANCEL, IDOK, WM_CHAR, WM_COMMAND, WM_INITDIALOG, WM_NCDESTROY,
    WM_NOTIFY,
};
use windows::core::PWSTR;

use crate::darkdlg::fit_columns;
use crate::dlgtemplate::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W, CLASS_BUTTON, DLG_MARGIN, LISTVIEW_CLASS,
    Template, WS_BORDER, WS_TABSTOP, show_modal, state_mut, store_state,
};
use crate::lvutil::{LVS_EX_FULLROWSELECT, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, send};
use crate::wide::to_wide;

pub struct WinControlCodeDialog;

const ID_LIST: i32 = 101;
const SUBCLASS_ID: usize = 0x4343;

const LVCF_FMT: u32 = 0x0001;
const LVCF_TEXT: u32 = 0x0004;
const LVIF_TEXT: u32 = 0x0001;
const LVIS_SELECTED: u32 = 0x0002;
const LVIS_FOCUSED: u32 = 0x0001;
const LVNI_SELECTED: isize = 0x0002;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 320;
const DLG_H: i16 = 200;

fn build_template(spec: &ControlCodeDialogSpec) -> Vec<u16> {
    let mut t = Template::dialog(&spec.title, 3, (DLG_W, DLG_H)); // 項目の数は 3
    t.item(
        WS_TABSTOP | WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
        (DLG_MARGIN, DLG_MARGIN, DLG_W - 2 * DLG_MARGIN, DLG_H - 33),
        ID_LIST,
        LISTVIEW_CLASS,
        "",
    );
    let y = DLG_H - 21;
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (DLG_W - 110, y, BUTTON_W, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (DLG_W - 56, y, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャに渡す状態
struct State<'a> {
    spec: &'a ControlCodeDialogSpec,
    chosen: Option<usize>,
}

/// 一覧に列と行を入れる。列の幅は、行を入れてから見出しと中身に合わせる(画面の拡大率に依らない)
fn fill_list(list: HWND, spec: &ControlCodeDialogSpec) {
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, LVS_EX_FULLROWSELECT);
    for (i, title) in spec.columns.iter().enumerate() {
        let mut wide = to_wide(title);
        let col = LVCOLUMNW {
            mask: LVCOLUMNW_MASK(LVCF_FMT | LVCF_TEXT),
            fmt: LVCOLUMNW_FORMAT(0),
            pszText: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        send(list, LVM_INSERTCOLUMNW, i, &raw const col as isize);
    }
    for (row, r) in spec.rows.iter().enumerate() {
        for (sub, cell) in r.cells.iter().enumerate() {
            let mut wide = to_wide(cell);
            let item = LVITEMW {
                mask: LIST_VIEW_ITEM_FLAGS(LVIF_TEXT),
                iItem: row as i32,
                iSubItem: sub as i32,
                pszText: PWSTR(wide.as_mut_ptr()),
                ..Default::default()
            };
            let msg = if sub == 0 {
                LVM_INSERTITEMW
            } else {
                LVM_SETITEMTEXTW
            };
            let wparam = if sub == 0 { 0 } else { row };
            send(list, msg, wparam, &raw const item as isize);
        }
    }
    fit_columns(list, spec.columns.len());
    let item = LVITEMW {
        stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED | LVIS_FOCUSED),
        state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED | LVIS_FOCUSED),
        ..Default::default()
    };
    send(list, LVM_SETITEMSTATE, 0, &raw const item as isize);
}

/// 一覧で選んでいる行を決めて閉じる
fn finish(hdlg: HWND, state: &mut State) {
    let list = unsafe_dlg_item(hdlg);
    let row = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED);
    if let Ok(row) = usize::try_from(row) {
        state.chosen = Some(row);
        // SAFETY: hdlg は処理中のダイアログ
        let _ = unsafe { EndDialog(hdlg, 1) };
    }
}

fn unsafe_dlg_item(hdlg: HWND) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hdlg), ID_LIST) }
        .unwrap_or_default()
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `State` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            let state = &*(lparam.0 as *const State);
            let list = unsafe_dlg_item(hdlg);
            fill_list(list, state.spec);
            let _ = SetWindowSubclass(list, Some(list_proc), SUBCLASS_ID, lparam.0 as usize);
            crate::darkdlg::init_dialog(hdlg);
            // ダークテーマでは文字の左右余白が広く、適用前の計測幅では文字が切れるため、
            // 適用後に列幅を再計算する(ライトテーマでは幅は変わらない)
            fit_columns(list, state.spec.columns.len());
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        match msg {
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                if hdr.idFrom == ID_LIST as usize && hdr.code == NM_DBLCLK {
                    finish(hdlg, state);
                    return 1;
                }
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                if id == IDOK.0 {
                    finish(hdlg, state);
                    return 1;
                }
                if id == IDCANCEL.0 {
                    let _ = EndDialog(hdlg, 0);
                    return 1;
                }
            }
            _ => {}
        }
    }
    0
}

/// 一覧ウィンドウのサブクラスプロシージャ: 表記文字を入力したらその行を選んで閉じる
unsafe extern "system" fn list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: data は `State` へのポインタ。ダイアログが閉じるまで有効(ウィンドウ破棄前にサブクラスを解除する)
    unsafe {
        if msg == WM_CHAR {
            let state = &mut *(data as *mut State);
            let typed = char::from_u32(wparam.0 as u32).map(|c| c.to_ascii_uppercase());
            if let Some(typed) = typed
                && let Some(row) = state.spec.rows.iter().position(|r| r.key == typed)
            {
                state.chosen = Some(row);
                if let Ok(dlg) = GetParent(hwnd) {
                    let _ = EndDialog(dlg, 1);
                }
                return LRESULT(0);
            }
        }
        if msg == WM_NCDESTROY {
            let r = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = RemoveWindowSubclass(hwnd, Some(list_proc), SUBCLASS_ID);
            return r;
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

impl ControlCodeDialog for WinControlCodeDialog {
    fn show_control_codes(
        &self,
        owner: NativeWindow,
        spec: &ControlCodeDialogSpec,
    ) -> Result<Option<usize>> {
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        // SAFETY: init は有効な構造体
        let _ = unsafe { InitCommonControlsEx(&raw const init) };
        let template = build_template(spec);
        let mut state = State { spec, chosen: None };
        show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw mut state as isize),
        )?;
        Ok(state.chosen)
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/control_dialog/tests.rs"]
mod tests;
