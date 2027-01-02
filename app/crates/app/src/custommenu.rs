//! カスタムメニュー: 26 個のメニュー(右クリック・表の右クリック・タブ・メニュー 1〜23)の表と、
//! 設定ファイル(`menus.toml`)との読み書き、出す項目の作り方。
//!
//! 1 つのメニューは、名前(空なら既定の名前)・「サブメニューとして出す」・項目の並び(48 個まで)。
//! 項目は、名前の表のコマンド(アクセスキーは既定・無し・1 文字)か区切り。

use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use reppuu_config::{Id, MENU_TABLE_NAMES, MenuFileEntries, MenuFileTable, tr, trf};
use reppuu_platform::{MenuMark, PopupItem, strip_accelerator};

use crate::cmdnames::{row_id, row_label, row_of_command, row_of_id};
use crate::iconfiles;
use crate::keymap::{AppCommand, USER_MENU_COUNT};
use crate::keytable::shortcut_label;
use crate::menu::{
    MenuFacts, access_key_label, command_label, command_state, default_menu_items, main_menu_label,
};

/// メニューの数
pub(crate) const MENU_COUNT: usize = MENU_TABLE_NAMES.len();
/// 右クリック・表の右クリック・タブ・メニュー 1 の番号
pub(crate) const MENU_CONTEXT: usize = 0;
pub(crate) const MENU_TABLE_CONTEXT: usize = 1;
pub(crate) const MENU_TAB: usize = 2;
pub(crate) const MENU_USER_FIRST: usize = 3;
/// 1 つのメニューの項目の数の上限(区切りを含む)
pub(crate) const ITEMS_MAX: usize = 48;
/// メニューの名前の文字数の上限
pub(crate) const NAME_MAX_CHARS: usize = 32;
/// 下の階層の深さの上限
pub(crate) const SUBMENU_DEPTH_MAX: usize = 2;

/// 設定ファイルの項目の書き方: 区切り、識別名とアクセスキーの区切り
pub(crate) const SEPARATOR_TEXT: &str = "-";
const ACCESS_SEPARATOR: char = '|';

/// 項目のアクセスキー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessKey {
    /// 既定(メニューの文言のアクセスキー。無ければ無し)
    Default,
    /// 無し
    None,
    /// この文字
    Char(char),
}

/// メニューの項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Separator,
    Command { cmd: AppCommand, key: AccessKey },
}

impl MenuItem {
    /// アクセスキーが既定のコマンドの項目
    pub(crate) const fn command(cmd: AppCommand) -> Self {
        MenuItem::Command {
            cmd,
            key: AccessKey::Default,
        }
    }
}

/// 1 つのメニュー
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomMenu {
    /// 名前(空なら既定の名前)
    pub name: String,
    /// ほかのメニューの項目から出すとき、下の階層として出す
    pub submenu: bool,
    pub items: Vec<MenuItem>,
}

/// 26 個のメニュー
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomMenus {
    pub menus: Vec<CustomMenu>,
}

/// メニュー名に使えるよう文字数上限で切り詰める
pub(crate) fn clip_name(name: &str) -> String {
    name.chars().take(NAME_MAX_CHARS).collect()
}

/// アクセスキーに使える文字か(空白・制御文字・`&`・項目の書き方の区切り以外)
pub(crate) fn valid_access_key(c: char) -> bool {
    !c.is_control() && !c.is_whitespace() && c != '&' && c != ACCESS_SEPARATOR
}

/// メニュー `index` の既定の名前
pub(crate) fn default_name(index: usize) -> String {
    match index {
        MENU_CONTEXT => tr(Id::CmdNameContextMenu).to_string(),
        MENU_TABLE_CONTEXT => tr(Id::MenuNameTableContext).to_string(),
        MENU_TAB => tr(Id::CmdNameTabMenu).to_string(),
        n => trf(
            Id::CmdNameUserMenu,
            &[&(n - MENU_USER_FIRST + 1).to_string()],
        ),
    }
}

/// コマンドが出すメニューの番号(メニューを出すコマンドでなければ None)
pub(crate) fn menu_of_command(cmd: AppCommand) -> Option<usize> {
    match cmd {
        AppCommand::ContextMenu => Some(MENU_CONTEXT),
        AppCommand::TabMenu => Some(MENU_TAB),
        AppCommand::UserMenu(n) if (1..=USER_MENU_COUNT).contains(&n) => {
            Some(MENU_USER_FIRST + usize::from(n) - 1)
        }
        _ => None,
    }
}

impl CustomMenus {
    /// 既定の表
    pub(crate) fn defaults() -> Self {
        let menus = (0..MENU_COUNT)
            .map(|index| CustomMenu {
                name: String::new(),
                submenu: false,
                items: default_menu_items(index)
                    .into_iter()
                    .map(|item| match item {
                        Some((_, cmd)) => MenuItem::command(cmd),
                        None => MenuItem::Separator,
                    })
                    .collect(),
            })
            .collect();
        CustomMenus { menus }
    }

    /// メニュー `index` の名前(空なら既定の名前)
    pub(crate) fn title(&self, index: usize) -> String {
        match self.menus.get(index) {
            Some(menu) if !menu.name.is_empty() => menu.name.clone(),
            _ => default_name(index),
        }
    }

    /// 既定のテーブルにカスタムメニューファイルの内容を適用する。
    /// 無効な項目・49 個目以降の項目・未知のテーブルは無視する。
    /// テーブル内に省略された項目(`name`・`submenu`・`items`)は既定値を維持する
    pub(crate) fn with_file(entries: &MenuFileEntries) -> Self {
        let mut menus = Self::defaults();
        for table in &entries.tables {
            let Some(index) = MENU_TABLE_NAMES.iter().position(|n| *n == table.table) else {
                continue;
            };
            let menu = &mut menus.menus[index];
            if let Some(name) = &table.name {
                menu.name = clip_name(name);
            }
            if let Some(submenu) = table.submenu {
                menu.submenu = submenu;
            }
            if let Some(items) = &table.items {
                menu.items = items
                    .iter()
                    .filter_map(|text| parse_item(text))
                    .take(ITEMS_MAX)
                    .collect();
            }
        }
        menus
    }

    /// 既定のテーブル `defaults` と異なるメニューのみを、ファイル書き出し用のテーブル配列として返す(各メニュー 3 項目とも出力)。
    /// 並び順はテーブル名の順。コマンド名表に行が無いコマンドの項目は出力しない
    pub(crate) fn file_entries(&self, defaults: &CustomMenus) -> MenuFileEntries {
        let tables = self
            .menus
            .iter()
            .zip(&defaults.menus)
            .zip(MENU_TABLE_NAMES)
            .filter(|((menu, default), _)| menu != default)
            .map(|((menu, _), table)| MenuFileTable {
                table: table.to_string(),
                name: Some(menu.name.clone()),
                submenu: Some(menu.submenu),
                items: Some(menu.items.iter().filter_map(item_text).collect()),
            })
            .collect();
        MenuFileEntries {
            tables,
            sections: true,
        }
    }
}

/// 書き方の文字列を、前の部分とアクセスキー(`"前"`・`"前|X"`・`"前|"`)に分ける。アクセスキーが読めなければ None
pub(crate) fn split_access(text: &str) -> Option<(&str, AccessKey)> {
    match text.split_once(ACCESS_SEPARATOR) {
        None => Some((text, AccessKey::Default)),
        Some((head, "")) => Some((head, AccessKey::None)),
        Some((head, rest)) => {
            let mut chars = rest.chars();
            let c = chars.next().filter(|c| valid_access_key(*c))?;
            if chars.next().is_some() {
                return None;
            }
            Some((head, AccessKey::Char(c)))
        }
    }
}

/// 書き方の、アクセスキーの部分(既定なら空)
pub(crate) fn access_suffix(key: AccessKey) -> String {
    match key {
        AccessKey::Default => String::new(),
        AccessKey::None => ACCESS_SEPARATOR.to_string(),
        AccessKey::Char(c) => format!("{ACCESS_SEPARATOR}{c}"),
    }
}

/// アクセスキーの欄の文字列から、アクセスキーを作る。空は「無し」、使える 1 文字はその文字。
/// 使えない文字・2 文字以上は None
pub(crate) fn access_key_from_text(text: &str) -> Option<AccessKey> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (None, _) => Some(AccessKey::None),
        (Some(c), None) if valid_access_key(c) => Some(AccessKey::Char(c)),
        _ => None,
    }
}

/// 項目の書き方(`"識別名"`・`"識別名|X"`・`"識別名|"`・`"-"`)から項目を作る。読めなければ None
pub(crate) fn parse_item(text: &str) -> Option<MenuItem> {
    if text == SEPARATOR_TEXT {
        return Some(MenuItem::Separator);
    }
    let (id, key) = split_access(text)?;
    Some(MenuItem::Command {
        cmd: row_of_id(id).filter(|row| row.assignable())?.command,
        key,
    })
}

/// 項目の書き方。名前の表に行の無いコマンドは None
pub(crate) fn item_text(item: &MenuItem) -> Option<String> {
    match item {
        MenuItem::Separator => Some(SEPARATOR_TEXT.to_string()),
        MenuItem::Command { cmd, key } => {
            let id = row_id(row_of_command(*cmd)?);
            Some(format!("{id}{}", access_suffix(*key)))
        }
    }
}

/// プロセス全体で共有する既定のテーブル(初回使用時に構築し、以後不変)
static DEFAULTS: OnceLock<Arc<CustomMenus>> = OnceLock::new();

/// 既定のテーブル
pub(crate) fn default_menus() -> &'static Arc<CustomMenus> {
    DEFAULTS.get_or_init(|| Arc::new(CustomMenus::defaults()))
}

/// プロセス全体で共有する現在のテーブル(初回使用時に既定のテーブルで初期化)
static CURRENT: RwLock<Option<Arc<CustomMenus>>> = RwLock::new(None);

/// 現在のテーブル
pub(crate) fn current() -> Arc<CustomMenus> {
    if let Some(menus) = CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return Arc::clone(menus);
    }
    let mut slot = CURRENT.write().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(slot.get_or_insert_with(|| Arc::clone(default_menus())))
}

/// 現在のテーブルを差し替える
pub(crate) fn set_current(menus: CustomMenus) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(menus));
}

/// 指定した設定場所のカスタムメニューファイルを既定のテーブルに適用して返す
pub(crate) fn menus_at(loc: &reppuu_config::Location) -> CustomMenus {
    CustomMenus::with_file(&reppuu_config::load_menus(loc))
}

// ---- 出す項目 ----

/// 文言の中の `&` を、そのまま出す形(`&&`)にする
fn escape_ampersand(text: &str) -> String {
    text.replace('&', "&&")
}

/// コマンド `cmd` のアクセスキー記号を含む元の文言を返す。
/// `index` のメニュー(メインメニューなら None)の既定項目にある同一コマンドの文言を先に探し、
/// 無ければメインメニューの文言を参照する(`f` があれば現在の状態に応じた差し替えを適用する)。
/// どちらにも無ければ None
fn raw_label(index: Option<usize>, cmd: AppCommand, f: Option<&MenuFacts>) -> Option<String> {
    index
        .map(default_menu_items)
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .find(|(_, c)| *c == cmd)
        .map(|(id, _)| tr(id).to_string())
        .or_else(|| match f {
            Some(f) => main_menu_label(cmd, f),
            None => command_label(cmd).map(str::to_string),
        })
}

/// 項目文言からアクセスキーの印を除いたもの。元の文言が無ければ表示名(メニューを出すコマンドは、そのメニュー名)
pub(crate) fn base_label(menus: &CustomMenus, cmd: AppCommand, raw: Option<&str>) -> String {
    match raw {
        Some(raw) => strip_accelerator(raw),
        None => match menu_of_command(cmd) {
            Some(target) => menus.title(target),
            None => row_of_command(cmd).map(row_label).unwrap_or_default(),
        },
    }
}

/// 効いているアクセスキーの文字。`key` が既定なら、元の文言 `raw` のアクセスキー
pub(crate) fn effective_key(key: AccessKey, raw: Option<&str>) -> Option<char> {
    match key {
        AccessKey::Default => raw.and_then(accelerator_of),
        AccessKey::None => None,
        AccessKey::Char(c) => Some(c),
    }
}

/// アクセスキーの印の無い文言 `base` に、アクセスキー `key` を付けた、メニューに出す文言。
/// `base` の中の `&` は、そのままの文字として出る。出し方は `access_key_label`(`parentheses`)
pub(crate) fn label_with_key(base: &str, key: Option<char>, parentheses: bool) -> String {
    match key {
        Some(c) => access_key_label(&format!("{}(&{c})", escape_ampersand(base)), parentheses),
        None => escape_ampersand(base),
    }
}

/// 文言のアクセスキーの文字(`&X` の `X`。`&&` は数えない。「(&X)」の形も同じ)
fn accelerator_of(label: &str) -> Option<char> {
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => {}
                Some(key) => return Some(key),
                None => return None,
            }
        }
    }
    None
}

/// ページの項目一覧の 1 行を表す `(文言, アクセスキー)`。
/// 文言にはアクセスキー記号を含めず、有効なアクセスキーは大文字で返す(無ければ空)。
/// 区切り線は文言のみを返し、アクセスキーは空とする
pub(crate) fn item_row(menus: &CustomMenus, index: usize, item: &MenuItem) -> (String, String) {
    match item {
        MenuItem::Separator => (tr(Id::MenuItemSeparator).to_string(), String::new()),
        MenuItem::Command { cmd, key } => {
            let raw = raw_label(Some(index), *cmd, None);
            let text = base_label(menus, *cmd, raw.as_deref());
            let key = effective_key(*key, raw.as_deref());
            // 出すときだけ大文字にする(持っている値とメニューの文言は変えない)
            let shown = key.map(|c| c.to_uppercase().collect()).unwrap_or_default();
            (text, shown)
        }
    }
}

/// コマンド `cmd` の項目文言を返す。元の文言は次の優先順で決定する:
/// 1. `index` のメニュー(メインメニューなら None)の既定項目にある同一コマンドの文言
/// 2. メインメニューの文言(`f` があれば現在の状態に応じた差し替えを適用)
/// 3. コマンド表示名(メニューを開くコマンドはそのメニュー名)
///
/// アクセスキーは `key` に従い、既定の場合は元の文言から引き継ぐ(表示名からは付かない)。
/// 表記は設定「アクセスキーを必ず( )付で表示」(`parentheses`)に従う
pub(crate) fn item_label(
    menus: &CustomMenus,
    index: Option<usize>,
    cmd: AppCommand,
    key: AccessKey,
    f: Option<&MenuFacts>,
    parentheses: bool,
) -> String {
    let raw = raw_label(index, cmd, f);
    match (key, raw) {
        (AccessKey::Default, Some(raw)) => access_key_label(&raw, parentheses),
        (key, raw) => label_with_key(
            &base_label(menus, cmd, raw.as_deref()),
            effective_key(key, None),
            parentheses,
        ),
    }
}

/// `cmd` の項目をサブメニューとして展開する際のメニュー番号を返す。
/// `path` はここまでに開いたカスタムメニューの番号(循環参照は通常項目に落とす)、
/// `level` は現在の階層(メニューバー配下・ポップアップ最上位が 1)
pub(crate) fn nested_menu(
    menus: &CustomMenus,
    cmd: AppCommand,
    path: &[usize],
    level: usize,
) -> Option<usize> {
    menu_of_command(cmd).filter(|target| {
        menus.menus.get(*target).is_some_and(|m| m.submenu)
            && !path.contains(target)
            && level <= SUBMENU_DEPTH_MAX
    })
}

/// メニュー `index` から、ポップアップメニュー項目と、その添字(`popup_flatten` の順)に対応するコマンド配列を作る
/// (区切り線・サブメニューを開く項目は None)。他メニューを開く項目は、対象メニューの「サブメニューとして出す」が
/// 有効ならサブメニューとして展開する(最大 2 段。循環参照や 3 段目以降は通常項目)。
/// 項目が空なら空を返す。`icons` が true ならアイコンのあるコマンドにアイコンを付ける
pub(crate) fn popup(
    menus: &CustomMenus,
    index: usize,
    f: &MenuFacts,
    icons: bool,
) -> (Vec<PopupItem>, Vec<Option<AppCommand>>) {
    let mut commands = Vec::new();
    let mut path = Vec::new();
    let items = build(menus, index, f, icons, &mut path, &mut commands);
    (items, commands)
}

/// メニュー `index` の項目を構築する。`path` はここまでに開いたメニュー番号(循環参照の検出用)。
/// コマンドは深さ優先の順で `commands` に追加する
fn build(
    menus: &CustomMenus,
    index: usize,
    f: &MenuFacts,
    icons: bool,
    path: &mut Vec<usize>,
    commands: &mut Vec<Option<AppCommand>>,
) -> Vec<PopupItem> {
    let Some(menu) = menus.menus.get(index) else {
        return Vec::new();
    };
    path.push(index);
    let mut items = Vec::with_capacity(menu.items.len());
    for item in &menu.items {
        match item {
            MenuItem::Separator => {
                items.push(PopupItem::separator());
                commands.push(None);
            }
            MenuItem::Command { cmd, key } => {
                let label = item_label(
                    menus,
                    Some(index),
                    *cmd,
                    *key,
                    Some(f),
                    f.access_parentheses,
                );
                if let Some(target) = nested_menu(menus, *cmd, path, path.len()) {
                    commands.push(None);
                    let children = build(menus, target, f, icons, path, commands);
                    items.push(PopupItem::submenu(label, children));
                    continue;
                }
                let state = command_state(*cmd, f);
                let text = match shortcut_label(*cmd) {
                    Some(shortcut) => format!("{label}\t{shortcut}"),
                    None => label,
                };
                items.push(
                    PopupItem::new(text, state.mark != MenuMark::None)
                        .enabled(state.enabled)
                        .icon(icons.then(|| iconfiles::menu_icon(*cmd)).flatten()),
                );
                commands.push(Some(*cmd));
            }
        }
    }
    path.pop();
    items
}

#[cfg(test)]
#[path = "../../../test/app/unit/custommenu/tests.rs"]
mod tests;
