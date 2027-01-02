//! 外部更新通知ダイアログ(本文と 5 ボタン)。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//! ダークモード対応。
//! 「閉じる」をキャンセルボタン(`IDCANCEL`)として、既定ボタンと Esc・タイトルバーの閉じるを兼ねる。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{NativeWindow, Result, UpdateChoice, UpdateDialog, UpdateDialogSpec};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    DM_SETDEFID, EndDialog, GetDlgItem, IDCANCEL, SendMessageW, WM_COMMAND, WM_INITDIALOG,
};

use crate::dlgtemplate::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, CLASS_BUTTON, CLASS_EDIT, CLASS_STATIC, DLG_MARGIN,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, Template, WS_BORDER, WS_TABSTOP, set_text,
    show_modal, store_state,
};

pub struct WinUpdateDialog;

const ID_PATH: i32 = 100;
const ID_BODY: i32 = 106;
const ID_NOTE: i32 = 107;
const ID_RELOAD: i32 = 101;
const ID_AUTO_RELOAD: i32 = 103;
const ID_NOTIFY_ONLY: i32 = 104;
const ID_OFF: i32 = 105;
/// 「閉じる」(取り消しのボタン)
const ID_CLOSE: i32 = IDCANCEL.0;

/// ダイアログサイズ(ダイアログ単位)。日英いずれのボタン文言も収まるよう左右列を広げている
const DLG_W: i16 = 273;
const DLG_H: i16 = 107;

/// コントロール 1 つの配置(ダイアログ単位)
#[derive(Clone, Copy)]
struct Place {
    id: i32,
    x: i16,
    y: i16,
    w: i16,
    h: i16,
}

const fn place(id: i32, x: i16, y: i16, w: i16, h: i16) -> Place {
    Place { id, x, y, w, h }
}

/// 上から: ファイル名の欄、本文の 2 行。ボタンは 2 段(1 段目 再読込・閉じる・以後未編集で再読込、2 段目 以後通知メッセージのみ・
/// 以後更新を監視しない)
const PATH_PLACE: Place = place(ID_PATH, DLG_MARGIN, DLG_MARGIN, 259, 25);
const BODY_PLACE: Place = place(ID_BODY, DLG_MARGIN, 36, 259, 10);
const NOTE_PLACE: Place = place(ID_NOTE, DLG_MARGIN, 48, 259, 10);
const BUTTON_PLACES: [Place; 5] = [
    place(ID_RELOAD, DLG_MARGIN, 63, 60, BUTTON_H),
    place(ID_CLOSE, 69, 63, 60, BUTTON_H),
    place(ID_AUTO_RELOAD, 134, 63, 132, BUTTON_H),
    place(ID_NOTIFY_ONLY, DLG_MARGIN, 81, 122, BUTTON_H),
    place(ID_OFF, 134, 81, 132, BUTTON_H),
];

fn build_template(title: &str) -> Vec<u16> {
    let mut t = Template::dialog(title, 8, (DLG_W, DLG_H)); // 項目の数は 8
    // 文字はダイアログを開くときに入れる。
    // ファイル名の欄は読み取り専用の複数行(タブでは止まらない)
    let p = PATH_PLACE;
    t.item(
        WS_BORDER | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        (p.x, p.y, p.w, p.h),
        p.id,
        CLASS_EDIT,
        "",
    );
    for p in [BODY_PLACE, NOTE_PLACE] {
        t.item(0, (p.x, p.y, p.w, p.h), p.id, CLASS_STATIC, "");
    }
    // 「閉じる」が既定のボタン
    for p in BUTTON_PLACES {
        let style = if p.id == ID_CLOSE {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        t.item(
            WS_TABSTOP | style,
            (p.x, p.y, p.w, p.h),
            p.id,
            CLASS_BUTTON,
            "",
        );
    }
    t.0
}

/// ボタンの ID の並び(`UpdateDialogSpec::buttons` と同じ順)
const BUTTON_IDS: [i32; 5] = [ID_RELOAD, ID_CLOSE, ID_AUTO_RELOAD, ID_NOTIFY_ONLY, ID_OFF];

/// 押したボタンの ID から、選んだもの(知らない ID は「閉じる」)
fn choice_of(id: i32) -> UpdateChoice {
    match id {
        ID_RELOAD => UpdateChoice::Reload,
        ID_AUTO_RELOAD => UpdateChoice::AutoReload,
        ID_NOTIFY_ONLY => UpdateChoice::NotifyOnly,
        ID_OFF => UpdateChoice::Off,
        _ => UpdateChoice::Close,
    }
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した仕様へのポインタを保存している。
    // ダイアログが閉じるまで、呼び出し側の仕様は有効
    unsafe {
        // ダークのときの背景と文字の色
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            let spec = &*(lparam.0 as *const UpdateDialogSpec);
            set_text(hdlg, ID_PATH, &spec.path);
            set_text(hdlg, ID_BODY, &spec.body);
            set_text(hdlg, ID_NOTE, &spec.note);
            for (id, text) in BUTTON_IDS.into_iter().zip(&spec.buttons) {
                set_text(hdlg, id, text);
            }
            crate::darkdlg::init_dialog(hdlg);
            // 既定のボタン「閉じる」にフォーカスを置く(自分で置いたときは FALSE を返す)
            SendMessageW(
                hdlg,
                DM_SETDEFID,
                Some(WPARAM(ID_CLOSE as usize)),
                Some(LPARAM(0)),
            );
            if let Ok(close) = GetDlgItem(Some(hdlg), ID_CLOSE) {
                let _ = SetFocus(Some(close));
            }
            return 0;
        }
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            if BUTTON_IDS.contains(&id) {
                let _ = EndDialog(hdlg, id as isize);
                return 1;
            }
        }
    }
    0
}

impl UpdateDialog for WinUpdateDialog {
    fn show_update(&self, owner: NativeWindow, spec: &UpdateDialogSpec) -> Result<UpdateChoice> {
        let template = build_template(&spec.title);
        // spec は、ダイアログが閉じるまで有効
        let r = show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(std::ptr::from_ref(spec) as isize),
        )?;
        Ok(choice_of(r as i32))
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/update_dialog/tests.rs"]
mod tests;
