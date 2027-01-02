//! ダイアログとアウトラインウィンドウの F1 (`WM_HELP`) を、登録済みの単一ハンドラへ委譲する。
//! ダイアログは `dlgtemplate::show_modal`、アウトラインウィンドウは自身のプロシージャで受信する。
//! OS 標準ダイアログとメッセージボックスの F1 は対象外。

use std::sync::OnceLock;

use reppuu_platform::NativeWindow;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::{HELPINFO, HELPINFO_WINDOW};

/// ヘルプ要求元
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpSource {
    /// モーダルのダイアログ
    Dialog,
    /// アウトラインウィンドウ。`file_tree` はファイルツリータブ表示中か
    Outline { file_tree: bool },
}

/// ヘルプ表示ハンドラ。引数のウィンドウは通知表示時のオーナーウィンドウ
pub type HelpHandler = fn(NativeWindow, HelpSource);

static HANDLER: OnceLock<HelpHandler> = OnceLock::new();

/// ヘルプ表示ハンドラを登録する(起動時に 1 回。2 回目以降は無視)
pub fn set_help_handler(handler: HelpHandler) {
    let _ = HANDLER.set(handler);
}

/// `WM_HELP` の `lparam` がウィンドウ・コントロール上の F1 なら、対象コントロールを返す(メニュー項目上の F1 は None)
///
/// # Safety
/// `lparam` は `WM_HELP` で受け取った値
pub(crate) unsafe fn f1_target(lparam: LPARAM) -> Option<HWND> {
    // SAFETY: `WM_HELP` の `lparam` は、処理の間有効な `HELPINFO` を指す
    let info = unsafe { (lparam.0 as *const HELPINFO).as_ref() }?;
    (info.iContextType == HELPINFO_WINDOW).then_some(HWND(info.hItemHandle.0))
}

/// `hwnd` をオーナーにして登録済みハンドラを呼ぶ。`hwnd` が無効状態(上にメッセージボックスや
/// 別ダイアログを表示中)のときは呼ばない。ダイアログの状態を借用していないときに呼ぶこと
pub(crate) fn request(hwnd: HWND, source: HelpSource) {
    // SAFETY: hwnd は自前のダイアログまたはアウトラインウィンドウ
    if !unsafe { IsWindowEnabled(hwnd) }.as_bool() {
        return;
    }
    if let Some(handler) = HANDLER.get() {
        handler(NativeWindow(hwnd.0 as isize), source);
    }
}
