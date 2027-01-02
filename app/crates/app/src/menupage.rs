//! 共通設定『カスタムメニュー』ページの状態モデル。メニュー名・サブメニュー・項目の編集、種別と機能の一覧、
//! インポート・エクスポートを扱う。UI コンポーネントはメニューテーブルやコマンド型を知らず、
//! メニューは番号、機能は現在種別での一覧インデックス、項目は項目一覧インデックス、表示は文字列でやり取りする。

use std::cell::RefCell;
use std::path::Path;

use reppuu_config::{Id, menu_file_text, parse_menu_file, read_text, trf, write_atomic};
use reppuu_platform::{CustomMenusModel, FileStore, MenuButton};

use crate::custommenu::{
    AccessKey, CustomMenus, ITEMS_MAX, MENU_COUNT, MenuItem, NAME_MAX_CHARS, access_key_from_text,
    clip_name, default_menus, item_row,
};
use crate::importexport::file_name_of;
use crate::keypage::KeyPage;
use crate::keytable::KeyTarget;
use crate::listedit::{insert_item, move_item, remove_item};

/// ページ内で編集中のカスタムメニューの複製
pub(crate) struct CustomMenuPage {
    menus: CustomMenus,
}

impl CustomMenuPage {
    pub(crate) fn new(menus: CustomMenus) -> Self {
        Self { menus }
    }

    /// 編集済みのメニューを取り出す
    pub(crate) fn into_menus(self) -> CustomMenus {
        self.menus
    }

    /// ボタンが使えるか。挿入・追加は機能を選んでいて項目が上限未満のとき、区切りの挿入は項目が上限未満のとき、
    /// 削除は項目を選んでいるとき、上へ・下へは選んだ項目が先頭・末尾でないとき
    pub(crate) fn can_press(
        &self,
        menu: usize,
        button: MenuButton,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool {
        let Some(len) = self.menus.menus.get(menu).map(|m| m.items.len()) else {
            return false;
        };
        let selected = item.filter(|&i| i < len);
        match button {
            MenuButton::Insert | MenuButton::Append => function.is_some() && len < ITEMS_MAX,
            MenuButton::Separator => len < ITEMS_MAX,
            MenuButton::Delete => selected.is_some(),
            MenuButton::Up => selected.is_some_and(|i| i > 0),
            MenuButton::Down => selected.is_some_and(|i| i + 1 < len),
        }
    }

    /// ボタンを押す。戻りは、操作のあとに選ぶ項目(外側の None は、操作できなかった)。
    /// 挿入・追加は入れた項目、区切りの挿入は入れた区切り、削除は同じ番号(無ければ 1 つ前。空になれば選ばない)、
    /// 上へ・下へは動かした項目
    pub(crate) fn press(
        &mut self,
        menu: usize,
        button: MenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>> {
        if !self.can_press(menu, button, function, item) {
            return None;
        }
        let items = &mut self.menus.menus.get_mut(menu)?.items;
        match button {
            MenuButton::Insert | MenuButton::Append => {
                let cmd = *KeyPage::function_commands(category).get(function?)?;
                let before = item.filter(|_| button == MenuButton::Insert);
                Some(Some(insert_item(items, before, MenuItem::command(cmd))))
            }
            MenuButton::Separator => Some(Some(insert_item(items, item, MenuItem::Separator))),
            MenuButton::Delete => Some(remove_item(items, item?)),
            MenuButton::Up => Some(Some(move_item(items, item?, true))),
            MenuButton::Down => Some(Some(move_item(items, item?, false))),
        }
    }

    /// 選んだ項目のアクセスキーを決める。空は「無し」、使える 1 文字はその文字。使えない文字・2 文字以上は変えない
    pub(crate) fn set_access_key(&mut self, menu: usize, item: usize, text: &str) {
        let Some(MenuItem::Command { key, .. }) = self
            .menus
            .menus
            .get_mut(menu)
            .and_then(|m| m.items.get_mut(item))
        else {
            return;
        };
        let new: Option<AccessKey> = access_key_from_text(text);
        if let Some(new) = new {
            *key = new;
        }
    }

    /// 選んだメニューだけを既定に戻す
    pub(crate) fn reset_menu(&mut self, menu: usize) {
        if let (Some(slot), Some(default)) = (
            self.menus.menus.get_mut(menu),
            default_menus().menus.get(menu),
        ) {
            *slot = default.clone();
        }
    }

    /// ファイルを読み込み、編集内容を「既定 + ファイルの内容」で置き換える。
    /// 読めない場合やセクション見出しが 1 つもない場合は内容を変えず、通知メッセージを返す
    pub(crate) fn import(&mut self, path: &Path) -> Result<(), String> {
        let shown = path.display().to_string();
        let text = match read_text(path) {
            Ok(Some(text)) => text,
            Ok(None) => return Err(trf(Id::FileMissingNotice, &[&shown])),
            Err(e) => {
                return Err(trf(Id::MenusImportReadFailed, &[&shown, &e.to_string()]));
            }
        };
        let entries = parse_menu_file(&text);
        if !entries.sections {
            return Err(trf(Id::MenusImportNoSections, &[&file_name_of(path)]));
        }
        self.menus = CustomMenus::with_file(&entries);
        Ok(())
    }

    /// 既定と異なるメニューのみをカスタムメニューファイル形式で `path` へ書き出す。失敗時は通知メッセージを返す
    pub(crate) fn export(&self, store: &dyn FileStore, path: &Path) -> Result<(), String> {
        let text = menu_file_text(&self.menus.file_entries(default_menus()));
        write_atomic(store, path, text.as_bytes()).map_err(|e| {
            trf(
                Id::MenusExportWriteFailed,
                &[&path.display().to_string(), &e.to_string()],
            )
        })
    }
}

/// 設定ダイアログのコンポーネントが呼び出すインターフェース(`CustomMenusModel`)。
/// 編集用モデル(`CustomMenuPage`)を保持し、ファイル書き出し用の `store` を借用する。
/// トレイトメソッドが `&self` のため、編集用モデルは `RefCell` で包む
pub(crate) struct CustomMenuModel<'a> {
    page: RefCell<CustomMenuPage>,
    store: &'a dyn FileStore,
}

impl<'a> CustomMenuModel<'a> {
    pub(crate) fn new(menus: CustomMenus, store: &'a dyn FileStore) -> Self {
        Self {
            page: RefCell::new(CustomMenuPage::new(menus)),
            store,
        }
    }

    /// 編集済みのメニューを取り出す(借用を終了する)
    pub(crate) fn into_menus(self) -> CustomMenus {
        self.page.into_inner().into_menus()
    }

    /// ファイル書き出しに使う保管庫(他ページのモデルも同じものを使用する)
    pub(crate) fn store(&self) -> &'a dyn FileStore {
        self.store
    }

    /// 現在の編集内容のコピー(他ページが編集中のメニュー名を参照するために使用)
    pub(crate) fn edited_menus(&self) -> CustomMenus {
        self.page.borrow().menus.clone()
    }
}

impl CustomMenusModel for CustomMenuModel<'_> {
    fn menus(&self) -> Vec<String> {
        let page = self.page.borrow();
        (0..MENU_COUNT).map(|i| page.menus.title(i)).collect()
    }

    fn name(&self, menu: usize) -> String {
        self.page
            .borrow()
            .menus
            .menus
            .get(menu)
            .map(|m| m.name.clone())
            .unwrap_or_default()
    }

    fn set_name(&self, menu: usize, name: &str) {
        if let Some(m) = self.page.borrow_mut().menus.menus.get_mut(menu) {
            m.name = clip_name(name);
        }
    }

    fn name_max(&self) -> usize {
        NAME_MAX_CHARS
    }

    fn submenu(&self, menu: usize) -> bool {
        self.page
            .borrow()
            .menus
            .menus
            .get(menu)
            .is_some_and(|m| m.submenu)
    }

    fn set_submenu(&self, menu: usize, on: bool) {
        if let Some(m) = self.page.borrow_mut().menus.menus.get_mut(menu) {
            m.submenu = on;
        }
    }

    fn categories(&self) -> Vec<String> {
        KeyPage::category_labels(KeyTarget::Text)
    }

    fn functions(&self, category: usize) -> Vec<String> {
        KeyPage::function_names(category)
    }

    fn items(&self, menu: usize) -> Vec<(String, String)> {
        let page = self.page.borrow();
        page.menus
            .menus
            .get(menu)
            .map(|m| {
                m.items
                    .iter()
                    .map(|item| item_row(&page.menus, menu, item))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn is_separator(&self, menu: usize, item: usize) -> bool {
        self.page
            .borrow()
            .menus
            .menus
            .get(menu)
            .and_then(|m| m.items.get(item))
            .is_some_and(|i| *i == MenuItem::Separator)
    }

    fn can_press(
        &self,
        menu: usize,
        button: MenuButton,
        function: Option<usize>,
        item: Option<usize>,
    ) -> bool {
        self.page.borrow().can_press(menu, button, function, item)
    }

    fn press(
        &self,
        menu: usize,
        button: MenuButton,
        category: usize,
        function: Option<usize>,
        item: Option<usize>,
    ) -> Option<Option<usize>> {
        self.page
            .borrow_mut()
            .press(menu, button, category, function, item)
    }

    fn set_access_key(&self, menu: usize, item: usize, key: &str) {
        self.page.borrow_mut().set_access_key(menu, item, key);
    }

    fn reset_menu(&self, menu: usize) {
        self.page.borrow_mut().reset_menu(menu);
    }

    fn import(&self, path: &Path) -> Option<String> {
        self.page.borrow_mut().import(path).err()
    }

    fn export(&self, path: &Path) -> Option<String> {
        self.page.borrow().export(self.store, path).err()
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/menupage/tests.rs"]
mod tests;
