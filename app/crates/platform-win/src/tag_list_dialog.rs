//! 「タグジャンプの一覧」ダイアログ: キーワード欄(履歴付き)・チェックボックス 2 つ・6 列一覧・状態行・基準フォルダー。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//! リサイズ可能(コントロールを再配置する)。一覧は仮想リストで、表示行は呼び出し側の結果から供給する。
//! 入力・チェック変更時はデバウンス後に呼び出し側へ再検索を依頼し、タイマーで結果を受け取り一覧へ追加する。
//! Enter または行ダブルクリックでジャンプする。未選択時は「ジャンプ」ボタンを無効化する。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{
    NativeWindow, Result, TAG_LIST_COLUMNS, TAG_LIST_POLL_MS, TAG_LIST_RESTART_WAIT_MS,
    TagListClosed, TagListDialog, TagListDialogSpec, TagListHandlers, TagListQuery, TagListUpdate,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::{
    LVM_SETCOLUMNWIDTH, LVM_SETITEMCOUNT, LVN_GETDISPINFOW, LVN_ITEMCHANGED, NM_DBLCLK, NMHDR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CB_ADDSTRING, EndDialog, GetClientRect, GetDlgItem, GetWindowRect, IDCANCEL, IDOK,
    KillTimer, MINMAXINFO, MapDialogRect, MoveWindow, SendDlgItemMessageW, SetTimer, WM_COMMAND,
    WM_GETMINMAXINFO, WM_INITDIALOG, WM_NOTIFY, WM_SIZE, WM_TIMER,
};

use crate::darkdlg;
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W, CBN_EDITCHANGE,
    CBN_SELCHANGE, CBS_AUTOHSCROLL, CBS_DROPDOWN, CLASS_BUTTON, CLASS_COMBOBOX, CLASS_STATIC,
    DIALOG_FONT_POINTS, DLG_MARGIN, DS_CENTER, DS_SETFONT, LISTVIEW_CLASS, Template, WS_BORDER,
    WS_CAPTION, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VSCROLL, enable, get_text,
    is_checked, set_check, set_text, show_modal, state_mut, store_state,
};
use crate::lvutil::{
    LVS_EX_FULLROWSELECT, LVS_OWNERDATA, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, add_column,
    add_ext_style, answer_disp_cell, column_total, column_width, init_common_controls, redraw_all,
    select_row, selected_row, send, set_item_count,
};
use crate::wide::to_wide;

pub struct WinTagListDialog;

const ID_KEYWORD_LABEL: i32 = 100;
const ID_KEYWORD: i32 = 101;
const ID_CASE: i32 = 102;
const ID_ANYWHERE: i32 = 103;
const ID_LIST: i32 = 104;
const ID_STATUS: i32 = 105;
const ID_BASE_FOLDER: i32 = 106;
/// コントロール数(テンプレートヘッダーに指定)
const ITEM_COUNT: u16 = 9;

/// 入力変更後の再検索待ちタイマーと結果受信用タイマーの ID
const TIMER_RESTART: usize = 1;
const TIMER_POLL: usize = 2;

/// ダイアログの最初の大きさ(ダイアログ単位。6 列が読める幅)
const DLG_W: i32 = 420;
const DLG_H: i32 = 236;
/// 縮めるときの下限(最初の大きさに対する割合の分子・分母)
const MIN_RATIO: (i32, i32) = (2, 3);

/// 部品の位置の元になる寸法(ダイアログ単位)
const LABEL_W: i32 = 52;
const LABEL_H: i32 = 9;
const ROW1_Y: i32 = 7;
/// コンボボックスの高さ(閉じたときの欄と、開いたときの一覧を合わせた高さ)
const COMBO_H: i32 = 100;
const ROW2_Y: i32 = 24;
const CHECK_H: i32 = 10;
const CASE_W: i32 = 130;
const ANYWHERE_W: i32 = 150;
const LIST_Y: i32 = 38;
/// 一覧下の状態行・基準フォルダー・ボタン行の寸法(下端基準)
const STATUS_FROM_BOTTOM: i32 = 46;
const BASE_FROM_BOTTOM: i32 = 35;
const BUTTON_FROM_BOTTOM: i32 = 21;
const LIST_BOTTOM_FROM_BOTTOM: i32 = 50;
const BUTTON_GAP: i32 = 6;

// スタティックコントロールのスタイル(windows crate の型でラップされているため数値で指定)
/// テキスト中の `&` をアクセスキー解釈しない
const SS_NOPREFIX: u32 = 0x0080;
/// 長文時に末尾を「...」で省略する
const SS_ENDELLIPSIS: u32 = 0x4000;
/// 長いパス時に中間を「...」で省略する
const SS_PATHELLIPSIS: u32 = 0x8000;
/// `LVM_SETITEMCOUNT` フラグ: スクロール位置維持・全体再描画抑制
const LVSICF_NOINVALIDATEALL: isize = 0x0001;
const LVSICF_NOSCROLL: isize = 0x0002;

/// 一覧の列の幅の割合(%。最後の列は、残りをすべて使う)
const COLUMN_PERCENT: [u8; TAG_LIST_COLUMNS] = [24, 7, 7, 12, 30, 20];

/// 部品の位置(x, y, 幅, 高さ。同じ単位)
type Place = (i32, i32, i32, i32);

/// 部品の並べ方。`w`・`h` は内側の大きさ、`sx`・`sy` は、ダイアログ単位の長さを、横・縦の長さに直す関数
struct Layout {
    label: Place,
    combo: Place,
    case: Place,
    anywhere: Place,
    list: Place,
    status: Place,
    base_folder: Place,
    jump: Place,
    cancel: Place,
}

fn layout(w: i32, h: i32, sx: &dyn Fn(i32) -> i32, sy: &dyn Fn(i32) -> i32) -> Layout {
    let margin = sx(DLG_MARGIN.into());
    let inner_w = w - margin * 2;
    let label_w = sx(LABEL_W);
    let button_w = sx(BUTTON_W.into());
    let button_h = sy(BUTTON_H.into());
    let cancel_x = w - margin - button_w;
    Layout {
        label: (margin, sy(ROW1_Y + 2), label_w, sy(LABEL_H)),
        combo: (margin + label_w, sy(ROW1_Y), inner_w - label_w, sy(COMBO_H)),
        case: (margin, sy(ROW2_Y), sx(CASE_W), sy(CHECK_H)),
        anywhere: (
            margin + sx(CASE_W) + sx(8),
            sy(ROW2_Y),
            sx(ANYWHERE_W),
            sy(CHECK_H),
        ),
        list: (
            margin,
            sy(LIST_Y),
            inner_w,
            (h - sy(LIST_Y) - sy(LIST_BOTTOM_FROM_BOTTOM)).max(1),
        ),
        status: (margin, h - sy(STATUS_FROM_BOTTOM), inner_w, sy(LABEL_H)),
        base_folder: (margin, h - sy(BASE_FROM_BOTTOM), inner_w, sy(LABEL_H)),
        jump: (
            cancel_x - sx(BUTTON_GAP) - button_w,
            h - sy(BUTTON_FROM_BOTTOM),
            button_w,
            button_h,
        ),
        cancel: (cancel_x, h - sy(BUTTON_FROM_BOTTOM), button_w, button_h),
    }
}

/// ダイアログ単位をそのまま使う並べ方(テンプレートの最初の位置)
fn template_layout() -> Layout {
    layout(DLG_W, DLG_H, &|v| v, &|v| v)
}

/// テンプレートの部品の位置(`i16` の単位)
fn place16(p: Place) -> (i16, i16, i16, i16) {
    (p.0 as i16, p.1 as i16, p.2 as i16, p.3 as i16)
}

fn build_template(spec: &TagListDialogSpec) -> Vec<u16> {
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | DS_SETFONT | DS_CENTER;
    let mut t = Template::header(
        style,
        0,
        ITEM_COUNT,
        (DLG_W as i16, DLG_H as i16),
        &spec.title,
        DIALOG_FONT_POINTS,
    );
    let l = template_layout();
    // ラベルは、すぐ次のコンボボックスのアクセスキーになる
    t.item(
        0,
        place16(l.label),
        ID_KEYWORD_LABEL,
        CLASS_STATIC,
        &spec.keyword_label,
    );
    t.item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWN | CBS_AUTOHSCROLL,
        place16(l.combo),
        ID_KEYWORD,
        CLASS_COMBOBOX,
        "",
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        place16(l.case),
        ID_CASE,
        CLASS_BUTTON,
        &spec.case_label,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        place16(l.anywhere),
        ID_ANYWHERE,
        CLASS_BUTTON,
        &spec.anywhere_label,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_OWNERDATA,
        place16(l.list),
        ID_LIST,
        LISTVIEW_CLASS,
        "",
    );
    t.item(
        SS_NOPREFIX | SS_ENDELLIPSIS,
        place16(l.status),
        ID_STATUS,
        CLASS_STATIC,
        &spec.status,
    );
    t.item(
        SS_NOPREFIX | SS_PATHELLIPSIS,
        place16(l.base_folder),
        ID_BASE_FOLDER,
        CLASS_STATIC,
        &spec.base_folder_text,
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        place16(l.jump),
        IDOK.0,
        CLASS_BUTTON,
        &spec.jump_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        place16(l.cancel),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャへ渡す状態
struct State<'a> {
    spec: &'a TagListDialogSpec,
    handlers: &'a TagListHandlers<'a>,
    /// 一覧の行(仮想リストの行インデックスと同順)
    rows: Vec<[String; TAG_LIST_COLUMNS]>,
    /// 検索完了済みフラグ(次の再検索まで結果を受け取らない)
    finished: bool,
    /// リサイズ下限(ウィンドウ外枠サイズ。ピクセル)
    min_size: (i32, i32),
    closed: Option<TagListClosed>,
}

fn item_of(hdlg: HWND, id: i32) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), id) }.unwrap_or_default()
}

/// ダイアログ単位をピクセルへ換算する倍率(横・縦)。`MapDialogRect` はダイアログフォント・DPI に合わせて変換する
fn unit_scale(hdlg: HWND) -> (i32, i32) {
    const SAMPLE: i32 = 100;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: SAMPLE,
        bottom: SAMPLE,
    };
    // SAFETY: hdlg は処理中のダイアログ。rc は呼び出しの間だけ使う
    let _ = unsafe { MapDialogRect(hdlg, &raw mut rc) };
    (rc.right.max(1), rc.bottom.max(1))
}

/// ダイアログの内側サイズに合わせてコントロールを再配置する
fn arrange(hdlg: HWND) {
    let (ux, uy) = unit_scale(hdlg);
    let mut rc = RECT::default();
    // SAFETY: hdlg は処理中のダイアログ。rc は呼び出しの間だけ使う
    let _ = unsafe { GetClientRect(hdlg, &raw mut rc) };
    let l = layout(
        rc.right - rc.left,
        rc.bottom - rc.top,
        &|v| v * ux / 100,
        &|v| v * uy / 100,
    );
    for (id, p) in [
        (ID_KEYWORD_LABEL, l.label),
        (ID_KEYWORD, l.combo),
        (ID_CASE, l.case),
        (ID_ANYWHERE, l.anywhere),
        (ID_LIST, l.list),
        (ID_STATUS, l.status),
        (ID_BASE_FOLDER, l.base_folder),
        (IDOK.0, l.jump),
        (IDCANCEL.0, l.cancel),
    ] {
        // SAFETY: コントロールは処理中ダイアログの子ウィンドウ(テンプレートで作成済み)
        let _ = unsafe { MoveWindow(item_of(hdlg, id), p.0, p.1, p.2, p.3, true) };
    }
    apply_column_widths(item_of(hdlg, ID_LIST));
}

/// 一覧の列の幅を、一覧の幅の割合で決める(最後の列は残り)
fn apply_column_widths(list: HWND) {
    let total = column_total(list);
    let mut used = 0;
    for (i, pct) in COLUMN_PERCENT.iter().enumerate() {
        let width = if i + 1 == TAG_LIST_COLUMNS {
            (total - used).max(1)
        } else {
            column_width(total, *pct)
        };
        used += width;
        send(list, LVM_SETCOLUMNWIDTH, i, width as isize);
    }
}

/// 入力の値(欄の文字と 2 つのチェック)を読む
fn read_query(hdlg: HWND) -> TagListQuery {
    TagListQuery {
        keyword: get_text(hdlg, ID_KEYWORD),
        case_sensitive: is_checked(hdlg, ID_CASE),
        anywhere: is_checked(hdlg, ID_ANYWHERE),
    }
}

/// 一覧の行の数を、`state.rows` に合わせる(足すだけのときは、一覧の位置を動かさない)
fn sync_count(hdlg: HWND, state: &State, grow_only: bool) {
    let list = item_of(hdlg, ID_LIST);
    if grow_only {
        send(
            list,
            LVM_SETITEMCOUNT,
            state.rows.len(),
            LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL,
        );
    } else {
        set_item_count(list, state.rows.len());
        redraw_all(list);
    }
}

/// 「ジャンプ」を、行を選んでいるときだけ使えるようにする
fn sync_jump(hdlg: HWND) {
    enable(hdlg, IDOK.0, selected_row(item_of(hdlg, ID_LIST)).is_some());
}

/// 一覧の行を捨てる(選んでいる行も外れる)
fn clear_rows(hdlg: HWND, state: &mut State) {
    state.rows.clear();
    sync_count(hdlg, state, false);
    sync_jump(hdlg);
}

/// 呼び出し側から受け取った結果を一覧と状態行へ反映する。
/// 行を追加し、未選択状態であれば先頭行を選択する
fn apply_update(hdlg: HWND, state: &mut State, update: TagListUpdate) {
    if update.clear {
        clear_rows(hdlg, state);
    }
    if !update.rows.is_empty() {
        state.rows.extend(update.rows);
        sync_count(hdlg, state, !update.clear);
        let list = item_of(hdlg, ID_LIST);
        if selected_row(list).is_none() {
            select_row(list, Some(0));
        }
        sync_jump(hdlg);
    }
    set_text(hdlg, ID_STATUS, &update.status);
    state.finished = update.finished;
}

/// 再検索を依頼する。古い行を誤選択しないよう現在の一覧をクリアする
fn restart(hdlg: HWND, state: &mut State) {
    // SAFETY: このウィンドウに設定したタイマー
    let _ = unsafe { KillTimer(Some(hdlg), TIMER_RESTART) };
    clear_rows(hdlg, state);
    state.finished = false;
    (state.handlers.restart)(&read_query(hdlg));
}

/// 入力・チェック変更時: 再検索待ちタイマーをセットし直す(連続変更中は再検索しない)
fn schedule_restart(hdlg: HWND) {
    // SAFETY: このウィンドウにタイマーを設定する
    unsafe { SetTimer(Some(hdlg), TIMER_RESTART, TAG_LIST_RESTART_WAIT_MS, None) };
}

/// 一覧で選んでいる行でジャンプして閉じる
fn finish(hdlg: HWND, state: &mut State) {
    let Some(row) = selected_row(item_of(hdlg, ID_LIST)).filter(|r| *r < state.rows.len()) else {
        return;
    };
    state.closed = Some(TagListClosed {
        row: Some(row),
        query: read_query(hdlg),
    });
    // SAFETY: hdlg は処理中のダイアログ
    let _ = unsafe { EndDialog(hdlg, 1) };
}

/// 取り消して閉じる
fn cancel(hdlg: HWND, state: &mut State) {
    state.closed = Some(TagListClosed {
        row: None,
        query: read_query(hdlg),
    });
    // SAFETY: hdlg は処理中のダイアログ
    let _ = unsafe { EndDialog(hdlg, 0) };
}

/// 最初の値を入れる
fn init(hdlg: HWND, state: &mut State) {
    let spec = state.spec;
    init_common_controls();
    let list = item_of(hdlg, ID_LIST);
    add_ext_style(list, LVS_EX_FULLROWSELECT);
    for (i, title) in spec.columns.iter().enumerate() {
        add_column(list, i, title, 0);
    }
    for item in &spec.history {
        let w = to_wide(item);
        // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、送っている間だけ使う
        unsafe {
            SendDlgItemMessageW(
                hdlg,
                ID_KEYWORD,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(w.as_ptr() as isize),
            );
        }
    }
    set_text(hdlg, ID_KEYWORD, &spec.query.keyword);
    set_check(hdlg, ID_CASE, spec.query.case_sensitive);
    set_check(hdlg, ID_ANYWHERE, spec.query.anywhere);
    set_text(hdlg, ID_STATUS, &spec.status);
    state.rows = if spec.search_on_open {
        Vec::new()
    } else {
        spec.rows.clone()
    };
    state.finished = !spec.search_on_open;
    arrange(hdlg);
    sync_count(hdlg, state, false);
    if !state.rows.is_empty() {
        select_row(list, Some(0));
    }
    sync_jump(hdlg);
    // 縮められる下限は、最初の大きさに対する割合
    let mut rc = RECT::default();
    // SAFETY: hdlg は処理中のダイアログ。rc は呼び出しの間だけ使う
    let _ = unsafe { GetWindowRect(hdlg, &raw mut rc) };
    state.min_size = (
        (rc.right - rc.left) * MIN_RATIO.0 / MIN_RATIO.1,
        (rc.bottom - rc.top) * MIN_RATIO.0 / MIN_RATIO.1,
    );
}

/// 結果受信用タイマー処理: 検索中のみ呼び出し側へ新着結果を問い合わせる
fn poll(hdlg: HWND, state: &mut State) {
    if state.finished {
        return;
    }
    if let Some(update) = (state.handlers.receive)() {
        apply_update(hdlg, state, update);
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
            init(hdlg, state);
            darkdlg::init_dialog(hdlg);
            SetTimer(Some(hdlg), TIMER_POLL, TAG_LIST_POLL_MS, None);
            if state.spec.search_on_open {
                restart(hdlg, state);
            }
            // 1 を返すと、既定のフォーカス(最初の TABSTOP のキーワードの欄)になる
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        match msg {
            WM_SIZE => {
                arrange(hdlg);
                return 0;
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize.x = state.min_size.0;
                info.ptMinTrackSize.y = state.min_size.1;
                return 0;
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_RESTART => restart(hdlg, state),
                    TIMER_POLL => poll(hdlg, state),
                    _ => return 0,
                }
                return 1;
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                if hdr.idFrom != ID_LIST as usize {
                    return 0;
                }
                match hdr.code {
                    LVN_GETDISPINFOW => {
                        answer_disp_cell(lparam, |row, sub| {
                            state.rows.get(row).and_then(|r| r.get(sub)).cloned()
                        });
                    }
                    NM_DBLCLK => finish(hdlg, state),
                    LVN_ITEMCHANGED => sync_jump(hdlg),
                    _ => return 0,
                }
                return 1;
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                match id {
                    ID_KEYWORD if code == CBN_EDITCHANGE || code == CBN_SELCHANGE => {
                        // 一覧で選んだ語が編集欄へ反映されるのはこの通知の後のため、タイマー後に読む
                        schedule_restart(hdlg);
                        return 1;
                    }
                    ID_CASE | ID_ANYWHERE if code == BN_CLICKED => {
                        schedule_restart(hdlg);
                        return 1;
                    }
                    _ => {}
                }
                if id == IDOK.0 {
                    finish(hdlg, state);
                    return 1;
                }
                if id == IDCANCEL.0 {
                    cancel(hdlg, state);
                    return 1;
                }
            }
            _ => {}
        }
    }
    0
}

impl TagListDialog for WinTagListDialog {
    fn show_tag_list(
        &self,
        owner: NativeWindow,
        spec: &TagListDialogSpec,
        handlers: &TagListHandlers<'_>,
    ) -> Result<TagListClosed> {
        let template = build_template(spec);
        let mut state = State {
            spec,
            handlers,
            rows: Vec::new(),
            finished: true,
            min_size: (0, 0),
            closed: None,
        };
        show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw mut state as isize),
        )?;
        // 閉じる道は、ジャンプ・取り消しのどちらも `closed` を決めてから閉じる
        Ok(state.closed.unwrap_or_else(|| TagListClosed {
            row: None,
            query: spec.query.clone(),
        }))
    }
}
