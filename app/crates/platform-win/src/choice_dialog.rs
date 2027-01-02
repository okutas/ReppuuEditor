//! 「一覧から1つ選ぶ + チェック」の小さなダイアログ(「文字コードの指定」)。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作る(組み立ては `dlgtemplate.rs`)。
//! モーダルのループを回すので、winit のイベント処理の中からは呼ばないこと(app の `Notice` の流れで出す)。

use reppuu_lang::{Id, tr};
use reppuu_platform::{
    CheckRule, ChoiceDialog, ChoiceDialogOutcome, ChoiceDialogSpec, NativeWindow, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, EndDialog, GetDlgItem, IDCANCEL, IDOK,
    SW_HIDE, SendDlgItemMessageW, ShowWindow, WM_COMMAND, WM_INITDIALOG,
};

use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, CBS_DROPDOWNLIST, CLASS_BUTTON,
    CLASS_COMBOBOX, CLASS_STATIC, Template, WS_TABSTOP, WS_VSCROLL, enable, is_checked, set_check,
    set_text, show_modal, state_mut, store_state,
};
use crate::wide::to_wide;

pub struct WinChoiceDialog;

const ID_LABEL: i32 = 100;
const ID_COMBO: i32 = 101;
const ID_CHECK: i32 = 102;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 200;
const DLG_H: i16 = 84;

fn build_template(title: &str) -> Vec<u16> {
    let mut t = Template::dialog(title, 5, (DLG_W, DLG_H)); // 項目の数は 5
    t.item(0, (10, 10, 180, 10), ID_LABEL, CLASS_STATIC, "");
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        (10, 22, 120, 90),
        ID_COMBO,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (10, 42, 80, 10),
        ID_CHECK,
        CLASS_BUTTON,
        "",
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (88, 62, 48, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        "OK",
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (142, 62, 48, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        tr(Id::DialogCancel),
    );
    t.0
}

/// ダイアログプロシージャに渡す状態
struct State<'a> {
    spec: &'a ChoiceDialogSpec,
    outcome: Option<ChoiceDialogOutcome>,
}

/// 一覧で `option` を選択したときのチェックボックスの (有効可否, チェック状態)(`platform-win/dialog.rs` の連動と同じ規則)
fn check_state(spec: &ChoiceDialogSpec, option: usize) -> (bool, bool) {
    let rule = spec.rules.get(option).copied().unwrap_or(CheckRule {
        enabled: false,
        default: false,
    });
    if !rule.enabled {
        return (false, false);
    }
    let checked = if option == spec.selected {
        spec.checked
    } else {
        rule.default
    };
    (true, checked)
}

fn apply_check(hdlg: HWND, spec: &ChoiceDialogSpec, option: usize) {
    let (enabled, checked) = check_state(spec, option);
    enable(hdlg, ID_CHECK, enabled);
    set_check(hdlg, ID_CHECK, checked);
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
            let spec = state.spec;
            set_text(hdlg, ID_LABEL, &spec.choice_label);
            set_text(hdlg, ID_CHECK, &spec.check_label);
            // チェックの文言が空なら非表示にする(非表示のコントロールには Tab も移動しない)
            if spec.check_label.is_empty()
                && let Ok(check) = GetDlgItem(Some(hdlg), ID_CHECK)
            {
                let _ = ShowWindow(check, SW_HIDE);
            }
            // ボタンの文言は、UI の言語に合わせる
            set_text(hdlg, IDOK.0, &spec.ok_text);
            set_text(hdlg, IDCANCEL.0, &spec.cancel_text);
            for o in &spec.options {
                let w = to_wide(o);
                SendDlgItemMessageW(
                    hdlg,
                    ID_COMBO,
                    CB_ADDSTRING,
                    WPARAM(0),
                    LPARAM(w.as_ptr() as isize),
                );
            }
            SendDlgItemMessageW(
                hdlg,
                ID_COMBO,
                CB_SETCURSEL,
                WPARAM(spec.selected),
                LPARAM(0),
            );
            apply_check(hdlg, spec, spec.selected);
            crate::darkdlg::init_dialog(hdlg);
            // 1 を返すと既定のフォーカス(最初の TABSTOP のコンボボックス)になる
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if id == ID_COMBO && code == CBN_SELCHANGE {
                let cur = SendDlgItemMessageW(hdlg, ID_COMBO, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                if cur >= 0 {
                    apply_check(hdlg, state.spec, cur as usize);
                }
                return 1;
            }
            if id == IDOK.0 {
                let cur = SendDlgItemMessageW(hdlg, ID_COMBO, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                let checked = is_checked(hdlg, ID_CHECK);
                if cur >= 0 {
                    state.outcome = Some(ChoiceDialogOutcome {
                        choice: cur as usize,
                        checked,
                    });
                }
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

impl ChoiceDialog for WinChoiceDialog {
    fn show_choice(
        &self,
        owner: NativeWindow,
        spec: &ChoiceDialogSpec,
    ) -> Result<Option<ChoiceDialogOutcome>> {
        let template = build_template(&spec.title);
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
#[path = "../../../test/platform-win/unit/choice_dialog/tests.rs"]
mod tests;
