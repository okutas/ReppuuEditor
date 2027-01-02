//! 設定ダイアログ「ツールバー」ページの並び替え編集コントロール。
//! 左に種別・機能一覧、右に配置一覧、下部に編集ボタン・既定に戻す・アイコンフォルダーを開くボタンと
//! 説明行を配置する。
//! データコピーと仕様は `reppuu_platform::ToolbarPageModel` API 側にあり、ここは UI 構築と操作の中継のみを担う。
//! 機能は現在の種別での一覧インデックス、項目は配置一覧インデックスで受け渡す。

use std::cell::{Cell, RefCell};

use reppuu_platform::{ToolbarButton, ToolbarPageModel, ToolbarPageTexts, ToolbarRow};
use windows::Win32::UI::Controls::LVN_KEYDOWN;

use super::listparts::{
    BUTTON_ROW_GAP, COLUMN_GAP, FunctionColumn, LEFT_COLUMN_W, RowIcons, RowList, add_list_columns,
    list_item, push_button_row, push_function_column, row_list_notify, set_rows,
};
use super::parts::{BN_CLICKED, CBN_SELCHANGE, Ctx, K_MAIN, enable_button, pid};
use super::*;
use crate::lvutil::{self, VK_DELETE_KEY};

// コントロールの役割 ID(`k`)。0(`K_MAIN`)は機能一覧
const K_CATEGORY: i32 = 1;
const K_ITEMS: i32 = 2;
const K_INSERT: i32 = 3;
const K_APPEND: i32 = 4;
const K_SEPARATOR: i32 = 5;
const K_BREAK: i32 = 6;
const K_DELETE: i32 = 7;
const K_UP: i32 = 8;
const K_DOWN: i32 = 9;
const K_RESET: i32 = 10;
const K_OPEN_ICONS: i32 = 11;
const K_L_CATEGORY: i32 = 12;
const K_L_FUNCTION: i32 = 13;
const K_L_ITEMS: i32 = 14;
const K_NOTE: i32 = 15;

/// 並びを編集するボタンの役割 ID と操作種別の対応
const EDIT_BUTTONS: [(i32, ToolbarButton); 7] = [
    (K_INSERT, ToolbarButton::Insert),
    (K_APPEND, ToolbarButton::Append),
    (K_SEPARATOR, ToolbarButton::Separator),
    (K_BREAK, ToolbarButton::Break),
    (K_DELETE, ToolbarButton::Delete),
    (K_UP, ToolbarButton::Up),
    (K_DOWN, ToolbarButton::Down),
];

/// 一括で有効・無効を切り替えるコントロール(編集ボタンとアイコンフォルダーを開くボタンは個別に判定する)
const SWITCHED: [i32; 8] = [
    K_MAIN,
    K_CATEGORY,
    K_ITEMS,
    K_RESET,
    K_L_CATEGORY,
    K_L_FUNCTION,
    K_L_ITEMS,
    K_NOTE,
];

/// 一覧の下端までの高さ(ダイアログ単位)
const LIST_BOTTOM: i16 = 132;

/// 一覧の列の幅の割合(%)
const LIST_COLUMNS: [u8; 1] = [100];

/// コントロール状態。ウィンドウメッセージ送信中は借用を保持しない
#[derive(Default)]
pub(super) struct ToolbarPart {
    category: Cell<usize>,
    functions: RefCell<RowList>,
    items: RefCell<RowList>,
    /// 機能一覧・配置一覧の左端アイコン
    function_icons: RefCell<Option<RowIcons>>,
    item_icons: RefCell<Option<RowIcons>>,
    on: Cell<bool>,
}

/// コントロールのテンプレート項目と高さを作成する。`(fx, y)` は左上、`fw` は幅
pub(super) fn make(
    m: Measure,
    texts: &ToolbarPageTexts,
    ordinal: usize,
    (fx, y): (i16, i16),
    fw: i16,
) -> (Vec<ItemDef>, i16) {
    let id = |k: i32| pid(ordinal, k);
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
            function: K_MAIN,
        },
        (&texts.category_label, &texts.function_label),
        (fx, y),
        list_bottom,
    );
    // 右: 並びの一覧
    v.push(item(
        SS_LEFT,
        (right_x, y + 3, right_w, LABEL_H),
        id(K_L_ITEMS),
        Class::Atom(CLASS_STATIC),
        &texts.items_label,
    ));
    let items_y = y + CHOICE_ROW_H;
    v.push(list_item(
        (right_x, items_y, right_w, list_bottom - items_y),
        id(K_ITEMS),
    ));
    // 下: ボタン 3 行と説明の行
    let mut row_y = list_bottom + BUTTON_ROW_GAP;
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
            (K_BREAK, &texts.break_button),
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
    row_y += CHOICE_ROW_H;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_RESET, &texts.reset_button),
            (K_OPEN_ICONS, &texts.open_icons_button),
        ],
    );
    row_y += CHOICE_ROW_H + BUTTON_ROW_GAP;
    let note_h = wrapped_lines(m, &texts.icon_note, fw) * LABEL_H;
    v.push(item(
        SS_LEFT | SS_NOPREFIX,
        (fx, row_y, fw, note_h),
        id(K_NOTE),
        Class::Atom(CLASS_STATIC),
        &texts.icon_note,
    ));
    (v, row_y + note_h - y)
}

/// コントロール初期化: 一覧の列・アイコン管理・種別選択肢・一覧データを設定する
pub(super) fn init(cx: &Ctx, p: &ToolbarPart, texts: &ToolbarPageTexts) {
    add_list_columns(cx.c(K_MAIN), &[&texts.function_column], &LIST_COLUMNS);
    add_list_columns(cx.c(K_ITEMS), &[&texts.items_column], &LIST_COLUMNS);
    *p.function_icons.borrow_mut() = RowIcons::attach(cx.c(K_MAIN));
    *p.item_icons.borrow_mut() = RowIcons::attach(cx.c(K_ITEMS));
    p.on.set(true);
    let Some(model) = cx.toolbar else {
        set_enabled(cx, p, false);
        return;
    };
    cx.combo_fill(K_CATEGORY, &model.categories(), Some(0));
    reload_functions(cx, p, model);
    reload_items(cx, p, model, None);
    set_enabled(cx, p, true);
}

/// 有効・無効を適用する(`on` が false なら全コントロールを無効化し、true なら選択状態に合わせる)
pub(super) fn set_enabled(cx: &Ctx, p: &ToolbarPart, on: bool) {
    let on = on && cx.toolbar.is_some();
    p.on.set(on);
    for k in SWITCHED {
        cx.enable(k, on);
    }
    enable_button(
        cx,
        K_OPEN_ICONS,
        on && cx.toolbar.is_some_and(|m| m.can_open_icons()),
    );
    update_buttons(cx, p);
}

/// 行の表示名と左アイコンのインデックス
fn numbered(icons: &RefCell<Option<RowIcons>>, rows: Vec<ToolbarRow>) -> Vec<(String, i32)> {
    let mut icons = icons.borrow_mut();
    rows.into_iter()
        .map(|(text, icon)| {
            let at = icons.as_mut().map_or(-1, |i| i.index(icon.as_ref()));
            (text, at)
        })
        .collect()
}

/// 機能一覧を現在の種別で再読み込みする(選択は解除)
fn reload_functions(cx: &Ctx, p: &ToolbarPart, model: &dyn ToolbarPageModel) {
    let rows = numbered(&p.function_icons, model.functions(p.category.get()));
    set_rows(cx.c(K_MAIN), &p.functions, rows, None);
    update_buttons(cx, p);
}

/// 配置一覧を再読み込みする。`select` の行を選択する(範囲外なら未選択)
fn reload_items(cx: &Ctx, p: &ToolbarPart, model: &dyn ToolbarPageModel, select: Option<usize>) {
    let rows = numbered(&p.item_icons, model.items());
    set_rows(cx.c(K_ITEMS), &p.items, rows, select);
    update_buttons(cx, p);
}

/// 並びを編集するボタンの、使える・使えないを選びの状態に合わせる
fn update_buttons(cx: &Ctx, p: &ToolbarPart) {
    let (function, item) = (p.functions.borrow().sel, p.items.borrow().sel);
    for (k, button) in EDIT_BUTTONS {
        let can = p.on.get()
            && cx
                .toolbar
                .is_some_and(|m| m.can_press(button, p.category.get(), function, item));
        enable_button(cx, k, can);
    }
}

/// 並びを編集するボタンを押した
fn press_edit_button(
    cx: &Ctx,
    p: &ToolbarPart,
    model: &dyn ToolbarPageModel,
    button: ToolbarButton,
) {
    let (function, item) = (p.functions.borrow().sel, p.items.borrow().sel);
    if let Some(select) = model.press(button, p.category.get(), function, item) {
        reload_items(cx, p, model, select);
    }
}

/// ボタン・選択の通知(`WM_COMMAND`)
pub(super) fn command(cx: &Ctx, p: &ToolbarPart, texts: &ToolbarPageTexts, k: i32, code: u32) {
    let Some(model) = cx.toolbar else {
        return;
    };
    match (k, code) {
        (K_CATEGORY, CBN_SELCHANGE) => {
            let Some(category) = cx.combo_sel(K_CATEGORY) else {
                return;
            };
            p.category.set(category);
            reload_functions(cx, p, model);
        }
        (K_RESET, BN_CLICKED) => {
            if cx.confirm(&texts.reset_confirm) {
                model.reset();
                reload_items(cx, p, model, None);
            }
        }
        (K_OPEN_ICONS, BN_CLICKED) => {
            if let Some(message) = model.open_icons() {
                cx.warn(&message);
            }
        }
        (k, BN_CLICKED) => {
            if let Some((_, button)) = EDIT_BUTTONS.iter().find(|(id, _)| *id == k) {
                press_edit_button(cx, p, model, *button);
            }
        }
        _ => {}
    }
}

/// 一覧の通知(`WM_NOTIFY`)。`k` は通知元一覧(機能一覧・配置一覧)。配置一覧の Delete は削除
///
/// # Safety
/// `lparam` は一覧の通知構造体を指す
pub(super) unsafe fn notify(
    cx: &Ctx,
    p: &ToolbarPart,
    (k, code): (i32, u32),
    lparam: LPARAM,
) -> Option<isize> {
    let state = match k {
        K_MAIN => &p.functions,
        K_ITEMS => &p.items,
        _ => return None,
    };
    // SAFETY: 呼び出し側が保証する
    unsafe {
        if k == K_ITEMS && code == LVN_KEYDOWN && lvutil::key_of(lparam) == VK_DELETE_KEY {
            if let Some(model) = cx.toolbar.filter(|_| p.on.get()) {
                press_edit_button(cx, p, model, ToolbarButton::Delete);
            }
            return Some(0);
        }
        let (answer, selected) = row_list_notify(cx.c(k), state, code, lparam);
        if selected {
            update_buttons(cx, p);
        }
        Some(answer)
    }
}
