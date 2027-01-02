//! 共通設定ダイアログおよびフォント設定の app 側処理。
//!
//! ダイアログに配置する項目と順序は、`reppuu_config` の定義(`DIALOG_PAGES`・`ITEMS`)から生成する。
//! コントロール種別は項目の型で決まる(真偽値 → チェック、整数 → 数値、選択肢 → リスト)。文言は言語テーブルから取得する
//! (項目の `label_id`、選択肢は `label_id.<値>` の ID。無ければ値そのまま)。
//! バリデーション(数値範囲)と設定値への変換もここで担う(OS 非依存関数)。表示本体は platform の
//! `SettingsDialog`・`FontDialog`。
//!
//! OK 押下時は変更された項目の行だけを設定ファイルへ書き換え(`--no-config` 時は書き込まない)、
//! 即座に現在の画面へ適用する(`Win::apply_prefs`。他ウィンドウへはハブが配布する)。UI 言語のみ次回起動時から反映。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use reppuu_config::{
    self as cfg, DIALOG_PAGES, DialogButton, DialogRow, Id, Item, Key, Kind, Location, Settings,
    Value, item_of, plain_label, tr,
};
use reppuu_core::{CharCode, OpenMode};
use reppuu_platform::{
    COLUMN_LEFT, COLUMN_RIGHT, CustomMenusTexts, DateTimeText, EnableCond, EnableRule, FileStore,
    FontChoice, FontReset, ImportReply, KeyBindingsTexts, ListButtons, ListColumn, ListInput,
    MainMenuPageTexts, PartExchange, PathKind, SetEdit, SettingsAction, SettingsChecks,
    SettingsDialogSpec, SettingsField, SettingsFooterButton, SettingsGroup, SettingsInvalid,
    SettingsPage, SettingsValue, ToolbarPageTexts, enabled_flags,
};
use reppuu_view::strings;

use crate::app::Win;
use crate::config::Prefs;
use crate::edit::Notice;
use crate::iconfiles;
use crate::importexport::{ImportExport, file_name_of, toml_file_texts, write_export};
use crate::keypage::KeyPageModel;
use crate::keywords::{self, KeywordSource};
use crate::mainmenupage::MainMenuModel;
use crate::manual::{self, HelpDialog};
use crate::menupage::CustomMenuModel;
use crate::recent::{HistoryScope, clear_history};
use crate::save::{OpenRequest, OpenTarget};
use crate::shared::SharedHistory;
use crate::toolbarpage::ToolbarModel;

/// ダイアログ内の 1 コントロールが対応する対象
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldRef {
    /// 設定項目 1 つ
    Item(Key),
    /// フォント(`font.face` と `font.size`)
    Font,
    /// バックアップ命名方式のラジオグループ(.bak・連番・保存時の日時・前回保存時の日時)
    BackupKind,
    /// 「詳細設定する」チェック(`backup.kind` が `format`)
    BackupDetailed,
    /// 詳細設定の日時基準ラジオグループ(保存時・前回更新時)
    BackupDateBase,
    /// 名前に付ける日時要素チェック 1 つ(`backup.date_parts` の 1 文字)
    BackupDatePart(char),
    /// 日付書式のプレビュー
    DatePreview,
    /// 時刻書式のプレビュー
    TimePreview,
    /// 正規表現ライブラリの現在状態(読み取り専用 1 行)
    RegexStatus,
    /// 押下時に処理を行うボタン
    Button(DialogButton),
    /// 強調キーワードセット編集
    KeywordSets,
    /// タブフォント(`tab_bar.font_face` と `tab_bar.font_size`)
    TabFont,
    /// キーワードヘルプ説明枠フォント(`assist.keyword_help_font_face` と `assist.keyword_help_font_size`)
    KeywordFont,
    /// ファイル名簡易表示の置換一覧(`[[name_replace]]`)
    NameReplace,
    /// 「位置と大きさの設定」ボタン(サブダイアログ。`window.*` の 7 項目をまとめて保持)
    WindowPlacement,
    /// キー割り当てページ全体(`keys.toml`)
    KeyBindings,
    /// カスタムメニューページ全体(`menus.toml`)
    CustomMenus,
    /// ツールバー配列コントロール(`toolbar.toml`)
    ToolbarSet,
    /// メインメニューツリーコントロール(`mainmenu.toml`)
    MainMenuTree,
    /// マクロフォルダ欄の下に表示する補足文(読み取り専用)
    MacroFolderNote,
    /// 言語ファイルひな形書き出しボタン
    LanguageExport,
}

/// ボタン押下時のアクション ID(`SettingsButtonHandler` の引数)
const ACTION_CLEAR_FILE_HISTORY: u32 = 1;
const ACTION_CLEAR_FOLDER_HISTORY: u32 = 2;
/// 下段「設定フォルダー」メニューの「開く」
const ACTION_OPEN_FOLDER: u32 = 3;
/// 同じく「インポート・エクスポートの最初のフォルダーを戻す」
const ACTION_RESET_IMPORT_FOLDER: u32 = 4;

/// ページボタンのアクション ID
fn action_of(button: DialogButton) -> u32 {
    match button {
        DialogButton::ClearFileHistory => ACTION_CLEAR_FILE_HISTORY,
        DialogButton::ClearFolderHistory => ACTION_CLEAR_FOLDER_HISTORY,
    }
}

/// アクション ID が履歴クリア操作なら対象スコープを返す
fn history_scope_of(action: u32) -> Option<HistoryScope> {
    match action {
        ACTION_CLEAR_FILE_HISTORY => Some(HistoryScope::Files),
        ACTION_CLEAR_FOLDER_HISTORY => Some(HistoryScope::Folders),
        _ => None,
    }
}

/// 「設定フォルダー」で開くフォルダ(設定未使用時は None でボタン無効)
pub(crate) fn settings_folder(loc: Option<&Location>) -> Option<&Path> {
    loc.map(Location::dir)
}

/// 「設定フォルダー」をエクスプローラーで開く。未作成なら作成する。設定未使用時は何もしない。
/// 失敗時はエラー文言を返す
pub(crate) fn open_settings_folder(
    store: &dyn FileStore,
    loc: Option<&Location>,
) -> Option<String> {
    open_created_folder(store, settings_folder(loc)?)
}

/// フォルダ `dir` を必要なら作成してエクスプローラーで開く。失敗時はエラー文言を返す
pub(crate) fn open_created_folder(store: &dyn FileStore, dir: &Path) -> Option<String> {
    // 未保存状態(設定ファイル・履歴ファイルともに未生成)ではフォルダが存在しない
    let _ = std::fs::create_dir_all(dir);
    store
        .open_folder(dir)
        .err()
        .map(|e| strings::settings_folder_failed(&e.to_string()))
}

/// ボタンまたは下段メニュー選択時の処理(履歴クリア 2 種、設定フォルダ操作 2 種)。
/// 通知文言があれば返す
pub(crate) fn press_button(
    action: u32,
    history: &SharedHistory,
    store: &dyn FileStore,
    loc: Option<&Location>,
) -> Option<String> {
    if let Some(scope) = history_scope_of(action) {
        return clear_history(history, store, loc, scope).err();
    }
    match action {
        ACTION_OPEN_FOLDER => open_settings_folder(store, loc),
        ACTION_RESET_IMPORT_FOLDER => Some(ImportExport::new(history, loc).reset_folder()),
        _ => None,
    }
}

/// `backup.date_parts` の文字順(年・月・日・時・分・秒)
const DATE_PARTS: &str = "YMDhms";

/// バックアップ命名方式ラジオグループの選択肢文言 ID(順序は `backup_kind_index` と対応)
const BACKUP_KIND_LABELS: [Id; 4] = [
    Id::BackupKindBak,
    Id::BackupKindNumbered,
    Id::BackupKindDateSave,
    Id::BackupKindDateModified,
];

/// 詳細設定の日時基準ラジオグループの選択肢文言 ID(保存時・前回更新時)
const BACKUP_BASE_LABELS: [Id; 2] = [Id::BackupBaseSave, Id::BackupBaseModified];

/// 日時要素チェックの文言 ID
fn date_part_label(part: char) -> Id {
    match part {
        'Y' => Id::BackupPartYear,
        'M' => Id::BackupPartMonth,
        'D' => Id::BackupPartDay,
        'h' => Id::BackupPartHour,
        'm' => Id::BackupPartMinute,
        _ => Id::BackupPartSecond,
    }
}

/// 現在設定に対応する命名方式ラジオグループの選択インデックス(`format` 時は前回種類が残らないため .bak)
fn backup_kind_index(settings: &Settings) -> usize {
    match settings.text(Key::BackupKind) {
        cfg::BACKUP_NUMBERED => 1,
        cfg::BACKUP_DATE if settings.text(Key::BackupDateBase) == cfg::BACKUP_BASE_MODIFIED => 3,
        cfg::BACKUP_DATE => 2,
        _ => 0,
    }
}

/// コンボボックスではなくラジオグループとして表示する項目(選択肢が少なく並べて見せたいもの)
fn as_radio(key: Key) -> bool {
    matches!(
        key,
        Key::FormatDateKind
            | Key::FormatTimeKind
            | Key::FileDialogStart
            | Key::GeneralCaretStyle
            | Key::WindowPositionMode
            | Key::WindowSizeMode
    )
}

/// 個別ラベルを表示しないテキスト入力欄(グループ枠タイトルや直前ラジオがラベル代わり)
fn label_hidden(key: Key) -> bool {
    matches!(
        key,
        Key::OutlineHeadingMarks | Key::FormatQuote | Key::FileDialogFolder | Key::FileWarnLargeMb
    )
}

/// フォルダ参照欄にする項目
fn is_folder_path(key: Key) -> bool {
    matches!(
        key,
        Key::BackupFolder | Key::FileDialogFolder | Key::MigemoDict | Key::MacroFolder
    )
}

/// ファイル参照欄にする項目
fn is_file_path(key: Key) -> bool {
    matches!(key, Key::SearchRegexLibrary | Key::MigemoDll)
}

/// ヘルプファイル参照欄にする項目(選択時のフィルタ種別が通常ファイルと異なる)
fn help_path_kind(key: Key) -> Option<PathKind> {
    match key {
        Key::AssistExtHelp => Some(PathKind::HelpFile),
        Key::AssistExtHtmlHelp => Some(PathKind::HtmlHelpFile),
        _ => None,
    }
}

/// 数値欄の後ろに表示する単位文言
fn unit_of(key: Key) -> String {
    match key {
        Key::FileAutosaveMinutes => tr(Id::SettingAutosaveUnit).to_string(),
        Key::FileAutoloadDelay => tr(Id::SettingAutoloadUnit).to_string(),
        Key::FileDropMax => tr(Id::SettingDropMaxUnit).to_string(),
        Key::FileWarnLargeMb => tr(Id::SettingFileWarnLargeMb).to_string(),
        Key::ViewRulerHeight | Key::ViewRulerGap | Key::ViewLineNumberGap => {
            tr(Id::SettingRulerUnit).to_string()
        }
        _ => String::new(),
    }
}

/// テキスト入力欄の最大文字数
const TEXT_MAX_LEN: usize = 1024;

/// ダイアログで扱える項目か(真偽値・整数・選択肢・文字列。浮動小数点はフォント行でのみ扱う)
fn supported(item: &Item) -> bool {
    matches!(
        item.kind,
        Kind::Bool
            | Kind::Int { .. }
            | Kind::Choice(_)
            | Kind::Language
            | Kind::Text
            | Kind::TextOrEmpty
            | Kind::HotKey
    )
}

/// 文字列項目用コントロール(テキスト入力欄)
pub(crate) fn text_field(label: String, value: &str) -> SettingsField {
    SettingsField::Text {
        label,
        value: value.to_string(),
        max_len: TEXT_MAX_LEN,
    }
}

/// 文字列項目用の参照コントロール(入力欄 +「...」ボタン)。OS ダイアログタイトルはラベルからアクセスキーと三点を除去したもの
pub(crate) fn path_field(label: String, value: &str, kind: PathKind) -> SettingsField {
    SettingsField::Path {
        title: plain_label(&label),
        label,
        value: value.to_string(),
        kind,
    }
}

/// コントロール値から型 `kind` の設定値へ変換する(範囲検証は項目の `validate` が担う)。
/// 型不一致や数値変換失敗時は None
pub(crate) fn value_from_field(kind: Kind, value: &SettingsValue) -> Option<Value> {
    match (kind, value) {
        (Kind::Bool, SettingsValue::Check(b)) => Some(Value::Bool(*b)),
        (Kind::Int { .. }, SettingsValue::Number(t)) => parse_number(t).map(Value::Int),
        (Kind::Choice(options), SettingsValue::Choice(i)) => {
            options.get(*i).map(|o| Value::Text((*o).to_string()))
        }
        // 組み込み 3 値のみ扱う。追加言語はダイアログ表示時のリストから別途解決する
        (Kind::Language, SettingsValue::Choice(i)) => cfg::LANGUAGE_CHOICES
            .get(*i)
            .map(|o| Value::Text((*o).to_string())),
        (Kind::Text | Kind::TextOrEmpty | Kind::HotKey, SettingsValue::Text(t)) => {
            Some(Value::Text(t.clone()))
        }
        _ => None,
    }
}

thread_local! {
    /// 共通設定ダイアログで最後に表示したページ(同一プロセス内のみ保持。設定・履歴ファイルへは保存しない)
    static LAST_PAGE: Rc<Cell<usize>> = Rc::default();
}

/// 次回の共通設定ダイアログ表示時の初期ページを設定する
pub(crate) fn set_first_page(index: usize) {
    LAST_PAGE.with(|p| p.set(index));
}

thread_local! {
    /// 次回の共通設定ダイアログ表示時に強調キーワードページで初期選択するセット名(開いた時点で消費)
    static FIRST_KEYWORD_SET: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// 次回の共通設定ダイアログ表示時に強調キーワードページで初期選択するセットを設定する
pub(crate) fn set_first_keyword_set(name: Option<String>) {
    FIRST_KEYWORD_SET.with(|f| *f.borrow_mut() = name);
}

/// 強調キーワードページ名(タイプ別設定カラーページの「共通設定」から開く先)
pub(crate) const KEYWORD_PAGE: &str = "keywords";

/// 次回の共通設定ダイアログ初期ページをページ名で指定する(未定義名なら現状維持)
pub(crate) fn set_first_page_named(name: &str) {
    if let Some(index) = page_index(name) {
        set_first_page(index);
    }
}

/// ページ名(`general`・`window`・`menus`・`tab_bar`・`edit`・`file`・`backup`・`format`・`search`・`assist` 等)からページインデックス(0 始まり)を返す
pub(crate) fn page_index(spec: &str) -> Option<usize> {
    DIALOG_PAGES
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(spec.trim()))
}

/// コントロール配列(ページ・グループごと)。`DIALOG_PAGES` から非対応項目を除外したもの
fn layout() -> Vec<Vec<(usize, Vec<FieldRef>)>> {
    DIALOG_PAGES
        .iter()
        .map(|page| {
            page.groups
                .iter()
                .map(|g| {
                    let refs = g
                        .rows
                        .iter()
                        .filter_map(|row| match row {
                            DialogRow::Font => Some(FieldRef::Font),
                            DialogRow::Item(key) => {
                                supported(item_of(*key)).then_some(FieldRef::Item(*key))
                            }
                            DialogRow::BackupKind => Some(FieldRef::BackupKind),
                            DialogRow::BackupDetailed => Some(FieldRef::BackupDetailed),
                            DialogRow::BackupDateBase => Some(FieldRef::BackupDateBase),
                            DialogRow::BackupDatePart(c) => Some(FieldRef::BackupDatePart(*c)),
                            DialogRow::DatePreview => Some(FieldRef::DatePreview),
                            DialogRow::TimePreview => Some(FieldRef::TimePreview),
                            DialogRow::RegexStatus => Some(FieldRef::RegexStatus),
                            DialogRow::Button(b) => Some(FieldRef::Button(*b)),
                            DialogRow::KeywordSets => Some(FieldRef::KeywordSets),
                            DialogRow::TabFont => Some(FieldRef::TabFont),
                            DialogRow::KeywordHelpFont => Some(FieldRef::KeywordFont),
                            DialogRow::NameReplace => Some(FieldRef::NameReplace),
                            DialogRow::WindowPlacement => Some(FieldRef::WindowPlacement),
                            DialogRow::KeyBindings => Some(FieldRef::KeyBindings),
                            DialogRow::CustomMenus => Some(FieldRef::CustomMenus),
                            DialogRow::ToolbarSet => Some(FieldRef::ToolbarSet),
                            DialogRow::MainMenuTree => Some(FieldRef::MainMenuTree),
                            DialogRow::MacroFolderNote => Some(FieldRef::MacroFolderNote),
                            DialogRow::LanguageExport => Some(FieldRef::LanguageExport),
                        })
                        .collect();
                    (g.column, refs)
                })
                .collect()
        })
        .collect()
}

/// コントロール通し番号に対応する `FieldRef` 列(`dialog_spec` 内の配置順と一致)
pub(crate) fn field_refs() -> Vec<FieldRef> {
    layout()
        .into_iter()
        .flatten()
        .flat_map(|(_, refs)| refs)
        .collect()
}

/// 項目の表示名(現在の言語。未定義なら項目名)
fn label_of(item: &Item) -> String {
    Id::from_name(item.label_id).map_or_else(|| item.name.to_string(), |id| tr(id).to_string())
}

/// 選択肢値の表示名(`<label_id>.<値>` の ID が定義されていればそれ、無ければ値そのまま)
fn option_label(item: &Item, option: &str) -> String {
    Id::from_name(&format!("{}.{option}", item.label_id))
        .map_or_else(|| option.to_string(), |id| tr(id).to_string())
}

/// 現在設定からダイアログ仕様を生成する。`open_file_enabled` は「設定ファイルを開く」「設定フォルダー」の有効状態
/// (設定使用有無)。`keywords` は強調キーワードセット、`os_font` は OS の UI フォント
/// (タブフォント未指定時の表示および「フォント...」初期選択に使用)
pub(crate) fn dialog_spec(
    settings: &Settings,
    open_file_enabled: bool,
    keywords: &KeywordSource,
    os_font: &FontChoice,
) -> SettingsDialogSpec {
    let pages = DIALOG_PAGES
        .iter()
        .zip(layout())
        .map(|(page, groups)| SettingsPage {
            title: tr(page.title).to_string(),
            groups: page
                .groups
                .iter()
                .zip(groups)
                .map(|(g, (column, refs))| SettingsGroup {
                    title: g.title.map_or_else(String::new, |id| tr(id).to_string()),
                    column,
                    fields: refs
                        .into_iter()
                        .map(|r| field_of(settings, keywords, os_font, r))
                        .collect(),
                })
                .collect(),
        })
        .collect();
    SettingsDialogSpec {
        title: tr(Id::SettingsTitle).to_string(),
        search_hint: tr(Id::SettingsSearchHint).to_string(),
        pages,
        ok_text: tr(Id::DialogOk).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        open_file_text: tr(Id::SettingsOpenFile).to_string(),
        open_file_enabled,
        footer_button: Some(SettingsFooterButton {
            text: tr(Id::SettingsFolder).to_string(),
            enabled: open_file_enabled,
            open_text: tr(Id::SettingsFolderMenuOpen).to_string(),
            action: ACTION_OPEN_FOLDER,
            reset_text: tr(Id::SettingsFolderMenuReset).to_string(),
            reset_action: ACTION_RESET_IMPORT_FOLDER,
        }),
        help_text: tr(Id::SettingsHelp).to_string(),
        enables: {
            let refs = field_refs();
            let mut rules = enable_rules(&refs);
            // 設定未使用時は言語ファイル格納先がないためひな形を書き出せない
            if !open_file_enabled {
                rules.extend(
                    refs.iter()
                        .position(|r| *r == FieldRef::LanguageExport)
                        .map(|field| EnableRule {
                            field,
                            when: vec![EnableCond::Never],
                        }),
                );
            }
            rules
        },
        page: LAST_PAGE.with(Rc::clone),
    }
}

/// 「表示言語」の選択肢。ダイアログ表示時のリスト順序でインデックスと設定値を対応付ける
struct LanguageOptions {
    /// 設定へ書き込む値
    values: Vec<String>,
    labels: Vec<String>,
    selected: usize,
}

/// 「表示言語」の選択肢一覧: 組み込み 3 値、追加言語 `added`、および現在値に対応する言語ファイルが欠落している場合の現在値
fn language_options(settings: &Settings, added: &[cfg::AddedLanguage]) -> LanguageOptions {
    let item = item_of(Key::UiLanguage);
    let mut values: Vec<String> = cfg::LANGUAGE_CHOICES.map(str::to_string).to_vec();
    let builtin: Vec<String> = values.iter().map(|v| option_label(item, v)).collect();
    let mut labels = builtin.clone();
    for language in added {
        // 他選択肢と同名の場合は言語 ID を付記して区別する
        let shared = builtin.contains(&language.name)
            || added.iter().filter(|a| a.name == language.name).count() > 1;
        labels.push(if shared {
            format!("{}({})", language.name, language.id)
        } else {
            language.name.clone()
        });
        values.push(language.id.clone());
    }
    let current = settings.text(Key::UiLanguage);
    let selected = values
        .iter()
        .position(|v| v.eq_ignore_ascii_case(current))
        .unwrap_or_else(|| {
            values.push(current.to_string());
            labels.push(cfg::trf(Id::LanguageFileMissingOption, &[current]));
            values.len() - 1
        });
    LanguageOptions {
        values,
        labels,
        selected,
    }
}

/// ダイアログ内の「表示言語」コントロールの選択肢を `language` で更新する
fn set_language_options(spec: &mut SettingsDialogSpec, language: &LanguageOptions) {
    let Some(at) = field_refs()
        .iter()
        .position(|r| *r == FieldRef::Item(Key::UiLanguage))
    else {
        return;
    };
    if let Some(SettingsField::Choice {
        options, selected, ..
    }) = spec
        .pages
        .iter_mut()
        .flat_map(|p| &mut p.groups)
        .flat_map(|g| &mut g.fields)
        .nth(at)
    {
        options.clone_from(&language.labels);
        *selected = language.selected;
    }
}

/// 「表示言語」で組み込み以外の選択肢が選ばれ、現在設定と異なる場合の (キー, 値)。
/// 組み込み 3 値は他項目と同様に処理する
fn language_change(
    settings: &Settings,
    values: &[SettingsValue],
    language: &LanguageOptions,
) -> Option<(Key, Value)> {
    let at = field_refs()
        .iter()
        .position(|r| *r == FieldRef::Item(Key::UiLanguage))?;
    let SettingsValue::Choice(i) = values.get(at)? else {
        return None;
    };
    if *i < cfg::LANGUAGE_CHOICES.len() {
        return None;
    }
    let value = language.values.get(*i)?;
    (!value.eq_ignore_ascii_case(settings.text(Key::UiLanguage)))
        .then(|| (Key::UiLanguage, Value::Text(value.clone())))
}

/// 言語ファイルひな形の書き出し処理
struct LanguageExport<'a> {
    store: &'a dyn FileStore,
    loc: Option<&'a Location>,
}

/// 既定ファイル名が既存の場合に言語 ID 末尾へ付与する接尾辞
const TEMPLATE_NEW_SUFFIX: &str = "-new";

impl LanguageExport<'_> {
    /// 保存ダイアログを開くフォルダ(未作成なら作成)と既定ファイル名。設定配置先が無ければ None
    fn target(&self) -> Option<Result<(PathBuf, String), String>> {
        let dir = self.loc?.language_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return Some(Err(cfg::trf(
                Id::ImportExportWriteFailed,
                &[&dir.display().to_string(), &e.to_string()],
            )));
        }
        let (id, _) = cfg::language_in_use();
        let mut name = cfg::language_file_name(&id);
        if dir.join(&name).exists() {
            name = cfg::language_file_name(&format!("{id}{TEMPLATE_NEW_SUFFIX}"));
        }
        Some(Ok((dir, name)))
    }

    /// ひな形を `path` へ書き出す。既存ファイルは上書きしない
    fn write(&self, path: &Path) -> Result<String, String> {
        if path.exists() {
            return Err(cfg::trf(Id::LanguageFileExists, &[&file_name_of(path)]));
        }
        let (id, name) = cfg::language_in_use();
        if let Some(message) = write_export(self.store, path, &cfg::language_template(&name)) {
            return Err(message);
        }
        let mut message = cfg::trf(Id::LanguageFileExported, &[&path.display().to_string()]);
        // 使用中の言語ファイル名と異なると、編集しても現在の表示には反映されない
        let in_use = cfg::language_file_name(&id);
        if !file_name_of(path).eq_ignore_ascii_case(&in_use) {
            message.push_str("\n\n");
            message.push_str(&cfg::trf(Id::LanguageFileExportedOther, &[&in_use]));
        }
        Ok(message)
    }
}

/// 共通設定ダイアログでのデータ入出力(強調キーワード)および言語ひな形書き出し
struct SettingsExchange<'a> {
    keywords: keywords::KeywordExchange<'a>,
    language: LanguageExport<'a>,
}

impl PartExchange for SettingsExchange<'_> {
    fn import(&self, field: usize, current: &SettingsValue, path: &Path) -> ImportReply {
        self.keywords.import(field, current, path)
    }

    fn export(&self, field: usize, current: &SettingsValue, path: &Path) -> Option<String> {
        self.keywords.export(field, current, path)
    }

    fn export_file_name(&self, field: usize, current: &SettingsValue) -> Option<String> {
        self.keywords.export_file_name(field, current)
    }

    fn save_target(&self, _field: usize) -> Option<Result<(PathBuf, String), String>> {
        self.language.target()
    }

    fn save_new(&self, _field: usize, path: &Path) -> Result<String, String> {
        self.language.write(path)
    }
}

/// 各コントロールの有効化条件(コントロール通し番号は `refs` の並び順)。
/// バックアップページでは「作成する」チェックがオフなら他コントロールをすべて無効化する。
/// 詳細設定のオン・オフで書式/日時基準と種類ラジオ/付属コントロールが切り替わり、付属コントロールは該当種類選択時のみ有効
pub(crate) fn enable_rules(refs: &[FieldRef]) -> Vec<EnableRule> {
    let at = |r: FieldRef| refs.iter().position(|x| *x == r);
    let item = |key: Key| at(FieldRef::Item(key));
    let mut rules = Vec::new();
    let mut add = |field: Option<usize>, when: Vec<Option<EnableCond>>| {
        // 参照元コントロールが存在しない(ページ未配置)場合はルールを追加しない
        if let Some(field) = field
            && when.iter().all(Option::is_some)
        {
            rules.push(EnableRule {
                field,
                when: when.into_iter().flatten().collect(),
            });
        }
    };
    let checked = |n: Option<usize>| n.map(EnableCond::Checked);
    let unchecked = |n: Option<usize>| n.map(EnableCond::Unchecked);
    let among = |n: Option<usize>, set: &[usize]| n.map(|n| EnableCond::Among(n, set.to_vec()));
    // バックアップのページ
    let (enabled, detailed, kind) = (
        item(Key::BackupEnabled),
        at(FieldRef::BackupDetailed),
        at(FieldRef::BackupKind),
    );
    let use_folder = item(Key::BackupUseFolder);
    let on = checked(enabled);
    add(kind, vec![on.clone(), unchecked(detailed)]);
    add(
        item(Key::BackupRetainExtension),
        vec![on.clone(), unchecked(detailed), among(kind, &[0])],
    );
    add(
        item(Key::BackupGenerations),
        vec![on.clone(), unchecked(detailed), among(kind, &[1])],
    );
    for part in DATE_PARTS.chars() {
        add(
            at(FieldRef::BackupDatePart(part)),
            vec![on.clone(), unchecked(detailed), among(kind, &[2, 3])],
        );
    }
    add(detailed, vec![on.clone()]);
    add(item(Key::BackupFormat), vec![on.clone(), checked(detailed)]);
    add(
        at(FieldRef::BackupDateBase),
        vec![on.clone(), checked(detailed)],
    );
    add(use_folder, vec![on.clone()]);
    add(
        item(Key::BackupFolder),
        vec![on.clone(), checked(use_folder)],
    );
    add(
        item(Key::BackupFolderRemovableOnly),
        vec![on.clone(), checked(use_folder)],
    );
    add(item(Key::BackupRecycle), vec![on.clone()]);
    add(item(Key::BackupConfirm), vec![on]);
    // 書式入力欄はカスタム選択時のみ有効
    add(
        item(Key::FormatDate),
        vec![among(item(Key::FormatDateKind), &[1])],
    );
    add(
        item(Key::FormatTime),
        vec![among(item(Key::FormatTimeKind), &[1])],
    );
    // 自動保存間隔は自動保存有効時のみ
    add(
        item(Key::FileAutosaveMinutes),
        vec![checked(item(Key::FileAutosave))],
    );
    // タスクトレイ常駐・ホットキーはタスクトレイ有効時のみ
    for key in [Key::GeneralTrayResident, Key::GeneralTrayHotkey] {
        add(item(key), vec![checked(item(Key::GeneralTrayIcon))]);
    }
    // 自動読み込み遅延は更新監視有効時のみ
    add(
        item(Key::FileAutoloadDelay),
        vec![checked(item(Key::FileWatchUpdates))],
    );
    // 長いパス省略文字数は省略表示有効時のみ
    add(
        item(Key::DisplayPathEllipsisChars),
        vec![checked(item(Key::DisplayPathEllipsis))],
    );
    // ドロップ上限件数は「閉じて開く」無効時のみ(有効時は先頭 1 件のみ)
    add(
        item(Key::FileDropMax),
        vec![unchecked(item(Key::FileDropCloseOpen))],
    );
    // 大容量警告閾値は警告チェック有効時のみ
    add(
        item(Key::FileWarnLargeMb),
        vec![checked(item(Key::FileWarnLarge))],
    );
    // 多段表示はタブバー上・下配置時のみ(縦配置は 1 列)
    add(
        item(Key::TabBarMultiLine),
        vec![among(item(Key::TabBarPosition), &[0, 1])],
    );
    // サロゲートペアのコードポイント表示は UTF-8 コードポイント表示有効時のみ
    add(
        item(Key::StatusSurrogateCodepoint),
        vec![checked(item(Key::StatusUtf8Codepoint))],
    );
    // ファイルダイアログ初期フォルダは「指定フォルダー」選択時のみ
    add(
        item(Key::FileDialogFolder),
        vec![among(item(Key::FileDialogStart), &[2])],
    );
    // アウトラインの「フォーカスを移す」は「自動的に閉じる」無効時のみ
    add(
        item(Key::OutlineFocusOnJump),
        vec![unchecked(item(Key::OutlineAutoClose))],
    );
    rules
}

/// プレビュー文字列。コントロール `n` が日付/時刻プレビューなら、書式種別と書式文字列から現在日時で生成する。
/// 書式エラー時は日付・時刻挿入と同様に OS エラー文字列を返す
pub(crate) fn preview_text(
    date_time: &dyn DateTimeText,
    values: &[SettingsValue],
    n: usize,
) -> String {
    let refs = field_refs();
    let (is_date, kind_key, format_key) = match refs.get(n) {
        Some(FieldRef::DatePreview) => (true, Key::FormatDateKind, Key::FormatDate),
        Some(FieldRef::TimePreview) => (false, Key::FormatTimeKind, Key::FormatTime),
        _ => return String::new(),
    };
    let value_at = |key: Key| {
        refs.iter()
            .position(|r| *r == FieldRef::Item(key))
            .and_then(|i| values.get(i))
    };
    let kind = match (item_of(kind_key).kind, value_at(kind_key)) {
        (Kind::Choice(options), Some(SettingsValue::Choice(i))) => {
            options.get(*i).copied().unwrap_or(cfg::FORMAT_STANDARD)
        }
        _ => cfg::FORMAT_STANDARD,
    };
    let custom = match value_at(format_key) {
        Some(SettingsValue::Text(t)) => t.as_str(),
        _ => "",
    };
    let format = crate::config::date_time_format(kind, custom);
    let text = if is_date {
        date_time.date_text(&format)
    } else {
        date_time.time_text(&format)
    };
    text.unwrap_or_else(|e| e.to_string())
}

/// 読み取り専用欄の表示文字列。正規表現ライブラリ状態欄なら `regex_status`(ダイアログ表示時に生成した 1 行)、
/// それ以外は日付・時刻プレビュー(`preview_text`)
pub(crate) fn field_preview_text(
    date_time: &dyn DateTimeText,
    regex_status: &str,
    values: &[SettingsValue],
    n: usize,
) -> String {
    if field_refs().get(n) == Some(&FieldRef::RegexStatus) {
        return regex_status.to_string();
    }
    preview_text(date_time, values, n)
}

/// タブフォント欄の現在フォント: 名前が空なら OS の UI フォント名、サイズが 0 なら OS サイズ
pub(crate) fn tab_font_choice(settings: &Settings, os_font: &FontChoice) -> FontChoice {
    ui_font_choice(
        settings,
        os_font,
        (Key::TabBarFontFace, Key::TabBarFontSize),
    )
}

/// キーワードヘルプ説明枠フォント欄の現在フォント: 名前が空ならパネルフォント(OS の UI フォント)名、サイズが 0 ならそのサイズ
pub(crate) fn keyword_font_choice(settings: &Settings, os_font: &FontChoice) -> FontChoice {
    ui_font_choice(
        settings,
        os_font,
        (
            Key::AssistKeywordHelpFontFace,
            Key::AssistKeywordHelpFontSize,
        ),
    )
}

/// 名前キー・サイズキー `keys` で保持する UI フォントの現在値(空・0 は OS の UI フォントを使用)
fn ui_font_choice(
    settings: &Settings,
    os_font: &FontChoice,
    (face_key, size_key): (Key, Key),
) -> FontChoice {
    let face = settings.text(face_key).trim();
    let size = settings.float(size_key) as f32;
    FontChoice {
        face: if face.is_empty() {
            os_font.face.clone()
        } else {
            face.to_string()
        },
        size_pt: if size > 0.0 { size } else { os_font.size_pt },
    }
}

/// ファイル名簡易表示の置換一覧コントロール
fn name_replace_field(settings: &Settings) -> SettingsField {
    let button = |id: Id| Some(tr(id).to_string());
    SettingsField::List {
        label: String::new(),
        columns: vec![
            ListColumn {
                title: tr(Id::NameReplaceColumnFrom).to_string(),
                width_pct: 50,
            },
            ListColumn {
                title: tr(Id::NameReplaceColumnTo).to_string(),
                width_pct: 50,
            },
        ],
        inputs: vec![
            ListInput::Text {
                label: tr(Id::NameReplaceFrom).to_string(),
                max_len: TEXT_MAX_LEN,
            },
            ListInput::Text {
                label: tr(Id::NameReplaceTo).to_string(),
                max_len: TEXT_MAX_LEN,
            },
        ],
        rows: settings
            .name_replace()
            .iter()
            .map(|r| vec![r.from.clone(), r.to.clone()])
            .collect(),
        buttons: ListButtons {
            first: button(Id::NameReplaceFirst),
            up: button(Id::NameReplaceUp),
            down: button(Id::NameReplaceDown),
            last: button(Id::NameReplaceLast),
            insert: button(Id::NameReplaceInsert),
            append: button(Id::NameReplaceAppend),
            update: button(Id::NameReplaceUpdate),
            delete: button(Id::NameReplaceDelete),
        },
        max_rows: cfg::NAME_REPLACE_MAX,
        exchange: None,
    }
}

fn field_of(
    settings: &Settings,
    keywords: &KeywordSource,
    os_font: &FontChoice,
    r: FieldRef,
) -> SettingsField {
    match r {
        FieldRef::NameReplace => name_replace_field(settings),
        FieldRef::TabFont => SettingsField::Font {
            label: tr(Id::SettingsFontLabel).to_string(),
            button: tr(Id::SettingTabBarFontFace).to_string(),
            current: tab_font_choice(settings, os_font),
            // 指定なしに戻す: 表示・値とも OS の UI フォント
            reset: Some(FontReset {
                label: tr(Id::TabFontReset).to_string(),
                to: os_font.clone(),
            }),
        },
        FieldRef::KeywordFont => SettingsField::Font {
            label: tr(Id::SettingsFontLabel).to_string(),
            button: tr(Id::SettingKeywordHelpFont).to_string(),
            current: keyword_font_choice(settings, os_font),
            // 指定なしに戻す: 表示・値ともパネルフォント(OS の UI フォント)
            reset: Some(FontReset {
                label: tr(Id::KeywordFontReset).to_string(),
                to: os_font.clone(),
            }),
        },
        FieldRef::KeywordSets => SettingsField::KeywordSets {
            sets: keywords.sets.clone(),
            selected: keywords.selected,
            limits: keywords::limits(),
            texts: keywords::texts(),
            exchange: keywords::exchange_buttons(),
        },
        FieldRef::Font => SettingsField::Font {
            label: tr(Id::SettingsFontLabel).to_string(),
            button: tr(Id::SettingsFontButton).to_string(),
            current: FontChoice {
                face: settings.text(Key::FontFace).to_string(),
                size_pt: settings.float(Key::FontSize) as f32,
            },
            reset: None,
        },
        FieldRef::BackupKind => SettingsField::Radio {
            label: String::new(),
            options: BACKUP_KIND_LABELS
                .iter()
                .map(|id| tr(*id).to_string())
                .collect(),
            selected: backup_kind_index(settings),
        },
        FieldRef::BackupDetailed => SettingsField::Check {
            label: tr(Id::BackupDetailed).to_string(),
            value: settings.text(Key::BackupKind) == cfg::BACKUP_FORMAT,
        },
        FieldRef::BackupDateBase => SettingsField::Radio {
            label: String::new(),
            options: BACKUP_BASE_LABELS
                .iter()
                .map(|id| tr(*id).to_string())
                .collect(),
            selected: usize::from(settings.text(Key::BackupDateBase) == cfg::BACKUP_BASE_MODIFIED),
        },
        FieldRef::BackupDatePart(part) => SettingsField::InlineCheck {
            label: tr(date_part_label(part)).to_string(),
            value: settings.text(Key::BackupDateParts).contains(part),
        },
        FieldRef::DatePreview | FieldRef::TimePreview => SettingsField::Preview {
            label: tr(Id::SettingsPreviewLabel).to_string(),
        },
        FieldRef::RegexStatus => SettingsField::Preview {
            label: tr(Id::RegexStatusLabel).to_string(),
        },
        FieldRef::Button(button) => {
            let (label, confirm) = match button {
                DialogButton::ClearFileHistory => {
                    (Id::HistoryClearFiles, Id::HistoryClearFilesConfirm)
                }
                DialogButton::ClearFolderHistory => {
                    (Id::HistoryClearFolders, Id::HistoryClearFoldersConfirm)
                }
            };
            SettingsField::Button {
                label: tr(label).to_string(),
                action: action_of(button),
                confirm: Some(tr(confirm).to_string()),
                closes: false,
            }
        }
        FieldRef::Item(key) => item_field(settings, key),
        FieldRef::WindowPlacement => SettingsField::Sub {
            button: tr(Id::SettingWindowPlacementButton).to_string(),
            spec: Box::new(window_placement_spec(settings)),
        },
        FieldRef::KeyBindings => SettingsField::KeyBindings {
            texts: key_bindings_texts(),
        },
        FieldRef::CustomMenus => SettingsField::CustomMenus {
            texts: custom_menus_texts(),
        },
        FieldRef::ToolbarSet => SettingsField::ToolbarSet {
            texts: toolbar_page_texts(),
        },
        FieldRef::MainMenuTree => SettingsField::MainMenuTree {
            texts: main_menu_page_texts(),
        },
        FieldRef::MacroFolderNote => SettingsField::Note {
            text: tr(Id::MacroFolderNote).to_string(),
        },
        // 既定ファイル名はボタン押下時に決定する
        FieldRef::LanguageExport => SettingsField::SaveFile {
            label: tr(Id::SettingLanguageExport).to_string(),
            file: toml_file_texts(
                Id::LanguageExportTitle,
                Id::LanguageExportTitle,
                Id::FilterLanguageFile,
                "",
            ),
        },
    }
}

/// ツールバーページの文言
fn toolbar_page_texts() -> ToolbarPageTexts {
    let text = |id: Id| tr(id).to_string();
    ToolbarPageTexts {
        category_label: text(Id::ToolbarCategory),
        function_label: text(Id::ToolbarFunction),
        function_column: text(Id::KeysColumnFunction),
        items_label: text(Id::ToolbarItems),
        items_column: text(Id::GroupToolbar),
        insert_button: text(Id::ToolbarInsert),
        append_button: text(Id::ToolbarAppend),
        separator_button: text(Id::ToolbarSeparator),
        break_button: text(Id::ToolbarBreak),
        delete_button: text(Id::ToolbarDelete),
        up_button: text(Id::ToolbarUp),
        down_button: text(Id::ToolbarDown),
        reset_button: text(Id::ToolbarReset),
        reset_confirm: text(Id::ToolbarResetConfirm),
        open_icons_button: text(Id::ToolbarOpenIcons),
        icon_note: text(Id::ToolbarIconNote),
    }
}

/// メインメニューページの文言
fn main_menu_page_texts() -> MainMenuPageTexts {
    let text = |id: Id| tr(id).to_string();
    MainMenuPageTexts {
        category_label: text(Id::MainMenuCategory),
        function_label: text(Id::MainMenuFunction),
        function_column: text(Id::KeysColumnFunction),
        tree_label: text(Id::MainMenuTreeLabel),
        name_label: text(Id::MainMenuName),
        access_label: text(Id::MainMenuAccess),
        insert_before_button: text(Id::MainMenuInsertBefore),
        insert_after_button: text(Id::MainMenuInsertAfter),
        append_button: text(Id::MainMenuAppend),
        separator_button: text(Id::MainMenuSeparatorButton),
        submenu_button: text(Id::MainMenuSubmenu),
        delete_button: text(Id::MainMenuDelete),
        up_button: text(Id::MainMenuUp),
        down_button: text(Id::MainMenuDown),
        level_up_button: text(Id::MainMenuLevelUp),
        level_down_button: text(Id::MainMenuLevelDown),
        expand_button: text(Id::MainMenuExpand),
        collapse_button: text(Id::MainMenuCollapse),
        check_button: text(Id::MainMenuCheck),
        clear_button: text(Id::MainMenuClear),
        reset_button: text(Id::MainMenuReset),
        import_button: text(Id::MainMenuImport),
        export_button: text(Id::MainMenuExport),
        clear_confirm: text(Id::MainMenuClearConfirm),
        reset_confirm: text(Id::MainMenuResetConfirm),
        file: toml_file_texts(
            Id::MainMenuImportTitle,
            Id::MainMenuExportTitle,
            Id::MainMenuFileType,
            MAIN_MENU_EXPORT_FILE_NAME,
        ),
    }
}

/// カスタムメニューページの文言
fn custom_menus_texts() -> CustomMenusTexts {
    let text = |id: Id| tr(id).to_string();
    CustomMenusTexts {
        menu_label: text(Id::MenusMenu),
        name_label: text(Id::MenusName),
        submenu_label: text(Id::MenusSubmenu),
        category_label: text(Id::KeysCategory),
        function_label: text(Id::KeysFunction),
        function_column: text(Id::KeysColumnFunction),
        insert_button: text(Id::MenusInsert),
        append_button: text(Id::MenusAppend),
        separator_button: text(Id::MenusSeparator),
        delete_button: text(Id::MenusDelete),
        up_button: text(Id::MenusUp),
        down_button: text(Id::MenusDown),
        items_label: text(Id::MenusItems),
        item_column: text(Id::MenusColumnItem),
        access_column: text(Id::MenusColumnAccess),
        access_label: text(Id::MenusAccess),
        reset_button: text(Id::MenusReset),
        import_button: text(Id::KeysImport),
        export_button: text(Id::KeysExport),
        file: toml_file_texts(
            Id::MenusImportTitle,
            Id::MenusExportTitle,
            Id::MenusFileType,
            MENU_EXPORT_FILE_NAME,
        ),
    }
}

/// カスタムメニューのエクスポート既定ファイル名(設定フォルダの `menus.toml` を上書きしないよう別名にする)
const MENU_EXPORT_FILE_NAME: &str = "reppuu-menus.toml";

/// キー割り当てページの文言
fn key_bindings_texts() -> KeyBindingsTexts {
    let text = |id: Id| tr(id).to_string();
    KeyBindingsTexts {
        target_label: text(Id::KeysTarget),
        target_text: text(Id::KeysTargetText),
        target_table: text(Id::BindingsCategoryTable),
        category_label: text(Id::KeysCategory),
        function_label: text(Id::KeysFunction),
        function_column: text(Id::KeysColumnFunction),
        function_keys_column: text(Id::KeysColumnKeys),
        shift_label: text(Id::KeysShift),
        ctrl_label: text(Id::KeysCtrl),
        alt_label: text(Id::KeysAlt),
        press_label: text(Id::KeysPress),
        press_cue: text(Id::KeysPressCue),
        key_label: text(Id::KeysKey),
        key_column: text(Id::KeysColumnKey),
        key_function_column: text(Id::KeysColumnFunction),
        assign_button: text(Id::KeysAssign),
        remove_button: text(Id::KeysRemove),
        follow_button: text(Id::KeysFollowText),
        import_button: text(Id::KeysImport),
        export_button: text(Id::KeysExport),
        reset_button: text(Id::KeysReset),
        reset_confirm: text(Id::KeysResetConfirm),
        file: toml_file_texts(
            Id::KeysImportTitle,
            Id::KeysExportTitle,
            Id::KeysFileType,
            KEY_EXPORT_FILE_NAME,
        ),
    }
}

/// キー割り当てのエクスポート既定ファイル名(設定フォルダの `keys.toml` を上書きしないよう別名にする)
const KEY_EXPORT_FILE_NAME: &str = "reppuu-keys.toml";

/// メインメニューのエクスポート既定ファイル名(設定フォルダの `mainmenu.toml` を上書きしないよう別名にする)
const MAIN_MENU_EXPORT_FILE_NAME: &str = "reppuu-mainmenu.toml";

/// 設定項目 1 つに対応するコントロール(種別は項目の型で決まる)
fn item_field(settings: &Settings, key: Key) -> SettingsField {
    let item = item_of(key);
    let label = if label_hidden(key) {
        String::new()
    } else {
        label_of(item)
    };
    match item.kind {
        Kind::Int { min, max } => SettingsField::Number {
            label,
            value: settings.int(key),
            min,
            max,
            unit: unit_of(key),
        },
        Kind::Choice(options) => choice_field(settings, item, options, label),
        // 追加言語の選択肢はダイアログ表示時に付加する
        Kind::Language => choice_field(settings, item, &cfg::LANGUAGE_CHOICES, label),
        Kind::TextOrEmpty
            if is_folder_path(key) || is_file_path(key) || help_path_kind(key).is_some() =>
        {
            let kind = if is_folder_path(key) {
                PathKind::Folder
            } else {
                help_path_kind(key).unwrap_or(PathKind::File)
            };
            // タイトルはラベルから生成する。ラベル非表示欄ではタイトルのみ残す
            let mut field = path_field(label_of(item), settings.text(key), kind);
            if label_hidden(key)
                && let SettingsField::Path { label, .. } = &mut field
            {
                label.clear();
            }
            field
        }
        Kind::Text | Kind::TextOrEmpty => text_field(label, settings.text(key)),
        // キー押下で入力する欄(空時は「なし」を薄表示)
        Kind::HotKey => SettingsField::HotKey {
            label,
            value: settings.text(key).to_string(),
            none_text: tr(Id::HotKeyNone).to_string(),
        },
        // 真偽値(他の型は `layout` で除外済み)
        _ => SettingsField::Check {
            label,
            value: settings.bool(key),
        },
    }
}

/// 選択肢項目のコントロール(ラジオグループまたはコンボボックス)
fn choice_field(
    settings: &Settings,
    item: &Item,
    options: &[&str],
    label: String,
) -> SettingsField {
    let labels: Vec<String> = options.iter().map(|o| option_label(item, o)).collect();
    let selected = options
        .iter()
        .position(|o| *o == settings.text(item.key))
        .unwrap_or(0);
    if as_radio(item.key) {
        SettingsField::Radio {
            label: String::new(),
            options: labels,
            selected,
        }
    } else {
        SettingsField::Choice {
            label,
            options: labels,
            selected,
        }
    }
}

/// 「位置と大きさの設定」サブダイアログ。1 ページ・2 グループ(起動時の位置: 位置・X・Y / 大きさ: 大きさ・状態・幅・高さ)。
/// コントロール配列は `WINDOW_PLACEMENT_KEYS` の順。下段ボタンは「閉じる」のみ
fn window_placement_spec(settings: &Settings) -> SettingsDialogSpec {
    let fields = |keys: &[Key]| -> Vec<SettingsField> {
        keys.iter().map(|k| item_field(settings, *k)).collect()
    };
    let [position, x, y, size, state, width, height] = cfg::WINDOW_PLACEMENT_KEYS;
    let group = |title: Id, column: usize, keys: &[Key]| SettingsGroup {
        title: tr(title).to_string(),
        column,
        fields: fields(keys),
    };
    SettingsDialogSpec {
        title: tr(Id::WindowPlacementTitle).to_string(),
        search_hint: String::new(),
        pages: vec![SettingsPage::untitled(vec![
            group(
                Id::SettingWindowPositionMode,
                COLUMN_LEFT,
                &[position, x, y],
            ),
            group(
                Id::SettingWindowSizeMode,
                COLUMN_RIGHT,
                &[size, state, width, height],
            ),
        ])],
        ok_text: tr(Id::DialogCloseButton).to_string(),
        // キャンセルボタンは無い(Esc・タイトルバーの閉じるボタンは変更を破棄する)
        cancel_text: String::new(),
        open_file_text: String::new(),
        open_file_enabled: false,
        footer_button: None,
        help_text: String::new(),
        enables: window_placement_rules(),
        page: Rc::default(),
    }
}

/// サブダイアログ内の有効化条件(コントロール通し番号は `WINDOW_PLACEMENT_KEYS` の順)。
/// X・Y は位置が「直接指定」時のみ、幅・高さは大きさが「直接指定」時のみ、
/// 起動時状態は大きさが「継承する」以外のときのみ有効
fn window_placement_rules() -> Vec<EnableRule> {
    // 選択肢の並び: 指定しない(0)・継承する(1)・直接指定(2)
    let rule = |field: usize, mode: usize, set: &[usize]| EnableRule {
        field,
        when: vec![EnableCond::Among(mode, set.to_vec())],
    };
    vec![
        rule(1, 0, &[2]),
        rule(2, 0, &[2]),
        rule(4, 3, &[0, 2]),
        rule(5, 3, &[2]),
        rule(6, 3, &[2]),
    ]
}

/// サブダイアログで「閉じる」を押した際の検証(`n` が「位置と大きさの設定」ボタンのときのみ)。
/// 数値欄(無効状態も含む)が非数値・範囲外なら子インデックスとエラー文言を返す
pub(crate) fn validate_sub_values(n: usize, values: &[SettingsValue]) -> Option<SettingsInvalid> {
    if field_refs().get(n) != Some(&FieldRef::WindowPlacement) {
        return None;
    }
    for (i, (key, value)) in cfg::WINDOW_PLACEMENT_KEYS.iter().zip(values).enumerate() {
        let (Kind::Int { min, max }, SettingsValue::Number(text)) = (item_of(*key).kind, value)
        else {
            continue;
        };
        if !parse_number(text).is_some_and(|v| (min..=max).contains(&v)) {
            return Some(SettingsInvalid {
                field: i,
                message: strings::settings_invalid_number(&number_name(*key), min, max),
                title: strings::error_title().to_string(),
            });
        }
    }
    None
}

/// 数値欄の入力文字列(前後空白を除去)を整数へ変換する。非数値は None
fn parse_number(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// 数値欄の名前(エラー通知用): ラベルからアクセスキーを除き、単位があれば「ラベル…単位」
fn number_name(key: Key) -> String {
    let label = plain_label(&label_of(item_of(key)));
    let unit = unit_of(key);
    if unit.is_empty() {
        label
    } else {
        format!("{label}…{unit}")
    }
}

/// 入力されたフォルダ名が非空かつ存在しないパスか
fn folder_missing(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && !std::path::Path::new(text).is_dir()
}

/// メインメニューツリーに「共通設定」が無い場合、そのコントロールとエラー文言を返す(設定画面を開けなくなるのを防止)
fn validate_main_menu(model: &MainMenuModel) -> Option<SettingsInvalid> {
    if !model.lacks_settings() {
        return None;
    }
    let field = field_refs()
        .iter()
        .position(|r| *r == FieldRef::MainMenuTree)?;
    Some(SettingsInvalid {
        field,
        message: tr(Id::MainMenuNoSettings).to_string(),
        title: strings::error_title().to_string(),
    })
}

/// OK 押下時の検証。不正な数値(非数値・範囲外)があれば対象コントロールとエラー文言を返す。
/// 日時要素チェックが有効状態で全解除されている場合もエラー(先頭チェックへ移動)。無効状態なら許可
pub(crate) fn validate_values(values: &[SettingsValue]) -> Option<SettingsInvalid> {
    let refs = field_refs();
    for (i, (r, value)) in refs.iter().zip(values).enumerate() {
        let (FieldRef::Item(key), SettingsValue::Number(text)) = (r, value) else {
            continue;
        };
        let Kind::Int { min, max } = item_of(*key).kind else {
            continue;
        };
        let valid = parse_number(text).is_some_and(|n| (min..=max).contains(&n));
        if !valid {
            return Some(SettingsInvalid {
                field: i,
                message: strings::settings_invalid_number(&number_name(*key), min, max),
                title: strings::error_title().to_string(),
            });
        }
    }
    // 外部ヘルプ・外部 HTML ヘルプのファイルパスに `..` は不可
    for (i, r) in refs.iter().enumerate() {
        if matches!(
            r,
            FieldRef::Item(Key::AssistExtHelp | Key::AssistExtHtmlHelp)
        ) && let Some(SettingsValue::Text(text)) = values.get(i)
            && crate::exthelp::has_parent_ref(text.trim())
        {
            return Some(SettingsInvalid {
                field: i,
                message: tr(Id::HelpParentRef).to_string(),
                title: strings::error_title().to_string(),
            });
        }
    }
    let usable = enabled_flags(refs.len(), &enable_rules(&refs), values);
    // 指定フォルダが有効状態で、非空かつ存在しないパスならエラー
    if let Some(i) = refs
        .iter()
        .position(|r| *r == FieldRef::Item(Key::FileDialogFolder))
        && usable[i]
        && let Some(SettingsValue::Text(text)) = values.get(i)
        && folder_missing(text)
    {
        return Some(SettingsInvalid {
            field: i,
            message: strings::settings_invalid_dialog_folder(text.trim()),
            title: strings::error_title().to_string(),
        });
    }
    let parts: Vec<usize> = DATE_PARTS
        .chars()
        .filter_map(|c| refs.iter().position(|r| *r == FieldRef::BackupDatePart(c)))
        .collect();
    let any_on = |i: &usize| matches!(values.get(*i), Some(SettingsValue::Check(true)));
    if let Some(&first) = parts.first()
        && usable[first]
        && !parts.iter().any(any_on)
    {
        return Some(SettingsInvalid {
            field: first,
            message: strings::settings_invalid_date_parts().to_string(),
            title: strings::error_title().to_string(),
        });
    }
    None
}

/// ダイアログ値から強調キーワードセット一覧を取り出す(ページが無ければ None)
pub(crate) fn keyword_sets_of(values: &[SettingsValue]) -> Option<Vec<SetEdit>> {
    field_refs()
        .iter()
        .zip(values)
        .find_map(|(r, v)| match (r, v) {
            (FieldRef::KeywordSets, SettingsValue::KeywordSets(sets)) => Some(sets.clone()),
            _ => None,
        })
}

/// ダイアログ値からファイル名簡易表示の置換ルール一覧を取り出す(ページが無ければ None。置換前が空の行は破棄)
pub(crate) fn name_rules_of(values: &[SettingsValue]) -> Option<Vec<cfg::NameRule>> {
    field_refs()
        .iter()
        .zip(values)
        .find_map(|(r, v)| match (r, v) {
            (FieldRef::NameReplace, SettingsValue::List(rows)) => Some(
                rows.iter()
                    .filter_map(|row| {
                        let from = row.first()?;
                        (!from.is_empty()).then(|| cfg::NameRule {
                            from: from.clone(),
                            to: row.get(1).cloned().unwrap_or_default(),
                        })
                    })
                    .collect(),
            ),
            _ => None,
        })
}

/// 一覧編集で行を確定する際の検証(コントロール通し番号 `n`、行内容)。置換前が空ならエラー文言を返す
pub(crate) fn check_settings_row(n: usize, row: &[String]) -> Option<String> {
    if field_refs().get(n) != Some(&FieldRef::NameReplace) {
        return None;
    }
    row.first()
        .is_none_or(String::is_empty)
        .then(|| tr(Id::NameReplaceEmptyFrom).to_string())
}

/// ダイアログのタブフォント値から現在設定との差分 (キー, 値) を算出する。
/// OS フォントのまま(初期表示と同一)で設定が空・0 なら変更しない
pub(crate) fn tab_font_changes(
    settings: &Settings,
    values: &[SettingsValue],
    os_font: &FontChoice,
) -> Vec<(Key, Value)> {
    ui_font_changes(
        settings,
        values,
        os_font,
        FieldRef::TabFont,
        (Key::TabBarFontFace, Key::TabBarFontSize),
    )
}

/// ダイアログのキーワードヘルプフォント値から現在設定との差分 (キー, 値) を算出する(規則はタブフォントと同様)
pub(crate) fn keyword_font_changes(
    settings: &Settings,
    values: &[SettingsValue],
    os_font: &FontChoice,
) -> Vec<(Key, Value)> {
    ui_font_changes(
        settings,
        values,
        os_font,
        FieldRef::KeywordFont,
        (
            Key::AssistKeywordHelpFontFace,
            Key::AssistKeywordHelpFontSize,
        ),
    )
}

/// フォントコントロール `target` の値から名前/サイズキー `keys` の現在設定との差分 (キー, 値) を算出する
fn ui_font_changes(
    settings: &Settings,
    values: &[SettingsValue],
    os_font: &FontChoice,
    target: FieldRef,
    keys: (Key, Key),
) -> Vec<(Key, Value)> {
    let (face_key, size_key) = keys;
    let Some(chosen) = field_refs()
        .iter()
        .zip(values)
        .find_map(|(r, v)| match (r, v) {
            (r, SettingsValue::Font(f)) if *r == target => Some(f.clone()),
            _ => None,
        })
    else {
        return Vec::new();
    };
    if chosen == ui_font_choice(settings, os_font, keys) {
        return Vec::new();
    }
    let mut out = Vec::new();
    // OS フォントそのもの(「既定に戻す」または同一フォント選択)は未指定(名前空・サイズ 0)に戻す
    if chosen == *os_font {
        if !settings.text(face_key).is_empty() {
            out.push((face_key, Value::Text(String::new())));
        }
        if settings.float(size_key) != 0.0 {
            out.push((size_key, Value::Float(0.0)));
        }
        return out;
    }
    // 名前・サイズは、設定が空/0 のまま OS フォント値と一致している場合は書き込まない
    let face_default = settings.text(face_key).trim().is_empty() && chosen.face == os_font.face;
    if !chosen.face.trim().is_empty() && !face_default && settings.text(face_key) != chosen.face {
        out.push((face_key, Value::Text(chosen.face.clone())));
    }
    let size_default = settings.float(size_key) <= 0.0 && chosen.size_pt == os_font.size_pt;
    let size = Value::Float(f64::from(chosen.size_pt));
    if !size_default
        && let Some(size) = item_of(size_key).validate(&size)
        && &size != settings.get(size_key)
    {
        out.push((size_key, size));
    }
    out
}

/// ダイアログ値から現在設定との差分 (キー, 値) を算出する(妥当な値のみ。順序は `field_refs` と同じ)
pub(crate) fn changes_from_values(
    settings: &Settings,
    values: &[SettingsValue],
) -> Vec<(Key, Value)> {
    let mut out: Vec<(Key, Value)> = Vec::new();
    let refs = field_refs();
    for (r, value) in refs.iter().zip(values) {
        match (r, value) {
            (FieldRef::Font, SettingsValue::Font(f)) => {
                out.extend(font_changes(settings, f));
            }
            (FieldRef::Item(key), v) => out.extend(item_change(settings, *key, v)),
            // サブダイアログの値は子コントロールが対応する設定キーごとに展開する
            (FieldRef::WindowPlacement, SettingsValue::Sub(sub)) => {
                for (key, v) in cfg::WINDOW_PLACEMENT_KEYS.iter().zip(sub) {
                    out.extend(item_change(settings, *key, v));
                }
            }
            _ => {}
        }
    }
    out.extend(backup_changes(settings, &refs, values));
    out
}

/// 設定項目 `key` のコントロール値 `v` が現在設定と異なる妥当な値であれば (キー, 値) を返す
fn item_change(settings: &Settings, key: Key, v: &SettingsValue) -> Option<(Key, Value)> {
    let item = item_of(key);
    value_from_field(item.kind, v)
        .and_then(|n| item.validate(&n))
        .filter(|new| new != settings.get(key))
        .map(|new| (key, new))
}

/// バックアップ種別・日時基準・日時要素(コントロールとキーが 1 対 1 でない項目)の変更分を算出する。
/// 詳細設定オン時は種類 `format`・基準ラジオ値を使用。オフ時は種類ラジオから決定(.bak・連番選択時は基準を変更しない)。
/// 日時要素はチェックされた文字を `YMDhms` 順に並べる(全解除や順序違いのみの場合は変更しない)
fn backup_changes(
    settings: &Settings,
    refs: &[FieldRef],
    values: &[SettingsValue],
) -> Vec<(Key, Value)> {
    let value_of = |r: FieldRef| {
        refs.iter()
            .position(|x| *x == r)
            .and_then(|i| values.get(i))
    };
    let choice = |r: FieldRef| match value_of(r) {
        Some(SettingsValue::Choice(i)) => Some(*i),
        _ => None,
    };
    let (Some(kind), Some(SettingsValue::Check(detailed)), Some(base)) = (
        choice(FieldRef::BackupKind),
        value_of(FieldRef::BackupDetailed),
        choice(FieldRef::BackupDateBase),
    ) else {
        return Vec::new();
    };
    let mut out: Vec<(Key, Value)> = Vec::new();
    let mut set = |key: Key, new: &str| {
        if settings.text(key) != new {
            out.push((key, Value::Text(new.to_string())));
        }
    };
    set(
        Key::BackupKind,
        if *detailed {
            cfg::BACKUP_FORMAT
        } else {
            [
                cfg::BACKUP_BAK,
                cfg::BACKUP_NUMBERED,
                cfg::BACKUP_DATE,
                cfg::BACKUP_DATE,
            ][kind.min(3)]
        },
    );
    let date_base = if *detailed {
        Some([cfg::BACKUP_BASE_SAVE, cfg::BACKUP_BASE_MODIFIED][base.min(1)])
    } else {
        match kind {
            2 => Some(cfg::BACKUP_BASE_SAVE),
            3 => Some(cfg::BACKUP_BASE_MODIFIED),
            _ => None,
        }
    };
    if let Some(base) = date_base {
        set(Key::BackupDateBase, base);
    }
    let parts: String = DATE_PARTS
        .chars()
        .filter(|c| {
            matches!(
                value_of(FieldRef::BackupDatePart(*c)),
                Some(SettingsValue::Check(true))
            )
        })
        .collect();
    let current = settings.text(Key::BackupDateParts);
    let same = DATE_PARTS
        .chars()
        .all(|c| current.contains(c) == parts.contains(c));
    if !parts.is_empty() && !same {
        set(Key::BackupDateParts, &parts);
    }
    out
}

/// フォント選択値から現在設定との差分 (キー, 値) を算出する(名前とサイズ。範囲外サイズは無視)
pub(crate) fn font_changes(settings: &Settings, f: &FontChoice) -> Vec<(Key, Value)> {
    let mut out = Vec::new();
    if f.face.trim().is_empty() {
        return out;
    }
    if settings.text(Key::FontFace) != f.face {
        out.push((Key::FontFace, Value::Text(f.face.clone())));
    }
    let size = Value::Float(f64::from(f.size_pt));
    if let Some(size) = item_of(Key::FontSize).validate(&size)
        && &size != settings.get(Key::FontSize)
    {
        out.push((Key::FontSize, size));
    }
    out
}

/// 設定ファイルの `changes` に該当する行だけを更新する(未存在項目はテーブル末尾へ追加、ファイル不在時は新規作成)。
/// 設定未使用(`loc` が None)時は何もしない。書き込み失敗時は (設定ファイルパス, 原因) を返す
pub(crate) fn write_changes(
    store: &dyn FileStore,
    loc: Option<&Location>,
    changes: &[(Key, Value)],
) -> Result<(), (String, String)> {
    write_settings(store, loc, changes, None)
}

/// `write_changes` に加え、ファイル名簡易表示の置換一覧(`names`。既存と同一なら無変更)も同時に書く。
/// `settings.toml` への書き込みは 1 回のみ
pub(crate) fn write_settings(
    store: &dyn FileStore,
    loc: Option<&Location>,
    changes: &[(Key, Value)],
    names: Option<&[cfg::NameRule]>,
) -> Result<(), (String, String)> {
    let Some(loc) = loc else {
        return Ok(());
    };
    let path = loc.settings_path();
    let fail = |reason: String| (path.display().to_string(), reason);
    let current = cfg::read_text(&path).map_err(|e| fail(e.to_string()))?;
    let base = current.unwrap_or_else(cfg::new_file_text);
    let mut text = cfg::edit_text(&base, changes).map_err(|e| fail(format!("{e:?}")))?;
    if let Some(names) = names {
        text = cfg::edit_name_replace(&text, names);
    }
    cfg::save_settings_text(store, loc, &text).map_err(|e| fail(e.to_string()))
}

impl Win {
    /// ツール(T)の「共通設定...」(Ctrl+6)。ダイアログを表示し、OK なら設定を更新・適用する。
    /// モーダルのためイベント処理後に表示する(`Notice::SettingsDialog`)
    pub(crate) fn settings_dialog(&mut self) {
        let first = FIRST_KEYWORD_SET.with(|f| f.borrow_mut().take());
        let source = KeywordSource::new(&self.prefs.types, first.as_deref());
        // OS の UI フォント(タブフォント未指定時の表示に使用)。取得失敗時は本文フォントで代用
        let os_font = self.settings.ui_font().unwrap_or_else(|| FontChoice {
            face: self.prefs.font_family.clone(),
            size_pt: self.prefs.font_size_pt,
        });
        let mut spec = dialog_spec(
            &self.settings_values,
            self.config_loc.is_some(),
            &source,
            &os_font,
        );
        // 追加言語はダイアログを開くたびに言語ファイルフォルダを走査して収集する
        let added = self
            .config_loc
            .as_ref()
            .map_or_else(Vec::new, |loc| cfg::list_languages(&loc.language_dir()));
        let language = language_options(&self.settings_values, &added);
        set_language_options(&mut spec, &language);
        // 正規表現ライブラリの状態 1 行(表示時に 1 度生成。未決定ならここで DLL を読み込む)
        let regex_status = self.regex_lib.borrow_mut().status_text();
        let preview = |values: &[SettingsValue], n: usize| {
            field_preview_text(self.date_time.as_ref(), &regex_status, values, n)
        };
        // ボタン(履歴クリア・設定フォルダ)はダイアログ表示のまま実行するため必要な参照を借用して渡す
        let (history, store, loc) = (&self.history, &*self.file_store, self.config_loc.as_ref());
        let on_button = |action: u32| press_button(action, history, store, loc);
        // インポート・エクスポート用ダイアログ規則と強調キーワード入出力
        let import_export = ImportExport::new(history, loc);
        let exchange = SettingsExchange {
            keywords: keywords::KeywordExchange { store },
            language: LanguageExport { store, loc },
        };
        // キー割り当てページの編集用コピー(OK 時のみ戻して適用する)
        let key_page = KeyPageModel::new(crate::keytable::current().as_ref().clone(), store);
        // カスタムメニューページの編集用コピー(同じく OK 時のみ適用する)
        let menu_page = CustomMenuModel::new(crate::custommenu::current().as_ref().clone(), store);
        // ツールバーページの編集用コピー(同じく OK 時のみ適用する)
        let icons_dir = settings_folder(loc).map(iconfiles::settings_icons_dir);
        let toolbar_page = ToolbarModel::new(
            crate::toolbarset::current().as_ref().clone(),
            store,
            icons_dir,
        );
        // メインメニューページの編集用コピー(同じく OK 時のみ適用する)。
        // メニュー表示コマンド名は同じダイアログで編集中のカスタムメニューから参照する
        let main_menu_page =
            MainMenuModel::new(crate::mainmenu::current().as_ref().clone(), &menu_page);
        // 他検証通過後・保存前にメインメニューの「共通設定」欠落を検証する
        let validate = |values: &[SettingsValue]| {
            validate_values(values).or_else(|| validate_main_menu(&main_menu_page))
        };
        let help = HelpDialog::CommonSettings(Rc::clone(&spec.page));
        let result = manual::with_dialog(help, || {
            self.dlg_settings.show(
                self.owner(),
                &spec,
                &validate,
                &on_button,
                &preview,
                SettingsChecks {
                    row: &check_settings_row,
                    list: &|_, _, _, _| None,
                    sub: &validate_sub_values,
                    key_bindings: Some(&key_page),
                    custom_menus: Some(&menu_page),
                    toolbar: Some(&toolbar_page),
                    main_menu: Some(&main_menu_page),
                    files: Some(&import_export),
                    exchange: Some(&exchange),
                },
            )
        });
        // 編集用コピーからモデルを取り出し、ファイル書き出し用に借用していた `store` を解放する
        // (メインメニュー側はカスタムメニュー側を借用しているため先に取り出す)
        let edited_main_menu = main_menu_page.into_menu();
        let edited_keys = key_page.into_tables();
        let edited_menus = menu_page.into_menus();
        let edited_toolbar = toolbar_page.into_set();
        match result {
            Ok(Some(o)) => match o.action {
                SettingsAction::Ok | SettingsAction::OkAnd(_) => {
                    let mut changes = changes_from_values(&self.settings_values, &o.values);
                    changes.extend(language_change(&self.settings_values, &o.values, &language));
                    changes.extend(tab_font_changes(&self.settings_values, &o.values, &os_font));
                    changes.extend(keyword_font_changes(
                        &self.settings_values,
                        &o.values,
                        &os_font,
                    ));
                    let sets = keyword_sets_of(&o.values);
                    let names = name_rules_of(&o.values);
                    self.commit_settings(&changes, sets.as_deref(), names.as_deref());
                    self.apply_key_tables(edited_keys);
                    self.apply_custom_menus(edited_menus);
                    self.apply_main_menu(edited_main_menu);
                    self.apply_toolbar_set(edited_toolbar);
                    self.reload_icon_files();
                }
                SettingsAction::OpenFile => self.open_settings_file(),
            },
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// ツール(T)の「フォント...」(Ctrl+7)。OS フォントダイアログを出し、選択結果を保存して即時適用する
    pub(crate) fn font_dialog(&mut self) {
        let current = FontChoice {
            face: self.prefs.font_family.clone(),
            size_pt: self.prefs.font_size_pt,
        };
        match self.dlg_font.choose(self.owner(), &current) {
            Ok(Some(chosen)) => {
                let changes = font_changes(&self.settings_values, &chosen);
                self.commit_settings(&changes, None, None);
            }
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 変更項目を設定ファイルへ保存し(設定未使用時は書き込まない)、即時適用する。失敗時は通知する
    /// (設定はこのセッション内のみ反映)。UI 言語変更時は次回起動から反映される旨を通知する。
    /// `sets` は強調キーワードページで編集したセット。変更があれば `settings.toml` 書き込み後に
    /// `types.toml` へ書く(片方の失敗時は通知だけ出してもう一方を適用する)。適用は両書き込み後に 1 回のみ
    fn commit_settings(
        &mut self,
        changes: &[(Key, Value)],
        sets: Option<&[SetEdit]>,
        names: Option<&[cfg::NameRule]>,
    ) {
        let sets = sets.filter(|s| *s != keywords::sets_of(&self.prefs.types).as_slice());
        // 置換ルールは表示時と異なる場合のみ書き込む
        let names = names.filter(|n| *n != self.settings_values.name_replace());
        if changes.is_empty() && sets.is_none() && names.is_none() {
            return;
        }
        let loc = self.config_loc.clone();
        if (!changes.is_empty() || names.is_some())
            && let Err((path, reason)) =
                write_settings(&*self.file_store, loc.as_ref(), changes, names)
        {
            self.notices
                .push(Notice::Error(strings::settings_dialog_save_failed(
                    &path, &reason,
                )));
        }
        let types = match sets {
            Some(sets) => {
                let before = self.prefs.types.clone();
                let edit = |text: &str| keywords::edit_sets_text(text, &before, sets);
                Arc::new(self.types_after(loc.as_ref(), &edit))
            }
            None => self.prefs.types.clone(),
        };
        let mut next = self.settings_values.clone();
        for (key, value) in changes {
            next.set(*key, value);
        }
        if let Some(names) = names {
            next.set_name_replace(names);
        }
        let language_changed = changes.iter().any(|(k, _)| *k == Key::UiLanguage);
        self.settings_values = next.clone();
        self.apply_prefs(Prefs::with_types(&next, types));
        self.settings_changed();
        if language_changed {
            self.notices.push(Notice::Message(
                strings::settings_language_note().to_string(),
            ));
        }
    }

    /// 「設定ファイルを開く」: ファイル未作成なら生成してから開く(現在文書に変更があれば確認)。
    /// 設定未使用(`--no-config`)時は押下不可(ダイアログ上でグレーアウト)
    fn open_settings_file(&mut self) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        let path: PathBuf = loc.settings_path();
        if !path.exists()
            && let Err(e) = cfg::save_settings_text(&*self.file_store, &loc, &cfg::new_file_text())
        {
            self.notices
                .push(Notice::Error(strings::settings_create_failed(
                    &path.display().to_string(),
                    &e.to_string(),
                )));
            return;
        }
        self.notices
            .push(Notice::Open(OpenTarget::File(OpenRequest::new(
                path,
                OpenMode::Code(CharCode::Utf8),
            ))));
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/settings_ui/tests.rs"]
pub(crate) mod tests;
