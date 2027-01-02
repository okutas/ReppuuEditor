//! 設定ファイル・履歴ファイルの配置先。
//! 既定は `%APPDATA%\Reppuu\`。EXE と同じフォルダーに `settings.toml` があればそちらを使う
//! (ポータブルモード。履歴ファイルも同じフォルダー)。配置先は起動時に 1 回だけ決定する。

use std::path::{Path, PathBuf};

/// 設定ファイル名
pub const SETTINGS_FILE: &str = "settings.toml";
/// 履歴ファイル名
pub const HISTORY_FILE: &str = "history.toml";
/// タイプ別設定ファイル名
pub const TYPES_FILE: &str = "types.toml";
/// キー割り当てファイル名
pub const KEYS_FILE: &str = "keys.toml";
/// カスタムメニューファイル名
pub const MENUS_FILE: &str = "menus.toml";
/// メインメニューファイル名
pub const MAIN_MENU_FILE: &str = "mainmenu.toml";
/// ツールバー配置ファイル名
pub const TOOLBAR_FILE: &str = "toolbar.toml";
/// `%APPDATA%` 配下のアプリ用フォルダー名
pub const APP_DIR: &str = "Reppuu";

/// プロファイル一覧ファイル名
pub const PROFILES_FILE: &str = "profiles.toml";

/// 言語ファイルを置くフォルダー名(ベースフォルダー配下)
pub const LANG_DIR: &str = "lang";

/// ヘルプ文書を置くフォルダー名(EXE と同じフォルダー配下)
pub const HELP_DIR: &str = "help";

/// 設定・履歴の配置先フォルダー
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// 設定・履歴の配置先(プロファイル選択時は、ベースフォルダー配下のプロファイル名フォルダー)
    dir: PathBuf,
    /// ベースフォルダー(プロファイル選択前の設定フォルダー。一覧ファイルなどを置く)
    base_dir: PathBuf,
    portable: bool,
    /// 既定の配置先(`%APPDATA%\Reppuu`)か。復元用書き出し先の判定に使用する
    default_place: bool,
    /// 選択中のプロファイル名(None なら「(既定)」で、ベースフォルダー直下に配置)
    profile: Option<String>,
}

/// 復元用データの書き出し先フォルダー名
pub const RECOVERY_DIR: &str = "recovery";

impl Location {
    /// 配置先を決定する。`exe_dir` は EXE のあるフォルダー、`appdata` は設定の親フォルダー
    /// (`%APPDATA%`。パッケージ版ではパッケージフォルダー配下)。いずれも呼び出し側が渡す。
    /// EXE の横に `settings.toml` があればそこ(ポータブル)、無ければ `appdata\Reppuu`。
    /// どちらも決められなければ None(設定・履歴を使わず既定値で動作する)
    pub fn resolve(exe_dir: Option<&Path>, appdata: Option<&Path>) -> Option<Location> {
        if let Some(dir) = exe_dir
            && dir.join(SETTINGS_FILE).is_file()
        {
            return Some(Location {
                dir: dir.to_path_buf(),
                base_dir: dir.to_path_buf(),
                portable: true,
                default_place: false,
                profile: None,
            });
        }
        let appdata = appdata.filter(|p| !p.as_os_str().is_empty())?;
        let dir = appdata.join(APP_DIR);
        Some(Location {
            base_dir: dir.clone(),
            dir,
            portable: false,
            default_place: true,
            profile: None,
        })
    }

    /// 実行中の EXE の場所と、`appdata`(`resolve` と同じ)から配置先を決定する
    pub fn detect(appdata: Option<&Path>) -> Option<Location> {
        let exe = std::env::current_exe().ok();
        Self::resolve(exe.as_deref().and_then(Path::parent), appdata)
    }

    /// 配置先を `dir` に固定する(非ポータブル扱い)
    pub fn at(dir: impl Into<PathBuf>) -> Location {
        let dir = dir.into();
        Location {
            base_dir: dir.clone(),
            dir,
            portable: false,
            default_place: false,
            profile: None,
        }
    }

    /// ベースフォルダーにプロファイル `profile` を適用した配置先を返す。
    /// `None` や空文字は「(既定)」(ベースフォルダー直下)。名前の妥当性は検証しない
    /// (呼び出し側が `check_profile_name` で確認する)。元の配置種別(ポータブル・既定・`at`)は維持する。
    /// すでにプロファイルを適用済みの `Location` に対して呼んでも、ベースフォルダーから解決する
    pub fn with_profile(&self, profile: Option<&str>) -> Location {
        let profile = profile.filter(|p| !p.is_empty()).map(str::to_string);
        let dir = match &profile {
            Some(name) => self.base_dir.join(name),
            None => self.base_dir.clone(),
        };
        Location {
            dir,
            base_dir: self.base_dir.clone(),
            portable: self.portable,
            default_place: self.default_place,
            profile,
        }
    }

    /// 選択中のプロファイル名(「(既定)」のときは None)
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// ベースフォルダー(プロファイル選択前の設定フォルダー)
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    /// プロファイル一覧ファイルのパス(ベースフォルダー配下)
    pub fn profiles_path(&self) -> PathBuf {
        self.base_dir.join(PROFILES_FILE)
    }

    /// 言語ファイルフォルダーのパス(ベースフォルダー配下。全プロファイル共通)
    pub fn language_dir(&self) -> PathBuf {
        self.base_dir.join(LANG_DIR)
    }

    /// プロファイル `name` の設定フォルダー(ベースフォルダー配下)
    pub fn profile_dir(&self, name: &str) -> PathBuf {
        self.base_dir.join(name)
    }

    /// `%LOCALAPPDATA%` 配下にある、プロファイル `name` 用の復元データ親フォルダー(`Reppuu\<名前>`)。
    /// 既定の配置先のみ有効(ポータブルや `at` 指定時は設定フォルダー配下を使うため None)。
    /// `local_appdata` が None または空でも None
    pub fn local_profile_dir(&self, name: &str, local_appdata: Option<&Path>) -> Option<PathBuf> {
        if !self.default_place {
            return None;
        }
        let base = local_appdata.filter(|p| !p.as_os_str().is_empty())?;
        Some(base.join(APP_DIR).join(name))
    }

    /// 復元用データの書き出し先フォルダー。
    /// 既定の配置先では `local_appdata`(`%LOCALAPPDATA%`)配下の `Reppuu\recovery` を返す
    /// (サイズが大きくなるため、ローミング対象の `%APPDATA%` には置かない。プロファイル選択時は `Reppuu\<名前>\recovery`)。
    /// ポータブルや `at` 指定時は設定フォルダー配下の `recovery`。
    /// 既定の配置先で `local_appdata` が None または空なら None
    pub fn recovery_dir(&self, local_appdata: Option<&Path>) -> Option<PathBuf> {
        if self.default_place {
            let base = local_appdata.filter(|p| !p.as_os_str().is_empty())?;
            let dir = match &self.profile {
                Some(name) => base.join(APP_DIR).join(name),
                None => base.join(APP_DIR),
            };
            Some(dir.join(RECOVERY_DIR))
        } else {
            Some(self.dir.join(RECOVERY_DIR))
        }
    }

    /// 設定・履歴の配置先フォルダー(無ければ書き込み時に作成。プロファイル選択時はそのプロファイルフォルダー)
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir.join(SETTINGS_FILE)
    }

    pub fn history_path(&self) -> PathBuf {
        self.dir.join(HISTORY_FILE)
    }

    pub fn types_path(&self) -> PathBuf {
        self.dir.join(TYPES_FILE)
    }

    pub fn keys_path(&self) -> PathBuf {
        self.dir.join(KEYS_FILE)
    }

    pub fn menus_path(&self) -> PathBuf {
        self.dir.join(MENUS_FILE)
    }

    pub fn main_menu_path(&self) -> PathBuf {
        self.dir.join(MAIN_MENU_FILE)
    }

    pub fn toolbar_path(&self) -> PathBuf {
        self.dir.join(TOOLBAR_FILE)
    }
}

#[cfg(test)]
#[path = "../../../test/config/unit/location/tests.rs"]
mod tests;
