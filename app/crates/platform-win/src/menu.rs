//! OS 標準のメニューバー(`MenuHost`)。
//!
//! メニューバーは `CreateMenu`・`AppendMenuW` で作り、ウィンドウを作るときに winit へ渡す(`with_menu`)。
//! 選択通知(`WM_COMMAND`)とメニュー展開時(`WM_INITMENUPOPUP`)のメッセージは winit のイベントに届かないため、
//! `SetWindowSubclass` でウィンドウプロシージャをサブクラス化して受け取る。
//!
//! `WM_INITMENUPOPUP` はメニューループ内から同期で届く。ここで app へ問い合わせても間に合わないため、
//! app 側で状態変更のたびに事前登録し(`set_state`)、ここでは登録済み状態を適用するのみとする。
//!
//! Alt キーの扱い。winit(0.30)は次のように処理する(`platform_impl/windows/event_loop.rs`・`keyboard.rs`)。
//! - `WM_SYSKEYDOWN`: キーイベントを app へ送り(Alt+F4 を除く)、`DefWindowProc` に渡す
//! - `WM_SYSCHAR`: キーイベントの文字として使い、**`DefWindowProc` に渡さず 0 を返す**。
//!   `DefWindowProc` は Alt+文字を `WM_SYSCOMMAND`(`SC_KEYMENU`、`lParam` が文字)に変換してメニューを開くため、
//!   そのままでは Alt+文字でメニューが開かない。
//! - `WM_SYSKEYUP`: ウィンドウにメニューがあれば `DefWindowProc` に渡す(Alt 単独押しで離すと、`lParam` が 0 の
//!   `SC_KEYMENU` が送られてメニューバーへフォーカスが移る)
//!
//! そこで、サブクラス化したウィンドウプロシージャでは次のように処理する。
//! 抑止するのは `SC_KEYMENU` のみでキーメッセージ自体は winit に流すため、修飾キーの状態は崩れない。
//! - Alt+文字: winit がキーイベントを生成した後で `DefWindowProc` に渡してメニューを開く。
//!   パネルのアクセスキーを優先するとき(`set_mnemonics(false)`)は渡さない。
//!   アプリ独自のキーに割り当てた Alt+文字(`set_app_alt_keys`)も `DefWindowProc` に渡さない
//!   (メニューにアクセスキーが無いため警告音が鳴るのを防ぐ。`SC_KEYMENU` で届いたものも抑止する)
//! - Alt 単独押しで離したとき: Alt を押したままマウスや他キーを使った後は、メニューバーへ移らない
//! - Alt+F4 と F10(修飾問わず)のうち `set_os_keys` で指定されたキー: `DefWindowProc` に渡さない
//!   (ウィンドウが閉じたりメニューバーへ移ったりしない)。押下時にコールバックでアプリへ通知する(キーリピートは除外)
//! - それ以外(Alt 単独押し、未指定の F4・F10、Alt+Space)は Windows 標準の動作のまま

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use reppuu_platform::{
    DynamicItem, DynamicSlot, MenuEntry, MenuHost, MenuId, MenuMark, MenuState, NativeMenu,
    NativeWindow, OsKey, OsKeyBase, PlatformError, ReconvertText, Result,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, DeleteObject, FillRect, GetWindowDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{IBindCtx, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, IDropSource};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    DragDetect, GetKeyState, VK_CONTROL, VK_F4, VK_F10, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    BHID_DataObject, DefSubclassProc, IShellItem, RemoveWindowSubclass,
    SHCreateItemFromParsingName, SHDoDragDrop, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateMenu, CreatePopupMenu, DefWindowProcW, DrawMenuBar, EndMenu, GetMenu, GetMenuItemCount,
    GetMenuItemInfoW, GetMenuStringW, GetSystemMenu, GetWindowRect, HMENU, HTCLIENT, HTSYSMENU,
    MENU_ITEM_FLAGS, MENUITEMINFOW, MF_BYPOSITION, MF_CHECKED, MF_GRAYED, MFS_CHECKED,
    MFS_DISABLED, MFS_ENABLED, MFS_UNCHECKED, MFT_RADIOCHECK, MFT_STRING, MIIM_BITMAP, MIIM_FTYPE,
    MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage,
    SC_KEYMENU, SetMenu, SetMenuItemInfoW, WM_COMMAND, WM_DESTROY, WM_DRAWITEM, WM_ENTERMENULOOP,
    WM_ERASEBKGND, WM_EXITMENULOOP, WM_INITMENUPOPUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MEASUREITEM, WM_MENUCHAR,
    WM_MOUSEACTIVATE, WM_NCACTIVATE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_NCPAINT, WM_PAINT, WM_QUIT,
    WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_SYSCHAR, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDBLCLK, WM_XBUTTONDOWN,
};
use windows::core::PCWSTR;

use crate::darkmenu;
use crate::darkui;
use crate::menuicon;
use crate::reconvert;
use crate::wide::{path_wide, to_wide};

/// サブクラス ID(同一ウィンドウ内で一意の値)
const SUBCLASS_ID: usize = 0x5265_7070;
/// `SC_KEYMENU` の `wParam` の下位 4 ビットは OS 予約
const SC_MASK: usize = 0xFFF0;
/// `SC_KEYMENU` の `lParam`: Alt+Space(システムメニュー)の文字
const KEYMENU_SPACE: isize = b' ' as isize;
/// `WM_SYSKEYDOWN` の `lParam` の 29 ビット目: Alt 押下中
const KEY_ALT_DOWN: isize = 1 << 29;
/// `WM_SYSKEYDOWN` の `lParam` の 30 ビット目: 直前状態が押下(キーリピート)
const KEY_WAS_DOWN: isize = 1 << 30;

fn err(what: &str, e: &windows::core::Error) -> PlatformError {
    PlatformError(format!("{what}: {}", e.message()))
}

/// 項目が選ばれたときに呼ぶ関数
type CommandFn = Rc<dyn Fn(MenuId)>;
/// OS が先に取るキーが押されたときに呼ぶ関数
type OsKeyFn = Rc<dyn Fn(OsKey)>;

/// サブクラス化したウィンドウプロシージャと `MenuHost` が共有する状態。UI スレッド専用
struct Shared {
    /// メニュー展開時に適用する状態(`Rc` ごと差し替え、適用中は借用を保持しない)
    state: RefCell<Rc<MenuState>>,
    /// Alt+文字でメニューを開いてよいか
    mnemonics: Cell<bool>,
    /// アプリ固有キーに使う Alt+文字(小文字)。メニュー探索を行わず警告音も抑止する
    app_alt_keys: RefCell<Vec<char>>,
    /// 現在の Alt 押下中に、Alt を押したままマウスまたは他キーを使用したか
    alt_used: Cell<bool>,
    /// `WM_SYSCHAR` 処理中に文字付きの `SC_KEYMENU` が届いたか(winit が `DefWindowProc` に渡した印)
    keymenu_seen: Cell<bool>,
    on_command: RefCell<Option<CommandFn>>,
    /// OS へ渡さずアプリキーとして扱う F4・F10 の組み合わせ(未登録の組み合わせは OS に任せる)
    os_keys: RefCell<Vec<OsKey>>,
    /// `os_keys` 押下時に呼ぶコールバック
    on_os_key: RefCell<Option<OsKeyFn>>,
    /// 動的に内容が変わるサブメニュー(`MenuEntry::Dynamic`)のハンドルとスロット識別子
    dynamic_menus: RefCell<Vec<(isize, DynamicSlot)>>,
    /// スロットごとの展開時項目リスト(app が事前登録する)
    dynamic_items: RefCell<HashMap<DynamicSlot, Rc<Vec<DynamicItem>>>>,
    /// IME 再変換に渡すキャレット周囲の文字列
    reconvert_text: RefCell<Option<ReconvertText>>,
    /// IME が決定した再変換範囲(UTF-16 の位置と長さ。app が取り出す)
    reconvert_target: Cell<Option<(usize, usize)>>,
    /// ウィンドウをアクティブにするクライアント領域クリックにフラグを残すか
    mark_activate: Cell<bool>,
    /// ウィンドウをアクティブにしたクリックのフラグ(app が取り出す。フォーカス喪失でクリア)
    activate_click: Cell<bool>,
    /// タイトルバー左のアイコンをドラッグした際に渡すファイル(None なら通常動作)
    drag_file: RefCell<Option<PathBuf>>,
    /// `WM_PAINT` 処理中か
    painting: Cell<bool>,
    /// メニューバーまたはシステムメニューを開いているか(コンテキストメニューは除外)
    menu_open: Cell<bool>,
}

pub struct WinMenuHost {
    shared: Rc<Shared>,
}

impl WinMenuHost {
    pub fn new() -> Self {
        Self {
            shared: Rc::new(Shared {
                state: RefCell::new(Rc::new(MenuState::default())),
                mnemonics: Cell::new(true),
                app_alt_keys: RefCell::new(Vec::new()),
                alt_used: Cell::new(false),
                keymenu_seen: Cell::new(false),
                on_command: RefCell::new(None),
                os_keys: RefCell::new(Vec::new()),
                on_os_key: RefCell::new(None),
                dynamic_menus: RefCell::new(Vec::new()),
                dynamic_items: RefCell::new(HashMap::new()),
                reconvert_text: RefCell::new(None),
                reconvert_target: Cell::new(None),
                mark_activate: Cell::new(false),
                activate_click: Cell::new(false),
                drag_file: RefCell::new(None),
                painting: Cell::new(false),
                menu_open: Cell::new(false),
            }),
        }
    }
}

/// `menu` に項目を追加する。サブメニューは作成して追加し、失敗時は作成済みの分を破棄せずに呼び出し側へ返す。
/// 動的サブメニュー(`MenuEntry::Dynamic`)は空のメニューを追加し、ハンドルとスロット識別子を `dynamic` に記録する
///
/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn fill(
    menu: HMENU,
    entries: &[MenuEntry],
    dynamic: &mut Vec<(isize, DynamicSlot)>,
    bar: bool,
) -> Result<()> {
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                let text = match item.shortcut.as_deref() {
                    Some(s) => format!("{}\t{s}", item.label),
                    None => item.label.clone(),
                };
                // SAFETY: 文字列は呼び出しの間だけ有効(複製される)
                unsafe { darkmenu::append_item(menu, MENU_ITEM_FLAGS(0), item.id as usize, &text) }
                    .map_err(|e| err("メニューの項目を足せない", &e))?;
                // アイコンはメニュー展開時(ライト)または描画時(ダーク)に項目 ID から参照する
                menuicon::set_icon(item.id, item.icon.clone());
            }
            MenuEntry::Separator => {
                // SAFETY: 区切りは文字列を取らない
                unsafe { darkmenu::append_separator(menu) }
                    .map_err(|e| err("メニューの区切りを足せない", &e))?;
            }
            MenuEntry::Submenu { label, entries } => {
                // SAFETY: 作成したハンドルは追加成功で親の所有になり、失敗時はここで破棄する
                unsafe {
                    let sub = CreatePopupMenu().map_err(|e| err("メニューを作れない", &e))?;
                    if let Err(e) = fill(sub, entries, dynamic, false) {
                        darkmenu::destroy_menu(sub);
                        return Err(e);
                    }
                    if let Err(e) =
                        darkmenu::append_submenu(menu, sub, MENU_ITEM_FLAGS(0), label, bar)
                    {
                        darkmenu::destroy_menu(sub);
                        return Err(err("メニューの項目を足せない", &e));
                    }
                }
            }
            MenuEntry::Dynamic { label, slot } => {
                // SAFETY: 作成したハンドルは追加成功で親の所有になり、失敗時はここで破棄する
                unsafe {
                    let sub = CreatePopupMenu().map_err(|e| err("メニューを作れない", &e))?;
                    if let Err(e) =
                        darkmenu::append_submenu(menu, sub, MENU_ITEM_FLAGS(0), label, bar)
                    {
                        darkmenu::destroy_menu(sub);
                        return Err(err("メニューの項目を足せない", &e));
                    }
                    dynamic.push((sub.0 as isize, *slot));
                }
            }
        }
    }
    Ok(())
}

/// 動的サブメニュー `menu` の内容を `items` で再構築する(展開時)。
/// 無効項目(「(なし)」)は `apply_state` の状態再適用対象外とする
///
/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn rebuild_dynamic(menu: HMENU, items: &[DynamicItem]) {
    // SAFETY: 位置は項目の数の範囲。文字列は NUL 終端で、呼び出しの間だけ有効(AppendMenuW が複製する)
    unsafe {
        darkmenu::clear_menu(menu);
        // 背景設定は再構築しても維持される(メニュー側に保持されている)
        for item in items {
            if item.separator {
                let _ = darkmenu::append_separator(menu);
                continue;
            }
            let mut flags = if item.enabled {
                MENU_ITEM_FLAGS(0)
            } else {
                MF_GRAYED
            };
            if item.checked {
                flags |= MF_CHECKED;
            }
            let _ = darkmenu::append_item(menu, flags, item.id as usize, &item.label);
            // 項目アイコン(お気に入りの星)。ダークは描画時に ID から引き、ライトはビットマップを設定する
            menuicon::set_icon(item.id, item.icon.clone());
            if !darkui::is_dark()
                && let Some(picture) = &item.icon
            {
                let icon = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_BITMAP,
                    hbmpItem: menuicon::bitmap_for(picture, !item.enabled).unwrap_or_default(),
                    ..Default::default()
                };
                let _ = SetMenuItemInfoW(menu, item.id, false, &raw const icon);
            }
        }
    }
}

impl MenuHost for WinMenuHost {
    fn build(&self, bar: &[MenuEntry]) -> Result<NativeMenu> {
        // SAFETY: 作成したハンドルは成功時に呼び出し側(ウィンドウ)の所有になり、失敗時はここで破棄する
        unsafe {
            let menu = CreateMenu().map_err(|e| err("メニューバーを作れない", &e))?;
            let mut dynamic = Vec::new();
            // メニューバーはプロセスがダークモードでも標準項目で作成する。ウィンドウ作成時(サブクラス化前)に
            // サイズ計測されると幅が決まらないため、ウィンドウ設定後の `apply_theme` でオーナー描画項目へ変換する(1 つ目のウィンドウと同じ経路)
            match darkmenu::with_plain_items(|| fill(menu, bar, &mut dynamic, true)) {
                Ok(()) => {
                    *self.shared.dynamic_menus.borrow_mut() = dynamic;
                    darkmenu::set_background(menu, darkui::is_dark());
                    Ok(NativeMenu(menu.0 as isize))
                }
                Err(e) => {
                    darkmenu::destroy_menu(menu);
                    Err(e)
                }
            }
        }
    }

    fn attach(&self, window: NativeWindow, on_command: Box<dyn Fn(MenuId)>) -> Result<()> {
        *self.shared.on_command.borrow_mut() = Some(Rc::from(on_command));
        let hwnd = HWND(window.0 as *mut c_void);
        // サブクラスプロシージャに保持させる参照。`WM_NCDESTROY` で解放する
        let data = Rc::into_raw(self.shared.clone()) as usize;
        // SAFETY: hwnd は自プロセスのウィンドウ(UI スレッドで作成)。data は `subclass_proc` が `Shared` として読む
        let ok = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, data) };
        if !ok.as_bool() {
            // SAFETY: 上で作成した参照は使われなかったためここで解放する
            drop(unsafe { Rc::from_raw(data as *const Shared) });
            return Err(PlatformError("窓の処理を差し替えられない".into()));
        }
        Ok(())
    }

    fn set_state(&self, state: MenuState) {
        *self.shared.state.borrow_mut() = Rc::new(state);
    }

    fn set_mnemonics(&self, enabled: bool) {
        self.shared.mnemonics.set(enabled);
    }

    fn set_mark_activate_click(&self, enabled: bool) {
        self.shared.mark_activate.set(enabled);
        if !enabled {
            self.shared.activate_click.set(false);
        }
    }

    fn take_activate_click(&self) -> bool {
        self.shared.activate_click.take()
    }

    fn set_drag_file(&self, file: Option<PathBuf>) {
        *self.shared.drag_file.borrow_mut() = file;
    }

    fn replace_menu(&self, window: NativeWindow, bar: &[MenuEntry]) -> Result<()> {
        let hwnd = HWND(window.0 as *mut c_void);
        let new = self.build(bar)?;
        let new = HMENU(new.0 as *mut c_void);
        // SAFETY: hwnd は自プロセスのウィンドウ。新しいメニューは設定成功でウィンドウの所有になり、失敗時はここで破棄する。
        // 旧メニューは差し替え後にオーナー描画項目データを解放して破棄する
        unsafe {
            let old = GetMenu(hwnd);
            if SetMenu(hwnd, Some(new)).is_err() {
                darkmenu::destroy_menu(new);
                return Err(PlatformError("メニューバーを取り替えられない".into()));
            }
            if !old.0.is_null() {
                darkmenu::destroy_menu(old);
            }
        }
        discard_menu_commands(hwnd);
        // ウィンドウ設定後に現在のテーマでオーナー描画項目へ変換する
        self.apply_theme(window);
        Ok(())
    }

    fn close_menu(&self) -> bool {
        let open = self.shared.menu_open.get();
        if open {
            // SAFETY: このスレッドで開いているメニューを閉じる
            let _ = unsafe { EndMenu() };
        }
        open
    }

    fn set_app_alt_keys(&self, keys: &[char]) {
        *self.shared.app_alt_keys.borrow_mut() =
            keys.iter().map(char::to_ascii_lowercase).collect();
    }

    fn set_os_keys(&self, keys: &[OsKey], on_key: Box<dyn Fn(OsKey)>) {
        *self.shared.os_keys.borrow_mut() = keys.to_vec();
        *self.shared.on_os_key.borrow_mut() = Some(Rc::from(on_key));
    }

    fn set_reconvert_text(&self, text: Option<ReconvertText>) {
        *self.shared.reconvert_text.borrow_mut() = text;
    }

    fn start_reconvert(&self, window: NativeWindow) -> Option<(usize, usize)> {
        let text = self.shared.reconvert_text.borrow().clone()?;
        let hwnd = HWND(window.0 as *mut c_void);
        // SAFETY: hwnd は自プロセスのウィンドウ(UI スレッドで作成)
        unsafe { reconvert::start(hwnd, &text) }
    }

    fn take_reconvert_target(&self) -> Option<(usize, usize)> {
        self.shared.reconvert_target.take()
    }

    fn apply_theme(&self, window: NativeWindow) {
        let hwnd = HWND(window.0 as *mut c_void);
        // SAFETY: hwnd は自プロセスのウィンドウ。メニューハンドルはウィンドウ所有(破棄しない)
        unsafe {
            let menu = GetMenu(hwnd);
            if !menu.0.is_null() {
                darkmenu::convert_tree(menu, darkui::is_dark(), true);
                let _ = DrawMenuBar(hwnd);
                paint_bar_line(hwnd);
            }
            // システムメニュー(タイトルバー右クリック・Alt+Space)。ID と無効状態は OS に任せ、描画方法のみ切り替える
            let system = GetSystemMenu(hwnd, false);
            if !system.0.is_null() {
                darkmenu::convert_tree(system, darkui::is_dark(), false);
            }
        }
    }

    fn set_dynamic(&self, slot: DynamicSlot, items: Vec<DynamicItem>) {
        self.shared
            .dynamic_items
            .borrow_mut()
            .insert(slot, Rc::new(items));
    }
}

/// 選択済みだが未配信のメニュー通知(`WM_COMMAND`)を破棄する(ID が差し替え前のもののため)
fn discard_menu_commands(hwnd: HWND) {
    let mut msg = MSG::default();
    // SAFETY: hwnd は自プロセスのウィンドウ。取り出したメッセージはここで破棄する
    unsafe {
        while PeekMessageW(&raw mut msg, Some(hwnd), WM_COMMAND, WM_COMMAND, PM_REMOVE).as_bool() {
            // WM_QUIT は範囲指定に関わらず取り出されるため再投稿する
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
    }
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}

/// 展開しようとしている `menu` の各項目に有効/無効とチェック/ラジオマークを適用する(サブメニューは展開時に別途通知される)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn apply_state(menu: HMENU, state: &MenuState) {
    // SAFETY: 位置は項目の数の範囲。構造体は大きさを書いて渡す
    unsafe {
        let size = size_of::<MENUITEMINFOW>() as u32;
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let mut info = MENUITEMINFOW {
                cbSize: size,
                fMask: MIIM_ID | MIIM_SUBMENU,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, pos, true, &raw mut info).is_err() {
                continue;
            }
            // サブメニューを持つ項目とセパレーター(ID 0)は状態を持たない
            if !info.hSubMenu.0.is_null() || info.wID == 0 {
                continue;
            }
            let s = state.get(info.wID);
            let enabled = if s.enabled { MFS_ENABLED } else { MFS_DISABLED };
            let checked = if s.mark == MenuMark::None {
                MFS_UNCHECKED
            } else {
                MFS_CHECKED
            };
            // オーナー描画項目は型を変更せず(ラジオマークは項目データ側で保持)、状態のみ更新する
            let owner = darkmenu::set_radio(menu, pos, s.mark == MenuMark::Radio);
            let set = MENUITEMINFOW {
                cbSize: size,
                fMask: if owner {
                    MIIM_STATE
                } else {
                    MIIM_STATE | MIIM_FTYPE
                },
                fType: if s.mark == MenuMark::Radio {
                    MFT_RADIOCHECK
                } else {
                    MFT_STRING
                },
                fState: enabled | checked,
                ..Default::default()
            };
            let _ = SetMenuItemInfoW(menu, pos, true, &raw const set);
            // 項目アイコン(ライトの標準項目のみ。ダークは自前描画)。無効項目はグレー表示
            if !owner && let Some(picture) = menuicon::icon_of(info.wID) {
                let bitmap = menuicon::bitmap_for(&picture, !s.enabled).unwrap_or_default();
                let icon = MENUITEMINFOW {
                    cbSize: size,
                    fMask: MIIM_BITMAP,
                    hbmpItem: bitmap,
                    ..Default::default()
                };
                let _ = SetMenuItemInfoW(menu, pos, true, &raw const icon);
            }
            // 状態に応じて文言が変わる項目。オーナー描画項目は保持中の文言を更新し、それ以外は OS の文字列を更新する
            if let Some(label) = state.label(info.wID)
                && !darkmenu::set_label(menu, pos, label)
            {
                // OS 文字列は「文言\tショートカット」。右側のキー表示は既存文字列から引き継ぐ
                let mut buf = [0u16; 256];
                let n = GetMenuStringW(menu, pos, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
                let old = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
                let mut wide = to_wide(&keep_shortcut(label, &old));
                let text = MENUITEMINFOW {
                    cbSize: size,
                    fMask: MIIM_STRING,
                    dwTypeData: windows::core::PWSTR(wide.as_mut_ptr()),
                    ..Default::default()
                };
                let _ = SetMenuItemInfoW(menu, pos, true, &raw const text);
            }
        }
    }
}

/// 新しい文言 `label` に、今の文字列 `old`(「文言\tキー」)の右のキーの表示を付ける。`old` にキーが無ければ文言だけ
fn keep_shortcut(label: &str, old: &str) -> String {
    match old.split_once('\t') {
        Some((_, key)) => format!("{label}\t{key}"),
        None => label.to_string(),
    }
}

/// 文字の符号 `code`(`WM_SYSCHAR` の `wParam`、`SC_KEYMENU` の `lParam`)が、アプリが使う Alt+文字か
fn is_app_alt_key(shared: &Shared, code: usize) -> bool {
    u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .map(|c| c.to_ascii_lowercase())
        .is_some_and(|c| shared.app_alt_keys.borrow().contains(&c))
}

/// いま Alt を押しているか
fn alt_is_down() -> bool {
    // SAFETY: 引数は仮想キーだけ。戻りの最上位ビットが「押している」
    unsafe { GetKeyState(i32::from(VK_MENU.0)) < 0 }
}

/// `WM_SYSKEYDOWN` が OS 側で先に処理されるキー(Alt+F4、修飾不問の F10)であればそのキーを返す。
/// `vk` は仮想キー、`lparam` はメッセージの `lParam`(Alt 押下判定に使用)、`shift`・`ctrl` は押下状態
fn os_key_of(vk: u16, lparam: isize, shift: bool, ctrl: bool) -> Option<OsKey> {
    let alt = lparam & KEY_ALT_DOWN != 0;
    let base = if vk == VK_F4.0 && alt {
        OsKeyBase::F4
    } else if vk == VK_F10.0 {
        OsKeyBase::F10
    } else {
        return None;
    };
    Some(OsKey {
        base,
        shift,
        ctrl,
        alt,
    })
}

/// キーリピート通知か(`lParam` の 30 ビット目: 直前状態が押下)
fn is_key_repeat(lparam: isize) -> bool {
    lparam & KEY_WAS_DOWN != 0
}

/// いま Shift・Ctrl を押しているか(戻りは (Shift, Ctrl))
fn shift_ctrl_state() -> (bool, bool) {
    // SAFETY: 引数は仮想キーだけ。戻りの最上位ビットが「押している」
    unsafe {
        (
            GetKeyState(i32::from(VK_SHIFT.0)) < 0,
            GetKeyState(i32::from(VK_CONTROL.0)) < 0,
        )
    }
}

/// 非クライアント領域のマウスメッセージの `lParam`(スクリーン座標。下位ワードが x、上位ワードが y、どちらも符号付き)から点を取得する
fn point_of_lparam(lparam: isize) -> (i32, i32) {
    (i32::from(lparam as i16), i32::from((lparam >> 16) as i16))
}

/// タイトルバー左アイコン押下時の処理。ドラッグ開始しきい値を超えて動かした場合、`path` のファイルを
/// エクスプローラーと同じ形式(コピー・リンク)でドラッグし true を返す。
/// 動かさずに離した場合やドラッグ開始に失敗した場合は false(通常のシステムメニュー処理に委ねる)
fn drag_title_icon(hwnd: HWND, point: (i32, i32), path: &Path) -> bool {
    let wide = path_wide(path);
    // SAFETY: hwnd は自プロセスのウィンドウ(UI スレッドで作成)。文字列は NUL 終端で呼び出しの間だけ有効。
    // ドラッグはモーダルループで完了まで戻らない(UI スレッドは OLE 初期化済み)
    unsafe {
        // ファイルが無い・名前が引けないときは、ドラッグを始めない(押す前に決めるので、押した動きは変わらない)
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
        else {
            return false;
        };
        let (x, y) = point;
        if !DragDetect(hwnd, POINT { x, y }).as_bool() {
            return false;
        }
        let Ok(data) = item.BindToHandler::<_, IDataObject>(None::<&IBindCtx>, &BHID_DataObject)
        else {
            return false;
        };
        let effects = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0);
        // ドロップ結果(コピー・リンク・キャンセル)は使用しない
        let _ = SHDoDragDrop(Some(hwnd), &data, None::<&IDropSource>, effects);
        true
    }
}

/// ダークモード時、メニューバー直下に OS が描画する細線をメニュー背景色で塗りつぶす
/// (非クライアント領域の再描画後に呼ぶ)。メニューバーが無ければ何もしない
fn paint_bar_line(hwnd: HWND) {
    let Some(pal) = darkui::palette() else {
        return;
    };
    // SAFETY: hwnd は自プロセスのウィンドウ。取得した DC は解放し、作成したブラシは破棄する
    unsafe {
        if GetMenu(hwnd).0.is_null() {
            return;
        }
        let mut window = RECT::default();
        if GetWindowRect(hwnd, &raw mut window).is_err() {
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &raw mut origin).as_bool() {
            return;
        }
        // クライアント領域上端(ウィンドウ座標)直上の 1 px 行
        let top = origin.y - window.top;
        let line = RECT {
            left: 0,
            top: top - 1,
            right: window.right - window.left,
            bottom: top,
        };
        let hdc = GetWindowDC(Some(hwnd));
        if !hdc.is_invalid() {
            let brush = darkui::solid_brush(pal.menu.bg);
            FillRect(hdc, &raw const line, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            ReleaseDC(Some(hwnd), hdc);
        }
    }
}

/// サブクラス化されたウィンドウプロシージャ。未処理のメッセージは元のプロシージャ(winit)へ委譲する
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `attach` が `Rc::into_raw` で渡した `Shared`。`WM_NCDESTROY` で解放するまで有効
    let shared = unsafe { &*(data as *const Shared) };
    match msg {
        // ダークモード時のオーナー描画項目の計測・描画・アクセスキー処理
        WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR => {
            if let Some(r) = darkmenu::handle_message(hwnd, msg, wparam, lparam) {
                return r;
            }
        }
        // 非クライアント領域の再描画後、メニューバー直下の細線を塗りつぶす
        WM_NCPAINT | WM_NCACTIVATE => {
            // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            paint_bar_line(hwnd);
            return r;
        }
        // winit は `WM_PAINT` で先にアプリへ再描画要求を送り(ここで中身が描画される)、その後 `DefWindowProc` に渡す。
        // 背景消去フラグが残っていると内部で `WM_ERASEBKGND` が届き、描画内容が背景ブラシで上書きされる。
        // `WM_PAINT` 中に届いた場合は塗らずに「消去済み」を返す(それ以外は OS に任せる)
        WM_PAINT => {
            let outer = shared.painting.replace(true);
            // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            shared.painting.set(outer);
            return r;
        }
        WM_ERASEBKGND if shared.painting.get() => return LRESULT(1),
        // IME 変換キーからの再変換要求: キャレット周囲の文字列で応答する
        reconvert::WM_IME_REQUEST => {
            let text = shared.reconvert_text.borrow().clone();
            // SAFETY: `lParam` は IME が渡した `RECONVERTSTRING` へのポインター(または 0)
            let answered = unsafe {
                reconvert::answer(text.as_ref(), wparam, lparam, |range| {
                    shared.reconvert_target.set(Some(range));
                })
            };
            if let Some(r) = answered {
                return r;
            }
        }
        WM_COMMAND => {
            // 上位語 0 がメニューの項目(1 はアクセラレーター)、`lParam` 0 はコントロールからではない
            let id = loword(wparam.0);
            if hiword(wparam.0) == 0 && lparam.0 == 0 && id != 0 {
                let f = shared.on_command.borrow().clone();
                if let Some(f) = f {
                    f(id);
                }
                return LRESULT(0);
            }
        }
        WM_INITMENUPOPUP => {
            // `lParam` の上位語が非 0 ならシステムメニュー。ポップアップメニュー表示中はメニューバー状態を適用しない
            if hiword(lparam.0 as usize) == 0 && !darkmenu::popup_active() {
                let menu = HMENU(wparam.0 as *mut c_void);
                let slot = shared
                    .dynamic_menus
                    .borrow()
                    .iter()
                    .find(|(h, _)| *h == menu.0 as isize)
                    .map(|(_, s)| *s);
                if let Some(slot) = slot {
                    // 動的サブメニュー: app が事前登録した項目で再構築する
                    let items = shared.dynamic_items.borrow().get(&slot).cloned();
                    let list: &[DynamicItem] = items.as_deref().map_or(&[], |v| v.as_slice());
                    // SAFETY: hwnd は有効なウィンドウ。`wParam` は展開中のメニューハンドル
                    unsafe {
                        // アイコンサイズは対象ウィンドウの DPI で決定する
                        menuicon::set_dpi(windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd));
                        rebuild_dynamic(menu, list);
                    }
                } else {
                    let state = shared.state.borrow().clone();
                    // SAFETY: hwnd は有効なウィンドウ。`wParam` は展開中のメニューハンドル
                    unsafe {
                        // アイコンサイズは対象ウィンドウの DPI で決定する
                        menuicon::set_dpi(windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd));
                        apply_state(menu, &state);
                    }
                }
            }
        }
        // `wParam` が 0 でないのは、右クリックのメニュー
        WM_ENTERMENULOOP if wparam.0 == 0 => shared.menu_open.set(true),
        WM_EXITMENULOOP if wparam.0 == 0 => shared.menu_open.set(false),
        WM_SYSCOMMAND if wparam.0 & SC_MASK == SC_KEYMENU as usize => {
            if lparam.0 == 0 {
                // Alt を押して離しただけ。押したまま何かを使っていたら、メニューバーには移らない
                if shared.alt_used.get() {
                    return LRESULT(0);
                }
            } else {
                shared.keymenu_seen.set(true);
                // Alt+文字(Alt+Space のシステムメニューは除く)。パネルのアクセスキーを優先する。
                // アプリが使う文字は、メニューを探させない(見つからずに警告音が鳴るため)
                if lparam.0 != KEYMENU_SPACE
                    && (!shared.mnemonics.get() || is_app_alt_key(shared, lparam.0 as usize))
                {
                    return LRESULT(0);
                }
            }
        }
        WM_SYSCHAR => {
            shared.keymenu_seen.set(false);
            // 先に winit へキーイベント(app 送信用)を生成させる
            // SAFETY: サブクラスプロシージャが受け取った引数をそのまま渡す
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            // winit は `DefWindowProc` に渡さないため、そのままでは Alt+文字でメニューが開かない。
            // 既に渡されていた場合(`SC_KEYMENU` が到達済み)は二重オープンを防ぐため何もしない。
            // 非印字文字(Ctrl+Alt+文字の制御文字)と Alt+Space(winit が `WM_SYSKEYDOWN` で処理済み)は渡さない
            if !shared.keymenu_seen.get()
                && shared.mnemonics.get()
                && wparam.0 > KEYMENU_SPACE as usize
                && !is_app_alt_key(shared, wparam.0)
            {
                // SAFETY: 受け取ったメッセージをそのまま渡す(`SC_KEYMENU` が送られメニューが開く)
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            return r;
        }
        WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            // Alt+F4 と F10 のうちアプリキーに割り当てたものは、元のプロシージャ(winit)へ渡すと
            // `DefWindowProc` がウィンドウクローズやメニュー起動を行ってしまうため、ここで抑止してアプリへ通知する(リピートは破棄)
            let (shift, ctrl) = shift_ctrl_state();
            if let Some(key) = os_key_of(vk, lparam.0, shift, ctrl)
                && shared.os_keys.borrow().contains(&key)
            {
                shared.alt_used.set(true);
                if !is_key_repeat(lparam.0) {
                    let f = shared.on_os_key.borrow().clone();
                    if let Some(f) = f {
                        f(key);
                    }
                }
                return LRESULT(0);
            }
            if vk == VK_MENU.0 {
                // 押しっぱなしの繰り返しではない、新しい押下
                if lparam.0 & KEY_WAS_DOWN == 0 {
                    shared.alt_used.set(false);
                }
            } else if vk == VK_F10.0 {
                // F10 は Alt なしのメニューの合図(Alt の押下の記録とは関係ない)
                shared.alt_used.set(false);
            } else if lparam.0 & KEY_ALT_DOWN != 0 {
                shared.alt_used.set(true);
            }
        }
        WM_SYSKEYUP => {
            // 離したときの `SC_KEYMENU` はこの中で元のプロシージャから送られる。完了後に次回押下へ備えて戻す
            // SAFETY: サブクラスプロシージャが受け取った引数をそのまま渡す
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if wparam.0 as u16 == VK_MENU.0 {
                shared.alt_used.set(false);
            }
            return r;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN
        | WM_MBUTTONDBLCLK | WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => {
            if alt_is_down() {
                shared.alt_used.set(true);
            }
        }
        // タイトルバー左アイコン押下: ドラッグすれば現在ファイルを渡し、それ以外は元のプロシージャへ委譲する(システムメニュー表示)
        WM_NCLBUTTONDOWN if wparam.0 == HTSYSMENU as usize => {
            let file = shared.drag_file.borrow().clone();
            if let Some(path) = file
                && drag_title_icon(hwnd, point_of_lparam(lparam.0), &path)
            {
                return LRESULT(0);
            }
        }
        // 非アクティブウィンドウのクライアント領域クリックでアクティブ化する際にフラグを残す(ウィンドウ動作は変えない)
        WM_MOUSEACTIVATE => {
            // `lParam` の下位語はヒットテスト、上位語は押されたボタンメッセージ。左ボタンのみ対象
            if shared.mark_activate.get()
                && loword(lparam.0 as usize) == HTCLIENT
                && hiword(lparam.0 as usize) == WM_LBUTTONDOWN
            {
                shared.activate_click.set(true);
            }
        }
        WM_KILLFOCUS => {
            shared.alt_used.set(false);
            shared.activate_click.set(false);
        }
        WM_DESTROY => {
            // ウィンドウ破棄で OS がメニューバーも破棄するため、その前にオーナー描画項目データを解放する
            // SAFETY: hwnd は対象ウィンドウ。メニューはまだ有効
            unsafe {
                let menu = GetMenu(hwnd);
                if !menu.0.is_null() {
                    darkmenu::free_tree(menu);
                }
                let system = GetSystemMenu(hwnd, false);
                if !system.0.is_null() {
                    darkmenu::free_tree(system);
                }
            }
        }
        WM_NCDESTROY => {
            // SAFETY: ウィンドウ破棄時にサブクラスを解除し、`attach` で保持した参照を解放する。以後 `shared` は使用しない
            unsafe {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                drop(Rc::from_raw(data as *const Shared));
                return r;
            }
        }
        _ => {}
    }
    // SAFETY: 受け取ったメッセージをそのまま元のウィンドウプロシージャへ渡す
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/menu/tests.rs"]
mod tests;
