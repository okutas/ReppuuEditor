//! 共通設定『キー割り当て』ページの状態モデル。割り当ての編集・絞り込み・既定への復元・インポート・エクスポートを扱う。
//! UI コンポーネントはキー型やコマンド型を知らず、キーは「現在の修飾での一覧インデックス」、
//! 機能は「現在の種別での一覧インデックス」、表示文字列は `String` でやり取りする。

use std::cell::RefCell;
use std::path::Path;

use reppuu_config::{Id, key_file_text, parse_key_file, read_text, tr, trf, write_atomic};
use reppuu_platform::{
    FileStore, KEY_TARGET_TABLE, KeyBindingsModel, KeyPageMods, KeyPress, PressedKey,
};

use crate::cmdnames::{Category, CommandRow, row_label, row_of_command, rows};
use crate::importexport::file_name_of;
use crate::keymap::AppCommand as Cmd;
use crate::keyname::{ALL_BASES, FUNCTION_KEY_COUNT, KeyBase, KeyBlock, KeyStroke, base_of_char};
use crate::keytable::{Binding, KeyTables, KeyTarget, default_tables};
use crate::menu::tooltip_name;

/// 機能の一覧の、すべての種別の番号
const CATEGORY_ALL: usize = 0;
/// 機能の一覧で、キーの名前をつなぐ区切り
const KEY_LIST_SEPARATOR: &str = ", ";

/// 本文の対象の種別(「すべて」の次からの並び)
const TEXT_CATEGORIES: [Category; 9] = [
    Category::File,
    Category::Edit,
    Category::Search,
    Category::Go,
    Category::View,
    Category::Tools,
    Category::Window,
    Category::Help,
    Category::Menu,
];

/// 表形式表示の対象の種別(「すべて」の次からの並び)
const TABLE_CATEGORIES: [Category; 1] = [Category::Table];

/// キーの一覧の修飾(Shift・Ctrl・Alt のチェック)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// ページ内で編集中の割り当ての複製
pub(crate) struct KeyPage {
    tables: KeyTables,
}

/// 対象の表の種別の並び(「すべて」を除く)
fn categories_of(target: KeyTarget) -> &'static [Category] {
    match target {
        KeyTarget::Text => &TEXT_CATEGORIES,
        KeyTarget::Table => &TABLE_CATEGORIES,
    }
}

/// 種別の表示名(メニューバーの見出しの文言から、アクセスキーの印を除いたもの)
fn category_label(category: Category) -> String {
    let menu_heading = |id: Id| tooltip_name(tr(id));
    match category {
        Category::File => menu_heading(Id::MenuTopFile),
        Category::Edit => menu_heading(Id::MenuTopEdit),
        Category::Search => menu_heading(Id::MenuTopSearch),
        Category::Go => menu_heading(Id::MenuTopGo),
        Category::View => menu_heading(Id::MenuTopView),
        Category::Tools => menu_heading(Id::MenuTopTools),
        Category::Window => menu_heading(Id::MenuTopWindow),
        Category::Help => menu_heading(Id::MenuTopHelp),
        Category::Menu => tr(Id::BindingsCategoryMenu).to_string(),
        Category::Table => tr(Id::BindingsCategoryTable).to_string(),
    }
}

/// 機能の一覧における、種別番号 `category`(0 がすべて)に入る名前の表の行。並びは名前の表と同じ
fn rows_in(target: KeyTarget, category: usize) -> Vec<&'static CommandRow> {
    let wanted = if category == CATEGORY_ALL {
        None
    } else {
        match categories_of(target).get(category - 1) {
            Some(found) => Some(*found),
            None => return Vec::new(),
        }
    };
    rows()
        .iter()
        .filter(|row| row.assignable() && wanted.is_none_or(|c| row.category == c))
        .collect()
}

/// コマンドの表示名(名前の表に行が無ければ空)
fn command_label(cmd: Cmd) -> String {
    row_of_command(cmd).map(row_label).unwrap_or_default()
}

/// キーの割り当てられない理由の、下の欄の文
fn block_note(reason: KeyBlock) -> &'static str {
    tr(match reason {
        KeyBlock::TypesCharacter => Id::BindingsNoteTypesCharacter,
        KeyBlock::AltF4 => Id::BindingsNoteAltF4,
        KeyBlock::AltSpace => Id::BindingsNoteAltSpace,
        KeyBlock::AltMultiClick => Id::BindingsNoteAltClick,
        KeyBlock::TableMouse => Id::BindingsNoteTableMouse,
    })
}

impl KeyPage {
    pub(crate) fn new(tables: KeyTables) -> Self {
        KeyPage { tables }
    }

    /// 種別の一覧の表示名。先頭は「すべて」
    pub(crate) fn category_labels(target: KeyTarget) -> Vec<String> {
        std::iter::once(tr(Id::BindingsCategoryAll).to_string())
            .chain(categories_of(target).iter().map(|c| category_label(*c)))
            .collect()
    }

    /// 機能の一覧の行(表示名、キー)。キーは、対象の表でそのコマンドに割り当てたキーを「, 」でつないだもの
    /// (一覧の並び。表形式表示は、コマンドを実行する行のキーだけ)
    pub(crate) fn function_rows(
        &self,
        target: KeyTarget,
        category: usize,
    ) -> Vec<(String, String)> {
        let assigned = self.tables.assigned(target);
        rows_in(target, category)
            .into_iter()
            .map(|row| {
                let keys: Vec<String> = assigned
                    .iter()
                    .filter(|(_, cmd)| *cmd == row.command)
                    .map(|(stroke, _)| stroke.display_label())
                    .collect();
                (row_label(row), keys.join(KEY_LIST_SEPARATOR))
            })
            .collect()
    }

    /// `function_commands` の表示名(同じ並び)
    pub(crate) fn function_names(category: usize) -> Vec<String> {
        Self::function_commands(category)
            .into_iter()
            .map(command_label)
            .collect()
    }

    /// メニューやツールバーに並べられる、機能の一覧のコマンド(本文の対象の並びから、表形式表示のものを除く)。
    /// 一覧に出すときも、一覧の番号からコマンドを引くときも、これを使う
    pub(crate) fn function_commands(category: usize) -> Vec<Cmd> {
        rows_in(KeyTarget::Text, category)
            .into_iter()
            .filter(|row| row.category != Category::Table)
            .map(|row| row.command)
            .collect()
    }

    /// 機能の一覧の `index` 番目のコマンド
    pub(crate) fn function_command(
        target: KeyTarget,
        category: usize,
        index: usize,
    ) -> Option<Cmd> {
        rows_in(target, category).get(index).map(|row| row.command)
    }

    /// 今の修飾でのキーの一覧(一覧に出すキーだけ。`ALL_BASES` の並び)
    fn strokes(mods: KeyMods) -> Vec<KeyStroke> {
        ALL_BASES
            .iter()
            .map(|base| KeyStroke::new(mods.shift, mods.ctrl, mods.alt, *base))
            .filter(|stroke| stroke.listed())
            .collect()
    }

    /// キーの一覧の行(キーの表示、機能)。割り当てが無ければ機能は空。
    /// 表形式表示は、何もしない行は「(何もしない)」、行の無いキーは本文の表の機能を「(本文: 〈機能〉)」
    /// (本文の表にも無ければ空)。マウスのキーは、行の有無によらず空
    pub(crate) fn key_rows(&self, target: KeyTarget, mods: KeyMods) -> Vec<(String, String)> {
        Self::strokes(mods)
            .into_iter()
            .map(|stroke| (stroke.display_label(), self.function_of(target, stroke)))
            .collect()
    }

    /// キーに割り当てた機能の表示
    fn function_of(&self, target: KeyTarget, stroke: KeyStroke) -> String {
        match target {
            KeyTarget::Text => self
                .tables
                .text_command(stroke)
                .map(command_label)
                .unwrap_or_default(),
            KeyTarget::Table if stroke.base.is_mouse() => String::new(),
            KeyTarget::Table => match self.tables.table_binding(stroke) {
                Some(Binding::Run(cmd)) => command_label(cmd),
                Some(Binding::Nothing) => tr(Id::BindingsDoNothing).to_string(),
                None => self
                    .tables
                    .text_command(stroke)
                    .map(|cmd| trf(Id::BindingsFollowsText, &[&command_label(cmd)]))
                    .unwrap_or_default(),
            },
        }
    }

    /// キーの一覧の `index` 番目のキー
    pub(crate) fn key_stroke(mods: KeyMods, index: usize) -> Option<KeyStroke> {
        Self::strokes(mods).get(index).copied()
    }

    /// キーの一覧の `index` 番目のキーの、(割り当てられるか、下の欄の文)。
    /// 割り当てられない理由の文、割り当てられるキーのうち Alt・Shift+Alt の英字と修飾なしの F10 は注意の文、
    /// それ以外は空
    pub(crate) fn key_note(target: KeyTarget, mods: KeyMods, index: usize) -> (bool, String) {
        let Some(stroke) = Self::key_stroke(mods, index) else {
            return (false, String::new());
        };
        if let Some(reason) = stroke.block_reason(target.is_table()) {
            return (false, block_note(reason).to_string());
        }
        let menu_access = stroke.alt && !stroke.ctrl && matches!(stroke.base, KeyBase::Letter(_));
        let plain_f10 =
            !stroke.shift && !stroke.ctrl && !stroke.alt && stroke.base == KeyBase::F(10);
        let note = if menu_access {
            tr(Id::BindingsNoteMenuAccess)
        } else if plain_f10 {
            tr(Id::BindingsNoteF10)
        } else {
            ""
        };
        (true, note.to_string())
    }

    /// キーの一覧の `key_index` 番目のキーに、機能の一覧の `function_index` 番目の機能を割り当てる。
    /// 割り当てられなければ false
    pub(crate) fn assign(
        &mut self,
        target: KeyTarget,
        category: usize,
        function_index: usize,
        mods: KeyMods,
        key_index: usize,
    ) -> bool {
        let (Some(stroke), Some(cmd)) = (
            Self::key_stroke(mods, key_index),
            Self::function_command(target, category, function_index),
        ) else {
            return false;
        };
        self.tables.assign(target, stroke, cmd)
    }

    /// キーの一覧の `key_index` 番目のキーを割り当てなしにする(表形式表示は「何もしない」)。できなければ false
    pub(crate) fn unassign(&mut self, target: KeyTarget, mods: KeyMods, key_index: usize) -> bool {
        let Some(stroke) = Self::key_stroke(mods, key_index) else {
            return false;
        };
        self.tables.unassign(target, stroke)
    }

    /// 表形式表示の表の、キーの行を消して本文の表に従わせる。対象が本文なら false
    pub(crate) fn follow_text(
        &mut self,
        target: KeyTarget,
        mods: KeyMods,
        key_index: usize,
    ) -> bool {
        if !target.is_table() {
            return false;
        }
        let Some(stroke) = Self::key_stroke(mods, key_index) else {
            return false;
        };
        self.tables.follow_text(stroke)
    }

    /// 本文・表形式表示の両方を既定の表にする
    pub(crate) fn reset_all(&mut self) {
        self.tables = (**default_tables()).clone();
    }

    /// ファイルを読み込み、編集内容を「既定 + ファイルの内容」で置き換える。
    /// 読めない場合や `[text]`・`[table]` セクションが 1 つもない場合は内容を変えず、通知メッセージを返す
    pub(crate) fn import(&mut self, path: &Path) -> Result<(), String> {
        let shown = path.display().to_string();
        let text = match read_text(path) {
            Ok(Some(text)) => text,
            Ok(None) => return Err(trf(Id::FileMissingNotice, &[&shown])),
            Err(e) => {
                return Err(trf(Id::BindingsImportReadFailed, &[&shown, &e.to_string()]));
            }
        };
        let entries = parse_key_file(&text);
        if !entries.sections {
            return Err(trf(Id::BindingsImportNoSections, &[&file_name_of(path)]));
        }
        self.tables = KeyTables::with_file(&entries);
        Ok(())
    }

    /// 既定と異なる割り当てのみをキー割り当てファイル形式で `path` へ書き出す。失敗時は通知メッセージを返す
    pub(crate) fn export(&self, store: &dyn FileStore, path: &Path) -> Result<(), String> {
        let text = key_file_text(&self.tables.file_entries(default_tables()));
        write_atomic(store, path, text.as_bytes()).map_err(|e| {
            trf(
                Id::BindingsExportWriteFailed,
                &[&path.display().to_string(), &e.to_string()],
            )
        })
    }

    /// 編集済みの割り当てテーブルを取り出す
    pub(crate) fn into_tables(self) -> KeyTables {
        self.tables
    }

    /// キー `stroke` が、キーの一覧(`stroke` の修飾での一覧)の何番目か。一覧に出さないキーは None
    pub(crate) fn key_index(stroke: KeyStroke) -> Option<usize> {
        let mods = KeyMods {
            shift: stroke.shift,
            ctrl: stroke.ctrl,
            alt: stroke.alt,
        };
        Self::strokes(mods).iter().position(|s| *s == stroke)
    }
}

/// 押したキーの組み合わせから、キーを決める。F は 1〜12 だけ、名前のあるキー・テンキーの + -、
/// 文字は英字(小文字は大文字に)・数字・14 個の記号(`¥` は `\`)。ほかは None
pub(crate) fn stroke_of_press(press: KeyPress) -> Option<KeyStroke> {
    let base = match press.key {
        PressedKey::F(n) if (1..=FUNCTION_KEY_COUNT).contains(&n) => KeyBase::F(n),
        PressedKey::F(_) => return None,
        PressedKey::Tab => KeyBase::Tab,
        PressedKey::Esc => KeyBase::Esc,
        PressedKey::Backspace => KeyBase::Backspace,
        PressedKey::Insert => KeyBase::Insert,
        PressedKey::Delete => KeyBase::Delete,
        PressedKey::Home => KeyBase::Home,
        PressedKey::End => KeyBase::End,
        PressedKey::Left => KeyBase::Left,
        PressedKey::Up => KeyBase::Up,
        PressedKey::Right => KeyBase::Right,
        PressedKey::Down => KeyBase::Down,
        PressedKey::PageUp => KeyBase::PageUp,
        PressedKey::PageDown => KeyBase::PageDown,
        PressedKey::Space => KeyBase::Space,
        PressedKey::Enter => KeyBase::Enter,
        PressedKey::Apps => KeyBase::Apps,
        PressedKey::NumPlus => KeyBase::NumPlus,
        PressedKey::NumMinus => KeyBase::NumMinus,
        PressedKey::Char(c) => base_of_char(c, false).filter(|b| *b != KeyBase::Space)?,
    };
    let KeyPageMods { shift, ctrl, alt } = press.mods;
    Some(KeyStroke::new(shift, ctrl, alt, base))
}

impl From<KeyPageMods> for KeyMods {
    fn from(mods: KeyPageMods) -> Self {
        KeyMods {
            shift: mods.shift,
            ctrl: mods.ctrl,
            alt: mods.alt,
        }
    }
}

/// 設定ダイアログのコンポーネントが呼び出すインターフェース(`KeyBindingsModel`)。
/// 編集用モデル(`KeyPage`)を保持し、ファイル書き出し用の `store` を借用する。
/// トレイトメソッドが `&self` のため、編集用モデルは `RefCell` で包む
pub(crate) struct KeyPageModel<'a> {
    page: RefCell<KeyPage>,
    store: &'a dyn FileStore,
}

impl<'a> KeyPageModel<'a> {
    pub(crate) fn new(tables: KeyTables, store: &'a dyn FileStore) -> Self {
        Self {
            page: RefCell::new(KeyPage::new(tables)),
            store,
        }
    }

    /// 編集済みの割り当てテーブルを取り出す(借用を終了する)
    pub(crate) fn into_tables(self) -> KeyTables {
        self.page.into_inner().into_tables()
    }
}

/// コンポーネント側の対象インデックスを `KeyTarget` へ変換する
fn target_of(target: usize) -> KeyTarget {
    if target == KEY_TARGET_TABLE {
        KeyTarget::Table
    } else {
        KeyTarget::Text
    }
}

impl KeyBindingsModel for KeyPageModel<'_> {
    fn categories(&self, target: usize) -> Vec<String> {
        KeyPage::category_labels(target_of(target))
    }

    fn functions(&self, target: usize, category: usize) -> Vec<(String, String)> {
        self.page
            .borrow()
            .function_rows(target_of(target), category)
    }

    fn keys(&self, target: usize, mods: KeyPageMods) -> Vec<(String, String)> {
        self.page.borrow().key_rows(target_of(target), mods.into())
    }

    fn key_note(&self, target: usize, mods: KeyPageMods, key: usize) -> (bool, String) {
        KeyPage::key_note(target_of(target), mods.into(), key)
    }

    fn assign(
        &self,
        target: usize,
        category: usize,
        function: usize,
        mods: KeyPageMods,
        key: usize,
    ) -> bool {
        self.page
            .borrow_mut()
            .assign(target_of(target), category, function, mods.into(), key)
    }

    fn unassign(&self, target: usize, mods: KeyPageMods, key: usize) -> bool {
        self.page
            .borrow_mut()
            .unassign(target_of(target), mods.into(), key)
    }

    fn follow_text(&self, target: usize, mods: KeyPageMods, key: usize) -> bool {
        self.page
            .borrow_mut()
            .follow_text(target_of(target), mods.into(), key)
    }

    fn reset_all(&self) {
        self.page.borrow_mut().reset_all();
    }

    fn import(&self, path: &Path) -> Option<String> {
        self.page.borrow_mut().import(path).err()
    }

    fn export(&self, path: &Path) -> Option<String> {
        self.page.borrow().export(self.store, path).err()
    }

    fn key_of_press(&self, press: KeyPress) -> Option<(KeyPageMods, usize)> {
        let index = KeyPage::key_index(stroke_of_press(press)?)?;
        Some((press.mods, index))
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/keypage/tests.rs"]
mod tests;
