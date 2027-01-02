//! IME の再変換。キャレットの周りの文字列を、IME が読む `RECONVERTSTRING` の形にして渡す。
//!
//! - 編集(E) ▸ 変換 の「再変換」: `ImmSetCompositionStringW` で IME に再変換を開始させる
//! - IME 変換キーからの再変換: ウィンドウへ届く `WM_IME_REQUEST`(`IMR_RECONVERTSTRING`) に同じ形式で応答する。
//!   IME が決定した範囲が `IMR_CONFIRMRECONVERTSTRING` で届いたら記録し、app が取り出す
//!
//! 位置と長さは UTF-16 単位(Unicode ウィンドウの文字列基準)。

use std::ffi::c_void;

use reppuu_platform::ReconvertText;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::Ime::{
    ImmGetContext, ImmReleaseContext, ImmSetCompositionStringW, SCS_QUERYRECONVERTSTRING,
    SCS_SETRECONVERTSTRING,
};

/// IME からウィンドウへ届くメッセージ
pub(crate) const WM_IME_REQUEST: u32 = 0x0288;
/// 再変換対象文字列を求める要求
const IMR_RECONVERTSTRING: usize = 4;
/// IME が決定した範囲を確認する要求
const IMR_CONFIRMRECONVERTSTRING: usize = 5;
/// `RECONVERTSTRING` ヘッダーサイズ(32 ビット × 8)
const HEADER: usize = 32;

fn put(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn get(buf: &[u8], at: usize) -> Option<u32> {
    let b = buf.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// `RECONVERTSTRING` と後続の文字列(UTF-16・NUL 終端付き)を並べたバイト列を構築する
pub(crate) fn build(t: &ReconvertText) -> Vec<u8> {
    let units: Vec<u16> = t.text.encode_utf16().collect();
    let mut b = vec![0u8; HEADER + (units.len() + 1) * 2];
    let size = b.len() as u32;
    // 開始位置と長さを文字列範囲内にクランプする
    let from = t.start.min(units.len());
    let (start, len) = ((from * 2) as u32, t.len.min(units.len() - from) as u32);
    put(&mut b, 0, size); // dwSize
    put(&mut b, 4, 0); // dwVersion
    put(&mut b, 8, units.len() as u32); // dwStrLen(文字数)
    put(&mut b, 12, HEADER as u32); // dwStrOffset(構造体の頭から)
    put(&mut b, 16, len); // dwCompStrLen
    put(&mut b, 20, start); // dwCompStrOffset(文字列の頭から。バイト)
    put(&mut b, 24, len); // dwTargetStrLen
    put(&mut b, 28, start); // dwTargetStrOffset
    for (i, u) in units.iter().enumerate() {
        b[HEADER + i * 2..HEADER + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    b
}

/// バイト列の、再変換の範囲 (UTF-16 の位置, 長さ)
pub(crate) fn target_of(buf: &[u8]) -> Option<(usize, usize)> {
    let len = get(buf, 16)? as usize;
    let offset = get(buf, 20)? as usize;
    Some((offset / 2, len))
}

/// ウィンドウに届いた `WM_IME_REQUEST` へ応答する。応答した場合は `Some(戻り値)`。`store` には IME が確認してきた範囲を渡す
///
/// # Safety
/// `lparam` は、`wparam` が `IMR_RECONVERTSTRING`・`IMR_CONFIRMRECONVERTSTRING` のとき、ウィンドウメッセージとして届いた
/// `RECONVERTSTRING` へのポインター(または 0)でなければならない
pub(crate) unsafe fn answer(
    text: Option<&ReconvertText>,
    wparam: WPARAM,
    lparam: LPARAM,
    store: impl FnOnce((usize, usize)),
) -> Option<LRESULT> {
    let text = text?;
    match wparam.0 {
        IMR_RECONVERTSTRING => {
            let built = build(text);
            if lparam.0 == 0 {
                return Some(LRESULT(built.len() as isize));
            }
            let p = lparam.0 as *mut u8;
            // SAFETY: 呼び出し側契約。先頭の dwSize(4 バイト)を読む
            let given = unsafe { std::slice::from_raw_parts(p, 4) };
            let room = get(given, 0).unwrap_or(0) as usize;
            if room < built.len() {
                // IME が渡したバッファに収まらない: コピーせず 0(失敗)を返す
                return Some(LRESULT(0));
            }
            // SAFETY: IME が `dwSize` で示したサイズのバッファ。必要サイズが入ることを確認済み
            unsafe { std::ptr::copy_nonoverlapping(built.as_ptr(), p, built.len()) };
            Some(LRESULT(built.len() as isize))
        }
        IMR_CONFIRMRECONVERTSTRING => {
            if lparam.0 != 0 {
                // SAFETY: 呼び出し側契約。ヘッダー 32 バイトのみを読む
                let head = unsafe { std::slice::from_raw_parts(lparam.0 as *const u8, HEADER) };
                if let Some(range) = target_of(head) {
                    store(range);
                }
            }
            // 範囲はそのまま受け入れる
            Some(LRESULT(1))
        }
        _ => None,
    }
}

/// 編集(E) ▸ 変換 の再変換: IME に `text` で再変換を開始させる。成功時は IME が決定した範囲 (UTF-16 位置, 長さ)
///
/// # Safety
/// `hwnd` は自プロセスのウィンドウ(UI スレッドで作成)
pub(crate) unsafe fn start(hwnd: HWND, text: &ReconvertText) -> Option<(usize, usize)> {
    // SAFETY: 自ウィンドウの入力コンテキストを取得し、使用後に必ず解放する
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return None;
        }
        let mut buf = build(text);
        let ptr = buf.as_mut_ptr().cast::<c_void>();
        let size = buf.len() as u32;
        // まず IME に範囲を照会させ(構造体が書き換えられる)、そのまま再変換を開始する
        let queried = ImmSetCompositionStringW(
            himc,
            SCS_QUERYRECONVERTSTRING,
            Some(ptr.cast_const()),
            size,
            None,
            0,
        )
        .as_bool();
        let started = queried
            && ImmSetCompositionStringW(
                himc,
                SCS_SETRECONVERTSTRING,
                Some(ptr.cast_const()),
                size,
                None,
                0,
            )
            .as_bool();
        let _ = ImmReleaseContext(hwnd, himc);
        if started { target_of(&buf) } else { None }
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/reconvert/tests.rs"]
mod tests;
