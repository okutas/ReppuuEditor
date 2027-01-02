//! 「外部コマンドの実行」ダイアログ: コマンド(履歴付き欄)、出力キャプチャ可否・文字コード・出力先、標準入力送信可否・
//! 文字コード、作業フォルダー(チェックボックスと履歴付き欄)を指定する。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で構築する(`dlgtemplate.rs`)。
//! 「...」ボタンは、このダイアログをオーナーにして実行ファイル選択ダイアログ・フォルダー選択ダイアログを表示する。
//! モーダルループを回すため、winit のイベント処理中からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::path::Path;

use reppuu_platform::{
    DialogSpec, EXEC_CHARSET_COUNT, ExecDialog, ExecDialogSpec, ExecDialogValues, FileDialog,
    NativeWindow, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, EndDialog, IDCANCEL, IDOK,
    MB_ICONWARNING, MB_OK, MessageBoxW, PostMessageW, SendDlgItemMessageW, WM_APP, WM_COMMAND,
    WM_INITDIALOG,
};
use windows::core::PCWSTR;

use crate::dialog::WinFileDialog;
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W,
    CBN_EDITCHANGE, CBN_SELCHANGE, CBS_AUTOHSCROLL, CBS_DROPDOWN, CBS_DROPDOWNLIST, CLASS_BUTTON,
    CLASS_COMBOBOX, CLASS_STATIC, DLG_MARGIN, Template, WS_GROUP, WS_TABSTOP, WS_VSCROLL, enable,
    get_text, is_checked, set_check, set_text, show_modal, state_mut, store_state,
};
use crate::wide::to_wide;

pub struct WinExecDialog;

const ID_COMMAND_LABEL: i32 = 100;
const ID_COMMAND: i32 = 101;
const ID_BROWSE_EXE: i32 = 102;
const ID_NOTE: i32 = 103;
const ID_CAPTURE: i32 = 104;
const ID_CAPTURE_CHARSET: i32 = 105;
const ID_TO_OUTPUT: i32 = 106;
const ID_TO_EDITOR: i32 = 107;
const ID_STDIN: i32 = 108;
const ID_STDIN_CHARSET: i32 = 109;
const ID_USE_DIR: i32 = 110;
const ID_DIR: i32 = 111;
const ID_BROWSE_DIR: i32 = 112;
/// コントロール数(テンプレートヘッダに記載)
const ITEM_COUNT: u16 = 15;

/// 「...」のボタンの文字
const BROWSE_TEXT: &str = "...";

/// 入力変更後に「実行」ボタンの有効状態を更新するためのカスタムメッセージ(選択語が欄へ反映されてから判定するため再ポストする)
const WM_UPDATE_OK: u32 = WM_APP + 1;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 290;
const DLG_H: i16 = 166;

fn build_template(spec: &ExecDialogSpec) -> Vec<u16> {
    let mut t = Template::dialog(&spec.title, ITEM_COUNT, (DLG_W, DLG_H));
    t.item(
        0,
        (DLG_MARGIN, DLG_MARGIN, 200, 9),
        ID_COMMAND_LABEL,
        CLASS_STATIC,
        &spec.command_label,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWN | CBS_AUTOHSCROLL,
        (DLG_MARGIN, 18, 232, 100),
        ID_COMMAND,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (243, 17, 40, BUTTON_H),
        ID_BROWSE_EXE,
        CLASS_BUTTON,
        BROWSE_TEXT,
    );
    t.item(
        0,
        (DLG_MARGIN, 36, 276, 9),
        ID_NOTE,
        CLASS_STATIC,
        &spec.note,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (DLG_MARGIN, 54, 112, 10),
        ID_CAPTURE,
        CLASS_BUTTON,
        &spec.capture_label,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        (123, 52, 66, 60),
        ID_CAPTURE_CHARSET,
        CLASS_COMBOBOX,
        "",
    );
    // 2 つのラジオを続けて作る(矢印キーで行き来できるように)。次のチェックから、別の組
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTORADIOBUTTON,
        (21, 68, 130, 10),
        ID_TO_OUTPUT,
        CLASS_BUTTON,
        &spec.to_output_label,
    );
    t.item(
        BS_AUTORADIOBUTTON,
        (21, 80, 130, 10),
        ID_TO_EDITOR,
        CLASS_BUTTON,
        &spec.to_editor_label,
    );
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTOCHECKBOX,
        (DLG_MARGIN, 98, 112, 10),
        ID_STDIN,
        CLASS_BUTTON,
        &spec.stdin_label,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        (123, 96, 66, 60),
        ID_STDIN_CHARSET,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (DLG_MARGIN, 116, 112, 10),
        ID_USE_DIR,
        CLASS_BUTTON,
        &spec.dir_label,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWN | CBS_AUTOHSCROLL,
        (DLG_MARGIN, 128, 232, 100),
        ID_DIR,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (243, 127, 40, BUTTON_H),
        ID_BROWSE_DIR,
        CLASS_BUTTON,
        BROWSE_TEXT,
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (177, 147, BUTTON_W, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (233, 147, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャに渡す状態
struct State<'a> {
    spec: &'a ExecDialogSpec,
    check: &'a dyn Fn(&ExecDialogValues) -> Option<String>,
    outcome: Option<ExecDialogValues>,
}

/// コンボボックス `id` に、行を足す
fn add_items<'a>(hdlg: HWND, id: i32, items: impl IntoIterator<Item = &'a String>) {
    for item in items {
        let w = to_wide(item);
        // SAFETY: hdlg は、いま処理しているダイアログ。文字列は NUL 終端で、送っている間だけ使う
        unsafe {
            SendDlgItemMessageW(
                hdlg,
                id,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(w.as_ptr() as isize),
            );
        }
    }
}

/// 選んでいる行の番号(選んでいなければ 0)
fn selected(hdlg: HWND, id: i32) -> usize {
    // SAFETY: hdlg は、いま処理しているダイアログ
    let cur = unsafe { SendDlgItemMessageW(hdlg, id, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
    usize::try_from(cur)
        .unwrap_or(0)
        .min(EXEC_CHARSET_COUNT - 1)
}

fn select(hdlg: HWND, id: i32, index: usize) {
    // SAFETY: hdlg は、いま処理しているダイアログ
    unsafe {
        SendDlgItemMessageW(hdlg, id, CB_SETCURSEL, WPARAM(index), LPARAM(0));
    }
}

/// 入力の値を読む
fn read_values(hdlg: HWND) -> ExecDialogValues {
    ExecDialogValues {
        command: get_text(hdlg, ID_COMMAND),
        capture: is_checked(hdlg, ID_CAPTURE),
        capture_charset: selected(hdlg, ID_CAPTURE_CHARSET),
        to_editor: is_checked(hdlg, ID_TO_EDITOR),
        stdin: is_checked(hdlg, ID_STDIN),
        stdin_charset: selected(hdlg, ID_STDIN_CHARSET),
        use_dir: is_checked(hdlg, ID_USE_DIR),
        dir: get_text(hdlg, ID_DIR),
    }
}

/// 有効・無効の切り替え: ラジオ 2 つと出力文字コードは出力キャプチャ時のみ、標準入力文字コードは標準入力送信時のみ、
/// 作業フォルダー欄と「...」は作業フォルダーチェック時のみ有効にする。コマンドが空なら「実行」も無効
fn apply_enable(hdlg: HWND) {
    let capture = is_checked(hdlg, ID_CAPTURE);
    for id in [ID_CAPTURE_CHARSET, ID_TO_OUTPUT, ID_TO_EDITOR] {
        enable(hdlg, id, capture);
    }
    enable(hdlg, ID_STDIN_CHARSET, is_checked(hdlg, ID_STDIN));
    let use_dir = is_checked(hdlg, ID_USE_DIR);
    enable(hdlg, ID_DIR, use_dir);
    enable(hdlg, ID_BROWSE_DIR, use_dir);
    enable(hdlg, IDOK.0, !get_text(hdlg, ID_COMMAND).trim().is_empty());
}

/// 最初の値を入れる
fn init(hdlg: HWND, spec: &ExecDialogSpec) {
    let v = &spec.values;
    add_items(hdlg, ID_COMMAND, &spec.commands);
    add_items(hdlg, ID_DIR, &spec.dirs);
    add_items(hdlg, ID_CAPTURE_CHARSET, &spec.charsets);
    add_items(hdlg, ID_STDIN_CHARSET, &spec.charsets);
    set_text(hdlg, ID_COMMAND, &v.command);
    set_text(hdlg, ID_DIR, &v.dir);
    set_check(hdlg, ID_CAPTURE, v.capture);
    select(hdlg, ID_CAPTURE_CHARSET, v.capture_charset);
    set_check(hdlg, ID_TO_OUTPUT, !v.to_editor);
    set_check(hdlg, ID_TO_EDITOR, v.to_editor);
    set_check(hdlg, ID_STDIN, v.stdin);
    select(hdlg, ID_STDIN_CHARSET, v.stdin_charset);
    set_check(hdlg, ID_USE_DIR, v.use_dir);
    apply_enable(hdlg);
}

/// コマンドの「...」: 「開く」のダイアログ(実行ファイル。1 つ選ぶ)を出し、選んだパスを `"` で囲んで欄の頭に入れる。
/// 最初のフォルダーは、指定されたフォルダー
fn browse_exe(hdlg: HWND, spec: &ExecDialogSpec) {
    let dialog = DialogSpec {
        title: spec.browse_exe_title.clone(),
        filters: spec.browse_exe_filters.clone(),
        folder: spec.browse_exe_folder.clone(),
        ..DialogSpec::default()
    };
    if let Ok(Some(path)) = WinFileDialog.open_file(NativeWindow(hdlg.0 as isize), &dialog) {
        let quoted = format!("\"{}\"", path.display());
        let current = get_text(hdlg, ID_COMMAND);
        let text = if current.trim().is_empty() {
            quoted
        } else {
            format!("{quoted} {current}")
        };
        set_text(hdlg, ID_COMMAND, &text);
        apply_enable(hdlg);
    }
}

/// 作業フォルダーの「...」: フォルダーを選ぶダイアログを出し、選んだフォルダーを欄に入れる。
/// 最初のフォルダーは、欄にあるフォルダー、無ければ指定されたフォルダー
fn browse_dir(hdlg: HWND, spec: &ExecDialogSpec) {
    let current = get_text(hdlg, ID_DIR);
    let typed = Path::new(current.trim());
    let folder = if !current.trim().is_empty() && typed.is_dir() {
        Some(typed.to_path_buf())
    } else {
        spec.browse_dir_folder.clone()
    };
    let dialog = DialogSpec {
        title: spec.browse_dir_title.clone(),
        folder,
        ..DialogSpec::default()
    };
    if let Ok(Some(path)) = WinFileDialog.pick_folder(NativeWindow(hdlg.0 as isize), &dialog) {
        set_text(hdlg, ID_DIR, &path.display().to_string());
    }
}

/// 「実行」: 値を読み取り、検証関数がエラーメッセージを返した場合は表示してダイアログを開いたままにし、問題なければ閉じる
fn accept(hdlg: HWND, state: &mut State) {
    let values = read_values(hdlg);
    if let Some(message) = (state.check)(&values) {
        let (text, title) = (to_wide(&message), to_wide(&state.spec.title));
        // SAFETY: 文字列は NUL 終端で呼び出し中のみ有効。オーナーは処理中のダイアログ
        unsafe {
            MessageBoxW(
                Some(hdlg),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONWARNING,
            );
        }
        return;
    }
    state.outcome = Some(values);
    // SAFETY: いま処理しているダイアログを閉じる
    let _ = unsafe { EndDialog(hdlg, 1) };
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
        if msg == WM_UPDATE_OK {
            apply_enable(hdlg);
            return 1;
        }
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match id {
                ID_CAPTURE | ID_STDIN | ID_USE_DIR if code == BN_CLICKED => {
                    apply_enable(hdlg);
                    return 1;
                }
                // 欄の編集時・一覧からの選択時(選択語が欄へ反映されるのはこの通知の後)
                ID_COMMAND if code == CBN_EDITCHANGE => {
                    apply_enable(hdlg);
                    return 1;
                }
                ID_COMMAND if code == CBN_SELCHANGE => {
                    let _ = PostMessageW(Some(hdlg), WM_UPDATE_OK, WPARAM(0), LPARAM(0));
                    return 1;
                }
                ID_BROWSE_EXE if code == BN_CLICKED => {
                    browse_exe(hdlg, state.spec);
                    return 1;
                }
                ID_BROWSE_DIR if code == BN_CLICKED => {
                    browse_dir(hdlg, state.spec);
                    return 1;
                }
                _ => {}
            }
            if id == IDOK.0 {
                accept(hdlg, state);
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

impl ExecDialog for WinExecDialog {
    fn show_exec(
        &self,
        owner: NativeWindow,
        spec: &ExecDialogSpec,
        check: &dyn Fn(&ExecDialogValues) -> Option<String>,
    ) -> Result<Option<ExecDialogValues>> {
        let template = build_template(spec);
        let mut state = State {
            spec,
            check,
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
#[path = "../../../test/platform-win/unit/exec_dialog/tests.rs"]
mod tests;
