//! 設定ダイアログ「メインメニュー」ページのツリー編集コントロール。
//! 左に種別・機能一覧、右にメニューツリー、下部に名前・アクセスキー欄と 4 行の編集ボタンを配置する。
//! データコピーと仕様は `reppuu_platform::MainMenuPageModel` API 側にあり、ここは UI 構築と操作の中継のみを担う。
//! 機能は現在の種別での一覧インデックス、ツリー要素は上から数えた通し番号で受け渡す。ツリー項目の `lParam` もその番号。

use std::cell::{Cell, RefCell};

use reppuu_platform::{MainMenuButton, MainMenuPageModel, MainMenuPageTexts, MainMenuRow};
use windows::Win32::UI::Controls::{
    EM_GETSEL, HTREEITEM, TVE_EXPAND, TVGN_CARET, TVGN_FIRSTVISIBLE, TVIF_TEXT, TVIS_EXPANDED,
    TVITEMW, TVM_DELETEITEM, TVM_ENSUREVISIBLE, TVM_EXPAND, TVM_GETITEMSTATE, TVM_GETNEXTITEM,
    TVM_SELECTITEM, TVM_SETITEMW, TVN_KEYDOWN, TVN_SELCHANGEDW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_F2;
use windows::core::PWSTR;

use super::listparts::{
    BUTTON_ROW_GAP, COLUMN_GAP, FunctionColumn, LEFT_COLUMN_W, RowList, add_list_columns,
    export_file, import_file, push_button_row, push_function_column, row_list_notify, set_rows,
};
use super::menus::{ACCESS_EDIT_W, EN_CHANGE};
use super::parts::{BN_CLICKED, CBN_SELCHANGE, Ctx, K_MAIN, enable_button, pid};
use super::*;
use crate::dlgtemplate::TREEVIEW_CLASS;
use crate::lvutil::{self, VK_DELETE_KEY, send};
use crate::outline_window::{
    TREE_STYLE, TVI_ROOT, clear_tree_selection, insert_tree_item, tree_selected,
};

// コントロールの役割 ID(`k`)。0(`K_MAIN`)はメニューツリー
const K_CATEGORY: i32 = 1;
const K_FUNCTION: i32 = 2;
const K_NAME: i32 = 3;
const K_ACCESS: i32 = 4;
const K_INSERT_BEFORE: i32 = 5;
const K_INSERT_AFTER: i32 = 6;
const K_APPEND: i32 = 7;
const K_SEPARATOR: i32 = 8;
const K_SUBMENU: i32 = 9;
const K_DELETE: i32 = 10;
const K_UP: i32 = 11;
const K_DOWN: i32 = 12;
const K_LEVEL_UP: i32 = 13;
const K_LEVEL_DOWN: i32 = 14;
const K_EXPAND: i32 = 15;
const K_COLLAPSE: i32 = 16;
const K_CHECK: i32 = 17;
const K_CLEAR: i32 = 18;
const K_RESET: i32 = 19;
const K_L_CATEGORY: i32 = 20;
const K_L_FUNCTION: i32 = 21;
const K_L_TREE: i32 = 22;
const K_L_NAME: i32 = 23;
const K_L_ACCESS: i32 = 24;
const K_IMPORT: i32 = 25;
const K_EXPORT: i32 = 26;

/// 入力欄通知: フォーカス喪失
const EN_KILLFOCUS: u32 = 0x0200;
/// ツリー項目の末尾挿入フラグ(`TVI_LAST`)
const TVI_LAST: isize = -0xFFFE;
/// ツリー項目の折りたたみ操作(`TVE_COLLAPSE`)
const TVE_COLLAPSE: usize = 1;

/// 編集ボタンの役割 ID と操作種別の対応
const EDIT_BUTTONS: [(i32, MainMenuButton); 11] = [
    (K_INSERT_BEFORE, MainMenuButton::InsertBefore),
    (K_INSERT_AFTER, MainMenuButton::InsertAfter),
    (K_APPEND, MainMenuButton::Append),
    (K_SEPARATOR, MainMenuButton::Separator),
    (K_SUBMENU, MainMenuButton::Submenu),
    (K_DELETE, MainMenuButton::Delete),
    (K_UP, MainMenuButton::Up),
    (K_DOWN, MainMenuButton::Down),
    (K_LEVEL_UP, MainMenuButton::LevelUp),
    (K_LEVEL_DOWN, MainMenuButton::LevelDown),
    (K_CLEAR, MainMenuButton::Clear),
];

/// 一括で有効・無効を切り替えるコントロール(入力欄とボタンは選択状態から個別に決定する)
const SWITCHED: [i32; 6] = [
    K_MAIN,
    K_CATEGORY,
    K_FUNCTION,
    K_L_CATEGORY,
    K_L_FUNCTION,
    K_L_TREE,
];

/// 一覧とツリーの下端までの高さ(ダイアログ単位)
const LIST_BOTTOM: i16 = 150;

/// 一覧の列の幅の割合(%)
const LIST_COLUMNS: [u8; 1] = [100];

/// コントロール状態。ウィンドウメッセージ送信中は借用を保持しない
#[derive(Default)]
pub(super) struct MainMenuPart {
    category: Cell<usize>,
    functions: RefCell<RowList>,
    /// ツリー項目のハンドル(要素番号順)
    handles: RefCell<Vec<isize>>,
    selected: Cell<Option<usize>>,
    /// 名前欄の編集開始前の名前
    before: RefCell<String>,
    on: Cell<bool>,
    /// 欄・ツリーをプログラム側から更新中(変更通知・選択変更通知を無視する)
    busy: Cell<bool>,
}

/// 通知抑制フラグを立てて `f` を実行する。入れ子でも内側の終了でフラグは解除されない
fn quietly<R>(p: &MainMenuPart, f: impl FnOnce() -> R) -> R {
    let was = p.busy.replace(true);
    let result = f();
    p.busy.set(was);
    result
}

/// コントロールのテンプレート項目と高さを作成する。`(fx, y)` は左上、`fw` は幅
pub(super) fn make(
    m: Measure,
    texts: &MainMenuPageTexts,
    ordinal: usize,
    (fx, y): (i16, i16),
    fw: i16,
) -> (Vec<ItemDef>, i16) {
    let id = |k: i32| pid(ordinal, k);
    let label =
        |rect, k: i32, text: &str| item(SS_LEFT, rect, id(k), Class::Atom(CLASS_STATIC), text);
    let edit = |rect, k: i32| {
        item(
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
            rect,
            id(k),
            Class::Atom(CLASS_EDIT),
            "",
        )
    };
    let right_x = fx + LEFT_COLUMN_W + COLUMN_GAP;
    let right_w = fw - LEFT_COLUMN_W - COLUMN_GAP;
    let list_bottom = y + LIST_BOTTOM;
    let mut v: Vec<ItemDef> = Vec::new();
    // 左: 種別の選択・機能の一覧
    push_function_column(
        &mut v,
        m,
        ordinal,
        &FunctionColumn {
            category_label: K_L_CATEGORY,
            category: K_CATEGORY,
            function_label: K_L_FUNCTION,
            function: K_FUNCTION,
        },
        (&texts.category_label, &texts.function_label),
        (fx, y),
        list_bottom,
    );
    // 右: メニューツリー
    v.push(label(
        (right_x, y + 3, right_w, LABEL_H),
        K_L_TREE,
        &texts.tree_label,
    ));
    let tree_y = y + CHOICE_ROW_H;
    v.push(item(
        WS_TABSTOP | WS_BORDER | TREE_STYLE,
        (right_x, tree_y, right_w, list_bottom - tree_y),
        id(K_MAIN),
        Class::Name(TREEVIEW_CLASS),
        "",
    ));
    // 下: 名前とアクセスキーの欄
    let mut row_y = list_bottom + BUTTON_ROW_GAP;
    let name_w = m(&texts.name_label) + LABEL_GAP;
    let access_w = m(&texts.access_label) + LABEL_GAP;
    let access_x = fx + fw - ACCESS_EDIT_W - access_w;
    v.push(label(
        (fx, row_y + 3, name_w, LABEL_H),
        K_L_NAME,
        &texts.name_label,
    ));
    v.push(edit(
        (
            fx + name_w,
            row_y,
            access_x - COLUMN_GAP - fx - name_w,
            BUTTON_H,
        ),
        K_NAME,
    ));
    v.push(label(
        (access_x, row_y + 3, access_w, LABEL_H),
        K_L_ACCESS,
        &texts.access_label,
    ));
    v.push(edit(
        (access_x + access_w, row_y, ACCESS_EDIT_W, BUTTON_H),
        K_ACCESS,
    ));
    // ボタン 4 行
    let rows: [&[(i32, &String)]; 4] = [
        &[
            (K_INSERT_BEFORE, &texts.insert_before_button),
            (K_INSERT_AFTER, &texts.insert_after_button),
            (K_APPEND, &texts.append_button),
            (K_SEPARATOR, &texts.separator_button),
        ],
        &[
            (K_SUBMENU, &texts.submenu_button),
            (K_DELETE, &texts.delete_button),
            (K_UP, &texts.up_button),
            (K_DOWN, &texts.down_button),
        ],
        &[
            (K_LEVEL_UP, &texts.level_up_button),
            (K_LEVEL_DOWN, &texts.level_down_button),
            (K_EXPAND, &texts.expand_button),
            (K_COLLAPSE, &texts.collapse_button),
        ],
        &[
            (K_CHECK, &texts.check_button),
            (K_CLEAR, &texts.clear_button),
            (K_RESET, &texts.reset_button),
            (K_IMPORT, &texts.import_button),
            (K_EXPORT, &texts.export_button),
        ],
    ];
    for buttons in rows {
        row_y += CHOICE_ROW_H;
        push_button_row(&mut v, m, ordinal, (fx, row_y), fw, buttons.iter().copied());
    }
    (v, row_y + BUTTON_H - y)
}

/// コントロール初期化: 一覧の列・入力上限・種別選択肢・一覧とツリー内容を設定する
pub(super) fn init(cx: &Ctx, p: &MainMenuPart, texts: &MainMenuPageTexts) {
    add_list_columns(cx.c(K_FUNCTION), &[&texts.function_column], &LIST_COLUMNS);
    p.on.set(true);
    let Some(model) = cx.main_menu else {
        set_enabled(cx, p, false);
        return;
    };
    // SAFETY: 入力欄はテンプレートで作ってある
    unsafe {
        SendDlgItemMessageW(
            cx.page,
            cx.id(K_NAME),
            EM_LIMITTEXT,
            WPARAM(model.name_max()),
            LPARAM(0),
        );
        SendDlgItemMessageW(cx.page, cx.id(K_ACCESS), EM_LIMITTEXT, WPARAM(1), LPARAM(0));
    }
    cx.combo_fill(K_CATEGORY, &model.categories(), Some(0));
    reload_functions(cx, p, model);
    rebuild(cx, p, model, None);
    show_selected(cx, p, model);
    set_enabled(cx, p, true);
}

/// 有効・無効を適用する(`on` が false なら全コントロールを無効化し、true なら選択状態に合わせる)
pub(super) fn set_enabled(cx: &Ctx, p: &MainMenuPart, on: bool) {
    let on = on && cx.main_menu.is_some();
    p.on.set(on);
    for k in SWITCHED {
        cx.enable(k, on);
    }
    update_controls(cx, p);
}

/// 欄とボタンの使える・使えないを、選びの状態に合わせる
fn update_controls(cx: &Ctx, p: &MainMenuPart) {
    let on = p.on.get();
    let (function, item) = (p.functions.borrow().sel, p.selected.get());
    let model = cx.main_menu;
    let has_name = on && item.is_some_and(|i| model.is_some_and(|m| m.name(i).is_some()));
    let has_access = on && item.is_some_and(|i| model.is_some_and(|m| m.access_key(i).is_some()));
    for (k, can) in [
        (K_NAME, has_name),
        (K_L_NAME, has_name),
        (K_ACCESS, has_access),
        (K_L_ACCESS, has_access),
    ] {
        enable_button(cx, k, can);
    }
    for (k, button) in EDIT_BUTTONS {
        let can =
            on && model.is_some_and(|m| m.can_press(button, p.category.get(), function, item));
        enable_button(cx, k, can);
    }
    let filled = on && !p.handles.borrow().is_empty();
    for k in [K_EXPAND, K_COLLAPSE, K_CHECK, K_EXPORT] {
        enable_button(cx, k, filled);
    }
    for k in [K_RESET, K_IMPORT] {
        enable_button(cx, k, on);
    }
}

/// 機能一覧を現在の種別で再読み込みする(選択は解除)
fn reload_functions(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel) {
    let rows = model
        .functions(p.category.get())
        .into_iter()
        .map(|name| (name, -1))
        .collect();
    set_rows(cx.c(K_FUNCTION), &p.functions, rows, None);
    update_controls(cx, p);
}

/// ツリー項目のうち展開状態のものを返す(要素番号順)
fn open_states(cx: &Ctx, p: &MainMenuPart) -> Vec<bool> {
    let tree = cx.c(K_MAIN);
    let handles = p.handles.borrow().clone();
    handles
        .into_iter()
        .map(|item| {
            let state = send(
                tree,
                TVM_GETITEMSTATE,
                item as usize,
                TVIS_EXPANDED.0 as isize,
            );
            state as u32 & TVIS_EXPANDED.0 != 0
        })
        .collect()
}

/// ツリー項目に `action`(展開・折りたたみ)を適用する
fn expand(tree: HWND, item: isize, action: usize) {
    send(tree, TVM_EXPAND, action, item);
}

/// ツリー項目に `flag`(選択・先頭表示)を適用する
fn select_item(tree: HWND, flag: u32, item: isize) {
    send(tree, TVM_SELECTITEM, flag as usize, item);
}

/// 行 `at` の祖先見出しがすべて展開され、ツリー上で表示されているか
fn is_shown(rows: &[MainMenuRow], at: usize) -> bool {
    let mut depth = rows[at].depth;
    rows[..at]
        .iter()
        .rev()
        .filter(|row| {
            let ancestor = row.depth < depth;
            if ancestor {
                depth = row.depth;
            }
            ancestor
        })
        .all(|row| row.open)
}

/// ツリーを再構築し、`select` 要素を選択して可視領域へスクロールする。展開状態は行データに従う
fn rebuild(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel, select: Option<usize>) {
    quietly(p, || fill_tree(cx, p, model, select));
}

/// `rebuild` の中身
fn fill_tree(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel, select: Option<usize>) {
    let tree = cx.c(K_MAIN);
    let first = send(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE as usize, 0);
    let first = p.handles.borrow().iter().position(|&h| h == first);
    let rows: Vec<MainMenuRow> = model.rows();
    send(tree, WM_SETREDRAW, 0, 0);
    // 選択中の項目を削除するとツリーが次項目へ選択を移すため、先に解除しておく
    clear_tree_selection(tree);
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let mut handles = Vec::with_capacity(rows.len());
    // 深さごとの、直前の項目
    let mut parents: Vec<isize> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        parents.truncate(row.depth);
        let parent = parents.last().copied().unwrap_or(TVI_ROOT);
        let item = insert_tree_item(tree, parent, TVI_LAST, &row.text, i as isize);
        parents.push(item);
        handles.push(item);
    }
    // 子を入れ終えてから開く
    for (row, &item) in rows.iter().zip(&handles) {
        if row.open {
            expand(tree, item, TVE_EXPAND.0 as usize);
        }
    }
    send(tree, WM_SETREDRAW, 1, 0);
    // 先頭に見えていた位置を保つ(閉じた見出しの中になった要素は、開いてしまうので使わない)
    if let Some(i) = first.filter(|&i| i < handles.len() && is_shown(&rows, i)) {
        select_item(tree, TVGN_FIRSTVISIBLE, handles[i]);
    }
    let select = select.filter(|&i| i < handles.len());
    let target = select.map(|i| handles[i]);
    *p.handles.borrow_mut() = handles;
    if let Some(item) = target {
        select_item(tree, TVGN_CARET, item);
        send(tree, TVM_ENSUREVISIBLE, 0, item);
    }
    p.selected.set(select);
    // SAFETY: tree はこのページのツリーコントロール
    unsafe {
        let _ = InvalidateRect(Some(tree), None, true);
    }
}

/// 欄の文字を `text` にする(同じなら何もしない)
fn show_text(cx: &Ctx, k: i32, text: &str) {
    let id = cx.id(k);
    if get_text(cx.page, id) != text {
        set_text(cx.page, id, text);
    }
}

/// 選んだ要素の名前とアクセスキーを欄に出す(持たない要素は空)
fn show_selected(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel) {
    let item = p.selected.get();
    let name = item.and_then(|i| model.name(i)).unwrap_or_default();
    let access = item.and_then(|i| model.access_key(i)).unwrap_or_default();
    quietly(p, || {
        show_text(cx, K_NAME, &name);
        show_text(cx, K_ACCESS, &access);
        *p.before.borrow_mut() = name;
        update_controls(cx, p);
    });
}

/// ツリーの選択状態を再取得し、入力欄とボタンへ反映する
fn sync_selection(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel) {
    p.selected.set(tree_selected(cx.c(K_MAIN)));
    show_selected(cx, p, model);
}

/// 名前の欄へフォーカスを移して、文字を全部選ぶ
fn focus_name(cx: &Ctx) {
    let edit = cx.c(K_NAME);
    // SAFETY: outer はダイアログ、edit はこのページのコントロール
    unsafe {
        SendMessageW(
            cx.outer,
            WM_NEXTDLGCTL,
            Some(WPARAM(edit.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

/// 編集ボタンを押下(ツリーの Delete からも呼ばれる)。削除・全削除時は事前確認する
fn press_edit_button(
    cx: &Ctx,
    p: &MainMenuPart,
    model: &dyn MainMenuPageModel,
    texts: &MainMenuPageTexts,
    button: MainMenuButton,
) {
    let (function, item) = (p.functions.borrow().sel, p.selected.get());
    if !model.can_press(button, p.category.get(), function, item) {
        return;
    }
    let question = match button {
        MainMenuButton::Delete => item.and_then(|i| model.delete_question(i)),
        MainMenuButton::Clear => Some(texts.clear_confirm.clone()),
        _ => None,
    };
    if question.is_some_and(|q| !cx.confirm(&q)) {
        return;
    }
    model.set_open(&open_states(cx, p));
    let Some(select) = model.press(button, p.category.get(), function, item) else {
        return;
    };
    rebuild(cx, p, model, select);
    show_selected(cx, p, model);
    if button == MainMenuButton::Submenu {
        focus_name(cx);
    }
}

/// ツリー項目の表示文字列を現在のモデルに合わせる
fn update_row_text(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel, item: usize) {
    let Some(&handle) = p.handles.borrow().get(item) else {
        return;
    };
    let mut wide = to_wide(&model.row_text(item));
    let tv = TVITEMW {
        mask: TVIF_TEXT,
        hItem: HTREEITEM(handle),
        pszText: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    send(cx.c(K_MAIN), TVM_SETITEMW, 0, &raw const tv as isize);
}

/// 名前欄の変更時: 無効文字を除去し、モデルとツリー行へ反映する
fn name_changed(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel) {
    let Some(item) = p.selected.get() else {
        return;
    };
    let id = cx.id(K_NAME);
    let typed = get_text(cx.page, id);
    let text = model.filter_name(&typed);
    if text != typed {
        // SAFETY: page は処理中のダイアログのページ
        let caret = unsafe {
            (SendDlgItemMessageW(cx.page, id, EM_GETSEL, WPARAM(0), LPARAM(0)).0 & 0xFFFF) as usize
        };
        let removed = typed.encode_utf16().count() - text.encode_utf16().count();
        let caret = caret.saturating_sub(removed);
        quietly(p, || {
            set_text(cx.page, id, &text);
            // SAFETY: 同上
            unsafe {
                SendDlgItemMessageW(
                    cx.page,
                    id,
                    EM_SETSEL,
                    WPARAM(caret),
                    LPARAM(caret as isize),
                );
            }
        });
    }
    let before = p.before.borrow().clone();
    model.set_name(item, &text, &before);
    update_row_text(cx, p, model, item);
}

/// すべて開く・すべて閉じる
fn expand_all(cx: &Ctx, p: &MainMenuPart, model: &dyn MainMenuPageModel, open: bool) {
    let tree = cx.c(K_MAIN);
    let mut handles = p.handles.borrow().clone();
    if open {
        for item in handles {
            expand(tree, item, TVE_EXPAND.0 as usize);
        }
        let selected = send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
        if selected != 0 {
            send(tree, TVM_ENSUREVISIBLE, 0, selected);
        }
    } else {
        // 内側から閉じる
        handles.reverse();
        for item in handles {
            expand(tree, item, TVE_COLLAPSE);
        }
    }
    sync_selection(cx, p, model);
}

/// ボタン・選択・入力欄の通知(`WM_COMMAND`)
pub(super) fn command(cx: &Ctx, p: &MainMenuPart, texts: &MainMenuPageTexts, k: i32, code: u32) {
    let Some(model) = cx.main_menu else {
        return;
    };
    if p.busy.get() {
        return;
    }
    match (k, code) {
        (K_CATEGORY, CBN_SELCHANGE) => {
            let Some(category) = cx.combo_sel(K_CATEGORY) else {
                return;
            };
            p.category.set(category);
            reload_functions(cx, p, model);
        }
        (K_NAME, EN_CHANGE) => name_changed(cx, p, model),
        (K_NAME, EN_KILLFOCUS) => {
            // フォーカスを離れたらモデル上の名前(空の場合は前の名前・既定名)を表示する
            if let Some(name) = p.selected.get().and_then(|i| model.name(i)) {
                quietly(p, || show_text(cx, K_NAME, &name));
                *p.before.borrow_mut() = name;
            }
        }
        (K_ACCESS, EN_CHANGE) => {
            if let Some(item) = p.selected.get() {
                model.set_access_key(item, &get_text(cx.page, cx.id(K_ACCESS)));
                update_row_text(cx, p, model, item);
            }
        }
        (K_EXPAND, BN_CLICKED) => expand_all(cx, p, model, true),
        (K_COLLAPSE, BN_CLICKED) => expand_all(cx, p, model, false),
        (K_CHECK, BN_CLICKED) => cx.inform(&model.check()),
        (K_IMPORT, BN_CLICKED) => {
            if import_file(cx, &texts.file, |path| model.import(path)) {
                // 置き換えたツリーは選択解除して再構築する
                rebuild(cx, p, model, None);
                show_selected(cx, p, model);
            }
        }
        (K_EXPORT, BN_CLICKED) => export_file(cx, &texts.file, |path| model.export(path)),
        (K_RESET, BN_CLICKED) => {
            if cx.confirm(&texts.reset_confirm) {
                model.reset();
                rebuild(cx, p, model, None);
                show_selected(cx, p, model);
            }
        }
        (k, BN_CLICKED) => {
            if let Some((_, button)) = EDIT_BUTTONS.iter().find(|(id, _)| *id == k) {
                press_edit_button(cx, p, model, texts, *button);
            }
        }
        _ => {}
    }
}

/// ツリー・機能一覧の通知(`WM_NOTIFY`)。ツリーの Delete は削除、F2 は名前欄へフォーカス移動
///
/// # Safety
/// `lparam` はツリーまたは機能一覧の通知構造体を指す
pub(super) unsafe fn notify(
    cx: &Ctx,
    p: &MainMenuPart,
    texts: &MainMenuPageTexts,
    (k, code): (i32, u32),
    lparam: LPARAM,
) -> Option<isize> {
    if k == K_FUNCTION {
        // SAFETY: 呼び出し側が保証する
        let (answer, selected) =
            unsafe { row_list_notify(cx.c(K_FUNCTION), &p.functions, code, lparam) };
        if selected {
            update_controls(cx, p);
        }
        return Some(answer);
    }
    let model = cx.main_menu?;
    if k != K_MAIN {
        return None;
    }
    if code == TVN_SELCHANGEDW {
        if !p.busy.get() {
            sync_selection(cx, p, model);
        }
    } else if code == TVN_KEYDOWN && p.on.get() {
        // SAFETY: 呼び出し側が保証する。`NMTVKEYDOWN` のキーの位置は、一覧のキーの通知と同じ
        let key = unsafe { lvutil::key_of(lparam) };
        if key == VK_DELETE_KEY {
            press_edit_button(cx, p, model, texts, MainMenuButton::Delete);
        } else if key == VK_F2.0 && p.selected.get().and_then(|i| model.name(i)).is_some() {
            focus_name(cx);
        }
    }
    Some(0)
}
