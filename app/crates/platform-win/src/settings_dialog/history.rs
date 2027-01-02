//! 履歴・お気に入り管理ダイアログ(`HistoryDialog`)。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ。構成は設定ダイアログと同じ:
//! 左列に検索欄と種類一覧(9 種。オーナードローの `ListBox`)、右領域の上部に種類タイトル、その下に
//! 種類別の一覧(`SysListView32`。同位置に重ね、選択中の 1 つだけ表示)、削除等のボタン行、メッセージ行。
//! 下段に閉じるボタン。ダークモードは `darkdlg` が担当する。
//! 検索欄の文字列は種類を切り替えても維持され、どの一覧も同一キーワードで絞り込む(表示行 → 元行番号は `HistState::views`)。
//! 一覧内容・操作結果は app から `HistoryHandlers` 経由で受け渡す(履歴ファイルへの保存は app 側)。
//! 「存在しない項目」の確認のみ、ネットワークパスで UI がブロックしないよう別スレッドで行う。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。
//!
//! 状態(`HistState`)はウィンドウの `GWLP_USERDATA` の生ポインタで保持する。`Hp::with` で借用中は、ウィンドウへの
//! メッセージ送信を伴う操作(一覧操作・`SetFocus`・テキスト設定・ダイアログ表示)を行わず、値を取り出し借用を終えてから実行する。

use std::cell::Cell;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use reppuu_platform::{
    HISTORY_TAB_COUNT, HistoryCommand, HistoryData, HistoryDialog, HistoryHandlers, HistoryReply,
    HistoryTab, HistoryTexts, PopupItem, PopupMenu, fill_tab_name, filter_rows, missing_texts,
    picked_texts, source_row,
};
use windows::Win32::UI::Controls::{LVN_KEYDOWN, NM_CLICK, NM_DBLCLK, NM_RCLICK};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_ACTIVATE, WM_MEASUREITEM, WM_MENUCHAR,
};

use super::*;
use crate::dlgtemplate::{LISTVIEW_CLASS, show_modal, store_state};
use crate::lvutil;

pub struct WinHistoryDialog;

/// 下の段・メッセージ・閉じるボタンの番号(900 番台は左の列・題。一覧は `ID_LIST_BASE` から)
const ID_ADD: i32 = 201;
const ID_CLEAR_LABEL: i32 = 202;
const ID_CLEAR_ALL: i32 = 203;
const ID_CLEAR_NOT_FAVORITE: i32 = 204;
const ID_CLEAR_MISSING: i32 = 205;
const ID_CLEAR_SELECTED: i32 = 206;
const ID_MESSAGE: i32 = 207;
const ID_LIST_BASE: i32 = 300;

/// 別スレッドが存在確認を完了した通知(結果はチャネル受信端から取得する)
const WM_CHECKED: u32 = WM_APP + 10;

use lvutil::{VK_DELETE_KEY, VK_SPACE_KEY};
const VK_F2_KEY: u16 = 0x71;

// ---- 配置の寸法(ダイアログ単位) ----
/// 右の領域の幅の最小(ボタンの段が入りきらない言語では、ボタンの段に合わせて広げる)
const PANE_MIN_W: i16 = 330;
/// 種類ごとの一覧の高さ
const LIST_H: i16 = 176;
/// 一覧・ボタンの段・メッセージの間の空き
const ROW_GAP: i16 = 4;
const MESSAGE_H: i16 = 16;
/// ボタンの幅の最小と、文字の左右の余白
const BUTTON_MIN_W: i16 = 40;
const BUTTON_PAD_W: i16 = 6;
/// 削除のボタンの間の隙間と、ラベルとの隙間
const DELETE_GAP: i16 = 2;
const LABEL_GAP: i16 = 4;

thread_local! {
    /// 同じプロセスの中で、最後に見た種類(次の起動には残さない)
    static LAST_TAB: Cell<usize> = const { Cell::new(0) };
}

/// 右クリックのメニューの項目の働き
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAct {
    Edit,
    Add,
    AddExclude,
    NotFavorite,
    Missing,
    All,
    Selected,
    None,
}

struct HistState<'a> {
    texts: &'a HistoryTexts,
    handlers: &'a HistoryHandlers<'a>,
    data: HistoryData,
    /// いま見せている種類の番号
    tab: usize,
    /// 検索欄の文字(空なら絞り込まない)
    query: String,
    /// 種類ごとの、一覧に出している行 → `data` の元の行の番号(`filter_rows` の結果)
    views: Vec<Vec<usize>>,
    /// 存在確認を別スレッドで実行中の対象種別と結果受信チャネル
    checking: Option<(HistoryTab, Receiver<Vec<String>>)>,
    /// 種類タイトルのフォント(開く際に作成し、状態破棄時に解放)
    fonts: ShellFonts,
}

/// 状態へのポインタ。`with` で短時間だけ借用する
#[derive(Clone, Copy)]
struct Hp<'a>(*mut HistState<'a>);

impl<'a> Hp<'a> {
    /// 状態を借用して `f` を呼ぶ。借用中はウィンドウへメッセージを送る操作を行わないこと
    /// (送信先プロシージャが同じ状態を二重借用するため)。入れ子呼び出し不可
    fn with<R>(self, f: impl FnOnce(&mut HistState<'a>) -> R) -> R {
        // SAFETY: ダイアログが閉じるまで有効な `HistState` を指す。借用は `f` の間のみ
        f(unsafe { &mut *self.0 })
    }
}

fn texts<'a>(p: Hp<'a>) -> &'a HistoryTexts {
    p.with(|s| s.texts)
}

fn tab_of(index: usize) -> HistoryTab {
    HistoryTab::ALL[index.min(HISTORY_TAB_COUNT - 1)]
}

fn list_of(hdlg: HWND, tab: usize) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), ID_LIST_BASE + tab as i32) }.unwrap_or_default()
}

/// 左の列の、種類の一覧
fn kind_list(hdlg: HWND) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), ID_PAGE_LIST) }.unwrap_or_default()
}

/// 左の列の、検索欄
fn search_box(hdlg: HWND) -> HWND {
    // SAFETY: hdlg は処理中のダイアログ
    unsafe { GetDlgItem(Some(hdlg), ID_SEARCH) }.unwrap_or_default()
}

/// 選んでいる行の、行を決める文字(絞り込んだ表示の行から、元の行を引く)
fn selected_texts(hdlg: HWND, p: Hp) -> Vec<String> {
    let i = p.with(|s| s.tab);
    let picked = lvutil::selected_rows(list_of(hdlg, i));
    p.with(|s| picked_texts(s.data.rows(tab_of(i)), &s.views[i], &picked))
}

/// 表示の `row` 行目の、行を決める文字
fn text_at(p: Hp, i: usize, row: usize) -> Option<String> {
    p.with(|s| source_row(s.data.rows(tab_of(i)), &s.views[i], row).map(|r| r.text.clone()))
}

/// 下段ボタンの有効・無効を更新する: 「お気に入り以外」はお気に入り対応種別のみ、「存在しない項目」は対象種別のみ。
/// 存在確認の実行中はすべて無効化する
fn update_buttons(hdlg: HWND, p: Hp) {
    let (tab, idle) = p.with(|s| (tab_of(s.tab), s.checking.is_none()));
    for (id, on) in [
        (ID_ADD, idle),
        (ID_CLEAR_ALL, idle),
        (ID_CLEAR_NOT_FAVORITE, idle && tab.has_favorite()),
        (ID_CLEAR_MISSING, idle && tab.has_missing()),
        (ID_CLEAR_SELECTED, idle),
    ] {
        // SAFETY: hdlg は処理中のダイアログ
        unsafe {
            if let Ok(h) = GetDlgItem(Some(hdlg), id) {
                let _ = EnableWindow(h, on);
            }
        }
    }
}

/// 9 つの一覧を、検索文字列で絞り込んだ `data` の内容で再構築する
fn fill_lists(hdlg: HWND, p: Hp) {
    // 借用中に絞り込みと表示用テキストを組み立て、ウィンドウ操作は借用終了後に行う
    let plan: Vec<Vec<Vec<String>>> = p.with(|s| {
        let mut plan = Vec::with_capacity(HISTORY_TAB_COUNT);
        for tab in HistoryTab::ALL {
            let rows = s.data.rows(tab);
            let view = filter_rows(rows, &s.query);
            plan.push(view.iter().map(|&o| rows[o].cells(tab)).collect());
            s.views[tab.index()] = view;
        }
        plan
    });
    for (i, cells) in plan.iter().enumerate() {
        let list = list_of(hdlg, i);
        lvutil::clear_rows(list);
        for (row, cell) in cells.iter().enumerate() {
            lvutil::add_row(list, row, cell);
        }
    }
}

/// 操作結果を画面へ反映する: 一覧を再構築し、選択行を調整し、メッセージ行を更新する
fn apply_reply(hdlg: HWND, p: Hp, reply: HistoryReply) {
    let i = p.with(|s| s.tab);
    let list = list_of(hdlg, i);
    let old = lvutil::selected_row(list);
    let HistoryReply {
        data,
        message,
        select,
    } = reply;
    p.with(|s| s.data = data);
    fill_lists(hdlg, p);
    let pick = p.with(|s| {
        let rows = s.data.rows(tab_of(i));
        let view = &s.views[i];
        select
            .as_ref()
            .and_then(|t| view.iter().position(|&o| &rows[o].text == t))
            .or_else(|| {
                old.filter(|_| !view.is_empty())
                    .map(|o| o.min(view.len() - 1))
            })
    });
    lvutil::select_row(list, pick);
    set_text(hdlg, ID_MESSAGE, &message);
}

/// 操作を app に頼み、結果を当てる
fn run(hdlg: HWND, p: Hp, cmd: HistoryCommand) {
    let handlers = p.with(|s| s.handlers);
    let reply = (handlers.run)(cmd);
    apply_reply(hdlg, p, reply);
}

/// 検索欄の文字が変わった: 絞り込み直す。選んでいた行が残っていれば、その行を選ぶ
fn search_changed(hdlg: HWND, p: Hp) {
    let query = get_window_text(search_box(hdlg));
    let i = p.with(|s| s.tab);
    let keep = selected_texts(hdlg, p).into_iter().next();
    p.with(|s| s.query = query);
    fill_lists(hdlg, p);
    let pick = keep.and_then(|t| {
        p.with(|s| {
            let rows = s.data.rows(tab_of(i));
            s.views[i].iter().position(|&o| rows[o].text == t)
        })
    });
    lvutil::select_row(list_of(hdlg, i), pick);
}

/// 種類 `to` を見せる(今の種類の一覧は隠す)。左の一覧の選びと、右の領域の題を合わせる
fn show_tab(hdlg: HWND, p: Hp, to: usize) {
    let to = to.min(HISTORY_TAB_COUNT - 1);
    let (from, name) = p.with(|s| {
        let from = s.tab;
        s.tab = to;
        (from, s.texts.tab_names.get(to).cloned().unwrap_or_default())
    });
    LAST_TAB.with(|t| t.set(to));
    // SAFETY: 一覧・ウィンドウはこのダイアログの子ウィンドウ
    unsafe {
        let old = list_of(hdlg, from);
        // フォーカスが非表示にする一覧にあれば、非表示前に左一覧へ移す
        if from != to && GetFocus() == old {
            let _ = SetFocus(Some(kind_list(hdlg)));
        }
        if from != to {
            let _ = ShowWindow(old, SW_HIDE);
        }
        let _ = ShowWindow(list_of(hdlg, to), SW_SHOW);
        // 選択変更通知は送出されない
        SendMessageW(
            kind_list(hdlg),
            LB_SETCURSEL,
            Some(WPARAM(to)),
            Some(LPARAM(0)),
        );
    }
    set_text(hdlg, ID_PAGE_TITLE, &name);
    update_buttons(hdlg, p);
}

/// 1 行入力で文字を聞く(キャンセルなら None)
fn ask_text(hdlg: HWND, p: Hp, adding: bool, initial: &str) -> Option<String> {
    let t = texts(p);
    let (title, prompt) = if adding {
        (&t.add_title, &t.add_prompt)
    } else {
        (&t.edit_title, &t.edit_prompt)
    };
    super::small::ask_line(
        hdlg,
        (title, prompt, initial, t.input_max_len),
        (&t.ok, &t.cancel),
        &|_| None,
    )
}

fn add_item(hdlg: HWND, p: Hp) {
    if let Some(text) = ask_text(hdlg, p, true, "") {
        let tab = tab_of(p.with(|s| s.tab));
        run(hdlg, p, HistoryCommand::Add(tab, text));
    }
}

fn edit_item(hdlg: HWND, p: Hp) {
    let tab = tab_of(p.with(|s| s.tab));
    let Some(old) = selected_texts(hdlg, p).into_iter().next() else {
        return;
    };
    if let Some(new) = ask_text(hdlg, p, false, &old) {
        run(hdlg, p, HistoryCommand::Edit(tab, old, new));
    }
}

fn toggle_favorite(hdlg: HWND, p: Hp, text: String) {
    let tab = tab_of(p.with(|s| s.tab));
    if tab.has_favorite() {
        run(hdlg, p, HistoryCommand::ToggleFavorite(tab, text));
    }
}

fn remove_selected(hdlg: HWND, p: Hp) {
    let texts = selected_texts(hdlg, p);
    if !texts.is_empty() {
        let tab = tab_of(p.with(|s| s.tab));
        run(hdlg, p, HistoryCommand::Remove(tab, texts));
    }
}

/// 確認のメッセージボックス(テンプレートの `%s` は種類の名前)。「はい」なら true
fn confirm(hdlg: HWND, p: Hp, pick: fn(&HistoryTexts) -> &str) -> bool {
    let (t, i) = p.with(|s| (s.texts, s.tab));
    let name = t.tab_names.get(i).map_or("", String::as_str);
    let text = fill_tab_name(pick(t), name);
    message_box(
        hdlg,
        &text,
        &t.title,
        MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
    ) == IDYES
}

/// 「すべて」「お気に入り以外」「存在しない項目」は、検索欄の絞り込みに関わらず、その種類の全部が対象
fn clear_all(hdlg: HWND, p: Hp) {
    if confirm(hdlg, p, |t| &t.confirm_all) {
        let tab = tab_of(p.with(|s| s.tab));
        run(hdlg, p, HistoryCommand::RemoveAll(tab));
    }
}

fn clear_not_favorite(hdlg: HWND, p: Hp) {
    let tab = tab_of(p.with(|s| s.tab));
    if tab.has_favorite() && confirm(hdlg, p, |t| &t.confirm_not_favorite) {
        run(hdlg, p, HistoryCommand::RemoveNotFavorite(tab));
    }
}

/// 「存在しない項目」: 確認後、存在確認を別スレッドで開始する。確認中はメッセージ行で通知し、
/// ボタンを無効化する(ウィンドウ自体の操作は可能)。完了通知は `WM_CHECKED`
fn clear_missing(hdlg: HWND, p: Hp) {
    let tab = tab_of(p.with(|s| s.tab));
    if !tab.has_missing()
        || p.with(|s| s.checking.is_some())
        || !confirm(hdlg, p, |t| &t.confirm_missing)
    {
        return;
    }
    let paths: Vec<String> = p.with(|s| s.data.rows(tab).iter().map(|r| r.text.clone()).collect());
    let (tx, rx) = mpsc::channel();
    // ウィンドウへは空の通知のみ送る(結果はチャネルで受け渡すため、先にウィンドウが閉じても問題ない)
    let raw = hdlg.0 as isize;
    std::thread::spawn(move || {
        let missing = missing_texts(tab, &paths, &|p| Path::new(p).exists());
        if tx.send(missing).is_ok() {
            // SAFETY: 既に閉じられたウィンドウへ送っても失敗するのみ
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    WM_CHECKED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    });
    let checking = texts(p).checking.clone();
    p.with(|s| s.checking = Some((tab, rx)));
    set_text(hdlg, ID_MESSAGE, &checking);
    update_buttons(hdlg, p);
}

/// 存在の確認の結果を受け取って、存在しない項目を消す
fn checked(hdlg: HWND, p: Hp) {
    let Some((tab, rx)) = p.with(|s| s.checking.take()) else {
        return;
    };
    let missing = rx.try_recv().unwrap_or_default();
    update_buttons(hdlg, p);
    // 調べている間に種類が替わっても、調べた種類の項目を消す(文字で指すので、行の番号はずれない)
    if missing.is_empty() {
        set_text(hdlg, ID_MESSAGE, &texts(p).nothing_missing);
    } else {
        run(hdlg, p, HistoryCommand::Remove(tab, missing));
    }
}

/// 右クリックのメニューを、一覧の中の位置 (`x`, `y`) に出して、選ばれた操作を行う
fn context_menu(hdlg: HWND, p: Hp, x: i32, y: i32) {
    let (t, i, idle) = p.with(|s| (s.texts, s.tab, s.checking.is_none()));
    let tab = tab_of(i);
    let has_sel = !selected_texts(hdlg, p).is_empty();
    let mut items = vec![
        PopupItem::new(t.menu_edit.clone(), false).enabled(has_sel && idle),
        PopupItem::new(t.menu_add.clone(), false).enabled(idle),
    ];
    let mut acts = vec![MenuAct::Edit, MenuAct::Add];
    if tab.can_exclude() {
        items.push(PopupItem::new(t.menu_add_exclude.clone(), false).enabled(has_sel && idle));
        acts.push(MenuAct::AddExclude);
    }
    items.push(PopupItem::separator());
    acts.push(MenuAct::None);
    for (label, act, on) in [
        (
            &t.menu_not_favorite,
            MenuAct::NotFavorite,
            tab.has_favorite(),
        ),
        (&t.menu_missing, MenuAct::Missing, tab.has_missing()),
        (&t.menu_all, MenuAct::All, true),
        (&t.menu_selected, MenuAct::Selected, has_sel),
    ] {
        items.push(PopupItem::new(label.clone(), false).enabled(on && idle));
        acts.push(act);
    }
    // 一覧の中の位置を、ダイアログの内側の位置にする
    let mut at = [windows::Win32::Foundation::POINT { x, y }];
    // SAFETY: 一覧・ダイアログはこのダイアログのウィンドウ
    unsafe {
        MapWindowPoints(Some(list_of(hdlg, i)), Some(hdlg), &mut at);
    }
    let picked =
        crate::popup::WinPopupMenu.show(NativeWindow(hdlg.0 as isize), &items, at[0].x, at[0].y);
    let Ok(Some(k)) = picked else { return };
    match acts.get(k).copied().unwrap_or(MenuAct::None) {
        MenuAct::Edit => edit_item(hdlg, p),
        MenuAct::Add => add_item(hdlg, p),
        MenuAct::AddExclude => {
            if let Some(text) = selected_texts(hdlg, p).into_iter().next() {
                run(hdlg, p, HistoryCommand::AddToExclude(tab, text));
            }
        }
        MenuAct::NotFavorite => clear_not_favorite(hdlg, p),
        MenuAct::Missing => clear_missing(hdlg, p),
        MenuAct::All => clear_all(hdlg, p),
        MenuAct::Selected => remove_selected(hdlg, p),
        MenuAct::None => {}
    }
}

/// 一覧の通知(クリック・ダブルクリック・右クリック・キー)
fn list_notify(hdlg: HWND, p: Hp, code: u32, lparam: LPARAM) {
    let i = p.with(|s| s.tab);
    let list = list_of(hdlg, i);
    let tab = tab_of(i);
    if code == NM_CLICK || code == NM_DBLCLK || code == NM_RCLICK {
        // SAFETY: 一覧の通知で、lparam は `NMITEMACTIVATE`
        let pt = unsafe { lvutil::click_point(lparam) };
        let hit = lvutil::hit_test(list, pt.x, pt.y);
        if code == NM_RCLICK {
            context_menu(hdlg, p, pt.x, pt.y);
        } else if let Some((row, col, _)) = hit {
            let Some(text) = text_at(p, i, row) else {
                return;
            };
            if code == NM_CLICK {
                // お気に入りの列の印を押すと切り替える
                if col == 0 && tab.has_favorite() {
                    toggle_favorite(hdlg, p, text);
                }
            } else {
                lvutil::select_row(list, Some(row));
                edit_item(hdlg, p);
            }
        }
    } else if code == LVN_KEYDOWN {
        // SAFETY: 一覧の通知で、lparam は `NMLVKEYDOWN`
        match unsafe { lvutil::key_of(lparam) } {
            VK_DELETE_KEY => remove_selected(hdlg, p),
            VK_F2_KEY => edit_item(hdlg, p),
            VK_SPACE_KEY => {
                if let Some(text) = selected_texts(hdlg, p).into_iter().next() {
                    toggle_favorite(hdlg, p, text);
                }
            }
            _ => {}
        }
    }
}

/// 一覧の列を作る(幅は一覧の幅に対する割合)
fn add_columns(list: HWND, tab: HistoryTab, t: &HistoryTexts) {
    let total = (lvutil::client_width(list) - 20).max(1);
    let cols: Vec<(&str, u8)> = match tab {
        HistoryTab::File => vec![
            (&t.column_favorite, 14),
            (&t.column_path, 56),
            (&t.column_encoding, 18),
            (&t.column_line, 12),
        ],
        HistoryTab::Folder => vec![(&t.column_favorite, 14), (&t.column_path, 86)],
        HistoryTab::Exclude => vec![(&t.column_path, 100)],
        _ => vec![(&t.column_text, 100)],
    }
    .into_iter()
    .map(|(s, w)| (s.as_str(), w))
    .collect();
    for (i, (title, pct)) in cols.into_iter().enumerate() {
        lvutil::add_column(list, i, title, lvutil::column_width(total, pct));
    }
}

/// 種類一覧の行・領域タイトルのオーナードロー(`WM_DRAWITEM`)。描画したら true
///
/// # Safety
/// `lparam` は `DRAWITEMSTRUCT` を指す
unsafe fn draw_item(p: Hp, lparam: LPARAM) -> bool {
    // SAFETY: 呼び出し側が保証する
    let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    match dis.CtlID as i32 {
        ID_PAGE_LIST => {
            let name = p
                .with(|s| s.texts.tab_names.get(dis.itemID as usize).cloned())
                .unwrap_or_default();
            crate::darkdlg::paint_list_row(dis, &strip_accelerator(&name), "");
            true
        }
        ID_PAGE_TITLE => {
            let font = p.with(|s| s.fonts.title);
            let text = strip_accelerator(&get_window_text(dis.hwndItem));
            crate::darkdlg::paint_heading(dis, HeadingKind::PageTitle, &text, font);
            true
        }
        _ => false,
    }
}

/// 検索欄・種類の一覧のキー。扱ったら true(扱わなければ、ダイアログの普通の動きに任せる)。
/// Ctrl+F: 検索欄へ。検索欄の ↓・Enter、種類の一覧の Enter: 今の種類の一覧へ。Esc: 検索欄に文字があるときは、文字を消すだけ
fn history_key(
    hdlg: HWND,
    p: Hp,
    vk: u32,
    (ctrl, shift, alt): (bool, bool, bool),
    target: HWND,
) -> bool {
    let (search, kinds) = (search_box(hdlg), kind_list(hdlg));
    let plain = !ctrl && !shift && !alt;
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        match vk {
            KEY_F if ctrl && !shift && !alt => {
                focus_search_select_all(search);
                true
            }
            KEY_DOWN | KEY_RETURN if plain && (target == search || target == kinds) => {
                // 検索欄の ↓ と、種類の一覧での Enter・検索欄での Enter: 今の種類の一覧へ(選んだ行が無ければ先頭行を選ぶ)
                if vk == KEY_DOWN && target != search {
                    return false;
                }
                let list = list_of(hdlg, p.with(|s| s.tab));
                if lvutil::row_count(list) == 0 {
                    return false;
                }
                if lvutil::selected_row(list).is_none() {
                    lvutil::select_row(list, Some(0));
                }
                let _ = SetFocus(Some(list));
                true
            }
            // 文字を消すと、絞り込みも外れる
            KEY_ESCAPE if plain => clear_search_text(search),
            _ => false,
        }
    }
}

/// `WM_INITDIALOG`: 検索欄の案内・一覧の列を作り、中身を入れ、最後に見た種類を見せる
///
/// # Safety
/// `lparam` は `show` が渡した `HistState` へのポインタ
unsafe fn init_dialog(hdlg: HWND, lparam: LPARAM) {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        store_state(hdlg, lparam);
        ACTIVE.with(|a| a.set(hdlg.0 as isize));
    }
    let p = Hp(lparam.0 as *mut HistState);
    let t = texts(p);
    // SAFETY: hdlg は、いま処理しているダイアログ
    let fonts = unsafe { make_fonts(hdlg) };
    p.with(|s| s.fonts = fonts);
    // SAFETY: ウィンドウはこのダイアログのもの。文字列は呼び出し中のみ有効
    unsafe {
        let hint = to_wide(&t.search_hint);
        SendMessageW(
            search_box(hdlg),
            EM_SETCUEBANNER,
            Some(WPARAM(1)),
            Some(LPARAM(hint.as_ptr() as isize)),
        );
        for tab in HistoryTab::ALL {
            let list = list_of(hdlg, tab.index());
            lvutil::add_ext_style(list, lvutil::LVS_EX_FULLROWSELECT);
            add_columns(list, tab, t);
            if tab.index() != 0 {
                let _ = ShowWindow(list, SW_HIDE);
            }
        }
    }
    fill_lists(hdlg, p);
    crate::darkdlg::init_dialog(hdlg);
    // 同じプロセスの中で最後に見た種類で開く(初めては「ファイル」)
    let start = LAST_TAB.with(Cell::get).min(HISTORY_TAB_COUNT - 1);
    let rows: Vec<(String, String)> = t
        .tab_names
        .iter()
        .map(|n| (n.clone(), String::new()))
        .collect();
    // SAFETY: 一覧はこのダイアログのウィンドウ
    unsafe { fill_list(kind_list(hdlg), &rows, Some(start)) };
    show_tab(hdlg, p, start);
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        let _ = SetFocus(Some(kind_list(hdlg)));
    }
}

unsafe extern "system" fn history_proc(
    hdlg: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `HistState` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            init_dialog(hdlg, lparam);
            // フォーカスは自分で置いた
            return 0;
        }
        let ptr = GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut HistState;
        if ptr.is_null() {
            return 0;
        }
        let p = Hp(ptr);
        match msg {
            WM_DRAWITEM if draw_item(p, lparam) => return 1,
            // 右クリックのメニューを、ダークのときに自分で描く(測る・描く・アクセスキー)
            WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR => {
                if let Some(r) = crate::darkmenu::handle_message(hdlg, msg, wparam, lparam) {
                    if msg == WM_MENUCHAR {
                        lvutil::set_msg_result(hdlg, r.0);
                    }
                    return 1;
                }
            }
            WM_ACTIVATE => {
                // ウィンドウを前面に出した際、別プロセスが履歴を書き換えていれば再読み込みして反映する
                let (idle, handlers) = p.with(|s| (s.checking.is_none(), s.handlers));
                if wparam.0 & 0xFFFF != 0
                    && idle
                    && let Some(reply) = (handlers.refresh)()
                {
                    apply_reply(hdlg, p, reply);
                }
            }
            WM_CHECKED => {
                checked(hdlg, p);
                return 1;
            }
            // Ctrl+Tab・Ctrl+Shift+Tab: 種類を次・前へ
            WM_PAGE_MOVE => {
                let cur = p.with(|s| s.tab);
                show_tab(hdlg, p, step_page(cur, HISTORY_TAB_COUNT, wparam.0 != 0));
                let _ = SetFocus(Some(kind_list(hdlg)));
                return reply(hdlg, 1);
            }
            WM_SHELL_KEY => {
                let (vk, mods, target) = shell_key_args(wparam, lparam);
                return reply(hdlg, isize::from(history_key(hdlg, p, vk, mods, target)));
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                let first = ID_LIST_BASE as usize;
                if (first..first + HISTORY_TAB_COUNT).contains(&hdr.idFrom) {
                    list_notify(hdlg, p, hdr.code, lparam);
                }
                return 0;
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = (wparam.0 >> 16) & 0xFFFF;
                match id {
                    ID_SEARCH => {
                        if code == NOTIFY_EDIT_CHANGE {
                            search_changed(hdlg, p);
                        }
                        return 1;
                    }
                    ID_PAGE_LIST => {
                        if code == LBN_SELCHANGE {
                            let sel = SendMessageW(kind_list(hdlg), LB_GETCURSEL, None, None).0;
                            if sel >= 0 {
                                show_tab(hdlg, p, sel as usize);
                            }
                        }
                        return 1;
                    }
                    _ => {}
                }
                if code != NOTIFY_CLICKED {
                    return 0;
                }
                match id {
                    ID_ADD => add_item(hdlg, p),
                    ID_CLEAR_ALL => clear_all(hdlg, p),
                    ID_CLEAR_NOT_FAVORITE => clear_not_favorite(hdlg, p),
                    ID_CLEAR_MISSING => clear_missing(hdlg, p),
                    ID_CLEAR_SELECTED => remove_selected(hdlg, p),
                    x if x == IDCANCEL.0 => {
                        let _ = EndDialog(hdlg, 0);
                    }
                    _ => return 0,
                }
                return 1;
            }
            _ => {}
        }
    }
    0
}

/// 外のダイアログの寸法(ダイアログ単位)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HistShape {
    /// 左の列(検索欄・種類の一覧)の幅
    list_w: i16,
    /// 右の領域の幅
    pane_w: i16,
}

impl HistShape {
    /// 右の領域の左端
    fn pane_x(self) -> i16 {
        MARGIN + self.list_w + MARGIN
    }

    /// ダイアログ全体の幅
    fn width(self) -> i16 {
        self.pane_x() + self.pane_w + MARGIN
    }

    /// 種類ごとの一覧の上端(題の下)
    fn rows_y() -> i16 {
        MARGIN + TITLE_H + TITLE_GAP
    }

    /// ボタンの段の上端
    fn button_y() -> i16 {
        Self::rows_y() + LIST_H + ROW_GAP
    }

    /// メッセージの行の上端
    fn message_y() -> i16 {
        Self::button_y() + BUTTON_H + ROW_GAP
    }

    /// 左の列・右の領域の高さ(下の段より上)
    fn area_h() -> i16 {
        Self::message_y() + MESSAGE_H - MARGIN
    }

    /// ダイアログ全体の高さ(下の段に閉じるボタン)
    fn height() -> i16 {
        MARGIN + Self::area_h() + MARGIN + BUTTON_H + MARGIN
    }
}

/// ボタンの幅: 文字の幅に左右の余白を足す(最小 `BUTTON_MIN_W`)
fn button_w(m: Measure, text: &str) -> i16 {
    (m(text) + 2 * BUTTON_PAD_W).max(BUTTON_MIN_W)
}

/// ボタンの段にある、左の「追加」と右の「削除」の 4 つのボタンの幅と、ラベル幅
struct ButtonRow {
    add_w: i16,
    label_w: i16,
    /// すべて・お気に入り以外・存在しない項目・選択項目
    delete_w: [i16; 4],
}

impl ButtonRow {
    fn new(t: &HistoryTexts, m: Measure) -> Self {
        Self {
            add_w: button_w(m, &t.add_button),
            label_w: m(&t.clear_label) + 2,
            delete_w: [
                button_w(m, &t.all_button),
                button_w(m, &t.not_favorite_button),
                button_w(m, &t.missing_button),
                button_w(m, &t.selected_button),
            ],
        }
    }

    /// 段の幅(追加の右に、ラベルと削除の 4 つが並ぶ。間は追加の右に `BUTTON_GAP` を空ける)
    fn width(&self) -> i16 {
        self.add_w
            + BUTTON_GAP
            + self.label_w
            + LABEL_GAP
            + self.delete_w.iter().sum::<i16>()
            + 3 * DELETE_GAP
    }
}

/// ダイアログの寸法を決める。左の列の幅は、種類の名前の最も長いものに余白を足した幅(最小 `LIST_MIN_W`)。
/// 右の領域の幅は、ボタンの段が入る幅(最小 `PANE_MIN_W`)
fn history_shape(t: &HistoryTexts, m: Measure) -> HistShape {
    let longest = t.tab_names.iter().map(|n| m(n)).max().unwrap_or(0);
    HistShape {
        list_w: (longest + LIST_PAD).max(LIST_MIN_W),
        pane_w: PANE_MIN_W.max(ButtonRow::new(t, m).width()),
    }
}

/// ダイアログのテンプレートの部品。重なりの順(Tab の回る順)は、検索欄 → 種類の一覧 → 種類ごとの一覧 →
/// 追加・削除のボタン → 閉じるボタン
fn history_items(t: &HistoryTexts, m: Measure) -> (Vec<ItemDef>, HistShape) {
    let shape = history_shape(t, m);
    let pane_x = shape.pane_x();
    let mut items = Vec::from(left_column_items(shape.list_w, HistShape::area_h()));
    // 右の領域の一番上の題(種類の名前は、種類を替えるたびに入れる)
    items.push(item(
        SS_OWNERDRAW,
        (pane_x, MARGIN, shape.pane_w, TITLE_H),
        ID_PAGE_TITLE,
        Class::Atom(CLASS_STATIC),
        "",
    ));
    for i in 0..HISTORY_TAB_COUNT {
        items.push(item(
            WS_TABSTOP | WS_BORDER | lvutil::LVS_REPORT | lvutil::LVS_SHOWSELALWAYS,
            (pane_x, HistShape::rows_y(), shape.pane_w, LIST_H),
            ID_LIST_BASE + i as i32,
            Class::Name(LISTVIEW_CLASS),
            "",
        ));
    }
    // ボタンの段: 左に「追加」、右寄せで「削除」のラベルと 4 つのボタン
    let row = ButtonRow::new(t, m);
    let y = HistShape::button_y();
    items.push(item(
        WS_TABSTOP | WS_GROUP | BS_PUSHBUTTON,
        (pane_x, y, row.add_w, BUTTON_H),
        ID_ADD,
        Class::Atom(CLASS_BUTTON),
        &t.add_button,
    ));
    let delete_start = pane_x + shape.pane_w - row.delete_w.iter().sum::<i16>() - 3 * DELETE_GAP;
    items.push(item(
        SS_LEFT | SS_NOPREFIX,
        (
            delete_start - LABEL_GAP - row.label_w,
            y + 3,
            row.label_w,
            LABEL_H,
        ),
        ID_CLEAR_LABEL,
        Class::Atom(CLASS_STATIC),
        &t.clear_label,
    ));
    let mut x = delete_start;
    for ((id, text), w) in [
        (ID_CLEAR_ALL, &t.all_button),
        (ID_CLEAR_NOT_FAVORITE, &t.not_favorite_button),
        (ID_CLEAR_MISSING, &t.missing_button),
        (ID_CLEAR_SELECTED, &t.selected_button),
    ]
    .into_iter()
    .zip(row.delete_w)
    {
        items.push(item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (x, y, w, BUTTON_H),
            id,
            Class::Atom(CLASS_BUTTON),
            text,
        ));
        x += w + DELETE_GAP;
    }
    items.push(item(
        SS_LEFT | SS_NOPREFIX | SS_ENDELLIPSIS,
        (pane_x, HistShape::message_y(), shape.pane_w, MESSAGE_H),
        ID_MESSAGE,
        Class::Atom(CLASS_STATIC),
        "",
    ));
    // 下の段: 右下に「閉じる」(設定ダイアログの下の段と同じ並べ方・高さ)
    items.push(item(
        WS_TABSTOP | BS_PUSHBUTTON,
        (
            shape.width() - MARGIN - BUTTON_W,
            MARGIN + HistShape::area_h() + MARGIN,
            BUTTON_W,
            BUTTON_H,
        ),
        IDCANCEL.0,
        Class::Atom(CLASS_BUTTON),
        &t.close_button,
    ));
    (items, shape)
}

impl HistoryDialog for WinHistoryDialog {
    fn show(
        &self,
        owner: NativeWindow,
        texts: &HistoryTexts,
        initial: &HistoryData,
        handlers: &HistoryHandlers<'_>,
    ) -> Result<()> {
        lvutil::init_common_controls();
        // 文字幅はダイアログフォントで実測する(計測できなければ 0 として最小幅で配置する)
        let (items, shape) = {
            let font = DialogFont::new(HWND(owner.0 as *mut c_void));
            let measure = |s: &str| font.as_ref().map_or(0, |f| f.width_dlu(s));
            history_items(texts, &measure)
        };
        let template = build_template(
            &texts.title,
            &items,
            (shape.width(), HistShape::height()),
            (OUTER_STYLE, 0),
        );
        let mut state = HistState {
            texts,
            handlers,
            data: initial.clone(),
            tab: 0,
            query: String::new(),
            views: vec![Vec::new(); HISTORY_TAB_COUNT],
            checking: None,
            fonts: ShellFonts::default(),
        };
        // 種別切替キー・検索欄キーのメッセージフックはダイアログ表示中のみ有効(どの経路で閉じても解除する)
        let _hook = MsgHook::install();
        let shown = show_modal(
            owner,
            &template,
            Some(history_proc),
            LPARAM(&raw mut state as isize),
        );
        shown?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../test/platform-win/unit/settings_dialog/history/tests.rs"]
mod tests;
