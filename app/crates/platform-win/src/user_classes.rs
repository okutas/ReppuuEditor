//! 現在ユーザーの `HKEY_CURRENT_USER\Software\Classes` 配下のみを読み書き・削除する API。
//! 管理者権限不要。全ユーザー領域(`HKEY_LOCAL_MACHINE`・`HKEY_CLASSES_ROOT`)は扱わない。

use reppuu_lang::{Id, tr, trf};
use reppuu_platform::{PlatformError, Result, UserClasses};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_NONE, REG_OPTION_NON_VOLATILE,
    REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::wide::to_wide;

/// `HKEY_CURRENT_USER` からの相対パス(関連付けを登録するルートキー)
const CLASSES_ROOT: &str = r"Software\Classes";
/// `ShellExecuteW` 成功判定の下限(この値より大きければ成功)
const SHELL_EXECUTE_OK_ABOVE: isize = 32;

pub struct WinUserClasses;

/// Win32 エラーコードをメッセージ文字列へ変換する
fn os_error(code: WIN32_ERROR) -> PlatformError {
    match code.ok() {
        Ok(()) => PlatformError(String::new()),
        Err(e) => PlatformError(e.message().trim().to_string()),
    }
}

/// `Software\Classes` からの相対のキー `key` を、`HKEY_CURRENT_USER` からのパスにする。
/// 空・`\` で始まるキーは、OS を呼ばずに失敗にする(`Software\Classes` そのものには書かないため)
fn full_path(key: &str) -> Result<Vec<u16>> {
    if key.is_empty() || key.starts_with('\\') {
        return Err(PlatformError(tr(Id::ErrUserClassesKey).into()));
    }
    Ok(to_wide(&format!("{CLASSES_ROOT}\\{key}")))
}

/// 開いたキー(捨てると閉じる)
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: 開いたハンドルを 1 回だけ閉じる
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// 読むためにキーを開く。無ければ None
fn open_read(key: &str) -> Result<Option<Key>> {
    let path = full_path(key)?;
    let mut h = HKEY::default();
    // SAFETY: path は NUL 終端で、呼び出しの間だけ有効。ハンドルは Key が閉じる
    let r = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            KEY_READ,
            &raw mut h,
        )
    };
    if r == ERROR_SUCCESS {
        Ok(Some(Key(h)))
    } else if r == ERROR_FILE_NOT_FOUND {
        Ok(None)
    } else {
        Err(os_error(r))
    }
}

/// 書くためにキーを開く(無ければ作る)
fn open_write(key: &str) -> Result<Key> {
    let path = full_path(key)?;
    let mut h = HKEY::default();
    // SAFETY: path は NUL 終端で、呼び出しの間だけ有効。ハンドルは Key が閉じる
    let r = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &raw mut h,
            None,
        )
    };
    if r == ERROR_SUCCESS {
        Ok(Key(h))
    } else {
        Err(os_error(r))
    }
}

fn set_value(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
    let k = open_write(key)?;
    let name = to_wide(name);
    // SAFETY: k は開いたキー。name は NUL 終端で、呼び出しの間だけ有効
    let r = unsafe { RegSetValueExW(k.0, PCWSTR(name.as_ptr()), None, kind, Some(data)) };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(os_error(r))
    }
}

impl UserClasses for WinUserClasses {
    fn read_text(&self, key: &str, name: &str) -> Result<Option<String>> {
        let Some(k) = open_read(key)? else {
            return Ok(None);
        };
        let name = to_wide(name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut size = 0u32;
        // SAFETY: k は開いたキー。name は NUL 終端。size・kind は呼び出しの間だけ有効
        let r = unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&raw mut kind),
                None,
                Some(&raw mut size),
            )
        };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if r != ERROR_SUCCESS {
            return Err(os_error(r));
        }
        if kind != REG_SZ {
            return Ok(None);
        }
        // 取得中に値サイズが拡張されても溢れないよう、バッファサイズを再計算する
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut size_bytes = ((buf.len() - 1) * 2) as u32;
        // SAFETY: buf は size_bytes バイトを書ける大きさ。ほかは上と同じ
        let r = unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&raw mut size_bytes),
            )
        };
        if r != ERROR_SUCCESS {
            return Err(os_error(r));
        }
        let len = (size_bytes as usize / 2).min(buf.len());
        let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
        Ok(Some(String::from_utf16_lossy(&buf[..end])))
    }

    fn has_value(&self, key: &str, name: &str) -> Result<bool> {
        let Some(k) = open_read(key)? else {
            return Ok(false);
        };
        let name = to_wide(name);
        // SAFETY: k は開いたキー。name は NUL 終端で、呼び出しの間だけ有効。値は読まない
        let r = unsafe { RegQueryValueExW(k.0, PCWSTR(name.as_ptr()), None, None, None, None) };
        if r == ERROR_SUCCESS || r == ERROR_MORE_DATA {
            Ok(true)
        } else if r == ERROR_FILE_NOT_FOUND {
            Ok(false)
        } else {
            Err(os_error(r))
        }
    }

    fn write_text(&self, key: &str, name: &str, value: &str) -> Result<()> {
        let data: Vec<u8> = to_wide(value)
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        set_value(key, name, REG_SZ, &data)
    }

    fn write_empty(&self, key: &str, name: &str) -> Result<()> {
        set_value(key, name, REG_NONE, &[])
    }

    fn delete_tree(&self, key: &str) -> Result<()> {
        let path = full_path(key)?;
        // SAFETY: path は NUL 終端で、呼び出しの間だけ有効。`HKEY_CURRENT_USER` の下の、検査済みのキーだけを消す
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr())) };
        if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(os_error(r))
        }
    }

    fn delete_value(&self, key: &str, name: &str) -> Result<()> {
        let path = full_path(key)?;
        let mut h = HKEY::default();
        // SAFETY: path は NUL 終端で、呼び出しの間だけ有効。ハンドルは Key が閉じる
        let r = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                None,
                KEY_SET_VALUE,
                &raw mut h,
            )
        };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if r != ERROR_SUCCESS {
            return Err(os_error(r));
        }
        let k = Key(h);
        let name = to_wide(name);
        // SAFETY: k は開いたキー。name は NUL 終端で、呼び出しの間だけ有効
        let r = unsafe { RegDeleteValueW(k.0, PCWSTR(name.as_ptr())) };
        if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(os_error(r))
        }
    }

    fn notify_changed(&self) {
        // SAFETY: 項目は渡さない(関連付け変更を OS 全体へ通知するのみ)
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
    }

    fn open_default_apps(&self) -> Result<()> {
        // SAFETY: 文字列は NUL 終端のリテラル
        let r = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                w!("ms-settings:defaultapps"),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if r.0 as isize > SHELL_EXECUTE_OK_ABOVE {
            Ok(())
        } else {
            Err(PlatformError(trf(
                Id::ErrShellExecute,
                &[&(r.0 as isize).to_string()],
            )))
        }
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/user_classes/tests.rs"]
mod tests;
