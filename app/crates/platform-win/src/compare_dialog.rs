//! 「ファイル内容比較」のダイアログ: 比べる相手のウィンドウを一覧から選び、「左右に表示」を選ぶ。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作る(組み立ては `dlgtemplate.rs`)。
//! モーダルのループを回すので、winit のイベント処理の中からは呼ばないこと(app の `Notice` の流れで出す)。

use reppuu_platform::{
    CompareDialog, CompareDialogSpec, CompareDialogValues, NativeWindow, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EndDialog, IDCANCEL, IDOK, LBN_DBLCLK, WM_COMMAND, WM_INITDIALOG,
};

use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W, CLASS_BUTTON, CLASS_EDIT,
    CLASS_LISTBOX, CLASS_STATIC, DLG_MARGIN, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY,
    LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, Template, WS_BORDER, WS_HSCROLL, WS_TABSTOP, WS_VSCROLL,
    fill_list_box, is_checked, list_box_selection, set_check, set_text, show_modal, state_mut,
    store_state,
};

pub struct WinCompareDialog;

const ID_PATH: i32 = 101;
const ID_LABEL: i32 = 102;
const ID_SIDE: i32 = 103;
const ID_LIST: i32 = 104;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 365;
const DLG_H: i16 = 165;

fn build_template(spec: &CompareDialogSpec) -> Vec<u16> {
    let mut t = Template::dialog(&spec.title, 6, (DLG_W, DLG_H)); // 項目の数は 6
    // 編集中のファイルのパスは、読むだけの複数行の欄(タブでは止まらない)
    t.item(
        WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        (DLG_MARGIN, DLG_MARGIN, 355, 20),
        ID_PATH,
        CLASS_EDIT,
        "",
    );
    t.item(0, (5, 31, 240, 10), ID_LABEL, CLASS_STATIC, &spec.label);
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (262, 30, 96, 10),
        ID_SIDE,
        CLASS_BUTTON,
        &spec.side_by_side_label,
    );
    // 並べ替えない(ウィンドウ一覧の並びのまま)
    t.item(
        WS_TABSTOP | WS_VSCROLL | WS_HSCROLL | WS_BORDER | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT,
        (5, 42, 355, 95),
        ID_LIST,
        CLASS_LISTBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (244, 145, BUTTON_W, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (304, 145, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャに渡す状態
struct State<'a> {
    spec: &'a CompareDialogSpec,
    outcome: Option<CompareDialogValues>,
}

/// 入力の値を読む
fn read_values(hdlg: HWND, spec: &CompareDialogSpec) -> CompareDialogValues {
    CompareDialogValues {
        selected: list_box_selection(hdlg, ID_LIST).unwrap_or(spec.values.selected),
        side_by_side: is_checked(hdlg, ID_SIDE),
    }
}

/// 最初の値を入れる
fn init(hdlg: HWND, spec: &CompareDialogSpec) {
    set_text(hdlg, ID_PATH, &spec.edit_path);
    fill_list_box(hdlg, ID_LIST, &spec.items, spec.values.selected);
    set_check(hdlg, ID_SIDE, spec.values.side_by_side);
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `State` を保存している。
    // ダイアログが閉じるまで、呼び出し側の `State` は有効
    unsafe {
        // ダークのときの背景と文字の色
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            let state = &*(lparam.0 as *const State);
            init(hdlg, state.spec);
            crate::darkdlg::init_dialog(hdlg);
            // 1 を返すと既定のフォーカス(最初の TABSTOP のコントロール)になる
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            // 行のダブルクリックは OK と同じ
            if (id == ID_LIST && code == LBN_DBLCLK) || id == IDOK.0 {
                state.outcome = Some(read_values(hdlg, state.spec));
                let _ = EndDialog(hdlg, 1);
                return 1;
            }
            if id == IDCANCEL.0 {
                let _ = EndDialog(hdlg, 0);
                return 1;
            }
        }
    }
    0
}

impl CompareDialog for WinCompareDialog {
    fn show_compare(
        &self,
        owner: NativeWindow,
        spec: &CompareDialogSpec,
    ) -> Result<Option<CompareDialogValues>> {
        let template = build_template(spec);
        let mut state = State {
            spec,
            outcome: None,
        };
        show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw mut state as isize),
        )?;
        Ok(state.outcome)
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/compare_dialog/tests.rs"]
mod tests;
