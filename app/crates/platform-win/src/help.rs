//! HTML ヘルプ(`hhctrl.ocx` の `HtmlHelpW`)を開く(`HelpViewer`)。
//!
//! `hhctrl.ocx` は起動時ではなく初回使用時にシステムフォルダーのみから 1 回だけ読み込み、プロセス終了まで解放しない。
//! 第 1 引数(呼び出し元ウィンドウ)でビューア数を制御する: null を渡すとプロセス内で単一ビューアとなり、
//! 連続呼び出しで再利用される。ウィンドウハンドルを渡すと、そのウィンドウ所有のビューアとして別ウィンドウで開く。
//! 終了前の `close_all` は、`HH_CLOSE_ALL` で本プロセスが開いた全ヘルプウィンドウを閉じる(未表示なら読み込みもしない)。

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_platform::{HelpViewer, NativeWindow, PlatformError, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCWSTR, s, w};

use crate::wide::{path_wide, to_wide};

/// `HtmlHelpW(HWND hwndCaller, LPCWSTR pszFile, UINT uCommand, DWORD_PTR dwData)`
type HtmlHelpW = unsafe extern "system" fn(HWND, PCWSTR, u32, usize) -> HWND;

/// 目次を開く
const HH_DISPLAY_TOC: u32 = 0x0001;
/// 索引の語で引く(`dwData` は `HhAklink` を指す)
const HH_KEYWORD_LOOKUP: u32 = 0x000D;
/// このプロセスが開いたヘルプウィンドウをすべて閉じる
const HH_CLOSE_ALL: u32 = 0x0012;

/// `HH_KEYWORD_LOOKUP` に渡す構造体(`HH_AKLINK`)
#[repr(C)]
struct HhAklink {
    /// この構造体の大きさ
    cb_struct: i32,
    /// 予約(偽)
    reserved: i32,
    /// 引く語(複数なら `;` で区切る)
    keywords: PCWSTR,
    /// 当たったときの URL を指定しない(空)
    url: PCWSTR,
    /// 未ヒット時の通知メッセージ本文・タイトルを指定しない(空)
    msg_text: PCWSTR,
    msg_title: PCWSTR,
    /// ウィンドウの種類を指定しない(空)
    window: PCWSTR,
    /// 当たらなかったときに、索引を開く(真)
    index_on_fail: i32,
}

/// 見つからなかったときに索引を開く
const INDEX_ON_FAIL: i32 = 1;

pub(crate) struct WinHelpViewer {
    /// 解決済み `HtmlHelpW`。初回呼び出し時に `hhctrl.ocx` を読み込む。失敗時は None
    api: OnceLock<Option<HtmlHelpW>>,
    /// ヘルプを開いたことがあるか(`close_all` で、何も開いていなければ何もしないため)
    opened: AtomicBool,
}

impl WinHelpViewer {
    pub(crate) fn new() -> Self {
        Self {
            api: OnceLock::new(),
            opened: AtomicBool::new(false),
        }
    }

    /// `HtmlHelpW`。最初に呼ばれたときに `hhctrl.ocx` を読む。読めなければ None
    fn api(&self) -> Option<HtmlHelpW> {
        *self.api.get_or_init(load_html_help)
    }

    /// 第 1 引数: 単一ビューアなら null、そうでなければ呼び出し元ウィンドウ
    fn caller(owner: NativeWindow, single: bool) -> HWND {
        if single {
            HWND(std::ptr::null_mut())
        } else {
            HWND(owner.0 as *mut std::ffi::c_void)
        }
    }

    fn call(&self, caller: HWND, file: &Path, command: u32, data: usize) -> Result<()> {
        let api = self
            .api()
            .ok_or_else(|| PlatformError("hhctrl.ocx を読めない".into()))?;
        let file = path_wide(file);
        // SAFETY: `api` は読んだ `hhctrl.ocx` の `HtmlHelpW` で、呼び出しの型のとおり。`file` は NUL 終端で、
        // `data` が指す構造体とともに、呼び出しの間だけ有効
        let shown = unsafe { api(caller, PCWSTR(file.as_ptr()), command, data) };
        self.opened.store(true, Ordering::Relaxed);
        if shown.is_invalid() {
            Err(PlatformError("HtmlHelp: ヘルプを開けない".into()))
        } else {
            Ok(())
        }
    }
}

/// `hhctrl.ocx` をシステムフォルダーのみから読み込み、`HtmlHelpW` を解決する
fn load_html_help() -> Option<HtmlHelpW> {
    // SAFETY: 固定名をシステムフォルダーのみから検索して読み込む。読み込んだモジュールは解放しない
    let module =
        unsafe { LoadLibraryExW(w!("hhctrl.ocx"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
    // SAFETY: 名前は NUL 終端
    let found = unsafe { GetProcAddress(module, s!("HtmlHelpW")) };
    // SAFETY: 関数ポインタ同士の変換(どちらも同じ幅で、`Option::None` はヌルポインタに対応)。
    // `HtmlHelpW` の型は、ヘッダーのとおり
    unsafe { std::mem::transmute::<windows::Win32::Foundation::FARPROC, Option<HtmlHelpW>>(found) }
}

impl HelpViewer for WinHelpViewer {
    fn lookup(&self, owner: NativeWindow, file: &Path, word: &str, single: bool) -> Result<()> {
        let keywords = to_wide(word);
        let empty = PCWSTR::null();
        let link = HhAklink {
            cb_struct: std::mem::size_of::<HhAklink>() as i32,
            reserved: 0,
            keywords: PCWSTR(keywords.as_ptr()),
            url: empty,
            msg_text: empty,
            msg_title: empty,
            window: empty,
            index_on_fail: INDEX_ON_FAIL,
        };
        self.call(
            Self::caller(owner, single),
            file,
            HH_KEYWORD_LOOKUP,
            std::ptr::from_ref(&link) as usize,
        )
    }

    fn contents(&self, owner: NativeWindow, file: &Path, single: bool) -> Result<()> {
        self.call(Self::caller(owner, single), file, HH_DISPLAY_TOC, 0)
    }

    fn close_all(&self) {
        if !self.opened.load(Ordering::Relaxed) {
            return;
        }
        if let Some(api) = self.api() {
            // SAFETY: 呼び出し規約・引数の型のとおり。ウィンドウ・ファイル名を渡さない形式(`HH_CLOSE_ALL`)
            let _ = unsafe { api(HWND(std::ptr::null_mut()), PCWSTR::null(), HH_CLOSE_ALL, 0) };
        }
    }
}
