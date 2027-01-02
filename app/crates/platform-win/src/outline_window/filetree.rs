//! アウトラインウィンドウのファイルツリー表示およびコンテンツ切り替えタブ(`outline_window` サブモジュール)。
//!
//! ファイルツリーは見出しツリーとは別の TreeView コントロール(`Shared::ft_tree`)で管理する(見出しツリーの構築・削除処理には触らない)。
//! フォルダーは初回展開時に app へ通知(`OutlineEvent::FileTreeExpand`)し、子の到着まではプレースホルダーとして
//! 「読み込み中...」を 1 件表示する。タブはダーク/ライト共通のオーナー描画ボタン。

use std::collections::{HashMap, HashSet};

use reppuu_platform::{FileTreeNode, FileTreeNodeKind, OutlineTab};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DrawFocusRect, DrawTextW, FillRect, GetSysColor, GetSysColorBrush,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, NMTREEVIEWW, TVGN_CHILD, TVGN_NEXT, TVGN_ROOT};
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;

use super::*;

/// ツリー項目開閉(`TVM_EXPAND` の `wParam`)のトグル指定
const TVE_TOGGLE_ACTION: usize = 3;
/// ツリー項目展開前の通知コード(`TVN_ITEMEXPANDINGW`)
const TVN_ITEMEXPANDING_CODE: u32 = windows::Win32::UI::Controls::TVN_ITEMEXPANDINGW;
/// タブの選択インジケーターの太さ(DIP)
const TAB_BAR_DIP: i32 = 2;
/// タブ文字列の読み取り上限(UTF-16 単位)
const TAB_TEXT_MAX: usize = 128;
/// タブのフォーカス枠インセット量(px)と状態フラグ(`ODS_FOCUS`)
const TAB_FOCUS_INSET: i32 = 2;
const ODS_FOCUS: u32 = 0x10;

/// タブボタン ID(左から)
pub(super) const ID_TAB_OUTLINE: i32 = 121;
pub(super) const ID_TAB_BOOKMARKS: i32 = 122;
pub(super) const ID_TAB_FILE_TREE: i32 = 123;
/// 「設定」ボタン ID
pub(super) const ID_SETTINGS: i32 = 124;
/// ファイルツリー・設定元ラベルの ID
pub(super) const ID_FILE_TREE: i32 = 125;
pub(super) const ID_FILE_TREE_SOURCE: i32 = 126;

/// タブボタン ID 配列(左から順)
pub(super) const TAB_IDS: [i32; 3] = [ID_TAB_OUTLINE, ID_TAB_BOOKMARKS, ID_TAB_FILE_TREE];

/// ファイルツリー項目の管理状態(TreeView コントロールの内容と一致させる)
#[derive(Default)]
pub(super) struct FtState {
    /// ノード ID → TreeView 項目ハンドル
    handles: HashMap<usize, isize>,
    /// ノード ID → 種別
    kinds: HashMap<usize, FileTreeNodeKind>,
    /// 未展開(未通知・未読み込み)のフォルダー ID 集合
    lazy: HashSet<usize>,
}

fn tab_of_id(id: i32) -> Option<OutlineTab> {
    TAB_IDS
        .iter()
        .position(|&t| t == id)
        .and_then(OutlineTab::from_index)
}

// ---- タブ ----

/// 選択中タブを変更して再描画する
pub(super) fn set_tab(shared: &Shared, tab: OutlineTab) {
    shared.tab_sel.set(tab);
    invalidate_tabs(shared);
}

/// 全タブを再描画する
pub(super) fn invalidate_tabs(shared: &Shared) {
    for h in shared.tabs.iter().map(Cell::get) {
        if !h.0.is_null() {
            // SAFETY: h は自分で作成したコントロール
            unsafe {
                let _ = InvalidateRect(Some(h), None, true);
            }
        }
    }
}

/// タブボタン押下: 選択状態を更新し、該当コンテンツへの切り替えを app へ通知する
pub(super) fn tab_clicked(shared: &Shared, id: i32) {
    let Some(tab) = tab_of_id(id) else { return };
    set_tab(shared, tab);
    shared.emit(match tab {
        OutlineTab::Outline => OutlineEvent::ShowOutline,
        OutlineTab::Bookmarks => OutlineEvent::ShowBookmarks,
        OutlineTab::FileTree => OutlineEvent::ShowFileTree,
    });
}

/// タブボタンのオーナー描画(親の `WM_DRAWITEM`)。背景はダイアログ地色、選択中タブは下部に太線を表示
pub(super) fn draw_tab(shared: &Shared, dis: &DRAWITEMSTRUCT) -> bool {
    let Some(tab) = tab_of_id(dis.CtlID as i32) else {
        return false;
    };
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let pal = crate::darkui::palette();
    let (text_color, bar_color) = match &pal {
        Some(p) => (
            crate::darkui::colorref(p.dialog.fg),
            crate::darkui::colorref(p.selection.bg),
        ),
        // SAFETY: カラーインデックスを引くのみ
        None => unsafe {
            (
                COLORREF(GetSysColor(COLOR_BTNTEXT)),
                COLORREF(GetSysColor(COLOR_HIGHLIGHT)),
            )
        },
    };
    // SAFETY: hdc は描画中の DC。作成したブラシは必ず破棄する
    unsafe {
        match &pal {
            Some(p) => {
                let brush = crate::darkui::solid_brush(p.dialog.bg);
                FillRect(hdc, &raw const rc, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            None => {
                FillRect(hdc, &raw const rc, GetSysColorBrush(COLOR_BTNFACE));
            }
        }
        // 選択中タブのインジケーター
        if shared.tab_sel.get() == tab {
            let bar =
                ((f64::from(TAB_BAR_DIP) * scale_of(shared.hwnd.get())).round() as i32).max(1);
            let bar_rc = RECT {
                left: rc.left,
                top: (rc.bottom - bar).max(rc.top),
                right: rc.right,
                bottom: rc.bottom,
            };
            let brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(bar_color);
            FillRect(hdc, &raw const bar_rc, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        let font = shared.font.get();
        if !font.is_invalid() {
            SelectObject(hdc, HGDIOBJ(font.0));
        }
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, text_color);
        let mut buf = [0u16; TAB_TEXT_MAX];
        let len = GetWindowTextW(dis.hwndItem, &mut buf).max(0) as usize;
        let n = len.min(buf.len());
        let mut text_rc = rc;
        DrawTextW(
            hdc,
            &mut buf[..n],
            &raw mut text_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        // フォーカス枠
        if dis.itemState.0 & ODS_FOCUS != 0 {
            let inner = RECT {
                left: rc.left + TAB_FOCUS_INSET,
                top: rc.top + TAB_FOCUS_INSET,
                right: rc.right - TAB_FOCUS_INSET,
                bottom: rc.bottom - TAB_FOCUS_INSET,
            };
            let _ = DrawFocusRect(hdc, &raw const inner);
        }
    }
    true
}

// ---- ファイルツリー ----

/// `nodes` を `parent` 配下へ挿入する(兄弟は直前の兄弟ハンドルを指定)。
/// 展開すべき項目のハンドル一覧を返す(展開時に app 通知が飛んで `FtState` を読むため、呼び出し側で借用解除後に展開すること)
fn insert_nodes(
    shared: &Shared,
    st: &mut FtState,
    parent: isize,
    nodes: &[FileTreeNode],
) -> Vec<isize> {
    let tree = shared.ft_tree.get();
    let mut expand = Vec::new();
    let mut prev = TVI_FIRST;
    for node in nodes {
        let param = if node.kind == FileTreeNodeKind::Note {
            NO_JUMP
        } else {
            node.id as isize
        };
        let h = insert_tree_item(tree, parent, prev, &node.text, param);
        prev = h;
        st.handles.insert(node.id, h);
        st.kinds.insert(node.id, node.kind);
        if node.lazy {
            st.lazy.insert(node.id);
            insert_tree_item(tree, h, TVI_FIRST, &shared.labels.loading, NO_JUMP);
        } else if !node.children.is_empty() {
            expand.extend(insert_nodes(shared, st, h, &node.children));
        }
        if node.open && (node.lazy || !node.children.is_empty()) {
            expand.push(h);
        }
    }
    expand
}

/// ファイルツリー全体を差し替える(既存項目は全削除)。設定元ラベルも更新する
pub(super) fn set_content(shared: &Shared, source: &str, roots: &[FileTreeNode]) {
    let tree = shared.ft_tree.get();
    send(tree, WM_SETREDRAW, 0, 0);
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let expand = {
        let mut st = shared.ft.borrow_mut();
        *st = FtState::default();
        insert_nodes(shared, &mut st, TVI_ROOT, roots)
    };
    // 展開する(未読み込みフォルダーは展開時に app へ通知される)。外側から先に展開する
    for h in expand.iter().rev() {
        send(tree, TVM_EXPAND, TVE_EXPAND, *h);
    }
    let first = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0);
    if first != 0 {
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, first);
        send(tree, TVM_ENSUREVISIBLE, 0, first);
    }
    send(tree, WM_SETREDRAW, 1, 0);
    // SAFETY: tree は自分で作成したコントロール
    unsafe {
        let _ = InvalidateRect(Some(tree), None, true);
    }
    set_text(shared.ft_source.get(), source);
}

/// フォルダー `parent` の子を `children` に置き換える(既存の子は新規挿入後に削除する。
/// 先に削除すると最後の子が無くなった時点でフォルダーが閉じてしまう)。`parent` が存在しなければ何もしない
pub(super) fn set_children(shared: &Shared, parent: usize, children: &[FileTreeNode]) {
    let Some(parent_handle) = shared.ft.borrow().handles.get(&parent).copied() else {
        return;
    };
    let tree = shared.ft_tree.get();
    send(tree, WM_SETREDRAW, 0, 0);
    // 既存の子(「読み込み中...」)のハンドルを収集
    let mut old = Vec::new();
    let mut child = send(tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, parent_handle);
    while child != 0 {
        old.push(child);
        child = send(tree, TVM_GETNEXTITEM, TVGN_NEXT as usize, child);
    }
    let expand = {
        let mut st = shared.ft.borrow_mut();
        insert_nodes(shared, &mut st, parent_handle, children)
    };
    for h in old {
        send(tree, TVM_DELETEITEM, 0, h);
    }
    for h in expand.iter().rev() {
        send(tree, TVM_EXPAND, TVE_EXPAND, *h);
    }
    // 最後の子を削除した影響で閉じた場合に備え、子があれば再度展開する
    if !children.is_empty() {
        send(tree, TVM_EXPAND, TVE_EXPAND, parent_handle);
    }
    send(tree, WM_SETREDRAW, 1, 0);
    // SAFETY: tree は自分で作成したコントロール
    unsafe {
        let _ = InvalidateRect(Some(tree), None, true);
    }
}

/// 構築済みのファイルツリーが存在するか
pub(super) fn has_tree(shared: &Shared) -> bool {
    !shared.ft.borrow().handles.is_empty()
}

/// 選択中ノードの ID と種別
fn selected_node(shared: &Shared) -> Option<(usize, FileTreeNodeKind)> {
    let id = tree_selected(shared.ft_tree.get())?;
    let kind = shared.ft.borrow().kinds.get(&id).copied()?;
    Some((id, kind))
}

/// 選択中項目を開く(Enter・ダブルクリック・「開く」): ファイルは app へ通知、フォルダーは開閉する
/// (`toggle` が false のときはフォルダーを操作しない。ダブルクリックはコントロール標準の開閉に任せる)。
/// ファイル項目を処理したら true
pub(super) fn open_selected(shared: &Shared, toggle: bool) -> bool {
    let Some((id, kind)) = selected_node(shared) else {
        return false;
    };
    match kind {
        FileTreeNodeKind::File => {
            shared.emit(OutlineEvent::Jump(id));
            true
        }
        FileTreeNodeKind::Folder | FileTreeNodeKind::Group => {
            if toggle {
                let tree = shared.ft_tree.get();
                let item = send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
                if item != 0 {
                    send(tree, TVM_EXPAND, TVE_TOGGLE_ACTION, item);
                }
            }
            false
        }
        FileTreeNodeKind::Note => false,
    }
}

/// TreeView からの通知を処理する。処理したら `Some(戻り値)`
pub(super) fn on_notify(shared: &Shared, lparam: LPARAM) -> Option<LRESULT> {
    // SAFETY: WM_NOTIFY の lParam は NMHDR(を先頭に持つ構造体)を指す
    let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
    if hdr.hwndFrom != shared.ft_tree.get() {
        return None;
    }
    match hdr.code {
        TVN_ITEMEXPANDING_CODE => {
            // SAFETY: この通知の lParam は NMTREEVIEWW
            let nm = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
            if nm.action.0 == TVE_EXPAND as u32
                && let Ok(id) = usize::try_from(nm.itemNew.lParam.0)
            {
                let first = shared.ft.borrow_mut().lazy.remove(&id);
                if first {
                    shared.emit(OutlineEvent::FileTreeExpand(id));
                }
            }
            Some(LRESULT(0))
        }
        NM_DBLCLK => Some(LRESULT(isize::from(open_selected(shared, false)))),
        NM_RETURN => {
            open_selected(shared, true);
            Some(LRESULT(1))
        }
        _ => None,
    }
}
