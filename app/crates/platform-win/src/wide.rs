//! OS API へ渡す NUL 終端 UTF-16(ワイド文字列)を生成するヘルパー

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

/// 文字列を NUL 終端の UTF-16 配列へ変換する
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// パスを NUL 終端の UTF-16 配列へ変換する(UTF-8 変換不能な文字を含むパスもそのまま保持する)
pub(crate) fn path_wide(p: &Path) -> Vec<u16> {
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
