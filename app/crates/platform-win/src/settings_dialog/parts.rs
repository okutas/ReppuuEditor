//! 設定ダイアログの複合コントロール実装: 一覧編集・配色表・強調キーワードセットおよび選択。
//! 値更新と検証は `reppuu_platform` の純粋関数が担い、ここはコントロール生成と操作の中継のみを行う。
//!
//! コントロール ID は `ID_PART_BASE + 複合コントロール連番 * PART_STRIDE + k`。`k` は各コントロール内の役割(下の `K_*`)。
//! 連番は同種コントロールをダイアログ全体で先頭から数えた番号(フィールド通し番号とは別)。

use reppuu_platform::{
    Color, ColorSide, ColorsEdit, CustomMenusModel, ImportExportFiles, KeyBindingsModel,
    KeywordLimits, KeywordTexts, LIST_BROWSE_MAX, ListButton, ListButtons, ListEdit, ListInput,
    MainMenuPageModel, PartExchange, SetEdit, SettingsFileTexts, SettingsListCheck,
    SettingsRowCheck, Theme, ToolbarPageModel, add_set, can_add_set, can_add_word, check_set_name,
    keyword_pick_names, keyword_pick_spec, list_button_flags, list_display, remove_set, rename_set,
    set_first_name,
};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, LVN_GETDISPINFOW, LVN_ITEMCHANGED, LVN_KEYDOWN, LVN_ODFINDITEMW, NM_CLICK,
    NM_CUSTOMDRAW, NM_DBLCLK, NM_RCLICK, NMLVCUSTOMDRAW,
};
use windows::Win32::UI::WindowsAndMessaging::{BM_GETCHECK, BM_SETCHECK, CB_RESETCONTENT};

use super::listparts::{export_file, push_button_row};
use super::*;
use super::{keys, mainmenu, menus, toolbar};
use crate::dlgtemplate::{BST_CHECKED, BST_UNCHECKED, LISTVIEW_CLASS};
use crate::import_export::choose_import_file;
use crate::lvutil;

/// コントロール ID の開始値と 1 コントロールあたりの予約幅
const ID_PART_BASE: i32 = 60000;
const PART_STRIDE: i32 = 32;

// コントロールごとの役割 ID(`k`)。0 は主ウィンドウ(一覧・コンボボックス)
pub(super) const K_MAIN: i32 = 0;
// 一覧編集: 1 + i = 入力欄、9 + i = 入力欄ラベル、17 + j = ボタン
const K_INPUTS: i32 = 1;
const K_INPUT_LABELS: i32 = 9;
const K_BUTTONS: i32 = 17;
// 一覧編集: 25 + i = ファイル参照の「...」ボタン(`LIST_BROWSE_MAX` 個まで)
const K_BROWSE: i32 = 25;
// 一覧編集: 入力欄下のインポート・エクスポートボタン
const K_LIST_IMPORT: i32 = 30;
const K_LIST_EXPORT: i32 = 31;
// 「...」ボタン ID がインポートより前に収まり、すべての役割 ID が予約幅内に収まること
const _: () = assert!(K_BROWSE + LIST_BROWSE_MAX as i32 <= K_LIST_IMPORT);
const _: () = assert!(K_LIST_EXPORT < PART_STRIDE);
const MAX_INPUTS: usize = 8;
const MAX_BUTTONS: usize = 8;
// 色の表
const K_THEME: i32 = 1;
const K_TOGGLE: i32 = 2;
const K_BOLD: i32 = 3;
const K_UNDERLINE: i32 = 4;
const K_FG_BUTTON: i32 = 5;
const K_BG_BUTTON: i32 = 6;
const K_FG_SWATCH: i32 = 7;
const K_BG_SWATCH: i32 = 8;
const K_UNIFY_FG: i32 = 9;
const K_UNIFY_BG: i32 = 10;
const K_THEME_LABEL: i32 = 11;
const K_COLORS_IMPORT: i32 = 12;
const K_COLORS_EXPORT: i32 = 13;
// 強調キーワードのセット
const K_COMBO: i32 = 1;
const K_CHANGE: i32 = 2;
const K_ADD_SET: i32 = 3;
const K_REMOVE_SET: i32 = 4;
const K_ADD_WORD: i32 = 5;
const K_EDIT_WORD: i32 = 6;
const K_DELETE_WORD: i32 = 7;
const K_TIDY: i32 = 8;
const K_COUNT: i32 = 9;
const K_CASE: i32 = 10;
const K_SET_LABEL: i32 = 11;
const K_SETS_IMPORT: i32 = 12;
const K_SETS_EXPORT: i32 = 13;
// 強調キーワードの選択
const K_PICK_BUTTON: i32 = 1;
const K_PICK_LABEL: i32 = 2;

/// ボタンの通知: 押された
pub(super) const BN_CLICKED: u32 = 0;
/// コンボの通知: 選びが変わった
pub(super) const CBN_SELCHANGE: u32 = 1;
use lvutil::{BS_OWNERDRAW, VK_DELETE_KEY, VK_SPACE_KEY};
const LVS_OWNERDATA: u32 = lvutil::LVS_OWNERDATA;

// ---- 配置の寸法(ダイアログ単位) ----
/// 一覧の右の縦のボタンの幅と、一覧との隙間
const PART_BUTTON_W: i16 = 52;
const PART_GAP: i16 = 4;
/// 一覧の入力欄の「...」のボタンの幅と文字
const LIST_BROWSE_W: i16 = 24;
const LIST_BROWSE_TEXT: &str = "...";
/// ボタンの縦の間隔(ボタンの高さ + 隙間)と、組の間の空き
const BUTTON_STEP: i16 = BUTTON_H + 2;
const GROUP_SPACE: i16 = 4;
/// 一覧の編集の一覧の最低の高さ
const LIST_MIN_H: i16 = 70;
/// 色の表の一覧の高さ
const COLORS_LIST_H: i16 = 110;
/// 強調キーワードの語の一覧の高さ
const WORDS_LIST_H: i16 = 100;
/// コントロール上部のラベル行高
pub(super) const LABEL_ROW_H: i16 = 11;
/// 色の見本の幅
const SWATCH_W: i16 = 22;

pub(super) fn pid(ordinal: usize, k: i32) -> i32 {
    ID_PART_BASE + ordinal as i32 * PART_STRIDE + k
}

/// コントロール ID から `(連番, 役割)` を返す。対象外なら None
pub(super) fn split_id(id: i32) -> Option<(usize, i32)> {
    let d = id - ID_PART_BASE;
    (d >= 0).then_some(((d / PART_STRIDE) as usize, d % PART_STRIDE))
}

/// 主コントロールの ID(検証エラー時のフォーカス移動先)
pub(super) fn main_id(ordinal: usize) -> i32 {
    pid(ordinal, K_MAIN)
}

/// 一覧の編集用の縦ボタンの置き場所: (ボタン, 上端からの高さ) の並びと、全体の高さ。
/// 並びは 先頭・上へ・下へ・最終 / 挿入・追加・更新 / 削除 の組で、使わないボタンは詰める
pub(super) fn list_button_places(buttons: &ListButtons) -> (Vec<(ListButton, i16)>, i16) {
    use ListButton::*;
    let groups: [&[ListButton]; 3] = [
        &[First, Up, Down, Last],
        &[Insert, Append, Update],
        &[Delete],
    ];
    let mut out: Vec<(ListButton, i16)> = Vec::new();
    let mut y = 0i16;
    for group in groups {
        let used: Vec<ListButton> = group
            .iter()
            .copied()
            .filter(|b| buttons.label(*b).is_some())
            .collect();
        if used.is_empty() {
            continue;
        }
        if !out.is_empty() {
            y += GROUP_SPACE;
        }
        for b in used {
            out.push((b, y));
            y += BUTTON_STEP;
        }
    }
    let total = if out.is_empty() {
        0
    } else {
        y - (BUTTON_STEP - BUTTON_H)
    };
    (out, total)
}

fn button_w(m: Measure, label: &str, max: i16) -> i16 {
    (m(label) + 2 * BUTTON_PAD).clamp(BUTTON_W.min(max), max)
}

/// コントロールのテンプレート項目と高さを作成する。`(fx, y)` は左上、`fw` は幅、`label_w` はコンボ前のラベル幅
fn make(
    m: Measure,
    field: &SettingsField,
    ordinal: usize,
    n: usize,
    (fx, y): (i16, i16),
    fw: i16,
    label_w: i16,
) -> (Vec<ItemDef>, i16) {
    let mut v: Vec<ItemDef> = Vec::new();
    let static_text =
        |rect, id, text: &str| item(SS_LEFT, rect, id, Class::Atom(CLASS_STATIC), text);
    let push_button = |v: &mut Vec<ItemDef>, rect, k: i32, text: &str| {
        v.push(item(
            WS_TABSTOP | BS_PUSHBUTTON,
            rect,
            pid(ordinal, k),
            Class::Atom(CLASS_BUTTON),
            text,
        ));
    };
    let combo = |rect, k: i32| {
        item(
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
            rect,
            pid(ordinal, k),
            Class::Atom(CLASS_COMBOBOX),
            "",
        )
    };
    match field {
        SettingsField::List {
            label,
            inputs,
            buttons,
            exchange,
            ..
        } => {
            let mut top = y;
            if !label.is_empty() {
                v.push(static_text(
                    (fx, top, fw, LABEL_H),
                    ID_LABEL_BASE + n as i32,
                    label,
                ));
                top += LABEL_ROW_H;
            }
            let (places, stack_h) = list_button_places(buttons);
            let list_h = LIST_MIN_H.max(stack_h);
            let list_w = if places.is_empty() {
                fw
            } else {
                fw - PART_BUTTON_W - PART_GAP
            };
            v.push(item(
                WS_TABSTOP
                    | WS_BORDER
                    | lvutil::LVS_REPORT
                    | lvutil::LVS_SINGLESEL
                    | lvutil::LVS_SHOWSELALWAYS,
                (fx, top, list_w, list_h),
                pid(ordinal, K_MAIN),
                Class::Name(LISTVIEW_CLASS),
                "",
            ));
            let mut end = top + list_h;
            if !inputs.is_empty() {
                end += 3;
            }
            for (i, input) in inputs.iter().enumerate().take(MAX_INPUTS) {
                let (label, is_text, browse) = match input {
                    ListInput::Text { label, .. } => (label, true, false),
                    ListInput::Choice { label, .. } => (label, false, false),
                    ListInput::File { label, .. } => (label, true, i < LIST_BROWSE_MAX),
                    // 入力欄を持たない列には、ラベルも欄も置かない
                    ListInput::ReadOnly => continue,
                };
                v.push(static_text(
                    (fx, end + 3, LABEL_W, LABEL_H),
                    pid(ordinal, K_INPUT_LABELS + i as i32),
                    label,
                ));
                let edit_w = if browse {
                    fw - LABEL_W - LIST_BROWSE_W - PART_GAP
                } else {
                    fw - LABEL_W
                };
                if browse {
                    push_button(
                        &mut v,
                        (fx + fw - LIST_BROWSE_W, end, LIST_BROWSE_W, BUTTON_H),
                        K_BROWSE + i as i32,
                        LIST_BROWSE_TEXT,
                    );
                }
                let rect = (
                    fx + LABEL_W,
                    end,
                    edit_w,
                    if is_text { BUTTON_H } else { COMBO_DROP_H },
                );
                v.push(if is_text {
                    item(
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
                        rect,
                        pid(ordinal, K_INPUTS + i as i32),
                        Class::Atom(CLASS_EDIT),
                        "",
                    )
                } else {
                    combo(rect, K_INPUTS + i as i32)
                });
                end += CHOICE_ROW_H;
            }
            for (j, (b, off)) in places.iter().enumerate().take(MAX_BUTTONS) {
                push_button(
                    &mut v,
                    (fx + fw - PART_BUTTON_W, top + off, PART_BUTTON_W, BUTTON_H),
                    K_BUTTONS + j as i32,
                    buttons.label(*b).unwrap_or(""),
                );
            }
            if let Some(e) = exchange {
                push_button_row(
                    &mut v,
                    m,
                    ordinal,
                    (fx, end),
                    fw,
                    [
                        (K_LIST_IMPORT, &e.import_button),
                        (K_LIST_EXPORT, &e.export_button),
                    ],
                );
                end += CHOICE_ROW_H;
            }
            (v, end - y)
        }
        SettingsField::Colors {
            theme_label,
            texts,
            exchange,
            ..
        } => {
            v.push(static_text(
                (fx, y + 3, label_w, LABEL_H),
                pid(ordinal, K_THEME_LABEL),
                theme_label,
            ));
            v.push(combo(
                (fx + label_w, y, fw - label_w, COMBO_DROP_H),
                K_THEME,
            ));
            let mut yy = y + CHOICE_ROW_H + 2;
            v.push(item(
                WS_TABSTOP
                    | WS_BORDER
                    | lvutil::LVS_REPORT
                    | lvutil::LVS_SINGLESEL
                    | lvutil::LVS_SHOWSELALWAYS,
                (fx, yy, fw, COLORS_LIST_H),
                pid(ordinal, K_MAIN),
                Class::Name(LISTVIEW_CLASS),
                "",
            ));
            yy += COLORS_LIST_H + 3;
            // 色分け/表示・太字・下線のチェックを横に並べる
            let mut x = fx;
            for (k, text) in [
                (K_TOGGLE, &texts.toggle_label),
                (K_BOLD, &texts.bold_label),
                (K_UNDERLINE, &texts.underline_label),
            ] {
                let w = (CHECK_BOX_W + m(text)).min(fx + fw - x);
                v.push(item(
                    WS_TABSTOP | BS_AUTOCHECKBOX,
                    (x, yy, w, CHECK_H),
                    pid(ordinal, k),
                    Class::Atom(CLASS_BUTTON),
                    text,
                ));
                x += w + RADIO_GAP;
            }
            yy += CHECK_ROW_H + 2;
            // 文字色・背景色: ボタンと色の見本
            let half = fw / 2;
            for (i, (bk, sk, text)) in [
                (K_FG_BUTTON, K_FG_SWATCH, &texts.fg_button),
                (K_BG_BUTTON, K_BG_SWATCH, &texts.bg_button),
            ]
            .into_iter()
            .enumerate()
            {
                let x = fx + i as i16 * half;
                let w = button_w(m, text, half - SWATCH_W - 8);
                push_button(&mut v, (x, yy, w, BUTTON_H), bk, text);
                v.push(item(
                    WS_TABSTOP | BS_OWNERDRAW,
                    (x + w + 2, yy, SWATCH_W, BUTTON_H),
                    pid(ordinal, sk),
                    Class::Atom(CLASS_BUTTON),
                    "",
                ));
            }
            yy += CHOICE_ROW_H;
            push_button(
                &mut v,
                (fx, yy, half - 2, BUTTON_H),
                K_UNIFY_FG,
                &texts.unify_fg_button,
            );
            push_button(
                &mut v,
                (fx + half + 2, yy, fw - half - 2, BUTTON_H),
                K_UNIFY_BG,
                &texts.unify_bg_button,
            );
            yy += CHOICE_ROW_H;
            push_button_row(
                &mut v,
                m,
                ordinal,
                (fx, yy),
                fw,
                [
                    (K_COLORS_IMPORT, &exchange.import_button),
                    (K_COLORS_EXPORT, &exchange.export_button),
                ],
            );
            yy += CHOICE_ROW_H;
            (v, yy - y)
        }
        SettingsField::KeywordSets {
            texts, exchange, ..
        } => {
            v.push(static_text(
                (fx, y + 3, label_w, LABEL_H),
                pid(ordinal, K_SET_LABEL),
                &texts.set_label,
            ));
            v.push(combo(
                (fx + label_w, y, fw - label_w, COMBO_DROP_H),
                K_COMBO,
            ));
            let mut yy = y + CHOICE_ROW_H;
            let third = (fw - 2 * 3) / 3;
            for (i, (k, text)) in [
                (K_CHANGE, &texts.change_button),
                (K_ADD_SET, &texts.add_set_button),
                (K_REMOVE_SET, &texts.remove_set_button),
            ]
            .into_iter()
            .enumerate()
            {
                push_button(
                    &mut v,
                    (fx + i as i16 * (third + 3), yy, third, BUTTON_H),
                    k,
                    text,
                );
            }
            yy += CHOICE_ROW_H;
            v.push(item(
                WS_TABSTOP
                    | WS_BORDER
                    | lvutil::LVS_LIST
                    | lvutil::LVS_SINGLESEL
                    | lvutil::LVS_SHOWSELALWAYS
                    | LVS_OWNERDATA,
                (fx, yy, fw - PART_BUTTON_W - PART_GAP, WORDS_LIST_H),
                pid(ordinal, K_MAIN),
                Class::Name(LISTVIEW_CLASS),
                "",
            ));
            for (i, (k, text)) in [
                (K_ADD_WORD, &texts.add_word_button),
                (K_EDIT_WORD, &texts.edit_word_button),
                (K_DELETE_WORD, &texts.delete_word_button),
                (K_TIDY, &texts.tidy_button),
            ]
            .into_iter()
            .enumerate()
            {
                push_button(
                    &mut v,
                    (
                        fx + fw - PART_BUTTON_W,
                        yy + i as i16 * BUTTON_STEP,
                        PART_BUTTON_W,
                        BUTTON_H,
                    ),
                    k,
                    text,
                );
            }
            yy += WORDS_LIST_H + 3;
            v.push(item(
                SS_LEFT | SS_NOPREFIX,
                (fx, yy, fw, LABEL_H),
                pid(ordinal, K_COUNT),
                Class::Atom(CLASS_STATIC),
                "",
            ));
            yy += LABEL_H + 2;
            v.push(item(
                WS_TABSTOP | BS_AUTOCHECKBOX,
                (fx, yy, fw, CHECK_H),
                pid(ordinal, K_CASE),
                Class::Atom(CLASS_BUTTON),
                &texts.case_label,
            ));
            yy += CHECK_ROW_H + 2;
            push_button_row(
                &mut v,
                m,
                ordinal,
                (fx, yy),
                fw,
                [
                    (K_SETS_IMPORT, &exchange.import_button),
                    (K_SETS_EXPORT, &exchange.export_button),
                ],
            );
            yy += CHOICE_ROW_H;
            (v, yy - y)
        }
        SettingsField::KeywordPick { label, button, .. } => {
            let bw = button_w(m, button, fw / 2);
            v.push(static_text(
                (fx, y + 3, label_w, LABEL_H),
                pid(ordinal, K_PICK_LABEL),
                label,
            ));
            v.push(combo(
                (fx + label_w, y, fw - label_w - bw - 2, COMBO_DROP_H),
                K_MAIN,
            ));
            push_button(
                &mut v,
                (fx + fw - bw, y, bw, BUTTON_H),
                K_PICK_BUTTON,
                button,
            );
            (v, CHOICE_ROW_H)
        }
        SettingsField::KeyBindings { texts } => keys::make(m, texts, ordinal, (fx, y), fw),
        SettingsField::CustomMenus { texts } => menus::make(m, texts, ordinal, (fx, y), fw),
        SettingsField::ToolbarSet { texts } => toolbar::make(m, texts, ordinal, (fx, y), fw),
        SettingsField::MainMenuTree { texts } => mainmenu::make(m, texts, ordinal, (fx, y), fw),
        _ => (v, 0),
    }
}

/// コントロールの高さ(対象外なら 0)
pub(super) fn height(m: Measure, field: &SettingsField, fw: i16) -> i16 {
    make(m, field, 0, 0, (0, 0), fw, LABEL_W).1
}

/// コントロールのテンプレート項目を `items` へ追加し、高さを返す
pub(super) fn build(
    m: Measure,
    field: &SettingsField,
    (ordinal, n): (usize, usize),
    at: (i16, i16),
    fw: i16,
    label_w: i16,
    items: &mut Vec<ItemDef>,
) -> i16 {
    let (v, h) = make(m, field, ordinal, n, at, fw, label_w);
    items.extend(v);
    h
}

// ---- 実行中の状態 ----

pub(super) struct ListPart {
    edit: ListEdit,
    /// 一覧を直接入れ替えている間(選びの変化の通知を無視する)
    busy: bool,
    on: bool,
}

pub(super) struct ColorsPart {
    edit: ColorsEdit,
    fonts: Option<Rc<lvutil::RowFonts>>,
    busy: bool,
    on: bool,
}

pub(super) struct SetsPart {
    sets: Vec<SetEdit>,
    current: usize,
    busy: bool,
    on: bool,
}

pub(super) struct PickPart {
    names: Vec<String>,
    on: bool,
}

/// コントロール状態。ウィンドウメッセージ送信中も共有されるため、内部状態を `RefCell` に収めて短時間だけ借用する
/// (借用中はメッセージ送信を行わないこと。送信先からの通知で同一状態が再借用されるため)
pub(super) enum Part {
    List(RefCell<ListPart>),
    Colors(RefCell<ColorsPart>),
    Sets(RefCell<SetsPart>),
    Pick(RefCell<PickPart>),
    Keys(RefCell<keys::KeysPart>),
    Menus(RefCell<menus::MenusPart>),
    Toolbar(toolbar::ToolbarPart),
    MainMenu(mainmenu::MainMenuPart),
}

/// コントロールの初期状態(対象外なら None)
pub(super) fn new_part(field: &SettingsField) -> Option<Rc<Part>> {
    Some(Rc::new(match field {
        SettingsField::List { rows, .. } => Part::List(RefCell::new(ListPart {
            edit: ListEdit::new(rows.clone()),
            busy: false,
            on: true,
        })),
        SettingsField::Colors { edit, .. } => Part::Colors(RefCell::new(ColorsPart {
            edit: edit.clone(),
            fonts: None,
            busy: false,
            on: true,
        })),
        SettingsField::KeywordSets { sets, selected, .. } => Part::Sets(RefCell::new(SetsPart {
            sets: sets.clone(),
            current: (*selected).min(sets.len().saturating_sub(1)),
            busy: false,
            on: true,
        })),
        SettingsField::KeywordPick { selected, .. } => Part::Pick(RefCell::new(PickPart {
            names: selected.clone(),
            on: true,
        })),
        SettingsField::KeyBindings { .. } => Part::Keys(RefCell::new(keys::KeysPart::default())),
        SettingsField::CustomMenus { .. } => Part::Menus(RefCell::new(menus::MenusPart::default())),
        SettingsField::ToolbarSet { .. } => Part::Toolbar(toolbar::ToolbarPart::default()),
        SettingsField::MainMenuTree { .. } => Part::MainMenu(mainmenu::MainMenuPart::default()),
        _ => return None,
    }))
}

/// コントロールの現在値。`heavy` が false の場合、大きな値(一覧・配色表・セット)は複製を避けて `Unused` を返す
/// (有効・無効の再適用ごとに語群全体をコピーしないため)
pub(super) fn value(part: &Part, heavy: bool) -> SettingsValue {
    match part {
        Part::List(p) if heavy => SettingsValue::List(p.borrow().edit.rows.clone()),
        Part::Colors(p) if heavy => SettingsValue::Colors(p.borrow().edit.clone()),
        Part::Sets(p) if heavy => SettingsValue::KeywordSets(p.borrow().sets.clone()),
        Part::Pick(p) => SettingsValue::KeywordNames(p.borrow().names.clone()),
        _ => SettingsValue::Unused,
    }
}

/// コントロール操作に必要なウィンドウハンドルとダイアログ状態の参照
pub(super) struct Ctx<'a> {
    /// コントロールが配置されたページウィンドウ
    pub page: HWND,
    /// 外側ダイアログ(OS ダイアログ・メッセージボックスの所有者)
    pub outer: HWND,
    /// フィールド通し番号
    pub n: usize,
    /// 複合コントロール連番
    pub ordinal: usize,
    /// メッセージボックスのタイトル
    pub title: &'a str,
    pub check_row: SettingsRowCheck<'a>,
    pub check_list: SettingsListCheck<'a>,
    /// キー割り当てコントロール用モデル API
    pub keys: Option<&'a dyn KeyBindingsModel>,
    /// カスタムメニューコントロール用モデル API
    pub menus: Option<&'a dyn CustomMenusModel>,
    /// ツールバーコントロール用モデル API
    pub toolbar: Option<&'a dyn ToolbarPageModel>,
    /// メインメニューコントロール用モデル API
    pub main_menu: Option<&'a dyn MainMenuPageModel>,
    /// インポート・エクスポート用ファイルダイアログ仕様
    pub files: Option<&'a dyn ImportExportFiles>,
    /// コントロール自身のインポート・エクスポート API
    pub exchange: Option<&'a dyn PartExchange>,
    /// ダイアログ状態(色選択ダイアログのカスタムカラー 16 色を一時的に借用するため)
    pub sp: Sp,
}

impl Ctx<'_> {
    pub(super) fn id(&self, k: i32) -> i32 {
        pid(self.ordinal, k)
    }

    pub(super) fn c(&self, k: i32) -> HWND {
        // SAFETY: page は処理中のダイアログのページ
        unsafe { GetDlgItem(Some(self.page), self.id(k)) }.unwrap_or_default()
    }

    pub(super) fn enable(&self, k: i32, on: bool) {
        let h = self.c(k);
        if !h.is_invalid() {
            // SAFETY: h はこのページのコントロール
            unsafe {
                let _ = EnableWindow(h, on);
            }
        }
    }

    pub(super) fn set_check(&self, k: i32, on: bool) {
        let state = if on { BST_CHECKED } else { BST_UNCHECKED };
        // SAFETY: page は処理中のダイアログのページ
        unsafe {
            SendDlgItemMessageW(self.page, self.id(k), BM_SETCHECK, WPARAM(state), LPARAM(0));
        }
    }

    pub(super) fn get_check(&self, k: i32) -> bool {
        // SAFETY: page は処理中のダイアログのページ
        unsafe {
            SendDlgItemMessageW(self.page, self.id(k), BM_GETCHECK, WPARAM(0), LPARAM(0)).0
                == BST_CHECKED as isize
        }
    }

    pub(super) fn combo_fill(&self, k: i32, options: &[String], selected: Option<usize>) {
        // SAFETY: page は処理中のダイアログのページ。文字列は呼び出しの間だけ有効
        unsafe {
            SendDlgItemMessageW(self.page, self.id(k), CB_RESETCONTENT, WPARAM(0), LPARAM(0));
            for o in options {
                let w = to_wide(o);
                SendDlgItemMessageW(
                    self.page,
                    self.id(k),
                    CB_ADDSTRING,
                    WPARAM(0),
                    LPARAM(w.as_ptr() as isize),
                );
            }
        }
        self.combo_select(k, selected);
    }

    fn combo_select(&self, k: i32, selected: Option<usize>) {
        // SAFETY: page は処理中のダイアログのページ
        unsafe {
            SendDlgItemMessageW(
                self.page,
                self.id(k),
                CB_SETCURSEL,
                WPARAM(selected.unwrap_or(usize::MAX)),
                LPARAM(0),
            );
        }
    }

    pub(super) fn combo_sel(&self, k: i32) -> Option<usize> {
        // SAFETY: page は処理中のダイアログのページ
        let r = unsafe {
            SendDlgItemMessageW(self.page, self.id(k), CB_GETCURSEL, WPARAM(0), LPARAM(0)).0
        };
        usize::try_from(r).ok()
    }

    pub(super) fn warn(&self, message: &str) {
        message_box(
            self.outer,
            message,
            self.title,
            MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONWARNING.0),
        );
    }

    /// 「はい」「いいえ」で確かめる。「はい」なら true
    pub(super) fn confirm(&self, message: &str) -> bool {
        message_box(
            self.outer,
            message,
            self.title,
            MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
        ) == IDYES
    }

    pub(super) fn inform(&self, message: &str) {
        message_box(
            self.outer,
            message,
            self.title,
            MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONINFORMATION.0),
        );
    }

    fn invalidate(&self, k: i32) {
        let h = self.c(k);
        // SAFETY: h はこのページのコントロール
        unsafe {
            let _ = InvalidateRect(Some(h), None, true);
        }
    }
}

/// コントロール初期化(ページウィンドウ生成後、初期値設定時に呼ぶ)
pub(super) fn init(cx: &Ctx, part: &Part, field: &SettingsField) {
    match (part, field) {
        (
            Part::List(p),
            SettingsField::List {
                columns,
                inputs,
                buttons,
                max_rows,
                ..
            },
        ) => {
            let list = cx.c(K_MAIN);
            lvutil::add_ext_style(list, lvutil::LVS_EX_FULLROWSELECT);
            let total = lvutil::column_total(list);
            for (i, c) in columns.iter().enumerate() {
                lvutil::add_column(list, i, &c.title, lvutil::column_width(total, c.width_pct));
            }
            for (i, input) in inputs.iter().enumerate().take(MAX_INPUTS) {
                match input {
                    ListInput::ReadOnly => {}
                    ListInput::Text { max_len, .. } | ListInput::File { max_len, .. } => {
                        // SAFETY: 入力欄はテンプレートで作ってある
                        unsafe {
                            SendDlgItemMessageW(
                                cx.page,
                                cx.id(K_INPUTS + i as i32),
                                EM_LIMITTEXT,
                                WPARAM(*max_len),
                                LPARAM(0),
                            );
                        }
                    }
                    ListInput::Choice { options, .. } => {
                        cx.combo_fill(K_INPUTS + i as i32, options, Some(0));
                    }
                }
            }
            list_fill(cx, p, inputs, buttons, *max_rows);
        }
        (
            Part::Colors(p),
            SettingsField::Colors {
                theme_labels,
                texts,
                ..
            },
        ) => {
            let dark = p.borrow().edit.theme == Theme::Dark;
            cx.combo_fill(K_THEME, theme_labels, Some(usize::from(dark)));
            let list = cx.c(K_MAIN);
            lvutil::add_ext_style(
                list,
                lvutil::LVS_EX_CHECKBOXES | lvutil::LVS_EX_FULLROWSELECT,
            );
            let total = lvutil::column_total(list);
            for (i, (title, pct)) in [
                (&texts.name_column, 50u8),
                (&texts.fg_column, 25),
                (&texts.bg_column, 25),
            ]
            .into_iter()
            .enumerate()
            {
                lvutil::add_column(list, i, title, lvutil::column_width(total, pct));
            }
            let labels: Vec<String> = {
                let mut b = p.borrow_mut();
                b.busy = true;
                b.edit.rows.iter().map(|r| r.label.clone()).collect()
            };
            for (i, label) in labels.into_iter().enumerate() {
                lvutil::add_row(list, i, &[label, String::new(), String::new()]);
            }
            colors_sync_checks(list, p);
            let fonts = Rc::new(lvutil::RowFonts::new(list));
            let has_rows = {
                let mut b = p.borrow_mut();
                b.fonts = Some(fonts);
                !b.edit.rows.is_empty()
            };
            lvutil::select_row(list, has_rows.then_some(0));
            p.borrow_mut().busy = false;
            colors_update(cx, p);
        }
        (Part::Sets(p), SettingsField::KeywordSets { limits, texts, .. }) => {
            sets_reload_combo(cx, p);
            sets_load(cx, p, limits, texts);
        }
        (
            Part::Pick(p),
            SettingsField::KeywordPick {
                none_text, sets, ..
            },
        ) => {
            pick_fill(cx, p, none_text, sets);
        }
        (Part::Keys(p), SettingsField::KeyBindings { texts }) => keys::init(cx, p, texts),
        (Part::Menus(p), SettingsField::CustomMenus { texts }) => menus::init(cx, p, texts),
        (Part::Toolbar(p), SettingsField::ToolbarSet { texts }) => toolbar::init(cx, p, texts),
        (Part::MainMenu(p), SettingsField::MainMenuTree { texts }) => mainmenu::init(cx, p, texts),
        _ => {}
    }
}

/// 有効・無効を適用する(`on` が false なら全コントロールを無効化し、true なら内部状態に合わせる)
pub(super) fn set_enabled(cx: &Ctx, part: &Part, field: &SettingsField, on: bool) {
    match (part, field) {
        (
            Part::List(p),
            SettingsField::List {
                label,
                inputs,
                buttons,
                max_rows,
                ..
            },
        ) => {
            p.borrow_mut().on = on;
            if !label.is_empty() {
                // ラベルのウィンドウ ID はページのフィールド通し番号基準
                // SAFETY: page は処理中のダイアログページ
                unsafe {
                    if let Ok(h) = GetDlgItem(Some(cx.page), ID_LABEL_BASE + cx.n as i32) {
                        let _ = EnableWindow(h, on);
                    }
                }
            }
            cx.enable(K_MAIN, on);
            for i in 0..inputs.len().min(MAX_INPUTS) {
                cx.enable(K_INPUTS + i as i32, on);
                cx.enable(K_INPUT_LABELS + i as i32, on);
                if i < LIST_BROWSE_MAX {
                    cx.enable(K_BROWSE + i as i32, on);
                }
            }
            cx.enable(K_LIST_IMPORT, on);
            cx.enable(K_LIST_EXPORT, on);
            list_buttons(cx, p, buttons, *max_rows);
        }
        (Part::Colors(p), SettingsField::Colors { .. }) => {
            p.borrow_mut().on = on;
            colors_update(cx, p);
        }
        (Part::Sets(p), SettingsField::KeywordSets { limits, texts, .. }) => {
            p.borrow_mut().on = on;
            sets_update(cx, p, limits, texts);
        }
        (Part::Pick(p), SettingsField::KeywordPick { .. }) => {
            p.borrow_mut().on = on;
            for k in [K_MAIN, K_PICK_BUTTON, K_PICK_LABEL] {
                cx.enable(k, on);
            }
        }
        (Part::Keys(p), SettingsField::KeyBindings { .. }) => keys::set_enabled(cx, p, on),
        (Part::Menus(p), SettingsField::CustomMenus { .. }) => menus::set_enabled(cx, p, on),
        (Part::Toolbar(p), SettingsField::ToolbarSet { .. }) => toolbar::set_enabled(cx, p, on),
        (Part::MainMenu(p), SettingsField::MainMenuTree { .. }) => mainmenu::set_enabled(cx, p, on),
        _ => {}
    }
}

/// ボタンを使える・使えないにする。押したボタンが使えなくなったとき、フォーカスは一覧へ移す
pub(super) fn enable_button(cx: &Ctx, k: i32, on: bool) {
    let h = cx.c(k);
    if h.is_invalid() {
        return;
    }
    // SAFETY: h はこのページのコントロール
    unsafe {
        if !on && GetFocus() == h {
            let _ = SetFocus(Some(cx.c(K_MAIN)));
        }
        let _ = EnableWindow(h, on);
    }
}

// ---- 一覧の編集 ----

fn list_fill(
    cx: &Ctx,
    p: &RefCell<ListPart>,
    inputs: &[ListInput],
    buttons: &ListButtons,
    max_rows: usize,
) {
    let list = cx.c(K_MAIN);
    // 一覧へ設定するデータは借用中に取り出し、ウィンドウ操作は借用終了後に行う
    let (rows, selected) = {
        let mut b = p.borrow_mut();
        b.busy = true;
        (b.edit.rows.clone(), b.edit.selected)
    };
    lvutil::clear_rows(list);
    for (r, row) in rows.iter().enumerate() {
        lvutil::add_row(list, r, &list_display(inputs, row));
    }
    lvutil::select_row(list, selected);
    p.borrow_mut().busy = false;
    list_load_inputs(cx, p, inputs);
    list_buttons(cx, p, buttons, max_rows);
}

/// 選んでいる行の内容を入力欄へ(選んでいなければ空に)
fn list_load_inputs(cx: &Ctx, p: &RefCell<ListPart>, inputs: &[ListInput]) {
    let cells: Vec<String> = {
        let b = p.borrow();
        let row = b.edit.selected.and_then(|i| b.edit.rows.get(i));
        (0..inputs.len().min(MAX_INPUTS))
            .map(|i| row.and_then(|r| r.get(i)).cloned().unwrap_or_default())
            .collect()
    };
    for (i, (input, cell)) in inputs.iter().zip(&cells).enumerate() {
        let k = K_INPUTS + i as i32;
        match input {
            ListInput::Text { .. } | ListInput::File { .. } => set_text(cx.page, cx.id(k), cell),
            ListInput::ReadOnly => {}
            ListInput::Choice { .. } => {
                cx.combo_select(k, Some(cell.parse::<usize>().unwrap_or(0)));
            }
        }
    }
}

/// 入力欄の内容(列と同じ並び。コンボは選んだ番号の 10 進)
fn list_read_inputs(cx: &Ctx, inputs: &[ListInput]) -> Vec<String> {
    inputs
        .iter()
        .enumerate()
        .take(MAX_INPUTS)
        .map(|(i, input)| {
            let k = K_INPUTS + i as i32;
            match input {
                ListInput::Text { .. } | ListInput::File { .. } => get_text(cx.page, cx.id(k)),
                // 入力欄を持たない列の値は、空の文字
                ListInput::ReadOnly => String::new(),
                ListInput::Choice { .. } => cx.combo_sel(k).unwrap_or(0).to_string(),
            }
        })
        .collect()
}

fn list_buttons(cx: &Ctx, p: &RefCell<ListPart>, buttons: &ListButtons, max_rows: usize) {
    let (places, _) = list_button_places(buttons);
    let (on_all, len, selected) = {
        let b = p.borrow();
        (b.on, b.edit.rows.len(), b.edit.selected)
    };
    for (j, (b, _)) in places.iter().enumerate().take(MAX_BUTTONS) {
        let on = on_all && list_button_flags(len, selected, max_rows, *b);
        enable_button(cx, K_BUTTONS + j as i32, on);
    }
}

/// ファイルの参照の入力欄(`i` 番目)の「...」: ファイルのダイアログで選んだパスを、その入力欄に入れる。
/// 最初のフォルダーは、入力欄の文字が今あるフォルダーの中のファイルのときだけ、そのフォルダー
fn list_browse(cx: &Ctx, inputs: &[ListInput], i: usize) {
    let Some(ListInput::File { title, filters, .. }) = inputs.get(i) else {
        return;
    };
    let current = get_text(cx.page, cx.id(K_INPUTS + i as i32));
    let folder = Path::new(current.trim())
        .parent()
        .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
        .map(Path::to_path_buf);
    let spec = DialogSpec {
        title: title.clone(),
        filters: filters.clone(),
        folder,
        ..DialogSpec::default()
    };
    let owner = NativeWindow(cx.page.0 as isize);
    if let Ok(Some(path)) = WinFileDialog.open_file(owner, &spec) {
        set_text(
            cx.page,
            cx.id(K_INPUTS + i as i32),
            &path.display().to_string(),
        );
    }
}

/// 削除のキーで消せるか(使える状態で、選んでいる行の削除が許されるとき)
fn list_can_delete(p: &RefCell<ListPart>, max_rows: usize) -> bool {
    let b = p.borrow();
    b.on && list_button_flags(
        b.edit.rows.len(),
        b.edit.selected,
        max_rows,
        ListButton::Delete,
    )
}

fn list_press(
    cx: &Ctx,
    p: &RefCell<ListPart>,
    (inputs, buttons, max_rows): (&[ListInput], &ListButtons, usize),
    button: ListButton,
) {
    let input = list_read_inputs(cx, inputs);
    let (check_row, check_list, n) = (cx.check_row, cx.check_list, cx.n);
    // 行の追加・更新時は既存行全体も含めた検証を先に行う(呼び出し側関数。メッセージ送信はしない)
    let listed = if matches!(
        button,
        ListButton::Insert | ListButton::Append | ListButton::Update
    ) {
        let b = p.borrow();
        let updating = if button == ListButton::Update {
            b.edit.selected
        } else {
            None
        };
        check_list(n, &b.edit.rows, updating, &input)
    } else {
        None
    };
    // 行単体の検証(呼び出し側関数。メッセージ送信はしない)は借用内で行う
    let pressed = match listed {
        Some(message) => Err(message),
        None => p
            .borrow_mut()
            .edit
            .press(button, &input, max_rows, &|row| check_row(n, row)),
    };
    match pressed {
        Err(message) => {
            cx.warn(&message);
            // 誤りの入力欄へ戻る
            let first = if inputs.is_empty() { K_MAIN } else { K_INPUTS };
            let h = cx.c(first);
            // SAFETY: h はこのページのコントロール
            unsafe {
                let _ = SetFocus(Some(h));
            }
        }
        Ok(true) => list_fill(cx, p, inputs, buttons, max_rows),
        Ok(false) => {}
    }
}

// ---- 色の表 ----

/// 行のチェックの印を、状態に合わせる(印の無い行は 0)
fn colors_sync_checks(list: HWND, p: &RefCell<ColorsPart>) {
    let images: Vec<_> = p
        .borrow()
        .edit
        .rows
        .iter()
        .map(|row| match row.toggle {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        })
        .collect();
    for (i, image) in images.into_iter().enumerate() {
        lvutil::set_check_image(list, i, image);
    }
}

fn colors_selected(cx: &Ctx, p: &RefCell<ColorsPart>) -> Option<usize> {
    let selected = lvutil::selected_row(cx.c(K_MAIN));
    selected.filter(|&r| r < p.borrow().edit.rows.len())
}

/// 一覧下部のコントロールを選択行の状態に合わせる
fn colors_update(cx: &Ctx, p: &RefCell<ColorsPart>) {
    let sel = colors_selected(cx, p);
    let (toggle, item, on, has_rows) = {
        let b = p.borrow();
        (
            sel.and_then(|r| b.edit.rows.get(r)).and_then(|r| r.toggle),
            sel.and_then(|r| b.edit.item(r)),
            b.on,
            !b.edit.rows.is_empty(),
        )
    };
    let has = on && sel.is_some();
    for k in [
        K_THEME_LABEL,
        K_THEME,
        K_MAIN,
        K_COLORS_IMPORT,
        K_COLORS_EXPORT,
    ] {
        cx.enable(k, on);
    }
    cx.enable(K_TOGGLE, on && toggle.is_some());
    cx.set_check(K_TOGGLE, toggle.unwrap_or(false));
    cx.enable(K_BOLD, has);
    cx.set_check(K_BOLD, item.is_some_and(|i| i.bold));
    cx.enable(K_UNDERLINE, has);
    cx.set_check(K_UNDERLINE, item.is_some_and(|i| i.underline));
    for k in [K_FG_BUTTON, K_BG_BUTTON, K_FG_SWATCH, K_BG_SWATCH] {
        cx.enable(k, has);
    }
    cx.invalidate(K_FG_SWATCH);
    cx.invalidate(K_BG_SWATCH);
    let unify = on && has_rows;
    cx.enable(K_UNIFY_FG, unify);
    cx.enable(K_UNIFY_BG, unify);
}

/// 一覧の表示・チェック状態・下部コントロールを編集状態に合わせる
fn colors_refresh(cx: &Ctx, p: &RefCell<ColorsPart>) {
    let list = cx.c(K_MAIN);
    p.borrow_mut().busy = true;
    colors_sync_checks(list, p);
    p.borrow_mut().busy = false;
    lvutil::redraw_all(list);
    colors_update(cx, p);
}

/// 行の色を色選択ダイアログで変更する。カスタムカラーはダイアログ中のみローカル変数へコピーして使い、終了後に戻す
fn colors_pick(cx: &Ctx, p: &RefCell<ColorsPart>, row: usize, side: ColorSide) {
    let item = p.borrow().edit.item(row);
    let Some(item) = item else {
        return;
    };
    let current = match side {
        ColorSide::Fg => item.fg,
        ColorSide::Bg => item.bg,
    };
    let mut custom = cx.sp.with(|s| s.custom_colors);
    let picked = lvutil::pick_color(cx.outer, current, &mut custom);
    cx.sp.with(|s| s.custom_colors = custom);
    if let Some(color) = picked {
        p.borrow_mut().edit.set_color(row, side, color);
        colors_refresh(cx, p);
    }
}

fn colors_unify(
    cx: &Ctx,
    p: &RefCell<ColorsPart>,
    texts: &reppuu_platform::ColorsTexts,
    side: ColorSide,
) {
    let row = colors_selected(cx, p).unwrap_or(0);
    let spec = {
        let b = p.borrow();
        let Some(item) = b.edit.item(row) else {
            return;
        };
        let color = match side {
            ColorSide::Fg => item.fg,
            ColorSide::Bg => item.bg,
        };
        b.edit.unify_spec(side, color, &texts.unify)
    };
    if let Ok(Some(o)) = small::show_unify(cx.outer, &spec) {
        p.borrow_mut().edit.unify(side, o.color, &o.checks);
        colors_refresh(cx, p);
    }
}

// ---- 強調キーワードのセット ----

fn sets_reload_combo(cx: &Ctx, p: &RefCell<SetsPart>) {
    let (names, current): (Vec<String>, Option<usize>) = {
        let b = p.borrow();
        (
            b.sets.iter().map(|s| s.name.clone()).collect(),
            (!b.sets.is_empty()).then_some(b.current),
        )
    };
    cx.combo_fill(K_COMBO, &names, current);
}

fn sets_selected_word(cx: &Ctx, p: &RefCell<SetsPart>) -> Option<usize> {
    let len = {
        let b = p.borrow();
        b.sets.get(b.current).map_or(0, |s| s.words.len())
    };
    lvutil::selected_row(cx.c(K_MAIN)).filter(|&r| r < len)
}

/// 部品の使える・使えない・件数・区別のチェックを、今のセットに合わせる
fn sets_update(cx: &Ctx, p: &RefCell<SetsPart>, limits: &KeywordLimits, texts: &KeywordTexts) {
    let word = sets_selected_word(cx, p).is_some();
    // ウィンドウへ反映する値は借用中に確定させる
    let (on, has, can_set, can_word, has_words, count_text, distinguish) = {
        let b = p.borrow();
        let cur = b.sets.get(b.current);
        let on = b.on;
        (
            on,
            on && cur.is_some(),
            on && can_add_set(&b.sets, limits),
            on && cur.is_some_and(|s| can_add_word(s, limits)),
            on && cur.is_some_and(|s| !s.words.is_empty()),
            texts.count_text(cur.map_or(0, |s| s.words.len()), limits),
            cur.is_some_and(|s| !s.ignore_case),
        )
    };
    cx.enable(K_COMBO, has);
    cx.enable(K_CHANGE, has);
    cx.enable(K_ADD_SET, can_set);
    cx.enable(K_REMOVE_SET, has);
    cx.enable(K_MAIN, has);
    cx.enable(K_ADD_WORD, can_word);
    cx.enable(K_EDIT_WORD, on && word);
    cx.enable(K_DELETE_WORD, on && word);
    cx.enable(K_TIDY, has);
    cx.enable(K_CASE, has);
    cx.enable(K_COUNT, on);
    enable_button(cx, K_SETS_IMPORT, can_word);
    enable_button(cx, K_SETS_EXPORT, has_words);
    set_text(cx.page, cx.id(K_COUNT), &count_text);
    cx.set_check(K_CASE, distinguish);
}

/// 今のセットの語の一覧を入れ直す(選びは外す)。`select` があればその行を選ぶ
fn sets_words_changed(
    cx: &Ctx,
    p: &RefCell<SetsPart>,
    limits: &KeywordLimits,
    texts: &KeywordTexts,
    select: Option<usize>,
) {
    let list = cx.c(K_MAIN);
    let count = {
        let mut b = p.borrow_mut();
        b.busy = true;
        b.sets.get(b.current).map_or(0, |s| s.words.len())
    };
    lvutil::set_item_count(list, count);
    lvutil::select_row(list, select);
    p.borrow_mut().busy = false;
    lvutil::redraw_all(list);
    sets_update(cx, p, limits, texts);
}

fn sets_load(cx: &Ctx, p: &RefCell<SetsPart>, limits: &KeywordLimits, texts: &KeywordTexts) {
    sets_words_changed(cx, p, limits, texts, None);
}

/// 1 行入力で、名前・語を聞く
fn ask_text(
    cx: &Ctx,
    texts: &KeywordTexts,
    (title, prompt, initial, max_len): (&str, &str, &str, usize),
    validate: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    small::ask_line(
        cx.outer,
        (title, prompt, initial, max_len),
        (&texts.ok_text, &texts.cancel_text),
        validate,
    )
}

fn sets_command(cx: &Ctx, p: &RefCell<SetsPart>, field: &SettingsField, k: i32, code: u32) {
    let SettingsField::KeywordSets { limits, texts, .. } = field else {
        return;
    };
    let word_max = limits.word_len_max * 2;
    // 1 行入力の検証は入力ダイアログ表示中に呼ばれるため、その都度短時間だけ借用してセットを調べる
    match (k, code) {
        (K_COMBO, CBN_SELCHANGE) => {
            if let Some(i) = cx.combo_sel(K_COMBO).filter(|&i| i < p.borrow().sets.len()) {
                p.borrow_mut().current = i;
                sets_load(cx, p, limits, texts);
            }
        }
        (K_CASE, BN_CLICKED) => {
            let distinguish = cx.get_check(K_CASE);
            let mut g = p.borrow_mut();
            let b = &mut *g;
            if let Some(s) = b.sets.get_mut(b.current) {
                s.ignore_case = !distinguish;
            }
        }
        (K_CHANGE, BN_CLICKED) => {
            let (name, current) = {
                let b = p.borrow();
                let Some(cur) = b.sets.get(b.current) else {
                    return;
                };
                (cur.name.clone(), b.current)
            };
            let validate = |s: &str| {
                check_set_name(&p.borrow().sets, Some(current), s, limits)
                    .err()
                    .map(|e| texts.message(e, limits))
            };
            let asked = ask_text(
                cx,
                texts,
                (
                    &texts.rename_set_title,
                    &texts.set_name_prompt,
                    &name,
                    limits.name_len_max,
                ),
                &validate,
            );
            if let Some(name) = asked {
                let renamed = rename_set(&mut p.borrow_mut().sets, current, &name, limits).is_ok();
                if renamed {
                    sets_reload_combo(cx, p);
                }
            }
        }
        (K_ADD_SET, BN_CLICKED) => {
            let validate = |s: &str| {
                check_set_name(&p.borrow().sets, None, s, limits)
                    .err()
                    .map(|e| texts.message(e, limits))
            };
            let asked = ask_text(
                cx,
                texts,
                (
                    &texts.add_set_title,
                    &texts.set_name_prompt,
                    "",
                    limits.name_len_max,
                ),
                &validate,
            );
            if let Some(name) = asked {
                let added = add_set(&mut p.borrow_mut().sets, &name, limits);
                if let Ok(at) = added {
                    p.borrow_mut().current = at;
                    sets_reload_combo(cx, p);
                    sets_load(cx, p, limits, texts);
                }
            }
        }
        (K_REMOVE_SET, BN_CLICKED) => {
            let name = {
                let b = p.borrow();
                let Some(cur) = b.sets.get(b.current) else {
                    return;
                };
                cur.name.clone()
            };
            let question = texts.remove_set_confirm.replace("{name}", &name);
            if message_box(
                cx.outer,
                &question,
                cx.title,
                MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
            ) == IDYES
            {
                {
                    let mut g = p.borrow_mut();
                    let b = &mut *g;
                    remove_set(&mut b.sets, b.current);
                    b.current = b.current.min(b.sets.len().saturating_sub(1));
                }
                sets_reload_combo(cx, p);
                sets_load(cx, p, limits, texts);
            }
        }
        (K_ADD_WORD, BN_CLICKED) => {
            let has_set = {
                let b = p.borrow();
                b.sets.get(b.current).is_some()
            };
            if !has_set {
                return;
            }
            let validate = |s: &str| {
                let b = p.borrow();
                b.sets.get(b.current).and_then(|set| {
                    set.validate_word(s, None, limits)
                        .err()
                        .map(|e| texts.message(e, limits))
                })
            };
            let asked = ask_text(
                cx,
                texts,
                (&texts.add_word_title, &texts.word_prompt, "", word_max),
                &validate,
            );
            if let Some(word) = asked {
                let added = {
                    let mut g = p.borrow_mut();
                    let b = &mut *g;
                    b.sets[b.current].add_word(&word, limits)
                };
                if let Ok(at) = added {
                    sets_words_changed(cx, p, limits, texts, Some(at));
                }
            }
        }
        (K_EDIT_WORD, BN_CLICKED) => sets_edit_word(cx, p, limits, texts),
        (K_DELETE_WORD, BN_CLICKED) => sets_delete_word(cx, p, limits, texts),
        (K_TIDY, BN_CLICKED) => {
            let removed = {
                let mut g = p.borrow_mut();
                let b = &mut *g;
                b.sets.get_mut(b.current).map(|set| set.tidy(limits))
            };
            if let Some(removed) = removed {
                sets_words_changed(cx, p, limits, texts, None);
                cx.inform(&texts.tidy_result.replace("{count}", &removed.to_string()));
            }
        }
        _ => {}
    }
}

fn sets_edit_word(cx: &Ctx, p: &RefCell<SetsPart>, limits: &KeywordLimits, texts: &KeywordTexts) {
    let Some(index) = sets_selected_word(cx, p) else {
        return;
    };
    let initial = {
        let b = p.borrow();
        b.sets[b.current].words[index].clone()
    };
    // 1 行入力の検証は入力ダイアログ表示中に呼ばれるため、その都度短時間だけ借用してセットを調べる
    let validate = |s: &str| {
        let b = p.borrow();
        b.sets.get(b.current).and_then(|set| {
            set.validate_word(s, Some(index), limits)
                .err()
                .map(|e| texts.message(e, limits))
        })
    };
    let asked = ask_text(
        cx,
        texts,
        (
            &texts.edit_word_title,
            &texts.word_prompt,
            &initial,
            limits.word_len_max * 2,
        ),
        &validate,
    );
    if let Some(word) = asked {
        let edited = {
            let mut g = p.borrow_mut();
            let b = &mut *g;
            b.sets[b.current].edit_word(index, &word, limits)
        };
        if let Ok(at) = edited {
            sets_words_changed(cx, p, limits, texts, Some(at));
        }
    }
}

fn sets_delete_word(cx: &Ctx, p: &RefCell<SetsPart>, limits: &KeywordLimits, texts: &KeywordTexts) {
    let Some(index) = sets_selected_word(cx, p) else {
        return;
    };
    let select = {
        let mut g = p.borrow_mut();
        let b = &mut *g;
        let set = &mut b.sets[b.current];
        set.remove_word(index);
        let next = index.min(set.words.len().saturating_sub(1));
        (!set.words.is_empty()).then_some(next)
    };
    sets_words_changed(cx, p, limits, texts, select);
}

// ---- 強調キーワードの選択 ----

fn pick_fill(cx: &Ctx, p: &RefCell<PickPart>, none_text: &str, sets: &[String]) {
    let mut options = vec![none_text.to_string()];
    options.extend(sets.iter().cloned());
    pick_show(cx, p, sets, &options);
}

/// コンボを作り直して、1 つ目の名前を選ぶ
fn pick_show(cx: &Ctx, p: &RefCell<PickPart>, sets: &[String], options: &[String]) {
    let at = p
        .borrow()
        .names
        .first()
        .and_then(|n| sets.iter().position(|s| s == n))
        .map_or(0, |i| i + 1);
    cx.combo_fill(K_MAIN, options, Some(at));
}

fn pick_command(cx: &Ctx, p: &RefCell<PickPart>, field: &SettingsField, k: i32, code: u32) {
    let SettingsField::KeywordPick {
        none_text,
        sets,
        dialog,
        ..
    } = field
    else {
        return;
    };
    match (k, code) {
        (K_MAIN, CBN_SELCHANGE) => {
            if let Some(i) = cx.combo_sel(K_MAIN) {
                let first = i.checked_sub(1).and_then(|j| sets.get(j)).cloned();
                let mut b = p.borrow_mut();
                b.names = set_first_name(&b.names, first);
            }
        }
        (K_PICK_BUTTON, BN_CLICKED) => {
            let names = p.borrow().names.clone();
            let spec = keyword_pick_spec(dialog, none_text, sets, &names);
            let owner = NativeWindow(cx.outer.0 as isize);
            // 小型ダイアログ表示中はメッセージフックの所有者を差し替える(終了後に `MsgHook` が復元する)
            let result = WinSettingsDialog.show(
                owner,
                &spec,
                &|_| None,
                &|_| None,
                &|_, _| String::new(),
                SettingsChecks::NONE,
            );
            if let Ok(Some(o)) = result
                && matches!(o.action, SettingsAction::Ok)
            {
                p.borrow_mut().names = keyword_pick_names(&o.values, sets);
                let mut options = vec![none_text.to_string()];
                options.extend(sets.iter().cloned());
                pick_show(cx, p, sets, &options);
            }
        }
        _ => {}
    }
}

// ---- インポート・エクスポート ----

/// ファイルを選択し、現在値 `current` をモデル API で読み込む。更新値があれば `apply` で適用後に通知文を表示する。
/// コントロール状態は借用していないこと(ファイルダイアログとメッセージボックスを表示するため)
fn exchange_import(
    cx: &Ctx,
    texts: &SettingsFileTexts,
    current: SettingsValue,
    apply: impl FnOnce(SettingsValue),
) {
    let (Some(files), Some(exchange)) = (cx.files, cx.exchange) else {
        return;
    };
    let Some(path) = choose_import_file(cx.outer, texts, files) else {
        return;
    };
    let reply = exchange.import(cx.n, &current, &path);
    let replaced = reply.value.is_some();
    if let Some(value) = reply.value {
        apply(value);
    }
    if let Some(message) = reply.message {
        if replaced {
            cx.inform(&message);
        } else {
            cx.warn(&message);
        }
    }
}

/// 今の値 `current` を書き出す
fn exchange_export(cx: &Ctx, texts: &SettingsFileTexts, current: SettingsValue) {
    let Some(exchange) = cx.exchange else {
        return;
    };
    let mut texts = texts.clone();
    if let Some(name) = exchange.export_file_name(cx.n, &current) {
        texts.export_file_name = name;
    }
    export_file(cx, &texts, |path| exchange.export(cx.n, &current, path));
}

/// 一覧の編集のインポート(`K_LIST_IMPORT`)・エクスポート(`K_LIST_EXPORT`)
fn list_exchange(cx: &Ctx, p: &RefCell<ListPart>, field: &SettingsField, k: i32) {
    let SettingsField::List {
        inputs,
        buttons,
        max_rows,
        exchange: Some(exchange),
        ..
    } = field
    else {
        return;
    };
    let current = SettingsValue::List(p.borrow().edit.rows.clone());
    if k == K_LIST_EXPORT {
        exchange_export(cx, &exchange.file, current);
        return;
    }
    exchange_import(cx, &exchange.file, current, |value| {
        if let SettingsValue::List(rows) = value {
            p.borrow_mut().edit = ListEdit::new(rows);
            list_fill(cx, p, inputs, buttons, *max_rows);
        }
    });
}

fn colors_import(cx: &Ctx, p: &RefCell<ColorsPart>, texts: &SettingsFileTexts) {
    let current = SettingsValue::Colors(p.borrow().edit.clone());
    exchange_import(cx, texts, current, |value| {
        if let SettingsValue::Colors(edit) = value {
            p.borrow_mut().edit = edit;
            colors_refresh(cx, p);
        }
    });
}

/// 強調キーワードのインポート・エクスポート: 値は、選んでいるセット 1 つだけの並びで渡す
fn sets_exchange(cx: &Ctx, p: &RefCell<SetsPart>, field: &SettingsField, k: i32) {
    let SettingsField::KeywordSets {
        limits,
        texts,
        exchange,
        ..
    } = field
    else {
        return;
    };
    let current = {
        let b = p.borrow();
        let Some(set) = b.sets.get(b.current) else {
            return;
        };
        SettingsValue::KeywordSets(vec![set.clone()])
    };
    if k == K_SETS_EXPORT {
        exchange_export(cx, &exchange.file, current);
        return;
    }
    exchange_import(cx, &exchange.file, current, |value| {
        if let SettingsValue::KeywordSets(mut sets) = value
            && let Some(set) = sets.pop()
        {
            {
                let mut g = p.borrow_mut();
                let b = &mut *g;
                if let Some(slot) = b.sets.get_mut(b.current) {
                    *slot = set;
                }
            }
            sets_load(cx, p, limits, texts);
        }
    });
}

// ---- ウィンドウ通知ディスパッチ ----

/// ボタン・コンボ通知(`WM_COMMAND`)。処理したら true
pub(super) fn command(cx: &Ctx, part: &Part, field: &SettingsField, k: i32, code: u32) -> bool {
    match (part, field) {
        (
            Part::List(p),
            SettingsField::List {
                inputs,
                buttons,
                max_rows,
                ..
            },
        ) => {
            if code == BN_CLICKED && (k == K_LIST_IMPORT || k == K_LIST_EXPORT) {
                list_exchange(cx, p, field, k);
            } else if code == BN_CLICKED && k >= K_BROWSE {
                list_browse(cx, inputs, (k - K_BROWSE) as usize);
            } else if code == BN_CLICKED && k >= K_BUTTONS {
                let (places, _) = list_button_places(buttons);
                if let Some((b, _)) = places.get((k - K_BUTTONS) as usize) {
                    list_press(cx, p, (inputs, buttons, *max_rows), *b);
                }
            }
            true
        }
        (
            Part::Colors(p),
            SettingsField::Colors {
                texts, exchange, ..
            },
        ) => {
            match (k, code) {
                (K_COLORS_IMPORT, BN_CLICKED) => colors_import(cx, p, &exchange.file),
                (K_COLORS_EXPORT, BN_CLICKED) => {
                    let current = SettingsValue::Colors(p.borrow().edit.clone());
                    exchange_export(cx, &exchange.file, current);
                }
                _ => colors_command(cx, p, texts, k, code),
            }
            true
        }
        (Part::Sets(p), SettingsField::KeywordSets { .. }) => {
            if code == BN_CLICKED && (k == K_SETS_IMPORT || k == K_SETS_EXPORT) {
                sets_exchange(cx, p, field, k);
            } else {
                sets_command(cx, p, field, k, code);
            }
            true
        }
        (Part::Pick(p), SettingsField::KeywordPick { .. }) => {
            pick_command(cx, p, field, k, code);
            true
        }
        (Part::Keys(p), SettingsField::KeyBindings { texts }) => {
            keys::command(cx, p, texts, k, code);
            true
        }
        (Part::Menus(p), SettingsField::CustomMenus { texts }) => {
            menus::command(cx, p, texts, k, code);
            true
        }
        (Part::Toolbar(p), SettingsField::ToolbarSet { texts }) => {
            toolbar::command(cx, p, texts, k, code);
            true
        }
        (Part::MainMenu(p), SettingsField::MainMenuTree { texts }) => {
            mainmenu::command(cx, p, texts, k, code);
            true
        }
        _ => false,
    }
}

fn colors_command(
    cx: &Ctx,
    p: &RefCell<ColorsPart>,
    texts: &reppuu_platform::ColorsTexts,
    k: i32,
    code: u32,
) {
    let sel = colors_selected(cx, p);
    match (k, code) {
        (K_THEME, CBN_SELCHANGE) => {
            if let Some(i) = cx.combo_sel(K_THEME) {
                p.borrow_mut().edit.theme = if i == 1 { Theme::Dark } else { Theme::Light };
                colors_refresh(cx, p);
            }
        }
        (K_TOGGLE, BN_CLICKED) => {
            if let Some(r) = sel {
                let on = cx.get_check(K_TOGGLE);
                p.borrow_mut().edit.set_toggle(r, on);
                colors_refresh(cx, p);
            }
        }
        (K_BOLD, BN_CLICKED) => {
            if let Some(r) = sel {
                let on = cx.get_check(K_BOLD);
                p.borrow_mut().edit.set_bold(r, on);
                colors_refresh(cx, p);
            }
        }
        (K_UNDERLINE, BN_CLICKED) => {
            if let Some(r) = sel {
                let on = cx.get_check(K_UNDERLINE);
                p.borrow_mut().edit.set_underline(r, on);
                colors_refresh(cx, p);
            }
        }
        (K_FG_BUTTON | K_FG_SWATCH, BN_CLICKED) => {
            if let Some(r) = sel {
                colors_pick(cx, p, r, ColorSide::Fg);
            }
        }
        (K_BG_BUTTON | K_BG_SWATCH, BN_CLICKED) => {
            if let Some(r) = sel {
                colors_pick(cx, p, r, ColorSide::Bg);
            }
        }
        (K_UNIFY_FG, BN_CLICKED) => colors_unify(cx, p, texts, ColorSide::Fg),
        (K_UNIFY_BG, BN_CLICKED) => colors_unify(cx, p, texts, ColorSide::Bg),
        _ => {}
    }
}

/// 一覧通知(`WM_NOTIFY`)。処理したら戻り値を返す。`k` は通知元コントロールの役割 ID
/// (主ウィンドウ以外から通知が来るのは、複数の一覧を持つ複合コントロールのみ)
///
/// # Safety
/// `lparam` は一覧コントロールからの通知 `NMHDR` を指す
pub(super) unsafe fn notify(
    cx: &Ctx,
    part: &Part,
    field: &SettingsField,
    (k, code): (i32, u32),
    lparam: LPARAM,
) -> Option<isize> {
    if k != K_MAIN
        && !matches!(
            part,
            Part::Keys(_) | Part::Menus(_) | Part::Toolbar(_) | Part::MainMenu(_)
        )
    {
        return None;
    }
    // SAFETY: 呼び出し側が保証する。通知ごとに、その通知の構造体として読む
    unsafe {
        match (part, field) {
            (
                Part::List(p),
                SettingsField::List {
                    inputs,
                    buttons,
                    max_rows,
                    ..
                },
            ) => {
                let busy = p.borrow().busy;
                if code == LVN_ITEMCHANGED && !busy {
                    if lvutil::selection_changed(lparam) {
                        let selected = lvutil::selected_row(cx.c(K_MAIN));
                        p.borrow_mut().edit.selected = selected;
                        list_load_inputs(cx, p, inputs);
                        list_buttons(cx, p, buttons, *max_rows);
                    }
                } else if code == LVN_KEYDOWN
                    && lvutil::key_of(lparam) == VK_DELETE_KEY
                    && list_can_delete(p, *max_rows)
                    && buttons.delete.is_some()
                {
                    list_press(cx, p, (inputs, buttons, *max_rows), ListButton::Delete);
                }
                Some(0)
            }
            (Part::Colors(p), SettingsField::Colors { .. }) => {
                Some(colors_notify(cx, p, code, lparam))
            }
            (Part::Sets(p), SettingsField::KeywordSets { limits, texts, .. }) => {
                if code == LVN_GETDISPINFOW {
                    // 語を読んで応答するのみ(ウィンドウメッセージは送らない)のため、応答中は読み取り借用を保持する
                    let b = p.borrow();
                    let words = b.sets.get(b.current).map(|s| &s.words);
                    lvutil::answer_disp_info(lparam, |row| words.and_then(|w| w.get(row)).cloned());
                } else if code == LVN_ODFINDITEMW {
                    // 打った文字で始まる語を探す(見つからなければ -1)
                    let b = p.borrow();
                    let words = b
                        .sets
                        .get(b.current)
                        .map_or(&[][..], |s| s.words.as_slice());
                    return Some(lvutil::answer_find_item(lparam, words));
                } else if code == LVN_ITEMCHANGED && !p.borrow().busy {
                    if lvutil::selection_changed(lparam) {
                        sets_update(cx, p, limits, texts);
                    }
                } else if code == NM_DBLCLK {
                    sets_edit_word(cx, p, limits, texts);
                } else if code == LVN_KEYDOWN {
                    match lvutil::key_of(lparam) {
                        VK_DELETE_KEY => sets_delete_word(cx, p, limits, texts),
                        VK_SPACE_KEY => sets_edit_word(cx, p, limits, texts),
                        _ => {}
                    }
                }
                Some(0)
            }
            (Part::Keys(p), SettingsField::KeyBindings { .. }) => {
                keys::notify(cx, p, (k, code), lparam)
            }
            (Part::Menus(p), SettingsField::CustomMenus { .. }) => {
                menus::notify(cx, p, (k, code), lparam)
            }
            (Part::Toolbar(p), SettingsField::ToolbarSet { .. }) => {
                toolbar::notify(cx, p, (k, code), lparam)
            }
            (Part::MainMenu(p), SettingsField::MainMenuTree { texts }) => {
                mainmenu::notify(cx, p, texts, (k, code), lparam)
            }
            _ => None,
        }
    }
}

/// 色の表の一覧の通知
///
/// # Safety
/// `lparam` は一覧の通知の構造体を指す
unsafe fn colors_notify(cx: &Ctx, p: &RefCell<ColorsPart>, code: u32, lparam: LPARAM) -> isize {
    let list = cx.c(K_MAIN);
    // SAFETY: 呼び出し側が保証する
    unsafe {
        if code == NM_CUSTOMDRAW {
            // 表データとフォントは借用中に取り出し、描画方針の判定(一覧への問い合わせ)は借用外で行う
            let (fonts, table) = {
                let b = p.borrow();
                (b.fonts.clone(), b.edit.table().to_vec())
            };
            return match &fonts {
                Some(f) => {
                    lvutil::color_list_draw(list, lparam.0 as *mut NMLVCUSTOMDRAW, &table, f)
                }
                None => 0,
            };
        }
        if code == LVN_ITEMCHANGED {
            if p.borrow().busy {
                return 0;
            }
            if let Some(c) = lvutil::item_change(lparam) {
                let toggled = c.check && {
                    let b = p.borrow();
                    c.row < b.edit.rows.len() && b.edit.rows[c.row].toggle.is_some()
                };
                if toggled {
                    // チェックの印を押された(またはキー): 共有する行も合わせる
                    let on = lvutil::is_checked(list, c.row);
                    p.borrow_mut().edit.set_toggle(c.row, on);
                    colors_refresh(cx, p);
                } else if c.selection {
                    colors_update(cx, p);
                }
            }
            return 0;
        }
        if code == NM_CLICK || code == NM_DBLCLK || code == NM_RCLICK {
            let pt = lvutil::click_point(lparam);
            let Some((row, sub, on_check)) = lvutil::hit_test(list, pt.x, pt.y) else {
                return 0;
            };
            if row >= p.borrow().edit.rows.len() || on_check {
                return 0;
            }
            // 押した行を選んでから動かす
            lvutil::select_row(list, Some(row));
            if code == NM_CLICK {
                match sub {
                    1 => colors_pick(cx, p, row, ColorSide::Fg),
                    2 => colors_pick(cx, p, row, ColorSide::Bg),
                    _ => {}
                }
            } else if code == NM_DBLCLK {
                p.borrow_mut().edit.flip_bold(row);
                colors_refresh(cx, p);
            } else {
                p.borrow_mut().edit.flip_underline(row);
                colors_refresh(cx, p);
            }
        }
        0
    }
}

/// オーナードローボタン(色見本)の描画(`WM_DRAWITEM`)。描画したら true
pub(super) fn draw_item(part: &Part, ordinal: usize, page: HWND, dis: &DRAWITEMSTRUCT) -> bool {
    let Part::Colors(p) = part else {
        return false;
    };
    let k = dis.CtlID as i32 - ID_PART_BASE - ordinal as i32 * PART_STRIDE;
    if k != K_FG_SWATCH && k != K_BG_SWATCH {
        return false;
    }
    // SAFETY: page は処理中のページウィンドウ。見つからない場合は無効ハンドルになる
    let list = unsafe { GetDlgItem(Some(page), pid(ordinal, K_MAIN)) }.unwrap_or_default();
    let selected = lvutil::selected_row(list);
    let item = selected.and_then(|r| p.borrow().edit.item(r));
    // 選んでいる行が無いときは、使えない状態の灰色の四角
    let color = match (item, k) {
        (Some(i), K_FG_SWATCH) => i.fg,
        (Some(i), _) => i.bg,
        (None, _) => Color::rgb(0xC0, 0xC0, 0xC0),
    };
    crate::darkdlg::paint_swatch(dis, color);
    true
}

#[cfg(test)]
#[path = "../../../../test/platform-win/unit/settings_dialog/parts/tests.rs"]
mod tests;
