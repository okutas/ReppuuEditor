//! 「ファイルツリーの設定」ダイアログ: 上部に設定元・各フォルダー設定ファイルの読み込みチェック・既定設定ファイル欄と
//! 「...」「読み込み」ボタン、左に項目ツリー、右に選択項目の編集欄(種類・パス・ラベル・ファイル・除外属性)と操作ボタン、
//! 下部左にインポート・エクスポート、右に OK・キャンセルを配置する。
//! OS のダイアログで、メモリ上のテンプレート(`DialogBoxIndirectParamW`)で構築する(`dlgtemplate.rs`)。
//! 項目ツリーの編集ルールは `reppuu_platform::filetree`(UI 非依存関数)にあり、ここはコントロールの入出力のみを担う。
//! 「...」「ファイルを挿入」「パスの一括置換」は、このダイアログをオーナーにして子ダイアログを表示する。
//! モーダルループを回すため、winit のイベント処理中からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use reppuu_platform::filetree::{
    self as ops, FileTreeEditError, delete, indent, insert_above, insert_below, insert_files,
    move_down, move_up, outdent, replace_paths, update,
};
use reppuu_platform::{
    DialogSpec, FileAttrs, FileDialog, FileTreeDialog, FileTreeDialogSpec, FileTreeDialogValues,
    FileTreeHandlers, FileTreeItem, FileTreeKind, NameDialog, NameDialogSpec, NativeWindow,
    PopupItem, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::{
    ICC_TREEVIEW_CLASSES, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    NMTREEVIEWW, TVGN_CARET, TVM_DELETEITEM, TVM_ENSUREVISIBLE, TVM_EXPAND, TVM_SELECTITEM,
    TVN_SELCHANGEDW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, EndDialog, GWLP_USERDATA, GetDlgItem, GetWindowLongPtrW, GetWindowRect, IDCANCEL,
    IDOK, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW,
    WM_COMMAND, WM_DRAWITEM, WM_INITDIALOG, WM_MEASUREITEM, WM_MENUCHAR, WM_NOTIFY,
};
use windows::core::PCWSTR;

use crate::dialog::WinFileDialog;
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, BS_GROUPBOX, BS_PUSHBUTTON, BUTTON_H,
    BUTTON_W, CLASS_BUTTON, CLASS_EDIT, CLASS_STATIC, DLG_MARGIN, ES_AUTOHSCROLL, Template,
    WS_BORDER, WS_GROUP, WS_TABSTOP, enable, get_text, is_checked, set_check, set_text, show_modal,
    store_state,
};
use crate::import_export::{choose_export_file, choose_import_file};
use crate::lvutil::send;
use crate::name_dialog::WinNameDialog;
use crate::outline_window::{TVI_FIRST, TVI_ROOT, insert_tree_item};
use crate::wide::to_wide;

pub struct WinFileTreeDialog;

// コントロール ID
const ID_SOURCE: i32 = 100;
const ID_LOAD_FOLDER_FILES: i32 = 101;
const ID_DEFAULT_LABEL: i32 = 102;
const ID_DEFAULT_FILE: i32 = 103;
const ID_BROWSE_DEFAULT: i32 = 104;
const ID_LOAD: i32 = 105;
const ID_TREE: i32 = 110;
const ID_KIND_GROUP: i32 = 120;
const ID_KIND_GREP: i32 = 121;
const ID_KIND_FILE: i32 = 122;
const ID_KIND_FOLDER: i32 = 123;
const ID_PATH_LABEL: i32 = 130;
const ID_PATH: i32 = 131;
const ID_BROWSE_PATH: i32 = 132;
const ID_PATH_MENU: i32 = 133;
const ID_LABEL_LABEL: i32 = 134;
const ID_LABEL: i32 = 135;
const ID_FILES_LABEL: i32 = 136;
const ID_FILES: i32 = 137;
const ID_EXCLUDE_GROUP: i32 = 140;
const ID_HIDDEN: i32 = 141;
const ID_READ_ONLY: i32 = 142;
const ID_SYSTEM: i32 = 143;
const ID_INSERT_ABOVE: i32 = 150;
const ID_INSERT_BELOW: i32 = 151;
const ID_APPEND: i32 = 152;
const ID_UPDATE: i32 = 153;
const ID_DELETE: i32 = 154;
const ID_INSERT_FILES: i32 = 155;
const ID_REPLACE_PATHS: i32 = 156;
const ID_UP: i32 = 157;
const ID_DOWN: i32 = 158;
const ID_RIGHT: i32 = 159;
const ID_LEFT: i32 = 160;
const ID_IMPORT: i32 = 170;
const ID_EXPORT: i32 = 171;
/// コントロール数(テンプレートヘッダに記載)
const ITEM_COUNT: u16 = 38;

/// 左下のインポート・エクスポートのボタンの幅と、間隔(ダイアログ単位)
const EXCHANGE_BUTTON_W: i16 = 80;
const EXCHANGE_BUTTON_GAP: i16 = 4;

/// 「...」・「▼」のボタンの文字
const BROWSE_TEXT: &str = "...";
const MENU_TEXT: &str = "\u{25BC}";

// ツリービューのスタイル・クラス名(windows crate の型でラップされているため数値で定義)
const TVS_HASBUTTONS: u32 = 0x0001;
const TVS_HASLINES: u32 = 0x0002;
const TVS_LINESATROOT: u32 = 0x0004;
const TVS_DISABLEDRAGDROP: u32 = 0x0010;
const TVS_SHOWSELALWAYS: u32 = 0x0020;
const CLASS_TREEVIEW: &str = crate::dlgtemplate::TREEVIEW_CLASS;
const TVE_EXPAND_ACTION: usize = 2;

/// ダイアログの大きさ(ダイアログ単位)
const DLG_W: i16 = 430;
const DLG_H: i16 = 268;

fn build_template(spec: &FileTreeDialogSpec) -> Vec<u16> {
    let l = &spec.labels;
    let mut t = Template::dialog(&spec.title, ITEM_COUNT, (DLG_W, DLG_H));
    let btn = |t: &mut Template, place, id, text: &str| {
        t.item(WS_TABSTOP | BS_PUSHBUTTON, place, id, CLASS_BUTTON, text);
    };
    t.item(
        0,
        (DLG_MARGIN, DLG_MARGIN, 416, 9),
        ID_SOURCE,
        CLASS_STATIC,
        &spec.source,
    );
    t.item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (DLG_MARGIN, 20, 250, 10),
        ID_LOAD_FOLDER_FILES,
        CLASS_BUTTON,
        &l.load_folder_files,
    );
    t.item(
        0,
        (DLG_MARGIN, 37, 92, 9),
        ID_DEFAULT_LABEL,
        CLASS_STATIC,
        &l.default_file,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (100, 34, 233, 12),
        ID_DEFAULT_FILE,
        CLASS_EDIT,
        "",
    );
    btn(&mut t, (336, 34, 16, 12), ID_BROWSE_DEFAULT, BROWSE_TEXT);
    btn(&mut t, (355, 34, 68, 12), ID_LOAD, &l.load);
    t.item(
        WS_TABSTOP
            | WS_BORDER
            | TVS_HASBUTTONS
            | TVS_HASLINES
            | TVS_LINESATROOT
            | TVS_SHOWSELALWAYS
            | TVS_DISABLEDRAGDROP,
        (DLG_MARGIN, 54, 150, 184),
        ID_TREE,
        CLASS_TREEVIEW,
        "",
    );
    // 種類(3 つのラジオを続けて作る。矢印キーで行き来できるように)
    t.item(
        BS_GROUPBOX,
        (164, 52, 259, 26),
        ID_KIND_GROUP,
        CLASS_BUTTON,
        &l.kind,
    );
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTORADIOBUTTON,
        (170, 63, 92, 10),
        ID_KIND_GREP,
        CLASS_BUTTON,
        &l.kind_grep,
    );
    t.item(
        BS_AUTORADIOBUTTON,
        (266, 63, 54, 10),
        ID_KIND_FILE,
        CLASS_BUTTON,
        &l.kind_file,
    );
    t.item(
        BS_AUTORADIOBUTTON,
        (322, 63, 98, 10),
        ID_KIND_FOLDER,
        CLASS_BUTTON,
        &l.kind_group,
    );
    t.item(
        WS_GROUP,
        (164, 83, 100, 9),
        ID_PATH_LABEL,
        CLASS_STATIC,
        &l.path,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (164, 93, 211, 12),
        ID_PATH,
        CLASS_EDIT,
        "",
    );
    btn(&mut t, (378, 93, 20, 12), ID_BROWSE_PATH, BROWSE_TEXT);
    btn(&mut t, (401, 93, 22, 12), ID_PATH_MENU, MENU_TEXT);
    t.item(
        0,
        (164, 109, 100, 9),
        ID_LABEL_LABEL,
        CLASS_STATIC,
        &l.label,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (164, 119, 259, 12),
        ID_LABEL,
        CLASS_EDIT,
        "",
    );
    t.item(
        0,
        (164, 135, 100, 9),
        ID_FILES_LABEL,
        CLASS_STATIC,
        &l.files,
    );
    t.item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (164, 145, 259, 12),
        ID_FILES,
        CLASS_EDIT,
        "",
    );
    // 除く属性
    t.item(
        BS_GROUPBOX,
        (164, 162, 259, 26),
        ID_EXCLUDE_GROUP,
        CLASS_BUTTON,
        &l.exclude,
    );
    t.item(
        WS_GROUP | WS_TABSTOP | BS_AUTOCHECKBOX,
        (170, 173, 82, 10),
        ID_HIDDEN,
        CLASS_BUTTON,
        &l.attr_hidden,
    );
    t.item(
        BS_AUTOCHECKBOX,
        (256, 173, 82, 10),
        ID_READ_ONLY,
        CLASS_BUTTON,
        &l.attr_read_only,
    );
    t.item(
        BS_AUTOCHECKBOX,
        (342, 173, 78, 10),
        ID_SYSTEM,
        CLASS_BUTTON,
        &l.attr_system,
    );
    // 操作のボタン(3 列 × 3 行と、最後の行)
    let cols = [164i16, 252, 340];
    let rows = [194i16, 210, 226];
    let grid = [
        (ID_INSERT_ABOVE, &l.insert_above),
        (ID_INSERT_BELOW, &l.insert_below),
        (ID_APPEND, &l.append),
        (ID_UPDATE, &l.update),
        (ID_DELETE, &l.delete),
        (ID_INSERT_FILES, &l.insert_files),
    ];
    for (n, (id, text)) in grid.into_iter().enumerate() {
        btn(&mut t, (cols[n % 3], rows[n / 3], 83, 13), id, text);
    }
    btn(
        &mut t,
        (164, rows[2], 100, 13),
        ID_REPLACE_PATHS,
        &l.replace_paths,
    );
    for (n, (id, text)) in [
        (ID_UP, &l.up),
        (ID_DOWN, &l.down),
        (ID_RIGHT, &l.right),
        (ID_LEFT, &l.left),
    ]
    .into_iter()
    .enumerate()
    {
        btn(&mut t, (270 + 38 * n as i16, rows[2], 34, 13), id, text);
    }
    for (n, (id, text)) in [
        (ID_IMPORT, &spec.exchange.import_button),
        (ID_EXPORT, &spec.exchange.export_button),
    ]
    .into_iter()
    .enumerate()
    {
        let x = DLG_MARGIN + n as i16 * (EXCHANGE_BUTTON_W + EXCHANGE_BUTTON_GAP);
        btn(&mut t, (x, 248, EXCHANGE_BUTTON_W, BUTTON_H), id, text);
    }
    t.item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (317, 248, BUTTON_W, BUTTON_H),
        IDOK.0,
        CLASS_BUTTON,
        &l.ok,
    );
    t.item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (373, 248, BUTTON_W, BUTTON_H),
        IDCANCEL.0,
        CLASS_BUTTON,
        &l.cancel,
    );
    t.0
}

/// ダイアログプロシージャに渡す状態。別メッセージから再入されても壊れないよう、可変箇所は `Cell`・`RefCell` にする
struct State<'a> {
    spec: &'a FileTreeDialogSpec,
    handlers: FileTreeHandlers<'a>,
    items: RefCell<Vec<FileTreeItem>>,
    selected: Cell<Option<usize>>,
    /// ツリー再構築中フラグ(選択変更通知を無視する)
    busy: Cell<bool>,
    outcome: RefCell<Option<FileTreeDialogValues>>,
}

fn dlg_item(hdlg: HWND, id: i32) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), id) }.unwrap_or_default()
}

/// ツリーを `items` から再構築し、`select` の項目を選択する(None なら選択解除)。右側の編集欄も同期する
fn rebuild(hdlg: HWND, state: &State, select: Option<usize>) {
    let tree = dlg_item(hdlg, ID_TREE);
    let items = state.items.borrow().clone();
    state.busy.set(true);
    send(
        tree,
        windows::Win32::UI::WindowsAndMessaging::WM_SETREDRAW,
        0,
        0,
    );
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let mut handles = Vec::with_capacity(items.len());
    // 深さごとの、親のハンドルと、直前の兄弟のハンドル
    let mut parents = vec![TVI_ROOT];
    let mut prev_at = vec![TVI_FIRST];
    for (i, item) in items.iter().enumerate() {
        let depth = item.depth.min(parents.len() - 1);
        parents.truncate(depth + 1);
        prev_at.truncate(depth + 1);
        let h = insert_tree_item(
            tree,
            parents[depth],
            prev_at[depth],
            item.caption(),
            i as isize,
        );
        prev_at[depth] = h;
        handles.push(h);
        parents.push(h);
        prev_at.push(TVI_FIRST);
    }
    for (item, h) in items.iter().zip(&handles) {
        if item.kind == FileTreeKind::Group {
            send(tree, TVM_EXPAND, TVE_EXPAND_ACTION, *h);
        }
    }
    let target = select.filter(|&i| i < handles.len());
    if let Some(i) = target {
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, handles[i]);
        send(tree, TVM_ENSUREVISIBLE, 0, handles[i]);
    } else {
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, 0);
    }
    send(
        tree,
        windows::Win32::UI::WindowsAndMessaging::WM_SETREDRAW,
        1,
        0,
    );
    // SAFETY: tree はこのダイアログのコントロール
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(tree), None, true);
    }
    state.selected.set(target);
    state.busy.set(false);
    if let Some(item) = target.and_then(|i| items.get(i)) {
        fill_fields(hdlg, item);
    }
}

/// 右の欄に、項目の値を入れる
fn fill_fields(hdlg: HWND, item: &FileTreeItem) {
    set_check(hdlg, ID_KIND_GREP, item.kind == FileTreeKind::Grep);
    set_check(hdlg, ID_KIND_FILE, item.kind == FileTreeKind::File);
    set_check(hdlg, ID_KIND_FOLDER, item.kind == FileTreeKind::Group);
    set_text(hdlg, ID_PATH, &item.path);
    set_text(hdlg, ID_LABEL, &item.label);
    set_text(hdlg, ID_FILES, &item.files);
    set_check(hdlg, ID_HIDDEN, item.exclude.hidden);
    set_check(hdlg, ID_READ_ONLY, item.exclude.read_only);
    set_check(hdlg, ID_SYSTEM, item.exclude.system);
    apply_enable(hdlg);
}

/// 右の欄の値から、項目を作る(深さは、挿入・更新する操作が決める)
fn read_fields(hdlg: HWND) -> FileTreeItem {
    let kind = if is_checked(hdlg, ID_KIND_FILE) {
        FileTreeKind::File
    } else if is_checked(hdlg, ID_KIND_FOLDER) {
        FileTreeKind::Group
    } else {
        FileTreeKind::Grep
    };
    FileTreeItem {
        kind,
        depth: 0,
        exclude: FileAttrs {
            hidden: is_checked(hdlg, ID_HIDDEN),
            read_only: is_checked(hdlg, ID_READ_ONLY),
            system: is_checked(hdlg, ID_SYSTEM),
        },
        path: get_text(hdlg, ID_PATH).trim().to_string(),
        label: get_text(hdlg, ID_LABEL).trim().to_string(),
        files: get_text(hdlg, ID_FILES).trim().to_string(),
    }
}

/// 有効・無効の切り替え: グループフォルダーにはファイル・除外属性・パスの「...」「▼」は不要
/// (グループフォルダーのパスは、ラベル未指定時にツリーへ表示する名前としてのみ使用する)
fn apply_enable(hdlg: HWND) {
    let group = is_checked(hdlg, ID_KIND_FOLDER);
    let grep = is_checked(hdlg, ID_KIND_GREP);
    enable(hdlg, ID_FILES, grep);
    for id in [ID_HIDDEN, ID_READ_ONLY, ID_SYSTEM] {
        enable(hdlg, id, grep);
    }
    for id in [ID_BROWSE_PATH, ID_PATH_MENU] {
        enable(hdlg, id, !group);
    }
}

/// 通知・確認ダイアログの種類
#[derive(Clone, Copy, PartialEq, Eq)]
enum Notify {
    /// 「はい」「いいえ」で尋ねる
    Question,
    Warning,
    Information,
}

fn message(hdlg: HWND, state: &State, text: &str, kind: Notify) -> bool {
    let (text_w, title_w) = (to_wide(text), to_wide(&state.spec.title));
    let flags = match kind {
        Notify::Question => MB_YESNO | MB_ICONQUESTION,
        Notify::Warning => MB_OK | MB_ICONWARNING,
        Notify::Information => MB_OK | MB_ICONINFORMATION,
    };
    // SAFETY: 文字列は NUL 終端で呼び出し中のみ有効。オーナーは処理中のダイアログ
    let answer = unsafe {
        MessageBoxW(
            Some(hdlg),
            PCWSTR(text_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            flags,
        )
    };
    answer == IDYES
}

fn owner_of(hdlg: HWND) -> NativeWindow {
    NativeWindow(hdlg.0 as isize)
}

/// 既定の設定ファイルの「...」: 「開く」のダイアログを出し、選んだファイルを欄に入れる
fn browse_default(hdlg: HWND, state: &State) {
    let current = get_text(hdlg, ID_DEFAULT_FILE);
    let folder = PathBuf::from(current.trim())
        .parent()
        .filter(|p| p.is_dir())
        .map(PathBuf::from)
        .or_else(|| state.spec.browse_default_folder.clone());
    let spec = DialogSpec {
        title: state.spec.browse_default_title.clone(),
        filters: state.spec.browse_default_filters.clone(),
        folder,
        ..DialogSpec::default()
    };
    if let Ok(Some(path)) = WinFileDialog.open_file(owner_of(hdlg), &spec) {
        set_text(hdlg, ID_DEFAULT_FILE, &path.display().to_string());
    }
}

/// パスの「...」: ファイルの項目は「開く」のダイアログ、Grep の項目はフォルダーを選ぶダイアログを出して、欄に入れる
fn browse_path(hdlg: HWND, state: &State) {
    let current = get_text(hdlg, ID_PATH);
    let typed = PathBuf::from(current.trim());
    let folder = if typed.is_dir() {
        Some(typed)
    } else {
        typed
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .or_else(|| state.spec.browse_path_folder.clone())
    };
    let spec = DialogSpec {
        title: state.spec.browse_path_title.clone(),
        filters: state.spec.browse_path_filters.clone(),
        folder,
        ..DialogSpec::default()
    };
    let picked = if is_checked(hdlg, ID_KIND_FILE) {
        WinFileDialog.open_file(owner_of(hdlg), &spec)
    } else {
        WinFileDialog.pick_folder(owner_of(hdlg), &spec)
    };
    if let Ok(Some(path)) = picked {
        set_text(hdlg, ID_PATH, &path.display().to_string());
    }
}

/// パスの「▼」: メニューを出し、選んだ書き方をパスの欄に入れる
fn path_menu(hdlg: HWND, state: &State) {
    let items: Vec<PopupItem> = state
        .spec
        .path_menu
        .iter()
        .map(|(label, _)| PopupItem::new(label.clone(), false))
        .collect();
    let mut rc = RECT::default();
    // SAFETY: ボタンは、このダイアログの部品
    if unsafe { GetWindowRect(dlg_item(hdlg, ID_PATH_MENU), &raw mut rc) }.is_err() {
        return;
    }
    let at = POINT {
        x: rc.left,
        y: rc.bottom,
    };
    // SAFETY: hdlg は処理中のダイアログ
    let dpi = unsafe { GetDpiForWindow(hdlg) };
    let Ok(Some(index)) = crate::popup::track_popup(hdlg, dpi, &items, at) else {
        return;
    };
    if let Some((_, text)) = state.spec.path_menu.get(index) {
        set_text(hdlg, ID_PATH, text);
    }
}

/// 「読み込み」: 既定の設定ファイルの項目でツリーを置き換える(読み込み失敗時は警告を表示)
fn load_file(hdlg: HWND, state: &State) {
    let name = get_text(hdlg, ID_DEFAULT_FILE);
    match (state.handlers.load)(name.trim()) {
        Ok(items) => replace_items(hdlg, state, items),
        Err(text) => {
            message(hdlg, state, &text, Notify::Warning);
        }
    }
}

/// ツリーの項目を `items` に置き換えて先頭を選択する
fn replace_items(hdlg: HWND, state: &State, items: Vec<FileTreeItem>) {
    *state.items.borrow_mut() = items;
    let select = (!state.items.borrow().is_empty()).then_some(0);
    rebuild(hdlg, state, select);
}

/// 「インポート」: 選択ファイルの項目でツリーを置き換える(上部 2 項目の設定は変更しない)
fn import_items(hdlg: HWND, state: &State) {
    let files = state.handlers.files;
    let Some(path) = choose_import_file(hdlg, &state.spec.exchange.file, files) else {
        return;
    };
    match (state.handlers.import)(&path) {
        Ok((items, notice)) => {
            replace_items(hdlg, state, items);
            if let Some(text) = notice {
                message(hdlg, state, &text, Notify::Information);
            }
        }
        Err(text) => {
            message(hdlg, state, &text, Notify::Warning);
        }
    }
}

/// 「エクスポート」: 現在のツリー項目を選択ファイルへ書き出す
fn export_items(hdlg: HWND, state: &State) {
    let files = state.handlers.files;
    let Some(chosen) = choose_export_file(hdlg, &state.spec.exchange.file, files) else {
        return;
    };
    let text = match chosen {
        Ok(path) => {
            // 通知表示中に借用を保持しないよう、クローンを渡す
            let items = state.items.borrow().clone();
            (state.handlers.export)(&items, &path)
        }
        Err(refusal) => Some(refusal),
    };
    if let Some(text) = text {
        message(hdlg, state, &text, Notify::Warning);
    }
}

/// 「ファイルを挿入」: 「開く」ダイアログで複数ファイルを選び、選択項目の下へファイル項目として追加する
fn do_insert_files(hdlg: HWND, state: &State) {
    let spec = DialogSpec {
        title: state.spec.insert_files_title.clone(),
        filters: state.spec.browse_path_filters.clone(),
        folder: state.spec.browse_path_folder.clone(),
        ..DialogSpec::default()
    };
    let Ok(Some(found)) = WinFileDialog.open_files_with(owner_of(hdlg), &spec) else {
        return;
    };
    let paths: Vec<String> = found
        .paths
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let first = insert_files(&mut state.items.borrow_mut(), state.selected.get(), &paths);
    if first.is_some() {
        rebuild(hdlg, state, first);
    }
}

/// 「パスの一括置換」: 置換前・置換後を 1 つずつ尋ね、すべての項目のパスの文字を置き換える
fn do_replace_paths(hdlg: HWND, state: &State) {
    let ask = |label: &str| -> Option<String> {
        let spec = NameDialogSpec {
            title: state.spec.replace_title.clone(),
            label: label.to_string(),
            initial: String::new(),
            ok_text: state.spec.replace_ok.clone(),
            cancel_text: state.spec.labels.cancel.clone(),
        };
        WinNameDialog
            .show_name(owner_of(hdlg), &spec, &|_| None)
            .ok()
            .flatten()
    };
    let Some(from) = ask(&state.spec.replace_from_label) else {
        return;
    };
    if from.is_empty() {
        return;
    }
    let Some(to) = ask(&state.spec.replace_to_label) else {
        return;
    };
    let changed = replace_paths(&mut state.items.borrow_mut(), &from, &to);
    if changed > 0 {
        rebuild(hdlg, state, state.selected.get());
    }
}

/// 操作のボタン(挿入・更新・削除・並べ替え・深さ)
fn operate(hdlg: HWND, state: &State, id: i32) {
    let selected = state.selected.get();
    match id {
        ID_INSERT_ABOVE | ID_INSERT_BELOW | ID_APPEND => {
            let item = read_fields(hdlg);
            let at = {
                let mut items = state.items.borrow_mut();
                match id {
                    ID_INSERT_ABOVE => insert_above(&mut items, selected, item),
                    ID_INSERT_BELOW => insert_below(&mut items, selected, item),
                    _ => ops::append(&mut items, item),
                }
            };
            rebuild(hdlg, state, Some(at));
        }
        ID_UPDATE => {
            let Some(idx) = selected else { return };
            let item = read_fields(hdlg);
            let result = update(&mut state.items.borrow_mut(), idx, item);
            match result {
                Ok(()) => rebuild(hdlg, state, Some(idx)),
                Err(FileTreeEditError::GroupMismatch) => {
                    message(hdlg, state, &state.spec.group_mismatch, Notify::Warning);
                }
            }
        }
        ID_DELETE => {
            let Some(idx) = selected else { return };
            let next = delete(&mut state.items.borrow_mut(), idx);
            rebuild(hdlg, state, next);
        }
        ID_UP | ID_DOWN | ID_RIGHT | ID_LEFT => {
            let Some(idx) = selected else { return };
            let moved = {
                let mut items = state.items.borrow_mut();
                match id {
                    ID_UP => move_up(&mut items, idx),
                    ID_DOWN => move_down(&mut items, idx),
                    ID_RIGHT => indent(&mut items, idx).then_some(idx),
                    _ => outdent(&mut items, idx),
                }
            };
            if let Some(at) = moved {
                rebuild(hdlg, state, Some(at));
            }
        }
        _ => {}
    }
}

/// OK: 値を読み、項目の数に上限があって超えていれば尋ねる(「いいえ」なら開いたまま)。上限を超えた分は捨てる
fn accept(hdlg: HWND, state: &State) {
    let mut items = state.items.borrow().clone();
    if let Some((max, question)) = &state.spec.limit
        && items.len() > *max
    {
        if !message(hdlg, state, question, Notify::Question) {
            return;
        }
        items.truncate(*max);
    }
    *state.outcome.borrow_mut() = Some(FileTreeDialogValues {
        load_folder_files: is_checked(hdlg, ID_LOAD_FOLDER_FILES),
        default_file: get_text(hdlg, ID_DEFAULT_FILE).trim().to_string(),
        items,
    });
    // SAFETY: いま処理しているダイアログを閉じる
    let _ = unsafe { EndDialog(hdlg, 1) };
}

fn init(hdlg: HWND, state: &State) {
    let v = &state.spec.values;
    set_check(hdlg, ID_LOAD_FOLDER_FILES, v.load_folder_files);
    set_text(hdlg, ID_DEFAULT_FILE, &v.default_file);
    set_check(hdlg, ID_KIND_GREP, true);
    state.items.borrow_mut().clone_from(&v.items);
    let select = (!v.items.is_empty()).then_some(0);
    rebuild(hdlg, state, select);
    apply_enable(hdlg);
}

/// ツリーの選択変更通知: 選択項目の値を右側の編集欄へ反映する
fn on_notify(hdlg: HWND, state: &State, lparam: LPARAM) {
    // SAFETY: WM_NOTIFY の lParam は NMHDR(を先頭に持つ構造体)を指す
    let hdr = unsafe { &*(lparam.0 as *const windows::Win32::UI::Controls::NMHDR) };
    if hdr.code != TVN_SELCHANGEDW || state.busy.get() {
        return;
    }
    // SAFETY: この通知の lParam は NMTREEVIEWW
    let nm = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
    let Ok(idx) = usize::try_from(nm.itemNew.lParam.0) else {
        return;
    };
    let item = state.items.borrow().get(idx).cloned();
    if let Some(item) = item {
        state.selected.set(Some(idx));
        fill_fields(hdlg, &item);
    }
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `State` を保存している。
    // ダイアログが閉じるまで、呼び出し側の `State` は有効(読み取り専用参照。可変箇所は `Cell`・`RefCell`)
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            let state = &*(lparam.0 as *const State);
            init(hdlg, state);
            crate::darkdlg::init_dialog(hdlg);
            // 1 を返すと既定のフォーカス(最初の TABSTOP のコントロール)になる
            return 1;
        }
        // ダークモードメニュー(パスの「▼」)の項目計測・描画通知
        if matches!(msg, WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR)
            && let Some(result) = crate::darkmenu::handle_message(hdlg, msg, wparam, lparam)
        {
            // ダイアログプロシージャの戻り値は処理済みフラグのみのため、実際の戻り値は `DWLP_MSGRESULT` に格納する
            crate::lvutil::set_msg_result(hdlg, result.0);
            return 1;
        }
        let ptr = GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *const State;
        if ptr.is_null() {
            return 0;
        }
        let state = &*ptr;
        if msg == WM_NOTIFY {
            on_notify(hdlg, state, lparam);
            return 0;
        }
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if code == BN_CLICKED {
                match id {
                    ID_KIND_GREP | ID_KIND_FILE | ID_KIND_FOLDER => apply_enable(hdlg),
                    ID_BROWSE_DEFAULT => browse_default(hdlg, state),
                    ID_BROWSE_PATH => browse_path(hdlg, state),
                    ID_PATH_MENU => path_menu(hdlg, state),
                    ID_LOAD => load_file(hdlg, state),
                    ID_IMPORT => import_items(hdlg, state),
                    ID_EXPORT => export_items(hdlg, state),
                    ID_INSERT_FILES => do_insert_files(hdlg, state),
                    ID_REPLACE_PATHS => do_replace_paths(hdlg, state),
                    ID_INSERT_ABOVE | ID_INSERT_BELOW | ID_APPEND | ID_UPDATE | ID_DELETE
                    | ID_UP | ID_DOWN | ID_RIGHT | ID_LEFT => operate(hdlg, state, id),
                    _ => {}
                }
            }
            if id == IDOK.0 {
                accept(hdlg, state);
                return 1;
            }
            if id == IDCANCEL.0 {
                let _ = EndDialog(hdlg, 0);
                return 1;
            }
            return isize::from(code == BN_CLICKED);
        }
    }
    0
}

impl FileTreeDialog for WinFileTreeDialog {
    fn show_file_tree(
        &self,
        owner: NativeWindow,
        spec: &FileTreeDialogSpec,
        handlers: FileTreeHandlers<'_>,
    ) -> Result<Option<FileTreeDialogValues>> {
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES | ICC_TREEVIEW_CLASSES,
        };
        // SAFETY: init は有効な構造体
        let _ = unsafe { InitCommonControlsEx(&raw const init) };
        let template = build_template(spec);
        let state = State {
            spec,
            handlers,
            items: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            busy: Cell::new(false),
            outcome: RefCell::new(None),
        };
        show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw const state as isize),
        )?;
        Ok(state.outcome.into_inner())
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/file_tree_dialog/tests.rs"]
mod tests;
