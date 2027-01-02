//! SQL*Plus 実行ロジック(UI 非依存関数): 送信文字列の組み立てと、実行前確認の判定。
//! 対象プロセスの検索・書き込み・前面化は `reppuu_platform` の `SqlPlus` トレイトが行い、
//! ウィンドウ側(`assist_ui.rs`)から呼び出す。

use std::path::Path;

use reppuu_config::Id;
use reppuu_platform::SqlPlus;

/// 実行前の確認方針
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunPlan {
    /// 無題(実ファイルなし。通知して実行しない)
    Untitled,
    /// 未保存変更あり(はい・いいえ・キャンセルを確認)
    AskSave,
    /// そのまま実行する
    Run,
}

/// パスの有無(`has_path`)と未保存変更の有無(`modified`)から実行前の扱いを決める
pub(crate) fn run_plan(has_path: bool, modified: bool) -> RunPlan {
    match (has_path, modified) {
        (false, _) => RunPlan::Untitled,
        (true, true) => RunPlan::AskSave,
        (true, false) => RunPlan::Run,
    }
}

/// 対象コンソールへ書き込む文字列: `@"{フルパス}"`(末尾の Enter は実装側で送信する)。
/// 相対パスはカレントディレクトリ基準の絶対パスへ解決する
pub(crate) fn input_text(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    format!("@\"{}\"", full.display())
}

/// SQL*Plus を探して `path` の実行文字列を書き込み、ウィンドウを前面に出す。
/// 通知すべきエラーがあればその ID(未起動・応答なし)。書き込み成功時は前面化失敗を無視する
pub(crate) fn send(sqlplus: &dyn SqlPlus, path: &Path) -> Option<Id> {
    let Some(process) = sqlplus.find() else {
        return Some(Id::SqlPlusNotRunning);
    };
    if sqlplus.write(process, &input_text(path)).is_err() {
        return Some(Id::SqlPlusNoResponse);
    }
    let _ = sqlplus.activate(process);
    None
}

/// SQL*Plus のウィンドウを前面に出す。通知すべきエラーがあればその ID(未起動・前面化失敗)
pub(crate) fn activate(sqlplus: &dyn SqlPlus) -> Option<Id> {
    let Some(process) = sqlplus.find() else {
        return Some(Id::SqlPlusNotRunning);
    };
    sqlplus
        .activate(process)
        .is_err()
        .then_some(Id::SqlPlusNoResponse)
}

#[cfg(test)]
#[path = "../../../test/app/unit/sqlplus/tests.rs"]
mod tests;
