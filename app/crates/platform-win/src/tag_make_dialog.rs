//! 「タグファイルの作成」ダイアログ: フォルダー(入力欄・参照・上へ)、サブフォルダー再帰、ctags オプションを指定する。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//! 「作成」押下時、呼び出し側の検証がエラー文を返した場合は表示してダイアログを開いたままにする。
//! 「...」は本ダイアログを所有者としてフォルダー選択ダイアログを開く。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::path::{Path, PathBuf};

use reppuu_platform::{
    DialogSpec, FileDialog, NativeWindow, Result, TagMakeDialog, TagMakeDialogSpec, TagMakeValues,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, EN_CHANGE, EndDialog, IDCANCEL, IDOK, WM_COMMAND, WM_INITDIALOG,
};

use crate::dialog::WinFileDialog;
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, BUTTON_W, CLASS_BUTTON, CLASS_EDIT,
    CLASS_STATIC, DLG_MARGIN, ES_AUTOHSCROLL, Template, WS_BORDER, WS_TABSTOP, enable, get_text,
    is_checked, set_check, set_text, show_modal, state_mut, store_state,
};
use crate::list_dialog::ask;

pub struct WinTagMakeDialog;

const ID_FOLDER_LABEL: i32 = 100;
const ID_FOLDER: i32 = 101;
const ID_BROWSE: i32 = 102;
const ID_UP: i32 = 103;
const ID_SUBFOLDERS: i32 = 104;
const ID_OPTIONS_LABEL: i32 = 105;
const ID_OPTIONS: i32 = 106;
/// コントロール数(テンプレートヘッダーに指定)
const ITEM_COUNT: u16 = 9;

/// ダイアログサイズとコントロール配置(ダイアログ単位)
const DLG_W: i16 = 300;
const DLG_H: i16 = 106;
const LABEL_H: i16 = 9;
const EDIT_H: i16 = 12;
const FOLDER_LABEL_Y: i16 = 7;
const FOLDER_Y: i16 = 18;
const BROWSE_W: i16 = 20;
const UP_W: i16 = 56;
const SUBFOLDERS_Y: i16 = 38;
const CHECK_H: i16 = 10;
const OPTIONS_LABEL_Y: i16 = 54;
const OPTIONS_Y: i16 = 65;
const BUTTON_Y: i16 = 86;
const BUTTON_GAP: i16 = 6;
/// 部品どうしの横の間
const GAP: i16 = 4;

fn build_template(spec: &TagMakeDialogSpec) -> Vec<u16> {
    let mut t = Template::dialog(&spec.title, ITEM_COUNT, (DLG_W, DLG_H));
    let inner_w = DLG_W - DLG_MARGIN * 2;
    // ラベルは、すぐ次の入力欄のアクセスキーになる
    t.item(
        0,
        (DLG_MARGIN, FOLDER_LABEL_Y, inner_w, LABEL_H),
        ID_FOLDER_LABEL,
        CLASS_STATIC,
        &spec.folder_label,
    );
    let folder_w = inner_w - BROWSE_W - UP_W - GAP * 2;
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (DLG_MARGIN, FOLDER_Y, folder_w, EDIT_H),
        ID_FOLDER,
        CLASS_EDIT,
        "",
    );
    let browse_x = DLG_MARGIN + folder_w + GAP;
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (browse_x, FOLDER_Y - 1, BROWSE_W, BUTTON_H),
        ID_BROWSE,
        CLASS_BUTTON,
        &spec.browse_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (browse_x + BROWSE_W + GAP, FOLDER_Y - 1, UP_W, BUTTON_H),
        ID_UP,
        CLASS_BUTTON,
        &spec.up_text,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (DLG_MARGIN, SUBFOLDERS_Y, inner_w, CHECK_H),
        ID_SUBFOLDERS,
        CLASS_BUTTON,
        &spec.subfolders_label,
    );
    t.item(
        0,
        (DLG_MARGIN, OPTIONS_LABEL_Y, inner_w, LABEL_H),
        ID_OPTIONS_LABEL,
        CLASS_STATIC,
        &spec.options_label,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (DLG_MARGIN, OPTIONS_Y, inner_w, EDIT_H),
        ID_OPTIONS,
        CLASS_EDIT,
        "",
    );
    let cancel_x = DLG_W - DLG_MARGIN - BUTTON_W;
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (
            cancel_x - BUTTON_GAP - BUTTON_W,
            BUTTON_Y,
            BUTTON_W,
            BUTTON_H,
        ),
        IDOK.0,
        CLASS_BUTTON,
        &spec.create_text,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (cancel_x, BUTTON_Y, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &spec.cancel_text,
    );
    t.0
}

/// ダイアログの手続きに渡す状態
struct State<'a> {
    spec: &'a TagMakeDialogSpec,
    check: &'a dyn Fn(&TagMakeValues) -> Option<String>,
    outcome: Option<TagMakeValues>,
}

/// 欄の文字のフォルダーの 1 つ上のフォルダー(無ければ None。空の欄・ドライブの頭・上を持たない相対パスは無し)
fn parent_folder(text: &str) -> Option<PathBuf> {
    Path::new(text.trim())
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// 入力の値を読む
fn read_values(hdlg: HWND) -> TagMakeValues {
    TagMakeValues {
        folder: get_text(hdlg, ID_FOLDER),
        subfolders: is_checked(hdlg, ID_SUBFOLDERS),
        options: get_text(hdlg, ID_OPTIONS),
    }
}

/// 「上へ」を使えるかを、欄のフォルダーに合わせる
fn apply_enable(hdlg: HWND) {
    enable(
        hdlg,
        ID_UP,
        parent_folder(&get_text(hdlg, ID_FOLDER)).is_some(),
    );
}

/// 最初の値を入れる
fn init(hdlg: HWND, spec: &TagMakeDialogSpec) {
    let v = &spec.values;
    set_text(hdlg, ID_FOLDER, &v.folder);
    set_check(hdlg, ID_SUBFOLDERS, v.subfolders);
    set_text(hdlg, ID_OPTIONS, &v.options);
    apply_enable(hdlg);
}

/// 「...」: フォルダーを選ぶダイアログを出し、選んだフォルダーを欄に入れる。最初のフォルダーは、欄にあるフォルダー
fn browse(hdlg: HWND, spec: &TagMakeDialogSpec) {
    let current = get_text(hdlg, ID_FOLDER);
    let typed = Path::new(current.trim());
    let dialog = DialogSpec {
        title: spec.pick_folder_title.clone(),
        folder: (!current.trim().is_empty() && typed.is_dir()).then(|| typed.to_path_buf()),
        ..DialogSpec::default()
    };
    if let Ok(Some(path)) = WinFileDialog.pick_folder(NativeWindow(hdlg.0 as isize), &dialog) {
        set_text(hdlg, ID_FOLDER, &path.display().to_string());
        apply_enable(hdlg);
    }
}

/// 「上へ」: 欄のフォルダーを、1 つ上のフォルダーにする
fn go_up(hdlg: HWND) {
    if let Some(parent) = parent_folder(&get_text(hdlg, ID_FOLDER)) {
        set_text(hdlg, ID_FOLDER, &parent.display().to_string());
        apply_enable(hdlg);
    }
}

/// 「作成」: 値を読み取り、検証メッセージがあれば表示して閉じずに残し、問題なければ閉じる
fn accept(hdlg: HWND, state: &mut State) {
    let values = read_values(hdlg);
    if let Some(message) = (state.check)(&values) {
        // SAFETY: hdlg は処理中のダイアログ。文字列は呼び出しの間だけ有効
        unsafe { ask(hdlg, &message, &state.spec.title, false) };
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
            // 1 を返すと既定のフォーカス(先頭の TABSTOP コントロール)になる
            return 1;
        }
        let Some(state) = state_mut::<State>(hdlg) else {
            return 0;
        };
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match id {
                ID_FOLDER if code == EN_CHANGE => {
                    apply_enable(hdlg);
                    return 1;
                }
                ID_BROWSE if code == BN_CLICKED => {
                    browse(hdlg, state.spec);
                    return 1;
                }
                ID_UP if code == BN_CLICKED => {
                    go_up(hdlg);
                    return 1;
                }
                IDOK_ID => {
                    accept(hdlg, state);
                    return 1;
                }
                IDCANCEL_ID => {
                    let _ = EndDialog(hdlg, 0);
                    return 1;
                }
                _ => {}
            }
        }
    }
    0
}

/// `IDOK`・`IDCANCEL` の番号(`match` の腕に使うため)
const IDOK_ID: i32 = IDOK.0;
const IDCANCEL_ID: i32 = IDCANCEL.0;

impl TagMakeDialog for WinTagMakeDialog {
    fn show_tag_make(
        &self,
        owner: NativeWindow,
        spec: &TagMakeDialogSpec,
        check: &dyn Fn(&TagMakeValues) -> Option<String>,
    ) -> Result<Option<TagMakeValues>> {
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
