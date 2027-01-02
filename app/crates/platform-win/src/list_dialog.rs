//! 「一覧から 1 つ選択し、3 つのボタンのいずれかで閉じる」ダイアログ(タイプ別設定一覧)。
//! 押してもダイアログを閉じないボタン(初期化・複製・↑・↓・追加・削除)は呼び出し側の処理に委ね、一覧を再構築する。
//! OS 標準のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作成する(組み立ては `dlgtemplate.rs`)。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{
    ListAction, ListDialog, ListDialogOutcome, ListDialogSpec, ListHandlers, ListRowHandlers,
    ListUpdate, NativeWindow, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    EndDialog, GetDlgItem, IDCANCEL, IDOK, IDYES, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT,
    LB_SETCURSEL, LBN_DBLCLK, LBN_SELCHANGE, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO,
    MESSAGEBOX_STYLE, MessageBoxW, SendDlgItemMessageW, WM_COMMAND, WM_INITDIALOG,
};
use windows::core::PCWSTR;

use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, CLASS_BUTTON, CLASS_LISTBOX,
    CLASS_STATIC, DLG_MARGIN, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, Template, WS_BORDER, WS_TABSTOP,
    WS_VSCROLL, is_checked, list_box_selection, set_check, show_modal, state_mut, store_state,
};
use crate::wide::to_wide;

pub struct WinListDialog;

const ID_CAPTION: i32 = 100;
const ID_LIST: i32 = 101;
const ID_APPLY: i32 = 110;
const ID_CHECK: i32 = 111;
/// 選択行用ボタンとチェックボックスのベース ID(`ID_ROW_CHECK_BASE + インデックス`)
const ID_ROW_BUTTON: i32 = 113;
const ID_ROW_CHECK_BASE: i32 = 300;
/// 押しても閉じないアクションボタンのベース ID(`ID_ACTION_BASE + インデックス`)
const ID_ACTION_BASE: i32 = 200;

/// ダイアログの大きさ(ダイアログ単位): 左に一覧、右にボタンの列
const DLG_H: i16 = 176;
const LIST_W: i16 = 168;
const LIST_Y: i16 = 19;
const BUTTON_X: i16 = DLG_MARGIN + LIST_W + 6;
const BUTTON_W: i16 = 62;
/// ボタンを広げる指定のときの幅
const BUTTON_W_WIDE: i16 = 112;
const BUTTON_STEP: i16 = 16;
/// 閉じるボタンの列と、押しても閉じないボタンの列の間
const BUTTON_GAP: i16 = 8;
/// 一覧の下のチェックボックス: 一覧との間隔と高さ(幅はダイアログ幅から余白を除いたもの)
const CHECK_GAP: i16 = 4;
const CHECK_H: i16 = 10;
/// 選択行用ボタンの幅
const ROW_BUTTON_W: i16 = 150;

/// ボタンの幅
fn button_width(spec: &ListDialogSpec) -> i16 {
    if spec.wide_buttons {
        BUTTON_W_WIDE
    } else {
        BUTTON_W
    }
}

/// ダイアログの幅(余白・一覧・間・ボタン・余白)
fn dialog_width(spec: &ListDialogSpec) -> i16 {
    BUTTON_X + button_width(spec) + DLG_MARGIN
}

/// 一覧の下端の縦の位置。右の列のボタンが一覧より下まで続くときは、右の列の下端に合わせる
fn list_bottom(spec: &ListDialogSpec) -> i16 {
    // 設定変更・キャンセル、あれば一時適用
    let top = 2 + i16::from(!spec.apply_text.is_empty());
    let actions = spec.actions.len() as i16;
    let column = LIST_Y + (top + actions) * BUTTON_STEP + BUTTON_GAP - (BUTTON_STEP - BUTTON_H);
    column.max(DLG_H - DLG_MARGIN)
}

/// 一覧の下に配置するコントロールの Y 座標(ダイアログ単位)とダイアログ全体の高さ。
/// 一覧の下に、チェックボックス・選択行用チェックボックス群・その下のボタンの順で縦に並べる
struct Below {
    check_y: i16,
    /// 選択行用チェックボックスの先頭の Y 座標(以降はチェック高さ + 間隔ずつ下げる)
    row_check_y: i16,
    row_button_y: i16,
    height: i16,
}

/// `row_checks`: 選択行用チェックボックスの個数(コントロールを置かない場合は None)
fn below_list(spec: &ListDialogSpec, row_checks: Option<usize>) -> Below {
    let mut y = list_bottom(spec);
    let mut check_y = 0;
    if spec.check.is_some() {
        check_y = y + CHECK_GAP;
        y = check_y + CHECK_H;
    }
    let (mut row_check_y, mut row_button_y) = (0, 0);
    if let Some(n) = row_checks {
        row_check_y = y + CHECK_GAP;
        row_button_y = y + n as i16 * (CHECK_H + CHECK_GAP) + CHECK_GAP;
        y = row_button_y + BUTTON_H;
    }
    Below {
        check_y,
        row_check_y,
        row_button_y,
        height: y + DLG_MARGIN,
    }
}

/// `row_checks`: 選択行用チェックボックスの個数(`spec.row_controls` とハンドラーの両方があるときに配置)
fn build_template(spec: &ListDialogSpec, row_checks: Option<usize>) -> Vec<u16> {
    let below = below_list(spec, row_checks);
    let (dlg_w, dlg_h) = (dialog_width(spec), below.height);
    let button_w = button_width(spec);
    // 一時適用のボタンは、文言が空のときは出さない
    let show_apply = !spec.apply_text.is_empty();
    // コントロール数: 見出し・一覧・設定変更・(一時適用)・キャンセル・アクションボタン・(チェック)・(行チェック群とボタン)
    let count = 4
        + usize::from(show_apply)
        + spec.actions.len()
        + usize::from(spec.check.is_some())
        + row_checks.map_or(0, |n| n + 1);
    let mut t = Template::dialog(&spec.title, count as u16, (dlg_w, dlg_h));
    t.item(
        0,
        (DLG_MARGIN, DLG_MARGIN, dlg_w - 2 * DLG_MARGIN, 8),
        ID_CAPTION,
        CLASS_STATIC,
        &spec.caption,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | WS_BORDER | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT,
        (DLG_MARGIN, LIST_Y, LIST_W, list_bottom(spec) - LIST_Y),
        ID_LIST,
        CLASS_LISTBOX,
        "",
    );
    // 右の列: 設定変更・一時適用・キャンセル、すき間、押しても閉じないボタン
    let mut y = LIST_Y;
    for (style, id, text) in [
        (BS_DEFPUSHBUTTON, IDOK.0, &spec.change_text),
        (BS_PUSHBUTTON, ID_APPLY, &spec.apply_text),
        (BS_PUSHBUTTON, IDCANCEL.0, &spec.cancel_text),
    ] {
        if id == ID_APPLY && !show_apply {
            continue;
        }
        t.item(
            WS_TABSTOP | style,
            (BUTTON_X, y, button_w, BUTTON_H),
            id,
            CLASS_BUTTON,
            text,
        );
        y += BUTTON_STEP;
    }
    y += BUTTON_GAP;
    for (i, action) in spec.actions.iter().enumerate() {
        t.item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (BUTTON_X, y, button_w, BUTTON_H),
            ID_ACTION_BASE + i as i32,
            CLASS_BUTTON,
            &action.text,
        );
        y += BUTTON_STEP;
    }
    // 一覧の下のチェック
    if let Some(check) = &spec.check {
        t.item(
            WS_TABSTOP | BS_AUTOCHECKBOX,
            (DLG_MARGIN, below.check_y, dlg_w - 2 * DLG_MARGIN, CHECK_H),
            ID_CHECK,
            CLASS_BUTTON,
            &check.text,
        );
    }
    // 選択行用チェックボックス(縦並び)とその下のボタン
    if row_checks.is_some()
        && let Some(row) = &spec.row_controls
    {
        for (i, text) in row.checks.iter().enumerate() {
            t.item(
                WS_TABSTOP | BS_AUTOCHECKBOX,
                (
                    DLG_MARGIN,
                    below.row_check_y + i as i16 * (CHECK_H + CHECK_GAP),
                    dlg_w - 2 * DLG_MARGIN,
                    CHECK_H,
                ),
                ID_ROW_CHECK_BASE + i as i32,
                CLASS_BUTTON,
                text,
            );
        }
        t.item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (DLG_MARGIN, below.row_button_y, ROW_BUTTON_W, BUTTON_H),
            ID_ROW_BUTTON,
            CLASS_BUTTON,
            &row.button_text,
        );
    }
    t.0
}

/// ダイアログプロシージャへ渡す状態
struct State<'a> {
    spec: &'a ListDialogSpec,
    handlers: &'a ListHandlers<'a>,
    /// 選択行用チェックボックスとボタンのハンドラー(コントロールを置いた場合のみ)
    row: Option<&'a ListRowHandlers<'a>>,
    outcome: Option<ListDialogOutcome>,
}

/// 現在選択されている行(無ければ None)
fn current_row(hdlg: HWND) -> Option<usize> {
    list_box_selection(hdlg, ID_LIST)
}

/// 選択行用チェックボックスとボタンに、その行の状態を反映する(チェック状態・有効/無効)。
/// 無効化されたコントロールにフォーカスがあった場合は一覧へ戻す
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn apply_row_state(hdlg: HWND, state: &State) {
    let Some(row_handlers) = state.row else {
        return;
    };
    // SAFETY: hdlg は処理中のダイアログ。コントロールはテンプレートで作成済み。文字列は NUL 終端で呼び出しの間だけ有効
    unsafe {
        let Some(row) = current_row(hdlg) else {
            return;
        };
        let s = (row_handlers.state)(row);
        let focus = GetFocus();
        let mut lost_focus = false;
        let mut parts: Vec<(i32, bool)> = Vec::new();
        for (i, check) in s.checks.iter().enumerate() {
            let id = ID_ROW_CHECK_BASE + i as i32;
            set_check(hdlg, id, check.checked);
            parts.push((id, check.enabled));
        }
        parts.push((ID_ROW_BUTTON, s.button_enabled));
        for (id, enabled) in parts {
            if let Ok(h) = GetDlgItem(Some(hdlg), id) {
                let _ = EnableWindow(h, enabled);
                lost_focus |= !enabled && h == focus;
            }
        }
        if lost_focus && let Ok(list) = GetDlgItem(Some(hdlg), ID_LIST) {
            let _ = SetFocus(Some(list));
        }
    }
}

/// 選択行用チェックボックス(`check` がインデックス)またはボタン(None)が押されたときの処理
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn press_row(hdlg: HWND, state: &State, check: Option<usize>) {
    let Some(row_handlers) = state.row else {
        return;
    };
    // SAFETY: hdlg は処理中のダイアログ。コントロールはテンプレートで作成済み
    unsafe {
        let Some(row) = current_row(hdlg) else {
            return;
        };
        let message = if let Some(n) = check {
            let id = ID_ROW_CHECK_BASE + n as i32;
            let on = is_checked(hdlg, id);
            (row_handlers.check)(row, n, on)
        } else {
            (row_handlers.button)(row)
        };
        // 失敗時にチェック状態が元に戻るよう、処理後の状態を再取得して反映する
        apply_row_state(hdlg, state);
        if let Some(message) = message {
            ask(hdlg, &message, &state.spec.title, false);
        }
    }
}

/// チェックボックスの現在値(配置されていなければ false)
fn check_value(hdlg: HWND, spec: &ListDialogSpec) -> bool {
    spec.check.is_some() && is_checked(hdlg, ID_CHECK)
}

/// 押しても閉じないアクションボタンの有効/無効を反映する
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn apply_enabled(hdlg: HWND, enabled: &[bool], count: usize) {
    // SAFETY: hdlg は処理中のダイアログ。ボタンはテンプレートで作ってある
    unsafe {
        for i in 0..count {
            if let Ok(h) = GetDlgItem(Some(hdlg), ID_ACTION_BASE + i as i32) {
                let _ = EnableWindow(h, enabled.get(i).copied().unwrap_or(false));
            }
        }
    }
}

/// 一覧の内容を `items` に置き換え、`selected` を選択する
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn fill_list(hdlg: HWND, items: &[String], selected: usize) {
    // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、呼び出しの間だけ有効
    unsafe {
        SendDlgItemMessageW(hdlg, ID_LIST, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
        for item in items {
            let w = to_wide(item);
            SendDlgItemMessageW(
                hdlg,
                ID_LIST,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(w.as_ptr() as isize),
            );
        }
        SendDlgItemMessageW(hdlg, ID_LIST, LB_SETCURSEL, WPARAM(selected), LPARAM(0));
    }
}

/// メッセージボックスを出す。はい・いいえなら、はいのとき true
///
/// # Safety
/// `hdlg` は処理中のダイアログ
pub(crate) unsafe fn ask(hdlg: HWND, message: &str, title: &str, yes_no: bool) -> bool {
    let (m, t) = (to_wide(message), to_wide(title));
    let style = if yes_no {
        MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0)
    } else {
        MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONINFORMATION.0)
    };
    // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、呼び出しの間だけ有効
    unsafe { MessageBoxW(Some(hdlg), PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), style) == IDYES }
}

/// 押しても閉じないボタン `index` が押された
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn press(hdlg: HWND, state: &State, index: usize) {
    let Some(button) = state.spec.actions.get(index) else {
        return;
    };
    // SAFETY: hdlg は処理中のダイアログ。ID_LIST のコントロールはテンプレートで作成済み
    unsafe {
        let cur = SendDlgItemMessageW(hdlg, ID_LIST, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        if cur < 0 {
            return;
        }
        let row = cur as usize;
        if let Some(question) = (state.handlers.confirm)(button.action, row)
            && !ask(hdlg, &question, &state.spec.title, true)
        {
            return;
        }
        let ListUpdate {
            items,
            selected,
            enabled,
            message,
        } = (state.handlers.press)(NativeWindow(hdlg.0 as isize), button.action, row);
        fill_list(hdlg, &items, selected);
        apply_enabled(hdlg, &enabled, state.spec.actions.len());
        apply_row_state(hdlg, state);
        // 押したボタンが無効化されてもキーボード操作を続けられるよう、一覧へフォーカスを戻す
        if let Ok(list) = GetDlgItem(Some(hdlg), ID_LIST) {
            let _ = SetFocus(Some(list));
        }
        if let Some(message) = message {
            ask(hdlg, &message, &state.spec.title, false);
        }
    }
}

/// 一覧の選択行を読み取り、`action` でダイアログを閉じる
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn finish(hdlg: HWND, state: &mut State, action: ListAction) {
    // SAFETY: hdlg は処理中のダイアログ。ID_LIST のコントロールはテンプレートで作成済み
    unsafe {
        let cur = SendDlgItemMessageW(hdlg, ID_LIST, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        if cur >= 0 {
            state.outcome = Some(ListDialogOutcome {
                action,
                selected: cur as usize,
                checked: check_value(hdlg, state.spec),
            });
            let _ = EndDialog(hdlg, 1);
        }
    }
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
            fill_list(hdlg, &state.spec.items, state.spec.selected);
            let enabled = (state.handlers.enabled)(state.spec.selected);
            apply_enabled(hdlg, &enabled, state.spec.actions.len());
            if let Some(check) = &state.spec.check {
                set_check(hdlg, ID_CHECK, check.checked);
            }
            apply_row_state(hdlg, state);
            crate::darkdlg::init_dialog(hdlg);
            // 1 を返すと、既定のフォーカス(最初の TABSTOP の一覧)になる
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if id == ID_LIST && code == LBN_DBLCLK {
                finish(hdlg, state, ListAction::Apply);
                return 1;
            }
            if id == ID_LIST && code == LBN_SELCHANGE {
                let cur = SendDlgItemMessageW(hdlg, ID_LIST, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                if cur >= 0 {
                    let enabled = (state.handlers.enabled)(cur as usize);
                    apply_enabled(hdlg, &enabled, state.spec.actions.len());
                    apply_row_state(hdlg, state);
                }
                return 1;
            }
            if id == ID_ROW_BUTTON {
                press_row(hdlg, state, None);
                return 1;
            }
            let checks = state
                .spec
                .row_controls
                .as_ref()
                .filter(|_| state.row.is_some())
                .map_or(0, |r| r.checks.len() as i32);
            if (ID_ROW_CHECK_BASE..ID_ROW_CHECK_BASE + checks).contains(&id) {
                press_row(hdlg, state, Some((id - ID_ROW_CHECK_BASE) as usize));
                return 1;
            }
            if (ID_ACTION_BASE..ID_ACTION_BASE + state.spec.actions.len() as i32).contains(&id) {
                press(hdlg, state, (id - ID_ACTION_BASE) as usize);
                return 1;
            }
            if id == IDOK.0 {
                finish(hdlg, state, ListAction::Change);
                return 1;
            }
            if id == ID_APPLY {
                finish(hdlg, state, ListAction::Apply);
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

impl ListDialog for WinListDialog {
    fn show_list(
        &self,
        owner: NativeWindow,
        spec: &ListDialogSpec,
        handlers: &ListHandlers<'_>,
    ) -> Result<Option<ListDialogOutcome>> {
        // 選択行用コントロールは、指定とハンドラーの両方があるときだけ配置する
        let row = handlers.row.filter(|_| spec.row_controls.is_some());
        let row_checks = row
            .and(spec.row_controls.as_ref())
            .map(|controls| controls.checks.len());
        let template = build_template(spec, row_checks);
        let mut state = State {
            spec,
            handlers,
            row,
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
#[path = "../../../test/platform-win/unit/list_dialog/tests.rs"]
mod tests;
