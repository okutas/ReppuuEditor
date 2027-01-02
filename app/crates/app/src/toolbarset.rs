//! ツールバーの並び: データ構造と、設定ファイル(`toolbar.toml`)の文字列配列との相互変換(GUI 非依存)。
//!
//! 区切りと折り返しは記述どおり保持する(段頭・段末などで非表示にする規則は配置時に適用する)。

use std::sync::{Arc, PoisonError, RwLock};

use crate::cmdnames::{Category, row_id, row_of_command, row_of_id};
use crate::custommenu::{SEPARATOR_TEXT, menu_of_command};
use crate::keymap::AppCommand;
use crate::listedit::{insert_item, move_item, remove_item};
use crate::toolbar_ui::ENTRIES;

/// 並びの要素の数の上限(区切り・折り返し・検索ボックスを含む)
const ITEMS_MAX: usize = 100;

/// 設定ファイルの書き方: 折り返しと、検索ボックスの場所
const BREAK_TEXT: &str = "[Break]";
const SEARCH_BOX_TEXT: &str = "[SearchBox]";

/// ツールバーの並びの 1 つ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolbarEntry {
    /// ボタン: 呼ぶコマンド
    Command(AppCommand),
    Separator,
    /// ここで次の段に移る
    Break,
    /// 検索ボックスの入力欄の場所(出すかは設定による)。並びにいつも 1 つある
    SearchBox,
}

/// 設定ファイルの 1 つの文字列を読む。使えないもの(知らない識別名・表形式表示のコマンドなど)は None
fn parse_entry(text: &str) -> Option<ToolbarEntry> {
    match text {
        SEPARATOR_TEXT => Some(ToolbarEntry::Separator),
        BREAK_TEXT => Some(ToolbarEntry::Break),
        SEARCH_BOX_TEXT => Some(ToolbarEntry::SearchBox),
        id => row_of_id(id)
            .filter(|row| row.assignable() && row.category != Category::Table)
            .map(|row| ToolbarEntry::Command(row.command)),
    }
}

/// 要素の書き方。名前の表に行の無いコマンドは None
fn entry_text(entry: ToolbarEntry) -> Option<String> {
    Some(match entry {
        ToolbarEntry::Command(cmd) => row_id(row_of_command(cmd)?),
        ToolbarEntry::Separator => SEPARATOR_TEXT.to_string(),
        ToolbarEntry::Break => BREAK_TEXT.to_string(),
        ToolbarEntry::SearchBox => SEARCH_BOX_TEXT.to_string(),
    })
}

/// 並びの編集の操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolbarEdit {
    /// 選んだ要素の前に入れる(選んでいなければ末尾)
    Insert(AppCommand),
    /// 末尾に入れる
    Append(AppCommand),
    /// 区切りを、選んだ要素の前に入れる(選んでいなければ末尾)
    Separator,
    /// 折り返しを、選んだ要素の前に入れる(選んでいなければ末尾)
    Break,
    /// 選んだ要素を消す(検索ボックスは消せない)
    Delete,
    Up,
    Down,
}

/// ツールバーの並び
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolbarSet {
    entries: Vec<ToolbarEntry>,
}

impl ToolbarSet {
    /// 既定の並び
    pub(crate) fn defaults() -> Self {
        ToolbarSet {
            entries: ENTRIES.to_vec(),
        }
    }

    /// 設定ファイルの `items` から作る(None は既定)。使えない要素・2 つ目からの検索ボックス・
    /// 数の上限を超えた要素は使わない。検索ボックスが無ければ、末尾に置く
    pub(crate) fn from_items(items: Option<&[String]>) -> Self {
        let Some(items) = items else {
            return Self::defaults();
        };
        let mut entries = Vec::new();
        let mut has_search_box = false;
        for entry in items.iter().filter_map(|text| parse_entry(text)) {
            let search_box = entry == ToolbarEntry::SearchBox;
            if search_box && has_search_box {
                continue;
            }
            // 検索ボックスがまだ無ければ、その分を空けておく
            let room = if has_search_box || search_box {
                ITEMS_MAX
            } else {
                ITEMS_MAX - 1
            };
            if entries.len() >= room {
                continue;
            }
            has_search_box |= search_box;
            entries.push(entry);
        }
        if !has_search_box {
            entries.push(ToolbarEntry::SearchBox);
        }
        ToolbarSet { entries }
    }

    /// 設定ファイルに書く `items`。既定と同じなら None
    pub(crate) fn file_items(&self) -> Option<Vec<String>> {
        (*self != Self::defaults())
            .then(|| self.entries.iter().filter_map(|&e| entry_text(e)).collect())
    }

    /// 操作ができるか
    pub(crate) fn can_edit(&self, edit: ToolbarEdit, selected: Option<usize>) -> bool {
        self.edited(edit, selected).is_some()
    }

    /// 操作を行う。戻りは、操作のあとに選ぶ要素(外側の None は、操作できなかった)
    pub(crate) fn edit(
        &mut self,
        edit: ToolbarEdit,
        selected: Option<usize>,
    ) -> Option<Option<usize>> {
        let (set, after) = self.edited(edit, selected)?;
        *self = set;
        Some(after)
    }

    /// 操作のあとの並びと、選ぶ要素
    fn edited(&self, edit: ToolbarEdit, selected: Option<usize>) -> Option<(Self, Option<usize>)> {
        let len = self.entries.len();
        let selected = selected.filter(|&i| i < len);
        let room = len < ITEMS_MAX;
        let mut entries = self.entries.clone();
        let mut insert =
            |before, entry| room.then(|| Some(insert_item(&mut entries, before, entry)));
        let after = match edit {
            ToolbarEdit::Insert(cmd) => insert(selected, ToolbarEntry::Command(cmd))?,
            ToolbarEdit::Append(cmd) => insert(None, ToolbarEntry::Command(cmd))?,
            ToolbarEdit::Separator => insert(selected, ToolbarEntry::Separator)?,
            ToolbarEdit::Break => insert(selected, ToolbarEntry::Break)?,
            ToolbarEdit::Delete => {
                let at = selected.filter(|&i| entries[i] != ToolbarEntry::SearchBox)?;
                remove_item(&mut entries, at)
            }
            ToolbarEdit::Up => {
                let at = selected.filter(|&i| i > 0)?;
                Some(move_item(&mut entries, at, true))
            }
            ToolbarEdit::Down => {
                let at = selected.filter(|&i| i + 1 < len)?;
                Some(move_item(&mut entries, at, false))
            }
        };
        Some((ToolbarSet { entries }, after))
    }

    /// 左から順の要素
    pub(crate) fn entries(&self) -> &[ToolbarEntry] {
        &self.entries
    }

    /// ボタンのコマンド(ボタンの番号の順)
    pub(crate) fn commands(&self) -> impl Iterator<Item = AppCommand> + '_ {
        self.entries.iter().filter_map(|e| match e {
            ToolbarEntry::Command(cmd) => Some(*cmd),
            _ => None,
        })
    }

    /// カスタムメニューを出すコマンドのボタンがあるか(ボタンの名前が、メニューの名前で変わる)
    pub(crate) fn uses_custom_menus(&self) -> bool {
        self.commands().any(|c| menu_of_command(c).is_some())
    }
}

/// プロセスに 1 つの、今の並び(初めて使うときに既定の並びにする)
static CURRENT: RwLock<Option<Arc<ToolbarSet>>> = RwLock::new(None);

/// 今の並び
pub(crate) fn current() -> Arc<ToolbarSet> {
    if let Some(set) = CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return Arc::clone(set);
    }
    let mut slot = CURRENT.write().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(slot.get_or_insert_with(|| Arc::new(ToolbarSet::defaults())))
}

/// 今の並びを差し替える
pub(crate) fn set_current(set: ToolbarSet) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(set));
}

/// 置き場所のツールバーのファイルから作った並び
pub(crate) fn toolbar_at(loc: &reppuu_config::Location) -> ToolbarSet {
    ToolbarSet::from_items(reppuu_config::load_toolbar(loc).as_deref())
}

#[cfg(test)]
#[path = "../../../test/app/unit/toolbarset/tests.rs"]
mod tests;
