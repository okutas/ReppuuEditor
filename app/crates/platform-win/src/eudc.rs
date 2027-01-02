//! 外字(EUDC)の登録を調べる。
//! レジストリ `HKEY_CURRENT_USER\EUDC\932` を読むだけで、書き込まない。
//!
//! - `SystemDefaultEUDCFont`: すべてのフォントに共通の外字フォント
//! - そのほかの値: 値の名前がフォント名で、そのフォントに結び付けた外字フォント

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegEnumValueW, RegOpenKeyExW,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::wide::to_wide;

/// 共通の外字フォントを表す値の名前
const SYSTEM_DEFAULT_VALUE: &str = "SystemDefaultEUDCFont";

/// レジストリの1つの登録
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EudcEntry {
    /// 結び付けたフォント名。共通の外字なら None
    pub face: Option<String>,
    /// レジストリに書かれた値(環境変数は展開済み)
    pub registered: String,
    /// ファイルとして見つかったパス。見つからなければ None
    pub file: Option<PathBuf>,
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let src = to_wide(s);
    // SAFETY: src は NUL 終端。出力は十分な長さを確保して使う
    unsafe {
        let n = ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), None);
        if n == 0 {
            return s.to_string();
        }
        let mut out = vec![0u16; n as usize];
        let n = ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), Some(&mut out));
        if n == 0 {
            return s.to_string();
        }
        wide_to_string(&out)
    }
}

/// 値がファイル名だけ(フォルダの指定が無い)なら、Windows のフォントのフォルダなどから探す
fn resolve_file(registered: &str) -> Option<PathBuf> {
    let p = Path::new(registered);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    let win = std::env::var_os("WINDIR").map(PathBuf::from)?;
    [win.join("Fonts"), win.join("System32"), win]
        .into_iter()
        .map(|d| d.join(p))
        .find(|c| c.is_file())
}

/// `HKEY_CURRENT_USER\EUDC\932` の登録を、レジストリの並びのまま返す。キーが無ければ空
pub fn read_eudc_932() -> Vec<EudcEntry> {
    let mut entries = Vec::new();
    // SAFETY: レジストリは読み取り(KEY_READ)だけで開く。ハンドルは最後に必ず閉じる
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"EUDC\932"),
            None,
            KEY_READ,
            &raw mut key,
        ) != ERROR_SUCCESS
        {
            return entries;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 512];
            let mut name_len = name.len() as u32;
            let mut data = vec![0u8; 2048];
            let mut data_len = data.len() as u32;
            let mut kind_raw = 0u32;
            let r = RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &raw mut name_len,
                None,
                Some(&raw mut kind_raw),
                Some(data.as_mut_ptr()),
                Some(&raw mut data_len),
            );
            index += 1;
            let kind = REG_VALUE_TYPE(kind_raw);
            if r != ERROR_SUCCESS {
                // 終端(ERROR_NO_MORE_ITEMS)または読み取れない値。読み取れない値はスキップして続行
                if r == windows::Win32::Foundation::ERROR_NO_MORE_ITEMS {
                    break;
                }
                if index > 4096 {
                    break;
                }
                continue;
            }
            if kind != REG_SZ && kind != REG_EXPAND_SZ {
                continue;
            }
            let units: Vec<u16> = data[..data_len as usize]
                .chunks(2)
                .filter(|b| b.len() == 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            let registered = expand_env(&wide_to_string(&units));
            let name = wide_to_string(&name[..name_len as usize]);
            let face = (name != SYSTEM_DEFAULT_VALUE).then_some(name);
            let file = resolve_file(&registered);
            entries.push(EudcEntry {
                face,
                registered,
                file,
            });
        }
        let _ = RegCloseKey(key);
    }
    entries
}

/// 名前の比較用: 全角の英数・記号を半角にし、全角空白を空白にして、大文字小文字を区別しない
/// (「ＭＳ ゴシック」と「MS ゴシック」を同じ名前とみなす)
fn fold_name(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFF01 + 0x21).unwrap_or(c),
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// フォントの名前(`names`: そのフォントのすべての言語の名前)に使う外字フォントのファイルを、優先順に返す:
/// そのフォントに結び付けた外字、共通の外字の順。ファイルが無い登録は飛ばす
pub fn eudc_files_for(entries: &[EudcEntry], names: &[String]) -> Vec<PathBuf> {
    let folded: Vec<String> = names.iter().map(|n| fold_name(n)).collect();
    let bound = entries.iter().filter(|e| {
        e.face
            .as_deref()
            .is_some_and(|f| folded.contains(&fold_name(f)))
    });
    let common = entries.iter().filter(|e| e.face.is_none());
    bound.chain(common).filter_map(|e| e.file.clone()).collect()
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/eudc/tests.rs"]
mod tests;
