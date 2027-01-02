//! 読み取り専用の複数行欄と 2 ボタン(コピー・閉じる)を持つダイアログ(ファイルのプロパティ)。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//! ダークモード対応。
//! 本文欄は縦スクロールバーを持ち、行は欄幅で折り返す。「閉じる」をキャンセルボタン(`IDCANCEL`)として、
//! 既定ボタンと Esc・タイトルバーの閉じるを兼ねる。クリップボードには触れず、「コピー」押下を返すのみ。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{NativeWindow, Result, TextDialog, TextDialogResult, TextDialogSpec};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    DM_SETDEFID, EndDialog, GetDlgItem, IDCANCEL, SendMessageW, WM_COMMAND, WM_INITDIALOG,
};

use crate::dlgtemplate::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H, CLASS_BUTTON, CLASS_EDIT, DLG_MARGIN,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, Template, WS_BORDER, WS_TABSTOP, WS_VSCROLL,
    set_text, show_modal, store_state,
};

pub struct WinTextDialog;

const ID_BODY: i32 = 100;
const ID_COPY: i32 = 101;
/// 「閉じる」(取り消しのボタン)
const ID_CLOSE: i32 = IDCANCEL.0;

/// ダイアログサイズ(ダイアログ単位)
const DLG_W: i16 = 300;
const DLG_H: i16 = 190;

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

/// 上に欄、下の右寄せに「コピー」「閉じる」
const BODY_PLACE: Place = place(ID_BODY, DLG_MARGIN, DLG_MARGIN, 286, 156);
const COPY_PLACE: Place = place(ID_COPY, 175, 169, 56, BUTTON_H);
const CLOSE_PLACE: Place = place(ID_CLOSE, 237, 169, 56, BUTTON_H);
/// コントロール数(テンプレート項目数)
const ITEM_COUNT: u16 = 3;

fn build_template(title: &str) -> Vec<u16> {
    let mut t = Template::dialog(title, ITEM_COUNT, (DLG_W, DLG_H));
    // 文字はダイアログを開くときに入れる。
    // 欄は読み取り専用の複数行(縦のスクロールバーを持つ。横には伸ばさず折り返す。タブでは止まらない)
    let p = BODY_PLACE;
    t.item(
        WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        (p.x, p.y, p.w, p.h),
        p.id,
        CLASS_EDIT,
        "",
    );
    let p = COPY_PLACE;
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (p.x, p.y, p.w, p.h),
        p.id,
        CLASS_BUTTON,
        "",
    );
    // 「閉じる」が既定のボタン
    let p = CLOSE_PLACE;
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (p.x, p.y, p.w, p.h),
        p.id,
        CLASS_BUTTON,
        "",
    );
    t.0
}

/// 押したボタンの ID から、結果(知らない ID は「閉じる」)
fn result_of(id: i32) -> TextDialogResult {
    if id == ID_COPY {
        TextDialogResult::Copy
    } else {
        TextDialogResult::Close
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
            let spec = &*(lparam.0 as *const TextDialogSpec);
            set_text(hdlg, ID_BODY, &spec.body);
            set_text(hdlg, ID_COPY, &spec.copy_text);
            set_text(hdlg, ID_CLOSE, &spec.close_text);
            crate::darkdlg::init_dialog(hdlg);
            // 既定のボタン「閉じる」にフォーカスを置く(欄に置くと、全体が選ばれて開く。自分で置いたときは FALSE を返す)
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
            if id == ID_COPY || id == ID_CLOSE {
                let _ = EndDialog(hdlg, id as isize);
                return 1;
            }
        }
    }
    0
}

impl TextDialog for WinTextDialog {
    fn show_text(&self, owner: NativeWindow, spec: &TextDialogSpec) -> Result<TextDialogResult> {
        let template = build_template(&spec.title);
        // spec は、ダイアログが閉じるまで有効
        let r = show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(std::ptr::from_ref(spec) as isize),
        )?;
        Ok(result_of(r as i32))
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/text_dialog/tests.rs"]
mod tests;
