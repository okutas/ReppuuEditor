//! 設定ダイアログの「キー割り当て」「カスタムメニュー」「ツールバー」各ページに共通のヘルパー:
//! 一覧コントロール・ボタン行・一覧の列定義、種別・機能一覧列、行アイコン、インポート・エクスポート。

use std::cell::RefCell;

use reppuu_platform::{MenuIcon, SettingsFileTexts};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOWTEXT, DeleteObject, GetSysColor, HGDIOBJ};
use windows::Win32::UI::Controls::{
    HIMAGELIST, ILC_COLOR32, ImageList_Add, ImageList_Create, LVN_GETDISPINFOW, LVN_ITEMCHANGED,
    LVN_ODFINDITEMW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::parts::{Ctx, LABEL_ROW_H, pid};
use super::*;
use crate::dlgtemplate::LISTVIEW_CLASS;
use crate::import_export::{choose_export_file, choose_import_file};
use crate::{darkui, lvutil, menuicon};

/// イメージリストの初期容量と拡張単位
const IMAGES_INITIAL: i32 = 16;
const IMAGES_GROW: i32 = 16;

/// 一覧(リストビュー)のテンプレート項目。`id` はコントロール ID
pub(super) fn list_item(rect: (i16, i16, i16, i16), id: i32) -> ItemDef {
    item(
        WS_TABSTOP
            | WS_BORDER
            | lvutil::LVS_REPORT
            | lvutil::LVS_SINGLESEL
            | lvutil::LVS_SHOWSELALWAYS
            | lvutil::LVS_OWNERDATA,
        rect,
        id,
        Class::Name(LISTVIEW_CLASS),
        "",
    )
}

/// 左端 `fx`・上端 `row_y` からボタンを横に並べて `v` へ追加する。幅は文字列に合わせ(最小 `BUTTON_W`、最大 `fw`)、
/// 間隔は `BUTTON_GAP`。コントロール ID は連番 `ordinal` と役割コードから決める
pub(super) fn push_button_row<'a>(
    v: &mut Vec<ItemDef>,
    m: Measure,
    ordinal: usize,
    (fx, row_y): (i16, i16),
    fw: i16,
    buttons: impl IntoIterator<Item = (i32, &'a String)>,
) {
    let mut x = fx;
    for (k, text) in buttons {
        let w = (m(text) + 2 * BUTTON_PAD).clamp(BUTTON_W, fw);
        v.push(item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (x, row_y, w, BUTTON_H),
            pid(ordinal, k),
            Class::Atom(CLASS_BUTTON),
            text,
        ));
        x += w + BUTTON_GAP;
    }
}

/// 一覧に、行全体で選ぶ指定と列を作る。列の幅は、`titles` と `widths_pct`(一覧の幅に対する割合(%))を組にして決める
pub(super) fn add_list_columns(list: HWND, titles: &[&String], widths_pct: &[u8]) {
    lvutil::add_ext_style(list, lvutil::LVS_EX_FULLROWSELECT);
    let total = lvutil::column_total(list);
    for (i, (title, pct)) in titles.iter().zip(widths_pct).enumerate() {
        lvutil::add_column(list, i, title, lvutil::column_width(total, *pct));
    }
}

/// 左の列(種別の選択・機能の一覧)の幅と、左右の列の隙間
pub(super) const LEFT_COLUMN_W: i16 = 150;
pub(super) const COLUMN_GAP: i16 = 6;
/// ボタンの行の上の空き
pub(super) const BUTTON_ROW_GAP: i16 = 3;

/// 左列コントロールの役割 ID
pub(super) struct FunctionColumn {
    pub category_label: i32,
    pub category: i32,
    pub function_label: i32,
    pub function: i32,
}

/// 左列(種別コンボとその下の機能一覧)のテンプレート項目を `v` へ追加する。`(fx, y)` は列の左上、
/// `list_bottom` は一覧の下端
pub(super) fn push_function_column(
    v: &mut Vec<ItemDef>,
    m: Measure,
    ordinal: usize,
    keys: &FunctionColumn,
    (category_text, function_text): (&str, &str),
    (fx, y): (i16, i16),
    list_bottom: i16,
) {
    let id = |k: i32| pid(ordinal, k);
    let label =
        |rect, k: i32, text: &str| item(SS_LEFT, rect, id(k), Class::Atom(CLASS_STATIC), text);
    let label_w = m(category_text) + LABEL_GAP;
    v.push(label(
        (fx, y + 3, label_w, LABEL_H),
        keys.category_label,
        category_text,
    ));
    v.push(item(
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        (fx + label_w, y, LEFT_COLUMN_W - label_w, COMBO_DROP_H),
        id(keys.category),
        Class::Atom(CLASS_COMBOBOX),
        "",
    ));
    v.push(label(
        (fx, y + CHOICE_ROW_H + 1, LEFT_COLUMN_W, LABEL_H),
        keys.function_label,
        function_text,
    ));
    let function_y = y + CHOICE_ROW_H + LABEL_ROW_H;
    v.push(list_item(
        (fx, function_y, LEFT_COLUMN_W, list_bottom - function_y),
        id(keys.function),
    ));
}

/// 行の左端に表示するアイコン管理。一覧に紐づけたイメージリストへ順次アイコンを追加する
pub(super) struct RowIcons {
    images: HIMAGELIST,
    /// アイコンの一辺(ピクセル)
    px: i32,
    /// 追加済みアイコンとインデックス
    added: Vec<(MenuIcon, i32)>,
}

impl RowIcons {
    /// `list` へイメージリストを割り当てる(ウィンドウの DPI に合わせたサイズ)。作成できなければ None
    pub(super) fn attach(list: HWND) -> Option<Self> {
        // SAFETY: list は有効なウィンドウ
        let dpi = unsafe { GetDpiForWindow(list) };
        let px = menuicon::icon_px(dpi.max(96));
        // SAFETY: サイズと形式を指定して作成。一覧に紐づけた後の破棄は一覧が担う
        let images = unsafe { ImageList_Create(px, px, ILC_COLOR32, IMAGES_INITIAL, IMAGES_GROW) };
        if images.is_invalid() {
            return None;
        }
        lvutil::set_small_images(list, images);
        Some(Self {
            images,
            px,
            added: Vec::new(),
        })
    }

    /// `icon` の画像インデックス(未登録なら追加)。表示できる画像がなければ -1
    pub(super) fn index(&mut self, icon: Option<&MenuIcon>) -> i32 {
        let Some(icon) = icon else {
            return -1;
        };
        if let Some((_, at)) = self.added.iter().find(|(i, _)| i == icon) {
            return *at;
        }
        let palette = darkui::palette();
        let rgb = match &palette {
            Some(p) => {
                let c = p.dialog_field.fg;
                (c.r, c.g, c.b)
            }
            None => {
                // SAFETY: システムカラー定数を渡すのみ
                let c = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
                (c as u8, (c >> 8) as u8, (c >> 16) as u8)
            }
        };
        let at = match menuicon::list_bitmap(icon, self.px, palette.is_some(), rgb) {
            Some(bitmap) => {
                // SAFETY: ビットマップはイメージリストへコピーされるため、追加後に破棄する
                unsafe {
                    let at = ImageList_Add(self.images, bitmap, None);
                    let _ = DeleteObject(HGDIOBJ(bitmap.0));
                    at
                }
            }
            None => -1,
        };
        self.added.push((icon.clone(), at));
        at
    }
}

/// 1 列の仮想リスト(オーナーデータ)の状態
#[derive(Default)]
pub(super) struct RowList {
    /// (表示文字列, 左アイコンインデックス。-1 はアイコンなし)
    rows: Vec<(String, i32)>,
    pub(super) sel: Option<usize>,
    /// プログラム側から一覧を更新中(選択変更通知を無視する)
    busy: bool,
}

/// 一覧 `list` の中身を `rows` に入れ替え、`select` の行(範囲の外なら選ばない)を選ぶ
pub(super) fn set_rows(
    list: HWND,
    state: &RefCell<RowList>,
    rows: Vec<(String, i32)>,
    select: Option<usize>,
) {
    let count = rows.len();
    let select = select.filter(|&i| i < count);
    {
        let mut s = state.borrow_mut();
        s.busy = true;
        s.rows = rows;
        s.sel = select;
    }
    lvutil::set_item_count(list, count);
    lvutil::select_row(list, select);
    state.borrow_mut().busy = false;
    lvutil::redraw_all(list);
}

/// `RowList` の一覧の通知(`WM_NOTIFY`)。戻りは (通知への答え, 選びが変わったか)
///
/// # Safety
/// `lparam` は、`list` から来た通知の構造体を指す
pub(super) unsafe fn row_list_notify(
    list: HWND,
    state: &RefCell<RowList>,
    code: u32,
    lparam: LPARAM,
) -> (isize, bool) {
    // SAFETY: 呼び出し側が保証する。通知ごとに、その通知の構造体として読む
    unsafe {
        match code {
            LVN_GETDISPINFOW => {
                // 行を読んで応答するのみ(ウィンドウメッセージは送らない)のため、応答中は読み取り借用を保持する
                let s = state.borrow();
                lvutil::answer_disp_cell(lparam, |row, _| s.rows.get(row).map(|r| r.0.clone()));
                lvutil::answer_disp_image(lparam, |row| s.rows.get(row).map(|r| r.1));
            }
            LVN_ODFINDITEMW => {
                // 打った文字で始まる行を探す(見つからなければ -1)
                let labels: Vec<String> = state.borrow().rows.iter().map(|r| r.0.clone()).collect();
                return (lvutil::answer_find_item(lparam, &labels), false);
            }
            LVN_ITEMCHANGED if !state.borrow().busy && lvutil::selection_changed(lparam) => {
                let selected = lvutil::selected_row(list);
                state.borrow_mut().sel = selected;
                return (0, true);
            }
            _ => {}
        }
    }
    (0, false)
}

/// インポート: ファイルダイアログで選択したファイルを `read` に渡す。`read` が通知文を返したら
/// メッセージボックスで表示する。読み込み成功なら true
pub(super) fn import_file(
    cx: &Ctx,
    texts: &SettingsFileTexts,
    read: impl FnOnce(&Path) -> Option<String>,
) -> bool {
    let Some(path) = cx
        .files
        .and_then(|files| choose_import_file(cx.outer, texts, files))
    else {
        return false;
    };
    match read(&path) {
        Some(message) => {
            cx.warn(&message);
            false
        }
        None => true,
    }
}

/// エクスポート: ファイルダイアログで選択したファイルへ `write` で書き出す。通知文があればメッセージボックスで表示する
pub(super) fn export_file(
    cx: &Ctx,
    texts: &SettingsFileTexts,
    write: impl FnOnce(&Path) -> Option<String>,
) {
    let Some(chosen) = cx
        .files
        .and_then(|files| choose_export_file(cx.outer, texts, files))
    else {
        return;
    };
    let message = match chosen {
        Ok(path) => write(&path),
        Err(refusal) => Some(refusal),
    };
    if let Some(message) = message {
        cx.warn(&message);
    }
}
