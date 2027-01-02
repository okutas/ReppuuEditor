//! コードページ変換を行う OS API (`encoding` の `CodePageApi` 実装)。
//! 一覧取得は `EnumSystemCodePagesW`、情報取得は `GetCPInfoExW`、変換は `MultiByteToWideChar`・`WideCharToMultiByte`。

use std::cell::RefCell;
use std::sync::Arc;

use reppuu_encoding::{CodePageApi, CodePageBytes, CodePageInfo, CodePageItem};
use windows::Win32::Foundation::{ERROR_INVALID_FLAGS, ERROR_INVALID_PARAMETER, GetLastError};
use windows::Win32::Globalization::{
    CP_INSTALLED, CPINFOEXW, EnumSystemCodePagesW, GetACP, GetCPInfoExW, GetOEMCP,
    MB_ERR_INVALID_CHARS, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar, WC_NO_BEST_FIT_CHARS,
    WideCharToMultiByte,
};
use windows::core::{BOOL, PCSTR, PCWSTR};

/// 状態を持つコードページ(ISO-2022 系・HZ・ISCII など)の番号の範囲。
const STATEFUL_RANGES: [(u16, u16); 3] = [(50220, 50229), (52936, 52936), (57002, 57011)];
/// 1 文字が 3 バイト以上として扱うコードページ(GB18030・UTF-7・UTF-8)。
const WIDE_CODE_PAGES: [u16; 3] = [54936, 65000, 65001];
/// 変換テーブル経路に入れないコードページへ返す、1 文字あたり最大バイト数の下限。
const WIDE_CHAR_SIZE: u32 = 3;
/// `LeadByte` の対の数(`GetCPInfoExW` は 12 バイトを返す)。
const LEAD_PAIRS: usize = 6;

thread_local! {
    /// `EnumSystemCodePagesW` のコールバックで収集したコードページ番号(列挙は呼び出しスレッド内で完了する)。
    static COLLECTED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// `EnumSystemCodePagesW` のコールバック。引数は 10 進のコードページ番号文字列。
unsafe extern "system" fn collect_code_page(name: PCWSTR) -> BOOL {
    // SAFETY: OS が渡す、NUL で終わる文字列
    let text = unsafe { name.to_string() }.unwrap_or_default();
    if let Ok(n) = text.trim().parse::<u32>() {
        COLLECTED.with(|c| c.borrow_mut().push(n));
    }
    BOOL(1)
}

/// OS に問い合わせたコードページの情報。
fn query_info(number: u16) -> Option<CPINFOEXW> {
    if number == 0 {
        return None;
    }
    let mut ex = CPINFOEXW::default();
    // SAFETY: ex は有効な構造体
    unsafe { GetCPInfoExW(u32::from(number), 0, &raw mut ex) }.ok()?;
    Some(ex)
}

/// 変換テーブル経路に入れないコードページ(状態依存・1 文字が 3 バイト以上)か。
fn is_wide(number: u16) -> bool {
    WIDE_CODE_PAGES.contains(&number)
        || STATEFUL_RANGES
            .iter()
            .any(|&(first, last)| (first..=last).contains(&number))
}

/// `LeadByte`(0,0 で終わる対の並び)から先頭バイトの範囲を取り出す。
fn lead_ranges(lead: &[u8; 12]) -> Vec<(u8, u8)> {
    (0..LEAD_PAIRS)
        .map(|i| (lead[i * 2], lead[i * 2 + 1]))
        .take_while(|&pair| pair != (0, 0))
        .collect()
}

/// 名前(NUL で終わる UTF-16)。
fn name_of(ex: &CPINFOEXW) -> String {
    let len = ex
        .CodePageName
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(ex.CodePageName.len());
    String::from_utf16_lossy(&ex.CodePageName[..len])
}

/// `MultiByteToWideChar` を、必要サイズ取得後に呼び出す。失敗時は OS のエラーコードを返す。
fn multi_to_wide(number: u32, flags: u32, bytes: &[u8]) -> Result<Vec<u16>, u32> {
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(flags);
    // SAFETY: bytes は有効な並び。出力を渡さない呼び出しは大きさだけを返す
    let len = unsafe { MultiByteToWideChar(number, flags, bytes, None) };
    if len <= 0 {
        // SAFETY: 直前の呼び出しのエラーコードを取得するのみ
        return Err(unsafe { GetLastError() }.0);
    }
    let mut out = vec![0u16; len as usize];
    // SAFETY: out は求めた大きさで確保してある
    let written = unsafe { MultiByteToWideChar(number, flags, bytes, Some(&mut out)) };
    if written <= 0 {
        // SAFETY: 直前の呼び出しのエラーコードを取得するのみ
        return Err(unsafe { GetLastError() }.0);
    }
    out.truncate(written as usize);
    Ok(out)
}

/// `WideCharToMultiByte` を、必要サイズ取得後に呼び出す。`used` を渡すと既定文字への置換が発生したかを返す。
/// 失敗時は OS のエラーコードを返す。
pub(crate) fn wide_to_multi(
    number: u32,
    flags: u32,
    units: &[u16],
    mut used: Option<&mut BOOL>,
) -> Result<Vec<u8>, u32> {
    let used_ptr = |u: &mut Option<&mut BOOL>| u.as_deref_mut().map(std::ptr::from_mut);
    // SAFETY: units は有効な並び。出力を渡さない呼び出しは大きさだけを返す
    let len = unsafe {
        WideCharToMultiByte(
            number,
            flags,
            units,
            None,
            PCSTR::null(),
            used_ptr(&mut used),
        )
    };
    if len <= 0 {
        // SAFETY: 直前の呼び出しのエラーコードを取得するのみ
        return Err(unsafe { GetLastError() }.0);
    }
    let mut out = vec![0u8; len as usize];
    // SAFETY: out は求めた大きさで確保してある。used は有効な参照か NULL
    let written = unsafe {
        WideCharToMultiByte(
            number,
            flags,
            units,
            Some(&mut out),
            PCSTR::null(),
            used_ptr(&mut used),
        )
    };
    if written <= 0 {
        // SAFETY: 直前の呼び出しのエラーコードを取得するのみ
        return Err(unsafe { GetLastError() }.0);
    }
    out.truncate(written as usize);
    Ok(out)
}

/// OS を呼ぶ `CodePageApi`。
pub(crate) struct WinCodePageApi;

impl CodePageApi for WinCodePageApi {
    fn list(&self) -> Vec<CodePageItem> {
        COLLECTED.with(|c| c.borrow_mut().clear());
        // SAFETY: コールバックは呼び出し中のみ同一スレッドで実行される
        let _ = unsafe { EnumSystemCodePagesW(Some(collect_code_page), CP_INSTALLED) };
        let mut numbers: Vec<u16> = COLLECTED
            .with(|c| std::mem::take(&mut *c.borrow_mut()))
            .into_iter()
            .filter_map(|n| u16::try_from(n).ok())
            .filter(|&n| n != 0)
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers
            .into_iter()
            .filter_map(|number| {
                query_info(number).map(|ex| CodePageItem {
                    number,
                    name: name_of(&ex),
                })
            })
            .collect()
    }

    fn info(&self, number: u16) -> Option<CodePageInfo> {
        let ex = query_info(number)?;
        let mut max_char_size = ex.MaxCharSize;
        // OS の値が小さくても、変換テーブル経路に入れないコードページ(状態依存・多バイト)は大きめの値を返す
        if is_wide(number) {
            max_char_size = max_char_size.max(WIDE_CHAR_SIZE);
        }
        Some(CodePageInfo {
            name: name_of(&ex),
            max_char_size,
            lead_ranges: lead_ranges(&ex.LeadByte),
        })
    }

    fn bytes_to_utf16(&self, number: u16, bytes: &[u8], strict: bool) -> Option<Vec<u16>> {
        if bytes.is_empty() {
            return Some(Vec::new());
        }
        let number = u32::from(number);
        let flags = if strict { MB_ERR_INVALID_CHARS.0 } else { 0 };
        match multi_to_wide(number, flags, bytes) {
            Ok(units) => Some(units),
            // このフラグ非対応のコードページはフラグなしで再試行する
            Err(e) if flags != 0 && e == ERROR_INVALID_FLAGS.0 => {
                multi_to_wide(number, 0, bytes).ok()
            }
            Err(_) => None,
        }
    }

    fn utf16_to_bytes(&self, number: u16, units: &[u16]) -> Option<CodePageBytes> {
        if units.is_empty() {
            return Some(CodePageBytes {
                bytes: Vec::new(),
                used_default: false,
            });
        }
        let number = u32::from(number);
        let mut used = BOOL(0);
        match wide_to_multi(number, WC_NO_BEST_FIT_CHARS, units, Some(&mut used)) {
            Ok(bytes) => Some(CodePageBytes {
                bytes,
                used_default: used.as_bool(),
            }),
            // フラグ・既定文字指定が非対応のコードページは指定なしで再試行する
            Err(e) if e == ERROR_INVALID_FLAGS.0 || e == ERROR_INVALID_PARAMETER.0 => {
                wide_to_multi(number, 0, units, None)
                    .ok()
                    .map(|bytes| CodePageBytes {
                        bytes,
                        used_default: false,
                    })
            }
            Err(_) => None,
        }
    }

    fn ansi_code_page(&self) -> Option<u16> {
        // SAFETY: 引数の無い問い合わせ
        u16::try_from(unsafe { GetACP() }).ok().filter(|&n| n != 0)
    }

    fn oem_code_page(&self) -> Option<u16> {
        // SAFETY: 引数の無い問い合わせ
        u16::try_from(unsafe { GetOEMCP() })
            .ok()
            .filter(|&n| n != 0)
    }
}

/// OS のコードページ API を `encoding` に登録する(起動時に 1 回。2 回目以降は何もしない)。
pub fn register() {
    reppuu_encoding::register_code_page_api(Arc::new(WinCodePageApi));
}
