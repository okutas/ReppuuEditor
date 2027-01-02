//! 「列の絞り込み」ダイアログ: 並べ替えボタン 2 つ、値選択(検索欄とチェックボックス付き一覧)、条件指定、
//! 解除・OK・キャンセル。固定サイズ。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//! 値一覧はタイマー経由で呼び出し側から 1 回だけ受け取る。チェック仕様は OS 非依存の
//! `TableFilterList` が保持し、ここは表示のみを担う(検索変更時は仮想リストの件数を更新して再描画する)。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{
    NativeWindow, Result, TABLE_FILTER_POLL_MS, TableFilterClosed, TableFilterDialog,
    TableFilterHandlers, TableFilterList, TableFilterMode, TableFilterSpec,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::Controls::{
    LVM_SETCOLUMNWIDTH, LVN_GETDISPINFOW, LVN_KEYDOWN, NM_CLICK, NMHDR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, EndDialog, GetDlgItem, GetWindowRect,
    IDCANCEL, IDOK, KillTimer, SWP_NOSIZE, SWP_NOZORDER, SendDlgItemMessageW, SetTimer,
    SetWindowPos, WM_COMMAND, WM_INITDIALOG, WM_NOTIFY, WM_TIMER,
};

use crate::darkdlg;
use crate::dlgtemplate::{
    BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBS_DROPDOWNLIST, CLASS_BUTTON,
    CLASS_COMBOBOX, CLASS_EDIT, CLASS_STATIC, DIALOG_FONT_POINTS, DS_MODALFRAME, DS_SETFONT,
    ES_AUTOHSCROLL, LISTVIEW_CLASS, Template, WS_BORDER, WS_CAPTION, WS_GROUP, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VSCROLL, enable, get_text, is_checked, set_check, set_text,
    show_modal, state_mut, store_state,
};
use crate::lvutil::{
    LVS_EX_CHECKBOXES, LVS_EX_FULLROWSELECT, LVS_NOCOLUMNHEADER, LVS_OWNERDATA, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, VK_SPACE_KEY, add_column, add_ext_style, answer_disp_cell,
    answer_disp_check, ask_state_image, click_point, column_total, hit_test, init_common_controls,
    key_of, redraw_all, redraw_rows, selected_row, send, set_item_count,
};
use crate::wide::to_wide;

pub struct WinTableFilterDialog;

const ID_SORT_ASC: i32 = 100;
const ID_SORT_DESC: i32 = 101;
const ID_RADIO_VALUES: i32 = 102;
const ID_SEARCH_LABEL: i32 = 103;
const ID_SEARCH: i32 = 104;
const ID_LIST: i32 = 105;
const ID_STATUS: i32 = 106;
const ID_RADIO_CONDITION: i32 = 107;
const ID_OP: i32 = 108;
const ID_OPERAND: i32 = 109;
const ID_CLEAR: i32 = 110;
const ID_LINE_TOP: i32 = 111;
const ID_LINE_BOTTOM: i32 = 112;
/// コントロール数(テンプレートヘッダーに指定)
const ITEM_COUNT: u16 = 15;

/// 結果受信用タイマー ID
const TIMER_POLL: usize = 1;

/// 入力欄テキスト変更通知
const EN_CHANGE: u32 = 0x0300;
/// 区切り線(スタティックコントロールの水平エッチ線)
const SS_ETCHEDHORZ: u32 = 0x0010;
/// テキスト中の `&` をアクセスキー解釈しない
const SS_NOPREFIX: u32 = 0x0080;
/// 長文時に末尾を「...」で省略する
const SS_ENDELLIPSIS: u32 = 0x4000;

/// ダイアログサイズ(ダイアログ単位)
const DLG_W: i16 = 260;
const DLG_H: i16 = 234;

/// コントロール配置(x, y, 幅, 高さ。ダイアログ単位)
type Place = (i16, i16, i16, i16);

const SORT_ASC: Place = (7, 7, 80, 14);
const SORT_DESC: Place = (92, 7, 80, 14);
const LINE_TOP: Place = (7, 26, 246, 1);
const RADIO_VALUES: Place = (7, 31, 246, 10);
const SEARCH_LABEL: Place = (20, 46, 36, 9);
const SEARCH: Place = (58, 44, 195, 12);
const LIST: Place = (20, 60, 233, 96);
const STATUS: Place = (20, 159, 233, 9);
const RADIO_CONDITION: Place = (7, 174, 246, 10);
/// 比べ方の一覧は、開いたときの一覧の高さを含めた高さ
const OP: Place = (20, 188, 110, 120);
const OPERAND: Place = (134, 189, 119, 12);
const LINE_BOTTOM: Place = (7, 208, 246, 1);
const CLEAR: Place = (7, 214, 100, 14);
const OK: Place = (150, 214, 50, 14);
const CANCEL: Place = (203, 214, 50, 14);

fn build_template(spec: &TableFilterSpec) -> Vec<u16> {
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_SETFONT;
    let mut t = Template::header(
        style,
        0,
        ITEM_COUNT,
        (DLG_W, DLG_H),
        &spec.title,
        DIALOG_FONT_POINTS,
    );
    t.item(
        WS_TABSTOP | WS_GROUP | BS_PUSHBUTTON,
        SORT_ASC,
        ID_SORT_ASC,
        CLASS_BUTTON,
        &spec.sort_asc_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        SORT_DESC,
        ID_SORT_DESC,
        CLASS_BUTTON,
        &spec.sort_desc_text,
    );
    t.item(SS_ETCHEDHORZ, LINE_TOP, ID_LINE_TOP, CLASS_STATIC, "");
    t.item(
        WS_TABSTOP | WS_GROUP | BS_AUTORADIOBUTTON,
        RADIO_VALUES,
        ID_RADIO_VALUES,
        CLASS_BUTTON,
        &spec.by_values_text,
    );
    // ラベルは、すぐ次の検索の欄のアクセスキーになる
    t.item(
        0,
        SEARCH_LABEL,
        ID_SEARCH_LABEL,
        CLASS_STATIC,
        &spec.search_label,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        SEARCH,
        ID_SEARCH,
        CLASS_EDIT,
        "",
    );
    t.item(
        WS_TABSTOP
            | WS_BORDER
            | LVS_REPORT
            | LVS_SINGLESEL
            | LVS_SHOWSELALWAYS
            | LVS_NOCOLUMNHEADER
            | LVS_OWNERDATA,
        LIST,
        ID_LIST,
        LISTVIEW_CLASS,
        "",
    );
    t.item(
        SS_NOPREFIX | SS_ENDELLIPSIS,
        STATUS,
        ID_STATUS,
        CLASS_STATIC,
        &spec.collecting_text,
    );
    t.item(
        WS_TABSTOP | BS_AUTORADIOBUTTON,
        RADIO_CONDITION,
        ID_RADIO_CONDITION,
        CLASS_BUTTON,
        &spec.by_condition_text,
    );
    t.item(
        WS_TABSTOP | WS_GROUP | WS_VSCROLL | CBS_DROPDOWNLIST,
        OP,
        ID_OP,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        OPERAND,
        ID_OPERAND,
        CLASS_EDIT,
        "",
    );
    t.item(SS_ETCHEDHORZ, LINE_BOTTOM, ID_LINE_BOTTOM, CLASS_STATIC, "");
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        CLEAR,
        ID_CLEAR,
        CLASS_BUTTON,
        &spec.clear_text,
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        OK,
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        CANCEL,
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャへ渡す状態
struct State<'a> {
    spec: &'a TableFilterSpec,
    handlers: &'a TableFilterHandlers<'a>,
    /// 値一覧のチェック状態管理
    list: TableFilterList,
    closed: Option<TableFilterClosed>,
}

fn item_of(hdlg: HWND, id: i32) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), id) }.unwrap_or_default()
}

/// 一覧の行数を `TableFilterList` に合わせて更新し再描画させる。仮想リストのため、表示行のテキストと
/// チェック画像のみ描画時に `LVN_GETDISPINFOW` で供給する(行データの再投入は不要)
fn rebuild(hdlg: HWND, state: &State) {
    let list = item_of(hdlg, ID_LIST);
    set_item_count(list, state.list.row_count());
    redraw_all(list);
}

/// 変わった行を描き直させる(`only` の行と先頭の行。`None` は全体)
fn sync_checks(hdlg: HWND, only: Option<usize>) {
    let list = item_of(hdlg, ID_LIST);
    match only {
        None => redraw_all(list),
        Some(row) => {
            redraw_rows(list, 0, 0);
            redraw_rows(list, row, row);
        }
    }
}

/// 行 `row` のチェックを切り替えて、見せ方と OK の押せるかを合わせる
fn toggle_row(hdlg: HWND, state: &mut State, row: usize) {
    if row >= state.list.row_count() {
        return;
    }
    state.list.toggle_row(row);
    sync_checks(hdlg, (row != 0).then_some(row));
    sync_ok(hdlg, state);
}

/// 「値を選ぶ」を選んでいるか
fn by_values(hdlg: HWND) -> bool {
    is_checked(hdlg, ID_RADIO_VALUES)
}

/// OK を押せるかを合わせる(値を選ぶ側は、値が届いて 1 つ以上チェックしているときだけ)
fn sync_ok(hdlg: HWND, state: &State) {
    enable(hdlg, IDOK.0, !by_values(hdlg) || state.list.can_ok());
}

/// 選んでいない方の欄を灰色にする
fn apply_mode(hdlg: HWND, state: &State) {
    let values = by_values(hdlg);
    for id in [ID_SEARCH_LABEL, ID_SEARCH, ID_LIST] {
        enable(hdlg, id, values);
    }
    for id in [ID_OP, ID_OPERAND] {
        enable(hdlg, id, !values);
    }
    sync_ok(hdlg, state);
}

/// ダイアログの左上の角を `anchor` に置く。画面の作業領域からはみ出すときは中へ寄せる
fn place_dialog(hdlg: HWND, anchor: (i32, i32)) {
    let mut rc = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: hdlg は処理中のダイアログ。rc・info は呼び出しの間だけ使う
    let work = unsafe {
        let _ = GetWindowRect(hdlg, &raw mut rc);
        let monitor = MonitorFromPoint(
            POINT {
                x: anchor.0,
                y: anchor.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        GetMonitorInfoW(monitor, &raw mut info)
            .as_bool()
            .then_some(info.rcWork)
    };
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    let (mut x, mut y) = anchor;
    if let Some(work) = work {
        x = x.min(work.right - w).max(work.left);
        y = y.min(work.bottom - h).max(work.top);
    }
    // SAFETY: hdlg は処理中のダイアログ
    let _ = unsafe { SetWindowPos(hdlg, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER) };
}

/// 最初の値を入れる
fn init(hdlg: HWND, state: &mut State) {
    let spec = state.spec;
    init_common_controls();
    let list = item_of(hdlg, ID_LIST);
    add_ext_style(list, LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT);
    ask_state_image(list);
    add_column(list, 0, "", 0);
    send(list, LVM_SETCOLUMNWIDTH, 0, column_total(list) as isize);
    for text in &spec.op_texts {
        let w = to_wide(text);
        // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、送っている間だけ使う
        unsafe {
            SendDlgItemMessageW(
                hdlg,
                ID_OP,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(w.as_ptr() as isize),
            );
        }
    }
    let op = spec.op.min(spec.op_texts.len().saturating_sub(1));
    // SAFETY: hdlg は処理中のダイアログ
    unsafe {
        SendDlgItemMessageW(hdlg, ID_OP, CB_SETCURSEL, WPARAM(op), LPARAM(0));
    }
    set_text(hdlg, ID_OPERAND, &spec.operand);
    let values = spec.mode == TableFilterMode::Values;
    set_check(hdlg, ID_RADIO_VALUES, values);
    set_check(hdlg, ID_RADIO_CONDITION, !values);
    enable(hdlg, ID_SORT_ASC, spec.sort_enabled);
    enable(hdlg, ID_SORT_DESC, spec.sort_enabled);
    enable(hdlg, ID_CLEAR, spec.clear_enabled);
    apply_mode(hdlg, state);
    place_dialog(hdlg, spec.anchor);
}

/// 値が届いたら、一覧に出す
fn poll(hdlg: HWND, state: &mut State) {
    if state.list.received() {
        return;
    }
    let Some(values) = (state.handlers.receive)() else {
        return;
    };
    // SAFETY: このウィンドウに設定したタイマー
    let _ = unsafe { KillTimer(Some(hdlg), TIMER_POLL) };
    state.list.receive(values);
    // 値到着前に検索欄へ入力された語があれば適用する
    state.list.set_search(&get_text(hdlg, ID_SEARCH));
    let note = if state.list.overflow() {
        state.spec.too_many_text.as_str()
    } else {
        ""
    };
    set_text(hdlg, ID_STATUS, note);
    rebuild(hdlg, state);
    sync_ok(hdlg, state);
}

/// 答えを決めて閉じる
fn close_with(hdlg: HWND, state: &mut State, answer: TableFilterClosed, code: isize) {
    state.closed = Some(answer);
    // SAFETY: hdlg は処理中のダイアログ
    let _ = unsafe { EndDialog(hdlg, code) };
}

/// OK: 選んでいる側の答えで閉じる
fn finish(hdlg: HWND, state: &mut State) {
    let answer = if by_values(hdlg) {
        match state.list.answer() {
            Some(a) => a,
            None => return,
        }
    } else {
        // SAFETY: hdlg は処理中のダイアログ
        let sel = unsafe { SendDlgItemMessageW(hdlg, ID_OP, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        TableFilterClosed::Condition {
            op: usize::try_from(sel).unwrap_or(0),
            operand: get_text(hdlg, ID_OPERAND),
        }
    };
    close_with(hdlg, state, answer, 1);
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
            init(hdlg, state);
            darkdlg::init_dialog(hdlg);
            SetTimer(Some(hdlg), TIMER_POLL, TABLE_FILTER_POLL_MS, None);
            // 選択側の入力欄へ初期フォーカスを置く(0 を返して自前設定を OS に通知する)
            let first = if by_values(hdlg) {
                ID_SEARCH
            } else {
                ID_OPERAND
            };
            let _ = SetFocus(Some(item_of(hdlg, first)));
            return 0;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        match msg {
            WM_TIMER if wparam.0 == TIMER_POLL => {
                poll(hdlg, state);
                return 1;
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                if hdr.idFrom != ID_LIST as usize {
                    return 0;
                }
                match hdr.code {
                    // 見えている行の文字とチェックの印を渡す
                    LVN_GETDISPINFOW => {
                        let spec = state.spec;
                        answer_disp_cell(lparam, |row, _| {
                            Some(
                                state
                                    .list
                                    .row_text(row, &spec.select_all_text, &spec.blank_text)
                                    .to_string(),
                            )
                        });
                        answer_disp_check(lparam, |row| state.list.row_checked(row));
                    }
                    // チェック欄の押下で、その行のチェックを切り替える
                    NM_CLICK => {
                        let list = item_of(hdlg, ID_LIST);
                        let pt = click_point(lparam);
                        if let Some((row, _, true)) = hit_test(list, pt.x, pt.y) {
                            toggle_row(hdlg, state, row);
                        }
                    }
                    // Space で、選んでいる行のチェックを切り替える
                    LVN_KEYDOWN if key_of(lparam) == VK_SPACE_KEY => {
                        if let Some(row) = selected_row(item_of(hdlg, ID_LIST)) {
                            toggle_row(hdlg, state, row);
                        }
                    }
                    _ => return 0,
                }
                return 1;
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                match id {
                    ID_SORT_ASC | ID_SORT_DESC if code == BN_CLICKED => {
                        let answer = TableFilterClosed::Sort {
                            descending: id == ID_SORT_DESC,
                        };
                        close_with(hdlg, state, answer, 2);
                        return 1;
                    }
                    ID_CLEAR if code == BN_CLICKED => {
                        close_with(hdlg, state, TableFilterClosed::ClearColumn, 3);
                        return 1;
                    }
                    ID_RADIO_VALUES | ID_RADIO_CONDITION if code == BN_CLICKED => {
                        apply_mode(hdlg, state);
                        return 1;
                    }
                    ID_SEARCH if code == EN_CHANGE => {
                        if state.list.received() {
                            state.list.set_search(&get_text(hdlg, ID_SEARCH));
                            rebuild(hdlg, state);
                            sync_ok(hdlg, state);
                        }
                        return 1;
                    }
                    _ => {}
                }
                if id == IDOK.0 {
                    finish(hdlg, state);
                    return 1;
                }
                if id == IDCANCEL.0 {
                    close_with(hdlg, state, TableFilterClosed::Cancel, 0);
                    return 1;
                }
            }
            _ => {}
        }
    }
    0
}

impl TableFilterDialog for WinTableFilterDialog {
    fn show_table_filter(
        &self,
        owner: NativeWindow,
        spec: &TableFilterSpec,
        handlers: &TableFilterHandlers<'_>,
    ) -> Result<TableFilterClosed> {
        let template = build_template(spec);
        let mut state = State {
            spec,
            handlers,
            list: TableFilterList::new(),
            closed: None,
        };
        show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw mut state as isize),
        )?;
        Ok(state.closed.unwrap_or(TableFilterClosed::Cancel))
    }
}
