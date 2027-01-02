//! 設定ダイアログの「キー割り当て」ページ全体の複合コントロール実装。
//! 上段に機能行(ラベルと右寄せの対象・種別コンボ)と機能一覧、下段にキー行(ラベル・修飾キーチェック・
//! キー入力欄)とキー一覧を配置し、その下に割り当て・解除・本文に従うボタン、補足テキスト、インポート・エクスポート・
//! すべて既定に戻すボタンを置く。
//! 割り当てデータのコピーと仕様は `reppuu_platform::KeyBindingsModel` API の向こう側にあり、ここは UI 構築と操作の中継のみを担う。
//! キーは「現在の修飾状態での一覧インデックス」、機能は「現在の種別での一覧インデックス」で受け渡す。

use std::cell::RefCell;

use reppuu_platform::{
    KEY_TARGET_TABLE, KEY_TARGET_TEXT, KeyBindingsModel, KeyBindingsTexts, KeyPageMods, KeyPress,
    PressedKey, find_key_row, key_base_name,
};
use windows::Win32::UI::Controls::{LVN_GETDISPINFOW, LVN_ITEMCHANGED, LVN_ODFINDITEMW};
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};

use super::listparts::{add_list_columns, export_file, import_file, list_item, push_button_row};
use super::parts::{BN_CLICKED, CBN_SELCHANGE, Ctx, K_MAIN, Part, enable_button, pid, split_id};
use super::*;
use crate::lvutil;

// コントロールの役割 ID(`k`)。0(`K_MAIN`)は機能一覧
const K_TARGET: i32 = 1;
const K_CATEGORY: i32 = 2;
const K_SHIFT: i32 = 3;
const K_CTRL: i32 = 4;
const K_ALT: i32 = 5;
/// キーを押して選ぶ欄
pub(super) const K_PRESS: i32 = 6;
const K_KEYS: i32 = 7;
const K_ASSIGN: i32 = 8;
const K_REMOVE: i32 = 9;
const K_FOLLOW: i32 = 10;
const K_NOTE: i32 = 11;
const K_IMPORT: i32 = 12;
const K_EXPORT: i32 = 13;
const K_RESET: i32 = 14;
const K_L_TARGET: i32 = 15;
const K_L_CATEGORY: i32 = 16;
const K_L_FUNCTION: i32 = 17;
const K_L_PRESS: i32 = 18;
const K_L_KEY: i32 = 19;

/// 一括で有効・無効を切り替えるコントロール(ボタン 3 つは選択状態から個別に決定する)
const SWITCHED: [i32; 17] = [
    K_MAIN,
    K_TARGET,
    K_CATEGORY,
    K_SHIFT,
    K_CTRL,
    K_ALT,
    K_PRESS,
    K_KEYS,
    K_NOTE,
    K_IMPORT,
    K_EXPORT,
    K_RESET,
    K_L_TARGET,
    K_L_CATEGORY,
    K_L_FUNCTION,
    K_L_PRESS,
    K_L_KEY,
];

// ---- 配置の寸法(ダイアログ単位) ----
/// 行の中の、並べた部品どうしの隙間
const KEYS_COL_GAP: i16 = 6;
/// 機能の一覧・キーの一覧の高さと、機能の一覧と次の行の間にある空き
const KEYS_LIST_H: i16 = 76;
const KEYS_LIST_GAP: i16 = 4;
/// 対象・種別の選択の幅の上限
const KEYS_COMBO_MAX_W: i16 = 100;
/// キーを押して選ぶ欄の幅の下限
const KEYS_PRESS_MIN_W: i16 = 40;
/// 行の上端から、ラベル・チェックの上端まで、キーを押して選ぶ欄の上端までの高さ
const KEYS_ROW_TEXT_DY: i16 = 3;
const KEYS_ROW_EDIT_DY: i16 = 1;
/// 下の欄の文の行数(幅で折り返す)
const NOTE_LINES: i16 = 2;
/// ボタンの行の上の空き
const KEYS_ROW_GAP: i16 = 3;
/// 下の欄の文の上下の空き
const KEYS_NOTE_GAP: i16 = 4;

/// 機能の一覧にあるキーの列の番号と、下の欄で機能の名前とキーの文字をつなぐ区切り
const FUNCTION_KEYS_COLUMN: usize = 1;
const FUNCTION_NOTE_SEPARATOR: &str = ": ";

/// 一覧の列の幅の割合(%): 機能の一覧(機能・キー)、キーの一覧(キー・機能)
const FUNCTION_COLUMNS: [u8; 2] = [50, 50];
const KEY_COLUMNS: [u8; 2] = [35, 65];

/// 修飾キーを除く、押したキーの番号
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_PRIOR: u32 = 0x21;
const VK_NEXT: u32 = 0x22;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const VK_INSERT: u32 = 0x2D;
const VK_DELETE: u32 = 0x2E;
const VK_APPS: u32 = 0x5D;
const VK_ADD: u32 = 0x6B;
const VK_SUBTRACT: u32 = 0x6D;
const VK_F1: u32 = 0x70;
const VK_F12: u32 = 0x7B;
/// 数字のキーの範囲(上段・テンキー)
const VK_DIGIT_FIRST: u32 = 0x30;
const VK_DIGIT_LAST: u32 = 0x39;
const VK_NUMPAD_FIRST: u32 = 0x60;
const VK_NUMPAD_LAST: u32 = 0x69;
/// 英字のキーの範囲
const VK_LETTER_FIRST: u32 = 0x41;
const VK_LETTER_LAST: u32 = 0x5A;
/// 記号のキー(OEM)の範囲。文字は OS の今の配列に問い合わせる
const VK_OEM_FIRST: u32 = 0xBA;
const VK_OEM_LAST: u32 = 0xC0;
const VK_OEM_BRACKET_FIRST: u32 = 0xDB;
const VK_OEM_BRACKET_LAST: u32 = 0xDF;
const VK_OEM_102: u32 = 0xE2;
/// `MapVirtualKeyW` の結果の、デッドキーの印のビット
const DEAD_KEY_BIT: u32 = 0x8000_0000;

/// コントロール状態。ウィンドウメッセージ送信中も共有されるため、読み書きは短時間の借用で行う
/// (借用中はウィンドウへメッセージを送らないこと)
pub(super) struct KeysPart {
    /// 対象(`KEY_TARGET_TEXT`・`KEY_TARGET_TABLE`)と、種別の番号(0 がすべて)
    target: usize,
    category: usize,
    /// キーの一覧の修飾
    mods: KeyPageMods,
    /// 一覧に出している行
    functions: Vec<(String, String)>,
    keys: Vec<(String, String)>,
    function_sel: Option<usize>,
    key_sel: Option<usize>,
    /// 最後に行を選んだのが機能の一覧か(キーの一覧・キーを押す・修飾のチェックで偽に戻る)
    function_last: bool,
    /// 選んでいるキーが割り当てられるか
    assignable: bool,
    /// 一覧を直接入れ替えている間(選びの変化の通知を無視する)
    busy: bool,
    on: bool,
}

impl Default for KeysPart {
    fn default() -> Self {
        Self {
            target: KEY_TARGET_TEXT,
            category: 0,
            mods: KeyPageMods::default(),
            functions: Vec::new(),
            keys: Vec::new(),
            function_sel: None,
            key_sel: None,
            function_last: false,
            assignable: false,
            busy: false,
            on: true,
        }
    }
}

/// コントロールのテンプレート項目と高さを作成する。`(fx, y)` は左上、`fw` は幅
pub(super) fn make(
    m: Measure,
    texts: &KeyBindingsTexts,
    ordinal: usize,
    (fx, y): (i16, i16),
    fw: i16,
) -> (Vec<ItemDef>, i16) {
    let id = |k: i32| pid(ordinal, k);
    let label =
        |rect, k: i32, text: &str| item(SS_LEFT, rect, id(k), Class::Atom(CLASS_STATIC), text);
    let list = |rect, k: i32| list_item(rect, id(k));
    let right = fx + fw;
    let mut v: Vec<ItemDef> = Vec::new();
    // 行 A: 左に機能のラベル、右端にそろえて対象・種別の選択(ラベルと選択を組にして、2 つの選択は同じ幅)
    let function_label_w = m(&texts.function_label) + LABEL_GAP;
    let target_label_w = m(&texts.target_label) + LABEL_GAP;
    let category_label_w = m(&texts.category_label) + LABEL_GAP;
    let combo_w =
        ((fw - function_label_w - KEYS_COL_GAP - target_label_w - category_label_w - KEYS_COL_GAP)
            / 2)
        .clamp(0, KEYS_COMBO_MAX_W);
    let category_x = right - combo_w;
    let target_x = category_x - category_label_w - KEYS_COL_GAP - combo_w;
    for (kl, kc, text, label_w, combo_x) in [
        (
            K_L_TARGET,
            K_TARGET,
            &texts.target_label,
            target_label_w,
            target_x,
        ),
        (
            K_L_CATEGORY,
            K_CATEGORY,
            &texts.category_label,
            category_label_w,
            category_x,
        ),
    ] {
        v.push(label(
            (combo_x - label_w, y + KEYS_ROW_TEXT_DY, label_w, LABEL_H),
            kl,
            text,
        ));
        v.push(item(
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
            (combo_x, y, combo_w, COMBO_DROP_H),
            id(kc),
            Class::Atom(CLASS_COMBOBOX),
            "",
        ));
    }
    v.push(label(
        (fx, y + KEYS_ROW_TEXT_DY, function_label_w, LABEL_H),
        K_L_FUNCTION,
        &texts.function_label,
    ));
    // 機能の一覧
    let function_list_y = y + CHOICE_ROW_H;
    v.push(list((fx, function_list_y, fw, KEYS_LIST_H), K_MAIN));
    // 行 B: 左にキーのラベル、その右に修飾のチェック、その右にキーを押して選ぶ欄
    let row_b_y = function_list_y + KEYS_LIST_H + KEYS_LIST_GAP;
    let key_label_w = m(&texts.key_label) + LABEL_GAP;
    let mut x = fx + key_label_w + KEYS_COL_GAP;
    for (k, text) in [
        (K_SHIFT, &texts.shift_label),
        (K_CTRL, &texts.ctrl_label),
        (K_ALT, &texts.alt_label),
    ] {
        let w = (CHECK_BOX_W + m(text)).min(right - x);
        v.push(item(
            WS_TABSTOP | BS_AUTOCHECKBOX,
            (x, row_b_y + KEYS_ROW_TEXT_DY, w, CHECK_H),
            id(k),
            Class::Atom(CLASS_BUTTON),
            text,
        ));
        x += w + RADIO_GAP;
    }
    let press_label_x = x - RADIO_GAP + KEYS_COL_GAP;
    let press_label_w = m(&texts.press_label) + LABEL_GAP;
    let press_x = press_label_x + press_label_w;
    v.push(label(
        (
            press_label_x,
            row_b_y + KEYS_ROW_TEXT_DY,
            press_label_w,
            LABEL_H,
        ),
        K_L_PRESS,
        &texts.press_label,
    ));
    v.push(item(
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | ES_READONLY,
        (
            press_x,
            row_b_y + KEYS_ROW_EDIT_DY,
            (right - press_x).max(KEYS_PRESS_MIN_W),
            BUTTON_H,
        ),
        id(K_PRESS),
        Class::Atom(CLASS_EDIT),
        "",
    ));
    v.push(label(
        (fx, row_b_y + KEYS_ROW_TEXT_DY, key_label_w, LABEL_H),
        K_L_KEY,
        &texts.key_label,
    ));
    // キーの一覧
    let key_list_y = row_b_y + CHOICE_ROW_H;
    v.push(list((fx, key_list_y, fw, KEYS_LIST_H), K_KEYS));
    // 下: 割り当て・解除・本文に従うのボタン、下の欄の文、インポート・エクスポート・すべて既定に戻すのボタン
    let mut row_y = key_list_y + KEYS_LIST_H + KEYS_ROW_GAP;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_ASSIGN, &texts.assign_button),
            (K_REMOVE, &texts.remove_button),
            (K_FOLLOW, &texts.follow_button),
        ],
    );
    row_y += BUTTON_H + KEYS_NOTE_GAP;
    let note_h = NOTE_LINES * LABEL_H;
    let note_rect = (fx, row_y, fw, note_h);
    row_y += note_h + KEYS_ROW_GAP;
    push_button_row(
        &mut v,
        m,
        ordinal,
        (fx, row_y),
        fw,
        [
            (K_IMPORT, &texts.import_button),
            (K_EXPORT, &texts.export_button),
            (K_RESET, &texts.reset_button),
        ],
    );
    // 下の欄にある文は、ボタンの並びの途中(割り当ての行と、インポートの行の間)に置く
    let note = item(
        SS_LEFT | SS_NOPREFIX,
        note_rect,
        id(K_NOTE),
        Class::Atom(CLASS_STATIC),
        "",
    );
    let at = v.len() - 3;
    v.insert(at, note);
    (v, row_y + BUTTON_H - y)
}

// ---- ウィンドウ操作 ----

/// コントロール初期化: 一覧の列・対象と種別の選択肢・一覧データを設定する
pub(super) fn init(cx: &Ctx, p: &RefCell<KeysPart>, texts: &KeyBindingsTexts) {
    add_list_columns(
        cx.c(K_MAIN),
        &[&texts.function_column, &texts.function_keys_column],
        &FUNCTION_COLUMNS,
    );
    add_list_columns(
        cx.c(K_KEYS),
        &[&texts.key_column, &texts.key_function_column],
        &KEY_COLUMNS,
    );
    // 空のときは、欄に「ここでキーを押します」を薄く出す(フォーカスがあっても出す)
    let cue = to_wide(&texts.press_cue);
    // SAFETY: 入力欄はテンプレートで作ってある。文字列は呼び出しの間だけ有効
    unsafe {
        SendDlgItemMessageW(
            cx.page,
            cx.id(K_PRESS),
            EM_SETCUEBANNER,
            WPARAM(1),
            LPARAM(cue.as_ptr() as isize),
        );
    }
    cx.combo_fill(
        K_TARGET,
        &[texts.target_text.clone(), texts.target_table.clone()],
        Some(KEY_TARGET_TEXT),
    );
    let Some(model) = cx.keys else {
        set_enabled(cx, p, false);
        return;
    };
    fill_categories(cx, model, KEY_TARGET_TEXT);
    reload_functions(cx, p, model, None);
    reload_keys(cx, p, model, KeyPick::Index(None));
    refresh_state(cx, p, model);
}

/// 有効・無効を適用する(`on` が false なら全コントロールを無効化し、true なら選択状態に合わせる)
pub(super) fn set_enabled(cx: &Ctx, p: &RefCell<KeysPart>, on: bool) {
    let on = on && cx.keys.is_some();
    p.borrow_mut().on = on;
    for k in SWITCHED {
        cx.enable(k, on);
    }
    update_buttons(cx, p);
}

/// 種別の選択肢を入れ直し、「すべて」を選ぶ
fn fill_categories(cx: &Ctx, model: &dyn KeyBindingsModel, target: usize) {
    cx.combo_fill(K_CATEGORY, &model.categories(target), Some(0));
}

/// 機能一覧を再読み込みする。`select` の行を選択する(範囲外なら未選択)
fn reload_functions(
    cx: &Ctx,
    p: &RefCell<KeysPart>,
    model: &dyn KeyBindingsModel,
    select: Option<usize>,
) {
    let (target, category) = {
        let b = p.borrow();
        (b.target, b.category)
    };
    let rows = model.functions(target, category);
    let select = select.filter(|&i| i < rows.len());
    let count = rows.len();
    {
        let mut b = p.borrow_mut();
        b.busy = true;
        b.functions = rows;
        b.function_sel = select;
    }
    let list = cx.c(K_MAIN);
    lvutil::set_item_count(list, count);
    lvutil::select_row(list, select);
    p.borrow_mut().busy = false;
    lvutil::redraw_all(list);
}

/// キーの一覧で、入れ直したあとに選ぶ行の決め方
enum KeyPick {
    /// 行の番号(範囲の外・None なら選ばない)
    Index(Option<usize>),
    /// 修飾を除いたキーの名前(修飾を替えても同じキーを選び続ける。無ければ選ばない)
    Base(String),
}

/// 今選んでいるキーの、修飾を除いた名前
fn selected_key_base(p: &RefCell<KeysPart>) -> Option<String> {
    let b = p.borrow();
    let (label, _) = b.keys.get(b.key_sel?)?;
    Some(key_base_name(label, b.mods).to_string())
}

/// キー一覧を現在の対象・修飾状態で再読み込みする
fn reload_keys(cx: &Ctx, p: &RefCell<KeysPart>, model: &dyn KeyBindingsModel, pick: KeyPick) {
    let (target, mods) = {
        let b = p.borrow();
        (b.target, b.mods)
    };
    let rows = model.keys(target, mods);
    let select = match pick {
        KeyPick::Index(i) => i.filter(|&i| i < rows.len()),
        KeyPick::Base(base) => find_key_row(&rows, &base, mods),
    };
    let count = rows.len();
    {
        let mut b = p.borrow_mut();
        b.busy = true;
        b.keys = rows;
        b.key_sel = select;
    }
    let list = cx.c(K_KEYS);
    lvutil::set_item_count(list, count);
    lvutil::select_row(list, select);
    p.borrow_mut().busy = false;
    lvutil::redraw_all(list);
}

/// 選んでいるキーの、下の欄の文とボタンの使える・使えないを当てる。
/// 最後に機能の一覧で選んでいて、その機能のキーの文字が、機能の一覧にあるキーの列に入り切らないときは、
/// 下の欄に「機能の名前: キーの文字」を出す(そうでなければ、選んだキーの文)
fn refresh_state(cx: &Ctx, p: &RefCell<KeysPart>, model: &dyn KeyBindingsModel) {
    let (target, mods, key, function) = {
        let b = p.borrow();
        let function = b
            .function_sel
            .filter(|_| b.function_last)
            .and_then(|i| b.functions.get(i).cloned());
        (b.target, b.mods, b.key_sel, function)
    };
    let (assignable, key_note) = match key {
        Some(key) => model.key_note(target, mods, key),
        None => (false, String::new()),
    };
    let note = match function {
        Some((name, keys))
            if lvutil::text_overflows_cell(cx.c(K_MAIN), FUNCTION_KEYS_COLUMN, &keys) =>
        {
            format!("{name}{FUNCTION_NOTE_SEPARATOR}{keys}")
        }
        _ => key_note,
    };
    p.borrow_mut().assignable = assignable;
    let id = cx.id(K_NOTE);
    if get_text(cx.page, id) != note {
        set_text(cx.page, id, &note);
    }
    update_buttons(cx, p);
}

/// 割り当て・解除・本文に従うのボタンを、選びの状態に合わせる。
/// 割り当ては機能とキーを選んでいてキーが割り当てられるとき、解除はキーを選んでいて割り当てられるとき、
/// 本文に従うは解除が使えて対象が表形式表示のとき
fn update_buttons(cx: &Ctx, p: &RefCell<KeysPart>) {
    let (on, function, key, assignable, target) = {
        let b = p.borrow();
        (
            b.on,
            b.function_sel.is_some(),
            b.key_sel.is_some(),
            b.assignable,
            b.target,
        )
    };
    let remove = on && key && assignable;
    enable_button(cx, K_ASSIGN, remove && function);
    enable_button(cx, K_REMOVE, remove);
    enable_button(cx, K_FOLLOW, remove && target == KEY_TARGET_TABLE);
}

/// 修飾のチェックを今の状態から読む
fn read_mods(cx: &Ctx) -> KeyPageMods {
    KeyPageMods {
        shift: cx.get_check(K_SHIFT),
        ctrl: cx.get_check(K_CTRL),
        alt: cx.get_check(K_ALT),
    }
}

/// キーを押して選ぶ欄を空にする
fn clear_press(cx: &Ctx) {
    let id = cx.id(K_PRESS);
    if !get_text(cx.page, id).is_empty() {
        set_text(cx.page, id, "");
    }
}

/// 割り当て・解除・インポート・すべて既定に戻すのあと: 両方の一覧を、選びを残して出し直す
fn reload_both(cx: &Ctx, p: &RefCell<KeysPart>, model: &dyn KeyBindingsModel) {
    let (function, key) = {
        let b = p.borrow();
        (b.function_sel, b.key_sel)
    };
    reload_functions(cx, p, model, function);
    reload_keys(cx, p, model, KeyPick::Index(key));
    refresh_state(cx, p, model);
}

/// ボタン・選択・チェックの通知(`WM_COMMAND`)
pub(super) fn command(
    cx: &Ctx,
    p: &RefCell<KeysPart>,
    texts: &KeyBindingsTexts,
    k: i32,
    code: u32,
) {
    let Some(model) = cx.keys else {
        return;
    };
    match (k, code) {
        (K_TARGET, CBN_SELCHANGE) => {
            let Some(target) = cx
                .combo_sel(K_TARGET)
                .filter(|&t| t <= KEY_TARGET_TABLE && t != p.borrow().target)
            else {
                return;
            };
            // 種別は「すべて」に戻し、修飾とキーの選びは残す
            let base = selected_key_base(p);
            {
                let mut b = p.borrow_mut();
                b.target = target;
                b.category = 0;
            }
            fill_categories(cx, model, target);
            reload_functions(cx, p, model, None);
            let pick = base.map_or(KeyPick::Index(None), KeyPick::Base);
            reload_keys(cx, p, model, pick);
            refresh_state(cx, p, model);
        }
        (K_CATEGORY, CBN_SELCHANGE) => {
            let Some(category) = cx.combo_sel(K_CATEGORY) else {
                return;
            };
            p.borrow_mut().category = category;
            reload_functions(cx, p, model, None);
            refresh_state(cx, p, model);
        }
        (K_SHIFT | K_CTRL | K_ALT, BN_CLICKED) => {
            let base = selected_key_base(p);
            {
                let mut b = p.borrow_mut();
                b.mods = read_mods(cx);
                b.function_last = false;
            }
            let pick = base.map_or(KeyPick::Index(None), KeyPick::Base);
            reload_keys(cx, p, model, pick);
            clear_press(cx);
            refresh_state(cx, p, model);
        }
        (K_ASSIGN, BN_CLICKED) => {
            let (target, category, mods, function, key) = {
                let b = p.borrow();
                (b.target, b.category, b.mods, b.function_sel, b.key_sel)
            };
            if let (Some(function), Some(key)) = (function, key)
                && model.assign(target, category, function, mods, key)
            {
                reload_both(cx, p, model);
            }
        }
        (K_REMOVE | K_FOLLOW, BN_CLICKED) => {
            let (target, mods, key) = {
                let b = p.borrow();
                (b.target, b.mods, b.key_sel)
            };
            let Some(key) = key else {
                return;
            };
            let done = if k == K_REMOVE {
                model.unassign(target, mods, key)
            } else {
                model.follow_text(target, mods, key)
            };
            if done {
                reload_both(cx, p, model);
            }
        }
        (K_IMPORT, BN_CLICKED) => {
            if import_file(cx, &texts.file, |path| model.import(path)) {
                reload_both(cx, p, model);
            }
        }
        (K_EXPORT, BN_CLICKED) => {
            export_file(cx, &texts.file, |path| model.export(path));
        }
        (K_RESET, BN_CLICKED) => {
            let asked = message_box(
                cx.outer,
                &texts.reset_confirm,
                cx.title,
                MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
            );
            if asked == IDYES {
                model.reset_all();
                reload_both(cx, p, model);
            }
        }
        _ => {}
    }
}

/// 一覧の通知(`WM_NOTIFY`)。`k` は通知を送った一覧(機能の一覧・キーの一覧)
///
/// # Safety
/// `lparam` は、一覧から来た通知の構造体を指す
pub(super) unsafe fn notify(
    cx: &Ctx,
    p: &RefCell<KeysPart>,
    (k, code): (i32, u32),
    lparam: LPARAM,
) -> Option<isize> {
    if k != K_MAIN && k != K_KEYS {
        return None;
    }
    // SAFETY: 呼び出し側が保証する。通知ごとに、その通知の構造体として読む
    unsafe {
        match code {
            LVN_GETDISPINFOW => {
                // 行を読んで応答するのみ(ウィンドウメッセージは送らない)のため、応答中は読み取り借用を保持する
                let b = p.borrow();
                let rows = if k == K_MAIN { &b.functions } else { &b.keys };
                lvutil::answer_disp_cell(lparam, |row, sub| {
                    rows.get(row)
                        .map(|r| if sub == 0 { r.0.clone() } else { r.1.clone() })
                });
            }
            LVN_ODFINDITEMW => {
                // 打った文字で始まる行を探す(見つからなければ -1)
                let labels: Vec<String> = {
                    let b = p.borrow();
                    let rows = if k == K_MAIN { &b.functions } else { &b.keys };
                    rows.iter().map(|r| r.0.clone()).collect()
                };
                return Some(lvutil::answer_find_item(lparam, &labels));
            }
            LVN_ITEMCHANGED if !p.borrow().busy && lvutil::selection_changed(lparam) => {
                let selected = lvutil::selected_row(cx.c(k));
                {
                    let mut b = p.borrow_mut();
                    if k == K_MAIN {
                        b.function_sel = selected;
                        b.function_last = true;
                    } else {
                        b.key_sel = selected;
                        b.function_last = false;
                    }
                }
                if k == K_KEYS {
                    // 一覧を直接選び直したので、欄に出していた押したキーは消す
                    clear_press(cx);
                }
                match cx.keys {
                    Some(model) => refresh_state(cx, p, model),
                    None => update_buttons(cx, p),
                }
            }
            _ => {}
        }
    }
    Some(0)
}

/// 押したキーを、3 つのチェックとキーの一覧の選びに写し、欄にキーの名前を出す。一覧に無いキーは何も変えない
fn press(cx: &Ctx, p: &RefCell<KeysPart>, key: KeyPress) {
    let Some(model) = cx.keys else {
        return;
    };
    let Some((mods, index)) = model.key_of_press(key) else {
        return;
    };
    {
        let mut b = p.borrow_mut();
        b.mods = mods;
        b.function_last = false;
    }
    cx.set_check(K_SHIFT, mods.shift);
    cx.set_check(K_CTRL, mods.ctrl);
    cx.set_check(K_ALT, mods.alt);
    reload_keys(cx, p, model, KeyPick::Index(Some(index)));
    refresh_state(cx, p, model);
    let label = p
        .borrow()
        .keys
        .get(index)
        .map(|row| row.0.clone())
        .unwrap_or_default();
    set_text(cx.page, cx.id(K_PRESS), &label);
}

// ---- キーを押して選ぶ欄のキー ----

/// 欄が受けないキーか: 修飾なしの Tab・Shift+Tab(フォーカスの移動)、修飾なしの Esc(ダイアログを閉じる)、
/// Alt+F4(ウィンドウを閉じる)
pub(super) fn passes_through(vk: u32, (ctrl, shift, alt): (bool, bool, bool)) -> bool {
    (vk == VK_TAB && !ctrl && !alt)
        || (vk == VK_ESCAPE && !ctrl && !shift && !alt)
        || (vk == KEY_F4 && alt && !ctrl && !shift)
}

/// 仮想キーの番号から押したキーを決める。`char_of` は、記号のキー(OEM)が出す、修飾を外した今の配列の文字。
/// 名前に無いキーは None
pub(super) fn pressed_key(vk: u32, char_of: impl Fn(u32) -> Option<char>) -> Option<PressedKey> {
    Some(match vk {
        VK_F1..=VK_F12 => PressedKey::F((vk - VK_F1 + 1) as u8),
        VK_TAB => PressedKey::Tab,
        VK_ESCAPE => PressedKey::Esc,
        VK_BACK => PressedKey::Backspace,
        VK_INSERT => PressedKey::Insert,
        VK_DELETE => PressedKey::Delete,
        VK_HOME => PressedKey::Home,
        VK_END => PressedKey::End,
        VK_LEFT => PressedKey::Left,
        VK_UP => PressedKey::Up,
        VK_RIGHT => PressedKey::Right,
        VK_DOWN => PressedKey::Down,
        VK_PRIOR => PressedKey::PageUp,
        VK_NEXT => PressedKey::PageDown,
        VK_SPACE => PressedKey::Space,
        VK_RETURN => PressedKey::Enter,
        VK_APPS => PressedKey::Apps,
        VK_ADD => PressedKey::NumPlus,
        VK_SUBTRACT => PressedKey::NumMinus,
        VK_LETTER_FIRST..=VK_LETTER_LAST | VK_DIGIT_FIRST..=VK_DIGIT_LAST => {
            PressedKey::Char(char::from(vk as u8))
        }
        VK_NUMPAD_FIRST..=VK_NUMPAD_LAST => {
            PressedKey::Char(char::from(b'0' + (vk - VK_NUMPAD_FIRST) as u8))
        }
        VK_OEM_FIRST..=VK_OEM_LAST | VK_OEM_BRACKET_FIRST..=VK_OEM_BRACKET_LAST | VK_OEM_102 => {
            PressedKey::Char(char_of(vk)?)
        }
        _ => return None,
    })
}

/// 記号キーが修飾なしで生成する文字(現在のキーボード配列。デッドキーフラグを落とす)
fn os_char_of(vk: u32) -> Option<char> {
    // SAFETY: 仮想キーコードを文字へ変換するのみ
    let mapped = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & !DEAD_KEY_BIT;
    char::from_u32(mapped).filter(|c| !c.is_control())
}

/// `target` が「キーを押して選ぶ」欄であれば、そのフィールド通し番号と外側ダイアログのウィンドウを返す
pub(super) fn press_field_of(sp: Sp, target: HWND) -> Option<(usize, HWND)> {
    let (ordinal, k) = split_id(
        // SAFETY: target は有効なウィンドウ
        unsafe { GetDlgCtrlID(target) },
    )?;
    if k != K_PRESS {
        return None;
    }
    // 複合コントロール連番から通し番号とウィンドウを引き、欄が実際にこのコントロールのものか確認する
    sp.with(|s| {
        let n = *s.part_fields.get(ordinal)?;
        let keys = matches!(
            s.parts.get(n).and_then(Option::as_deref),
            Some(Part::Keys(_))
        );
        let same = keys
            && s.page_wnd(n).is_some_and(|page| {
                // SAFETY: ページはこのダイアログの子ウィンドウ
                unsafe { GetDlgItem(Some(page), pid(ordinal, K_PRESS)) }.is_ok_and(|h| h == target)
            });
        same.then_some((n, s.outer))
    })
}

/// キー入力欄(`target`)に届いたキー処理。このコントロールの欄でなければ None(呼び出し側で別処理へ回す)
/// 扱うキーは Some(true)(ダイアログの普通の動きに渡さない)、欄が受けないキーは Some(false)。
/// 修飾キーだけ・Windows キーを押しているとき・名前に無いキーは、何も変えずに受ける
pub(super) fn field_press(
    sp: Sp,
    vk: u32,
    mods @ (ctrl, shift, alt): (bool, bool, bool),
    target: HWND,
) -> Option<bool> {
    let (n, outer) = press_field_of(sp, target)?;
    if passes_through(vk, mods) {
        return Some(false);
    }
    if KEY_MODIFIERS.contains(&vk) || KEY_WINDOWS.contains(&vk) || KEY_SIDED_MODIFIERS.contains(&vk)
    {
        return Some(true);
    }
    // SAFETY: キーの状態を読むだけ
    let windows_key = KEY_WINDOWS
        .iter()
        .any(|&k| unsafe { GetKeyState(k as i32) } < 0);
    if windows_key {
        return Some(true);
    }
    if let Some(key) = pressed_key(vk, os_char_of) {
        let press_key = KeyPress {
            key,
            mods: KeyPageMods { shift, ctrl, alt },
        };
        let _ = with_part(sp, outer, n, |cx, part, _| {
            if let Part::Keys(p) = part {
                press(cx, p, press_key);
            }
        });
    }
    Some(true)
}

#[cfg(test)]
#[path = "../../../../test/platform-win/unit/settings_dialog/keys/tests.rs"]
mod tests;
