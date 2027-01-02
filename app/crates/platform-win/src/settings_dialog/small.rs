//! 設定ダイアログから開く小型ダイアログ: 1 行入力(`TextInputDialog`)と文字色/背景色統一(`ColorUnifyDialog`)。
//! いずれもメモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ。ダークモードは `darkdlg` が担当。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use reppuu_platform::{
    ColorUnifyDialog, ColorUnifyOutcome, ColorUnifySpec, TextInputDialog, TextInputSpec,
};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, LVN_ITEMCHANGED, NM_CUSTOMDRAW, NMLVCUSTOMDRAW,
};
use windows::Win32::UI::WindowsAndMessaging::WM_DRAWITEM;

use super::*;
use crate::dlgtemplate::{LISTVIEW_CLASS, show_modal, store_state};
use crate::lvutil;

const ID_PROMPT: i32 = 101;
const ID_EDIT: i32 = 102;
const ID_SWATCH: i32 = 201;
const ID_UNIFY_LABEL: i32 = 202;
const ID_UNIFY_PROMPT: i32 = 203;
const ID_UNIFY_LIST: i32 = 204;
const ID_CHECK_ALL: i32 = 205;
const ID_UNCHECK_ALL: i32 = 206;
const ID_CURRENT: i32 = 207;
use lvutil::BS_OWNERDRAW;
const BN_CLICKED: usize = 0;

pub struct WinTextInputDialog;
pub struct WinColorUnifyDialog;

// ---- 1 行入力 ----

const INPUT_W: i16 = 230;
const INPUT_H: i16 = 70;

struct InputState<'a> {
    spec: &'a TextInputSpec,
    validate: &'a dyn Fn(&str) -> Option<String>,
    result: Option<String>,
}

unsafe extern "system" fn input_proc(
    hdlg: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `InputState` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            // 状態を借用したまま送信しない: 送信処理に必要な `spec` のみ取り出す
            let spec = (*(lparam.0 as *const InputState)).spec;
            SendDlgItemMessageW(hdlg, ID_EDIT, EM_LIMITTEXT, WPARAM(spec.max_len), LPARAM(0));
            set_text(hdlg, ID_EDIT, &spec.initial);
            crate::darkdlg::init_dialog(hdlg);
            if let Ok(h) = GetDlgItem(Some(hdlg), ID_EDIT) {
                let _ = SetFocus(Some(h));
                SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            // フォーカスは自分で置いた
            return 0;
        }
        let ptr = GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut InputState;
        if ptr.is_null() || msg != WM_COMMAND {
            return 0;
        }
        // 状態を借用したまま検証・メッセージボックス表示・フォーカス移動(メッセージ送信)を行わない。
        // 必要な参照のみコピーして取り出し、結果への書き込みは直接 1 か所だけ行う
        let (spec, validate) = ((*ptr).spec, (*ptr).validate);
        let id = (wparam.0 & 0xFFFF) as i32;
        if id == IDOK.0 {
            let text = get_text(hdlg, ID_EDIT);
            if let Some(message) = validate(&text) {
                message_box(
                    hdlg,
                    &message,
                    &spec.title,
                    MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONWARNING.0),
                );
                if let Ok(h) = GetDlgItem(Some(hdlg), ID_EDIT) {
                    let _ = SetFocus(Some(h));
                    SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                return 1;
            }
            (*ptr).result = Some(text);
            let _ = EndDialog(hdlg, 1);
            return 1;
        }
        if id == IDCANCEL.0 {
            let _ = EndDialog(hdlg, 0);
            return 1;
        }
    }
    0
}

/// 1 行入力ダイアログを表示する(`owner` が親)。OK なら入力文字列、キャンセルなら None
pub(crate) fn ask(
    owner: HWND,
    spec: &TextInputSpec,
    validate: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<String>> {
    let button_y = INPUT_H - MARGIN - BUTTON_H;
    let items = [
        item(
            SS_LEFT,
            (MARGIN, MARGIN, INPUT_W - 2 * MARGIN, 2 * LABEL_H),
            ID_PROMPT,
            Class::Atom(CLASS_STATIC),
            &spec.prompt,
        ),
        item(
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
            (
                MARGIN,
                MARGIN + 2 * LABEL_H + 4,
                INPUT_W - 2 * MARGIN,
                BUTTON_H,
            ),
            ID_EDIT,
            Class::Atom(CLASS_EDIT),
            "",
        ),
        item(
            WS_TABSTOP | WS_GROUP | BS_DEFPUSHBUTTON,
            (
                INPUT_W - MARGIN - 2 * BUTTON_W - BUTTON_GAP,
                button_y,
                BUTTON_W,
                BUTTON_H,
            ),
            IDOK.0,
            Class::Atom(CLASS_BUTTON),
            &spec.ok_text,
        ),
        item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (INPUT_W - MARGIN - BUTTON_W, button_y, BUTTON_W, BUTTON_H),
            IDCANCEL.0,
            Class::Atom(CLASS_BUTTON),
            &spec.cancel_text,
        ),
    ];
    let template = build_template(&spec.title, &items, (INPUT_W, INPUT_H), (OUTER_STYLE, 0));
    let mut state = InputState {
        spec,
        validate,
        result: None,
    };
    show_modal(
        NativeWindow(owner.0 as isize),
        &template,
        Some(input_proc),
        LPARAM(&raw mut state as isize),
    )?;
    Ok(state.result)
}

/// 1 行入力ダイアログで文字列を取得する(キャンセル・表示失敗時は None)。
/// `(タイトル, 説明文, 初期値, 最大長)`、`(OK ボタン文言, キャンセルボタン文言)`
pub(crate) fn ask_line(
    owner: HWND,
    (title, prompt, initial, max_len): (&str, &str, &str, usize),
    (ok_text, cancel_text): (&str, &str),
    validate: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let spec = TextInputSpec {
        title: title.to_string(),
        prompt: prompt.to_string(),
        initial: initial.to_string(),
        max_len,
        ok_text: ok_text.to_string(),
        cancel_text: cancel_text.to_string(),
    };
    ask(owner, &spec, validate).ok().flatten()
}

impl TextInputDialog for WinTextInputDialog {
    fn ask(
        &self,
        owner: NativeWindow,
        spec: &TextInputSpec,
        validate: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<String>> {
        ask(HWND(owner.0 as *mut c_void), spec, validate)
    }
}

// ---- 文字色統一・背景色統一 ----

const UNIFY_W: i16 = 250;
const UNIFY_LIST_H: i16 = 100;
const SWATCH_W: i16 = 30;

struct UnifyState<'a> {
    spec: &'a ColorUnifySpec,
    color: reppuu_platform::Color,
    custom: [COLORREF; 16],
    fonts: Option<lvutil::RowFonts>,
    items: Vec<reppuu_platform::ColorItem>,
    result: Option<ColorUnifyOutcome>,
}

fn unify_list(hdlg: HWND) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), ID_UNIFY_LIST) }.unwrap_or_default()
}

/// 一覧下の、選択行の色表示を更新する
fn update_current(hdlg: HWND, spec: &ColorUnifySpec) {
    let sel = lvutil::selected_row(unify_list(hdlg));
    set_text(hdlg, ID_CURRENT, &spec.current_text(sel));
}

unsafe extern "system" fn unify_proc(
    hdlg: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `UnifyState` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            // 状態を借用したまま送信しない: `spec` のみ取り出し、フォントは直接 1 か所に格納する
            let spec = (*(lparam.0 as *const UnifyState)).spec;
            let list = unify_list(hdlg);
            lvutil::add_ext_style(
                list,
                lvutil::LVS_EX_CHECKBOXES | lvutil::LVS_EX_FULLROWSELECT,
            );
            // 列は 1 つ(名前)。縦のスクロールバーの分を残す
            lvutil::add_column(list, 0, "", (lvutil::client_width(list) - 20).max(1));
            for (i, r) in spec.rows.iter().enumerate() {
                lvutil::add_row(list, i, std::slice::from_ref(&r.label));
            }
            let fonts = lvutil::RowFonts::new(list);
            (*(lparam.0 as *mut UnifyState)).fonts = Some(fonts);
            lvutil::select_row(list, (!spec.rows.is_empty()).then_some(0));
            update_current(hdlg, spec);
            crate::darkdlg::init_dialog(hdlg);
            if let Ok(h) = GetDlgItem(Some(hdlg), ID_UNIFY_LIST) {
                let _ = SetFocus(Some(h));
            }
            return 0;
        }
        let ptr = GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut UnifyState;
        if ptr.is_null() {
            return 0;
        }
        // 状態を借用したままウィンドウへ送信しない: `spec` は参照コピーで取り出し、更新は個別に行う
        let spec = (*ptr).spec;
        match msg {
            WM_DRAWITEM => {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                if dis.CtlID as i32 == ID_SWATCH {
                    crate::darkdlg::paint_swatch(dis, (*ptr).color);
                    return 1;
                }
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                if hdr.idFrom != ID_UNIFY_LIST as usize {
                    return 0;
                }
                if hdr.code == NM_CUSTOMDRAW {
                    let list = unify_list(hdlg);
                    // 描画時の行の見た目は配色表と同じ
                    // フォントと表データはダイアログ表示中不変
                    let (fonts, items) = (&(*ptr).fonts, &(*ptr).items);
                    let r = match fonts {
                        Some(f) => {
                            lvutil::color_list_draw(list, lparam.0 as *mut NMLVCUSTOMDRAW, items, f)
                        }
                        None => 0,
                    };
                    lvutil::set_msg_result(hdlg, r);
                    return 1;
                }
                if hdr.code == LVN_ITEMCHANGED && lvutil::selection_changed(lparam) {
                    update_current(hdlg, spec);
                }
                return 0;
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = (wparam.0 >> 16) & 0xFFFF;
                let list = unify_list(hdlg);
                match id {
                    ID_SWATCH if code == BN_CLICKED => {
                        // カスタムカラーは色選択ダイアログ呼び出し中のみローカル変数へコピーし、終了後に書き戻す
                        let mut custom = (*ptr).custom;
                        let picked = lvutil::pick_color(hdlg, (*ptr).color, &mut custom);
                        (*ptr).custom = custom;
                        if let Some(c) = picked {
                            (*ptr).color = c;
                            if let Ok(h) = GetDlgItem(Some(hdlg), ID_SWATCH) {
                                let _ = InvalidateRect(Some(h), None, true);
                            }
                        }
                        return 1;
                    }
                    ID_CHECK_ALL | ID_UNCHECK_ALL => {
                        let image = if id == ID_CHECK_ALL { 2 } else { 1 };
                        for i in 0..spec.rows.len() {
                            lvutil::set_check_image(list, i, image);
                        }
                        return 1;
                    }
                    x if x == IDOK.0 => {
                        let checks = (0..spec.rows.len())
                            .map(|i| lvutil::is_checked(list, i))
                            .collect();
                        (*ptr).result = Some(ColorUnifyOutcome {
                            color: (*ptr).color,
                            checks,
                        });
                        let _ = EndDialog(hdlg, 1);
                        return 1;
                    }
                    x if x == IDCANCEL.0 => {
                        let _ = EndDialog(hdlg, 0);
                        return 1;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    0
}

/// 色統一ダイアログを表示する(`owner` が親)。OK なら統一色と行ごとのチェック状態、キャンセルなら None
pub(crate) fn show_unify(owner: HWND, spec: &ColorUnifySpec) -> Result<Option<ColorUnifyOutcome>> {
    lvutil::init_common_controls();
    let w = UNIFY_W;
    let inner = w - 2 * MARGIN;
    let mut y = MARGIN;
    let mut items = vec![
        item(
            SS_LEFT | SS_NOPREFIX,
            (MARGIN, y + 2, 50, LABEL_H),
            ID_UNIFY_LABEL,
            Class::Atom(CLASS_STATIC),
            &spec.unified_label,
        ),
        item(
            WS_TABSTOP | BS_OWNERDRAW,
            (MARGIN + 54, y, SWATCH_W, BUTTON_H),
            ID_SWATCH,
            Class::Atom(CLASS_BUTTON),
            "",
        ),
    ];
    y += BUTTON_H + 4;
    items.push(item(
        SS_LEFT,
        (MARGIN, y, inner, 2 * LABEL_H),
        ID_UNIFY_PROMPT,
        Class::Atom(CLASS_STATIC),
        &spec.prompt,
    ));
    y += 2 * LABEL_H + 2;
    items.push(item(
        WS_TABSTOP
            | WS_BORDER
            | lvutil::LVS_REPORT
            | lvutil::LVS_NOCOLUMNHEADER
            | lvutil::LVS_SINGLESEL
            | lvutil::LVS_SHOWSELALWAYS,
        (MARGIN, y, inner, UNIFY_LIST_H),
        ID_UNIFY_LIST,
        Class::Name(LISTVIEW_CLASS),
        "",
    ));
    y += UNIFY_LIST_H + 3;
    items.push(item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (MARGIN, y, FOOTER_BUTTON_W, BUTTON_H),
        ID_CHECK_ALL,
        Class::Atom(CLASS_BUTTON),
        &spec.check_all_text,
    ));
    items.push(item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (
            MARGIN + FOOTER_BUTTON_W + BUTTON_GAP,
            y,
            FOOTER_BUTTON_W,
            BUTTON_H,
        ),
        ID_UNCHECK_ALL,
        Class::Atom(CLASS_BUTTON),
        &spec.uncheck_all_text,
    ));
    y += BUTTON_H + 4;
    items.push(item(
        SS_LEFT | SS_NOPREFIX,
        (MARGIN, y, inner, LABEL_H),
        ID_CURRENT,
        Class::Atom(CLASS_STATIC),
        "",
    ));
    y += LABEL_H + 6;
    items.push(item(
        WS_TABSTOP | WS_GROUP | BS_DEFPUSHBUTTON,
        (
            w - MARGIN - 2 * BUTTON_W - BUTTON_GAP,
            y,
            BUTTON_W,
            BUTTON_H,
        ),
        IDOK.0,
        Class::Atom(CLASS_BUTTON),
        &spec.ok_text,
    ));
    items.push(item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (w - MARGIN - BUTTON_W, y, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        Class::Atom(CLASS_BUTTON),
        &spec.cancel_text,
    ));
    let height = y + BUTTON_H + MARGIN;
    let template = build_template(&spec.title, &items, (w, height), (OUTER_STYLE, 0));
    let mut state = UnifyState {
        spec,
        color: spec.color,
        // カスタムカラー欄の初期値はすべて白
        custom: [COLORREF(0x00FF_FFFF); 16],
        fonts: None,
        items: spec.rows.iter().map(|r| r.item).collect(),
        result: None,
    };
    show_modal(
        NativeWindow(owner.0 as isize),
        &template,
        Some(unify_proc),
        LPARAM(&raw mut state as isize),
    )?;
    Ok(state.result)
}

impl ColorUnifyDialog for WinColorUnifyDialog {
    fn show_unify(
        &self,
        owner: NativeWindow,
        spec: &ColorUnifySpec,
    ) -> Result<Option<ColorUnifyOutcome>> {
        show_unify(HWND(owner.0 as *mut c_void), spec)
    }
}
