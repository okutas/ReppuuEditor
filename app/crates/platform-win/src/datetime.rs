//! 現在の日付・時刻文字列(OS の書式)

use std::time::{SystemTime, UNIX_EPOCH};

use reppuu_lang::{Id, tr};
use reppuu_platform::{DateTimeFormat, DateTimeText, PlatformError, Result};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{
    DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_FORMAT_FLAGS,
};
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::core::PCWSTR;

use crate::wide::to_wide;

pub struct WinDateTime;

/// OS の書式 API を 2 回呼ぶ(1 回目で必要長を取得し、2 回目で文字列を受け取る)。
/// `call` は出力バッファ(None なら必要長のみ)を受け取り、書き込んだ長さ(終端 NUL を含む)を返す。0 は失敗。
/// `fail` は失敗時のエラーメッセージ ID
fn read_text(fail: Id, call: impl Fn(Option<&mut [u16]>) -> i32) -> Result<String> {
    let need = call(None);
    if need <= 0 {
        return Err(PlatformError(tr(fail).into()));
    }
    let mut buf = vec![0u16; need as usize];
    let got = call(Some(&mut buf));
    if got <= 0 {
        return Err(PlatformError(tr(fail).into()));
    }
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Ok(String::from_utf16_lossy(&buf[..end]))
}

/// 1601-01-01 から Unix エポックまでの 100 ナノ秒単位の数
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// 1601-01-01 からの 100 ナノ秒数(ローカル時刻)から、年月日・曜日(日曜 = 0)・時分秒・ミリ秒を算出する
fn civil_from_ticks(ticks: u64) -> SYSTEMTIME {
    let total_ms = ticks / 10_000;
    let days = (total_ms / 86_400_000) as i64;
    let ms_of_day = total_ms % 86_400_000;
    // 1601-01-01 は月曜日(日曜 = 0 なら 1)
    let weekday = (days + 1) % 7;
    // 日数 → 年月日(0000-03-01 を起点にした 400 年周期の計算。1601-01-01 は、その 584,694 日後)
    let z = days + 584_694;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDayOfWeek: weekday as u16,
        wDay: day as u16,
        wHour: (ms_of_day / 3_600_000) as u16,
        wMinute: (ms_of_day / 60_000 % 60) as u16,
        wSecond: (ms_of_day / 1_000 % 60) as u16,
        wMilliseconds: (ms_of_day % 1_000) as u16,
    }
}

/// `at` をローカル時刻に変換した SYSTEMTIME。1970 年より前・変換不可の場合は None
fn local_system_time(at: SystemTime) -> Option<SYSTEMTIME> {
    let since = at.duration_since(UNIX_EPOCH).ok()?;
    let ticks = u64::try_from(since.as_nanos() / 100).ok()? + UNIX_EPOCH_TICKS;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    // SAFETY: どちらも有効な FILETIME
    unsafe { FileTimeToLocalFileTime(&raw const utc, &raw mut local) }.ok()?;
    let local_ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    Some(civil_from_ticks(local_ticks))
}

impl WinDateTime {
    /// 日付文字列。`at` が None なら現在日付
    fn date(format: &DateTimeFormat, at: Option<&SYSTEMTIME>) -> Result<String> {
        let custom = match format {
            DateTimeFormat::Standard => None,
            DateTimeFormat::Custom(s) => Some(to_wide(s)),
        };
        // カスタム書式文字列があるときはフラグを 0 にする(長い日付指定とは併用不可)
        let (flags, pattern) = match &custom {
            Some(w) => (ENUM_DATE_FORMATS_FLAGS(0), PCWSTR(w.as_ptr())),
            None => (DATE_LONGDATE, PCWSTR::null()),
        };
        let date = at.map(std::ptr::from_ref);
        // SAFETY: 日付は None(現在日付)か呼び出し中のみ有効な SYSTEMTIME。書式文字列は `custom` が NUL 終端で保持する。
        // 出力バッファへは指定長の範囲内でのみ書き込まれる
        read_text(Id::ErrDateFormat, |out| unsafe {
            GetDateFormatEx(PCWSTR::null(), flags, date, pattern, out, PCWSTR::null())
        })
    }

    /// 時刻文字列。`at` が None なら現在時刻
    fn time(format: &DateTimeFormat, at: Option<&SYSTEMTIME>) -> Result<String> {
        let custom = match format {
            DateTimeFormat::Standard => None,
            DateTimeFormat::Custom(s) => Some(to_wide(s)),
        };
        let pattern = custom
            .as_ref()
            .map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
        let time = at.map(std::ptr::from_ref);
        // SAFETY: 時刻は None(現在時刻)か呼び出し中のみ有効な SYSTEMTIME。書式文字列は `custom` が NUL 終端で保持する。
        // 出力バッファへは指定長の範囲内でのみ書き込まれる
        read_text(Id::ErrTimeFormat, |out| unsafe {
            GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), time, pattern, out)
        })
    }
}

impl DateTimeText for WinDateTime {
    fn date_text(&self, format: &DateTimeFormat) -> Result<String> {
        Self::date(format, None)
    }

    fn time_text(&self, format: &DateTimeFormat) -> Result<String> {
        Self::time(format, None)
    }

    fn date_text_at(&self, format: &DateTimeFormat, at: SystemTime) -> Result<String> {
        let st = local_system_time(at).ok_or_else(|| PlatformError(tr(Id::ErrDateRange).into()))?;
        Self::date(format, Some(&st))
    }

    fn time_text_at(&self, format: &DateTimeFormat, at: SystemTime) -> Result<String> {
        let st = local_system_time(at).ok_or_else(|| PlatformError(tr(Id::ErrTimeRange).into()))?;
        Self::time(format, Some(&st))
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/datetime/tests.rs"]
mod tests;
