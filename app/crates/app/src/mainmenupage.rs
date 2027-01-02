//! 共通設定『メインメニュー』ページの状態モデル。ツリーの編集・検証ロジックは `mainmenu`、
//! 種別と機能の一覧はキー割り当てページのもの(表形式表示を除く)の末尾に「一覧」を追加したものを使う。
//! UI コンポーネントはコマンド型を知らず、機能は種別内インデックス、ツリー要素は先頭からのインデックス、表示は文字列でやり取りする。

use std::cell::RefCell;
use std::path::Path;

use reppuu_config::{
    Id, has_main_menu_table, main_menu_file_text, parse_main_menu_file, read_text, tr, trf,
    write_atomic,
};
use reppuu_platform::{MainMenuButton, MainMenuPageModel, MainMenuRow, strip_accelerator};

use crate::cmdnames::{row_label, row_of_command};
use crate::custommenu::{AccessKey, CustomMenus};
use crate::importexport::file_name_of;
use crate::keypage::KeyPage;
use crate::keytable::KeyTarget;
use crate::mainmenu::{HeadingKind, MainMenu, Node, TreeEdit, check_message, clean_name};
use crate::menupage::CustomMenuModel;
use crate::recent::{SLOT_RECENT_FILES, SLOT_RECENT_FOLDERS};
use crate::winlist::SLOT_WINDOWS;

/// 「一覧」の種別の機能: 中身を実行時に作る一覧の見出し(並びは一覧に出す順)
const LIST_HEADINGS: [(Id, reppuu_platform::DynamicSlot); 3] = [
    (Id::MenuRecentFiles, SLOT_RECENT_FILES),
    (Id::MenuRecentFolders, SLOT_RECENT_FOLDERS),
    (Id::MenuWindowListSub, SLOT_WINDOWS),
];

/// ページコンポーネントが呼び出すインターフェース(`MainMenuPageModel`)。
/// トレイトメソッドが `&self` のため、編集用ツリーは `RefCell` で包む
pub(crate) struct MainMenuModel<'a> {
    menu: RefCell<MainMenu>,
    /// 同じダイアログで編集中のカスタムメニュー(メニューを出すコマンドの名前に使う)
    custom: &'a CustomMenuModel<'a>,
}

impl<'a> MainMenuModel<'a> {
    /// `menu` を複製して初期化する。ツリーはすべて閉じた状態から始める
    pub(crate) fn new(mut menu: MainMenu, custom: &'a CustomMenuModel<'a>) -> Self {
        let closed = vec![false; menu.elements().len()];
        menu.set_open(&closed);
        Self {
            menu: RefCell::new(menu),
            custom,
        }
    }

    /// 編集済みのツリーを取り出す(借用を終了する)
    pub(crate) fn into_menu(self) -> MainMenu {
        self.menu.into_inner()
    }

    /// ツリー内のどこにも「共通設定」が無いか
    pub(crate) fn lacks_settings(&self) -> bool {
        !self.menu.borrow().has_settings()
    }
}

/// 種別の一覧の「一覧」の番号(コマンドの種別の後ろ)
fn lists_category() -> usize {
    KeyPage::category_labels(KeyTarget::Text).len()
}

/// 機能の一覧の `index` 番目を、木に入れる要素にする
fn node_of(category: usize, index: usize) -> Option<Node> {
    if category == lists_category() {
        let (label, slot) = *LIST_HEADINGS.get(index)?;
        return Some(Node::Heading {
            kind: HeadingKind::List(label, slot),
            name: String::new(),
            key: AccessKey::Default,
        });
    }
    Some(Node::Command {
        cmd: *KeyPage::function_commands(category).get(index)?,
        key: AccessKey::Default,
    })
}

/// ボタンに当たる編集の操作。挿入・追加で機能を選んでいないときは None
fn edit_of(button: MainMenuButton, category: usize, function: Option<usize>) -> Option<TreeEdit> {
    let node = || node_of(category, function?);
    Some(match button {
        MainMenuButton::InsertBefore => TreeEdit::InsertBefore(node()?),
        MainMenuButton::InsertAfter => TreeEdit::InsertAfter(node()?),
        MainMenuButton::Append => TreeEdit::Append(node()?),
        MainMenuButton::Separator => TreeEdit::Separator,
        MainMenuButton::Submenu => TreeEdit::Submenu,
        MainMenuButton::Delete => TreeEdit::Delete,
        MainMenuButton::Up => TreeEdit::Up,
        MainMenuButton::Down => TreeEdit::Down,
        MainMenuButton::LevelUp => TreeEdit::LevelUp,
        MainMenuButton::LevelDown => TreeEdit::LevelDown,
        MainMenuButton::Clear => TreeEdit::Clear,
    })
}

impl MainMenuModel<'_> {
    /// ツリーの 1 行表示文字列: 「文言(アクセスキー)」(アクセスキーなしなら文言のみ)。区切り線は固定文字列
    fn text_of(menu: &MainMenu, menus: &CustomMenus, item: usize) -> String {
        let Some(element) = menu.elements().get(item) else {
            return String::new();
        };
        if element.node == Node::Separator {
            return tr(Id::MenuItemSeparator).to_string();
        }
        let name = element.node.display_name(menus);
        match element.node.access_key() {
            Some(key) => format!("{name}({})", key.to_uppercase()),
            None => name,
        }
    }
}

impl MainMenuPageModel for MainMenuModel<'_> {
    fn categories(&self) -> Vec<String> {
        let mut labels = KeyPage::category_labels(KeyTarget::Text);
        labels.push(tr(Id::MainMenuCategoryLists).to_string());
        labels
    }

    fn functions(&self, category: usize) -> Vec<String> {
        if category == lists_category() {
            return LIST_HEADINGS
                .iter()
                .map(|(label, _)| strip_accelerator(tr(*label)))
                .collect();
        }
        KeyPage::function_commands(category)
            .into_iter()
            .filter_map(|cmd| row_of_command(cmd).map(row_label))
            .collect()
    }

    fn rows(&self) -> Vec<MainMenuRow> {
        let menu = self.menu.borrow();
        let menus = self.custom.edited_menus();
        menu.elements()
            .iter()
            .enumerate()
            .map(|(i, element)| MainMenuRow {
                depth: element.depth,
                text: Self::text_of(&menu, &menus, i),
                open: element.open,
            })
            .collect()
    }

    fn row_text(&self, item: usize) -> String {
        Self::text_of(&self.menu.borrow(), &self.custom.edited_menus(), item)
    }

    fn set_open(&self, open: &[bool]) {
        self.menu.borrow_mut().set_open(open);
    }

    fn name(&self, item: usize) -> Option<String> {
        let menu = self.menu.borrow();
        let node = &menu.elements().get(item)?.node;
        matches!(node, Node::Heading { .. }).then(|| node.display_name(&self.custom.edited_menus()))
    }

    fn set_name(&self, item: usize, text: &str, before: &str) {
        let mut menu = self.menu.borrow_mut();
        let user = matches!(
            menu.elements().get(item).map(|e| &e.node),
            Some(Node::Heading {
                kind: HeadingKind::User,
                ..
            })
        );
        let text = if user && clean_name(text).is_empty() {
            before
        } else {
            text
        };
        menu.set_name(item, text);
    }

    fn name_max(&self) -> usize {
        crate::custommenu::NAME_MAX_CHARS
    }

    fn filter_name(&self, text: &str) -> String {
        clean_name(text)
    }

    fn access_key(&self, item: usize) -> Option<String> {
        let menu = self.menu.borrow();
        let node = &menu.elements().get(item)?.node;
        (*node != Node::Separator).then(|| {
            node.access_key()
                .map(|key| key.to_uppercase().collect())
                .unwrap_or_default()
        })
    }

    fn set_access_key(&self, item: usize, key: &str) {
        self.menu.borrow_mut().set_access_key(item, key);
    }

    fn can_press(
        &self,
        button: MainMenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool {
        edit_of(button, category, function)
            .is_some_and(|edit| self.menu.borrow().can_edit(&edit, item))
    }

    fn press(
        &self,
        button: MainMenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>> {
        let edit = edit_of(button, category, function)?;
        self.menu.borrow_mut().edit(&edit, item)
    }

    fn delete_question(&self, item: usize) -> Option<String> {
        let menu = self.menu.borrow();
        let node = &menu.elements().get(item)?.node;
        let has_contents = matches!(node, Node::Heading { .. }) && menu.end_of(item) > item + 1;
        has_contents.then(|| {
            let name = node.display_name(&self.custom.edited_menus());
            trf(Id::MainMenuDeleteConfirm, &[&name])
        })
    }

    fn reset(&self) {
        *self.menu.borrow_mut() = MainMenu::defaults();
    }

    fn check(&self) -> String {
        check_message(&self.menu.borrow().check(&self.custom.edited_menus()))
    }

    fn import(&self, path: &Path) -> Option<String> {
        match read_menu(path) {
            Ok(menu) => {
                *self.menu.borrow_mut() = menu;
                None
            }
            Err(message) => Some(message),
        }
    }

    fn export(&self, path: &Path) -> Option<String> {
        let text = main_menu_file_text(self.menu.borrow().file_items().as_deref());
        write_atomic(self.custom.store(), path, text.as_bytes())
            .err()
            .map(|e| {
                trf(
                    Id::MainMenuExportWriteFailed,
                    &[&path.display().to_string(), &e.to_string()],
                )
            })
    }
}

/// メインメニューファイルを読み込んでツリーを構築する。読めない場合や `[menu]` テーブルがない場合はエラー通知を返す
fn read_menu(path: &Path) -> Result<MainMenu, String> {
    let shown = path.display().to_string();
    let text = match read_text(path) {
        Ok(Some(text)) => text,
        Ok(None) => return Err(trf(Id::FileMissingNotice, &[&shown])),
        Err(e) => {
            return Err(trf(Id::MainMenuImportReadFailed, &[&shown, &e.to_string()]));
        }
    };
    if !has_main_menu_table(&text) {
        return Err(trf(Id::MainMenuImportNoSection, &[&file_name_of(path)]));
    }
    Ok(MainMenu::from_items(parse_main_menu_file(&text).as_deref()))
}

#[cfg(test)]
#[path = "../../../test/app/unit/mainmenupage/tests.rs"]
mod tests;
