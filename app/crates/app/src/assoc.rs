//! ファイル関連付け(タイプ別設定一覧の「右クリックメニューに追加」と「既定のアプリの候補に登録」)の仕様。
//! どのキーに何を書き込み・削除するか、状態の判定、コントロールの状態は画面やレジストリを持たない関数として実装する
//! (レジストリ操作は `UserClasses` 経由で行い、操作列 `ClassOp` を組み立ててから適用する)。
//! 書き込み先は現在のユーザーの `Software\Classes` 配下のみで、管理者権限は不要。

use std::path::PathBuf;

use reppuu_config::{Id, trf};
use reppuu_platform::{ListRowCheck, ListRowState, UserClasses};

/// 烈風の文書種別名
pub(crate) const PROG_ID: &str = "ReppuuEditor.Document";
/// 右クリックメニュー項目のキー名
const MENU_ENTRY: &str = "ReppuuEditor";
/// 文書種別の開くコマンドのキー
const TYPE_COMMAND_KEY: &str = r"ReppuuEditor.Document\shell\open\command";
const TYPE_ICON_KEY: &str = r"ReppuuEditor.Document\DefaultIcon";
const TYPE_OPEN_KEY: &str = r"ReppuuEditor.Document\shell\open";

/// `UserClasses` に適用する 1 操作(`name` が空ならそのキーの既定値)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClassOp {
    /// 文字列値を書き込む(キーがなければ作成)
    SetText {
        key: String,
        name: String,
        value: String,
    },
    /// 空の値を書き込む(キーがなければ作成)
    SetEmpty { key: String, name: String },
    /// キーを配下ごと削除する
    DeleteTree { key: String },
    /// 値 1 つだけを削除する(キーと他の値は残す)
    DeleteValue { key: String, name: String },
}

/// タイプの拡張子欄から関連付け対象の拡張子を抽出する。カンマ区切りで前後の空白を除き、
/// 半角英数字と `_`・`-`・`+`・`#` のみで構成されるものを採用する(空・`*`・`?`・`.` を含むもの等はスキップ)。
/// 小文字に統一して重複を除く(初出順を維持)
pub(crate) fn usable_extensions(field: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in field.split(',') {
        let ext = part.trim();
        let usable = !ext.is_empty()
            && ext
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '#'));
        if !usable {
            continue;
        }
        let ext = ext.to_ascii_lowercase();
        if !out.contains(&ext) {
            out.push(ext);
        }
    }
    out
}

/// 開くコマンド `"<exe>" "%1"`
pub(crate) fn open_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

/// アイコンの指定 `"<exe>",0`
pub(crate) fn icon_value(exe: &str) -> String {
    format!("\"{exe}\",0")
}

/// 右クリックメニュー項目のキー
fn menu_key(ext: &str) -> String {
    format!(r"SystemFileAssociations\.{ext}\shell\{MENU_ENTRY}")
}

/// 右クリックメニュー項目のコマンドキー
fn menu_command_key(ext: &str) -> String {
    format!(r"{}\command", menu_key(ext))
}

/// 拡張子の「プログラムから開く」候補のキー
fn progids_key(ext: &str) -> String {
    format!(r".{ext}\OpenWithProgids")
}

/// 烈風の文書種別に関する 3 つの値(アイコン・表示名・開くコマンド)を書き込む操作。`app_name` は書き込み時の言語でのアプリ名
pub(crate) fn document_type_ops(exe: &str, app_name: &str) -> Vec<ClassOp> {
    vec![
        ClassOp::SetText {
            key: TYPE_ICON_KEY.to_string(),
            name: String::new(),
            value: icon_value(exe),
        },
        ClassOp::SetText {
            key: TYPE_OPEN_KEY.to_string(),
            name: "FriendlyAppName".to_string(),
            value: app_name.to_string(),
        },
        ClassOp::SetText {
            key: TYPE_COMMAND_KEY.to_string(),
            name: String::new(),
            value: open_command(exe),
        },
    ]
}

/// 右クリックメニューに項目を追加する操作(拡張子ごとに表示名・アイコン・コマンド)。`menu_name` は書き込み時の言語での表示名
pub(crate) fn menu_add_ops(exts: &[String], exe: &str, menu_name: &str) -> Vec<ClassOp> {
    let mut ops = Vec::new();
    for ext in exts {
        ops.push(ClassOp::SetText {
            key: menu_key(ext),
            name: String::new(),
            value: menu_name.to_string(),
        });
        ops.push(ClassOp::SetText {
            key: menu_key(ext),
            name: "Icon".to_string(),
            value: icon_value(exe),
        });
        ops.push(ClassOp::SetText {
            key: menu_command_key(ext),
            name: String::new(),
            value: open_command(exe),
        });
    }
    ops
}

/// 右クリックメニューの項目を削除する操作(拡張子ごとに烈風の項目キーのみを配下ごと削除し、親キーは残す)
pub(crate) fn menu_remove_ops(exts: &[String]) -> Vec<ClassOp> {
    exts.iter()
        .map(|ext| ClassOp::DeleteTree { key: menu_key(ext) })
        .collect()
}

/// 既定のアプリ候補に登録する操作(烈風の文書種別の 3 値と、拡張子ごとの候補値)
pub(crate) fn candidate_ops(exts: &[String], exe: &str, app_name: &str) -> Vec<ClassOp> {
    let mut ops = document_type_ops(exe, app_name);
    for ext in exts {
        ops.push(ClassOp::SetEmpty {
            key: progids_key(ext),
            name: PROG_ID.to_string(),
        });
    }
    ops
}

/// 既定のアプリ候補から削除する操作(拡張子ごとに候補値 `ReppuuEditor.Document` のみを削除。
/// 烈風の文書種別キーおよび `OpenWithProgids` キー・他の値は残す)
pub(crate) fn candidate_remove_ops(exts: &[String]) -> Vec<ClassOp> {
    exts.iter()
        .map(|ext| ClassOp::DeleteValue {
            key: progids_key(ext),
            name: PROG_ID.to_string(),
        })
        .collect()
}

/// 操作列を `classes` に順次適用する(最初の失敗で中断し、エラー理由を返す)
pub(crate) fn apply_ops(classes: &dyn UserClasses, ops: &[ClassOp]) -> Result<(), String> {
    for op in ops {
        let result = match op {
            ClassOp::SetText { key, name, value } => classes.write_text(key, name, value),
            ClassOp::SetEmpty { key, name } => classes.write_empty(key, name),
            ClassOp::DeleteTree { key } => classes.delete_tree(key),
            ClassOp::DeleteValue { key, name } => classes.delete_value(key, name),
        };
        result.map_err(|e| e.0)?;
    }
    Ok(())
}

/// キーの既定値が `expected` と一致するか(大文字小文字を区別しない。読めない・存在しない場合は false)
fn default_value_is(classes: &dyn UserClasses, key: &str, expected: &str) -> bool {
    matches!(
        classes.read_text(key, ""),
        Ok(Some(v)) if v.to_lowercase() == expected.to_lowercase()
    )
}

/// 右クリックメニューが登録済みか: 対象拡張子すべてでコマンドが現在の EXE と一致する
pub(crate) fn menu_registered(classes: &dyn UserClasses, exts: &[String], exe: &str) -> bool {
    let command = open_command(exe);
    !exts.is_empty()
        && exts
            .iter()
            .all(|ext| default_value_is(classes, &menu_command_key(ext), &command))
}

/// 既定のアプリ候補が登録済みか: 文書種別のコマンドが現在の EXE と一致し、
/// 対象拡張子すべてに候補値が存在する
pub(crate) fn candidate_registered(classes: &dyn UserClasses, exts: &[String], exe: &str) -> bool {
    !exts.is_empty()
        && default_value_is(classes, TYPE_COMMAND_KEY, &open_command(exe))
        && exts
            .iter()
            .all(|ext| matches!(classes.has_value(&progids_key(ext), PROG_ID), Ok(true)))
}

/// レジストリに書き込む現在の EXE パス。パッケージ実行時は None
/// (書き込みがパッケージ内に閉じて OS から見えないため登録しない)
pub(crate) fn registrable_exe(exe: Option<PathBuf>, packaged: bool) -> Option<String> {
    exe.filter(|_| !packaged)
        .map(|p| p.to_string_lossy().into_owned())
}

/// 選択行に対するチェックボックス 2 つ(右クリックメニュー・既定のアプリ候補)とボタンの状態。
/// `extensions` は選択タイプの拡張子欄(行がなければ None)、`exe` は `registrable_exe` の値。
/// 対象拡張子がない・`exe` がない・行がないときはチェックは両方とも無効(オフ)。ボタンは常に有効
pub(crate) fn row_state(
    classes: &dyn UserClasses,
    extensions: Option<&str>,
    exe: Option<&str>,
) -> ListRowState {
    let exts = extensions.map(usable_extensions).unwrap_or_default();
    let checks = match (exe, exts.is_empty()) {
        (Some(exe), false) => vec![
            ListRowCheck {
                enabled: true,
                checked: menu_registered(classes, &exts, exe),
            },
            ListRowCheck {
                enabled: true,
                checked: candidate_registered(classes, &exts, exe),
            },
        ],
        _ => vec![ListRowCheck::default(); 2],
    };
    ListRowState {
        checks,
        button_enabled: true,
    }
}

/// 右クリックメニューのチェックを `on` に変更する(書き込みまたは削除)。完了後(途中失敗時も含む)OS に 1 回通知する。
/// 失敗時は最初のエラーで中断し、通知文を返す
pub(crate) fn set_menu(
    classes: &dyn UserClasses,
    extensions: &str,
    exe: &str,
    menu_name: &str,
    on: bool,
) -> Option<String> {
    let exts = usable_extensions(extensions);
    let (ops, failed) = if on {
        (menu_add_ops(&exts, exe, menu_name), Id::AssocWriteFailed)
    } else {
        (menu_remove_ops(&exts), Id::AssocRemoveFailed)
    };
    let result = apply_ops(classes, &ops);
    classes.notify_changed();
    result.err().map(|reason| trf(failed, &[&reason]))
}

/// 「既定のアプリの候補に登録」のチェックを `on` に変更する(オン: 既存でも上書き、オフ: 候補値のみ削除)。
/// 設定画面は開かない。完了後(途中失敗時も含む)OS に 1 回通知する。失敗時は最初のエラーで中断し、通知文を返す
pub(crate) fn set_candidate(
    classes: &dyn UserClasses,
    extensions: &str,
    exe: &str,
    app_name: &str,
    on: bool,
) -> Option<String> {
    let exts = usable_extensions(extensions);
    let (ops, failed) = if on {
        (candidate_ops(&exts, exe, app_name), Id::AssocWriteFailed)
    } else {
        (candidate_remove_ops(&exts), Id::AssocRemoveFailed)
    };
    let result = apply_ops(classes, &ops);
    classes.notify_changed();
    result.err().map(|reason| trf(failed, &[&reason]))
}

/// 「既定のアプリの設定を開く」ボタン押下時の処理。開けなければ通知文を返す
pub(crate) fn open_settings(classes: &dyn UserClasses) -> Option<String> {
    classes
        .open_default_apps()
        .err()
        .map(|e| trf(Id::AssocOpenSettingsFailed, &[&e.0]))
}

#[cfg(test)]
#[path = "../../../test/app/unit/assoc/tests.rs"]
mod tests;
