//! プロファイル(名前付きの複数設定セット)。
//!
//! - 起動時ルール(どのプロファイルで起動するか・マネージャを出すか)と、設定配置を 1 か所で決めるエントリポイント
//!   (`resolve_placement`)。ウィンドウもイベントループも作成する前に呼ぶ。
//! - プロファイルマネージャ: 一覧の行・ボタンの有効/無効・確認文言・ボタン処理は UI 非依存の関数。
//!   一覧ダイアログを動かす `run_manager` は、起動時とアプリ内実行の両方から共通利用する。
//! - 新規インスタンス起動用の指定と引数組み立て。

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use reppuu_config::{
    Id, LANGUAGE_AUTO, Lang, Location, NameProblem, ProfileList, check_profile_name,
    format_template, load_language, load_profiles, profile_name_usable, same_profile_name,
    save_profiles, text,
};
use reppuu_platform::{
    FileStore, LaunchFailure, LaunchSpec, ListActionButton, ListCheck, ListDialog, ListDialogSpec,
    ListHandlers, ListUpdate, NameDialog, NameDialogSpec, NativeWindow, Palette,
};

use crate::args::Args;
use crate::launch::launch_failure_reason;
use crate::manual::{self, HelpDialog};

/// 一覧下部のアクションボタン ID(`ACTIONS` の順序がダイアログ表示順および有効/無効配列の順序と対応)
pub(crate) const ACTION_NEW: u32 = 1;
pub(crate) const ACTION_RENAME: u32 = 2;
pub(crate) const ACTION_DELETE: u32 = 3;
pub(crate) const ACTION_SET_DEFAULT: u32 = 4;
pub(crate) const ACTION_UNSET_DEFAULT: u32 = 5;
const ACTIONS: [(u32, Id); 5] = [
    (ACTION_NEW, Id::ProfileNew),
    (ACTION_RENAME, Id::ProfileRename),
    (ACTION_DELETE, Id::ProfileDelete),
    (ACTION_SET_DEFAULT, Id::ProfileSetDefault),
    (ACTION_UNSET_DEFAULT, Id::ProfileUnsetDefault),
];

/// 新規インスタンスに付与するプロファイル指定引数の接頭辞
const PROFILE_ARG: &str = "-PROF=";

// ---- 起動時ルール ----

/// 起動時の動作判定
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StartAction {
    /// 指定プロファイルで起動する(None は「(既定)」)
    Run(Option<String>),
    /// プロファイルマネージャを出す
    Manager,
}

/// 起動時の動作判定と、`-PROF` の値がプロファイル名として無効だった場合の記録
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartDecision {
    pub action: StartAction,
    /// 名前として無効だった `-PROF` の値(未指定扱いとして次の判定へ進んだもの)
    pub ignored: Option<String>,
}

/// 起動時ルールを判定する。`prof` は `-PROF` の値、`manager` は `-PROFMGR`、`list` は一覧ファイルの内容。
/// 優先順: 1. `-PROF`(空文字列は「(既定)」。一覧にない名前でも有効な名前なら使用し、無効なら無視して次へ)
/// 2. `-PROFMGR` ならマネージャ 3. 起動時の既定プロファイルがあればそれ 4. 登録があればマネージャ 5. 既定
pub(crate) fn decide_start(prof: Option<&str>, manager: bool, list: &ProfileList) -> StartDecision {
    let mut ignored = None;
    if let Some(value) = prof {
        if value.is_empty() {
            return StartDecision {
                action: StartAction::Run(None),
                ignored,
            };
        }
        if profile_name_usable(value) {
            return StartDecision {
                action: StartAction::Run(Some(value.to_string())),
                ignored,
            };
        }
        ignored = Some(value.to_string());
    }
    let action = if manager {
        StartAction::Manager
    } else if let Some(default) = &list.default {
        StartAction::Run(Some(default.clone()))
    } else if !list.names.is_empty() {
        StartAction::Manager
    } else {
        StartAction::Run(None)
    };
    StartDecision { action, ignored }
}

/// 起動時に 1 度だけ決定する設定配置とプロファイル
#[derive(Debug)]
pub(crate) struct Placement {
    /// 設定の配置先(プロファイル適用済み)。決定できない場合は None
    pub location: Option<Location>,
    /// 名前として無効だった `-PROF` の値(最初のウィンドウのステータスバーに通知する)
    pub ignored: Option<String>,
}

/// 設定の配置先とプロファイルを決定する(ウィンドウもイベントループも作る前に 1 度だけ呼ぶ。
/// 起動時マネージャはオーナー無しのダイアログとして表示する)。
/// 「閉じる」が選ばれた場合(ウィンドウを出さず終了する場合)は None。
/// プロファイル未登録の起動では従来と同じ配置先になる
pub(crate) fn resolve_placement(args: &Args) -> Option<Placement> {
    let roots = reppuu_platform_win::data_roots();
    let Some(base) = Location::detect(roots.settings.as_deref()) else {
        return Some(Placement {
            location: None,
            ignored: None,
        });
    };
    let list = load_profiles(&base);
    let decision = decide_start(args.profile.as_deref(), args.profile_manager, &list);
    let profile = match decision.action {
        StartAction::Run(profile) => profile,
        StartAction::Manager => match run_startup_manager(&base, list) {
            ManagerExit::Run(profile) => profile,
            ManagerExit::Quit => return None,
        },
    };
    Some(Placement {
        location: Some(base.with_profile(profile.as_deref())),
        ignored: decision.ignored,
    })
}

/// 起動時マネージャ終了後の遷移先
enum ManagerExit {
    /// 選択したプロファイルで起動を続行する(None は「(既定)」)
    Run(Option<String>),
    /// ウィンドウを出さずに終了する
    Quit,
}

/// 起動時マネージャを表示する。言語とテーマは OS 設定に従う(プロファイル確定前は読む設定が未決定なため)。
/// 言語ファイルはその言語の上書きファイルが効く。
/// ダイアログ表示に失敗した場合は「(既定)」で起動を続行する
fn run_startup_manager(base: &Location, list: ProfileList) -> ManagerExit {
    // イベントループより先にダイアログを出すため、先にプロセスを DPI 対応にする
    reppuu_platform_win::become_dpi_aware();
    let os = reppuu_platform_win::create_system_settings();
    // 言語ファイルの問題は本体の再読み込み時に通知する
    load_language(
        Some(&base.language_dir()),
        LANGUAGE_AUTO,
        os.ui_language_is_japanese(),
    )
    .apply();
    let theme = reppuu_platform_win::create_ui_theme();
    if os.prefers_dark().unwrap_or(false) {
        theme.set_dark(Some(&Palette::DARK));
    }
    let list_dialog = reppuu_platform_win::create_list_dialog();
    let name_dialog = reppuu_platform_win::create_name_dialog();
    let store = reppuu_platform_win::create_file_store();
    let env = ManagerEnv {
        list_dialog: &*list_dialog,
        name_dialog: &*name_dialog,
        store: &*store,
        location: base,
        local_appdata: local_appdata(),
        in_use: InUse::Nothing,
        lang: reppuu_config::language(),
    };
    let result = run_manager(&env, NativeWindow(0), list);
    // 本体側が設定値で再適用するため、ここで適用したテーマはリセットする
    theme.set_dark(None);
    match result {
        Ok(ManagerResult::Launch { profile, .. }) => ManagerExit::Run(profile),
        Ok(ManagerResult::Close) => ManagerExit::Quit,
        Err(_) => ManagerExit::Run(None),
    }
}

/// 復元用データのルートディレクトリ(`%LOCALAPPDATA%`。パッケージ版ではパッケージフォルダ配下)
pub(crate) fn local_appdata() -> Option<PathBuf> {
    reppuu_platform_win::data_roots().local
}

// ---- 一覧の行・ボタン ----

/// 現在使用中のプロファイル(アプリ内から開いたマネージャでのみ設定)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InUse<'a> {
    /// 起動時表示(使用中プロファイルなし)
    Nothing,
    /// 「(既定)」を使用中
    DefaultProfile,
    /// 指定名のプロファイルを使用中
    Profile(&'a str),
}

/// 一覧の行
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row<'a> {
    /// 先頭の「(既定)」
    Default,
    /// 登録した名前
    Named(&'a str),
}

/// 行 `row` の種別(0 は「(既定)」、1 以降は登録順のプロファイル名)。範囲外は None
pub(crate) fn row_at(list: &ProfileList, row: usize) -> Option<Row<'_>> {
    match row.checked_sub(1) {
        None => Some(Row::Default),
        Some(i) => list.names.get(i).map(|n| Row::Named(n.as_str())),
    }
}

/// 名前 `name` が使用中のものか
fn is_in_use(in_use: InUse, name: &str) -> bool {
    matches!(in_use, InUse::Profile(used) if same_profile_name(used, name))
}

/// 一覧に表示する行ラベル(言語 `lang`)。先頭は「(既定)」、続いて登録済みの名前。
/// 起動時既定には「 (起動時の既定)」、使用中には「 (使用中)」をこの順で付与する
pub(crate) fn row_labels(list: &ProfileList, in_use: InUse, lang: Lang) -> Vec<String> {
    let mut rows = Vec::with_capacity(list.names.len() + 1);
    let mut default_row = text(lang, Id::ProfileDefaultRow).to_string();
    if in_use == InUse::DefaultProfile {
        default_row.push_str(text(lang, Id::ProfileInUseMark));
    }
    rows.push(default_row);
    for name in &list.names {
        let mut label = name.clone();
        if list.is_startup_default(name) {
            label.push_str(text(lang, Id::ProfileStartupDefaultMark));
        }
        if is_in_use(in_use, name) {
            label.push_str(text(lang, Id::ProfileInUseMark));
        }
        rows.push(label);
    }
    rows
}

/// 初期選択行: アプリ内から開いた場合は使用中の行、起動時は起動時既定の行(無ければ「(既定)」)
pub(crate) fn initial_row(list: &ProfileList, in_use: InUse) -> usize {
    let named = |name: &str| list.position(name).map_or(0, |i| i + 1);
    match in_use {
        InUse::DefaultProfile => 0,
        InUse::Profile(name) => named(name),
        InUse::Nothing => list.default.as_deref().map_or(0, named),
    }
}

/// 選択行 `row` における 5 つのアクションボタン(新規作成・名前の変更・削除・起動時の既定にする・既定を外す)の有効/無効。
/// 「(既定)」と使用中プロファイルは名前変更・削除不可。「既定を外す」は既定設定時のみ有効。
/// 「(既定)」を起動時の既定にする操作は既定解除と同等のため既定設定時のみ有効。登録済み名は既に既定なら無効。
/// 範囲外では新規作成のみ有効
pub(crate) fn manager_buttons(list: &ProfileList, row: usize, in_use: InUse) -> [bool; 5] {
    let has_default = list.default.is_some();
    match row_at(list, row) {
        None => [true, false, false, false, false],
        Some(Row::Default) => [true, false, false, has_default, has_default],
        Some(Row::Named(name)) => {
            let editable = !is_in_use(in_use, name);
            [
                true,
                editable,
                editable,
                !list.is_startup_default(name),
                has_default,
            ]
        }
    }
}

/// ダイアログ下部の非モーダルボタン(押しても閉じない)定義
pub(crate) fn action_buttons(lang: Lang) -> Vec<ListActionButton> {
    ACTIONS
        .iter()
        .map(|(action, id)| ListActionButton {
            text: text(lang, *id).to_string(),
            action: *action,
        })
        .collect()
}

/// ボタン実行前の確認文言(確認が必要なボタンのみ。現在は削除)
pub(crate) fn confirm_text(
    list: &ProfileList,
    action: u32,
    row: usize,
    lang: Lang,
) -> Option<String> {
    match (action, row_at(list, row)) {
        (ACTION_DELETE, Some(Row::Named(name))) => Some(format_template(
            text(lang, Id::ProfileDeleteConfirm),
            &[name],
        )),
        _ => None,
    }
}

/// 名前が無効である理由の文言
fn problem_text(lang: Lang, problem: NameProblem) -> &'static str {
    text(
        lang,
        match problem {
            NameProblem::Empty => Id::ProfileNameEmpty,
            NameProblem::TooLong => Id::ProfileNameTooLong,
            NameProblem::Invalid => Id::ProfileNameInvalid,
            NameProblem::Duplicate => Id::ProfileNameDuplicate,
        },
    )
}

/// 名前入力ダイアログのバリデーション: 無効ならエラー文言を返す。`existing` は既存名一覧、
/// `renaming` は名前変更時の元の名前
pub(crate) fn name_check_message(
    lang: Lang,
    name: &str,
    existing: &[String],
    renaming: Option<&str>,
) -> Option<String> {
    check_profile_name(name, existing, renaming)
        .err()
        .map(|p| problem_text(lang, p).to_string())
}

// ---- 名前変更に伴うフォルダリネーム ----

/// 名前変更時にリネームするフォルダの (元, 先) ペア一覧: ベース配下の設定フォルダと、
/// 既定配置時は `%LOCALAPPDATA%\Reppuu` 配下にある復元用データの親フォルダ
pub(crate) fn rename_pairs(
    base: &Location,
    from: &str,
    to: &str,
    local_appdata: Option<&Path>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut pairs = vec![(base.profile_dir(from), base.profile_dir(to))];
    if let (Some(a), Some(b)) = (
        base.local_profile_dir(from, local_appdata),
        base.local_profile_dir(to, local_appdata),
    ) {
        pairs.push((a, b));
    }
    pairs
}

/// `pairs` のうち存在する元フォルダをリネームする。失敗時はそれまでに変更した分をロールバックして理由を返す。
/// 成功時は後続の一覧保存失敗時にロールバックできるよう変更済みペアを返す
pub(crate) fn rename_folders(
    store: &dyn FileStore,
    pairs: &[(PathBuf, PathBuf)],
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (from, to) in pairs {
        if !store.dir_exists(from) {
            continue;
        }
        if let Err(e) = store.rename_dir(from, to) {
            undo_renames(store, &done);
            return Err(e.to_string());
        }
        done.push((from.clone(), to.clone()));
    }
    Ok(done)
}

/// `rename_folders` で変更したフォルダ名を逆順に元へ戻す(失敗したものはそのままにする)
pub(crate) fn undo_renames(store: &dyn FileStore, done: &[(PathBuf, PathBuf)]) {
    for (from, to) in done.iter().rev() {
        let _ = store.rename_dir(to, from);
    }
}

// ---- ボタンの処理 ----

/// マネージャが利用する依存コンテキスト
pub(crate) struct ManagerEnv<'a> {
    pub list_dialog: &'a dyn ListDialog,
    pub name_dialog: &'a dyn NameDialog,
    pub store: &'a dyn FileStore,
    /// ベースディレクトリの配置先(一覧ファイルおよびプロファイルフォルダの格納場所)
    pub location: &'a Location,
    /// 復元用データのルートディレクトリ(リネーム時に復元用フォルダもリネームするため)
    pub local_appdata: Option<PathBuf>,
    pub in_use: InUse<'a>,
    pub lang: Lang,
}

/// ボタン押下後(または初期表示時)に一覧ダイアログへ反映する更新情報
pub(crate) fn manager_update(
    env: &ManagerEnv,
    list: &ProfileList,
    selected: usize,
    message: Option<String>,
) -> ListUpdate {
    let selected = selected.min(list.names.len());
    ListUpdate {
        items: row_labels(list, env.in_use, env.lang),
        selected,
        enabled: manager_buttons(list, selected, env.in_use).to_vec(),
        message,
    }
}

/// 一覧ファイルへ `next` を保存する。成功時は `list` を更新し、失敗時はエラー文言を返す
fn commit(env: &ManagerEnv, list: &mut ProfileList, next: ProfileList) -> Result<(), String> {
    match save_profiles(env.store, env.location, &next) {
        Ok(()) => {
            *list = next;
            Ok(())
        }
        Err(e) => Err(format_template(
            text(env.lang, Id::ProfileListWriteFailed),
            &[&e.to_string()],
        )),
    }
}

/// 名前入力ダイアログでプロファイル名を取得する。`renaming` は名前変更時の元の名前。
/// キャンセル時は Ok(None)
fn ask_name(
    env: &ManagerEnv,
    list: &ProfileList,
    renaming: Option<&str>,
) -> Result<Option<String>, String> {
    let (title, initial) = match renaming {
        Some(old) => (Id::ProfileRenameTitle, old),
        None => (Id::ProfileNewTitle, ""),
    };
    let spec = NameDialogSpec {
        title: text(env.lang, title).to_string(),
        label: text(env.lang, Id::ProfileNameLabel).to_string(),
        initial: initial.to_string(),
        ok_text: text(env.lang, Id::DialogOk).to_string(),
        cancel_text: text(env.lang, Id::DialogCancel).to_string(),
    };
    let check = |name: &str| name_check_message(env.lang, name, &list.names, renaming);
    // オーナーは 0(現在の前面ウィンドウ = 一覧ダイアログ)
    env.name_dialog
        .show_name(NativeWindow(0), &spec, &check)
        .map_err(|e| e.to_string())
}

/// アクションボタン `action` を選択行 `row` に適用する。一覧の更新は保存成功時のみ `list` に反映する。
/// 更新後の一覧状態・選択行・エラー文言を返す
pub(crate) fn press(
    env: &ManagerEnv,
    list: &mut ProfileList,
    action: u32,
    row: usize,
) -> ListUpdate {
    let allowed = manager_buttons(list, row, env.in_use);
    let index = ACTIONS.iter().position(|(a, _)| *a == action);
    let mut select = row;
    let mut outcome: Result<(), String> = Ok(());
    if index.is_some_and(|i| allowed[i]) {
        outcome = apply_action(env, list, action, row, &mut select);
    }
    manager_update(env, list, select, outcome.err())
}

/// `press` の本体。変更後の選択行を `select` へ格納する。通知文があれば Err
fn apply_action(
    env: &ManagerEnv,
    list: &mut ProfileList,
    action: u32,
    row: usize,
    select: &mut usize,
) -> Result<(), String> {
    let current = row_at(list, row);
    match (action, current) {
        (ACTION_NEW, _) => {
            let Some(name) = ask_name(env, list, None)? else {
                return Ok(());
            };
            let mut next = list.clone();
            next.add(&name);
            commit(env, list, next)?;
            *select = list.names.len();
            Ok(())
        }
        (ACTION_RENAME, Some(Row::Named(old))) => {
            let old = old.to_string();
            let Some(new) = ask_name(env, list, Some(&old))? else {
                return Ok(());
            };
            if new == old {
                return Ok(());
            }
            // フォルダを先にリネームし、一覧ファイル保存に失敗したらロールバックする
            let pairs = rename_pairs(env.location, &old, &new, env.local_appdata.as_deref());
            let done = rename_folders(env.store, &pairs).map_err(|reason| {
                format_template(text(env.lang, Id::ProfileRenameFailed), &[&reason])
            })?;
            let mut next = list.clone();
            next.rename(&old, &new);
            let result = commit(env, list, next);
            if result.is_err() {
                undo_renames(env.store, &done);
            }
            result
        }
        (ACTION_DELETE, Some(Row::Named(name))) => {
            let mut next = list.clone();
            next.remove(name);
            commit(env, list, next)?;
            *select = row.min(list.names.len());
            Ok(())
        }
        (ACTION_SET_DEFAULT, Some(Row::Named(name))) => {
            let mut next = list.clone();
            next.set_default(Some(name));
            commit(env, list, next)
        }
        // 「(既定)」を起動時既定にするのは既定解除と同じ
        (ACTION_SET_DEFAULT | ACTION_UNSET_DEFAULT, _) => {
            let mut next = list.clone();
            next.set_default(None);
            commit(env, list, next)
        }
        _ => Ok(()),
    }
}

// ---- マネージャのダイアログ ----

/// マネージャ終了時の結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ManagerResult {
    /// 「起動」(または行ダブルクリック): 選択プロファイル(None は「(既定)」)で起動する。
    /// チェックボックスがオンなら起動時既定として保存済み(保存失敗時はその理由が入る)
    Launch {
        profile: Option<String>,
        default_error: Option<String>,
    },
    /// 「閉じる」・Esc・閉じるボタン
    Close,
}

/// プロファイルマネージャをモーダル表示する。`owner` はオーナーウィンドウ(起動時はなし)。
/// 一覧を変更するたびにファイルへ保存する。表示失敗時はエラー理由を返す
pub(crate) fn run_manager(
    env: &ManagerEnv,
    owner: NativeWindow,
    list: ProfileList,
) -> Result<ManagerResult, String> {
    let lang = env.lang;
    let spec = ListDialogSpec {
        title: text(lang, Id::ProfileTitle).to_string(),
        caption: text(lang, Id::ProfileCaption).to_string(),
        items: row_labels(&list, env.in_use, lang),
        selected: initial_row(&list, env.in_use),
        change_text: text(lang, Id::ProfileLaunch).to_string(),
        // 一時適用ボタンは表示しない
        apply_text: String::new(),
        cancel_text: text(lang, Id::ProfileClose).to_string(),
        actions: action_buttons(lang),
        check: Some(ListCheck {
            text: text(lang, Id::ProfileMakeDefault).to_string(),
            checked: false,
        }),
        wide_buttons: true,
        row_controls: None,
    };
    let work = RefCell::new(list);
    // モーダルな名前入力ダイアログ表示中に RefCell を借用し続けないよう、作業コピーへ適用して書き戻す
    let press_fn = |_: NativeWindow, action: u32, row: usize| {
        let mut copy = work.borrow().clone();
        let update = press(env, &mut copy, action, row);
        *work.borrow_mut() = copy;
        update
    };
    let confirm_fn = |action: u32, row: usize| confirm_text(&work.borrow(), action, row, lang);
    let enabled_fn = |row: usize| manager_buttons(&work.borrow(), row, env.in_use).to_vec();
    let handlers = ListHandlers {
        press: &press_fn,
        confirm: &confirm_fn,
        enabled: &enabled_fn,
        row: None,
    };
    let outcome = manual::with_dialog(HelpDialog::ProfileManager, || {
        env.list_dialog.show_list(owner, &spec, &handlers)
    })
    .map_err(|e| e.to_string())?;
    let Some(outcome) = outcome else {
        return Ok(ManagerResult::Close);
    };
    let mut list = work.into_inner();
    let profile = match row_at(&list, outcome.selected) {
        Some(Row::Named(name)) => Some(name.to_string()),
        _ => None,
    };
    let mut default_error = None;
    if outcome.checked {
        let mut next = list.clone();
        next.set_default(profile.as_deref());
        default_error = commit(env, &mut list, next).err();
    }
    Ok(ManagerResult::Launch {
        profile,
        default_error,
    })
}

// ---- 新規インスタンス起動 ----

/// 引数 1 つを `CommandLineToArgvW` の規則に従って引用符で囲む(末尾の `\` は閉じ引用符の前で二重化する)
fn quote_arg(value: &str) -> String {
    let trailing = value.chars().rev().take_while(|&c| c == '\\').count();
    format!("\"{value}{}\"", "\\".repeat(trailing))
}

/// 新規インスタンスに付ける引数: `-PROF="<名前>"`(「(既定)」は `-PROF=""`)
pub(crate) fn new_instance_args(profile: Option<&str>) -> String {
    format!("{PROFILE_ARG}{}", quote_arg(profile.unwrap_or_default()))
}

/// 新規インスタンス起動仕様(現在の EXE を非管理者権限・EXE のディレクトリを作業ディレクトリとして起動)
pub(crate) fn new_instance_spec(exe: &Path, profile: Option<&str>) -> LaunchSpec {
    LaunchSpec {
        program: exe.to_string_lossy().into_owned(),
        args: new_instance_args(profile),
        dir: exe.parent().map(Path::to_path_buf).unwrap_or_default(),
        elevated: false,
    }
}

/// 新規インスタンス起動失敗時のエラー文言(ステータスバー表示用)
pub(crate) fn launch_failure_text(lang: Lang, failure: &LaunchFailure) -> String {
    format_template(
        text(lang, Id::ProfileLaunchFailed),
        &[launch_failure_reason(lang, failure)],
    )
}

#[cfg(test)]
#[path = "../../../test/app/unit/profile/tests.rs"]
mod tests;
