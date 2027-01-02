//! 絞り込み入力欄と 2 列リストから 1 行選択するダイアログ(コードページ選択・ウィンドウ管理)。
//! OS 標準のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作成する(組み立ては `dlgtemplate.rs`)。
//! 入力文字が変わるたびに一覧を再構築する。Enter や行ダブルクリックで確定し、該当行が無い場合は OK を無効化する。
//! OK とキャンセルの間に追加ボタンを配置できる。押しても閉じないボタンは呼び出し側処理に委ね、
//! 絞り込み文字列を残したまま一覧を再構築する。閉じるボタンは押したボタンと選択行を返して終了する。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{
    NativeWindow, PickListButton, PickListDialog, PickListDialogSpec, PickListHandlers,
    PickListOutcome, PickListUpdate, Result, filter_cells,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RedrawWindow,
};
use windows::Win32::UI::Controls::{LVM_GETCOUNTPERPAGE, LVN_ITEMCHANGED, NM_DBLCLK, NMHDR};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EndDialog, GetDlgItem, GetParent, IDCANCEL, IDOK, WM_COMMAND, WM_INITDIALOG, WM_KEYDOWN,
    WM_NCDESTROY, WM_NOTIFY,
};

use crate::darkdlg::{self, fit_columns};
use crate::dlgtemplate::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W, CLASS_BUTTON, CLASS_EDIT, CLASS_STATIC,
    DLG_MARGIN, ES_AUTOHSCROLL, LISTVIEW_CLASS, Template, WS_BORDER, WS_TABSTOP, get_text,
    show_modal, state_mut, store_state,
};
use crate::list_dialog::ask;
use crate::lvutil::{
    LVS_EX_FULLROWSELECT, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, add_column, add_ext_style,
    add_row, clear_rows, init_common_controls, redraw_all, row_count, select_row, selected_row,
    send,
};

pub struct WinPickListDialog;

const ID_LABEL: i32 = 100;
const ID_LIST: i32 = 101;
const ID_FILTER: i32 = 102;
/// 追加ボタンのベース ID(`ID_BUTTON_BASE + インデックス`)
const ID_BUTTON_BASE: i32 = 200;

/// 入力欄のテキスト変更通知(`EN_CHANGE`)
const EN_CHANGE_CODE: u32 = 0x0300;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 320;
const DLG_H: i16 = 200;
/// 絞り込みの欄の行
const FILTER_Y: i16 = 7;
const FILTER_H: i16 = 12;
const LABEL_W: i16 = 60;
/// 一覧の上端
const LIST_Y: i16 = 24;
/// ボタンの上端を、下端から引く量
const BUTTON_FROM_BOTTOM: i16 = 21;
/// 下の段のボタンの間・右端の余白
const BUTTON_GAP: i16 = 4;
const BUTTON_RIGHT_MARGIN: i16 = 6;
/// 追加のボタンがあるときのボタンの幅(無いときは標準の幅 `BUTTON_W`)
const BUTTON_W_WITH_EXTRA: i16 = 64;

/// 下段ボタン(OK・追加ボタン・キャンセル。左から右へ右揃え配置)の左端 X 座標と幅。
/// 追加ボタンが無い場合は従来幅を使用する
fn button_slots(extra: usize) -> (Vec<i16>, i16) {
    let width = if extra == 0 {
        BUTTON_W
    } else {
        BUTTON_W_WITH_EXTRA
    };
    let count = (extra + 2) as i16;
    let first = DLG_W - BUTTON_RIGHT_MARGIN - count * width - (count - 1) * BUTTON_GAP;
    let xs = (0..count)
        .map(|i| first + i * (width + BUTTON_GAP))
        .collect();
    (xs, width)
}

fn build_template(spec: &PickListDialogSpec, extras: &[PickListButton]) -> Vec<u16> {
    // コントロール数: ラベル・入力欄・一覧・OK・追加ボタン・キャンセル
    let mut t = Template::dialog(&spec.title, (5 + extras.len()) as u16, (DLG_W, DLG_H));
    // ラベルは、すぐ次の入力欄のアクセスキーになる
    t.item(
        0,
        (DLG_MARGIN, FILTER_Y + 2, LABEL_W, 10),
        ID_LABEL,
        CLASS_STATIC,
        &spec.filter_label,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (
            DLG_MARGIN + LABEL_W,
            FILTER_Y,
            DLG_W - DLG_MARGIN * 2 - LABEL_W,
            FILTER_H,
        ),
        ID_FILTER,
        CLASS_EDIT,
        "",
    );
    t.item(
        WS_TABSTOP | WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
        (
            DLG_MARGIN,
            LIST_Y,
            DLG_W - DLG_MARGIN * 2,
            DLG_H - LIST_Y - BUTTON_FROM_BOTTOM - 5,
        ),
        ID_LIST,
        LISTVIEW_CLASS,
        "",
    );
    let y = DLG_H - BUTTON_FROM_BOTTOM;
    let (xs, width) = button_slots(extras.len());
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (xs[0], y, width, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    for (i, button) in extras.iter().enumerate() {
        t.item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (xs[i + 1], y, width, BUTTON_H),
            ID_BUTTON_BASE + i as i32,
            CLASS_BUTTON,
            &button.text,
        );
    }
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (xs[extras.len() + 1], y, width, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// 絞り込み入力欄のサブクラス ID
const FILTER_SUBCLASS_ID: usize = 0x5046;
/// 入力欄から一覧の選択を移動するキー(↑・↓・PageUp・PageDown)
const VK_PRIOR: usize = 0x21;
const VK_NEXT: usize = 0x22;
const VK_UP: usize = 0x26;
const VK_DOWN: usize = 0x28;

/// 一覧の選択をキー `key` の分だけ移動する(両端で停止。フォーカスは維持)。移動したら true
fn move_selection(list: HWND, key: usize) -> bool {
    let count = row_count(list);
    if count == 0 {
        return false;
    }
    // ページの行数は、少なくとも 1
    let page = usize::try_from(send(list, LVM_GETCOUNTPERPAGE, 0, 0))
        .unwrap_or(1)
        .max(1);
    let now = selected_row(list).unwrap_or(0);
    let next = match key {
        VK_UP => now.saturating_sub(1),
        VK_DOWN => now + 1,
        VK_PRIOR => now.saturating_sub(page),
        VK_NEXT => now + page,
        _ => return false,
    };
    select_row(list, Some(next.min(count - 1)));
    true
}

/// 絞り込み入力欄のサブクラスプロシージャ: ↑・↓・PageUp・PageDown はフォーカスを維持したまま一覧の選択を移動する
unsafe extern "system" fn filter_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: 入力欄はダイアログの子ウィンドウ。ウィンドウ破棄前にサブクラスを解除する
    unsafe {
        if msg == WM_KEYDOWN
            && let Ok(dlg) = GetParent(hwnd)
            && move_selection(item_of(dlg, ID_LIST), wparam.0)
        {
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY {
            let r = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = RemoveWindowSubclass(hwnd, Some(filter_proc), FILTER_SUBCLASS_ID);
            return r;
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// ダイアログプロシージャへ渡す状態
struct State<'a> {
    spec: &'a PickListDialogSpec,
    /// 配置している追加ボタン(ハンドラーが無い場合は空)
    extras: &'a [PickListButton],
    /// 追加ボタン用ハンドラー(追加ボタンが無い場合は None)
    handlers: Option<&'a PickListHandlers<'a>>,
    /// 一覧の全行(初期値は `spec.rows`。閉じないアクションボタン後は返却された行)
    rows: Vec<[String; 2]>,
    /// 表示中の行(表示行 → `rows` インデックス)
    view: Vec<usize>,
    chosen: Option<PickListOutcome>,
    /// 一覧再構築中フラグ(途中の選択変化通知でボタン状態を更新しない)
    rebuilding: bool,
}

fn item_of(hdlg: HWND, id: i32) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), id) }.unwrap_or_default()
}

/// 入力欄の文字に一致する行で一覧を再構築する。`keep`(`state.rows` インデックス)が残っていれば維持し、無ければ先頭を選択する。
/// 該当行が無い場合は OK と追加ボタンを無効化する
fn rebuild(hdlg: HWND, state: &mut State, keep: Option<usize>) {
    state.rebuilding = true;
    let list = item_of(hdlg, ID_LIST);
    state.view = filter_cells(
        state.rows.iter().map(<[String; 2]>::as_slice),
        &get_text(hdlg, ID_FILTER),
    );
    clear_rows(list);
    for (shown, &source) in state.view.iter().enumerate() {
        add_row(list, shown, &state.rows[source]);
    }
    fit_columns(list, state.spec.columns.len());
    let pick = keep
        .and_then(|k| state.view.iter().position(|&s| s == k))
        .or((!state.view.is_empty()).then_some(0));
    select_row(list, pick);
    // SAFETY: OK ボタンは処理中のダイアログのコントロール
    unsafe {
        let _ = EnableWindow(item_of(hdlg, IDOK.0), row_count(list) > 0);
    }
    repaint_list(list);
    state.rebuilding = false;
    sync_buttons(hdlg, state);
}

/// 一覧で選択中の行に対応する `state.rows` のインデックス
fn selected_source(hdlg: HWND, state: &State) -> Option<usize> {
    selected_row(item_of(hdlg, ID_LIST)).and_then(|shown| state.view.get(shown).copied())
}

/// 追加ボタンの有効/無効を反映する(`enabled` は `extras` と同じ順。不足分は無効)
fn apply_enabled(hdlg: HWND, enabled: &[bool], count: usize) {
    for i in 0..count {
        // SAFETY: ボタンは処理中のダイアログのコントロール(テンプレートで作成済み)
        unsafe {
            let _ = EnableWindow(
                item_of(hdlg, ID_BUTTON_BASE + i as i32),
                enabled.get(i).copied().unwrap_or(false),
            );
        }
    }
}

/// 選択行に合わせて追加ボタンの有効/無効を反映する(選択行が無ければすべて無効)
fn sync_buttons(hdlg: HWND, state: &State) {
    let (Some(handlers), false) = (state.handlers, state.extras.is_empty()) else {
        return;
    };
    let enabled = selected_source(hdlg, state).map_or_else(Vec::new, |row| (handlers.enabled)(row));
    apply_enabled(hdlg, &enabled, state.extras.len());
}

/// 押しても閉じないボタン `index` が押されたときの処理: 返却行で一覧を再構築する(絞り込み文字は維持)。
/// 行が空になったらダイアログを閉じる。通知メッセージがあれば表示する
fn press(hdlg: HWND, state: &mut State, index: usize) {
    let (Some(handlers), Some(button), Some(row)) = (
        state.handlers,
        state.extras.get(index),
        selected_source(hdlg, state),
    ) else {
        return;
    };
    let action = button.action;
    let PickListUpdate {
        close,
        rows,
        selected,
        enabled,
        message,
    } = (handlers.press)(action, row);
    if close {
        state.chosen = Some(PickListOutcome {
            button: Some(action),
            row,
        });
        // SAFETY: hdlg は処理中のダイアログ
        let _ = unsafe { EndDialog(hdlg, 1) };
        return;
    }
    if rows.is_empty() {
        // SAFETY: hdlg は処理中のダイアログ
        let _ = unsafe { EndDialog(hdlg, 0) };
        return;
    }
    state.rows = rows;
    rebuild(hdlg, state, Some(selected));
    // 選択行が処理の返却行のままなら、返却されたボタン有効状態を適用する
    if selected_source(hdlg, state) == Some(selected) {
        apply_enabled(hdlg, &enabled, state.extras.len());
    }
    // 押したボタンが無効化されてもキーボード操作を続けられるよう、一覧へフォーカスを戻す
    // SAFETY: 一覧は処理中のダイアログのコントロール
    let _ = unsafe { SetFocus(Some(item_of(hdlg, ID_LIST))) };
    if let Some(message) = message {
        // SAFETY: hdlg は処理中のダイアログ。文字列は呼び出しの間だけ有効
        unsafe { ask(hdlg, &message, &state.spec.title, false) };
    }
}

/// 押すと閉じる追加ボタン `index` が押されたときの処理: 選択行と押したボタンを返して閉じる
fn finish_button(hdlg: HWND, state: &mut State, index: usize) {
    let (Some(button), Some(row)) = (state.extras.get(index), selected_source(hdlg, state)) else {
        return;
    };
    state.chosen = Some(PickListOutcome {
        button: Some(button.action),
        row,
    });
    // SAFETY: hdlg は処理中のダイアログ
    let _ = unsafe { EndDialog(hdlg, 1) };
}

/// 一覧全体(枠・ヘッダーを含む)を再描画させる。行再構築後に旧描画が残るのを防ぐ
fn repaint_list(list: HWND) {
    redraw_all(list);
    // SAFETY: list は有効なウィンドウ
    let _ = unsafe {
        RedrawWindow(
            Some(list),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
        )
    };
}

/// 一覧で選択中の行を確定して閉じる
fn finish(hdlg: HWND, state: &mut State) {
    if let Some(row) = selected_source(hdlg, state) {
        state.chosen = Some(PickListOutcome { button: None, row });
        // SAFETY: hdlg は処理中のダイアログ
        let _ = unsafe { EndDialog(hdlg, 1) };
    }
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `State` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            let state = &mut *(lparam.0 as *mut State);
            let list = item_of(hdlg, ID_LIST);
            add_ext_style(list, LVS_EX_FULLROWSELECT);
            for (i, title) in state.spec.columns.iter().enumerate() {
                add_column(list, i, title, 0);
            }
            state.rows = state.spec.rows.clone();
            let first = state.spec.selected;
            rebuild(hdlg, state, Some(first));
            let _ = SetWindowSubclass(
                item_of(hdlg, ID_FILTER),
                Some(filter_proc),
                FILTER_SUBCLASS_ID,
                0,
            );
            darkdlg::init_dialog(hdlg);
            // ダークテーマでは文字の左右余白が広く、適用前の計測幅では文字が切れるため
            // テーマ適用後に列幅を再計測する(ライトモードでは変わらない)
            fit_columns(list, state.spec.columns.len());
            // 1 を返すと既定のフォーカス(先頭 TABSTOP の絞り込み入力欄)になる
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
                // 選択行が変化した(再構築中の通知は無視し、完了後にまとめて反映する)
                if hdr.idFrom == ID_LIST as usize
                    && hdr.code == LVN_ITEMCHANGED
                    && !state.rebuilding
                {
                    sync_buttons(hdlg, state);
                }
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == ID_FILTER && code == EN_CHANGE_CODE {
                    // 絞り込み前に選択していた行が残っていれば維持する
                    let keep = selected_source(hdlg, state);
                    rebuild(hdlg, state, keep);
                    return 1;
                }
                if (ID_BUTTON_BASE..ID_BUTTON_BASE + state.extras.len() as i32).contains(&id) {
                    let index = (id - ID_BUTTON_BASE) as usize;
                    if state.extras[index].closes {
                        finish_button(hdlg, state, index);
                    } else {
                        press(hdlg, state, index);
                    }
                    return 1;
                }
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

/// ダイアログを出して、閉じたときの答えを返す。`handlers` が無ければ追加のボタンは置かない
fn run(
    owner: NativeWindow,
    spec: &PickListDialogSpec,
    handlers: Option<&PickListHandlers<'_>>,
) -> Result<Option<PickListOutcome>> {
    init_common_controls();
    let extras: &[PickListButton] = if handlers.is_some() {
        &spec.buttons
    } else {
        &[]
    };
    let template = build_template(spec, extras);
    let mut state = State {
        spec,
        extras,
        handlers,
        rows: Vec::new(),
        view: Vec::new(),
        chosen: None,
        rebuilding: false,
    };
    show_modal(
        owner,
        &template,
        Some(dlg_proc),
        LPARAM(&raw mut state as isize),
    )?;
    Ok(state.chosen)
}

impl PickListDialog for WinPickListDialog {
    fn show_pick_list(
        &self,
        owner: NativeWindow,
        spec: &PickListDialogSpec,
    ) -> Result<Option<usize>> {
        Ok(run(owner, spec, None)?.map(|outcome| outcome.row))
    }

    fn show_pick_list_with(
        &self,
        owner: NativeWindow,
        spec: &PickListDialogSpec,
        handlers: &PickListHandlers<'_>,
    ) -> Result<Option<PickListOutcome>> {
        run(owner, spec, Some(handlers))
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/pick_dialog/tests.rs"]
mod tests;
