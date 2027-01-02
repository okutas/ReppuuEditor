//! 古い形式のファイルダイアログ(`GetOpenFileNameW`・`GetSaveFileNameW`)。
//!
//! 設定で新しい形式を無効にした際に、`dialog` の `WinFileDialog` が使用する。追加項目(文字コード・BOM・改行コードなど)は、
//! メモリ上のダイアログテンプレート(`dlgtemplate.rs` で構築)のコントロールとフック(`lpfnHook`)で動作させる。
//! コントロール ID は新しい形式と同じ(`EXTRA_ID_BASE + 項目の番号`)で、連動チェック・最近使った一覧の規則も共有する。
//! テンプレート・フィルタ・複数選択結果の解析・値読み取りはウィンドウを作成しない純粋な関数として分離している。

use std::ffi::c_void;
use std::path::PathBuf;

use reppuu_lang::{Id, tr, trf};
use reppuu_platform::{
    DialogExtra, DialogOutcome, DialogOutcomes, DialogSpec, ExtraValue, FileFilter, NativeWindow,
    PlatformError, Result,
};
use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Memory::{
    GMEM_FIXED, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::UI::Controls::Dialogs::{
    CDM_SETCONTROLTEXT, CDN_FILEOK, CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW,
    OFN_ALLOWMULTISELECT, OFN_ENABLEHOOK, OFN_ENABLESIZING, OFN_ENABLETEMPLATEHANDLE, OFN_EXPLORER,
    OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OFNOTIFYW, OPEN_FILENAME_FLAGS, OPENFILENAMEW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    GWLP_USERDATA, GetDlgItem, GetParent, GetWindowLongPtrW, IDOK, SetWindowLongPtrW, WM_COMMAND,
    WM_INITDIALOG, WM_NOTIFY,
};
use windows::core::{PCWSTR, PWSTR};

use crate::dialog::{EXTRA_ID_BASE, GROUP_ID_BASE, LinkedCheck, PickList, Wired};
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, CBS_DROPDOWNLIST, CLASS_BUTTON, CLASS_COMBOBOX, CLASS_STATIC, DS_CONTROL,
    DS_SETFONT, Template, WS_CHILD, WS_CLIPSIBLINGS, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use crate::lvutil::send;
use crate::wide::{path_wide, to_wide};

/// 「開く」の結果バッファの文字数(複数選択を考慮して大きく確保)
const OPEN_BUFFER: usize = 32768;
/// 「名前を付けて保存」の結果バッファの文字数
const SAVE_BUFFER: usize = 1040;
/// 標準ダイアログのファイル名コントロール ID(コンボボックス `cmb13` と入力欄 `edt1`)
const FILE_NAME_CONTROLS: [usize; 2] = [0x47C, 0x480];

// ---- テンプレート上のコントロール配置(単位は DLU)----

/// テンプレートの幅
const TEMPLATE_WIDTH: i16 = 280;
/// 左右の余白
const MARGIN: i16 = 6;
/// 上の余白
const TOP: i16 = 4;
/// 題の文字(スタティック)の高さ
const LABEL_H: i16 = 8;
/// コンボボックスの本体の高さ
const COMBO_H: i16 = 12;
/// 開いた一覧の 1 行ぶんの高さ
const COMBO_ROW_H: i16 = 9;
/// 一覧の開いた高さに数える行数の上限
const COMBO_MAX_ROWS: usize = 10;
/// チェックボックスの高さ
const CHECK_H: i16 = 10;
/// 項目の間の隙間
const GAP: i16 = 4;

/// 3D 外観(このモジュール専用のスタイル。共通定数は `dlgtemplate.rs`。値は OS 定義)
const DS_3DLOOK_: u32 = 0x0004;

/// テンプレートのフォントサイズ(フォント名は `DIALOG_FONT`)
const TEMPLATE_FONT_SIZE: u16 = 8;

/// テンプレート上のコントロール 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
struct TemplateItem {
    style: u32,
    class: u16,
    id: u16,
    x: i16,
    y: i16,
    cx: i16,
    cy: i16,
    text: String,
}

/// 追加の項目を縦に並べた部品の一覧と、全体の高さ。
/// 一覧(`Choice`・`PickFile`・`PickFolder`)は題の文字 + コンボボックス、チェックはチェックボックス
fn template_items(extras: &[DialogExtra]) -> (Vec<TemplateItem>, i16) {
    let mut items = Vec::new();
    let mut y = TOP;
    let inner = TEMPLATE_WIDTH - MARGIN * 2;
    for (i, extra) in extras.iter().enumerate() {
        let id = (EXTRA_ID_BASE + i as u32) as u16;
        match extra {
            DialogExtra::Choice { label, options, .. }
            | DialogExtra::PickFile { label, options }
            | DialogExtra::PickFolder { label, options } => {
                items.push(TemplateItem {
                    style: WS_CHILD | WS_VISIBLE,
                    class: CLASS_STATIC,
                    id: (GROUP_ID_BASE + i as u32) as u16,
                    x: MARGIN,
                    y,
                    cx: inner,
                    cy: LABEL_H,
                    text: label.clone(),
                });
                y += LABEL_H + 1;
                let rows = options.len().min(COMBO_MAX_ROWS) as i16;
                items.push(TemplateItem {
                    style: WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
                    class: CLASS_COMBOBOX,
                    id,
                    x: MARGIN,
                    y,
                    cx: inner,
                    cy: COMBO_H + COMBO_ROW_H * (rows + 1),
                    text: String::new(),
                });
                y += COMBO_H + GAP;
            }
            DialogExtra::Check { label, .. } => {
                items.push(TemplateItem {
                    style: WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                    class: CLASS_BUTTON,
                    id,
                    x: MARGIN,
                    y,
                    cx: inner,
                    cy: CHECK_H,
                    text: label.clone(),
                });
                y += CHECK_H + GAP;
            }
        }
    }
    (items, y)
}

/// 文字列(終端 NUL 付き)を追加する
fn push_text(out: &mut Vec<u16>, s: &str) {
    out.extend(s.encode_utf16());
    out.push(0);
}

/// 追加項目のコントロールを持つ子ダイアログテンプレート(`DLGTEMPLATE` の 16 ビットワード配列)。
/// 標準コントロールの下部に表示される。ウィンドウを作成せずに単体テスト可能
pub(crate) fn classic_template(extras: &[DialogExtra]) -> Vec<u16> {
    let (items, height) = template_items(extras);
    // 見出し: スタイル・拡張スタイル・部品の数・位置と大きさ・メニュー・クラス・題(いずれも無し)
    let mut t = Template::header(
        DS_CONTROL | DS_3DLOOK_ | DS_SETFONT | WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
        0,
        items.len() as u16,
        (TEMPLATE_WIDTH, height),
        "",
        TEMPLATE_FONT_SIZE,
    );
    for item in &items {
        t.item(
            item.style,
            (item.x, item.y, item.cx, item.cy),
            i32::from(item.id),
            item.class,
            &item.text,
        );
    }
    t.align();
    t.0
}

/// 種類の指定(`名前\0パターン\0…\0\0`)。種類が無ければ空
fn build_filter(filters: &[FileFilter]) -> Vec<u16> {
    if filters.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for f in filters {
        push_text(&mut out, &f.name);
        push_text(&mut out, &f.pattern);
    }
    out.push(0);
    out
}

/// 結果バッファ(`フォルダー\0ファイル 1\0ファイル 2\0\0`。単一選択時は完全パス 1 つ)をパス配列へ解析する
fn parse_multi_select(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0;
    for (i, &c) in buf.iter().enumerate() {
        if c == 0 {
            if i == start {
                break;
            }
            parts.push(String::from_utf16_lossy(&buf[start..i]));
            start = i + 1;
        }
    }
    match parts.len() {
        0 => Vec::new(),
        1 => vec![PathBuf::from(&parts[0])],
        _ => {
            let dir = PathBuf::from(&parts[0]);
            parts[1..].iter().map(|name| dir.join(name)).collect()
        }
    }
}

/// 一覧の選択の番号(未選択は負)・チェックの状態から、追加の項目の結果を作る
fn extra_value(extra: &DialogExtra, selected: isize, checked: bool) -> ExtraValue {
    match extra {
        DialogExtra::Choice { .. } => ExtraValue::Choice(selected.max(0) as usize),
        DialogExtra::Check { .. } => ExtraValue::Check(checked),
        DialogExtra::PickFile { .. } | DialogExtra::PickFolder { .. } => ExtraValue::Unused,
    }
}

/// 最近の一覧で選んだとき、ダイアログへすること
#[derive(Clone, Debug, PartialEq, Eq)]
enum PickStep {
    /// ファイル名の欄に入れる
    Fill(String),
    /// ファイル名の欄にフォルダーを入れて、決定を送る(古い形式は、フォルダーのパスで決定するとそこへ移る)
    FillAndConfirm(String),
}

fn pick_step(pick: &PickList, option: usize) -> Option<PickStep> {
    let path = pick.options.get(option)?.clone();
    Some(if pick.folder {
        PickStep::FillAndConfirm(path)
    } else {
        PickStep::Fill(path)
    })
}

// ---- フック ----

/// フックが持つ状態(`lCustData` で渡す)
struct HookState {
    extras: Vec<DialogExtra>,
    wired: Wired,
    /// 決定のときに読んだ追加の項目の結果(読む前は空)
    values: Vec<ExtraValue>,
}

impl HookState {
    fn new(extras: &[DialogExtra]) -> Self {
        Self {
            extras: extras.to_vec(),
            wired: Wired::from_extras(extras),
            values: Vec::new(),
        }
    }

    /// 結果。決定の通知を受けていなければ、最初の値
    fn into_values(self) -> Vec<ExtraValue> {
        if !self.values.is_empty() || self.extras.is_empty() {
            return self.values;
        }
        self.extras
            .iter()
            .map(|e| match e {
                DialogExtra::Choice { selected, .. } => ExtraValue::Choice(*selected),
                DialogExtra::Check { checked, .. } => ExtraValue::Check(*checked),
                _ => ExtraValue::Unused,
            })
            .collect()
    }
}

fn item(hdlg: HWND, id: u32) -> Option<HWND> {
    // SAFETY: hdlg は処理中のダイアログのハンドル
    unsafe { GetDlgItem(Some(hdlg), id as i32) }.ok()
}

/// 連動するチェックを、一覧で `option` を選んだ状態にする
fn apply_link(hdlg: HWND, link: &LinkedCheck, option: usize) {
    let (enabled, checked) = link.state_for(option);
    if let Some(check) = item(hdlg, link.check_id) {
        // SAFETY: check は有効なウィンドウ
        let _ = unsafe { EnableWindow(check, enabled) };
        send(check, BM_SETCHECK, usize::from(checked), 0);
    }
}

/// ダイアログ初期化時: 一覧の選択肢・初期選択・チェック状態を設定する
fn init_controls(hdlg: HWND, state: &HookState) {
    for (i, extra) in state.extras.iter().enumerate() {
        let Some(ctl) = item(hdlg, EXTRA_ID_BASE + i as u32) else {
            continue;
        };
        match extra {
            DialogExtra::Choice {
                options, selected, ..
            } => {
                add_options(ctl, options);
                send(ctl, CB_SETCURSEL, *selected, 0);
            }
            DialogExtra::PickFile { options, .. } | DialogExtra::PickFolder { options, .. } => {
                // 最初は何も選ばない
                add_options(ctl, options);
            }
            DialogExtra::Check { checked, .. } => {
                send(ctl, BM_SETCHECK, usize::from(*checked), 0);
            }
        }
    }
    for link in &state.wired.links {
        apply_link(hdlg, link, link.initial_option);
    }
}

fn add_options(combo: HWND, options: &[String]) {
    for option in options {
        let w = to_wide(option);
        send(combo, CB_ADDSTRING, 0, w.as_ptr() as isize);
    }
}

/// 一覧の選択が変わったとき
fn on_select(hdlg: HWND, state: &HookState, ctl_id: u32) {
    let Some(combo) = item(hdlg, ctl_id) else {
        return;
    };
    let sel = send(combo, CB_GETCURSEL, 0, 0);
    if sel < 0 {
        return;
    }
    let option = sel as usize;
    for link in state.wired.links.iter().filter(|l| l.choice_id == ctl_id) {
        apply_link(hdlg, link, option);
    }
    for pick in state.wired.picks.iter().filter(|p| p.ctl_id == ctl_id) {
        let Some(step) = pick_step(pick, option) else {
            continue;
        };
        // SAFETY: hdlg は子のダイアログ。親が標準のダイアログ
        let Ok(parent) = (unsafe { GetParent(hdlg) }) else {
            continue;
        };
        let (PickStep::Fill(path) | PickStep::FillAndConfirm(path)) = &step;
        let w = to_wide(path);
        // 開く／保存でファイル名コントロールが異なる。存在しない側へ送っても無視される
        for id in FILE_NAME_CONTROLS {
            send(parent, CDM_SETCONTROLTEXT, id, w.as_ptr() as isize);
        }
        if matches!(step, PickStep::FillAndConfirm(_)) {
            send(parent, WM_COMMAND, IDOK.0 as usize, 0);
        }
    }
}

/// 確定時(ダイアログが閉じると子コントロールが破棄されるため、この時点で読み取る)
fn read_values(hdlg: HWND, state: &mut HookState) {
    state.values = state
        .extras
        .iter()
        .enumerate()
        .map(|(i, extra)| {
            let ctl = item(hdlg, EXTRA_ID_BASE + i as u32);
            let selected = ctl.map_or(-1, |c| send(c, CB_GETCURSEL, 0, 0));
            let checked = ctl.is_some_and(|c| send(c, BM_GETCHECK, 0, 0) != 0);
            extra_value(extra, selected, checked)
        })
        .collect();
}

/// 状態へのポインタ(子ダイアログの `GWLP_USERDATA`)
fn state_of(hdlg: HWND) -> *mut HookState {
    // SAFETY: hdlg は有効なウィンドウ
    unsafe { GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut HookState }
}

unsafe extern "system" fn hook_proc(
    hdlg: HWND,
    msg: u32,
    _wparam: WPARAM,
    lparam: LPARAM,
) -> usize {
    match msg {
        WM_INITDIALOG => {
            // SAFETY: WM_INITDIALOG の lparam は、呼び出し側の OPENFILENAMEW を指す
            let ofn = unsafe { &*(lparam.0 as *const OPENFILENAMEW) };
            let state = ofn.lCustData.0 as *mut HookState;
            // SAFETY: hdlg は有効なウィンドウ。state は呼び出し側が閉じるまで生かす
            unsafe { SetWindowLongPtrW(hdlg, GWLP_USERDATA, state as isize) };
            // SAFETY: 同上(呼び出し側が渡した有効な状態)
            if let Some(state) = unsafe { state.as_ref() } {
                init_controls(hdlg, state);
            }
        }
        WM_COMMAND => {
            let code = (_wparam.0 >> 16) as u32;
            let id = (_wparam.0 & 0xFFFF) as u32;
            if code == CBN_SELCHANGE {
                // SAFETY: state_of は、WM_INITDIALOG で入れた状態か null
                if let Some(state) = unsafe { state_of(hdlg).as_ref() } {
                    on_select(hdlg, state, id);
                }
            }
        }
        WM_NOTIFY => {
            // SAFETY: WM_NOTIFY の lparam は通知の構造体を指す
            let hdr = unsafe { &*(lparam.0 as *const OFNOTIFYW) };
            if hdr.hdr.code == CDN_FILEOK {
                // SAFETY: 上と同じ
                if let Some(state) = unsafe { state_of(hdlg).as_mut() } {
                    read_values(hdlg, state);
                }
            }
        }
        _ => {}
    }
    0
}

// ---- ダイアログを出す ----

/// `GlobalAlloc` したテンプレート(閉じるときに解放する)。
/// `OFN_ENABLETEMPLATEHANDLE` は hInstance をテンプレートの先頭の位置として読むので、ハンドルがそのまま先頭を指す固定のメモリにする
struct TemplateMem(HGLOBAL);

impl TemplateMem {
    fn new(words: &[u16]) -> Result<Self> {
        let bytes = words.len() * 2;
        // SAFETY: 確保した領域は、ロックして書き込む範囲(bytes)に収まる
        unsafe {
            let h = GlobalAlloc(GMEM_FIXED | GMEM_ZEROINIT, bytes).map_err(|e| {
                PlatformError(trf(Id::ErrDialogTemplateAlloc, &[&e.message().to_string()]))
            })?;
            let p = GlobalLock(h).cast::<u16>();
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return Err(PlatformError(tr(Id::ErrDialogTemplateLock).into()));
            }
            std::ptr::copy_nonoverlapping(words.as_ptr(), p, words.len());
            let _ = GlobalUnlock(h);
            Ok(Self(h))
        }
    }
}

impl Drop for TemplateMem {
    fn drop(&mut self) {
        // SAFETY: new で確保したもの
        let _ = unsafe { GlobalFree(Some(self.0)) };
    }
}

/// ダイアログを表示する。確定されたら結果バッファと追加項目の値を返す
fn run(
    owner: NativeWindow,
    spec: &DialogSpec,
    save: bool,
) -> Result<Option<(Vec<u16>, Vec<ExtraValue>)>> {
    let mut file = vec![0u16; if save { SAVE_BUFFER } else { OPEN_BUFFER }];
    if save && let Some(name) = &spec.file_name {
        // 終わりの NUL の分を残す
        for (dst, c) in file
            .iter_mut()
            .zip(name.encode_utf16().take(SAVE_BUFFER - 1))
        {
            *dst = c;
        }
    }
    let filter = build_filter(&spec.filters);
    let title = to_wide(&spec.title);
    let folder = spec.folder.as_deref().map(path_wide);
    let ext = spec.default_ext.as_ref().map(|e| to_wide(e));
    let template = if spec.extras.is_empty() {
        None
    } else {
        Some(TemplateMem::new(&classic_template(&spec.extras))?)
    };
    let state = Box::into_raw(Box::new(HookState::new(&spec.extras)));

    let mut flags: OPEN_FILENAME_FLAGS = OFN_EXPLORER
        | OFN_HIDEREADONLY
        | OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | OFN_ENABLESIZING
        | OFN_ENABLEHOOK;
    flags |= if save {
        OFN_OVERWRITEPROMPT
    } else {
        OFN_FILEMUSTEXIST | OFN_ALLOWMULTISELECT
    };
    if template.is_some() {
        flags |= OFN_ENABLETEMPLATEHANDLE;
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner.0 as *mut c_void),
        lpstrFilter: if filter.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(filter.as_ptr())
        },
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: folder
            .as_ref()
            .map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: ext.as_ref().map_or(PCWSTR::null(), |e| PCWSTR(e.as_ptr())),
        Flags: flags,
        lCustData: LPARAM(state as isize),
        lpfnHook: Some(hook_proc),
        ..Default::default()
    };
    if let Some(t) = &template {
        ofn.hInstance = HINSTANCE(t.0.0);
    }
    // SAFETY: ofn が参照する文字列・バッファ・状態はダイアログが閉じるまで生存する
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&raw mut ofn)
        } else {
            GetOpenFileNameW(&raw mut ofn)
        }
    };
    // SAFETY: Box::into_raw で作ったもの。ダイアログは閉じたので、もう参照されない
    let state = unsafe { Box::from_raw(state) };
    if !ok.as_bool() {
        // SAFETY: 引数なし。0 はキャンセル
        let code = unsafe { CommDlgExtendedError() };
        return if code.0 == 0 {
            Ok(None)
        } else {
            Err(PlatformError(trf(
                Id::ErrFileDialogShowCode,
                &[&format!("{:#x}", code.0)],
            )))
        };
    }
    Ok(Some((file, state.into_values())))
}

/// 開く(複数選べる)
pub(crate) fn open_files(owner: NativeWindow, spec: &DialogSpec) -> Result<Option<DialogOutcomes>> {
    Ok(run(owner, spec, false)?.and_then(|(buf, extras)| {
        let paths = parse_multi_select(&buf);
        (!paths.is_empty()).then_some(DialogOutcomes { paths, extras })
    }))
}

/// 名前を付けて保存
pub(crate) fn save_file(owner: NativeWindow, spec: &DialogSpec) -> Result<Option<DialogOutcome>> {
    Ok(run(owner, spec, true)?.and_then(|(buf, extras)| {
        parse_multi_select(&buf)
            .into_iter()
            .next()
            .map(|path| DialogOutcome { path, extras })
    }))
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/dialog_classic/tests.rs"]
mod tests;
