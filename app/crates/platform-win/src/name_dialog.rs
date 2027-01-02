//! 名前入力用の小ダイアログ(`NameDialog`)。1 行入力欄・OK・キャンセルの構成は設定ダイアログの 1 行入力
//! ダイアログ(メモリテンプレート・ダーク・DPI・モーダル)と共通のため、それを呼び出す。ここでは
//! オーナーウィンドウ(0 のときは現在のアクティブウィンドウ)と最大入力文字数のみを決定する。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::ffi::c_void;

use reppuu_platform::{NameDialog, NameDialogSpec, NativeWindow, Result, TextInputSpec};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

pub struct WinNameDialog;

/// 入力欄の最大文字数(UTF-16 単位)。長すぎる名前は入力バリデーションで通知する(入力欄では切り詰めない)
const NAME_INPUT_MAX: usize = 260;

impl NameDialog for WinNameDialog {
    fn show_name(
        &self,
        owner: NativeWindow,
        spec: &NameDialogSpec,
        check: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<String>> {
        // オーナー未指定(0)の場合は現在のアクティブウィンドウ(一覧ダイアログ内から呼んだ場合はそのダイアログ)をオーナーにする
        let hwnd = if owner.0 == 0 {
            // SAFETY: 引数なしで、現在スレッドのアクティブウィンドウを取得するだけ
            unsafe { GetActiveWindow() }
        } else {
            HWND(owner.0 as *mut c_void)
        };
        let input = TextInputSpec {
            title: spec.title.clone(),
            prompt: spec.label.clone(),
            initial: spec.initial.clone(),
            max_len: NAME_INPUT_MAX,
            ok_text: spec.ok_text.clone(),
            cancel_text: spec.cancel_text.clone(),
        };
        crate::settings_dialog::ask_text_input(hwnd, &input, check)
    }
}
