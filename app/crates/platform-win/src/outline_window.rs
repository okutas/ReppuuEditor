//! アウトラインウィンドウ(`OutlineWindow`)。モードレスの独立したツールウィンドウで、主ウィンドウをオーナーにする。
//! 見出しツリー(TreeView)またはブックマーク一覧(ListView。仮想: 表示時に文字列を供給)をウィンドウいっぱいに配置し、
//! その下にチェックボックス 2 つとボタン 3 つ(ジャンプが既定)を置く。
//!
//! メッセージループは winit が所有するため、Tab・Enter・Esc のダイアログ処理(`IsDialogMessageW`)は
//! イベントループ作成時に渡す `message_hook` から行う(現在開いているアウトラインウィンドウ宛てのキーのみ)。
//! ウィンドウ内の F11・Alt+F2 もここで捕捉して app へ通知する。
//!
//! コントロール配置は `reppuu_platform::outline_layout`(純粋関数)。フォントは OS のメッセージフォントを
//! ウィンドウのあるモニタの DPI で生成する(DPI 変更時に再生成)。初期位置・サイズは前回の記憶値か、主ウィンドウ右端内側。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reppuu_lang::{Id, tr, trf};
use reppuu_platform::{
    DockMenuState, DockRanges, FileTreeNode, NativeWindow, OUTLINE_MIN_HEIGHT_DIP,
    OUTLINE_MIN_WIDTH_DIP, OutlineCell, OutlineChecks, OutlineContent, OutlineEvent, OutlineItem,
    OutlineLabels, OutlineOptions, OutlinePlacement, OutlineTab, OutlineWindow, PlatformError,
    Rect, Result, TreePlace, file_tree_layout, list_text_column_width, outline_initial_rect,
    outline_layout, place_in_work, remember_on_close, remembered_for_open, tab_strip,
    tree_delete_order, tree_in_one_go, tree_places,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, DeleteObject, GetDC, GetMonitorInfoW, HBRUSH, HFONT,
    HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect, ReleaseDC,
    ScreenToClient, SelectObject,
};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ICC_LISTVIEW_CLASSES, ICC_TREEVIEW_CLASSES, ICC_WIN95_CLASSES,
    INITCOMMONCONTROLSEX, InitCommonControlsEx, LVHITTESTINFO, LVITEMW, LVM_ENSUREVISIBLE,
    LVM_GETNEXTITEM, LVM_HITTEST, LVM_INSERTCOLUMNW, LVM_SETCOLUMNWIDTH,
    LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMCOUNT, LVM_SETITEMSTATE, LVN_GETDISPINFOW,
    LVN_KEYDOWN, NM_DBLCLK, NM_RCLICK, NM_RETURN, NM_SETFOCUS, NMHDR, NMLVDISPINFOW, NMLVKEYDOWN,
    TVGN_CARET, TVINSERTSTRUCTW, TVITEMW, TVM_DELETEITEM, TVM_ENSUREVISIBLE, TVM_EXPAND,
    TVM_GETITEMW, TVM_GETNEXTITEM, TVM_INSERTITEMW, TVM_SELECTITEM,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, SetFocus, VK_CONTROL, VK_DELETE, VK_F2, VK_F11, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWLP_HWNDPARENT, GWLP_USERDATA, GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
    HMENU, IDC_ARROW, IDCANCEL, IDOK, IsChild, IsDialogMessageW, IsIconic, IsWindow, LoadCursorW,
    MF_GRAYED, MINMAXINFO, MSG, NONCLIENTMETRICSW, RegisterClassExW, SPI_GETNONCLIENTMETRICS,
    SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST, WM_MEASUREITEM,
    WM_MENUCHAR, WM_NCCREATE, WM_NCDESTROY, WM_NOTIFY, WM_SETFOCUS, WM_SETFONT, WM_SETREDRAW,
    WM_SIZE, WM_SYSKEYDOWN, WNDCLASSEXW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HTCAPTION as HTCAPTION_CODE, WM_CAPTURECHANGED, WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOVING, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP,
};
/// マウスがウィンドウから出た通知(`TrackMouseEvent` で要求)
const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::core::{PCWSTR, PWSTR};

use crate::dialog_help::{self, HelpSource};
use crate::lvutil::send;
use crate::wide::to_wide;

mod dock;
mod filetree;

// ---- ウィンドウのスタイル(数値で書く。windows crate の型に包まれているため) ----
const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
/// タイトルバー上の押下(`WM_NCLBUTTONDOWN` の `wParam`)
const HTCAPTION: usize = HTCAPTION_CODE as usize;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTOCHECKBOX: u32 = 0x0003;
/// オーナー描画ボタン(タブ)
const BS_OWNERDRAW: u32 = 0x000B;
const SS_LEFT: u32 = 0x0000;
const SS_NOPREFIX: u32 = 0x0080;
const SS_CENTERIMAGE: u32 = 0x0200;
/// 長い文字を、終わりを省略して出す
const SS_ENDELLIPSIS: u32 = 0x4000;
const WS_VSCROLL: u32 = 0x0020_0000;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const TVS_HASBUTTONS: u32 = 0x0001;
const TVS_HASLINES: u32 = 0x0002;
const TVS_LINESATROOT: u32 = 0x0004;
const TVS_DISABLEDRAGDROP: u32 = 0x0010;
const TVS_SHOWSELALWAYS: u32 = 0x0020;
const LVS_REPORT: u32 = 0x0001;
const LVS_SINGLESEL: u32 = 0x0004;
const LVS_SHOWSELALWAYS: u32 = 0x0008;
const LVS_OWNERDATA: u32 = 0x1000;
const LVS_EX_FULLROWSELECT: isize = 0x0020;
const LVS_EX_DOUBLEBUFFER: isize = 0x0001_0000;
const LVCF_FMT: u32 = 0x0001;
const LVCF_WIDTH: u32 = 0x0002;
const LVCF_TEXT: u32 = 0x0004;
const LVCFMT_LEFT: i32 = 0;
const LVIS_FOCUSED: u32 = 0x0001;
const LVIS_SELECTED: u32 = 0x0002;
const LVNI_SELECTED: isize = 0x0002;
const LVIF_TEXT: u32 = 0x0001;
const TVIF_TEXT: u32 = 0x0001;
const TVIF_PARAM: u32 = 0x0004;
const TVE_EXPAND: usize = 2;
const BST_CHECKED: usize = 1;
/// 既定ボタンを問い合わせるメッセージ(`DM_GETDEFID`)と存在フラグ
const DM_GETDEFID: u32 = 0x0400;
const DC_HASDEFID: isize = 0x534B;
const BN_CLICKED: u32 = 0;

/// 標準コントロールのクラス名
const CLASS_BUTTON: &str = "BUTTON";
const CLASS_STATIC: &str = "STATIC";
const CLASS_TREEVIEW: &str = crate::dlgtemplate::TREEVIEW_CLASS;
/// ツリービューのスタイル(開閉ボタン・線・選択常時表示・ドラッグ禁止)
pub(crate) const TREE_STYLE: u32 =
    TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS | TVS_DISABLEDRAGDROP;
const CLASS_COMBOBOX: &str = "COMBOBOX";
/// アウトラインウィンドウのクラス名
const WINDOW_CLASS: &str = "ReppuuOutlineWindow";

// ---- コントロール ID ----
const ID_TREE: i32 = 101;
const ID_LIST: i32 = 102;
const ID_MESSAGE: i32 = 103;
const ID_CHECK_CLOSE: i32 = 104;
const ID_CHECK_FOCUS: i32 = 105;
const ID_COPY: i32 = 106;
/// 並び順ラベル・コンボボックス・「空行を無視する」チェックボックス(107 はドッキングメニューボタン)
const ID_SORT_LABEL: i32 = 108;
const ID_SORT_COMBO: i32 = 109;
const ID_CHECK_BLANK: i32 = 110;
/// 並び順コンボボックスの項目インデックス(出現順・名前順)
const SORT_APPEARANCE_INDEX: usize = 0;
const SORT_NAME_INDEX: usize = 1;
/// 並び順ラベル幅・コンボボックス最大幅・ドロップダウン込み高さ(DIP)
const SORT_LABEL_W_DIP: f64 = 56.0;
const SORT_COMBO_MAX_W_DIP: f64 = 180.0;
const SORT_COMBO_DROP_H_DIP: f64 = 90.0;
/// コンテキストメニューの項目
const MENU_DELETE: usize = 1;
const MENU_DELETE_ALL: usize = 2;

/// ツリー項目の `lParam`: ジャンプ不可の項目(「ほかに N 個」)
const NO_JUMP: isize = -1;
/// ツリー項目数がこの値以下なら全展開、超過時は最上位階層のみ展開(展開時間と再描画コスト対策)
const TREE_EXPAND_ALL_MAX: usize = 5000;
/// ツリーの先頭位置へ挿入する際の指定(`TVI_FIRST`)
pub(crate) const TVI_FIRST: isize = -0xFFFF;
/// 大規模ツリーの分割構築・分割削除における 1 回(`work` 呼び出し)あたりの処理時間枠。残りは次回呼び出しで継続する。
/// 継続には OS タイマーを使わず、app が処理を終えるたびに `work` で進める(タイマー間隔より処理が長いと
/// メッセージキューが空にならず、イベントループの待機通知が届かなくなるため)
const FILL_SLICE: Duration = Duration::from_millis(8);
/// 時間枠を確認する間隔(項目数)
const FILL_CHECK_EVERY: usize = 32;
/// 一覧の「行」列の幅(DIP)
const LINE_COLUMN_DIP: i32 = 56;
/// 「内容」列の幅調整パス数(縦スクロールバー出入りによる表示幅変化へ追従するため 2 回)
const FIT_COLUMN_PASSES: usize = 2;

/// ウィンドウに表示中のコンテンツ種別
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Tree,
    List,
    Message,
    /// ファイルツリー(見出しツリーとは別の TreeView コントロール)
    FileTree,
}

/// 開いているウィンドウの状態。ウィンドウプロシージャ(`wnd_proc`)と `WinOutlineWindow` が共有する(UI スレッド専用)
struct Shared {
    hwnd: Cell<HWND>,
    tree: Cell<HWND>,
    list: Cell<HWND>,
    message: Cell<HWND>,
    /// チェックボックス上の 1 行: 見出しツリー時は並び順ラベルとコンボボックス、ブックマーク一覧時はチェックボックス
    sort_label: Cell<HWND>,
    sort_combo: Cell<HWND>,
    check_blank: Cell<HWND>,
    check_close: Cell<HWND>,
    check_focus: Cell<HWND>,
    copy: Cell<HWND>,
    jump: Cell<HWND>,
    cancel: Cell<HWND>,
    on_event: Box<dyn Fn(OutlineEvent)>,
    labels: OutlineLabels,
    /// 見出しツリー・メッセージ表示時のウィンドウタイトル(`set_tree_title` で更新)
    tree_title: RefCell<String>,
    mode: Cell<Mode>,
    /// 一覧セルの文字列を返すコールバック
    cell: RefCell<Option<OutlineCell>>,
    /// 現在のフォント(ウィンドウ破棄時に削除)
    font: Cell<HFONT>,
    /// 分割構築中の大規模ツリー(完了後は None)
    fill: RefCell<Option<TreeFill>>,
    /// 現在 TreeView に入っている項目一覧(挿入順。親が子より前、「ほかに N 個」も含む)。コントロール内容と必ず一致させる:
    /// 挿入時に追加し、削除時に外す(削除済みはまとめて詰めるまで `handle` が 0)
    tree_items: RefCell<Vec<TreeItem>>,
    /// クローズ処理中(非表示かつオーナー解除済み)。`Closed` 以外のイベントは発火しない
    closed: Cell<bool>,
    /// クローズ処理中の分割削除ジョブ(完了後にウィンドウを破棄して None)
    closing: RefCell<Option<CloseJob>>,
    /// オーナーの主ウィンドウ
    owner: Cell<HWND>,
    /// ドッキング状態(主ウィンドウの子ウィンドウ)か
    docked: Cell<bool>,
    /// フローティング時の下段 [▼] ボタン
    menu_btn: Cell<HWND>,
    /// ドラッグでドッキング可能な領域(app が事前設定)
    ranges: Cell<Option<DockRanges>>,
    /// 「ウィンドウの位置」メニューのチェック状態の元(`remember_geometry` は位置・サイズ記憶の現在値でもある)
    menu_state: Cell<DockMenuState>,
    /// タイトル帯ボタンのホバー・押下中インデックス
    hover: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
    /// タイトル帯ドラッグの途中状態
    band_drag: Cell<Option<dock::BandDrag>>,
    /// フローティングウィンドウのタイトルバードラッグ中(OS の移動ループ中)
    caption_drag: Cell<bool>,
    /// タイトル帯ボタンのツールチップとアタッチ済みフラグ
    tip: crate::tooltip::WinTooltip,
    tip_attached: Cell<bool>,
    /// タイトル帯ボタンの記号用フォント(ウィンドウ破棄時に削除)
    glyph_font: Cell<HFONT>,
    /// ドッキング前のフローティング時ウィンドウスタイル・拡張スタイル(解除時に復元。非ドッキング時は None)
    float_style: Cell<Option<(isize, isize)>>,
    /// ウィンドウ上部のタブ 3 つ(オーナー描画ボタン)と選択中タブ
    tabs: [Cell<HWND>; 3],
    tab_sel: Cell<OutlineTab>,
    /// ファイルツリーの TreeView・設定元ラベル・「設定」ボタン
    ft_tree: Cell<HWND>,
    ft_source: Cell<HWND>,
    settings_btn: Cell<HWND>,
    /// ファイルツリーのノード管理状態
    ft: RefCell<filetree::FtState>,
}

/// TreeView の項目 1 件
#[derive(Clone, Copy)]
struct TreeItem {
    /// 項目ハンドル(削除済みは 0)
    handle: isize,
    /// 深さ(最上位は 0。「ほかに N 個」も 0)
    depth: usize,
}

/// ツリー項目の分割削除状態
struct TreeDrain {
    /// 削除順序(`Shared::tree_items` のインデックス)
    order: Vec<usize>,
    /// 次に削除する `order` の位置
    next: usize,
}

/// クローズ処理中ウィンドウのツリー項目削除ジョブ
struct CloseJob {
    drain: TreeDrain,
}

/// ツリー項目構築フェーズ
#[derive(Clone, Copy, PartialEq, Eq)]
enum FillPhase {
    /// 既存ツリー項目を削除
    Clear,
    /// 項目を挿入
    Insert,
    /// 「ほかに N 個」項目を挿入
    More,
    /// 子を持つ項目を展開
    Expand,
    /// 完了
    Done,
}

/// 分割構築中のツリー状態
struct TreeFill {
    items: Vec<OutlineItem>,
    more: Option<String>,
    /// 各項目の挿入位置(親と直前の兄弟)。挿入済みハンドルは `Shared::tree_items`(既存ツリー削除後は項目番号と一致)
    places: Vec<TreePlace>,
    /// 展開する項目インデックス(子を持ち、全展開時はすべて、それ以外は最上位階層のみ)
    expand: Vec<usize>,
    phase: FillPhase,
    /// `Clear` フェーズでの既存ツリー項目分割削除状態
    drain: Option<TreeDrain>,
    /// フェーズ内の次回位置(`Insert`: 次に入れる項目番号、`Expand`: `expand` の次位置)
    next: usize,
}

impl TreeFill {
    fn new(items: Vec<OutlineItem>, more: Option<String>) -> Self {
        let places = tree_places(items.iter().map(|i| i.depth));
        let mut has_children = vec![false; items.len()];
        for parent in places.iter().filter_map(|p| p.parent) {
            has_children[parent] = true;
        }
        let expand_all = items.len() <= TREE_EXPAND_ALL_MAX;
        let expand = (0..items.len())
            .filter(|&i| has_children[i] && (expand_all || items[i].depth == 0))
            .collect();
        Self {
            items,
            more,
            places,
            expand,
            phase: FillPhase::Clear,
            drain: None,
            next: 0,
        }
    }
}

impl Shared {
    /// app へ通知する。クローズ処理中のウィンドウからは通知しない
    fn emit(&self, event: OutlineEvent) {
        if !self.closed.get() {
            (self.on_event)(event);
        }
    }

    /// フローティングウィンドウの位置とサイズを記憶するか
    fn remember_geometry(&self) -> bool {
        self.menu_state.get().remember_geometry
    }

    fn children(&self) -> [HWND; 18] {
        [
            self.tree.get(),
            self.list.get(),
            self.message.get(),
            self.sort_label.get(),
            self.sort_combo.get(),
            self.check_blank.get(),
            self.check_close.get(),
            self.check_focus.get(),
            self.copy.get(),
            self.jump.get(),
            self.cancel.get(),
            self.menu_btn.get(),
            self.ft_tree.get(),
            self.ft_source.get(),
            self.settings_btn.get(),
            self.tabs[0].get(),
            self.tabs[1].get(),
            self.tabs[2].get(),
        ]
    }

    /// 現在のコンテンツを表示しているコントロール
    fn content_control(&self) -> HWND {
        match self.mode.get() {
            Mode::Tree => self.tree.get(),
            Mode::List => self.list.get(),
            Mode::Message => self.cancel.get(),
            Mode::FileTree => self.ft_tree.get(),
        }
    }
}

// UI スレッド共有状態(複数ウィンドウがそれぞれアウトラインウィンドウを開ける)
thread_local! {
    /// 現在開いている全アウトラインウィンドウ(メッセージ振り分け用ハンドル一覧)
    static ACTIVE: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    /// 最後に閉じた(または移動・リサイズした)ウィンドウの位置とサイズ。次回開くウィンドウに使う(起動時は履歴から読んだ値)
    static REMEMBERED: Cell<Option<OutlinePlacement>> = const { Cell::new(None) };
}

/// 振り分けの対象に加える
fn activate(hwnd: HWND) {
    ACTIVE.with(|a| a.borrow_mut().push(hwnd.0 as isize));
}

/// 振り分けの対象から外す(対象でなければ何もしない)
fn deactivate(hwnd: HWND) {
    let h = hwnd.0 as isize;
    ACTIVE.with(|a| a.borrow_mut().retain(|&x| x != h));
}

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

pub struct WinOutlineWindow {
    shared: RefCell<Option<Rc<Shared>>>,
    /// クローズ処理中のウィンドウ(古いものが先頭)。`work` がツリー項目を削除し終えて破棄するまで保持する。
    /// 本オブジェクトが drop されてもウィンドウは即座に破棄しない(削除待ちによる停止を防ぐため、
    /// オーナーウィンドウ終了時は app が本オブジェクトを引き取って `work` 完了まで進める)
    closing: RefCell<Vec<Rc<Shared>>>,
}

impl WinOutlineWindow {
    pub fn new() -> Self {
        Self {
            shared: RefCell::new(None),
            closing: RefCell::new(Vec::new()),
        }
    }

    /// 開いているウィンドウの状態(閉じていれば None)
    fn live(&self) -> Option<Rc<Shared>> {
        let shared = self.shared.borrow().clone()?;
        // SAFETY: hwnd は自分で作成したウィンドウハンドル(破棄済みなら false)
        unsafe { IsWindow(Some(shared.hwnd.get())) }
            .as_bool()
            .then_some(shared)
    }
}

fn hwnd_of(window: NativeWindow) -> HWND {
    HWND(window.0 as *mut c_void)
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}

fn set_text(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    // SAFETY: hwnd は自分で作成したウィンドウまたはコントロール。文字列は NUL 終端で呼び出しの間だけ有効
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
    }
}

fn set_visible(hwnd: HWND, visible: bool) {
    // SAFETY: hwnd は自分で作成したコントロール
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
    }
}

/// 子コントロールを作成する(初期状態は非表示)
fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    id: i32,
) -> Result<HWND> {
    let (class, text) = (to_wide(class), to_wide(text));
    // SAFETY: parent は自分で作成したウィンドウ。文字列は NUL 終端で呼び出しの間だけ有効
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(ex_style),
            PCWSTR(class.as_ptr()),
            PCWSTR(text.as_ptr()),
            WINDOW_STYLE(WS_CHILD | WS_CLIPSIBLINGS | style),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as isize as *mut c_void)),
            None,
            None,
        )
    }
    .map_err(|e| PlatformError(trf(Id::ErrOutlineControls, &[&e.message().to_string()])))
}

/// OS のメッセージフォントを DPI `dpi` で生成する
fn create_ui_font(dpi: u32) -> Option<HFONT> {
    create_font(dpi, None)
}

/// タイトル帯ボタンの記号(↻・▼・×)用フォント: OS のメッセージフォントと同じサイズで記号フォントを使用
fn create_glyph_font(dpi: u32) -> Option<HFONT> {
    create_font(dpi, Some("Segoe UI Symbol"))
}

/// OS のメッセージフォントを DPI `dpi` で生成する。`face` 指定時はフォントファミリー名のみ差し替える
fn create_font(dpi: u32, face: Option<&str>) -> Option<HFONT> {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: ncm は大きさを書いた有効な構造体
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            size_of::<NONCLIENTMETRICSW>() as u32,
            Some((&raw mut ncm).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0).0,
            dpi,
        )
        .ok()?;
        let mut log = ncm.lfMessageFont;
        if let Some(face) = face {
            let wide: Vec<u16> = face.encode_utf16().take(log.lfFaceName.len() - 1).collect();
            log.lfFaceName = [0; 32];
            log.lfFaceName[..wide.len()].copy_from_slice(&wide);
        }
        let font = CreateFontIndirectW(&raw const log);
        (!font.is_invalid()).then_some(font)
    }
}

fn window_dpi(hwnd: HWND) -> u32 {
    // SAFETY: hwnd は有効なウィンドウ
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    }
}

fn scale_of(hwnd: HWND) -> f64 {
    f64::from(window_dpi(hwnd)) / 96.0
}

/// フォントを再生成して全コントロールへ適用する(旧フォントは削除)
fn apply_font(shared: &Shared) {
    let Some(font) = create_ui_font(window_dpi(shared.hwnd.get())) else {
        return;
    };
    for child in shared.children() {
        if !child.0.is_null() {
            send(child, WM_SETFONT, font.0 as usize, 1);
        }
    }
    let old = shared.font.replace(font);
    if !old.is_invalid() {
        // SAFETY: old は自分で作成したフォントで、すでにどのコントロールからも参照されていない
        unsafe {
            let _ = DeleteObject(HGDIOBJ(old.0));
        }
    }
    // タイトル帯ボタンの記号用フォントも同じ DPI で再生成する
    if let Some(glyph) = create_glyph_font(window_dpi(shared.hwnd.get())) {
        if !shared.menu_btn.get().0.is_null() {
            send(shared.menu_btn.get(), WM_SETFONT, glyph.0 as usize, 1);
        }
        let old = shared.glyph_font.replace(glyph);
        if !old.is_invalid() {
            // SAFETY: old は自分で作成したフォントで、もう描画に使用していない
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
    }
}

/// ファイルツリー下部 4 ボタン(設定・コピー・開く・キャンセル)の最大テキスト幅(px、アクセスキー `&` 除外)。
/// コントロールに適用中のフォントを選択したウィンドウ DC で計測し、元のフォントへ戻して解放する
fn button_text_width(shared: &Shared) -> i32 {
    let labels = &shared.labels;
    let font = shared.font.get();
    let hwnd = shared.hwnd.get();
    // SAFETY: hwnd は自分で作成したウィンドウ。取得した DC は選択フォントを復元してから解放する
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return 0;
        }
        let old = (!font.is_invalid()).then(|| SelectObject(hdc, HGDIOBJ(font.0)));
        let widest = [&labels.settings, &labels.copy, &labels.open, &labels.cancel]
            .into_iter()
            .map(|text| {
                let wide: Vec<u16> = crate::darkdlg::strip_accel(text).encode_utf16().collect();
                crate::darkdlg::text_size(hdc, &wide).0
            })
            .max()
            .unwrap_or(0);
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        ReleaseDC(Some(hwnd), hdc);
        widest
    }
}

/// ウィンドウのクライアント領域サイズに合わせてコントロールを配置する
fn layout(shared: &Shared) {
    let hwnd = shared.hwnd.get();
    let mut rc = RECT::default();
    // SAFETY: hwnd は自分で作成したウィンドウ
    if unsafe { GetClientRect(hwnd, &raw mut rc) }.is_err() {
        return;
    }
    let file_tree = shared.mode.get() == Mode::FileTree;
    if shared.docked.get() {
        // ドッキング時: タイトル帯の下にタブ(ファイルツリー時は設定元行も)とコンテンツを配置。下段のチェック・ボタンは非表示
        let dl =
            reppuu_platform::docked_layout(rc.right - rc.left, rc.bottom - rc.top, scale_of(hwnd));
        let strip = tab_strip(dl.content, scale_of(hwnd), file_tree);
        place_strip(shared, &strip, file_tree);
        let dl = reppuu_platform::DockedLayout {
            content: strip.content,
            ..dl
        };
        dock::layout_docked(shared, &dl);
        show_view_option(shared);
        fit_list_columns(shared);
        return;
    }
    let l = outline_layout(rc.right - rc.left, rc.bottom - rc.top, scale_of(hwnd));
    // 下段ボタン: ファイルツリー時は 4 つ(設定・コピー・開く・キャンセル。入り切らなければ 2 段)、
    // それ以外は 3 つ(コピー・ジャンプ・キャンセル)。ファイルツリー時は並び順/空行無視行を出さない分だけツリーを伸ばす
    let (content_area, check_close, check_focus, [settings, copy, jump, cancel]) = if file_tree {
        let ft = file_tree_layout(
            rc.right - rc.left,
            rc.bottom - rc.top,
            scale_of(hwnd),
            button_text_width(shared),
        );
        (ft.content, ft.auto_close, ft.focus_on_jump, ft.buttons)
    } else {
        (
            l.content,
            l.auto_close,
            l.focus_on_jump,
            [Rect::new(0, 0, 0, 0), l.copy, l.jump, l.cancel],
        )
    };
    let strip = tab_strip(content_area, scale_of(hwnd), file_tree);
    place_strip(shared, &strip, file_tree);
    let content = strip.content;
    for h in [
        shared.check_close.get(),
        shared.check_focus.get(),
        shared.copy.get(),
        shared.jump.get(),
        shared.cancel.get(),
    ] {
        set_visible(h, true);
    }
    set_visible(shared.settings_btn.get(), file_tree);
    dock::layout_float_menu(shared, cancel, l.content.x);
    let place = place_at;
    place(shared.tree.get(), content);
    place(shared.list.get(), content);
    place(shared.message.get(), content);
    place(shared.ft_tree.get(), content);
    place(shared.settings_btn.get(), settings);
    // チェックボックス上の 1 行: 並び順ラベル・コンボボックス(ドロップダウン分を高さに含む)・空行無視チェックボックス
    let scale = scale_of(hwnd);
    let px = |dip: f64| (dip * scale).round() as i32;
    let row = l.view_option;
    let label_w = px(SORT_LABEL_W_DIP).min(row.w);
    let combo_w = (row.w - label_w).clamp(0, px(SORT_COMBO_MAX_W_DIP));
    place(
        shared.sort_label.get(),
        Rect::new(row.x, row.y, label_w, row.h),
    );
    place(
        shared.sort_combo.get(),
        Rect::new(
            row.x + label_w,
            row.y,
            combo_w,
            row.h + px(SORT_COMBO_DROP_H_DIP),
        ),
    );
    place(shared.check_blank.get(), row);
    place(shared.check_close.get(), check_close);
    place(shared.check_focus.get(), check_focus);
    place(shared.copy.get(), copy);
    place(shared.jump.get(), jump);
    place(shared.cancel.get(), cancel);
    show_view_option(shared);
    fit_list_columns(shared);
}

/// コントロール `h` をウィンドウクライアント座標の矩形 `r` に配置する
fn place_at(h: HWND, r: Rect) {
    if h.0.is_null() {
        return;
    }
    // SAFETY: h は自分で作成したコントロール
    unsafe {
        let _ = SetWindowPos(h, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// タブ 3 つと、設定元の行(ファイルツリーのときだけ見せる)を置く
fn place_strip(shared: &Shared, strip: &reppuu_platform::TabStrip, file_tree: bool) {
    for (h, r) in shared.tabs.iter().zip(strip.tabs) {
        place_at(h.get(), r);
        set_visible(h.get(), true);
    }
    place_at(shared.ft_source.get(), strip.source);
    set_visible(shared.ft_source.get(), file_tree);
}

/// チェックボックス上の 1 行の表示切り替え: フローティング時、見出しツリー/メッセージでは並び順、一覧では「空行を無視する」。
/// ファイルツリーとドッキング時はどちらも非表示
fn show_view_option(shared: &Shared) {
    let floating = !shared.docked.get();
    let mode = shared.mode.get();
    let sort = floating && matches!(mode, Mode::Tree | Mode::Message);
    set_visible(shared.sort_label.get(), sort);
    set_visible(shared.sort_combo.get(), sort);
    set_visible(shared.check_blank.get(), floating && mode == Mode::List);
}

/// 「フォーカスを移す」は「自動的に閉じる」がオンの間は無効化する(値は保持)
fn update_focus_enabled(shared: &Shared) {
    let auto_close = send(shared.check_close.get(), BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
    // SAFETY: check_focus は自分で作成したコントロール
    unsafe {
        let _ = EnableWindow(shared.check_focus.get(), !auto_close);
    }
}

/// チェックボックスと並び順の状態をコントロールへ反映する
fn apply_checks(shared: &Shared, checks: OutlineChecks) {
    let check = |h: HWND, on: bool| {
        send(h, BM_SETCHECK, usize::from(on), 0);
    };
    check(shared.check_close.get(), checks.auto_close);
    check(shared.check_focus.get(), checks.focus_on_jump);
    check(shared.check_blank.get(), checks.ignore_blank);
    let sort = if checks.sort_by_name {
        SORT_NAME_INDEX
    } else {
        SORT_APPEARANCE_INDEX
    };
    send(shared.sort_combo.get(), CB_SETCURSEL, sort, 0);
    update_focus_enabled(shared);
}

/// 一覧の列幅調整: 「行」は固定幅、「内容」は表示幅の残り全体(横スクロールバーを抑止)。
/// 縦スクロールバーの出入りで表示幅が変わるため、適用後に再計測して合わせる
fn fit_list_columns(shared: &Shared) {
    let list = shared.list.get();
    if list.0.is_null() {
        return;
    }
    let scale = scale_of(shared.hwnd.get());
    let line_w = (f64::from(LINE_COLUMN_DIP) * scale).round() as i32;
    send(list, LVM_SETCOLUMNWIDTH, 0, line_w as isize);
    for _ in 0..FIT_COLUMN_PASSES {
        let mut rc = RECT::default();
        // SAFETY: list は自分で作成したコントロール
        if unsafe { GetClientRect(list, &raw mut rc) }.is_err() {
            return;
        }
        let text_w = list_text_column_width(rc.right - rc.left, line_w);
        send(list, LVM_SETCOLUMNWIDTH, 1, text_w as isize);
    }
}

/// 一覧に列を追加する
fn add_column(list: HWND, index: usize, text: &str) {
    let mut wide = to_wide(text);
    // LVCOLUMNW: mask, fmt, cx, pszText, cchTextMax, iSubItem, ... は windows crate の型を使う
    let col = windows::Win32::UI::Controls::LVCOLUMNW {
        mask: windows::Win32::UI::Controls::LVCOLUMNW_MASK(LVCF_FMT | LVCF_WIDTH | LVCF_TEXT),
        fmt: windows::Win32::UI::Controls::LVCOLUMNW_FORMAT(LVCFMT_LEFT),
        cx: 80,
        pszText: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    send(list, LVM_INSERTCOLUMNW, index, &raw const col as isize);
}

/// コントロールの作成・フォント適用・初期配置を行う
fn build_children(shared: &Shared, options: &OutlineOptions) -> Result<()> {
    let parent = shared.hwnd.get();
    let l = &options.labels;
    let tree = create_child(
        parent,
        CLASS_TREEVIEW,
        "",
        WS_TABSTOP | TREE_STYLE,
        WS_EX_CLIENTEDGE,
        ID_TREE,
    )?;
    let list = create_child(
        parent,
        crate::dlgtemplate::LISTVIEW_CLASS,
        "",
        WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
        WS_EX_CLIENTEDGE,
        ID_LIST,
    )?;
    let message = create_child(
        parent,
        CLASS_STATIC,
        "",
        SS_LEFT | SS_NOPREFIX,
        0,
        ID_MESSAGE,
    )?;
    // 並び順ラベル・コンボボックス・空行無視チェックボックス(アクセスキーでラベルから移動できるようラベル直後にコンボボックスを作成)
    let sort_label = create_child(
        parent,
        CLASS_STATIC,
        &l.sort,
        SS_LEFT | SS_CENTERIMAGE,
        0,
        ID_SORT_LABEL,
    )?;
    let sort_combo = create_child(
        parent,
        CLASS_COMBOBOX,
        "",
        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        0,
        ID_SORT_COMBO,
    )?;
    let check_blank = create_child(
        parent,
        CLASS_BUTTON,
        &l.ignore_blank,
        WS_TABSTOP | BS_AUTOCHECKBOX,
        0,
        ID_CHECK_BLANK,
    )?;
    let check_close = create_child(
        parent,
        CLASS_BUTTON,
        &l.auto_close,
        WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
        0,
        ID_CHECK_CLOSE,
    )?;
    let check_focus = create_child(
        parent,
        CLASS_BUTTON,
        &l.focus_on_jump,
        WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
        0,
        ID_CHECK_FOCUS,
    )?;
    let copy = create_child(
        parent,
        CLASS_BUTTON,
        &l.copy,
        WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        ID_COPY,
    )?;
    let jump = create_child(
        parent,
        CLASS_BUTTON,
        &l.jump,
        WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON,
        0,
        IDOK.0,
    )?;
    let cancel = create_child(
        parent,
        CLASS_BUTTON,
        &l.cancel,
        WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        IDCANCEL.0,
    )?;
    // フローティング時の下段ボタン左端の [▼](「ウィンドウの位置」メニュー)
    let menu_btn = create_child(
        parent,
        CLASS_BUTTON,
        "\u{25BC}",
        WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        dock::ID_DOCK_MENU,
    )?;
    // ファイルツリーの TreeView(見出しツリーとは別)・設定元ラベル・「設定」ボタン
    let ft_tree = create_child(
        parent,
        CLASS_TREEVIEW,
        "",
        WS_TABSTOP | TREE_STYLE,
        WS_EX_CLIENTEDGE,
        filetree::ID_FILE_TREE,
    )?;
    let ft_source = create_child(
        parent,
        CLASS_STATIC,
        "",
        SS_LEFT | SS_CENTERIMAGE | SS_NOPREFIX | SS_ENDELLIPSIS,
        0,
        filetree::ID_FILE_TREE_SOURCE,
    )?;
    let settings_btn = create_child(
        parent,
        CLASS_BUTTON,
        &l.settings,
        WS_TABSTOP | BS_PUSHBUTTON,
        0,
        filetree::ID_SETTINGS,
    )?;
    // タブ 3 つ(オーナー描画ボタン。Tab 順は他コントロールの後)
    let tab_texts = [&l.tab_outline, &l.tab_bookmarks, &l.tab_file_tree];
    for ((cell, id), text) in shared.tabs.iter().zip(filetree::TAB_IDS).zip(tab_texts) {
        let tab = create_child(
            parent,
            CLASS_BUTTON,
            text,
            WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
            0,
            id,
        )?;
        cell.set(tab);
    }
    shared.ft_tree.set(ft_tree);
    shared.ft_source.set(ft_source);
    shared.settings_btn.set(settings_btn);
    shared.menu_btn.set(menu_btn);
    shared.tree.set(tree);
    shared.list.set(list);
    shared.message.set(message);
    shared.sort_label.set(sort_label);
    shared.sort_combo.set(sort_combo);
    shared.check_blank.set(check_blank);
    shared.check_close.set(check_close);
    shared.check_focus.set(check_focus);
    shared.copy.set(copy);
    shared.jump.set(jump);
    shared.cancel.set(cancel);
    send(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER,
    );
    add_column(list, 0, &l.column_line);
    add_column(list, 1, &l.column_text);
    for text in [&l.sort_appearance, &l.sort_name] {
        let wide = to_wide(text);
        send(sort_combo, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
    apply_checks(shared, options.checks);
    apply_font(shared);
    layout(shared);
    Ok(())
}

// ---- コンテンツ更新 ----

/// `items` の既存項目を整理し、削除順(子を親より先、兄弟は前方から)の削除ジョブを作る。
/// 削除済み(`handle` == 0)の項目は先に詰める(中断後でも残りは挿入順ツリーのまま)
fn begin_drain(items: &mut Vec<TreeItem>) -> TreeDrain {
    items.retain(|i| i.handle != 0);
    let depths: Vec<usize> = items.iter().map(|i| i.depth).collect();
    TreeDrain {
        order: tree_delete_order(&depths),
        next: 0,
    }
}

/// ツリー項目を `drain` の続きから順次削除する。時間切れになったら中断して false、完了なら true(`items` は空になる)。
/// 削除対象は常に子を持たない同一親の先頭子となる(TreeView は兄弟を先頭からの単方向リストで保持するため、
/// 1 件削除のコストが兄弟数に比例しない)
fn run_drain(
    tree: HWND,
    items: &mut Vec<TreeItem>,
    drain: &mut TreeDrain,
    out_of_time: &dyn Fn(usize) -> bool,
) -> bool {
    while drain.next < drain.order.len() {
        let item = &mut items[drain.order[drain.next]];
        send(tree, TVM_DELETEITEM, 0, item.handle);
        item.handle = 0;
        drain.next += 1;
        if drain.next < drain.order.len() && out_of_time(drain.next) {
            return false;
        }
    }
    items.clear();
    true
}

/// ツリー項目構築を `budget` の時間枠まで進める(`None` なら完了まで)。完了時は true。
/// 既存ツリー項目は `items` から分割削除し、新規項目は `items` へ追加する。
/// 構築中は再描画を停止する(`Clear` フェーズで停止し、完了後に再開)。
/// 挿入時は親と直前の兄弟ハンドルを指定する(`TVI_LAST` は兄弟を先頭から走査するため O(N^2) になる)
fn run_fill(
    tree: HWND,
    fill: &mut TreeFill,
    items: &mut Vec<TreeItem>,
    budget: Option<Duration>,
) -> bool {
    let started = Instant::now();
    let out_of_time = |count: usize| {
        budget.is_some_and(|b| count.is_multiple_of(FILL_CHECK_EVERY) && started.elapsed() >= b)
    };
    loop {
        match fill.phase {
            FillPhase::Clear => {
                if fill.drain.is_none() {
                    send(tree, WM_SETREDRAW, 0, 0);
                    clear_tree_selection(tree);
                    fill.drain = Some(begin_drain(items));
                }
                if let Some(drain) = fill.drain.as_mut()
                    && !run_drain(tree, items, drain, &out_of_time)
                {
                    return false;
                }
                fill.drain = None;
                fill.phase = FillPhase::Insert;
                fill.next = 0;
            }
            FillPhase::Insert => {
                while fill.next < fill.items.len() {
                    let i = fill.next;
                    let place = fill.places[i];
                    let parent = place.parent.map_or(TVI_ROOT, |p| items[p].handle);
                    let after = place.prev.map_or(TVI_FIRST, |p| items[p].handle);
                    let h = insert_tree_item(tree, parent, after, &fill.items[i].text, i as isize);
                    items.push(TreeItem {
                        handle: h,
                        depth: fill.items[i].depth,
                    });
                    fill.next += 1;
                    if out_of_time(fill.next) {
                        return false;
                    }
                }
                fill.phase = FillPhase::More;
            }
            FillPhase::More => {
                if let Some(text) = fill.more.take() {
                    // 最上位階層の末尾項目の直後に挿入する
                    let after = fill
                        .places
                        .iter()
                        .rposition(|p| p.parent.is_none())
                        .map_or(TVI_FIRST, |i| items[i].handle);
                    let h = insert_tree_item(tree, TVI_ROOT, after, &text, NO_JUMP);
                    items.push(TreeItem {
                        handle: h,
                        depth: 0,
                    });
                }
                fill.phase = FillPhase::Expand;
                fill.next = 0;
            }
            FillPhase::Expand => {
                while fill.next < fill.expand.len() {
                    send(
                        tree,
                        TVM_EXPAND,
                        TVE_EXPAND,
                        items[fill.expand[fill.next]].handle,
                    );
                    fill.next += 1;
                    if out_of_time(fill.next) {
                        return false;
                    }
                }
                fill.phase = FillPhase::Done;
            }
            FillPhase::Done => return true,
        }
    }
}

/// ツリー構築完了処理: 先頭項目を選択(Enter ですぐジャンプ可能に)し、再描画を再開してツリーを表示する
fn finish_fill(shared: &Shared, fill: &TreeFill) {
    let tree = shared.tree.get();
    let first = shared.tree_items.borrow().first().map(|i| i.handle);
    if let Some(first) = first.filter(|&h| h != 0) {
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, first);
        send(tree, TVM_ENSUREVISIBLE, 0, first);
    }
    send(tree, WM_SETREDRAW, 1, 0);
    // SAFETY: tree は自分で作成したコントロール
    unsafe {
        let _ = InvalidateRect(Some(tree), None, true);
    }
    shared.mode.set(Mode::Tree);
    show_mode(shared, !fill.items.is_empty());
}

/// 分割構築中のツリーを中断する(再描画を再開)。途中挿入分は次回構築時に削除する
fn cancel_fill(shared: &Shared) {
    if shared.fill.borrow_mut().take().is_some() {
        send(shared.tree.get(), WM_SETREDRAW, 1, 0);
    }
}

/// 分割構築の 1 スライス分を実行する。完了したらツリーを表示する
fn fill_slice(shared: &Shared) {
    let Some(mut fill) = shared.fill.borrow_mut().take() else {
        return;
    };
    let done = {
        let mut items = shared.tree_items.borrow_mut();
        run_fill(shared.tree.get(), &mut fill, &mut items, Some(FILL_SLICE))
    };
    if done {
        finish_fill(shared, &fill);
    } else {
        *shared.fill.borrow_mut() = Some(fill);
    }
}

/// クローズ処理中ウィンドウの分割削除を 1 スライス分進める。全項目削除完了時は true
/// (ウィンドウ破棄は呼び出し側が `Rc<Shared>` を保持したまま行うこと)
fn close_slice(shared: &Shared) -> bool {
    let Some(mut job) = shared.closing.borrow_mut().take() else {
        return false;
    };
    let started = Instant::now();
    let out_of_time =
        |count: usize| count.is_multiple_of(FILL_CHECK_EVERY) && started.elapsed() >= FILL_SLICE;
    let done = {
        let mut items = shared.tree_items.borrow_mut();
        run_drain(shared.tree.get(), &mut items, &mut job.drain, &out_of_time)
    };
    if !done {
        *shared.closing.borrow_mut() = Some(job);
        return false;
    }
    // ツリーは空になっているため、以降の破棄は高速
    true
}

/// ツリーの選択を解除する。選択中項目を削除すると TreeView が次項目へ選択を移し、
/// 先頭からの削除では毎回選択移動コストと通知が発生するため、削除開始前に解除しておく
pub(crate) fn clear_tree_selection(tree: HWND) {
    send(tree, TVM_SELECTITEM, TVGN_CARET as usize, 0);
}

/// ツリーへ項目を 1 件挿入してハンドルを返す(`parent` 配下の `after` の次。先頭子は `TVI_FIRST`)
pub(crate) fn insert_tree_item(
    tree: HWND,
    parent: isize,
    after: isize,
    text: &str,
    param: isize,
) -> isize {
    let mut wide = to_wide(text);
    let mut ins = TVINSERTSTRUCTW {
        hParent: windows::Win32::UI::Controls::HTREEITEM(parent),
        hInsertAfter: windows::Win32::UI::Controls::HTREEITEM(after),
        ..Default::default()
    };
    ins.Anonymous.item = TVITEMW {
        mask: windows::Win32::UI::Controls::TVITEM_MASK(TVIF_TEXT | TVIF_PARAM),
        pszText: PWSTR(wide.as_mut_ptr()),
        lParam: LPARAM(param),
        ..Default::default()
    };
    send(tree, TVM_INSERTITEMW, 0, &raw const ins as isize)
}

pub(crate) const TVI_ROOT: isize = -0x10000;

/// ツリーで選択中の見出しインデックス(「ほかに N 個」項目は None)
pub(crate) fn tree_selected(tree: HWND) -> Option<usize> {
    let item = send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
    if item == 0 {
        return None;
    }
    let mut tv = TVITEMW {
        mask: windows::Win32::UI::Controls::TVITEM_MASK(TVIF_PARAM),
        hItem: windows::Win32::UI::Controls::HTREEITEM(item),
        ..Default::default()
    };
    send(tree, TVM_GETITEMW, 0, &raw mut tv as isize);
    usize::try_from(tv.lParam.0).ok()
}

/// 一覧で選択中の行
fn list_selected(list: HWND) -> Option<usize> {
    let row = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED);
    usize::try_from(row).ok()
}

/// 一覧の行 `row` を選択し、表示範囲へスクロールする
fn list_select(list: HWND, row: usize) {
    let item = LVITEMW {
        stateMask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(
            LVIS_SELECTED | LVIS_FOCUSED,
        ),
        state: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(
            LVIS_SELECTED | LVIS_FOCUSED,
        ),
        ..Default::default()
    };
    send(list, LVM_SETITEMSTATE, row, &raw const item as isize);
    send(list, LVM_ENSUREVISIBLE, row, 0);
}

fn selected_item(shared: &Shared) -> Option<usize> {
    match shared.mode.get() {
        Mode::Tree => tree_selected(shared.tree.get()),
        Mode::List => list_selected(shared.list.get()),
        Mode::FileTree => tree_selected(shared.ft_tree.get()),
        Mode::Message => None,
    }
}

/// コンテンツを切り替える
fn set_content(shared: &Shared, content: OutlineContent) {
    let labels = &shared.labels;
    let (list, message) = (shared.list.get(), shared.message.get());
    let hwnd = shared.hwnd.get();
    // コンテンツ切り替えに伴い分割構築中のツリーを破棄する
    cancel_fill(shared);
    let copyable;
    match content {
        OutlineContent::Tree { items, more } => {
            set_text(hwnd, &shared.tree_title.borrow());
            let mut fill = TreeFill::new(items, more);
            let prev_items = shared.tree_items.borrow().len();
            if tree_in_one_go(prev_items, fill.items.len()) {
                // 既存ツリーも新ツリーも小規模ならその場で削除・構築を完了する
                {
                    let mut items = shared.tree_items.borrow_mut();
                    run_fill(shared.tree.get(), &mut fill, &mut items, None);
                }
                finish_fill(shared, &fill);
                return;
            }
            // 大規模ツリー(既存ツリーが大きい場合を含む)は「解析中...」を表示して時間分割で削除・構築する
            // (完了後にツリー表示へ切替)。継続は app が `work` で進める
            shared.mode.set(Mode::Message);
            set_text(message, &labels.analyzing);
            copyable = false;
            *shared.fill.borrow_mut() = Some(fill);
        }
        OutlineContent::List {
            count,
            cell,
            select,
        } => {
            shared.mode.set(Mode::List);
            set_text(hwnd, &labels.title_bookmarks);
            *shared.cell.borrow_mut() = Some(cell);
            send(list, LVM_SETITEMCOUNT, count, 0);
            let target = select.filter(|&r| r < count).or((count > 0).then_some(0));
            if let Some(row) = target {
                list_select(list, row);
            }
            // SAFETY: list は自分で作成したコントロール
            unsafe {
                let _ = InvalidateRect(Some(list), None, true);
            }
            copyable = count > 0;
        }
        OutlineContent::Message(text) => {
            shared.mode.set(Mode::Message);
            set_text(hwnd, &shared.tree_title.borrow());
            set_text(message, &text);
            copyable = false;
        }
        OutlineContent::FileTree { source, roots } => {
            shared.mode.set(Mode::FileTree);
            set_text(hwnd, &labels.title_file_tree);
            filetree::set_content(shared, &source, &roots);
            copyable = !roots.is_empty();
        }
    }
    show_mode(shared, copyable);
}

/// 現在のコンテンツ種別(`mode`)に合わせてコントロール表示とコピーボタン有効状態を更新する。
/// 配置(設定元行・下部ボタン数)も変わるため再配置する
fn show_mode(shared: &Shared, copyable: bool) {
    let mode = shared.mode.get();
    set_visible(shared.tree.get(), mode == Mode::Tree);
    set_visible(shared.list.get(), mode == Mode::List);
    set_visible(shared.message.get(), mode == Mode::Message);
    set_visible(shared.ft_tree.get(), mode == Mode::FileTree);
    // ジャンプボタンはファイルツリー表示時のみ「開く」
    let jump_text = if mode == Mode::FileTree {
        &shared.labels.open
    } else {
        &shared.labels.jump
    };
    set_text(shared.jump.get(), jump_text);
    layout(shared);
    // SAFETY: copy は自分で作成したコントロール
    unsafe {
        let _ =
            windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(shared.copy.get(), copyable);
    }
}

// ---- ウィンドウプロシージャ ----

fn shared_of<'a>(hwnd: HWND) -> Option<&'a Shared> {
    // SAFETY: WM_NCCREATE で保存した `Rc<Shared>` の生ポインタ。`WM_NCDESTROY` で解放するまで有効
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    // SAFETY: ptr は NULL か、有効な Shared を指す(NULL の場合は None)
    unsafe { ptr.as_ref() }
}

/// チェックボックスと並び順の現在状態を通知する(いずれかが変化したら全体を送信)
fn emit_checks(shared: &Shared) {
    let on = |h: HWND| send(h, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
    shared.emit(OutlineEvent::Checks(OutlineChecks {
        auto_close: on(shared.check_close.get()),
        focus_on_jump: on(shared.check_focus.get()),
        sort_by_name: send(shared.sort_combo.get(), CB_GETCURSEL, 0, 0) == SORT_NAME_INDEX as isize,
        ignore_blank: on(shared.check_blank.get()),
    }));
}

/// 一覧のコンテキストメニュー: クリック位置の行を選択し、「ブックマーク削除」「ブックマーク全削除」を表示
fn list_context_menu(shared: &Shared) {
    let list = shared.list.get();
    let mut pt = POINT::default();
    // SAFETY: pt は有効な構造体、list は自分で作成したコントロール
    unsafe {
        if GetCursorPos(&raw mut pt).is_err() {
            return;
        }
        let screen = pt;
        let _ = ScreenToClient(list, &raw mut pt);
        let mut hit = LVHITTESTINFO {
            pt,
            ..Default::default()
        };
        let row = send(list, LVM_HITTEST, 0, &raw mut hit as isize);
        let row = usize::try_from(row).ok();
        if let Some(r) = row {
            list_select(list, r);
        }
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let del_flags = if row.is_some() {
            windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0)
        } else {
            MF_GRAYED
        };
        let _ =
            crate::darkmenu::append_item(menu, del_flags, MENU_DELETE, &shared.labels.menu_delete);
        let _ = crate::darkmenu::append_item(
            menu,
            windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0),
            MENU_DELETE_ALL,
            &shared.labels.menu_delete_all,
        );
        crate::darkmenu::set_background(menu, crate::darkui::is_dark());
        let cmd = TrackPopupMenu(
            menu,
            windows::Win32::UI::WindowsAndMessaging::TRACK_POPUP_MENU_FLAGS(
                TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0,
            ),
            screen.x,
            screen.y,
            None,
            shared.hwnd.get(),
            None,
        );
        crate::darkmenu::destroy_menu(menu);
        match (cmd.0 as usize, row) {
            (MENU_DELETE, Some(r)) => shared.emit(OutlineEvent::DeleteBookmark(r)),
            (MENU_DELETE_ALL, _) => shared.emit(OutlineEvent::DeleteAllBookmarks),
            _ => {}
        }
    }
}

/// 一覧セルの文字列を返す(`LVN_GETDISPINFOW`)
fn fill_disp_info(shared: &Shared, info: &mut NMLVDISPINFOW) {
    if info.item.mask.0 & LVIF_TEXT == 0 || info.item.pszText.is_null() {
        return;
    }
    let cell = shared.cell.borrow();
    let Some(cell) = cell.as_ref() else {
        return;
    };
    let (Ok(row), Ok(col)) = (
        usize::try_from(info.item.iItem),
        usize::try_from(info.item.iSubItem),
    ) else {
        return;
    };
    let text = cell(row, col);
    let cap = usize::try_from(info.item.cchTextMax).unwrap_or(0);
    if cap == 0 {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().take(cap - 1).collect();
    // SAFETY: pszText は cchTextMax 文字分のバッファ(コントロール側で確保済み)
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), info.item.pszText.0, wide.len());
        *info.item.pszText.0.add(wide.len()) = 0;
    }
}

/// 項目を選択してジャンプする(ダブルクリック・Enter・ボタン)
fn do_jump(shared: &Shared) {
    // ファイルツリーではファイルなら開き、フォルダーなら開閉する
    if shared.mode.get() == Mode::FileTree {
        filetree::open_selected(shared, true);
        return;
    }
    if let Some(i) = selected_item(shared) {
        shared.emit(OutlineEvent::Jump(i));
    }
}

fn on_notify(shared: &Shared, lparam: LPARAM) -> LRESULT {
    if let Some(result) = filetree::on_notify(shared, lparam) {
        return result;
    }
    // SAFETY: WM_NOTIFY の lParam は NMHDR(を先頭に持つ構造体)を指す
    let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
    let from = hdr.hwndFrom;
    let is_tree = from == shared.tree.get();
    let is_list = from == shared.list.get();
    match hdr.code {
        NM_DBLCLK | NM_RETURN if is_tree || is_list => {
            do_jump(shared);
            // ツリーのダブルクリックによるデフォルト開閉を抑止する
            return LRESULT(1);
        }
        // ドッキング時はウィンドウがアクティブ化されないため、中身へのフォーカス取得時にフローティングの前面化と同じ通知を送る
        // (一覧を再構築させる。フォーカス取得時のみ発火するため連発しない)
        NM_SETFOCUS if (is_tree || is_list) && shared.docked.get() => {
            shared.emit(OutlineEvent::Raised);
        }
        NM_RCLICK if is_list => {
            list_context_menu(shared);
            return LRESULT(1);
        }
        LVN_GETDISPINFOW if is_list => {
            // SAFETY: この通知の lParam は NMLVDISPINFOW
            let info = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
            fill_disp_info(shared, info);
        }
        LVN_KEYDOWN if is_list => {
            // SAFETY: この通知の lParam は NMLVKEYDOWN
            let key = unsafe { &*(lparam.0 as *const NMLVKEYDOWN) };
            if key.wVKey == VK_DELETE.0
                && let Some(row) = list_selected(shared.list.get())
            {
                shared.emit(OutlineEvent::DeleteBookmark(row));
            }
        }
        _ => {}
    }
    LRESULT(0)
}

fn on_command(shared: &Shared, wparam: WPARAM) {
    let (id, code) = (loword(wparam.0) as i32, hiword(wparam.0));
    match id {
        x if x == IDOK.0 => do_jump(shared),
        // ドッキング時の Esc はエディタ本体へフォーカスを戻す(ウィンドウは閉じない)
        x if x == IDCANCEL.0 => {
            if !dock::escape_in_docked(shared) {
                shared.emit(OutlineEvent::Cancel);
            }
        }
        ID_COPY => shared.emit(OutlineEvent::Copy),
        filetree::ID_SETTINGS if code == BN_CLICKED => shared.emit(OutlineEvent::FileTreeSettings),
        id if filetree::TAB_IDS.contains(&id) && code == BN_CLICKED => {
            filetree::tab_clicked(shared, id);
        }
        dock::ID_DOCK_MENU if code == BN_CLICKED => dock::float_menu_clicked(shared),
        ID_CHECK_CLOSE if code == BN_CLICKED => {
            update_focus_enabled(shared);
            emit_checks(shared);
        }
        ID_CHECK_FOCUS | ID_CHECK_BLANK if code == BN_CLICKED => emit_checks(shared),
        ID_SORT_COMBO if code == CBN_SELCHANGE => emit_checks(shared),
        _ => {}
    }
}

/// ウィンドウの現在位置とサイズ(最小化時は None)
fn placement_of(hwnd: HWND) -> Option<OutlinePlacement> {
    let mut rc = RECT::default();
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        if IsIconic(hwnd).as_bool() || GetWindowRect(hwnd, &raw mut rc).is_err() {
            return None;
        }
    }
    let rect = Rect::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
    Some(OutlinePlacement::from_rect(rect, scale_of(hwnd)))
}

/// クローズ前に位置とサイズを記憶する(最小化時・記憶無効時・ドッキング時は記憶しない)
fn remember_rect(shared: &Shared) {
    if !remember_on_close(shared.remember_geometry(), shared.docked.get()) {
        return;
    }
    if let Some(placement) = placement_of(shared.hwnd.get()) {
        REMEMBERED.with(|r| r.set(Some(placement)));
    }
}

/// 記憶済み位置・サイズからウィンドウを開く矩形(物理 px)を算出する。
/// 未記憶・記憶無効・どのモニタとも重ならない場合は None。モニタからはみ出す場合は作業領域内へ収める
fn remembered_rect(scale: f64, remember_geometry: bool) -> Option<Rect> {
    let rect = remembered_for_open(remember_geometry, REMEMBERED.with(Cell::get))?.to_rect(scale);
    let area = RECT {
        left: rect.x,
        top: rect.y,
        right: rect.right(),
        bottom: rect.bottom(),
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: area は有効な矩形。info はサイズを設定して渡す。どのモニタとも重ならない場合は NULL が返る
    let found = unsafe {
        let monitor = MonitorFromRect(&raw const area, MONITOR_DEFAULTTONULL);
        !monitor.is_invalid() && GetMonitorInfoW(monitor, &raw mut info).as_bool()
    };
    if !found {
        return None;
    }
    let work = info.rcWork;
    let work = Rect::new(
        work.left,
        work.top,
        work.right - work.left,
        work.bottom - work.top,
    );
    // 作業領域(タスクバーを除いた範囲)と重ならないほど外なら、使わない
    place_in_work(rect, work)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: lParam は CREATESTRUCTW。lpCreateParams は `open` が渡した `Rc<Shared>` の生ポインタ
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    if msg == WM_NCDESTROY {
        // SAFETY: ウィンドウ破棄に伴い `open` で渡した参照を解放する。以後 `Shared` は使用しない
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !ptr.is_null() {
                drop(Rc::from_raw(ptr));
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let Some(shared) = shared_of(hwnd) else {
        // SAFETY: 受け取ったメッセージをそのまま渡す
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        // ダークモード時の背景色・文字色・メニュー項目描画
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
        | WM_CTLCOLORDLG => {
            if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
                return LRESULT(r);
            }
        }
        WM_ERASEBKGND => {
            if crate::darkdlg::erase_background(
                hwnd,
                windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut c_void),
            ) {
                return LRESULT(1);
            }
        }
        // タブボタンはオーナー描画(メニュー項目描画より先に判定)
        WM_DRAWITEM
            if {
                // SAFETY: lParam は有効な `DRAWITEMSTRUCT`
                let dis = unsafe { (lparam.0 as *const DRAWITEMSTRUCT).as_ref() };
                dis.is_some_and(|d| filetree::draw_tab(shared, d))
            } =>
        {
            return LRESULT(1);
        }
        WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR => {
            if let Some(r) = crate::darkmenu::handle_message(hwnd, msg, wparam, lparam) {
                return r;
            }
        }
        // SAFETY: `WM_HELP` の `lparam`
        WM_HELP if unsafe { dialog_help::f1_target(lparam) }.is_some() => {
            let file_tree = shared.tab_sel.get() == OutlineTab::FileTree;
            dialog_help::request(hwnd, HelpSource::Outline { file_tree });
            return LRESULT(1);
        }
        // OS ダイアログ処理(Enter)に対して既定ボタンは「ジャンプ」であると応答する
        DM_GETDEFID => return LRESULT((DC_HASDEFID << 16) | IDOK.0 as isize),
        WM_SIZE => layout(shared),
        // ドッキング時のタイトル帯: 描画とマウス処理(ボタン・ドラッグ・右クリック)
        WM_PAINT if shared.docked.get() => {
            dock::paint_band(shared);
            return LRESULT(0);
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP
        | WM_CAPTURECHANGED
            if dock::on_mouse(shared, msg, lparam) =>
        {
            return LRESULT(0);
        }
        // フローティング時のタイトルバードラッグ(OS の移動ループ): ドッキング可能領域でプレビュー表示し、ドロップでドッキング
        WM_NCLBUTTONDOWN if wparam.0 == HTCAPTION => dock::caption_drag_begin(shared),
        WM_MOVING => dock::caption_drag_move(shared),
        WM_EXITSIZEMOVE => dock::caption_drag_end(shared),
        WM_GETMINMAXINFO => {
            let scale = scale_of(hwnd);
            // SAFETY: lParam は MINMAXINFO
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = (f64::from(OUTLINE_MIN_WIDTH_DIP) * scale).round() as i32;
            info.ptMinTrackSize.y = (f64::from(OUTLINE_MIN_HEIGHT_DIP) * scale).round() as i32;
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            // SAFETY: lParam は推奨される新位置・サイズの RECT
            unsafe {
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            apply_font(shared);
            layout(shared);
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            // 前面化した(非アクティブでない): 一覧を再構築させる
            if loword(wparam.0) != 0 {
                shared.emit(OutlineEvent::Raised);
            }
        }
        WM_SETFOCUS => {
            // SAFETY: コンテンツ表示コントロールは自分で作成したもの
            unsafe {
                let _ = SetFocus(Some(shared.content_control()));
            }
            return LRESULT(0);
        }
        WM_COMMAND => on_command(shared, wparam),
        WM_NOTIFY => return on_notify(shared, lparam),
        WM_CLOSE => {
            // 破棄の可否は app が判断する(キャンセルと同じ通知)
            shared.emit(OutlineEvent::Cancel);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // 分割構築中のツリーを破棄する
            cancel_fill(shared);
            *shared.closing.borrow_mut() = None;
            // クローズ処理中のウィンドウはクローズ開始時点で記憶済み(開き直して動かされた位置を上書きしないため)
            if !shared.closed.get() {
                remember_rect(shared);
            }
            let font = shared.font.replace(HFONT::default());
            if !font.is_invalid() {
                // SAFETY: 自分で作成したフォントで、ウィンドウ破棄のため以降使用しない
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(font.0));
                }
            }
            deactivate(hwnd);
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま渡す
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// ウィンドウと各コントロールへ現在の配色(ダークまたは OS 標準)を適用して再描画する
fn theme_window(shared: &Shared) {
    let hwnd = shared.hwnd.get();
    let pal = crate::darkui::palette();
    crate::darkdlg::style_children(hwnd, pal.as_ref());
    crate::darkdlg::set_dark_title(hwnd, pal.is_some());
    // SAFETY: hwnd は自分で作成したウィンドウ
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
    }
    // タブはオーナー描画のため配色変更時に再描画する
    filetree::invalidate_tabs(shared);
}

fn register_class() -> Result<()> {
    if CLASS_REGISTERED.load(Ordering::Acquire) {
        return Ok(());
    }
    let name = to_wide(WINDOW_CLASS);
    // SAFETY: 標準のカーソル・クラス名は有効。クラス名は NUL 終端で、登録の間だけ有効にする(OS が複製する)
    let atom = unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&raw const wc)
    };
    if atom == 0 {
        return Err(PlatformError(tr(Id::ErrOutlineClass).into()));
    }
    CLASS_REGISTERED.store(true, Ordering::Release);
    Ok(())
}

/// 主ウィンドウのクライアント領域(スクリーン座標)
fn owner_client_rect(owner: HWND) -> Rect {
    let mut rc = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: owner は自プロセスのウィンドウ
    unsafe {
        let _ = GetClientRect(owner, &raw mut rc);
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &raw mut origin);
    }
    Rect::new(origin.x, origin.y, rc.right - rc.left, rc.bottom - rc.top)
}

impl OutlineWindow for WinOutlineWindow {
    fn open(
        &self,
        owner: NativeWindow,
        options: OutlineOptions,
        on_event: Box<dyn Fn(OutlineEvent)>,
    ) -> Result<()> {
        if self.live().is_some() {
            return Ok(());
        }
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES | ICC_TREEVIEW_CLASSES | ICC_LISTVIEW_CLASSES,
        };
        // SAFETY: init は有効な構造体
        let _ = unsafe { InitCommonControlsEx(&raw const init) };
        register_class()?;
        let owner_hwnd = hwnd_of(owner);
        let scale = scale_of(owner_hwnd);
        let rect = remembered_rect(scale, options.remember_geometry)
            .unwrap_or_else(|| outline_initial_rect(owner_client_rect(owner_hwnd), scale));
        let shared = Rc::new(Shared {
            hwnd: Cell::new(HWND::default()),
            tree: Cell::new(HWND::default()),
            list: Cell::new(HWND::default()),
            message: Cell::new(HWND::default()),
            sort_label: Cell::new(HWND::default()),
            sort_combo: Cell::new(HWND::default()),
            check_blank: Cell::new(HWND::default()),
            check_close: Cell::new(HWND::default()),
            check_focus: Cell::new(HWND::default()),
            copy: Cell::new(HWND::default()),
            jump: Cell::new(HWND::default()),
            cancel: Cell::new(HWND::default()),
            on_event,
            labels: options.labels.clone(),
            tree_title: RefCell::new(options.labels.title_tree.clone()),
            mode: Cell::new(Mode::Message),
            cell: RefCell::new(None),
            font: Cell::new(HFONT::default()),
            fill: RefCell::new(None),
            tree_items: RefCell::new(Vec::new()),
            closed: Cell::new(false),
            closing: RefCell::new(None),
            owner: Cell::new(owner_hwnd),
            docked: Cell::new(false),
            menu_btn: Cell::new(HWND::default()),
            ranges: Cell::new(None),
            menu_state: Cell::new(DockMenuState {
                remember_geometry: options.remember_geometry,
                ..DockMenuState::default()
            }),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            band_drag: Cell::new(None),
            caption_drag: Cell::new(false),
            tip: crate::tooltip::WinTooltip::new(),
            tip_attached: Cell::new(false),
            glyph_font: Cell::new(HFONT::default()),
            float_style: Cell::new(None),
            tabs: [
                Cell::new(HWND::default()),
                Cell::new(HWND::default()),
                Cell::new(HWND::default()),
            ],
            tab_sel: Cell::new(OutlineTab::Outline),
            ft_tree: Cell::new(HWND::default()),
            ft_source: Cell::new(HWND::default()),
            settings_btn: Cell::new(HWND::default()),
            ft: RefCell::new(filetree::FtState::default()),
        });
        let class = to_wide(WINDOW_CLASS);
        let title = to_wide(&options.labels.title_tree);
        // ウィンドウプロシージャに保持させる参照。`WM_NCDESTROY` で解放する(作成失敗時はここで解放)
        let raw = Rc::into_raw(shared.clone());
        // SAFETY: owner は自プロセスのウィンドウ。文字列は NUL 終端で呼び出しの間だけ有効。raw は `wnd_proc` が読む
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_TOOLWINDOW),
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WINDOW_STYLE(WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                Some(owner_hwnd),
                None,
                None,
                Some(raw.cast::<c_void>()),
            )
        };
        let hwnd = match created {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: 上で作成した参照は使われなかったためここで解放する
                drop(unsafe { Rc::from_raw(raw) });
                return Err(PlatformError(trf(
                    Id::ErrOutlineWindow,
                    &[&e.message().to_string()],
                )));
            }
        };
        shared.hwnd.set(hwnd);
        if let Err(e) = build_children(&shared, &options) {
            // SAFETY: 自分で作成したウィンドウ
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(e);
        }
        theme_window(&shared);
        set_content(&shared, OutlineContent::Message(String::new()));
        activate(hwnd);
        *self.shared.borrow_mut() = Some(shared.clone());
        if let Some(r) = options.dock_rect {
            // 初期状態からドッキング状態で表示する
            dock::dock_window(&shared, r);
            return Ok(());
        }
        // SAFETY: 自分で作成したウィンドウ
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.live().is_some()
    }

    fn set_content(&self, content: OutlineContent) {
        if let Some(shared) = self.live() {
            set_content(&shared, content);
        }
    }

    fn set_tree_title(&self, title: &str) {
        let Some(shared) = self.live() else { return };
        *shared.tree_title.borrow_mut() = title.to_string();
        // 一覧・ファイルツリー表示中はタイトルを変更しない(見出しツリー表示時に使用)
        if !matches!(shared.mode.get(), Mode::List | Mode::FileTree) {
            set_text(shared.hwnd.get(), title);
        }
    }

    fn selected(&self) -> Option<usize> {
        let shared = self.live()?;
        selected_item(&shared)
    }

    fn set_tab(&self, tab: OutlineTab) {
        if let Some(shared) = self.live() {
            filetree::set_tab(&shared, tab);
        }
    }

    fn set_file_tree_children(&self, parent: usize, children: Vec<FileTreeNode>) {
        // ファイルツリーは別コントロールのため、他コンテンツ表示中でも非表示のまま項目追加できる
        if let Some(shared) = self.live() {
            filetree::set_children(&shared, parent, &children);
        }
    }

    fn show_file_tree(&self) -> bool {
        let Some(shared) = self.live() else {
            return false;
        };
        if !filetree::has_tree(&shared) {
            return false;
        }
        cancel_fill(&shared);
        shared.mode.set(Mode::FileTree);
        set_text(shared.hwnd.get(), &shared.labels.title_file_tree);
        show_mode(&shared, true);
        true
    }

    fn set_visible(&self, visible: bool) {
        let Some(shared) = self.live() else { return };
        // ドッキング時は主ウィンドウの子のため、オーナーと一緒に表示/非表示になる(ここでは何もしない)
        if shared.docked.get() {
            return;
        }
        let hwnd = shared.hwnd.get();
        // SAFETY: hwnd は自分で作成したウィンドウ。表示時はアクティブ化せず、最小化中はそのままにする
        unsafe {
            if !visible {
                let _ = ShowWindow(hwnd, SW_HIDE);
            } else if !IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn bring_to_front(&self) {
        let Some(shared) = self.live() else { return };
        let hwnd = shared.hwnd.get();
        // ドッキング時は中身へフォーカスを移すのみ(前面化対象の独立ウィンドウではない)
        if shared.docked.get() {
            // SAFETY: コンテンツ表示コントロールは自分で作成したもの
            unsafe {
                let _ = SetFocus(Some(shared.content_control()));
            }
            return;
        }
        // SAFETY: hwnd は自分で作成したウィンドウ
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(shared.content_control()));
        }
    }

    fn close(&self) {
        let shared = self.live();
        // このハンドルは即座に手放す(`is_open` は false となり、次の `open` は新ウィンドウを作る)。状態は破棄までウィンドウが保持する
        *self.shared.borrow_mut() = None;
        let Some(shared) = shared else { return };
        let hwnd = shared.hwnd.get();
        // 位置とサイズは非表示前に記憶する(ドッキング時は記憶しない)
        remember_rect(&shared);
        shared.closed.set(true);
        // ドッキング時は親を解除する(主ウィンドウ破棄時にクローズ処理中ウィンドウが道連れになって停止しないように)
        dock::detach(&shared);
        dock::destroy_preview();
        // SAFETY: 自分で作成したウィンドウ。主ウィンドウ破棄時の道連れ停止を防ぐため非表示後にオーナーを解除する
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
        }
        // キー振り分け対象から外し、分割構築中なら停止する
        deactivate(hwnd);
        cancel_fill(&shared);
        let items = shared.tree_items.borrow().len();
        if tree_in_one_go(items, 0) {
            // 項目が少なければその場で破棄する(破棄時に OS が項目を削除する)
            // SAFETY: 自分で作成したウィンドウ
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }
        // 項目が多ければ `work` で分割削除し、完了後に破棄する(`close_slice`)。削除中は再描画を停止する
        send(shared.tree.get(), WM_SETREDRAW, 0, 0);
        clear_tree_selection(shared.tree.get());
        let drain = begin_drain(&mut shared.tree_items.borrow_mut());
        *shared.closing.borrow_mut() = Some(CloseJob { drain });
        self.closing.borrow_mut().push(shared);
    }

    fn focus_owner(&self, owner: NativeWindow) {
        let hwnd = hwnd_of(owner);
        // SAFETY: owner は app の主ウィンドウ。前面化に失敗した場合(OS 制限)は何もしない
        unsafe {
            if SetForegroundWindow(hwnd).as_bool() {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    fn apply_theme(&self) {
        if let Some(shared) = self.live() {
            theme_window(&shared);
        }
    }

    fn set_checks(&self, checks: OutlineChecks) {
        if let Some(shared) = self.live() {
            apply_checks(&shared, checks);
        }
    }

    fn set_enabled(&self, enabled: bool) {
        let Some(shared) = self.live() else { return };
        // SAFETY: hwnd は自分で作成したウィンドウ
        unsafe {
            let _ = EnableWindow(shared.hwnd.get(), enabled);
        }
    }

    fn remembered(&self) -> Option<OutlinePlacement> {
        self.live()
            .filter(|shared| !shared.docked.get())
            .and_then(|shared| placement_of(shared.hwnd.get()))
            .or_else(|| REMEMBERED.with(Cell::get))
    }

    fn dock(&self, rect: Rect) {
        if let Some(shared) = self.live() {
            dock::dock_window(&shared, rect);
        }
    }

    fn undock(&self, rect: Option<Rect>) {
        let Some(shared) = self.live() else { return };
        let owner = shared.owner.get();
        let scale = scale_of(owner);
        let rect = rect
            .or_else(|| remembered_rect(scale, shared.remember_geometry()))
            .unwrap_or_else(|| outline_initial_rect(owner_client_rect(owner), scale));
        dock::undock_window(&shared, rect);
    }

    fn is_docked(&self) -> bool {
        self.live().is_some_and(|shared| shared.docked.get())
    }

    fn set_dock_rect(&self, rect: Rect) {
        let Some(shared) = self.live() else { return };
        if !shared.docked.get() {
            return;
        }
        // SAFETY: hwnd は自分で作成したウィンドウ
        unsafe {
            let _ = SetWindowPos(
                shared.hwnd.get(),
                None,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        // 表示スケール変更に対応するため、現在の DPI でフォントを再生成して再配置する(位置変更時のみ呼ばれる)
        apply_font(&shared);
        layout(&shared);
    }

    fn set_dock_ranges(&self, ranges: Option<DockRanges>) {
        if let Some(shared) = self.live() {
            shared.ranges.set(ranges);
        }
    }

    fn set_dock_menu_state(&self, state: DockMenuState) {
        if let Some(shared) = self.live() {
            shared.menu_state.set(state);
        }
    }

    fn seed_remembered(&self, placement: OutlinePlacement) {
        REMEMBERED.with(|r| {
            if r.get().is_none() {
                r.set(Some(placement));
            }
        });
    }

    fn has_work(&self) -> bool {
        let filling = self
            .live()
            .is_some_and(|shared| shared.fill.borrow().is_some());
        filling || !self.closing.borrow().is_empty()
    }

    fn work(&self) -> bool {
        // 表示中ウィンドウのツリー構築を優先する
        if let Some(shared) = self.live()
            && shared.fill.borrow().is_some()
        {
            fill_slice(&shared);
            return self.has_work();
        }
        // クローズ処理中ウィンドウのツリー項目を先頭から分割削除し、完了したらウィンドウを破棄してリストから外す
        let first = self.closing.borrow().first().cloned();
        if let Some(shared) = first {
            let hwnd = shared.hwnd.get();
            // SAFETY: hwnd は自分で作成したウィンドウ(破棄済みなら false)
            let alive = unsafe { IsWindow(Some(hwnd)) }.as_bool();
            if !alive || close_slice(&shared) {
                if alive {
                    // SAFETY: 自分で作成したウィンドウ。`Rc<Shared>` を保持したまま破棄する(`WM_NCDESTROY` が
                    // ウィンドウ側の参照を解放しても、この `shared` が `Shared` の生存を保証する)
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                self.closing.borrow_mut().remove(0);
            }
        }
        self.has_work()
    }
}

/// イベントループに渡すメッセージ振り分けフック。現在開いているアウトラインウィンドウ(複数可)宛てのキーを
/// OS のダイアログ処理(Tab 移動・Enter 確定・Esc キャンセル・アクセスキー)へ渡す。
/// ウィンドウ内の F11・Alt+F2 は app へ通知する。処理したら true(winit はそのメッセージを無視する)。
/// `msg` は winit が渡す `MSG` へのポインタ
pub fn message_hook(msg: *const c_void) -> bool {
    if msg.is_null() {
        return false;
    }
    // SAFETY: winit は有効な MSG を指すポインタを渡す
    let msg = unsafe { &*msg.cast::<MSG>() };
    if !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) {
        return false;
    }
    // 宛先が開いているウィンドウ(またはその子)かを判定。借用中に OS を呼ばないようハンドルを複製して探索する
    let windows: Vec<isize> = ACTIVE.with(|a| a.borrow().clone());
    let owner = windows
        .into_iter()
        .map(|h| HWND(h as *mut c_void))
        .find(|&h| {
            // SAFETY: h は自分で作成したウィンドウ
            msg.hwnd == h || unsafe { IsChild(h, msg.hwnd) }.as_bool()
        });
    let Some(hwnd) = owner else {
        return false;
    };
    // SAFETY: 修飾キー状態の読み取りのみ
    let (ctrl, alt) = unsafe {
        (
            GetKeyState(i32::from(VK_CONTROL.0)) < 0,
            GetKeyState(i32::from(VK_MENU.0)) < 0,
        )
    };
    let key = msg.wParam.0 as u16;
    // タイトル帯ドラッグ中の Esc はドラッグをキャンセルする
    if msg.message == WM_KEYDOWN
        && key == windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE.0
        && shared_of(hwnd).is_some_and(dock::cancel_band_drag)
    {
        return true;
    }
    let event = if msg.message == WM_KEYDOWN && key == VK_F11.0 && !ctrl && !alt {
        Some(OutlineEvent::ShowOutline)
    } else if msg.message == WM_SYSKEYDOWN && key == VK_F2.0 && alt && !ctrl {
        Some(OutlineEvent::ShowBookmarks)
    } else {
        None
    };
    if let Some(event) = event {
        if let Some(shared) = shared_of(hwnd) {
            shared.emit(event);
        }
        return true;
    }
    // SAFETY: hwnd は自分で作成したウィンドウ、msg は有効な MSG
    unsafe { IsDialogMessageW(hwnd, msg) }.as_bool()
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/outline_window/tests.rs"]
mod tests;
