//! クリップボード(CF_UNICODETEXT)の読み書き

use std::ffi::c_void;
use std::time::Duration;

use reppuu_lang::{Id, tr};
use reppuu_platform::{Clipboard, NativeWindow, PlatformError, Result, cf_html};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::w;

use crate::wide::to_wide;

/// Unicode 文字列のクリップボード形式
const CF_UNICODETEXT: u32 = 13;
/// ファイルの一覧のクリップボード形式
const CF_HDROP: u32 = 15;
/// 他のアプリがクリップボードを開いているときのリトライ回数と待機間隔
const OPEN_RETRIES: u32 = 10;
const OPEN_RETRY_WAIT: Duration = Duration::from_millis(20);

pub struct WinClipboard;

/// オープン済みクリップボードのガード(クローズ漏れ防止)
struct Open;

impl Open {
    fn new(owner: NativeWindow) -> Result<Self> {
        let hwnd = Some(HWND(owner.0 as *mut c_void));
        for i in 0..OPEN_RETRIES {
            // SAFETY: hwnd は自分のウィンドウ(または NULL)。成功したら Drop で必ず閉じる
            if unsafe { OpenClipboard(hwnd) }.is_ok() {
                return Ok(Self);
            }
            if i + 1 < OPEN_RETRIES {
                std::thread::sleep(OPEN_RETRY_WAIT);
            }
        }
        Err(PlatformError(tr(Id::ErrClipboardOpen).into()))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: new で開いたクリップボードを閉じる
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

impl Clipboard for WinClipboard {
    fn get_text(&self, owner: NativeWindow) -> Result<Option<String>> {
        let _open = Open::new(owner)?;
        // SAFETY: クリップボードを開いている間だけ、返されたハンドルを使う。ロックした範囲を超えて読まない
        unsafe {
            let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
                return Ok(None);
            };
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return Err(PlatformError(tr(Id::ErrClipboardLock).into()));
            }
            let units = std::slice::from_raw_parts(ptr, size / 2);
            // 末尾の NUL までを文字列とする
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(hglobal);
            Ok(Some(text))
        }
    }

    fn get_files(&self, owner: NativeWindow) -> Result<Option<Vec<std::path::PathBuf>>> {
        let _open = Open::new(owner)?;
        // SAFETY: クリップボードを開いている間だけ、返されたハンドルを使う。ファイルの数と名前の長さの範囲だけ読む
        unsafe {
            let Ok(handle) = GetClipboardData(CF_HDROP) else {
                return Ok(None);
            };
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                out.push(std::path::PathBuf::from(String::from_utf16_lossy(
                    &buf[..got.min(len)],
                )));
            }
            Ok((!out.is_empty()).then_some(out))
        }
    }

    fn set_text(&self, owner: NativeWindow, text: &str) -> Result<()> {
        self.set_text_boxed(owner, text, false)
    }

    fn has_box_mark(&self, owner: NativeWindow) -> Result<bool> {
        has_format(owner, box_format())
    }

    fn has_line_mark(&self, owner: NativeWindow) -> Result<bool> {
        has_format(owner, line_format())
    }

    fn set_text_boxed(&self, owner: NativeWindow, text: &str, boxed: bool) -> Result<()> {
        write_text(owner, text, boxed.then(box_format), None)
    }

    fn set_text_lined(&self, owner: NativeWindow, text: &str, lined: bool) -> Result<()> {
        write_text(owner, text, lined.then(line_format), None)
    }

    fn set_text_html(&self, owner: NativeWindow, text: &str, html: &str) -> Result<()> {
        write_text(owner, text, None, Some(&cf_html(html)))
    }
}

/// クリップボードに形式 `format` があるか(形式があるかだけを見る。中身は読まない)
fn has_format(owner: NativeWindow, format: u32) -> Result<bool> {
    let _open = Open::new(owner)?;
    // SAFETY: クリップボードを開いている間に、形式があるかだけを見る
    Ok(unsafe { IsClipboardFormatAvailable(format) }.is_ok())
}

/// 領域を作ってバイト列を書き、形式 `format` で置く。置けなければ領域を解放して false
///
/// # Safety
/// クリップボードを開いていて、`EmptyClipboard` を済ませていること
unsafe fn put_bytes(format: u32, bytes: &[u8], zeroed: bool) -> bool {
    let flags = if zeroed {
        GMEM_MOVEABLE | GMEM_ZEROINIT
    } else {
        GMEM_MOVEABLE
    };
    // SAFETY: GlobalAlloc した領域に、確保した大きさの範囲で書き込んでから渡す(成功したら所有権はシステムに移る)
    unsafe {
        let Ok(hglobal) = GlobalAlloc(flags, bytes.len().max(1)) else {
            return false;
        };
        let ptr = GlobalLock(hglobal).cast::<u8>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hglobal);
        if SetClipboardData(format, Some(HANDLE(hglobal.0))).is_err() {
            let _ = GlobalFree(Some(hglobal));
            return false;
        }
    }
    true
}

/// 文字列を置き、続けて追加の形式を置く。`mark` は印の形式(中身は 1 バイトの 0)、`html` は HTML 形式の中身。
/// 追加の形式が置けなくても、文字列は置けているので成功とする
fn write_text(
    owner: NativeWindow,
    text: &str,
    mark: Option<u32>,
    html: Option<&[u8]>,
) -> Result<()> {
    let wide = to_wide(text);
    // SAFETY: u16 スライスを同サイズのバイト列として読み取るのみ(アラインメントは 1 バイトに緩和されるため問題ない)
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let _open = Open::new(owner)?;
    // SAFETY: クリップボードを開いている間で、先に EmptyClipboard を呼ぶ
    unsafe {
        EmptyClipboard().map_err(|e| PlatformError(format!("EmptyClipboard: {e}")))?;
        if !put_bytes(CF_UNICODETEXT, bytes, false) {
            return Err(PlatformError(tr(Id::ErrClipboardSetText).into()));
        }
        // 印: 中身は 1 バイトの 0(Visual Studio と同じ)。HTML: 終わりに NUL を付ける。
        // どちらも置けなくても文字列は置けているので続ける
        if let Some(format) = mark {
            put_bytes(format, &[0], true);
        }
        if let Some(html) = html {
            let mut data = html.to_vec();
            data.push(0);
            put_bytes(html_format(), &data, false);
        }
    }
    Ok(())
}

/// 矩形選択の印のクリップボード形式(`MSDEVColumnSelect`)
fn box_format() -> u32 {
    // SAFETY: 終端が NUL の文字列。登録済みなら同じ番号が返る
    unsafe { RegisterClipboardFormatW(w!("MSDEVColumnSelect")) }
}

/// 行コピーの印となるクリップボード形式(`MSDEVLineSelect`)
fn line_format() -> u32 {
    // SAFETY: 終端が NUL の文字列。登録済みなら同じ番号が返る
    unsafe { RegisterClipboardFormatW(w!("MSDEVLineSelect")) }
}

/// HTML のクリップボード形式(`HTML Format`)
fn html_format() -> u32 {
    // SAFETY: 終端が NUL の文字列。登録済みなら同じ番号が返る
    unsafe { RegisterClipboardFormatW(w!("HTML Format")) }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/clipboard/tests.rs"]
mod tests;
