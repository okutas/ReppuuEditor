//! メタ文字列(`%名前%`)の解決先: 実行ファイルフォルダー・設定ファイルフォルダー・
//! シェルの既知フォルダー(`SHGetKnownFolderPath`。レジストリは参照しない)・環境変数。

use reppuu_platform::MetaEnv;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartMenu, FOLDERID_CommonStartup, FOLDERID_Cookies,
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Favorites, FOLDERID_Fonts, FOLDERID_History,
    FOLDERID_InternetCache, FOLDERID_LocalAppData, FOLDERID_Music, FOLDERID_NetHood,
    FOLDERID_Pictures, FOLDERID_PrintHood, FOLDERID_ProgramData, FOLDERID_Programs,
    FOLDERID_PublicDesktop, FOLDERID_PublicDocuments, FOLDERID_PublicMusic,
    FOLDERID_PublicPictures, FOLDERID_PublicVideos, FOLDERID_Recent, FOLDERID_RoamingAppData,
    FOLDERID_SendTo, FOLDERID_StartMenu, FOLDERID_Startup, FOLDERID_Templates, FOLDERID_Videos,
    KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::GUID;

/// `%名前%` で参照できるシェルフォルダー名と既知フォルダー識別子(GUID)の対応
fn known_folder(name: &str) -> Option<GUID> {
    let table: [(&str, GUID); 28] = [
        ("Desktop", FOLDERID_Desktop),
        ("Personal", FOLDERID_Documents),
        ("My Pictures", FOLDERID_Pictures),
        ("My Music", FOLDERID_Music),
        ("Video", FOLDERID_Videos),
        ("Favorites", FOLDERID_Favorites),
        ("Startup", FOLDERID_Startup),
        ("Start Menu", FOLDERID_StartMenu),
        ("Programs", FOLDERID_Programs),
        ("SendTo", FOLDERID_SendTo),
        ("Recent", FOLDERID_Recent),
        ("Templates", FOLDERID_Templates),
        ("Fonts", FOLDERID_Fonts),
        ("AppData", FOLDERID_RoamingAppData),
        ("Local AppData", FOLDERID_LocalAppData),
        ("Cache", FOLDERID_InternetCache),
        ("Cookies", FOLDERID_Cookies),
        ("History", FOLDERID_History),
        ("NetHood", FOLDERID_NetHood),
        ("PrintHood", FOLDERID_PrintHood),
        ("Common Desktop", FOLDERID_PublicDesktop),
        ("Common Documents", FOLDERID_PublicDocuments),
        ("CommonPictures", FOLDERID_PublicPictures),
        ("CommonMusic", FOLDERID_PublicMusic),
        ("CommonVideo", FOLDERID_PublicVideos),
        ("Common Start Menu", FOLDERID_CommonStartMenu),
        ("Common Programs", FOLDERID_CommonPrograms),
        ("Common Startup", FOLDERID_CommonStartup),
    ];
    table
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, id)| id)
        .or_else(|| {
            "Common AppData"
                .eq_ignore_ascii_case(name)
                .then_some(FOLDERID_ProgramData)
        })
}

/// OS の値を引く `MetaEnv`
pub struct WinMetaEnv {
    /// 設定ファイルのあるフォルダー(設定を使わないときは None で、実行ファイルのフォルダーを返す)
    data_dir: Option<String>,
}

impl WinMetaEnv {
    pub fn new(data_dir: Option<String>) -> Self {
        Self { data_dir }
    }
}

impl MetaEnv for WinMetaEnv {
    fn app_dir(&self) -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        exe.parent().map(|p| p.display().to_string())
    }

    fn data_dir(&self) -> Option<String> {
        self.data_dir.clone().or_else(|| self.app_dir())
    }

    fn shell_folder(&self, name: &str) -> Option<String> {
        let id = known_folder(name)?;
        // SAFETY: 識別子は有効。取得した文字列は読み取り後に CoTaskMemFree で解放する
        unsafe {
            let path = SHGetKnownFolderPath(&raw const id, KF_FLAG_DEFAULT, None).ok()?;
            let text = path.to_string().ok();
            CoTaskMemFree(Some(path.0 as *const _));
            text
        }
    }

    fn env_var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/metaenv/tests.rs"]
mod tests;
