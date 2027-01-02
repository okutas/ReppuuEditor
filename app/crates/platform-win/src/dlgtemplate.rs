//! メモリ上のダイアログテンプレート(`DialogBoxIndirectParamW` に渡す 16 ビットワード配列)を構築するモジュール。
//! あわせて、ダイアログプロシージャ向けのコントロール読み書きヘルパーと、モーダル表示・状態管理を提供する。
//! 各ダイアログ側はコントロール配置とイベント処理のみを持つ。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use reppuu_lang::{Id, tr};
use reppuu_platform::{NativeWindow, PlatformError, Result};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, DLGPROC, DialogBoxIndirectParamW, GWLP_USERDATA, GetDlgItem,
    GetDlgItemTextW, GetWindowLongPtrW, GetWindowTextLengthW, LB_ADDSTRING, LB_GETCURSEL,
    LB_SETCURSEL, LB_SETHORIZONTALEXTENT, SendDlgItemMessageW, SetDlgItemTextW, SetWindowLongPtrW,
    WM_HELP, WM_NCDESTROY,
};
use windows::core::PCWSTR;

use crate::dialog_help::{self, HelpSource};
use crate::wide::to_wide;

// ---- ウィンドウ・コントロールのスタイル(windows crate の型でラップされているため数値で定義) ----
pub(crate) const WS_POPUP: u32 = 0x8000_0000;
pub(crate) const WS_CHILD: u32 = 0x4000_0000;
pub(crate) const WS_VISIBLE: u32 = 0x1000_0000;
pub(crate) const WS_CAPTION: u32 = 0x00C0_0000;
pub(crate) const WS_SYSMENU: u32 = 0x0008_0000;
pub(crate) const WS_TABSTOP: u32 = 0x0001_0000;
pub(crate) const WS_GROUP: u32 = 0x0002_0000;
pub(crate) const WS_VSCROLL: u32 = 0x0020_0000;
pub(crate) const WS_HSCROLL: u32 = 0x0010_0000;
pub(crate) const WS_BORDER: u32 = 0x0080_0000;
pub(crate) const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub(crate) const DS_MODALFRAME: u32 = 0x0080;
pub(crate) const DS_SETFONT: u32 = 0x0040;
pub(crate) const DS_CENTER: u32 = 0x0800;
pub(crate) const DS_CONTROL: u32 = 0x0400;
pub(crate) const BS_PUSHBUTTON: u32 = 0x0000;
pub(crate) const BS_DEFPUSHBUTTON: u32 = 0x0001;
pub(crate) const BS_AUTOCHECKBOX: u32 = 0x0003;
pub(crate) const BS_GROUPBOX: u32 = 0x0007;
pub(crate) const BS_AUTORADIOBUTTON: u32 = 0x0009;
pub(crate) const ES_MULTILINE: u32 = 0x0004;
pub(crate) const ES_AUTOVSCROLL: u32 = 0x0040;
pub(crate) const ES_AUTOHSCROLL: u32 = 0x0080;
pub(crate) const ES_READONLY: u32 = 0x0800;
pub(crate) const LBS_NOTIFY: u32 = 0x0001;
pub(crate) const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
pub(crate) const CBS_DROPDOWNLIST: u32 = 0x0003;
pub(crate) const CBS_DROPDOWN: u32 = 0x0002;
pub(crate) const CBS_AUTOHSCROLL: u32 = 0x0040;
pub(crate) const WS_THICKFRAME: u32 = 0x0004_0000;
/// コンボボックスの通知コード(一覧選択・エディット変更)
pub(crate) const CBN_SELCHANGE: u32 = 1;
pub(crate) const CBN_EDITCHANGE: u32 = 5;

/// モーダルのダイアログの枠
pub(crate) const MODAL_STYLE: u32 =
    WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_SETFONT | DS_CENTER;

// ---- コントロール種別 ----
/// 標準コントロールのクラスアトム
pub(crate) const CLASS_BUTTON: u16 = 0x0080;
pub(crate) const CLASS_EDIT: u16 = 0x0081;
pub(crate) const CLASS_STATIC: u16 = 0x0082;
pub(crate) const CLASS_LISTBOX: u16 = 0x0083;
pub(crate) const CLASS_COMBOBOX: u16 = 0x0085;
/// リストビューのクラス名
pub(crate) const LISTVIEW_CLASS: &str = "SysListView32";
/// ツリービューのクラス名
pub(crate) const TREEVIEW_CLASS: &str = "SysTreeView32";

// ---- フォントと寸法 ----
/// ダイアログのフォント(システムのダイアログ書体)とサイズ(ポイント)
pub(crate) const DIALOG_FONT: &str = "MS Shell Dlg";
pub(crate) const DIALOG_FONT_POINTS: u16 = 9;
/// 標準の押しボタンの幅と高さ(ダイアログ単位)
pub(crate) const BUTTON_W: i16 = 50;
pub(crate) const BUTTON_H: i16 = 14;
/// ダイアログの外側の余白(ダイアログ単位)
pub(crate) const DLG_MARGIN: i16 = 7;

/// チェックボタンの状態(`BM_SETCHECK` / `BM_GETCHECK`)
pub(crate) const BST_UNCHECKED: usize = 0;
pub(crate) const BST_CHECKED: usize = 1;

/// コントロール種別: 標準コントロールのアトム、またはクラス名
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Atom(u16),
    Name(&'static str),
}

impl From<u16> for Class {
    fn from(atom: u16) -> Self {
        Class::Atom(atom)
    }
}

impl From<&'static str> for Class {
    fn from(name: &'static str) -> Self {
        Class::Name(name)
    }
}

/// メモリ上のダイアログのテンプレート(DWORD 境界にそろえて組み立てる)
pub(crate) struct Template(pub(crate) Vec<u16>);

impl Template {
    /// モーダルダイアログのヘッダ(枠・タイトル・フォント)。コントロールは続けて `item` で `item_count` 個追加する。
    /// `size` は (幅, 高さ)(ダイアログ単位)
    pub(crate) fn dialog(title: &str, item_count: u16, size: (i16, i16)) -> Template {
        Self::header(MODAL_STYLE, 0, item_count, size, title, DIALOG_FONT_POINTS)
    }

    /// ダイアログヘッダを、スタイル・拡張スタイル・フォントサイズ指定で構築する。フォント名は常に `DIALOG_FONT`
    pub(crate) fn header(
        style: u32,
        ex_style: u32,
        item_count: u16,
        size: (i16, i16),
        title: &str,
        font_points: u16,
    ) -> Template {
        let mut t = Template(Vec::new());
        t.u32(style);
        t.u32(ex_style);
        t.0.push(item_count);
        for v in [0i16, 0, size.0, size.1] {
            t.0.push(v as u16);
        }
        t.0.push(0); // メニューなし
        t.0.push(0); // 既定のクラス
        t.wstr(title);
        // DS_SETFONT: ポイント数と書体
        t.0.push(font_points);
        t.wstr(DIALOG_FONT);
        t
    }

    /// DWORD (2 ワード)境界に揃える
    pub(crate) fn align(&mut self) {
        if !self.0.len().is_multiple_of(2) {
            self.0.push(0);
        }
    }

    fn u32(&mut self, v: u32) {
        self.0.push(v as u16);
        self.0.push((v >> 16) as u16);
    }

    fn wstr(&mut self, s: &str) {
        self.0.extend(s.encode_utf16());
        self.0.push(0);
    }

    /// コントロール 1 個を追加する。`place` は (x, y, 幅, 高さ)(ダイアログ単位)。`class` は標準コントロールのアトムまたはクラス名
    pub(crate) fn item(
        &mut self,
        style: u32,
        place: (i16, i16, i16, i16),
        id: i32,
        class: impl Into<Class>,
        text: &str,
    ) {
        self.align();
        self.u32(style | WS_CHILD | WS_VISIBLE);
        self.u32(0);
        for v in [place.0, place.1, place.2, place.3] {
            self.0.push(v as u16);
        }
        self.0.push(id as u16);
        match class.into() {
            Class::Atom(atom) => {
                self.0.push(0xFFFF);
                self.0.push(atom);
            }
            Class::Name(name) => self.wstr(name),
        }
        self.wstr(text);
        // 作成時のデータは無し
        self.0.push(0);
    }
}

// ---- コントロールの読み書き(`hdlg` は処理中のダイアログ) ----

pub(crate) fn set_text(hdlg: HWND, id: i32, s: &str) {
    let w = to_wide(s);
    // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、呼び出し中のみ有効
    unsafe {
        let _ = SetDlgItemTextW(hdlg, id, PCWSTR(w.as_ptr()));
    }
}

/// コントロール `id` の文字列(コントロールが無ければ空)
pub(crate) fn get_text(hdlg: HWND, id: i32) -> String {
    // SAFETY: hdlg は処理中のダイアログ。バッファは読み取り長 + 終端 NUL 分を確保済み
    unsafe {
        let Ok(h) = GetDlgItem(Some(hdlg), id) else {
            return String::new();
        };
        let len = GetWindowTextLengthW(h).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetDlgItemTextW(hdlg, id, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n.min(len)])
    }
}

pub(crate) fn set_check(hdlg: HWND, id: i32, on: bool) {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe {
        SendDlgItemMessageW(
            hdlg,
            id,
            BM_SETCHECK,
            WPARAM(if on { BST_CHECKED } else { BST_UNCHECKED }),
            LPARAM(0),
        );
    }
}

pub(crate) fn is_checked(hdlg: HWND, id: i32) -> bool {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe {
        SendDlgItemMessageW(hdlg, id, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == BST_CHECKED as isize
    }
}

pub(crate) fn enable(hdlg: HWND, id: i32, on: bool) {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe {
        if let Ok(h) = GetDlgItem(Some(hdlg), id) {
            let _ = EnableWindow(h, on);
        }
    }
}

/// 一覧の横スクロールの範囲の見込み(1 文字あたりのピクセル数。一覧の幅より長い行を読めるように)
const LIST_EXTENT_PER_CHAR: usize = 10;

/// リストボックス `id` に `items` を追加し、要素があれば `selected`(範囲外は末尾)を選択する。
/// 横スクロール範囲は最長行の文字数から算出する
pub(crate) fn fill_list_box(hdlg: HWND, id: i32, items: &[String], selected: usize) {
    let longest = items.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、呼び出し中のみ有効
    unsafe {
        for item in items {
            let w = to_wide(item);
            SendDlgItemMessageW(
                hdlg,
                id,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(w.as_ptr() as isize),
            );
        }
        if !items.is_empty() {
            SendDlgItemMessageW(
                hdlg,
                id,
                LB_SETCURSEL,
                WPARAM(selected.min(items.len() - 1)),
                LPARAM(0),
            );
        }
        SendDlgItemMessageW(
            hdlg,
            id,
            LB_SETHORIZONTALEXTENT,
            WPARAM(longest * LIST_EXTENT_PER_CHAR),
            LPARAM(0),
        );
    }
}

/// リストボックス `id` の選択行インデックス(未選択なら None)
pub(crate) fn list_box_selection(hdlg: HWND, id: i32) -> Option<usize> {
    // SAFETY: hdlg は処理中のダイアログ
    let cur = unsafe { SendDlgItemMessageW(hdlg, id, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
    usize::try_from(cur).ok()
}

// ---- モーダル表示・状態管理 ----

thread_local! {
    /// これから生成するダイアログのプロシージャ(初回メッセージ受信まで保持)
    static NEXT_PROC: Cell<DLGPROC> = const { Cell::new(None) };
    /// 表示中のダイアログ HWND とそのプロシージャの対応表
    static PROCS: RefCell<Vec<(isize, DLGPROC)>> = const { RefCell::new(Vec::new()) };
}

/// `hdlg` のプロシージャを返す。初回メッセージ時に `NEXT_PROC` を `hdlg` へ紐づけて記憶する
fn proc_of(hdlg: HWND) -> DLGPROC {
    let key = hdlg.0 as isize;
    let known = PROCS.with_borrow(|p| p.iter().find(|(h, _)| *h == key).map(|&(_, f)| f));
    known.unwrap_or_else(|| {
        let proc = NEXT_PROC.take();
        if proc.is_some() {
            PROCS.with_borrow_mut(|p| p.push((key, proc)));
        }
        proc
    })
}

/// `show_modal` で表示するダイアログ共通のプロシージャ。各ダイアログのプロシージャを呼び出した上で、
/// 未処理の F1 (`WM_HELP`) をヘルプハンドラへ渡す
unsafe extern "system" fn modal_proc(
    hdlg: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    let Some(proc) = proc_of(hdlg) else {
        return 0;
    };
    // SAFETY: 受け取ったメッセージをこのダイアログのプロシージャへそのまま渡す
    let result = unsafe { proc(hdlg, msg, wparam, lparam) };
    match msg {
        // SAFETY: `WM_HELP` の `lparam`
        WM_HELP if result == 0 && unsafe { dialog_help::f1_target(lparam) }.is_some() => {
            dialog_help::request(hdlg, HelpSource::Dialog);
            1
        }
        WM_NCDESTROY => {
            PROCS.with_borrow_mut(|p| p.retain(|(h, _)| *h != hdlg.0 as isize));
            result
        }
        _ => result,
    }
}

/// `template` のダイアログをモーダル表示し、`EndDialog` に渡された戻り値を返す。
/// 表示できなければエラー。`param` は `WM_INITDIALOG` の `lparam` としてプロシージャへ渡る
pub(crate) fn show_modal(
    owner: NativeWindow,
    template: &[u16],
    proc: DLGPROC,
    param: LPARAM,
) -> Result<isize> {
    NEXT_PROC.set(proc);
    // SAFETY: template はこの呼び出しの間だけ有効で、DWORD にそろえてある。
    // param が指すものは、ダイアログが閉じるまで、呼び出し側が有効に保つ
    let r = unsafe {
        DialogBoxIndirectParamW(
            None,
            template.as_ptr().cast(),
            Some(HWND(owner.0 as *mut c_void)),
            Some(modal_proc),
            param,
        )
    };
    // ウィンドウ作成失敗時にプロシージャを残さない
    NEXT_PROC.set(None);
    if r == -1 {
        return Err(PlatformError(tr(Id::ErrDialogShow).into()));
    }
    Ok(r)
}

/// `WM_INITDIALOG` で、`lparam` の状態ポインタをウィンドウへ保存する
///
/// # Safety
/// `hdlg` は処理中のダイアログ。`lparam` は、ダイアログが閉じるまで有効な状態を指す
pub(crate) unsafe fn store_state(hdlg: HWND, lparam: LPARAM) {
    // SAFETY: 呼び出し側が保証する
    unsafe { SetWindowLongPtrW(hdlg, GWLP_USERDATA, lparam.0) };
}

/// `store_state` で保存した状態を可変借用する(未保存なら None)。型 `S` は保存時の型と一致させること
///
/// # Safety
/// `hdlg` は処理中のダイアログ。保存した状態は有効で、`S` はその型。返した借用の生存中は同じ状態を別経路で借用しないこと
pub(crate) unsafe fn state_mut<'a, S>(hdlg: HWND) -> Option<&'a mut S> {
    // SAFETY: 呼び出し側が保証する
    unsafe { (GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut S).as_mut() }
}
