//! 共通設定『ツールバー』ページの編集用モデル。並び編集の規則は `toolbarset`、種別と機能一覧はキー割り当てページと同じ。
//! UI コンポーネントはコマンドを知らない。機能は現在種別での一覧番号、要素は並び一覧の番号、表示は文字列とアイコンで受け渡す。

use std::cell::RefCell;
use std::path::PathBuf;

use reppuu_config::{Id, tr};
use reppuu_platform::{FileStore, ToolbarButton, ToolbarPageModel, ToolbarRow};

use crate::cmdnames::{row_label, row_of_command};
use crate::iconfiles;
use crate::keymap::AppCommand;
use crate::keypage::KeyPage;
use crate::keytable::KeyTarget;
use crate::settings_ui::open_created_folder;
use crate::toolbarset::{ToolbarEdit, ToolbarEntry, ToolbarSet};

/// UI 側のトレイト実装(`ToolbarPageModel`)。インターフェースが `&self` のため、編集用コピーを `RefCell` で保持する
pub(crate) struct ToolbarModel<'a> {
    set: RefCell<ToolbarSet>,
    store: &'a dyn FileStore,
    /// アイコンを置くフォルダー(設定を使わないときは None)
    icons_dir: Option<PathBuf>,
}

impl<'a> ToolbarModel<'a> {
    pub(crate) fn new(
        set: ToolbarSet,
        store: &'a dyn FileStore,
        icons_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            set: RefCell::new(set),
            store,
            icons_dir,
        }
    }

    /// 編集後のコピーを取り出す(借用を終える)
    pub(crate) fn into_set(self) -> ToolbarSet {
        self.set.into_inner()
    }
}

/// ボタンに当たる編集の操作。挿入・追加で機能を選んでいないときは None
fn edit_of(button: ToolbarButton, category: usize, function: Option<usize>) -> Option<ToolbarEdit> {
    let command = || KeyPage::function_commands(category).get(function?).copied();
    Some(match button {
        ToolbarButton::Insert => ToolbarEdit::Insert(command()?),
        ToolbarButton::Append => ToolbarEdit::Append(command()?),
        ToolbarButton::Separator => ToolbarEdit::Separator,
        ToolbarButton::Break => ToolbarEdit::Break,
        ToolbarButton::Delete => ToolbarEdit::Delete,
        ToolbarButton::Up => ToolbarEdit::Up,
        ToolbarButton::Down => ToolbarEdit::Down,
    })
}

/// コマンドの行(表示名とアイコン)
fn command_row(cmd: AppCommand) -> ToolbarRow {
    let label = row_of_command(cmd).map(row_label).unwrap_or_default();
    (label, iconfiles::menu_icon(cmd))
}

/// 並びの 1 行(表示名とアイコン。コマンド以外はアイコン無し)
fn entry_row(entry: ToolbarEntry) -> ToolbarRow {
    let fixed = |id: Id| (tr(id).to_string(), None);
    match entry {
        ToolbarEntry::Command(cmd) => command_row(cmd),
        ToolbarEntry::Separator => fixed(Id::MenuItemSeparator),
        ToolbarEntry::Break => fixed(Id::ToolbarItemBreak),
        ToolbarEntry::SearchBox => fixed(Id::ToolbarItemSearchBox),
    }
}

impl ToolbarPageModel for ToolbarModel<'_> {
    fn categories(&self) -> Vec<String> {
        KeyPage::category_labels(KeyTarget::Text)
    }

    fn functions(&self, category: usize) -> Vec<ToolbarRow> {
        KeyPage::function_commands(category)
            .into_iter()
            .map(command_row)
            .collect()
    }

    fn items(&self) -> Vec<ToolbarRow> {
        self.set
            .borrow()
            .entries()
            .iter()
            .map(|&e| entry_row(e))
            .collect()
    }

    fn can_press(
        &self,
        button: ToolbarButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool {
        edit_of(button, category, function).is_some_and(|e| self.set.borrow().can_edit(e, item))
    }

    fn press(
        &self,
        button: ToolbarButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>> {
        let edit = edit_of(button, category, function)?;
        self.set.borrow_mut().edit(edit, item)
    }

    fn reset(&self) {
        *self.set.borrow_mut() = ToolbarSet::defaults();
    }

    fn can_open_icons(&self) -> bool {
        self.icons_dir.is_some()
    }

    fn open_icons(&self) -> Option<String> {
        open_created_folder(self.store, self.icons_dir.as_deref()?)
    }
}
