//! プロファイルマネージャのうちウィンドウ側が担う処理: ツール(T)の「プロファイルマネージャ...」で一覧ダイアログを出し、
//! 「起動」で選択したプロファイルの新規インスタンスを起動する。判定ロジックは `profile.rs` の UI 非依存関数。
//! ダイアログ表示と外部プロセス起動はイベントハンドラ内では行わず、`Notice` 経由で実行する。

use reppuu_config::{ProfileList, language, load_profiles};
use reppuu_platform::LaunchFailure;

use crate::app::Win;
use crate::edit::Notice;
use crate::profile::{
    InUse, ManagerEnv, ManagerResult, launch_failure_text, local_appdata, new_instance_spec,
    run_manager,
};

impl Win {
    /// ツール(T)の「プロファイルマネージャ...」。一覧ダイアログを出し、「起動」なら選択プロファイルで新規インスタンスを起動する。
    /// 設定配置先が無い場合は何もしない
    pub(crate) fn profile_manager_dialog(&mut self) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        let list: ProfileList = load_profiles(&loc);
        let lang = language();
        let result = {
            let env = ManagerEnv {
                list_dialog: &*self.dlg_list,
                name_dialog: &*self.dlg_name,
                store: &*self.file_store,
                location: &loc,
                local_appdata: local_appdata(),
                in_use: match loc.profile() {
                    Some(name) => InUse::Profile(name),
                    None => InUse::DefaultProfile,
                },
                lang,
            };
            run_manager(&env, self.owner(), list)
        };
        match result {
            Ok(ManagerResult::Launch {
                profile,
                default_error,
            }) => {
                if let Some(reason) = default_error {
                    self.show_status_notice(reason);
                }
                self.launch_profile(profile.as_deref());
            }
            Ok(ManagerResult::Close) => {}
            Err(e) => self.notices.push(Notice::Error(e)),
        }
    }

    /// 現在の EXE をプロファイル `profile`(None は「(既定)」)で新規起動する。
    /// 起動失敗時はステータスバーに通知する
    fn launch_profile(&mut self, profile: Option<&str>) {
        let failure = match std::env::current_exe() {
            Ok(exe) => {
                let spec = new_instance_spec(&exe, profile);
                match self.file_store.launch(&spec) {
                    Ok(()) => return,
                    Err(failure) => failure,
                }
            }
            Err(e) => LaunchFailure::Failed(e.to_string()),
        };
        self.show_status_notice(launch_failure_text(language(), &failure));
    }
}
