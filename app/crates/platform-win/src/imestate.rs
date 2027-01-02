//! ウィンドウの IME 状態を変更する(起動時 IME 設定)。適用内容は OS 非依存の `ime_plan` が決定する。
//! IME が無い・コンテキストを取得できない場合は何もしない。

use reppuu_platform::ImePlan;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::Ime::{
    IME_CONVERSION_MODE, IME_SENTENCE_MODE, ImmGetContext, ImmGetConversionStatus,
    ImmGetOpenStatus, ImmReleaseContext, ImmSetConversionStatus, ImmSetOpenStatus,
};

/// `hwnd` の IME が開いているか(読み取りのみ)。IME が無い・コンテキストを取得できない場合は false
pub(crate) fn is_ime_open(hwnd: HWND) -> bool {
    // SAFETY: hwnd は自ウィンドウのハンドル。コンテキストは取得成功時のみ使用し、必ず解放する
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return false;
        }
        let open = ImmGetOpenStatus(himc).as_bool();
        let _ = ImmReleaseContext(hwnd, himc);
        open
    }
}

/// `hwnd` の IME に `plan` を当てる。文の変換モードは今の値のまま
pub(crate) fn apply_ime(hwnd: HWND, plan: ImePlan) {
    if plan == ImePlan::default() {
        return;
    }
    // SAFETY: hwnd は自ウィンドウのハンドル。コンテキストは取得成功時のみ使用し、必ず解放する
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return;
        }
        if let Some(open) = plan.open {
            let _ = ImmSetOpenStatus(himc, open);
        }
        if let Some(conversion) = plan.conversion {
            let mut current = IME_CONVERSION_MODE(0);
            let mut sentence = IME_SENTENCE_MODE(0);
            let _ = ImmGetConversionStatus(himc, Some(&raw mut current), Some(&raw mut sentence));
            let _ = ImmSetConversionStatus(himc, IME_CONVERSION_MODE(conversion), sentence);
        }
        let _ = ImmReleaseContext(hwnd, himc);
    }
}
