//! 外部 DLL(正規表現ライブラリ `bregonig.dll`・MIGEMO DLL)を読み込んで関数を呼び出す。
//! 読み込んだ DLL はプロセス終了まで解放しない(使用中のマッチャを壊さないため)。

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use reppuu_platform::{
    ExternalLibraries, LibraryError, MigemoDict, MigemoLibrary, MigemoOpenError, PatternId,
    RegexLibrary,
};
use windows::Win32::Foundation::{ERROR_BAD_EXE_FORMAT, FARPROC, FreeLibrary, HMODULE};
use windows::Win32::Globalization::{CP_ACP, CP_UTF8, GetACP, WC_NO_BEST_FIT_CHARS};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{BOOL, PCWSTR, s};

use crate::codepage::wide_to_multi;
use crate::wide::{path_wide, to_wide};

/// エラーメッセージ受信用バッファサイズ(UTF-16 単位。終端 NUL を含む)
const MESSAGE_CAPACITY: usize = 80;
/// バージョン文字列を読み取る文字数上限(NUL 未検出時の安全停止用)
const VERSION_MAX_UNITS: usize = 256;
/// 生成パターン出力ポインタが空のままだったときのエラー文
const NO_PATTERN: &str = "no pattern was created";
/// 知らない印を渡されたときの文
const UNKNOWN_PATTERN: &str = "unknown pattern";

/// 読み込んだ DLL から関数ポインタを解決する。`$module` の `$name`(NUL 終端名)を型 `$ty` の関数へ変換する。無ければ None
macro_rules! proc_of {
    ($module:expr, $name:expr, $ty:ty) => {{
        // SAFETY: 名前は NUL 終端。DLL が出す関数の型は呼び出し側の宣言のとおり(ヘッダーで確かめてある)
        let found: FARPROC = unsafe { GetProcAddress($module, $name) };
        // SAFETY: 関数ポインタ同士の変換(どちらも同じ幅で、`Option::None` はヌルポインタに対応)
        unsafe { std::mem::transmute::<FARPROC, Option<$ty>>(found) }
    }};
}

/// DLL 読み込みヘルパー。必要な関数をすべて取得できなければ DLL を解放して MissingFunctions を返す
fn load_with<T>(path: &Path, pick: impl FnOnce(HMODULE) -> Option<T>) -> Result<T, LibraryError> {
    // 相対パスはカレントフォルダーから検索してしまうため読み込まない(呼び出し側がフルパスを渡す仕様)
    if !path.is_absolute() || !path.is_file() {
        return Err(LibraryError::NotFound);
    }
    let name = path_wide(path);
    // SAFETY: name は NUL 終端で、呼び出しの間だけ有効
    let module =
        unsafe { LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH) }
            .map_err(|e| {
                if e.code() == ERROR_BAD_EXE_FORMAT.to_hresult() {
                    LibraryError::Not64Bit
                } else {
                    LibraryError::Os(e.message().trim().to_string())
                }
            })?;
    if let Some(found) = pick(module) {
        Ok(found)
    } else {
        // SAFETY: 読み込んだ直後で関数を 1 つも外部へ渡していない DLL を解放する
        let _ = unsafe { FreeLibrary(module) };
        Err(LibraryError::MissingFunctions)
    }
}

/// 外部 DLL 読み込み API の Windows 実装
pub(crate) struct WinExternalLibraries;

impl ExternalLibraries for WinExternalLibraries {
    fn load_regex(&self, path: &Path) -> Result<Arc<dyn RegexLibrary>, LibraryError> {
        let library = load_with(path, |module| {
            Some(WinRegexLibrary {
                match_w: proc_of!(module, s!("BoMatchW"), BoMatchW)?,
                free_w: proc_of!(module, s!("BRegfreeW"), BRegfreeW)?,
                version_w: proc_of!(module, s!("BRegexpVersionW"), BRegexpVersionW)?,
                state: Mutex::new(PatternTable::default()),
            })
        })?;
        Ok(Arc::new(library))
    }

    fn load_migemo(&self, path: &Path) -> Result<Arc<dyn MigemoLibrary>, LibraryError> {
        let library = load_with(path, |module| {
            Some(WinMigemoLibrary {
                open: proc_of!(module, s!("migemo_open"), MigemoOpen)?,
                close: proc_of!(module, s!("migemo_close"), MigemoClose)?,
                query: proc_of!(module, s!("migemo_query"), MigemoQuery)?,
                release: proc_of!(module, s!("migemo_release"), MigemoRelease)?,
                set_operator: proc_of!(module, s!("migemo_set_operator"), MigemoSetOperator)?,
                is_enable: proc_of!(module, s!("migemo_is_enable"), MigemoIsEnable)?,
            })
        })?;
        Ok(Arc::new(library))
    }
}

// ---- 正規表現ライブラリ(bregonig.dll) ----

/// `BoMatchW` が返す結果の構造体(`BREGEXP`)。並びは DLL のヘッダーのとおり。使うのは `startp`・`endp`・`nparens` だけ
#[repr(C)]
#[allow(dead_code)]
struct Bregexp {
    outp: *const u16,
    outendp: *const u16,
    splitctr: i32,
    splitp: *const *const u16,
    rsv1: isize,
    parap: *const u16,
    paraendp: *const u16,
    transtblp: *const u16,
    startp: *const *const u16,
    endp: *const *const u16,
    nparens: i32,
}

/// `int BoMatchW(pattern, option, strstart, targetstart, targetend, one_shot, BREGEXP** rxp, msg)`
type BoMatchW = unsafe extern "C" fn(
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    i32,
    *mut *mut Bregexp,
    *mut u16,
) -> i32;
/// `void BRegfreeW(BREGEXP* rx)`
type BRegfreeW = unsafe extern "C" fn(*mut Bregexp);
/// `const wchar_t* BRegexpVersionW(void)`
type BRegexpVersionW = unsafe extern "C" fn() -> *const u16;

/// 作成済みパターンの管理テーブル。ポインタは `Send + Sync` にするため `usize` で保持する
#[derive(Default)]
struct PatternTable {
    next_id: u64,
    patterns: HashMap<u64, usize>,
}

/// 読み込んだ正規表現ライブラリ。DLL 呼び出しはこのテーブルのロックを取得して直列化する
struct WinRegexLibrary {
    match_w: BoMatchW,
    free_w: BRegfreeW,
    version_w: BRegexpVersionW,
    state: Mutex<PatternTable>,
}

/// NUL までの UTF-16 の並びを文字にする(NUL が無ければ全部)
fn text_until_nul(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

impl WinRegexLibrary {
    fn lock(&self) -> MutexGuard<'_, PatternTable> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RegexLibrary for WinRegexLibrary {
    fn version(&self) -> String {
        let _guard = self.lock();
        // SAFETY: 引数の無い関数。返る文字は DLL の中の NUL 終端の定数
        let p = unsafe { (self.version_w)() };
        if p.is_null() {
            return String::new();
        }
        let mut units = Vec::new();
        for i in 0..VERSION_MAX_UNITS {
            // SAFETY: NUL までを 1 字ずつ読む(上限があるので、NUL が無くても止まる)
            let u = unsafe { *p.add(i) };
            if u == 0 {
                break;
            }
            units.push(u);
        }
        String::from_utf16_lossy(&units)
    }

    fn compile(&self, pattern: &str, options: &str) -> Result<(PatternId, usize), String> {
        let mut table = self.lock();
        let pattern = to_wide(pattern);
        let options = to_wide(options);
        // 空文字列(NUL 1 要素のバッファ)を先頭・開始・終端の 3 引数に渡す
        let empty = [0u16];
        let mut message = [0u16; MESSAGE_CAPACITY];
        let mut rx: *mut Bregexp = std::ptr::null_mut();
        // SAFETY: 渡す文字列はいずれも NUL 終端で呼び出し中のみ有効。出力ポインタは null 初期化し、バッファは宣言サイズを確保済み
        let r = unsafe {
            (self.match_w)(
                pattern.as_ptr(),
                options.as_ptr(),
                empty.as_ptr(),
                empty.as_ptr(),
                empty.as_ptr(),
                0,
                &raw mut rx,
                message.as_mut_ptr(),
            )
        };
        if r < 0 {
            if !rx.is_null() {
                // SAFETY: DLL が生成したパターンを 1 回だけ解放する
                unsafe { (self.free_w)(rx) };
            }
            return Err(text_until_nul(&message));
        }
        if rx.is_null() {
            return Err(NO_PATTERN.to_string());
        }
        // SAFETY: 作れたので、rx は DLL が確保した有効な構造体
        let groups = unsafe { (*rx).nparens }.max(0) as usize + 1;
        table.next_id += 1;
        let id = table.next_id;
        table.patterns.insert(id, rx as usize);
        Ok((PatternId(id), groups))
    }

    fn find(
        &self,
        id: PatternId,
        text: &[u16],
        from: usize,
    ) -> Result<Option<Vec<Option<Range<usize>>>>, String> {
        let mut table = self.lock();
        let Some(&stored) = table.patterns.get(&id.0) else {
            return Err(UNKNOWN_PATTERN.to_string());
        };
        if from > text.len() {
            return Ok(None);
        }
        // 文字列の先頭・検索開始・終端はヌルポインタ不可(空文字列の場合は NUL 1 要素のバッファを指す)
        let nul = [0u16];
        let base = if text.is_empty() {
            nul.as_ptr()
        } else {
            text.as_ptr()
        };
        let mut rx = stored as *mut Bregexp;
        let mut message = [0u16; MESSAGE_CAPACITY];
        // SAFETY: base から text.len() 要素が有効。パターンに null を渡して既存パターン(rx)を再利用する。
        // 出力ポインタとバッファは宣言サイズを確保済み
        let r = unsafe {
            (self.match_w)(
                std::ptr::null(),
                std::ptr::null(),
                base,
                base.add(from),
                base.add(text.len()),
                0,
                &raw mut rx,
                message.as_mut_ptr(),
            )
        };
        if !rx.is_null() && rx as usize != stored {
            table.patterns.insert(id.0, rx as usize);
        }
        if r < 0 {
            return Err(text_until_nul(&message));
        }
        if r == 0 || rx.is_null() {
            return Ok(None);
        }
        // SAFETY: 一致したので、rx は DLL が確保した有効な構造体
        let found = unsafe { &*rx };
        if found.startp.is_null() || found.endp.is_null() {
            return Ok(None);
        }
        let offset = |p: *const u16| -> Option<usize> {
            let (p, b) = (p as usize, base as usize);
            let units = p.checked_sub(b)? / std::mem::size_of::<u16>();
            (units <= text.len()).then_some(units)
        };
        let ranges = (0..=found.nparens.max(0) as usize)
            .map(|i| {
                // SAFETY: startp・endp は nparens + 1 個の並び
                let (s, e) = unsafe { (*found.startp.add(i), *found.endp.add(i)) };
                if s.is_null() || e.is_null() {
                    return None;
                }
                let (s, e) = (offset(s)?, offset(e)?);
                (s <= e).then_some(s..e)
            })
            .collect();
        Ok(Some(ranges))
    }

    fn free(&self, id: PatternId) {
        let mut table = self.lock();
        if let Some(p) = table.patterns.remove(&id.0) {
            // SAFETY: テーブルから取り除いたパターンを 1 回だけ解放する
            unsafe { (self.free_w)(p as *mut Bregexp) };
        }
    }
}

// ---- MIGEMO ----

/// `migemo* migemo_open(const char* dict)`
type MigemoOpen = unsafe extern "system" fn(*const c_char) -> *mut c_void;
/// `void migemo_close(migemo*)`
type MigemoClose = unsafe extern "system" fn(*mut c_void);
/// `unsigned char* migemo_query(migemo*, const unsigned char* query)`
type MigemoQuery = unsafe extern "system" fn(*mut c_void, *const u8) -> *mut u8;
/// `void migemo_release(migemo*, unsigned char*)`
type MigemoRelease = unsafe extern "system" fn(*mut c_void, *mut u8);
/// `int migemo_set_operator(migemo*, int index, const unsigned char* op)`
type MigemoSetOperator = unsafe extern "system" fn(*mut c_void, i32, *const u8) -> i32;
/// `int migemo_is_enable(migemo*)`
type MigemoIsEnable = unsafe extern "system" fn(*mut c_void) -> i32;

/// 読み込んだ MIGEMO DLL の関数テーブル
#[derive(Clone, Copy)]
struct WinMigemoLibrary {
    open: MigemoOpen,
    close: MigemoClose,
    query: MigemoQuery,
    release: MigemoRelease,
    set_operator: MigemoSetOperator,
    is_enable: MigemoIsEnable,
}

/// パスを OS の ANSI のコードページのバイト列にする(終わりの NUL つき)。表せない字があれば None。
/// ANSI のコードページが UTF-8 のときは、どの字も表せる
fn ansi_path(path: &Path) -> Option<Vec<u8>> {
    let units = path_wide(path);
    let units = &units[..units.len() - 1];
    // SAFETY: 引数の無い問い合わせ
    let utf8 = unsafe { GetACP() } == CP_UTF8;
    let mut bytes = if utf8 {
        // フラグ(最も近い字への置き換えを許さない)と既定の字の報告は、UTF-8 では使えない
        wide_to_multi(CP_ACP, 0, units, None).ok()?
    } else {
        let mut used = BOOL(0);
        let bytes = wide_to_multi(CP_ACP, WC_NO_BEST_FIT_CHARS, units, Some(&mut used)).ok()?;
        if used.as_bool() {
            return None;
        }
        bytes
    };
    bytes.push(0);
    Some(bytes)
}

impl MigemoLibrary for WinMigemoLibrary {
    fn open(&self, dict: &Path) -> Result<Box<dyn MigemoDict>, MigemoOpenError> {
        let path = ansi_path(dict).ok_or(MigemoOpenError::PathChars)?;
        // SAFETY: path は NUL 終端で、呼び出しの間だけ有効
        let handle = unsafe { (self.open)(path.as_ptr().cast()) };
        if handle.is_null() {
            return Err(MigemoOpenError::CannotLoad);
        }
        let dict = WinMigemoDict { lib: *self, handle };
        // SAFETY: 開いたばかりの辞書を調べる
        if unsafe { (self.is_enable)(handle) } == 0 {
            // dict を捨てると migemo_close で閉じる
            drop(dict);
            return Err(MigemoOpenError::CannotLoad);
        }
        Ok(Box::new(dict))
    }
}

/// オープン済み辞書。UI スレッド専用(生ポインタ保持のため `!Send`)。ドロップ時にクローズする
struct WinMigemoDict {
    lib: WinMigemoLibrary,
    handle: *mut c_void,
}

impl Drop for WinMigemoDict {
    fn drop(&mut self) {
        // SAFETY: 開いた辞書を、1 回だけ閉じる
        unsafe { (self.lib.close)(self.handle) };
    }
}

/// 終端に NUL を付与したバイト列コピー
fn nul_terminated(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().chain(Some(0)).collect()
}

impl MigemoDict for WinMigemoDict {
    fn set_operator(&self, index: i32, op: &[u8]) -> bool {
        let op = nul_terminated(op);
        // SAFETY: handle は開いた辞書。op は NUL 終端で、呼び出しの間だけ有効
        unsafe { (self.lib.set_operator)(self.handle, index, op.as_ptr()) != 0 }
    }

    fn query(&self, word: &[u8]) -> Option<Vec<u8>> {
        let word = nul_terminated(word);
        // SAFETY: handle は開いた辞書。word は NUL 終端で、呼び出しの間だけ有効
        let p = unsafe { (self.lib.query)(self.handle, word.as_ptr()) };
        if p.is_null() {
            return None;
        }
        // SAFETY: 返された文字列は NUL 終端。コピー後に解放する(解放後は読まない)
        let copied = unsafe { std::ffi::CStr::from_ptr(p.cast()) }
            .to_bytes()
            .to_vec();
        // SAFETY: migemo_query が返した文字列を 1 回だけ解放する
        unsafe { (self.lib.release)(self.handle, p) };
        Some(copied)
    }
}
