//! 外部プログラム起動時のロジック(UI 非依存): ターミナル起動仕様の組み立てと、
//! 起動失敗時にステータスバーへ出すメッセージ。実際の起動処理は platform の `FileStore` が行う。

use std::path::Path;

use reppuu_config::{Id, Lang, format_template, text};
use reppuu_platform::{LaunchFailure, LaunchSpec};

/// ターミナルの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    /// コマンドプロンプト
    Cmd,
    /// PowerShell(Windows に必ずある `powershell.exe`)
    PowerShell,
}

/// ターミナルを起動しない理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalBlock {
    /// 管理者コマンドプロンプトで、フォルダー名に `%` または `"` が含まれる(コマンドラインでそのまま展開されてしまう)
    CmdAdminFolderChars,
}

/// 起動対象の種別(失敗通知メッセージの選択に使用)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaunchTarget {
    /// ファイルを OS の関連付けで開く
    DefaultApp,
    /// URL を OS に渡して開く
    Url,
    /// ターミナル
    Terminal(TerminalKind),
}

const PROGRAM_CMD: &str = "cmd.exe";
const PROGRAM_POWERSHELL: &str = "powershell.exe";
/// 管理者コマンドプロンプト用引数の前半(カレントディレクトリが引き継がれないため起動後に移動する)
const CMD_ADMIN_ARGS_HEAD: &str = "/K pushd \"";
/// 管理者 PowerShell 用引数の前半・後半(全体を `"` で囲み、連続空白を含むパスを 1 引数として渡す)
const PS_ADMIN_ARGS_HEAD: &str = "-NoExit -Command \"Set-Location -LiteralPath '";
const PS_ADMIN_ARGS_TAIL: &str = "'\"";
/// コマンドプロンプト引数でそのまま扱えない文字
const CMD_ADMIN_BLOCKED_CHARS: [char; 2] = ['%', '"'];

/// `kind` のターミナルを `folder` で起動する指定を作る。非管理者は作業フォルダーのみ指定し引数は空。
/// 管理者起動では作業フォルダーが引き継がれないため、引数でフォルダーへ移動する。
/// 管理者コマンドプロンプトでフォルダー名に `%` または `"` が含まれる場合は起動しない
pub(crate) fn terminal_spec(
    kind: TerminalKind,
    admin: bool,
    folder: &Path,
) -> Result<LaunchSpec, TerminalBlock> {
    let name = folder.to_string_lossy();
    let (program, args) = match (kind, admin) {
        (TerminalKind::Cmd, false) => (PROGRAM_CMD, String::new()),
        (TerminalKind::PowerShell, false) => (PROGRAM_POWERSHELL, String::new()),
        (TerminalKind::Cmd, true) => {
            if name.contains(CMD_ADMIN_BLOCKED_CHARS) {
                return Err(TerminalBlock::CmdAdminFolderChars);
            }
            (PROGRAM_CMD, format!("{CMD_ADMIN_ARGS_HEAD}{name}\""))
        }
        (TerminalKind::PowerShell, true) => {
            // 一重引用符の中の `'` は 2 つ重ねる
            let quoted = name.replace('\'', "''");
            (
                PROGRAM_POWERSHELL,
                format!("{PS_ADMIN_ARGS_HEAD}{quoted}{PS_ADMIN_ARGS_TAIL}"),
            )
        }
    };
    Ok(LaunchSpec {
        program: program.to_string(),
        args,
        dir: folder.to_path_buf(),
        elevated: admin,
    })
}

/// ターミナルの名前(失敗通知メッセージに入れる)
fn terminal_name(lang: Lang, kind: TerminalKind) -> &'static str {
    text(
        lang,
        match kind {
            TerminalKind::Cmd => Id::TerminalNameCmd,
            TerminalKind::PowerShell => Id::TerminalNamePs,
        },
    )
}

/// 起動できなかった理由の文(言語 `lang`)
pub(crate) fn launch_failure_reason(lang: Lang, failure: &LaunchFailure) -> &str {
    match failure {
        LaunchFailure::Failed(reason) => reason,
        LaunchFailure::Cancelled => text(lang, Id::LaunchCancelled),
        LaunchFailure::NoAssociation => text(lang, Id::LaunchNoAssociation),
    }
}

/// 起動失敗時のステータスバー表示用メッセージ(言語 `lang`)
pub(crate) fn launch_failure_text(
    lang: Lang,
    failure: &LaunchFailure,
    target: LaunchTarget,
) -> String {
    match failure {
        LaunchFailure::Cancelled => text(lang, Id::LaunchCancelled).to_string(),
        LaunchFailure::NoAssociation => match target {
            LaunchTarget::Url => text(lang, Id::UrlNoAssociation).to_string(),
            _ => text(lang, Id::LaunchNoAssociation).to_string(),
        },
        LaunchFailure::Failed(reason) => match target {
            LaunchTarget::DefaultApp => {
                format_template(text(lang, Id::OpenDefaultFailed), &[reason])
            }
            LaunchTarget::Url => format_template(text(lang, Id::UrlOpenFailed), &[reason]),
            LaunchTarget::Terminal(kind) => format_template(
                text(lang, Id::TerminalFailed),
                &[terminal_name(lang, kind), reason],
            ),
        },
    }
}

/// ターミナル起動を抑止した際のステータスバー表示用メッセージ(言語 `lang`)
pub(crate) fn terminal_block_text(lang: Lang, block: TerminalBlock) -> String {
    match block {
        TerminalBlock::CmdAdminFolderChars => text(lang, Id::TerminalCmdAdminBlocked).to_string(),
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/launch/tests.rs"]
mod tests;
