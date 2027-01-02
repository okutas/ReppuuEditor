//! 「DIFF差分表示」のダイアログ: 比べる相手(外部ファイル・ほかの編集中のファイル)と、比べ方のオプションを選ぶ。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で作る(組み立ては `dlgtemplate.rs`)。
//! 「参照」ボタンは、このダイアログをオーナーにして現在の「開く」ダイアログ(単一選択)を表示する。
//! モーダルのループを回すので、winit のイベント処理の中からは呼ばないこと(app の `Notice` の流れで出す)。

use std::path::Path;

use reppuu_platform::{
    DialogSpec, DiffDialog, DiffDialogSpec, DiffDialogValues, FileDialog, FileFilter, NativeWindow,
    Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, EndDialog, IDCANCEL, IDOK, LBN_DBLCLK, WM_COMMAND, WM_INITDIALOG,
};

use crate::dialog::WinFileDialog;
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, BS_GROUPBOX, BS_PUSHBUTTON, BUTTON_H,
    BUTTON_W, CLASS_BUTTON, CLASS_EDIT, CLASS_LISTBOX, CLASS_STATIC, DLG_MARGIN, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, Template,
    WS_BORDER, WS_GROUP, WS_HSCROLL, WS_TABSTOP, WS_VSCROLL, enable, fill_list_box, get_text,
    is_checked, list_box_selection, set_check, set_text, show_modal, state_mut, store_state,
};

pub struct WinDiffDialog;

const ID_EDIT_LABEL: i32 = 100;
const ID_EDIT_PATH: i32 = 101;
const ID_GROUP_COMPARE: i32 = 102;
const ID_RADIO_FILE: i32 = 103;
const ID_FILE: i32 = 104;
const ID_BROWSE: i32 = 105;
const ID_RADIO_OPEN: i32 = 106;
const ID_LIST: i32 = 107;
/// チェック 5 つの番号の始まり(大文字小文字・空白無視・空白変更無視・空白行無視・タブ空白変換の順)
const ID_OPTION0: i32 = 110;
const ID_GROUP_SIDE: i32 = 120;
const ID_NEW: i32 = 121;
const ID_OLD: i32 = 122;
const ID_GROUP_JUMP: i32 = 123;
const ID_SHOW_MESSAGE: i32 = 124;
const ID_WRAP: i32 = 125;
const ID_NOTIFY: i32 = 126;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 263;
const DLG_H: i16 = 303;

fn build_template(spec: &DiffDialogSpec) -> Vec<u16> {
    // 項目の数は 22
    let mut t = Template::dialog(&spec.title, 22, (DLG_W, DLG_H));
    let group =
        |s: &mut Template, p, id, text: &str| s.item(BS_GROUPBOX, p, id, CLASS_BUTTON, text);
    t.item(
        0,
        (DLG_MARGIN, DLG_MARGIN, 61, 10),
        ID_EDIT_LABEL,
        CLASS_STATIC,
        &spec.edit_label,
    );
    // 編集中のファイルのパスは、読むだけの複数行の欄(タブでは止まらない)
    t.item(
        WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        (DLG_MARGIN, 18, 249, 23),
        ID_EDIT_PATH,
        CLASS_EDIT,
        "",
    );
    group(
        &mut t,
        (DLG_MARGIN, 47, 249, 138),
        ID_GROUP_COMPARE,
        &spec.compare_group,
    );
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTORADIOBUTTON,
        (13, 58, 78, 11),
        ID_RADIO_FILE,
        CLASS_BUTTON,
        &spec.file_radio,
    );
    // 2 つのラジオを続けて作る(矢印キーで行き来できるように)。入力欄から先は別の組
    t.item(
        BS_AUTORADIOBUTTON,
        (13, 89, 147, 11),
        ID_RADIO_OPEN,
        CLASS_BUTTON,
        &spec.open_radio,
    );
    t.item(
        WS_GROUP | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (13, 72, 191, 13),
        ID_FILE,
        CLASS_EDIT,
        "",
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (208, 72, 42, BUTTON_H),
        ID_BROWSE,
        CLASS_BUTTON,
        &spec.browse,
    );
    // 並べ替えない(ウィンドウ一覧の並びのまま)
    t.item(
        WS_TABSTOP | WS_VSCROLL | WS_HSCROLL | WS_BORDER | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT,
        (13, 102, 236, 77),
        ID_LIST,
        CLASS_LISTBOX,
        "",
    );
    for (i, (y, label)) in [191i16, 203, 216, 229, 242]
        .into_iter()
        .zip(&spec.option_labels)
        .enumerate()
    {
        // 最初のチェックから、ラジオの組が終わる
        let first = if i == 0 { WS_GROUP } else { 0 };
        t.item(
            first | WS_TABSTOP | BS_AUTOCHECKBOX,
            (DLG_MARGIN, y, 101, 10),
            ID_OPTION0 + i as i32,
            CLASS_BUTTON,
            label,
        );
    }
    group(&mut t, (110, 190, 146, 26), ID_GROUP_SIDE, &spec.side_group);
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTORADIOBUTTON,
        (119, 201, 59, 10),
        ID_NEW,
        CLASS_BUTTON,
        &spec.new_file,
    );
    t.item(
        BS_AUTORADIOBUTTON,
        (183, 201, 59, 10),
        ID_OLD,
        CLASS_BUTTON,
        &spec.old_file,
    );
    group(&mut t, (110, 221, 146, 41), ID_GROUP_JUMP, &spec.jump_group);
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTOCHECKBOX,
        (114, 232, 140, 10),
        ID_SHOW_MESSAGE,
        CLASS_BUTTON,
        &spec.show_message,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (114, 245, 130, 10),
        ID_WRAP,
        CLASS_BUTTON,
        &spec.wrap,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (110, 267, 139, 10),
        ID_NOTIFY,
        CLASS_BUTTON,
        &spec.notify_none,
    );
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (147, 282, BUTTON_W, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &spec.ok_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (202, 282, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログプロシージャに渡す状態
struct State<'a> {
    spec: &'a DiffDialogSpec,
    outcome: Option<DiffDialogValues>,
}

/// 非選択側ラジオに紐づくコントロール(入力欄・参照ボタン、または一覧)を無効化する。
/// 他ウィンドウが無い場合は、一覧のラジオと一覧を常に無効にする
fn apply_enable(hdlg: HWND, has_items: bool) {
    let use_file = is_checked(hdlg, ID_RADIO_FILE);
    enable(hdlg, ID_FILE, use_file);
    enable(hdlg, ID_BROWSE, use_file);
    enable(hdlg, ID_RADIO_OPEN, has_items);
    enable(hdlg, ID_LIST, has_items && !use_file);
}

/// 「参照」: 今の「開く」のダイアログ(1 つ選ぶ。種類はすべてのファイル)を出し、選んだパスを入力欄に入れる。
/// 最初のフォルダーは、入力欄のパスのフォルダー、無ければ指定されたフォルダー
fn browse(hdlg: HWND, spec: &DiffDialogSpec) {
    let current = get_text(hdlg, ID_FILE);
    let folder = Path::new(current.trim())
        .parent()
        .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| spec.browse_folder.clone());
    let dialog = DialogSpec {
        title: spec.browse_title.clone(),
        filters: vec![FileFilter {
            name: spec.browse_filter.clone(),
            pattern: "*.*".to_string(),
        }],
        folder,
        ..DialogSpec::default()
    };
    if let Ok(Some(path)) = WinFileDialog.open_file(NativeWindow(hdlg.0 as isize), &dialog) {
        set_text(hdlg, ID_FILE, &path.display().to_string());
    }
}

/// 入力の値を読む
fn read_values(hdlg: HWND, spec: &DiffDialogSpec) -> DiffDialogValues {
    let mut options = [false; 5];
    for (i, o) in options.iter_mut().enumerate() {
        *o = is_checked(hdlg, ID_OPTION0 + i as i32);
    }
    DiffDialogValues {
        use_file: is_checked(hdlg, ID_RADIO_FILE),
        file: get_text(hdlg, ID_FILE),
        selected: list_box_selection(hdlg, ID_LIST).unwrap_or(spec.values.selected),
        options,
        edit_is_old: is_checked(hdlg, ID_OLD),
        show_message: is_checked(hdlg, ID_SHOW_MESSAGE),
        wrap: is_checked(hdlg, ID_WRAP),
        notify_none: is_checked(hdlg, ID_NOTIFY),
    }
}

/// 最初の値を入れる
fn init(hdlg: HWND, spec: &DiffDialogSpec) {
    let v = &spec.values;
    set_text(hdlg, ID_EDIT_PATH, &spec.edit_path);
    set_text(hdlg, ID_FILE, &v.file);
    let has_items = !spec.items.is_empty();
    // ほかのウィンドウが無いときは、外部ファイルを選んだ形で開く
    let use_file = v.use_file || !has_items;
    set_check(hdlg, ID_RADIO_FILE, use_file);
    set_check(hdlg, ID_RADIO_OPEN, !use_file);
    fill_list_box(hdlg, ID_LIST, &spec.items, v.selected);
    for (i, on) in v.options.iter().enumerate() {
        set_check(hdlg, ID_OPTION0 + i as i32, *on);
    }
    set_check(hdlg, ID_NEW, !v.edit_is_old);
    set_check(hdlg, ID_OLD, v.edit_is_old);
    set_check(hdlg, ID_SHOW_MESSAGE, v.show_message);
    set_check(hdlg, ID_WRAP, v.wrap);
    set_check(hdlg, ID_NOTIFY, v.notify_none);
    apply_enable(hdlg, has_items);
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
            let has_items = !state.spec.items.is_empty();
            match id {
                ID_RADIO_FILE | ID_RADIO_OPEN if code == BN_CLICKED => {
                    apply_enable(hdlg, has_items);
                    return 1;
                }
                ID_BROWSE if code == BN_CLICKED => {
                    browse(hdlg, state.spec);
                    return 1;
                }
                // 行のダブルクリックは OK と同じ
                ID_LIST if code == LBN_DBLCLK => {
                    state.outcome = Some(read_values(hdlg, state.spec));
                    let _ = EndDialog(hdlg, 1);
                    return 1;
                }
                _ => {}
            }
            if id == IDOK.0 {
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

impl DiffDialog for WinDiffDialog {
    fn show_diff(
        &self,
        owner: NativeWindow,
        spec: &DiffDialogSpec,
    ) -> Result<Option<DiffDialogValues>> {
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
#[path = "../../../test/platform-win/unit/diff_dialog/tests.rs"]
mod tests;
