//! ユーザーごとのデータを置くベースフォルダー。
//! 通常は `%APPDATA%` と `%LOCALAPPDATA%`。パッケージ(MSIX)として動作しているときは、OS がパッケージごとに用意する
//! フォルダーを使用する。パッケージアプリが `%APPDATA%`・`%LOCALAPPDATA%` 直下に新規作成するファイルは OS にリダイレクトされ、
//! 他のプログラムから見えなくなるため、リダイレクトされない場所を選ぶ。

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::Packaging::Appx::{
    GetCurrentPackageFamilyName, PACKAGE_FAMILY_NAME_MAX_LENGTH,
};
use windows::core::PWSTR;

const APPDATA_ENV: &str = "APPDATA";
const LOCAL_APPDATA_ENV: &str = "LOCALAPPDATA";
/// `%LOCALAPPDATA%` 配下でパッケージごとのフォルダーが並ぶフォルダー
const PACKAGES_DIR: &str = "Packages";
/// パッケージフォルダー内で設定を置くフォルダー
const PACKAGE_STATE_DIR: &str = "LocalState";
/// 同じく、大きくなり得るデータを置くフォルダー(OS のバックアップ対象外)
const PACKAGE_CACHE_DIR: &str = "LocalCache";

/// ベースフォルダーの組。取得できないものは None
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataRoots {
    /// 設定・履歴のベース(`%APPDATA%`)
    pub settings: Option<PathBuf>,
    /// 復元用書き出し・バックアップのベース(`%LOCALAPPDATA%`)
    pub local: Option<PathBuf>,
}

/// 実行中の烈風のベースフォルダーを返す
pub fn data_roots() -> DataRoots {
    let env = |name| std::env::var_os(name).map(PathBuf::from);
    roots_of(
        package_family_name().as_deref(),
        env(APPDATA_ENV),
        env(LOCAL_APPDATA_ENV),
    )
}

/// パッケージ(MSIX)として動作しているか
pub fn is_packaged() -> bool {
    package_family_name().is_some()
}

/// ベースフォルダーの決定規則。`family` はパッケージのファミリ名(非パッケージなら None)
fn roots_of(
    family: Option<&str>,
    appdata: Option<PathBuf>,
    local_appdata: Option<PathBuf>,
) -> DataRoots {
    let Some(family) = family else {
        return DataRoots {
            settings: appdata,
            local: local_appdata,
        };
    };
    let package = local_appdata
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join(PACKAGES_DIR).join(family));
    let in_package = |name| package.as_deref().map(|p: &Path| p.join(name));
    DataRoots {
        settings: in_package(PACKAGE_STATE_DIR),
        local: in_package(PACKAGE_CACHE_DIR),
    }
}

/// パッケージのファミリ名。パッケージとして動作していなければ None
fn package_family_name() -> Option<String> {
    // 終端 NUL の分を加える
    let mut name = [0u16; PACKAGE_FAMILY_NAME_MAX_LENGTH as usize + 1];
    let mut len = name.len() as u32;
    // SAFETY: `name` は `len` 文字ぶん書き込み可能な領域で、呼び出し中のみ使用される
    let result = unsafe { GetCurrentPackageFamilyName(&mut len, Some(PWSTR(name.as_mut_ptr()))) };
    if result != ERROR_SUCCESS {
        return None;
    }
    // `len` は終端 NUL を含む
    let text = name.get(..(len as usize).checked_sub(1)?)?;
    String::from_utf16(text).ok()
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/appdata/tests.rs"]
mod tests;
