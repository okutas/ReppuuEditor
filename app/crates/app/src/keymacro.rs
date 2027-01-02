//! キーマクロの手順・引数定義・ファイル形式と、プロセス共有の格納先(記録中のウィンドウ識別子を含む)。
//! ウィンドウ操作(記録・保存・読み込み)は `macrorec.rs` に置く。本モジュールはウィンドウなしで単体検証できる。

use std::sync::{Mutex, PoisonError};

use reppuu_config::{MacroLine, Value, macro_file_text, parse_macro_file, render_macro_line};
use reppuu_core::{Command, MoveKind as M};

use crate::app::WinKey;
use crate::cmdnames::{row_id, row_of_command, row_of_id};
use crate::keymap::{AppCommand, MacroOp};

/// 文字の入力の手順の識別名(行の書き方は `Edit.Text "abc"`)
pub(crate) const TEXT_STEP_ID: &str = "Edit.Text";

/// 引数の値
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ArgValue {
    Text(String),
    Int(i64),
    Bool(bool),
}

/// 手順 1 つ
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// 引数の無いコマンド
    Command(AppCommand),
    /// 引数付きの手順(コマンド表にあるコマンドと指定された引数値。省略された引数は既定値で補う)
    Args {
        cmd: AppCommand,
        args: Vec<(String, ArgValue)>,
    },
    /// 文字の入力
    Text(String),
}

/// 引数の型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgKind {
    Text,
    Int,
    Bool,
}

/// 引数を省いたときの既定の値
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgDefault {
    Text(&'static str),
    Int(i64),
    Bool(bool),
}

/// 引数 1 つの仕様: 名前・型・既定値
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArgSpec {
    pub name: &'static str,
    pub kind: ArgKind,
    pub default: ArgDefault,
}

const fn text_arg(name: &'static str, default: &'static str) -> ArgSpec {
    ArgSpec {
        name,
        kind: ArgKind::Text,
        default: ArgDefault::Text(default),
    }
}

const fn int_arg(name: &'static str, default: i64) -> ArgSpec {
    ArgSpec {
        name,
        kind: ArgKind::Int,
        default: ArgDefault::Int(default),
    }
}

const fn bool_arg(name: &'static str, default: bool) -> ArgSpec {
    ArgSpec {
        name,
        kind: ArgKind::Bool,
        default: ArgDefault::Bool(default),
    }
}

/// ページ・半ページの移動の行数(`lines`)。0 は、実行する時点の画面の行数(半ページはその半分)
pub(crate) const LINES_ARG: &str = "lines";
/// 指定行へジャンプの単位の値: 論理行・折り返し単位
pub(crate) const UNIT_LOGICAL: &str = "logical";
pub(crate) const UNIT_WRAPPED: &str = "wrapped";

/// 検索の条件(正規表現ライブラリ・MIGEMO の指定は、実行する時点の設定に従う)
const SEARCH_ARGS: [ArgSpec; 6] = [
    text_arg("query", ""),
    bool_arg("case", false),
    bool_arg("word", false),
    bool_arg("regex", false),
    bool_arg("message", false),
    bool_arg("wrap", false),
];

/// コマンドの引数仕様を返す。引数を持たないコマンドは空
pub(crate) fn arg_specs(cmd: AppCommand) -> Vec<ArgSpec> {
    let mut specs = Vec::new();
    match cmd {
        AppCommand::FindNext | AppCommand::FindPrev => specs.extend(SEARCH_ARGS),
        AppCommand::Edit(Command::Move {
            kind: M::PageUp | M::PageDown | M::HalfPageUp | M::HalfPageDown,
            ..
        })
        | AppCommand::Edit(Command::BoxMove(
            M::PageUp | M::PageDown | M::HalfPageUp | M::HalfPageDown,
        )) => specs.push(int_arg(LINES_ARG, 0)),
        AppCommand::MacroStep(op) => match op {
            MacroOp::ReplaceOne => {
                specs.extend(SEARCH_ARGS);
                specs.extend([text_arg("with", ""), bool_arg("clipboard", false)]);
            }
            MacroOp::ReplaceAll => {
                specs.extend(SEARCH_ARGS);
                specs.extend([
                    text_arg("with", ""),
                    bool_arg("clipboard", false),
                    bool_arg("in_selection", false),
                    int_arg("target", 0),
                    bool_arg("iterative", false),
                ]);
            }
            MacroOp::MarkLines => specs.extend(SEARCH_ARGS),
            MacroOp::Grep => specs.extend(grep_args()),
            MacroOp::GrepReplace => {
                specs.extend(grep_args());
                specs.extend([
                    text_arg("with", ""),
                    bool_arg("clipboard", false),
                    bool_arg("backup", true),
                ]);
            }
            MacroOp::JumpToLine => {
                specs.extend([int_arg("line", 1), text_arg("unit", UNIT_LOGICAL)]);
            }
            MacroOp::RunCommand => specs.extend([
                text_arg("command", ""),
                bool_arg("capture", false),
                int_arg("capture_charset", 0),
                bool_arg("to_editor", false),
                bool_arg("stdin", false),
                int_arg("stdin_charset", 0),
                bool_arg("use_dir", false),
                text_arg("dir", ""),
            ]),
        },
        _ => {}
    }
    specs
}

/// Grep のパネルの値すべて(対象ファイルの既定はパネルの初めの値)
fn grep_args() -> [ArgSpec; 18] {
    [
        text_arg("query", ""),
        bool_arg("case", false),
        bool_arg("word", false),
        bool_arg("regex", false),
        text_arg("folders", ""),
        text_arg("files", GREP_FILES_DEFAULT),
        text_arg("exclude_files", ""),
        text_arg("exclude_folders", ""),
        bool_arg("exclude_regex", false),
        bool_arg("subfolders", true),
        bool_arg("default_folder", false),
        int_arg("output", 0),
        int_arg("format", 0),
        bool_arg("first_only", false),
        bool_arg("per_folder", false),
        bool_arg("base_folder", false),
        text_arg("encoding", ""),
        bool_arg("this_file", false),
    ]
}

/// Grep の対象ファイルの欄の既定
const GREP_FILES_DEFAULT: &str = "*.*";

/// 手順の引数 `name` の値を返す。未指定なら既定値、引数仕様にない名前は None
pub(crate) fn arg_of(cmd: AppCommand, args: &[(String, ArgValue)], name: &str) -> Option<ArgValue> {
    if let Some((_, value)) = args.iter().find(|(n, _)| n == name) {
        return Some(value.clone());
    }
    let spec = arg_specs(cmd).into_iter().find(|s| s.name == name)?;
    Some(match spec.default {
        ArgDefault::Text(s) => ArgValue::Text(s.to_string()),
        ArgDefault::Int(n) => ArgValue::Int(n),
        ArgDefault::Bool(b) => ArgValue::Bool(b),
    })
}

/// 文字列の引数(型が合わない・決まりに無い名前は空)
pub(crate) fn arg_text(cmd: AppCommand, args: &[(String, ArgValue)], name: &str) -> String {
    match arg_of(cmd, args, name) {
        Some(ArgValue::Text(s)) => s,
        _ => String::new(),
    }
}

/// 真偽値の引数(型が合わない・決まりに無い名前は偽)
pub(crate) fn arg_bool(cmd: AppCommand, args: &[(String, ArgValue)], name: &str) -> bool {
    matches!(arg_of(cmd, args, name), Some(ArgValue::Bool(true)))
}

/// 整数の引数(型が合わない・決まりに無い名前は 0)
pub(crate) fn arg_int(cmd: AppCommand, args: &[(String, ArgValue)], name: &str) -> i64 {
    match arg_of(cmd, args, name) {
        Some(ArgValue::Int(n)) => n,
        _ => 0,
    }
}

fn to_value(value: &ArgValue) -> Value {
    match value {
        ArgValue::Text(s) => Value::Text(s.clone()),
        ArgValue::Int(n) => Value::Int(*n),
        ArgValue::Bool(b) => Value::Bool(*b),
    }
}

fn from_value(value: &Value, kind: ArgKind) -> Option<ArgValue> {
    match (value, kind) {
        (Value::Text(s), ArgKind::Text) => Some(ArgValue::Text(s.clone())),
        (Value::Int(n), ArgKind::Int) => Some(ArgValue::Int(*n)),
        (Value::Bool(b), ArgKind::Bool) => Some(ArgValue::Bool(*b)),
        _ => None,
    }
}

/// 手順をファイル用の 1 行へ変換する。コマンド表にないコマンドは None
pub(crate) fn step_line(step: &Step) -> Option<String> {
    match step {
        Step::Text(text) => Some(render_macro_line(TEXT_STEP_ID, Some(text), &[])),
        Step::Command(cmd) => Some(render_macro_line(&row_id(row_of_command(*cmd)?), None, &[])),
        Step::Args { cmd, args } => {
            let args: Vec<(String, Value)> = args
                .iter()
                .map(|(name, value)| (name.clone(), to_value(value)))
                .collect();
            Some(render_macro_line(
                &row_id(row_of_command(*cmd)?),
                None,
                &args,
            ))
        }
    }
}

/// ファイルの 1 行から手順を作る。知らない識別名・引数、型の合わない値、引数を持たない行の引数は None
pub(crate) fn step_of_line(line: &MacroLine) -> Option<Step> {
    if line.name == TEXT_STEP_ID {
        return match (&line.text, line.args.is_empty()) {
            (Some(text), true) => Some(Step::Text(text.clone())),
            _ => None,
        };
    }
    if line.text.is_some() {
        return None;
    }
    // 記録不可(記録列が ×)の行は手順として扱わない
    let row = row_of_id(&line.name).filter(|row| row.record)?;
    let cmd = row.command;
    if line.args.is_empty() {
        return Some(if matches!(cmd, AppCommand::MacroStep(_)) {
            Step::Args {
                cmd,
                args: Vec::new(),
            }
        } else {
            Step::Command(cmd)
        });
    }
    let specs = arg_specs(cmd);
    let mut args: Vec<(String, ArgValue)> = Vec::new();
    for (name, value) in &line.args {
        let spec = specs.iter().find(|s| s.name == name)?;
        if args.iter().any(|(n, _)| n == name) {
            return None;
        }
        args.push((name.clone(), from_value(value, spec.kind)?));
    }
    Some(Step::Args { cmd, args })
}

/// 手順の並びをファイル内容の文字列へ変換する(コマンド表にないコマンドの手順は省略する)
pub(crate) fn steps_text(steps: &[Step]) -> String {
    let lines: Vec<String> = steps.iter().filter_map(step_line).collect();
    macro_file_text(&lines)
}

/// ファイル内容から手順の並びを解析する。解釈できない行があればその行番号(1 始まり)を返し、全体を読み込まない
pub(crate) fn parse_steps(text: &str) -> Result<Vec<Step>, usize> {
    parse_macro_file(text)?
        .iter()
        .map(|(number, line)| step_of_line(line).ok_or(*number))
        .collect()
}

/// プロセス内で共有するマクロ格納先
struct Store {
    steps: Vec<Step>,
    /// 記録しているウィンドウ
    recording: Option<WinKey>,
}

static STORE: Mutex<Store> = Mutex::new(Store {
    steps: Vec::new(),
    recording: None,
});

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 記録しているウィンドウ(どれも記録していなければ None)
pub(crate) fn recording_by() -> Option<WinKey> {
    store().recording
}

/// 格納先をクリアしてウィンドウ `key` での記録を開始する
pub(crate) fn begin_recording(key: WinKey) {
    let mut s = store();
    s.steps.clear();
    s.recording = Some(key);
}

/// 記録を終了する。格納した手順は保持する
pub(crate) fn end_recording() {
    store().recording = None;
}

/// 手順を追加する
pub(crate) fn push_step(step: Step) {
    store().steps.push(step);
}

/// 文字入力を追加する。直前の手順も文字入力なら末尾に連結して 1 つの手順にまとめる
pub(crate) fn push_text(text: &str) {
    let mut s = store();
    if let Some(Step::Text(last)) = s.steps.last_mut() {
        last.push_str(text);
    } else {
        s.steps.push(Step::Text(text.to_string()));
    }
}

/// 格納済みの手順のコピーを返す
pub(crate) fn steps() -> Vec<Step> {
    store().steps.clone()
}

/// 格納先の手順を置き換える
pub(crate) fn set_steps(steps: Vec<Step>) {
    store().steps = steps;
}

#[cfg(test)]
#[path = "../../../test/app/unit/keymacro/tests.rs"]
mod tests;
