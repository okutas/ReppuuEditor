//! 設定ダイアログ「カスタムメニュー」ページ全体の複合コントロール実装。
//! 右にメニュー選択・名前・サブメニューチェック・項目一覧、左に種別・機能一覧、下部に項目編集ボタン・
//! アクセスキー欄・既定に戻す・インポート・エクスポートボタンを配置する。
//! データコピーと仕様は `reppuu_platform::CustomMenusModel` API 側にあり、ここは UI 構築と操作の中継のみを担う。
//! メニューはインデックス、機能は現在の種別での一覧インデックス、項目は項目一覧インデックスで受け渡す。

use std::cell::RefCell;

use reppuu_platform::{CustomMenusModel, CustomMenusTexts, MenuButton};
use windows::Win32::UI::Controls::{
    LVN_GETDISPINFOW, LVN_ITEMCHANGED, LVN_KEYDOWN, LVN_ODFINDITEMW,
};

use super::listparts::{
    BUTTON_ROW_GAP, COLUMN_GAP, FunctionColumn, LEFT_COLUMN_W, RowList, add_list_columns,
    export_file, import_file, list_item, push_button_row, push_function_column, row_list_notify,
    set_rows,
};
use super::parts::{BN_CLICKED, CBN_SELCHANGE, Ctx, K_MAIN, LABEL_ROW_H, enable_button, pid};
use super::*;
use crate::lvutil::{self, VK_DELETE_KEY};

// コントロールの役割 ID(`k`)。0(`K_MAIN`)は機能一覧
const K_MENU: i32 = 1;
const K_NAME: i32 = 2;
const K_SUBMENU: i32 = 3;
const K_CATEGORY: i32 = 4;
const K_ITEMS: i32 = 5;
const K_INSERT: i32 = 6;
const K_APPEND: i32 = 7;
const K_SEPARATOR: i32 = 8;
const K_DELETE: i32 = 9;
const K_UP: i32 = 10;
const K_DOWN: i32 = 11;
const K_ACCESS: i32 = 12;
const K_RESET: i32 = 13;
const K_IMPORT: i32 = 14;
const K_EXPORT: i32 = 15;
const K_L_MENU: i32 = 16;
const K_L_NAME: i32 = 17;
const K_L_CATEGORY: i32 = 18;
const K_L_FUNCTION: i32 = 19;
const K_L_ITEMS: i32 = 20;
const K_L_ACCESS: i32 = 21;

/// 入力欄の通知: 文字が変わった
pub(super) const EN_CHANGE: u32 = NOTIFY_EDIT_CHANGE as u32;

/// 項目編集ボタンの役割 ID と操作種別の対応
const EDIT_BUTTONS: [(i32, MenuButton); 6] = [
    (K_INSERT, MenuButton::Insert),
    (K_APPEND, MenuButton::Append),
    (K_SEPARATOR, MenuButton::Separator),
    (K_DELETE, MenuButton::Delete),
    (K_UP, MenuButton::Up),
    (K_DOWN, MenuButton::Down),
];

/// 一括で有効・無効を切り替えるコントロール(項目編集ボタンとアクセスキー欄は選択状態から個別に決定する)
const SWITCHED: [i32; 14] = [
    K_MAIN,
    K_MENU,
    K_NAME,
    K_SUBMENU,
    K_CATEGORY,
    K_ITEMS,
    K_RESET,
    K_IMPORT,
    K_EXPORT,
    K_L_MENU,
    K_L_NAME,
    K_L_CATEGORY,
    K_L_FUNCTION,
    K_L_ITEMS,
];

// ---- 配置の寸法(ダイアログ単位) ----
/// 項目の一覧の高さ。機能の一覧は、その上の分だけ高い
const MENUS_LIST_H: i16 = 116;
/// アクセスキーの欄の幅
pub(super) const ACCESS_EDIT_W: i16 = 24;

/// 一覧の列の幅の割合(%): 機能の一覧(機能)、項目の一覧(項目・アクセスキー)
const FUNCTION_COLUMNS: [u8; 1] = [100];
const ITEM_COLUMNS: [u8; 2] = [72, 28];

/// コントロール状態。ウィンドウメッセージ送信中も共有されるため、読み書きは短時間の借用で行う
/// (借用中はウィンドウへメッセージを送らないこと)
pub(super) struct MenusPart {
    menu: usize,
    category: usize,
    /// 機能の一覧
    functions: RefCell<RowList>,
    /// 項目の一覧に出している行
    items: Vec<(String, String)>,
    item_sel: Option<usize>,
    /// 一覧・欄を直接入れ替えている間(選びの変化・欄の変化の通知を無視する)
    busy: bool,
    on: bool,
}

impl Default for MenusPart {
    fn default() -> Self {
        Self {
            menu: 0,
            category: 0,
            functions: RefCell::default(),
            items: Vec::new(),
            item_sel: None,
            busy: false,
            on: true,
        }
    }
}

/// コントロールのテンプレート項目と高さを作成する。`(fx, y)` は左上、`fw` は幅
pub(super) fn make(
    m: Measure,
    texts: &CustomMenusTexts,
    ordinal: usize,
    (fx, y): (i16, i16),
    fw: i16,
) -> (Vec<ItemDef>, i16) {
    let id = |k: i32| pid(ordinal, k);
    let label =
        |rect, k: i32, text: &str| item(SS_LEFT, rect, id(k), Class::Atom(CLASS_STATIC), text);
    let combo = |rect, k: i32| {
        item(
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
            rect,
            id(k),
            Class::Atom(CLASS_COMBOBOX),
            "",
        )
    };
    let list = |rect, k: i32| list_item(rect, id(k));
    let right_x = fx + LEFT_COLUMN_W + COLUMN_GAP;
    let right_w = fw - LEFT_COLUMN_W - COLUMN_GAP;
    let head_y = y + 3 * CHOICE_ROW_H - 2;
    let list_y = head_y + LABEL_ROW_H;
    let mut v: Vec<ItemDef> = Vec::new();
    // 右: メニューの選択・名前・サブメニューのチェック
    let right_label_w = m(&texts.menu_label).max(m(&texts.name_label)) + LABEL_GAP;
    v.push(label(
        (right_x, y + 3, right_label_w, LABEL_H),
        K_L_MENU,
        &texts.menu_label,
    ));
    v.push(combo(
        (
            right_x + right_label_w,
            y,
            right_w - right_label_w,
            COMBO_DROP_H,
        ),
        K_MENU,
    ));
    let name_y = y + CHOICE_ROW_H;
    v.push(label(
        (right_x, name_y + 3, right_label_w, LABEL_H),
        K_L_NAME,
        &texts.name_label,
    ));
    v.push(item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (
            right_x + right_label_w,
            name_y,
            right_w - right_label_w,
            BUTTON_H,
        ),
        id(K_NAME),
        Class::Atom(CLASS_EDIT),
        "",
    ));
    v.push(item(
        WS_TABSTOP | BS_AUTOCHECKBOX,
        (right_x, y + 2 * CHOICE_ROW_H, right_w, CHECK_H),
        id(K_SUBMENU),
        Class::Atom(CLASS_BUTTON),
        &texts.submenu_label,
    ));
    // 左: 種別の選択・機能の一覧
    push_function_column(
        &mut v,
        m,
        ordinal,
        &FunctionColumn {
            category_label: K_L_CATEGORY,
            category: K_CATEGORY,
            function_label: K_L_FUNCTION,
            function: K_MAIN,
        },
        (&texts.category_label, &texts.function_label),
        (fx, y),
        list_y + MENUS_LIST_H,
    );
    // 右: 項目の一覧
    v.push(label(
        (right_x, head_y + 1, right_w, LABEL_H),
        K_L_ITEMS,
        &texts.items_label,
    ));
    v.push(list((right_x, list_y, right_w, MENUS_LIST_H), K_ITEMS));
    // 下: 項目を編集するボタン 2 行、アクセスキーの欄、既定に戻す・インポート・エクスポート
    let mut row_y = list_y + MENUS_LIST_H + BUTTON_ROW_GAP;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_INSERT, &texts.insert_button),
            (K_APPEND, &texts.append_button),
            (K_SEPARATOR, &texts.separator_button),
        ],
    );
    row_y += CHOICE_ROW_H;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_DELETE, &texts.delete_button),
            (K_UP, &texts.up_button),
            (K_DOWN, &texts.down_button),
        ],
    );
    row_y += CHOICE_ROW_H + 2;
    let access_w = m(&texts.access_label) + LABEL_GAP;
    v.push(label(
        (fx, row_y + 3, access_w, LABEL_H),
        K_L_ACCESS,
        &texts.access_label,
    ));
    v.push(item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
        (fx + access_w, row_y, ACCESS_EDIT_W, BUTTON_H),
        id(K_ACCESS),
        Class::Atom(CLASS_EDIT),
        "",
    ));
    row_y += CHOICE_ROW_H + BUTTON_ROW_GAP;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_RESET, &texts.reset_button),
            (K_IMPORT, &texts.import_button),
            (K_EXPORT, &texts.export_button),
        ],
    );
    (v, row_y + BUTTON_H - y)
}

// ---- ウィンドウ操作 ----

/// コントロール初期化: 一覧の列・名前欄の文字数上限・メニュー/種別の選択肢・一覧データを設定する
pub(super) fn init(cx: &Ctx, p: &RefCell<MenusPart>, texts: &CustomMenusTexts) {
    add_list_columns(cx.c(K_MAIN), &[&texts.function_column], &FUNCTION_COLUMNS);
    add_list_columns(
        cx.c(K_ITEMS),
        &[&texts.item_column, &texts.access_column],
        &ITEM_COLUMNS,
    );
    // SAFETY: 入力欄はテンプレートで作ってある
    unsafe {
        SendDlgItemMessageW(cx.page, cx.id(K_ACCESS), EM_LIMITTEXT, WPARAM(1), LPARAM(0));
    }
    let Some(model) = cx.menus else {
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
    }
    cx.combo_fill(K_MENU, &model.menus(), Some(0));
    cx.combo_fill(K_CATEGORY, &model.categories(), Some(0));
    reload_functions(cx, p, model);
    load_menu(cx, p, model);
}

/// 有効・無効を適用する(`on` が false なら全コントロールを無効化し、true なら選択状態に合わせる)
pub(super) fn set_enabled(cx: &Ctx, p: &RefCell<MenusPart>, on: bool) {
    let on = on && cx.menus.is_some();
    p.borrow_mut().on = on;
    for k in SWITCHED {
        cx.enable(k, on);
    }
    update_buttons(cx, p);
}

/// 機能一覧を現在の種別で再読み込みする(選択は解除)
fn reload_functions(cx: &Ctx, p: &RefCell<MenusPart>, model: &dyn CustomMenusModel) {
    let category = p.borrow().category;
    let rows = model
        .functions(category)
        .into_iter()
        .map(|name| (name, -1))
        .collect();
    set_rows(cx.c(K_MAIN), &p.borrow().functions, rows, None);
    update_buttons(cx, p);
}

/// 項目一覧を現在のメニューで再読み込みする。`select` の行を選択する(範囲外なら未選択)
fn reload_items(
    cx: &Ctx,
    p: &RefCell<MenusPart>,
    model: &dyn CustomMenusModel,
    select: Option<usize>,
) {
    let menu = p.borrow().menu;
    let rows = model.items(menu);
    let select = select.filter(|&i| i < rows.len());
    let count = rows.len();
    {
        let mut b = p.borrow_mut();
        b.busy = true;
        b.items = rows;
        b.item_sel = select;
    }
    let list = cx.c(K_ITEMS);
    lvutil::set_item_count(list, count);
    lvutil::select_row(list, select);
    p.borrow_mut().busy = false;
    lvutil::redraw_all(list);
}

/// 選んだ項目のアクセスキーを欄に出す(区切り・選んでいないときは空)
fn show_access_key(cx: &Ctx, p: &RefCell<MenusPart>) {
    let text = {
        let b = p.borrow();
        b.item_sel
            .and_then(|i| b.items.get(i))
            .map(|row| row.1.clone())
            .unwrap_or_default()
    };
    p.borrow_mut().busy = true;
    let id = cx.id(K_ACCESS);
    if get_text(cx.page, id) != text {
        set_text(cx.page, id, &text);
    }
    p.borrow_mut().busy = false;
}

/// 選んでいるメニューの名前・サブメニューのチェック・項目の一覧を出し直す(項目の選びは外す)
fn load_menu(cx: &Ctx, p: &RefCell<MenusPart>, model: &dyn CustomMenusModel) {
    let menu = p.borrow().menu;
    p.borrow_mut().busy = true;
    let id = cx.id(K_NAME);
    let name = model.name(menu);
    if get_text(cx.page, id) != name {
        set_text(cx.page, id, &name);
    }
    cx.set_check(K_SUBMENU, model.submenu(menu));
    p.borrow_mut().busy = false;
    reload_items(cx, p, model, None);
    show_access_key(cx, p);
    update_buttons(cx, p);
}

/// 項目を編集するボタンとアクセスキーの欄の、使える・使えないを選びの状態に合わせる
fn update_buttons(cx: &Ctx, p: &RefCell<MenusPart>) {
    let (on, menu, function, item) = {
        let b = p.borrow();
        (b.on, b.menu, b.functions.borrow().sel, b.item_sel)
    };
    let separator = item.is_some_and(|i| is_separator_at(cx, menu, i));
    for (k, button) in EDIT_BUTTONS {
        let can = on
            && cx
                .menus
                .is_some_and(|model| model.can_press(menu, button, function, item));
        enable_button(cx, k, can);
    }
    let access = on && item.is_some() && !separator;
    cx.enable(K_ACCESS, access);
    cx.enable(K_L_ACCESS, access);
}

/// 項目が区切りか(口に問い合わせる)
fn is_separator_at(cx: &Ctx, menu: usize, item: usize) -> bool {
    cx.menus.is_some_and(|model| model.is_separator(menu, item))
}

/// 項目を編集するボタンを押した
fn press_edit_button(
    cx: &Ctx,
    p: &RefCell<MenusPart>,
    model: &dyn CustomMenusModel,
    button: MenuButton,
) {
    let (menu, category, function, item) = {
        let b = p.borrow();
        (b.menu, b.category, b.functions.borrow().sel, b.item_sel)
    };
    if let Some(select) = model.press(menu, button, category, function, item) {
        reload_items(cx, p, model, select);
        show_access_key(cx, p);
        update_buttons(cx, p);
    }
}

/// ボタン・選択・チェック・入力欄の通知(`WM_COMMAND`)
pub(super) fn command(
    cx: &Ctx,
    p: &RefCell<MenusPart>,
    texts: &CustomMenusTexts,
    k: i32,
    code: u32,
) {
    let Some(model) = cx.menus else {
        return;
    };
    if p.borrow().busy {
        return;
    }
    match (k, code) {
        (K_MENU, CBN_SELCHANGE) => {
            let Some(menu) = cx.combo_sel(K_MENU) else {
                return;
            };
            p.borrow_mut().menu = menu;
            load_menu(cx, p, model);
        }
        (K_NAME, EN_CHANGE) => {
            let menu = p.borrow().menu;
            model.set_name(menu, &get_text(cx.page, cx.id(K_NAME)));
            // 一覧の表示名を、入れた名前(空なら既定の名前)に合わせる
            cx.combo_fill(K_MENU, &model.menus(), Some(menu));
        }
        (K_SUBMENU, BN_CLICKED) => {
            let menu = p.borrow().menu;
            model.set_submenu(menu, cx.get_check(K_SUBMENU));
        }
        (K_CATEGORY, CBN_SELCHANGE) => {
            let Some(category) = cx.combo_sel(K_CATEGORY) else {
                return;
            };
            p.borrow_mut().category = category;
            reload_functions(cx, p, model);
        }
        (K_ACCESS, EN_CHANGE) => {
            let (menu, item) = {
                let b = p.borrow();
                (b.menu, b.item_sel)
            };
            if let Some(item) = item {
                model.set_access_key(menu, item, &get_text(cx.page, cx.id(K_ACCESS)));
                // 項目の一覧のアクセスキーの列を出し直す(欄の文字はそのまま)
                reload_items(cx, p, model, Some(item));
            }
        }
        (K_RESET, BN_CLICKED) => {
            let menu = p.borrow().menu;
            model.reset_menu(menu);
            load_menu(cx, p, model);
        }
        (K_IMPORT, BN_CLICKED) => {
            if import_file(cx, &texts.file, |path| model.import(path)) {
                cx.combo_fill(K_MENU, &model.menus(), Some(p.borrow().menu));
                load_menu(cx, p, model);
            }
        }
        (K_EXPORT, BN_CLICKED) => {
            export_file(cx, &texts.file, |path| model.export(path));
        }
        (k, BN_CLICKED) => {
            if let Some((_, button)) = EDIT_BUTTONS.iter().find(|(id, _)| *id == k) {
                press_edit_button(cx, p, model, *button);
            }
        }
        _ => {}
    }
}

/// 一覧の通知(`WM_NOTIFY`)。`k` は通知を送った一覧(機能の一覧・項目の一覧)。項目の一覧の Delete は削除
///
/// # Safety
/// `lparam` は、一覧から来た通知の構造体を指す
pub(super) unsafe fn notify(
    cx: &Ctx,
    p: &RefCell<MenusPart>,
    (k, code): (i32, u32),
    lparam: LPARAM,
) -> Option<isize> {
    if k == K_MAIN {
        // SAFETY: 呼び出し側が保証する
        let (answer, selected) =
            unsafe { row_list_notify(cx.c(K_MAIN), &p.borrow().functions, code, lparam) };
        if selected {
            update_buttons(cx, p);
        }
        return Some(answer);
    }
    if k != K_ITEMS {
        return None;
    }
    // SAFETY: 呼び出し側が保証する。通知ごとに、その通知の構造体として読む
    unsafe {
        match code {
            LVN_GETDISPINFOW => {
                // 行を読んで応答するのみ(ウィンドウメッセージは送らない)のため、応答中は読み取り借用を保持する
                let b = p.borrow();
                lvutil::answer_disp_cell(lparam, |row, sub| {
                    b.items
                        .get(row)
                        .map(|r| if sub == 0 { r.0.clone() } else { r.1.clone() })
                });
            }
            LVN_ODFINDITEMW => {
                // 打った文字で始まる行を探す(見つからなければ -1)
                let labels: Vec<String> = p.borrow().items.iter().map(|r| r.0.clone()).collect();
                return Some(lvutil::answer_find_item(lparam, &labels));
            }
            LVN_ITEMCHANGED if !p.borrow().busy && lvutil::selection_changed(lparam) => {
                let selected = lvutil::selected_row(cx.c(K_ITEMS));
                p.borrow_mut().item_sel = selected;
                show_access_key(cx, p);
                update_buttons(cx, p);
            }
            LVN_KEYDOWN if lvutil::key_of(lparam) == VK_DELETE_KEY => {
                let on = p.borrow().on;
                if let Some(model) = cx.menus.filter(|_| on) {
                    press_edit_button(cx, p, model, MenuButton::Delete);
                }
            }
            _ => {}
        }
    }
    Some(0)
}
