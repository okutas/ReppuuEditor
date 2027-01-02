//! メインメニュー(メニューバー)の構成: ツリーの表現と制約、設定ファイル(`mainmenu.toml`)の読み書き、
//! ツリーの編集と検証、メニューバーの組み立て。いずれもウィンドウを作成しない。
//!
//! ツリーは先頭から (階層の深さ, 要素) のフラット配列で保持する。深さ 0 がメニューバーの段で、
//! 深さが 1 増える要素は直前の見出し配下に入る。要素は配列先頭からのインデックスで参照する。

use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use reppuu_config::{Id, tr, trf};
use reppuu_platform::{DynamicSlot, MenuEntry, MenuState, strip_accelerator};

use crate::cmdnames::{Category, row_of_command};
use crate::custommenu::{
    self, AccessKey, CustomMenus, SUBMENU_DEPTH_MAX, access_key_from_text, access_suffix,
    base_label, clip_name, effective_key, item_label, label_with_key, menu_of_command, nested_menu,
    split_access,
};
use crate::keymap::AppCommand;
use crate::menu::{
    DefaultNode, HEADING_SEPARATOR, MenuBar, MenuFacts, access_key_label, bar_item, command_label,
    default_outline, item_id, tidy_separators,
};
use crate::recent::{MENU_ID_RECENT_FILE, SLOT_RECENT_FILES, SLOT_RECENT_FOLDERS};
use crate::winlist::SLOT_WINDOWS;

/// 要素の数の上限(見出し・区切りを含む)
const ELEMENTS_MAX: usize = 600;
/// メニューバーの見出しの数の上限
const BAR_HEADINGS_MAX: usize = 16;
/// 見出しを置ける深さの上限(下の階層の深さ)
const HEADING_DEPTH_MAX: usize = SUBMENU_DEPTH_MAX;
/// コマンド・区切りを置ける深さの上限
const ITEM_DEPTH_MAX: usize = HEADING_DEPTH_MAX + 1;
/// 検査の結果で、そのまま並べる件数
const CHECK_SHOWN_MAX: usize = 10;

/// 設定ファイルの書き方: 深さの印(行の頭に深さの数だけ)と、見出しの識別名の囲み
const DEPTH_MARK: &str = ">";
const HEADING_OPEN: char = '[';
const HEADING_CLOSE: char = ']';

/// 名前に入らない文字(制御文字のほか。設定ファイルでアクセスキーを区切る文字)
const NAME_FORBIDDEN: char = '|';

/// 見出しの識別名: (識別名, 既定の文言, 中身を実行時に作るものの識別)。識別名は変えない
const HEADINGS: &[(&str, Id, Option<DynamicSlot>)] = &[
    ("File", Id::MenuTopFile, None),
    ("Edit", Id::MenuTopEdit, None),
    ("Search", Id::MenuTopSearch, None),
    ("Go", Id::MenuTopGo, None),
    ("View", Id::MenuTopView, None),
    ("Tools", Id::MenuTopTools, None),
    ("Window", Id::MenuTopWindow, None),
    ("Help", Id::MenuTopHelp, None),
    ("Reopen", Id::MenuReopenSub, None),
    ("Terminal", Id::MenuTerminalSub, None),
    ("CopyAs", Id::MenuCopyAsSub, None),
    ("Insert", Id::MenuInsertSub, None),
    ("Line", Id::MenuLineSub, None),
    ("DeleteAndCut", Id::MenuDeleteCutSub, None),
    ("Indent", Id::MenuIndentSub, None),
    ("Convert", Id::MenuConvertSub, None),
    ("CodeConversion", Id::MenuCodeSub, None),
    ("TableRowsAndColumns", Id::MenuTableSub, None),
    ("TableSortAndFilter", Id::MenuTableSortFilterSub, None),
    ("InputEol", Id::MenuEolSub, None),
    ("IncrementalSearch", Id::MenuISearchSub, None),
    ("Bookmarks", Id::MenuBookmarkSub, None),
    ("CursorMove", Id::MenuCursorSub, None),
    ("SelectMove", Id::MenuSelectSub, None),
    ("BoxMove", Id::MenuBoxSelectSub, None),
    ("Wrap", Id::MenuWrapSub, None),
    ("Split", Id::MenuSplitSub, None),
    ("CsvDelimiter", Id::MenuCsvDelimiterSub, None),
    ("CsvQuote", Id::MenuCsvQuoteSub, None),
    ("KeyMacro", Id::MenuKeyMacroSub, None),
    ("Tabs", Id::MenuTabOpsSub, None),
    ("RecentFiles", Id::MenuRecentFiles, Some(SLOT_RECENT_FILES)),
    (
        "RecentFolders",
        Id::MenuRecentFolders,
        Some(SLOT_RECENT_FOLDERS),
    ),
    ("OpenWindows", Id::MenuWindowListSub, Some(SLOT_WINDOWS)),
];

/// 見出しの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeadingKind {
    /// 組み込みの見出し(既定の文言)
    Builtin(Id),
    /// 中身を実行時に作る一覧の見出し(既定の文言と、一覧の識別)
    List(Id, DynamicSlot),
    /// 利用者が作った見出し
    User,
}

impl HeadingKind {
    fn new(label: Id, list: Option<DynamicSlot>) -> Self {
        match list {
            Some(slot) => HeadingKind::List(label, slot),
            None => HeadingKind::Builtin(label),
        }
    }

    /// 既定の文言の ID(利用者の見出しは無い)
    fn label(self) -> Option<Id> {
        match self {
            HeadingKind::Builtin(label) | HeadingKind::List(label, _) => Some(label),
            HeadingKind::User => None,
        }
    }
}

/// ツリーの要素
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    /// 下の階層を開く見出し。`name` が空なら既定の名前
    Heading {
        kind: HeadingKind,
        name: String,
        key: AccessKey,
    },
    Command {
        cmd: AppCommand,
        key: AccessKey,
    },
    Separator,
}

impl Node {
    /// 配下に要素を置けるか(動的リスト以外の見出し)
    fn can_contain(&self) -> bool {
        matches!(
            self,
            Node::Heading { kind, .. } if !matches!(kind, HeadingKind::List(..))
        )
    }

    /// 既定の文言(アクセスキーの印を含む。無ければ None)
    fn default_label(&self) -> Option<&'static str> {
        match self {
            Node::Heading { kind, .. } => kind.label().map(tr),
            Node::Command { cmd, .. } => command_label(*cmd),
            Node::Separator => None,
        }
    }

    /// 出す名前(アクセスキーの印は付けない。区切りは空)
    pub(crate) fn display_name(&self, menus: &CustomMenus) -> String {
        match self {
            Node::Heading { name, .. } if !name.is_empty() => name.clone(),
            Node::Heading { .. } => self
                .default_label()
                .map(strip_accelerator)
                .unwrap_or_default(),
            Node::Command { cmd, .. } => base_label(menus, *cmd, self.default_label()),
            Node::Separator => String::new(),
        }
    }

    /// 効いているアクセスキーの文字
    pub(crate) fn access_key(&self) -> Option<char> {
        match self {
            Node::Heading { key, .. } | Node::Command { key, .. } => {
                effective_key(*key, self.default_label())
            }
            Node::Separator => None,
        }
    }
}

/// 深さを持った要素
#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub depth: usize,
    pub node: Node,
    /// ページ上のツリーで展開中か(構造データではないため比較対象外)
    pub open: bool,
}

impl Element {
    fn new(depth: usize, node: Node) -> Self {
        Self {
            depth,
            node,
            open: false,
        }
    }
}

impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.depth == other.depth && self.node == other.node
    }
}

impl Eq for Element {}

/// 先頭から要素を走査し、ツリー構造の制約を満たすか検証する
#[derive(Default)]
struct Structure {
    /// 次の要素に許される深さの上限
    open: usize,
    lists: Vec<DynamicSlot>,
    bar_headings: usize,
    count: usize,
}

impl Structure {
    /// 次の要素が決まりに合えば、数えて true。`count_max` は要素の数の上限
    fn accept(&mut self, depth: usize, node: &Node, count_max: usize) -> bool {
        let heading = matches!(node, Node::Heading { .. });
        let depth_fits = if heading {
            depth <= HEADING_DEPTH_MAX
        } else {
            depth > 0 && depth <= ITEM_DEPTH_MAX
        };
        let list = match node {
            Node::Heading {
                kind: HeadingKind::List(_, slot),
                ..
            } => Some(*slot),
            _ => None,
        };
        let fits = depth <= self.open
            && depth_fits
            && list.is_none_or(|slot| !self.lists.contains(&slot))
            && (depth > 0 || self.bar_headings < BAR_HEADINGS_MAX)
            && self.count < count_max;
        if !fits {
            return false;
        }
        self.open = depth + usize::from(node.can_contain());
        self.lists.extend(list);
        self.bar_headings += usize::from(depth == 0);
        self.count += 1;
        true
    }
}

/// 名前の欄・設定ファイルの名前を、使える形にする(使えない文字を除き、文字数の上限で切る)
pub(crate) fn clean_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != NAME_FORBIDDEN)
        .collect();
    clip_name(&kept)
}

/// 設定ファイルの 1 つの文字列から、深さと要素を読む。使えない要素は None
fn parse_element(text: &str) -> (usize, Option<Node>) {
    let body = text.trim_start_matches(DEPTH_MARK);
    let depth = (text.len() - body.len()) / DEPTH_MARK.len();
    let node = match body.strip_prefix(HEADING_OPEN) {
        Some(rest) => parse_heading(rest),
        None => parse_command(body),
    };
    (depth, node)
}

/// 見出し(開きの囲みより後ろ)を読む
fn parse_heading(text: &str) -> Option<Node> {
    let (id, rest) = text.split_once(HEADING_CLOSE)?;
    let (name, key) = split_access(rest)?;
    let name = clean_name(name);
    let kind = if id.is_empty() {
        if name.is_empty() {
            return None;
        }
        HeadingKind::User
    } else {
        let (_, label, list) = HEADINGS.iter().find(|(known, ..)| *known == id)?;
        HeadingKind::new(*label, *list)
    };
    Some(Node::Heading { kind, name, key })
}

/// コマンドか区切りを読む。表形式表示のコマンドは使わない
fn parse_command(text: &str) -> Option<Node> {
    match custommenu::parse_item(text)? {
        custommenu::MenuItem::Separator => Some(Node::Separator),
        custommenu::MenuItem::Command { cmd, key } => row_of_command(cmd)
            .filter(|row| row.category != Category::Table)
            .map(|_| Node::Command { cmd, key }),
    }
}

/// 要素の書き方。書けないもの(名前の表に行の無いコマンドなど)は None
fn element_text(element: &Element) -> Option<String> {
    let body = match &element.node {
        Node::Heading { kind, name, key } => {
            let id = match kind.label() {
                Some(label) => HEADINGS.iter().find(|(_, l, _)| *l == label)?.0,
                None => "",
            };
            format!(
                "{HEADING_OPEN}{id}{HEADING_CLOSE}{name}{}",
                access_suffix(*key)
            )
        }
        Node::Command { cmd, key } => custommenu::item_text(&custommenu::MenuItem::Command {
            cmd: *cmd,
            key: *key,
        })?,
        Node::Separator => custommenu::item_text(&custommenu::MenuItem::Separator)?,
    };
    Some(format!("{}{body}", DEPTH_MARK.repeat(element.depth)))
}

/// ツリー編集操作
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TreeEdit {
    /// 選んだ要素の前に入れる
    InsertBefore(Node),
    /// 選んだ要素の後ろに入れる
    InsertAfter(Node),
    /// 選んだ要素が見出しならその中の末尾、そうでなければ同じ階層の末尾に入れる
    Append(Node),
    /// 区切りを選んだ要素の前に入れる
    Separator,
    /// 利用者の見出しを、選んだ要素の後ろ(選んでいなければメニューバーの末尾)に入れる
    Submenu,
    /// 選んだ要素を、中身ごと消す
    Delete,
    Up,
    Down,
    /// 今の見出しから出して、その見出しのすぐ後ろに置く
    LevelUp,
    /// すぐ前の見出しの中の末尾に入れる
    LevelDown,
    /// すべて消す
    Clear,
}

/// 検証で検出された問題。文字列は見出しを連結したパス
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Finding {
    /// 「共通設定」がどこにも無い
    NoSettings,
    /// 同じ階層の前の要素と、アクセスキーが重なる
    Duplicate { key: char, path: String },
    /// アクセスキーが無い
    NoAccessKey(String),
    /// 中身が無いので、メニューに出ない
    Empty(String),
}

/// 検証結果の通知メッセージ
pub(crate) fn check_message(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return tr(Id::MainMenuCheckOk).to_string();
    }
    let mut lines: Vec<String> = findings
        .iter()
        .take(CHECK_SHOWN_MAX)
        .map(|finding| match finding {
            Finding::NoSettings => tr(Id::MainMenuNoSettings).to_string(),
            Finding::Duplicate { key, path } => {
                let key: String = key.to_uppercase().collect();
                trf(Id::MainMenuCheckDuplicate, &[&key, path])
            }
            Finding::NoAccessKey(path) => trf(Id::MainMenuCheckNoAccess, &[path]),
            Finding::Empty(path) => trf(Id::MainMenuCheckEmpty, &[path]),
        })
        .collect();
    if findings.len() > CHECK_SHOWN_MAX {
        let more = findings.len() - CHECK_SHOWN_MAX;
        lines.push(trf(Id::MainMenuCheckMore, &[&more.to_string()]));
    }
    lines.join("\n")
}

/// メインメニューの並び
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MainMenu {
    elements: Vec<Element>,
}

impl MainMenu {
    /// 既定の並び
    pub(crate) fn defaults() -> Self {
        let elements = default_outline()
            .into_iter()
            .map(|(depth, node)| {
                let node = match node {
                    DefaultNode::Heading(label, list) => Node::Heading {
                        kind: HeadingKind::new(label, list),
                        name: String::new(),
                        key: AccessKey::Default,
                    },
                    DefaultNode::Command(cmd) => Node::Command {
                        cmd,
                        key: AccessKey::Default,
                    },
                    DefaultNode::Separator => Node::Separator,
                };
                Element::new(depth, node)
            })
            .collect();
        MainMenu { elements }
    }

    /// 設定ファイルの `items` から作る(None は既定)。使えない要素は、中の要素も含めて使わない。
    /// 「共通設定」がどこにも無ければ、最後のメニューバーの見出しの末尾に足す
    pub(crate) fn from_items(items: Option<&[String]>) -> Self {
        let Some(items) = items else {
            return Self::defaults();
        };
        let mut structure = Structure::default();
        // この深さより深い要素は、使わなかった要素の中のもの
        let mut skip_below = None;
        let mut elements = Vec::new();
        for text in items {
            let (depth, node) = parse_element(text);
            if skip_below.is_some_and(|d| depth > d) {
                continue;
            }
            skip_below = None;
            match node {
                Some(node) if structure.accept(depth, &node, ELEMENTS_MAX) => {
                    elements.push(Element::new(depth, node));
                }
                _ => skip_below = Some(depth),
            }
        }
        let mut menu = MainMenu { elements };
        menu.ensure_settings();
        menu
    }

    /// 「共通設定」を開く項目があるか
    pub(crate) fn has_settings(&self) -> bool {
        self.elements.iter().any(|e| {
            matches!(
                e.node,
                Node::Command {
                    cmd: AppCommand::CommonSettings,
                    ..
                }
            )
        })
    }

    /// 「共通設定」が無ければ足す。足せるメニューバーの見出しが無ければ、全体を既定にする
    fn ensure_settings(&mut self) {
        if self.has_settings() {
            return;
        }
        let last = self
            .elements
            .iter()
            .rposition(|e| e.depth == 0 && e.node.can_contain());
        match last {
            Some(heading) => {
                let at = self.end_of(heading);
                let node = Node::Command {
                    cmd: AppCommand::CommonSettings,
                    key: AccessKey::Default,
                };
                self.elements.insert(at, Element::new(1, node));
            }
            None => *self = Self::defaults(),
        }
    }

    /// 設定ファイルに書く `items`。既定と同じなら None
    pub(crate) fn file_items(&self) -> Option<Vec<String>> {
        (self != default_menu().as_ref())
            .then(|| self.elements.iter().filter_map(element_text).collect())
    }

    /// 上から順の要素
    pub(crate) fn elements(&self) -> &[Element] {
        &self.elements
    }

    /// カスタムメニューを出すコマンドの項目があるか(メニューバーが、カスタムメニューの中身で変わる)
    pub(crate) fn uses_custom_menus(&self) -> bool {
        self.elements
            .iter()
            .any(|e| matches!(e.node, Node::Command { cmd, .. } if menu_of_command(cmd).is_some()))
    }

    // ---- ツリー内の位置 ----

    /// ページのツリー展開状態を反映する(要素順。不足分は変更しない)
    pub(crate) fn set_open(&mut self, open: &[bool]) {
        for (element, &open) in self.elements.iter_mut().zip(open) {
            element.open = open;
        }
    }

    /// ツリー内の `at` を含めたサブツリー末尾(次の要素インデックス)
    pub(crate) fn end_of(&self, at: usize) -> usize {
        let depth = self.elements[at].depth;
        self.elements[at + 1..]
            .iter()
            .position(|e| e.depth <= depth)
            .map_or(self.elements.len(), |i| at + 1 + i)
    }

    /// 要素 `at` を配下に持つ親見出し
    fn parent_of(&self, at: usize) -> Option<usize> {
        let depth = self.elements[at].depth;
        self.elements[..at].iter().rposition(|e| e.depth < depth)
    }

    /// 番号 `at` より前にある、同じ見出しの中の深さ `depth` の要素のうち、いちばん近いもの
    fn sibling_before(&self, at: usize, depth: usize) -> Option<usize> {
        self.elements[..at]
            .iter()
            .rposition(|e| e.depth <= depth)
            .filter(|&i| self.elements[i].depth == depth)
    }

    // ---- 編集 ----

    /// 操作可能か(結果がツリー構造の制約および件数上限を満たすか)
    pub(crate) fn can_edit(&self, edit: &TreeEdit, selected: Option<usize>) -> bool {
        self.edited(edit, selected).is_some()
    }

    /// 操作を適用する。戻り値は操作後の選択要素(外側の None は操作不可)
    pub(crate) fn edit(
        &mut self,
        edit: &TreeEdit,
        selected: Option<usize>,
    ) -> Option<Option<usize>> {
        let (menu, after) = self.edited(edit, selected)?;
        *self = menu;
        Some(after)
    }

    /// 操作のあとの木と、選ぶ要素
    fn edited(&self, edit: &TreeEdit, selected: Option<usize>) -> Option<(Self, Option<usize>)> {
        let selected = selected.filter(|&i| i < self.elements.len());
        let mut menu = self.clone();
        let after = match edit {
            TreeEdit::Clear => {
                if menu.elements.is_empty() {
                    return None;
                }
                menu.elements.clear();
                None
            }
            TreeEdit::Submenu => {
                let (at, depth) = match selected {
                    Some(i) => (self.end_of(i), self.elements[i].depth),
                    None => (self.elements.len(), 0),
                };
                let node = Node::Heading {
                    kind: HeadingKind::User,
                    name: clean_name(tr(Id::MainMenuNewHeading)),
                    key: AccessKey::Default,
                };
                menu.elements.insert(at, Element::new(depth, node));
                Some(at)
            }
            TreeEdit::InsertBefore(node) => Some(menu.insert_before(selected?, node.clone())),
            TreeEdit::Separator => Some(menu.insert_before(selected?, Node::Separator)),
            TreeEdit::InsertAfter(node) => {
                let i = selected?;
                // メニューバーの見出しを選んでいるときは、その中の末尾に入れる
                let depth = self.elements[i].depth.max(1);
                let at = self.end_of(i);
                menu.elements.insert(at, Element::new(depth, node.clone()));
                Some(at)
            }
            TreeEdit::Append(node) => {
                let i = selected?;
                let (at, depth) = match &self.elements[i].node {
                    Node::Heading { .. } => (self.end_of(i), self.elements[i].depth + 1),
                    _ => (self.end_of(self.parent_of(i)?), self.elements[i].depth),
                };
                menu.elements.insert(at, Element::new(depth, node.clone()));
                Some(at)
            }
            TreeEdit::Delete => {
                let i = selected?;
                let depth = self.elements[i].depth;
                menu.elements.drain(i..self.end_of(i));
                // 同じ番号の要素(同じ見出しの中の次)、無ければ 1 つ前、それも無ければ親の見出し
                if menu.elements.get(i).is_some_and(|e| e.depth == depth) {
                    Some(i)
                } else {
                    menu.sibling_before(i, depth).or_else(|| self.parent_of(i))
                }
            }
            TreeEdit::Up => {
                let i = selected?;
                let before = self.sibling_before(i, self.elements[i].depth)?;
                menu.elements[before..self.end_of(i)].rotate_left(i - before);
                Some(before)
            }
            TreeEdit::Down => {
                let i = selected?;
                let next = self.end_of(i);
                if self.elements.get(next)?.depth != self.elements[i].depth {
                    return None;
                }
                let end = self.end_of(next);
                menu.elements[i..end].rotate_left(next - i);
                Some(i + end - next)
            }
            TreeEdit::LevelUp => {
                let i = selected?;
                let parent = self.parent_of(i)?;
                let (end, parent_end) = (self.end_of(i), self.end_of(parent));
                for element in &mut menu.elements[i..end] {
                    element.depth -= 1;
                }
                menu.elements[i..parent_end].rotate_left(end - i);
                Some(parent_end - (end - i))
            }
            TreeEdit::LevelDown => {
                let i = selected?;
                self.sibling_before(i, self.elements[i].depth)?;
                for element in &mut menu.elements[i..self.end_of(i)] {
                    element.depth += 1;
                }
                Some(i)
            }
        };
        // 数が上限を超えている並びでも、増えない操作はできる
        let count_max = ELEMENTS_MAX.max(self.elements.len());
        let mut structure = Structure::default();
        menu.elements
            .iter()
            .all(|e| structure.accept(e.depth, &e.node, count_max))
            .then_some((menu, after))
    }

    /// 要素 `at` の前に入れて、入れた番号を返す。メニューバーの見出しを選んでいるときは、その中の先頭
    fn insert_before(&mut self, at: usize, node: Node) -> usize {
        let depth = self.elements[at].depth;
        let (at, depth) = if depth == 0 { (at + 1, 1) } else { (at, depth) };
        self.elements.insert(at, Element::new(depth, node));
        at
    }

    /// 見出し `at` の名前を変える。空は、組み込みと一覧の見出しなら既定の名前に戻し、利用者の見出しは変えない。
    /// 既定の名前と同じ名前は、変えていない扱い(名前を空で持つ)
    pub(crate) fn set_name(&mut self, at: usize, text: &str) {
        let Some(Element {
            node: Node::Heading { kind, name, .. },
            ..
        }) = self.elements.get_mut(at)
        else {
            return;
        };
        let new = clean_name(text);
        let is_default = kind
            .label()
            .is_some_and(|label| new == clean_name(&strip_accelerator(tr(label))));
        if is_default {
            name.clear();
        } else if !new.is_empty() || *kind != HeadingKind::User {
            *name = new;
        }
    }

    /// 要素 `at` のアクセスキーを決める。空は「無し」、使える 1 文字はその文字。ほかは変えない
    pub(crate) fn set_access_key(&mut self, at: usize, text: &str) {
        let Some(Element {
            node: Node::Heading { key, .. } | Node::Command { key, .. },
            ..
        }) = self.elements.get_mut(at)
        else {
            return;
        };
        if let Some(new) = access_key_from_text(text) {
            *key = new;
        }
    }

    // ---- 検査 ----

    /// 検査する。並びは、「共通設定」が無い・アクセスキーの重なり・アクセスキーが無い・中身が無い、の順
    pub(crate) fn check(&self, menus: &CustomMenus) -> Vec<Finding> {
        let mut duplicates = Vec::new();
        let mut no_keys = Vec::new();
        let mut empties = Vec::new();
        // 今の要素までの見出しの名前と、深さごとの使ったアクセスキー
        let mut names: Vec<String> = Vec::new();
        let mut used: Vec<Vec<String>> = Vec::new();
        for (i, element) in self.elements.iter().enumerate() {
            names.truncate(element.depth);
            used.resize_with(element.depth + 1, Vec::new);
            if element.node == Node::Separator {
                continue;
            }
            names.push(element.node.display_name(menus));
            let path = names.join(HEADING_SEPARATOR);
            match element.node.access_key() {
                Some(key) => {
                    let lower: String = key.to_lowercase().collect();
                    let same_level = &mut used[element.depth];
                    if same_level.contains(&lower) {
                        duplicates.push(Finding::Duplicate {
                            key,
                            path: path.clone(),
                        });
                    } else {
                        same_level.push(lower);
                    }
                }
                None => no_keys.push(Finding::NoAccessKey(path.clone())),
            }
            let shown = |e: &Element| match &e.node {
                Node::Command { .. } => true,
                node @ Node::Heading { .. } => !node.can_contain(),
                Node::Separator => false,
            };
            if element.node.can_contain() && !self.elements[i + 1..self.end_of(i)].iter().any(shown)
            {
                empties.push(Finding::Empty(path));
            }
        }
        let mut findings = Vec::new();
        if !self.has_settings() {
            findings.push(Finding::NoSettings);
        }
        findings.append(&mut duplicates);
        findings.append(&mut no_keys);
        findings.append(&mut empties);
        findings
    }

    // ---- メニューバー ----

    /// メニューバーを構築する。`menus` はカスタムメニュー、`parentheses` はアクセスキー表示形式、`icons` はアイコン付与の有無
    pub(crate) fn bar(&self, menus: &CustomMenus, parentheses: bool, icons: bool) -> MenuBar {
        let mut builder = Builder {
            elements: &self.elements,
            menus,
            parentheses,
            icons,
            commands: Vec::new(),
            rules: Vec::new(),
            // 項目の番号は、実行時の一覧の番号より前に収める。並びの要素の分は残しておく
            budget: usize::try_from(MENU_ID_RECENT_FILE - 1)
                .unwrap_or_default()
                .saturating_sub(self.elements.len()),
        };
        let entries = builder.level(&mut 0, 0);
        MenuBar {
            entries,
            commands: builder.commands,
            rules: builder.rules,
        }
    }
}

/// 状態で差し替える文言を、項目ごとの決まりで付け直すもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ItemRule {
    /// 項目のコマンドの番号(`MenuBar::commands` の添字)
    index: usize,
    /// 項目があるカスタムメニューの番号(メインメニューの項目は None)
    menu: Option<usize>,
    key: AccessKey,
}

/// 状態によって差し替えたラベルのうち、アクセスキー変更済み項目とカスタムメニュー内項目を再適用する
pub(crate) fn apply_rules(
    state: &mut MenuState,
    rules: &[ItemRule],
    commands: &[AppCommand],
    menus: &CustomMenus,
    f: &MenuFacts,
) {
    for rule in rules {
        let Some(&cmd) = commands.get(rule.index) else {
            continue;
        };
        let id = item_id(rule.index);
        if state.label(id).is_none() {
            continue;
        }
        let parentheses = f.access_parentheses;
        let label = item_label(menus, rule.menu, cmd, rule.key, Some(f), parentheses);
        state.set_label(id, label);
    }
}

/// メニューバーの組み立て
struct Builder<'a> {
    elements: &'a [Element],
    menus: &'a CustomMenus,
    parentheses: bool,
    icons: bool,
    commands: Vec<AppCommand>,
    rules: Vec<ItemRule>,
    /// カスタムメニューをサブメニューとして展開し追加できる残り項目数
    budget: usize,
}

impl Builder<'_> {
    /// 番号 `at` から始まる、深さ `depth` の並びを作る。`at` は、その並びの終わりまで進む
    fn level(&mut self, at: &mut usize, depth: usize) -> Vec<MenuEntry> {
        let elements = self.elements;
        let mut entries = Vec::new();
        while let Some(element) = elements.get(*at)
            && element.depth >= depth
        {
            *at += 1;
            match &element.node {
                Node::Heading { kind, name, key } => {
                    let label = self.heading_label(&element.node, name, *key);
                    if let HeadingKind::List(_, slot) = kind {
                        entries.push(MenuEntry::Dynamic { label, slot: *slot });
                        continue;
                    }
                    // 配下の項目が空の見出しは出力しない
                    let children = self.level(at, depth + 1);
                    if !children.is_empty() {
                        entries.push(MenuEntry::Submenu {
                            label,
                            entries: children,
                        });
                    }
                }
                Node::Command { cmd, key } => {
                    let entry = self.command(None, *cmd, *key, &mut Vec::new(), depth);
                    entries.push(entry);
                }
                Node::Separator => entries.push(MenuEntry::Separator),
            }
        }
        tidy_separators(entries)
    }

    /// 見出しの文言
    fn heading_label(&self, node: &Node, name: &str, key: AccessKey) -> String {
        match node.default_label() {
            Some(raw) if name.is_empty() && key == AccessKey::Default => {
                access_key_label(raw, self.parentheses)
            }
            _ => label_with_key(
                &node.display_name(self.menus),
                node.access_key(),
                self.parentheses,
            ),
        }
    }

    /// コマンドの項目。`menu` は項目があるカスタムメニュー(メインメニューなら None)、`path` は開いたカスタムメニュー、
    /// `level` は項目のある階層(メニューバーの段の中が 1)
    fn command(
        &mut self,
        menu: Option<usize>,
        cmd: AppCommand,
        key: AccessKey,
        path: &mut Vec<usize>,
        level: usize,
    ) -> MenuEntry {
        let label = item_label(self.menus, menu, cmd, key, None, self.parentheses);
        // 項目 ID が不足するカスタムメニューは、サブメニュー化せず単一項目にする
        if let Some(target) = nested_menu(self.menus, cmd, path, level)
            && let Some(rest) = self
                .menus
                .menus
                .get(target)
                .and_then(|m| self.budget.checked_sub(m.items.len()))
        {
            self.budget = rest;
            path.push(target);
            let entries = self.custom_menu(target, path, level + 1);
            path.pop();
            return MenuEntry::Submenu { label, entries };
        }
        if menu.is_some() || key != AccessKey::Default {
            self.rules.push(ItemRule {
                index: self.commands.len(),
                menu,
                key,
            });
        }
        let id = item_id(self.commands.len());
        self.commands.push(cmd);
        bar_item(id, label, cmd, self.icons)
    }

    /// カスタムメニュー `index` の中身(書いたとおりに出す)
    fn custom_menu(&mut self, index: usize, path: &mut Vec<usize>, level: usize) -> Vec<MenuEntry> {
        let menus = self.menus;
        let Some(menu) = menus.menus.get(index) else {
            return Vec::new();
        };
        menu.items
            .iter()
            .map(|item| match item {
                custommenu::MenuItem::Separator => MenuEntry::Separator,
                custommenu::MenuItem::Command { cmd, key } => {
                    self.command(Some(index), *cmd, *key, path, level)
                }
            })
            .collect()
    }
}

/// プロセスに 1 つの、既定の並び(初めて使うときに作る。作ったあとは変わらない)
static DEFAULT: OnceLock<Arc<MainMenu>> = OnceLock::new();

/// 既定の並び
fn default_menu() -> &'static Arc<MainMenu> {
    DEFAULT.get_or_init(|| Arc::new(MainMenu::defaults()))
}

/// プロセスに 1 つの、今の並び(初めて使うときに既定の並びにする)
static CURRENT: RwLock<Option<Arc<MainMenu>>> = RwLock::new(None);

/// 今の並び
pub(crate) fn current() -> Arc<MainMenu> {
    if let Some(menu) = CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return Arc::clone(menu);
    }
    let mut slot = CURRENT.write().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(slot.get_or_insert_with(|| Arc::clone(default_menu())))
}

/// 今の並びを差し替える
pub(crate) fn set_current(menu: MainMenu) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(menu));
}

/// 置き場所のメインメニューのファイルから作った並び
pub(crate) fn menu_at(loc: &reppuu_config::Location) -> MainMenu {
    MainMenu::from_items(reppuu_config::load_main_menu(loc).as_deref())
}

#[cfg(test)]
#[path = "../../../test/app/unit/mainmenu/tests.rs"]
mod tests;
