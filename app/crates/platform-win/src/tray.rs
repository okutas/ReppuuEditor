//! タスクトレイ(`TrayHost`)。通知領域アイコン 1 つ、グローバルホットキー、および通知受信用隠しウィンドウを管理する。
//!
//! - 通知受信ウィンドウは非表示のトップレベルウィンドウとする(`HWND_MESSAGE` ウィンドウは Explorer 再起動時の
//!   `TaskbarCreated` を受信できない)。アイコンは `NOTIFYICON_VERSION_4`、識別子は `uID`(GUID 未使用)。
//! - クリック: 右クリック・キーボード操作は即座にメニュー表示。左クリックはダブルクリック時間待機してからメニュー表示
//!   (待機中にダブルクリックが来た場合は「新規作成」のみ実行)。
//! - グローバルホットキーは `RegisterHotKey` を使用(`MOD_NOREPEAT` で長押しリピートを抑制)。
//! - メニュー表示は `popup` に委譲する(カーソル位置。構成は `PopupMenu` と同じ)。ダイアログ表示中(`set_suspended`)および
//!   メニュー表示中はイベントを破棄する(ダイアログを閉じた直後にメニューが遅れて開くのを防ぐため)。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reppuu_lang::{Id, tr};
use reppuu_platform::{HotKey, HotKeyKey, PlatformError, PopupItem, Result, TrayEvent, TrayHost};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GWLP_USERDATA,
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, HICON, IDI_APPLICATION, IMAGE_ICON,
    KillTimer, LR_LOADFROMFILE, LoadIconW, LoadImageW, RegisterClassExW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SetTimer, SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_CONTEXTMENU, WM_DRAWITEM, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_MEASUREITEM, WM_MENUCHAR,
    WM_NCCREATE, WM_NCDESTROY, WM_TIMER, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

use crate::popup::track_popup;
use crate::wide::{path_wide, to_wide};

/// 通知受信用ウィンドウのクラス名
const WINDOW_CLASS: &str = "ReppuuTrayWindow";
/// 通知領域アイコンの識別子(プロセス内一意)
const ICON_ID: u32 = 1;
/// グローバルホットキーの識別子(ウィンドウ内一意)
const HOTKEY_ID: i32 = 1;
/// 通知領域アイコンからのコールバックメッセージ ID
const WM_TRAY: u32 = WM_APP + 1;
/// アイコンのキーボード選択(Enter・Space)イベント(`NIN_SELECT` に `NINF_KEY` フラグを付与)
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;
/// 左クリック待機タイマーの ID
const CLICK_TIMER_ID: usize = 1;
/// アプリアイコンのリソース ID(EXE の RT_GROUP_ICON)
const APP_ICON_RESOURCE_ID: i32 = 1;
/// ツールチップ最大文字数(終端 NUL 込み)
const TIP_LEN: usize = 128;
/// ウィンドウクラス登録済みフラグ
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

// ---- キーの名前と、OS の仮想キーの対応 ----

/// 仮想キーの番号: 数字の `0`〜`9`(`0x30`〜)、英字の `A`〜`Z`(`0x41`〜)、`F1`(`0x70`)〜`F24`(`0x87`)
const VK_DIGIT_0: u32 = 0x30;
const VK_DIGIT_9: u32 = 0x39;
const VK_LETTER_A: u32 = 0x41;
const VK_LETTER_Z: u32 = 0x5A;
const VK_F1: u32 = 0x70;
const VK_F24: u32 = 0x87;

/// キーの仮想キーの番号
pub(crate) fn vk_of(key: HotKeyKey) -> u32 {
    match key {
        HotKeyKey::Char(c) => u32::from(c),
        HotKeyKey::Function(n) => VK_F1 + u32::from(n) - 1,
    }
}

/// 仮想キーの番号から、使えるキー(英字・数字・ファンクションキー)。それ以外は None
pub(crate) fn key_of_vk(vk: u32) -> Option<HotKeyKey> {
    match vk {
        VK_DIGIT_0..=VK_DIGIT_9 | VK_LETTER_A..=VK_LETTER_Z => {
            char::from_u32(vk).map(HotKeyKey::Char)
        }
        VK_F1..=VK_F24 => u8::try_from(vk - VK_F1 + 1).ok().map(HotKeyKey::Function),
        _ => None,
    }
}

/// 押したキー(仮想キーの番号)と修飾キーの状態から、呼び出しのキーの組。読めない組(使えないキー・
/// `Ctrl` も `Alt` も無い)は None
pub(crate) fn hotkey_from_keys(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Option<HotKey> {
    HotKey::new(ctrl, alt, shift, key_of_vk(vk)?)
}

/// `RegisterHotKey` に渡す修飾キー(繰り返しは受けない)
fn modifiers_of(key: HotKey) -> HOT_KEY_MODIFIERS {
    let mut mods = MOD_NOREPEAT;
    for (on, flag) in [
        (key.ctrl, MOD_CONTROL),
        (key.alt, MOD_ALT),
        (key.shift, MOD_SHIFT),
    ] {
        if on {
            mods |= flag;
        }
    }
    mods
}

fn err(what: &str, e: &windows::core::Error) -> PlatformError {
    PlatformError(format!("{what}: {}", e.message()))
}

// ---- ウィンドウ共有状態とプロシージャ ----

/// ウィンドウプロシージャが参照する共有状態(UI スレッド専用)
struct Shared {
    hwnd: Cell<HWND>,
    on_event: Box<dyn Fn(TrayEvent)>,
    /// Explorer 再起動時に届く登録済みメッセージ ID
    taskbar_created: u32,
    /// アイコンハンドル(`owns_icon` が true なら自前で破棄する)
    icon: Cell<HICON>,
    owns_icon: Cell<bool>,
    /// 表示予定のツールチップ(`None` なら非表示)。再作成時の再登録にも使用する
    tooltip: RefCell<Option<String>>,
    /// OS 通知領域へアイコン登録済みか
    added: Cell<bool>,
    /// 登録対象のホットキー(停止中は登録せず保持する)
    hotkey: Cell<Option<HotKey>>,
    /// OS へホットキー登録済みか
    registered: Cell<bool>,
    suspended: Cell<bool>,
    menu_open: Cell<bool>,
    /// 左クリック待機タイマー稼働中か
    click_timer: Cell<bool>,
    /// 直近のダブルクリック時刻(直後に届く左クリック通知を破棄するため)
    double_clicked_at: Cell<Option<Instant>>,
}

impl Shared {
    /// イベントを通知する。停止中・メニュー表示中は破棄する
    fn emit(&self, event: TrayEvent) {
        if !self.suspended.get() && !self.menu_open.get() {
            (self.on_event)(event);
        }
    }

    fn cancel_click(&self) {
        if self.click_timer.replace(false) {
            // SAFETY: 自ウィンドウのタイマー
            unsafe {
                let _ = KillTimer(Some(self.hwnd.get()), CLICK_TIMER_ID);
            }
        }
    }

    /// 左クリック通知: ダブルクリック時間待機後にメニュー表示する。
    /// ダブルクリック直後の通知は破棄する
    fn on_select(&self) {
        // SAFETY: 引数なし
        let wait = unsafe { GetDoubleClickTime() };
        if self
            .double_clicked_at
            .get()
            .is_some_and(|at| at.elapsed() < Duration::from_millis(u64::from(wait)))
        {
            return;
        }
        if self.suspended.get() || self.menu_open.get() {
            return;
        }
        // SAFETY: 自ウィンドウ。同一 ID のタイマーは上書きされる
        unsafe {
            SetTimer(Some(self.hwnd.get()), CLICK_TIMER_ID, wait, None);
        }
        self.click_timer.set(true);
    }

    fn on_double_click(&self) {
        self.cancel_click();
        self.double_clicked_at.set(Some(Instant::now()));
        self.emit(TrayEvent::New);
    }

    /// 通知領域に出すアイコンの指定(`uFlags` の追加・変更の共通部分)
    fn icon_data(&self, tooltip: &str) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon.get(),
            ..Default::default()
        };
        // 長すぎる文字は切る(終端の NUL の分を残す)
        for (dst, src) in data
            .szTip
            .iter_mut()
            .zip(tooltip.encode_utf16().take(TIP_LEN - 1))
        {
            *dst = src;
        }
        data
    }

    /// 通知領域へアイコンを追加(未登録時)またはツールチップを更新(登録済み時)する
    fn put_icon(&self) -> Result<()> {
        let Some(tooltip) = self.tooltip.borrow().clone() else {
            return Ok(());
        };
        let mut data = self.icon_data(&tooltip);
        if self.added.get() {
            // SAFETY: data は有効な構造体
            let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const data) }.as_bool();
            return if ok {
                Ok(())
            } else {
                // Explorer 再起動等で消失していた可能性があるため再追加にフォールバックする
                self.added.set(false);
                self.put_icon()
            };
        }
        // SAFETY: data は有効な構造体
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.as_bool() {
            return Err(PlatformError(tr(Id::ErrTrayIcon).into()));
        }
        self.added.set(true);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: data は有効な構造体
        let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &raw const data) };
        Ok(())
    }

    fn remove_icon(&self) {
        if self.added.replace(false) {
            let data = self.icon_data("");
            // SAFETY: data は有効な構造体
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const data) };
        }
    }

    /// 覚えているキーを、今の状態(止めているか)に合わせて、OS に登録し直す。
    /// 止めている間・キーが無いときは、外すだけ。登録できなかったときは、理由つきのエラー
    fn apply_hotkey(&self) -> Result<()> {
        let hwnd = self.hwnd.get();
        if self.registered.replace(false) {
            // SAFETY: 自ウィンドウに登録したホットキー
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
            }
        }
        let Some(key) = self.hotkey.get().filter(|_| !self.suspended.get()) else {
            return Ok(());
        };
        // SAFETY: 自ウィンドウ。キーは有効な組み合わせのみ(`HotKey::new` で検証済み)
        unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, modifiers_of(key), vk_of(key.key)) }
            .map_err(|e| err(tr(Id::ErrTrayHotkey), &e))?;
        self.registered.set(true);
        Ok(())
    }

    /// 通知領域アイコンからのイベント(`NOTIFYICON_VERSION_4`: 下位 16 ビットがイベント種別)
    fn on_tray_message(&self, lparam: LPARAM) {
        let event = (lparam.0 as u32) & 0xFFFF;
        match event {
            // 右クリック・キーボード(メニューキー・Shift+F10・アイコンでの Enter)は、すぐ出す
            e if e == WM_CONTEXTMENU || e == NIN_KEYSELECT => self.emit(TrayEvent::ShowMenu),
            e if e == NIN_SELECT => self.on_select(),
            e if e == WM_LBUTTONDBLCLK => self.on_double_click(),
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: ウィンドウ作成時に渡した共有状態への参照を `WM_NCDESTROY` まで保持している
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        // ダークモード時のオーナードローメニュー項目は、所有者ウィンドウで計測・描画・アクセスキーを処理する
        if matches!(msg, WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR)
            && let Some(result) = crate::darkmenu::handle_message(hwnd, msg, wparam, lparam)
        {
            return result;
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        if let Some(shared) = ptr.as_ref() {
            if msg == shared.taskbar_created && msg != 0 {
                // Explorer が再起動された: アイコンを再登録する(失敗時は次回機会に再試行)
                shared.added.set(false);
                let _ = shared.put_icon();
                return LRESULT(0);
            }
            match msg {
                WM_TRAY => shared.on_tray_message(lparam),
                WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => shared.emit(TrayEvent::ShowMenu),
                WM_TIMER if wparam.0 == CLICK_TIMER_ID => {
                    shared.cancel_click();
                    shared.emit(TrayEvent::ShowMenu);
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    // ウィンドウ作成時に渡した `Rc` 所有権を回収して drop する
                    drop(Rc::from_raw(ptr));
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn register_class() -> Result<()> {
    if CLASS_REGISTERED.load(Ordering::Acquire) {
        return Ok(());
    }
    let name = to_wide(WINDOW_CLASS);
    // SAFETY: クラス名は NUL 終端で、登録の間だけ有効にする(OS が複製する)
    let atom = unsafe {
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        })
    };
    if atom == 0 {
        return Err(PlatformError(tr(Id::ErrTrayClass).into()));
    }
    CLASS_REGISTERED.store(true, Ordering::Release);
    Ok(())
}

/// EXE のアプリのアイコン(小さい大きさ)。取れなければ OS の既定のアイコン(壊さない)。戻りは (絵, 自分で壊すか)
fn load_app_icon() -> (HICON, bool) {
    if let Ok(exe) = std::env::current_exe() {
        let path = path_wide(&exe);
        let mut small = HICON::default();
        // SAFETY: path は NUL 終端。small は書き込み先(1 つ分)。負の番号は、その番号のリソースの識別を指す
        let got = unsafe {
            ExtractIconExW(
                PCWSTR(path.as_ptr()),
                -APP_ICON_RESOURCE_ID,
                None,
                Some(&raw mut small),
                1,
            )
        };
        if got > 0 && !small.is_invalid() {
            return (small, true);
        }
    }
    // SAFETY: 共有のアイコンで、壊さない
    let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    (fallback, false)
}

/// アイコンのファイル `path` を、通知領域の大きさ(システムの小さいアイコン)で読む。読めなければ None。
/// 戻りは自分で壊す
fn load_icon_file(path: &Path) -> Option<HICON> {
    let wide = path_wide(path);
    // SAFETY: wide は NUL 終端で、呼び出しの間だけ有効。ファイルから読むときは、モジュールは指定しない
    let handle = unsafe {
        LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_LOADFROMFILE,
        )
    };
    handle
        .ok()
        .map(|h| HICON(h.0))
        .filter(|icon| !icon.is_invalid())
}

/// 画面の座標 `at` があるモニターの DPI(取れなければ、システムの DPI)
fn dpi_at(at: POINT) -> u32 {
    // SAFETY: 座標を渡すだけ。dpi は書き込み先
    unsafe {
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (0u32, 0u32);
        match GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut x, &raw mut y) {
            Ok(()) if x > 0 => x,
            _ => GetDpiForSystem(),
        }
    }
}

/// タスクトレイの実装
pub struct WinTrayHost {
    shared: Rc<Shared>,
    hwnd: HWND,
}

impl WinTrayHost {
    /// 通知受信用隠しウィンドウを作成する。`on_event` は UI スレッドのウィンドウプロシージャから呼ばれる
    pub fn new(on_event: Box<dyn Fn(TrayEvent)>) -> Result<Self> {
        register_class()?;
        let (icon, owns_icon) = load_app_icon();
        // SAFETY: 文字列は NUL 終端
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let shared = Rc::new(Shared {
            hwnd: Cell::new(HWND::default()),
            on_event,
            taskbar_created,
            icon: Cell::new(icon),
            owns_icon: Cell::new(owns_icon),
            tooltip: RefCell::new(None),
            added: Cell::new(false),
            hotkey: Cell::new(None),
            registered: Cell::new(false),
            suspended: Cell::new(false),
            menu_open: Cell::new(false),
            click_timer: Cell::new(false),
            double_clicked_at: Cell::new(None),
        });
        let class = to_wide(WINDOW_CLASS);
        // ウィンドウプロシージャへ渡す分の参照。`WM_NCDESTROY` で回収する(作成失敗時はここで解放)
        let raw = Rc::into_raw(shared.clone());
        // SAFETY: クラス名は NUL 終端。raw は `wnd_proc` が読む。非表示のトップレベルウィンドウ
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                Some(raw.cast::<c_void>()),
            )
        };
        let hwnd = match created {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: 上で預けた参照を、使われなかったので返す
                drop(unsafe { Rc::from_raw(raw) });
                if owns_icon {
                    // SAFETY: 自分で取ったアイコン
                    unsafe {
                        let _ = DestroyIcon(icon);
                    }
                }
                return Err(err(tr(Id::ErrTrayWindow), &e));
            }
        };
        shared.hwnd.set(hwnd);
        Ok(Self { shared, hwnd })
    }
}

impl TrayHost for WinTrayHost {
    fn set_icon_file(&self, path: Option<&Path>) {
        let (icon, owns_icon) = path
            .and_then(load_icon_file)
            .map_or_else(load_app_icon, |icon| (icon, true));
        let old = self.shared.icon.replace(icon);
        let owned_old = self.shared.owns_icon.replace(owns_icon);
        // 表示中であれば新しいアイコンで更新する(失敗時は Explorer 再起動時に再登録される)
        if self.shared.added.get() {
            let _ = self.shared.put_icon();
        }
        // 通知領域はアイコンを内部コピーするため、差し替え後に旧アイコンを破棄してよい
        if owned_old {
            // SAFETY: 自前で取得したアイコン
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
    }

    fn show_icon(&self, tooltip: &str) -> Result<()> {
        *self.shared.tooltip.borrow_mut() = Some(tooltip.to_string());
        self.shared.put_icon()
    }

    fn hide_icon(&self) {
        *self.shared.tooltip.borrow_mut() = None;
        self.shared.cancel_click();
        self.shared.remove_icon();
    }

    fn set_hotkey(&self, key: Option<HotKey>) -> Result<()> {
        self.shared.hotkey.set(key);
        let result = self.shared.apply_hotkey();
        // 登録できなかったキーは、覚えない(止めたあとの再登録で、黙って試し続けない)
        if result.is_err() {
            self.shared.hotkey.set(None);
        }
        result
    }

    fn set_suspended(&self, suspended: bool) -> Result<()> {
        self.shared.suspended.set(suspended);
        if suspended {
            self.shared.cancel_click();
        }
        self.shared.apply_hotkey()
    }

    fn popup(&self, items: &[PopupItem]) -> Result<Option<usize>> {
        let mut at = POINT::default();
        // SAFETY: at は書き込み先
        unsafe { GetCursorPos(&raw mut at) }.map_err(|e| err(tr(Id::ErrTrayCursor), &e))?;
        self.shared.cancel_click();
        self.shared.menu_open.set(true);
        let result = track_popup(self.hwnd, dpi_at(at), items, at);
        self.shared.menu_open.set(false);
        result
    }
}

impl Drop for WinTrayHost {
    fn drop(&mut self) {
        self.shared.cancel_click();
        self.shared.remove_icon();
        self.shared.hotkey.set(None);
        let _ = self.shared.apply_hotkey();
        // SAFETY: 自前で作成したウィンドウとアイコン
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if self.shared.owns_icon.get() {
                let _ = DestroyIcon(self.shared.icon.get());
            }
        }
    }
}
