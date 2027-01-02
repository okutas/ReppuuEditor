//! キー割り当てテーブル: 「キー → コマンド」の 2 つの表(本文・表形式表示)、検索ロジック、
//! およびショートカット表示文字列の算出。既定の割り当てはこのファイルに定義する。
//!
//! テーブルは修飾キーの組み合わせごとに行を持つ(一部の修飾を無視するキーも、該当する組み合わせの行をすべて登録する)。

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use reppuu_config::{Id, tr};
use reppuu_core::{CharCode, CharConv, Command, Conversion, LineOp, MoveKind as M, RangeKind};
use reppuu_view::{Move, Select, SplitMenu};
use winit::keyboard::ModifiersState;

use crate::cmdnames::{row_id, row_label, row_of_command, row_of_id};
use crate::config::{WRAP_COLUMN_FROM_SETTINGS, WrapMode};
use crate::keymap::{AppCommand as Cmd, CopyKind, TableKey, TableOp, chars, conv, line, mv, range};
use crate::keyname::{FUNCTION_KEY_COUNT, KeyBase as K, KeyStroke as S};
use crate::manual::ManualPage;

/// キー割り当て一覧の、行の区切り
const LIST_LINE_BREAK: &str = "\r\n";
/// キー割り当て一覧の、キーの名前とコマンドの名前の区切り
const LIST_SEPARATOR: char = '\t';

/// キーに割り当てた中身
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    /// コマンドを実行する
    Run(Cmd),
    /// キーを受けて何もしない(ほかの表のコマンドも引かない)
    Nothing,
}

/// 2 つの表。本文の表と、表形式表示(表のペイン)の表。
/// 表のペインでは、表形式表示の表を先に引き、行の無いキーだけ本文の表を引く
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyTables {
    text: HashMap<S, Cmd>,
    table: HashMap<S, Binding>,
}

/// 割り当ての対象の表
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyTarget {
    /// 本文の表
    Text,
    /// 表形式表示の表
    Table,
}

impl KeyTarget {
    /// 表形式表示の表か
    pub(crate) fn is_table(self) -> bool {
        self == KeyTarget::Table
    }
}

impl KeyTables {
    /// 既定の表
    pub(crate) fn defaults() -> Self {
        let text_rows = [
            F_KEY_ROWS,
            NAMED_KEY_ROWS,
            MOVE_KEY_ROWS,
            CTRL_KEY_ROWS,
            ALT_KEY_ROWS,
            ADDED_KEY_ROWS,
            MOUSE_KEY_ROWS,
        ];
        let text: HashMap<S, Cmd> = text_rows
            .iter()
            .flat_map(|rows| rows.iter().copied())
            .collect();
        let table: HashMap<S, Binding> = TABLE_KEY_ROWS.iter().copied().collect();
        debug_assert_eq!(
            text.len(),
            text_rows.iter().map(|rows| rows.len()).sum::<usize>(),
            "本文の表に、同じキーの行が重なっている"
        );
        debug_assert_eq!(
            table.len(),
            TABLE_KEY_ROWS.len(),
            "表形式表示の表に、同じキーの行が重なっている"
        );
        KeyTables { text, table }
    }

    /// 既定の表にキー割り当てファイルの内容を順番に適用した表(同一キーが重複した場合は後の行を優先)。
    /// 不正なキー名・割り当て不可キー(`assignable`)・未知のコマンド識別名の行は無視する。
    /// 本文の表では空値で割り当て解除、表形式表示の表では空値で「何もしない」、`text` で本文の表に従う
    pub(crate) fn with_file(entries: &reppuu_config::KeyFileEntries) -> Self {
        let mut tables = Self::defaults();
        for (name, value) in &entries.text {
            let Some(stroke) = S::parse_config(name).filter(|s| s.assignable(false)) else {
                continue;
            };
            if value.is_empty() {
                tables.text.remove(&stroke);
            } else if let Some(row) = row_of_id(value).filter(|row| row.assignable()) {
                tables.text.insert(stroke, row.command);
            }
        }
        for (name, value) in &entries.table {
            let Some(stroke) = S::parse_config(name).filter(|s| s.assignable(true)) else {
                continue;
            };
            if value.is_empty() {
                tables.table.insert(stroke, Binding::Nothing);
            } else if value == TABLE_FOLLOWS_TEXT {
                tables.table.remove(&stroke);
            } else if let Some(row) = row_of_id(value).filter(|row| row.assignable()) {
                tables.table.insert(stroke, Binding::Run(row.command));
            }
        }
        tables
    }

    /// 本文の表の、キーに割り当てたコマンド
    pub(crate) fn text_command(&self, stroke: S) -> Option<Cmd> {
        self.text.get(&stroke).copied()
    }

    /// 表形式表示の表の、キーに割り当てたもの
    pub(crate) fn table_binding(&self, stroke: S) -> Option<Binding> {
        self.table.get(&stroke).copied()
    }

    /// キーにコマンドを割り当てる(前の割り当ては消える)。表形式表示の表には `Binding::Run` で入れる。
    /// 割り当てられないキー(`assignable`)なら、何もせず false
    pub(crate) fn assign(&mut self, target: KeyTarget, stroke: S, cmd: Cmd) -> bool {
        if !stroke.assignable(target.is_table()) {
            return false;
        }
        match target {
            KeyTarget::Text => {
                self.text.insert(stroke, cmd);
            }
            KeyTarget::Table => {
                self.table.insert(stroke, Binding::Run(cmd));
            }
        }
        true
    }

    /// キーを割り当てなしにする。本文の表は行を消し、表形式表示の表は「何もしない」にする。
    /// 割り当てられないキー(`assignable`)なら、何もせず false
    pub(crate) fn unassign(&mut self, target: KeyTarget, stroke: S) -> bool {
        if !stroke.assignable(target.is_table()) {
            return false;
        }
        match target {
            KeyTarget::Text => {
                self.text.remove(&stroke);
            }
            KeyTarget::Table => {
                self.table.insert(stroke, Binding::Nothing);
            }
        }
        true
    }

    /// 表形式表示の表のキーの行を消す(本文の表に従う)。割り当てられないキーなら、何もせず false
    pub(crate) fn follow_text(&mut self, stroke: S) -> bool {
        if !stroke.assignable(true) {
            return false;
        }
        self.table.remove(&stroke);
        true
    }

    /// 対象の表のキーとコマンドの組。表形式表示の表は、コマンドを実行する行だけ。並びは一覧の並び(`list_rank`)
    pub(crate) fn assigned(&self, target: KeyTarget) -> Vec<(S, Cmd)> {
        let mut pairs: Vec<(S, Cmd)> = match target {
            KeyTarget::Text => self.text.iter().map(|(s, c)| (*s, *c)).collect(),
            KeyTarget::Table => self
                .table
                .iter()
                .filter_map(|(s, b)| match b {
                    Binding::Run(cmd) => Some((*s, *cmd)),
                    Binding::Nothing => None,
                })
                .collect(),
        };
        pairs.sort_unstable_by_key(|(stroke, _)| stroke.list_rank());
        pairs
    }

    /// 既定の表 `defaults` と差分があるキーのみをファイル出力用エントリとして返す。順序は `all_in_order`。
    /// 本文の表: 既定と異なるコマンドは識別名、削除されたキーは空値。
    /// 表形式表示の表: 既定と異なるコマンドは識別名、「何もしない」は空値、本文に従う場合は `text`。
    /// コマンド表にないコマンドは出力しない
    pub(crate) fn file_entries(&self, defaults: &KeyTables) -> reppuu_config::KeyFileEntries {
        let mut entries = reppuu_config::KeyFileEntries {
            sections: true,
            ..Default::default()
        };
        let command_id = |cmd: Cmd| row_of_command(cmd).map(row_id);
        for stroke in S::all_in_order() {
            let now = self.text.get(&stroke);
            if now != defaults.text.get(&stroke) {
                let value = match now {
                    Some(cmd) => command_id(*cmd),
                    None => Some(String::new()),
                };
                if let Some(value) = value {
                    entries.text.push((stroke.config_name(), value));
                }
            }
            let now = self.table.get(&stroke);
            if now != defaults.table.get(&stroke) {
                let value = match now {
                    Some(Binding::Run(cmd)) => command_id(*cmd),
                    Some(Binding::Nothing) => Some(String::new()),
                    None => Some(TABLE_FOLLOWS_TEXT.to_string()),
                };
                if let Some(value) = value {
                    entries.table.push((stroke.config_name(), value));
                }
            }
        }
        entries
    }
}

/// 設定ディレクトリ内のキー割り当てファイルを既定の表に適用したテーブルを返す
pub(crate) fn key_tables_at(loc: &reppuu_config::Location) -> KeyTables {
    KeyTables::with_file(&reppuu_config::load_keys(loc))
}

/// キーの割り当てのファイルの、表形式表示の表の値: 行を持たず、本文の表に従う
const TABLE_FOLLOWS_TEXT: &str = "text";

/// プロセスに 1 つの、既定の表(初めて使うときに作る。作ったあとは変わらない)
static DEFAULTS: OnceLock<Arc<KeyTables>> = OnceLock::new();

/// 既定の表
pub(crate) fn default_tables() -> &'static Arc<KeyTables> {
    DEFAULTS.get_or_init(|| Arc::new(KeyTables::defaults()))
}

/// プロセスに 1 つの、今の表(初めて使うときに既定の表にする)
static CURRENT: RwLock<Option<Arc<KeyTables>>> = RwLock::new(None);

/// 今の表
pub(crate) fn current() -> Arc<KeyTables> {
    if let Some(tables) = CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return Arc::clone(tables);
    }
    let mut slot = CURRENT.write().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(slot.get_or_insert_with(|| Arc::clone(default_tables())))
}

/// 今の表を差し替える
pub(crate) fn set_current(tables: KeyTables) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(tables));
}

/// 本文の表だけを引く
pub(crate) fn lookup_text(stroke: S) -> Option<Cmd> {
    current().text.get(&stroke).copied()
}

/// 表形式表示の表だけを引く
pub(crate) fn lookup_table(stroke: S) -> Option<Binding> {
    current().table.get(&stroke).copied()
}

/// キーに当たるものを引く。`table_pane` なら、表形式表示の表を先に、そこに行の無いキーだけ本文の表を引く
pub(crate) fn lookup(stroke: S, table_pane: bool) -> Option<Binding> {
    let tables = current();
    if table_pane && let Some(binding) = tables.table.get(&stroke) {
        return Some(*binding);
    }
    tables.text.get(&stroke).copied().map(Binding::Run)
}

/// コマンドに当たるキーの表示(今の表から。決まりは `shortcut_label_in`)
pub(crate) fn shortcut_label(cmd: Cmd) -> Option<String> {
    shortcut_label_in(&current(), default_tables(), cmd)
}

/// 表 `tables`(既定の表は `defaults`)で、コマンドに当たるキーの表示。割り当てが無ければ None。
/// そのコマンドに割り当てたキー(マウスのキーを除く)のうち、次の候補で先のものを出す:
/// 1. `LABEL_ORDER` のキー(その順)
/// 2. `ADDED_KEY_ROWS` のキー(その順)
/// 3. 既定の表に無いキーとコマンドの組(利用者の割り当て。一覧の並び)
///
/// 既定の表にある組で、1・2 に無いキーは出さない。
/// 表の行・列の挿入と削除は、行か列を選びで決める挿入・削除のキーを、表形式表示の表から先に探す。
/// 表の並べ替えも、表形式表示の表から先に探す
pub(crate) fn shortcut_label_in(
    tables: &KeyTables,
    defaults: &KeyTables,
    cmd: Cmd,
) -> Option<String> {
    let (target, table_first) = match cmd {
        Cmd::Table(TableOp::InsertRows | TableOp::InsertCols) => {
            (Cmd::Table(TableOp::Insert), true)
        }
        Cmd::Table(TableOp::DeleteRows | TableOp::DeleteCols) => {
            (Cmd::Table(TableOp::Delete), true)
        }
        Cmd::Table(TableOp::SortAscending | TableOp::SortDescending | TableOp::FilterColumn) => {
            (cmd, true)
        }
        other => (other, false),
    };
    let from_table = || {
        best_stroke(
            tables
                .table
                .iter()
                .filter(|(_, binding)| **binding == Binding::Run(target))
                .map(|(stroke, _)| *stroke),
            |stroke| defaults.table.get(stroke) == Some(&Binding::Run(target)),
            TABLE_LABEL_KEYS,
        )
    };
    let from_text = || {
        best_stroke(
            tables
                .text
                .iter()
                .filter(|(_, bound)| **bound == target)
                .map(|(stroke, _)| *stroke),
            |stroke| defaults.text.get(stroke) == Some(&target),
            &[],
        )
    };
    let found = if table_first {
        from_table().or_else(from_text)
    } else {
        from_text()
    };
    found.map(|stroke| stroke.label())
}

/// 表示に出すキー: 候補の順(`shortcut_label_in` の 1・2・3)で先のもの。`is_default` は、そのキーとコマンドの組が
/// 既定の表にあるか
///
/// `extra` は、`LABEL_ORDER` に無くても 1 の候補に数えるキー(表形式表示の表だけにある既定のキー)
fn best_stroke(
    strokes: impl Iterator<Item = S>,
    is_default: impl Fn(&S) -> bool,
    extra: &[S],
) -> Option<S> {
    strokes
        .filter(|stroke| !stroke.base.is_mouse())
        .filter_map(|stroke| {
            let rank = if let Some(at) = LABEL_ORDER.iter().position(|s| *s == stroke) {
                (0, at)
            } else if let Some(at) = extra.iter().position(|s| *s == stroke) {
                (0, LABEL_ORDER.len() + at)
            } else if let Some(at) = ADDED_KEY_ROWS.iter().position(|(s, _)| *s == stroke) {
                (1, at)
            } else if !is_default(&stroke) {
                (2, stroke.list_rank())
            } else {
                return None;
            };
            Some((rank, stroke))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, stroke)| stroke)
}

/// キー割り当て一覧(クリップボードへコピーする文字列)。1 行目は本文の見出し、続けて本文の割り当てを
/// 「キー名\tコマンド名」形式で 1 行ずつ出力し、次に表形式表示の見出しと行(「何もしない」を含む)を出力する。
/// 順序は修飾の組み合わせごとの 91 キー順。改行は CRLF で末尾行にも付ける
pub(crate) fn bindings_list_text(tables: &KeyTables) -> String {
    let mut out = String::new();
    push_list_line(&mut out, tr(Id::BindingsHeadingText));
    for stroke in S::all_in_order() {
        if let Some(cmd) = tables.text.get(&stroke) {
            push_binding_line(&mut out, stroke, command_name(*cmd));
        }
    }
    push_list_line(&mut out, tr(Id::BindingsHeadingTable));
    for stroke in S::all_in_order() {
        match tables.table.get(&stroke) {
            Some(Binding::Run(cmd)) => push_binding_line(&mut out, stroke, command_name(*cmd)),
            Some(Binding::Nothing) => {
                push_binding_line(
                    &mut out,
                    stroke,
                    Some(tr(Id::BindingsDoNothing).to_string()),
                );
            }
            None => {}
        }
    }
    out
}

/// コマンドの表示名(名前の表に行が無ければ None)
fn command_name(cmd: Cmd) -> Option<String> {
    row_of_command(cmd).map(row_label)
}

fn push_list_line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push_str(LIST_LINE_BREAK);
}

/// 「キーの名前、タブ、コマンドの名前」の 1 行を足す(コマンドの名前が無ければ足さない)
fn push_binding_line(out: &mut String, stroke: S, name: Option<String>) {
    let Some(name) = name else { return };
    out.push_str(&stroke.display_label());
    out.push(LIST_SEPARATOR);
    push_list_line(out, &name);
}

/// アプリが自分のキーに使う Alt+文字(メニューバーにアクセスキーが無いもの。OS の警告音を止めるため、platform に渡す)。
/// 今の表の集まり(`app_alt_keys_in`)
pub(crate) fn app_alt_keys() -> Vec<char> {
    app_alt_keys_in(&current())
}

/// 表 `tables` において、アプリが自前で処理する Alt+文字(本文・表形式表示の表で、
/// Alt 単独・Shift+Alt に割り当てられた英小文字・数字・記号)。文字コード順・重複なし
pub(crate) fn app_alt_keys_in(tables: &KeyTables) -> Vec<char> {
    let mut keys: Vec<char> = tables
        .text
        .keys()
        .chain(tables.table.keys())
        .filter(|stroke| stroke.alt && !stroke.ctrl)
        .filter_map(|stroke| match stroke.base {
            K::Letter(c) => Some(c.to_ascii_lowercase()),
            K::Digit(d) => Some(char::from(b'0' + d)),
            K::Symbol(c) => Some(c),
            _ => None,
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// OS が先に取るキー(Alt を含む F4、F10)のうち、表 `tables` の本文の表・表形式表示の表(何もしない行も)に
/// 行のあるもの。重ならず、一覧の並び(`list_rank`)の順
pub(crate) fn os_key_strokes(tables: &KeyTables) -> Vec<S> {
    let mut strokes: Vec<S> = tables
        .text
        .keys()
        .chain(tables.table.keys())
        .copied()
        .filter(|stroke| stroke.os_key().is_some())
        .collect();
    strokes.sort_unstable_by_key(S::list_rank);
    strokes.dedup();
    strokes
}

/// ファンクションキー `index`(0 から。12 個より外は最後のキー)と修飾キー(Shift・Ctrl・Alt だけを見る)の組み合わせの、
/// キーの表示
pub(crate) fn function_key_label(index: usize, mods: ModifiersState) -> String {
    let last = usize::from(FUNCTION_KEY_COUNT) - 1;
    let number = u8::try_from(index.min(last) + 1).unwrap_or(FUNCTION_KEY_COUNT);
    stroke_with_mods(K::F(number), mods).label()
}

/// ファンクションキー `index`(0 から)と修飾キーの組のキー。12 個より外は None
pub(crate) fn function_key_stroke(index: usize, mods: ModifiersState) -> Option<S> {
    let number = u8::try_from(index.checked_add(1)?).ok()?;
    (number <= FUNCTION_KEY_COUNT).then(|| stroke_with_mods(K::F(number), mods))
}

/// キーに、押している修飾キー(Shift・Ctrl・Alt だけを見る)を付ける
pub(crate) fn stroke_with_mods(base: K, mods: ModifiersState) -> S {
    S::new(mods.shift_key(), mods.control_key(), mods.alt_key(), base)
}

// ---- 定義テーブル記述用のヘルパー ----

pub(crate) const fn edit(command: Command) -> Cmd {
    Cmd::Edit(command)
}

/// 矩形を選びながら動く
pub(crate) const fn box_move(kind: M) -> Cmd {
    Cmd::Edit(Command::BoxMove(kind))
}

pub(crate) const fn indent(space: bool, reverse: bool) -> Cmd {
    Cmd::Edit(Command::Indent { space, reverse })
}

const fn cell(key: TableKey) -> Binding {
    Binding::Run(Cmd::Cell(key))
}

/// 表のペインで、今のセルを 1 つ動かす
const fn step(dx: i32, dy: i32, extend: bool) -> Binding {
    cell(TableKey::Move {
        mv: Move::Step { dx, dy },
        extend,
    })
}

/// 表のペインで、今のセルをその向きの表の端まで動かす
const fn edge(dx: i32, dy: i32, extend: bool) -> Binding {
    cell(TableKey::Move {
        mv: Move::Edge { dx, dy },
        extend,
    })
}

/// 表のペインで、今のセルを動かす
const fn goto(target: Move, extend: bool) -> Binding {
    cell(TableKey::Move { mv: target, extend })
}

const NOTHING: Binding = Binding::Nothing;

// ---- 本文の表の既定 ----

/// ファンクションキー。Alt が付いても、Shift・Ctrl の組が同じなら同じコマンドになるキーは、Alt 付きの行も持つ
const F_KEY_ROWS: &[(S, Cmd)] = &[
    (S::plain(K::F(1)), Cmd::ExtHtmlHelp),
    (S::c(K::F(1)), Cmd::ExtHelp),
    (S::a(K::F(1)), Cmd::Manual(ManualPage::Contents)),
    (S::sa(K::F(1)), Cmd::Manual(ManualPage::Search)),
    (S::plain(K::F(2)), Cmd::BookmarkNext),
    (S::s(K::F(2)), Cmd::BookmarkPrev),
    (S::c(K::F(2)), Cmd::BookmarkToggle),
    (S::sc(K::F(2)), Cmd::BookmarkClear),
    (S::a(K::F(2)), Cmd::BookmarkList),
    (S::plain(K::F(3)), Cmd::FindNext),
    (S::s(K::F(3)), Cmd::FindPrev),
    (S::c(K::F(3)), Cmd::MarkToggle),
    (S::sc(K::F(3)), Cmd::SearchStartReturn),
    (S::a(K::F(3)), Cmd::FindNext),
    (S::sa(K::F(3)), Cmd::FindPrev),
    (S::ca(K::F(3)), Cmd::MarkToggle),
    (S::plain(K::F(4)), Cmd::Split(SplitMenu::Horz)),
    (S::s(K::F(4)), Cmd::Split(SplitMenu::Vert)),
    (S::sa(K::F(4)), Cmd::CloseAll),
    (S::plain(K::F(5)), Cmd::Redraw),
    (S::s(K::F(5)), Cmd::ToggleTable),
    (S::c(K::F(5)), Cmd::ExecCommand),
    (S::a(K::F(5)), Cmd::DecodeSave { uu: true }),
    (S::ca(K::F(5)), line(LineOp::TabsToSpaces)),
    (S::sca(K::F(5)), line(LineOp::SpacesToTabs)),
    (
        S::plain(K::F(6)),
        edit(Command::BeginSelect { boxed: false }),
    ),
    (S::s(K::F(6)), edit(Command::BeginSelect { boxed: true })),
    (S::c(K::F(6)), chars(CharConv::Lower)),
    (S::a(K::F(6)), Cmd::DecodeSave { uu: false }),
    (S::c(K::F(7)), chars(CharConv::Upper)),
    (S::a(K::F(7)), conv(Conversion::Utf7ToSjis)),
    (S::sa(K::F(7)), conv(Conversion::SjisToUtf7)),
    (S::s(K::F(8)), Cmd::CopyAs(CopyKind::Crlf)),
    (S::c(K::F(8)), chars(CharConv::ToHalf)),
    (S::a(K::F(8)), conv(Conversion::Utf8ToSjis)),
    (S::sa(K::F(8)), conv(Conversion::SjisToUtf8)),
    (S::s(K::F(9)), Cmd::PasteBox),
    (S::c(K::F(9)), chars(CharConv::ToFullKatakana)),
    (S::a(K::F(9)), conv(Conversion::Utf16ToSjis)),
    (S::s(K::F(10)), line(LineOp::RowDuplicate)),
    (S::c(K::F(10)), chars(CharConv::ToFullHiragana)),
    (S::a(K::F(10)), conv(Conversion::EucToSjis)),
    (S::sa(K::F(10)), conv(Conversion::SjisToEuc)),
    (S::plain(K::F(11)), Cmd::Outline),
    (S::s(K::F(11)), Cmd::SqlPlusActivate),
    (S::c(K::F(11)), chars(CharConv::HalfKatakanaToFullKatakana)),
    (S::a(K::F(11)), conv(Conversion::MailToSjis)),
    (S::sa(K::F(11)), conv(Conversion::SjisToJis)),
    (S::plain(K::F(12)), Cmd::TagJump),
    (S::s(K::F(12)), Cmd::TagJumpBack),
    (S::c(K::F(12)), chars(CharConv::HalfKatakanaToFullHiragana)),
    (S::a(K::F(12)), conv(Conversion::AutoToSjis)),
];

/// 名前のあるキーのうち、移動のキー以外(Tab・Esc・Backspace・Insert・Delete・Space・Enter)。
/// 修飾の一部を見ずに当たるキーは、当たる組み合わせの行をすべて持つ
const NAMED_KEY_ROWS: &[(S, Cmd)] = &[
    (S::plain(K::Tab), edit(Command::Tab)),
    (S::a(K::Tab), edit(Command::Tab)),
    (S::s(K::Tab), indent(false, true)),
    (S::c(K::Tab), Cmd::NextWindow),
    (S::sc(K::Tab), Cmd::PrevWindow),
    (S::plain(K::Esc), Cmd::Cancel),
    (S::s(K::Esc), Cmd::Cancel),
    (S::c(K::Esc), Cmd::Cancel),
    (S::sc(K::Esc), Cmd::Cancel),
    (S::a(K::Esc), Cmd::Cancel),
    (S::sa(K::Esc), Cmd::Cancel),
    (S::ca(K::Esc), Cmd::Cancel),
    (S::sca(K::Esc), Cmd::Cancel),
    (S::plain(K::Backspace), edit(Command::Backspace)),
    (S::s(K::Backspace), edit(Command::Backspace)),
    (S::a(K::Backspace), edit(Command::Backspace)),
    (S::sa(K::Backspace), edit(Command::Backspace)),
    (S::c(K::Backspace), edit(Command::DeleteWordLeft)),
    (S::sc(K::Backspace), edit(Command::DeleteWordLeft)),
    (S::ca(K::Backspace), edit(Command::DeleteWordLeft)),
    (S::sca(K::Backspace), edit(Command::DeleteWordLeft)),
    (S::plain(K::Insert), edit(Command::ToggleOverwrite)),
    (S::a(K::Insert), edit(Command::ToggleOverwrite)),
    (S::plain(K::Delete), edit(Command::Delete)),
    (S::a(K::Delete), edit(Command::Delete)),
    (S::sa(K::Delete), edit(Command::Delete)),
    (S::c(K::Delete), edit(Command::DeleteWordRight)),
    (S::sc(K::Delete), edit(Command::DeleteWordRight)),
    (S::ca(K::Delete), edit(Command::DeleteWordRight)),
    (S::sca(K::Delete), edit(Command::DeleteWordRight)),
    // Space・Shift+Space は 2 行以上の選択のときだけ字下げになる(それ以外は空白の入力)
    (S::plain(K::Space), indent(true, false)),
    (S::s(K::Space), indent(true, true)),
    (S::c(K::Space), Cmd::Complete),
    (S::plain(K::Enter), edit(Command::Newline)),
    (S::s(K::Enter), edit(Command::Newline)),
    (S::sa(K::Enter), edit(Command::Newline)),
    (S::a(K::Enter), Cmd::FileProperties),
    (S::c(K::Enter), Cmd::Compare),
];

/// 移動のキー(矢印・Home・End・PageUp・PageDown)。Alt 付きは矩形を選びながら動く
const MOVE_KEY_ROWS: &[(S, Cmd)] = &[
    (S::plain(K::Left), mv(M::Left, false)),
    (S::s(K::Left), mv(M::Left, true)),
    (S::c(K::Left), mv(M::WordLeft, false)),
    (S::sc(K::Left), mv(M::WordLeft, true)),
    (S::a(K::Left), box_move(M::Left)),
    (S::sa(K::Left), box_move(M::Left)),
    (S::ca(K::Left), box_move(M::WordLeft)),
    (S::sca(K::Left), box_move(M::WordLeft)),
    (S::plain(K::Right), mv(M::Right, false)),
    (S::s(K::Right), mv(M::Right, true)),
    (S::c(K::Right), mv(M::WordRight, false)),
    (S::sc(K::Right), mv(M::WordRight, true)),
    (S::a(K::Right), box_move(M::Right)),
    (S::sa(K::Right), box_move(M::Right)),
    (S::ca(K::Right), box_move(M::WordRight)),
    (S::sca(K::Right), Cmd::MaximizeHorizontally),
    (S::plain(K::Up), mv(M::Up, false)),
    (S::s(K::Up), mv(M::Up, true)),
    (S::c(K::Up), Cmd::ScrollLines(-1)),
    (S::sc(K::Up), mv(M::Up2, true)),
    (S::a(K::Up), box_move(M::Up)),
    (S::sa(K::Up), line(LineOp::LineMove { up: true })),
    (S::ca(K::Up), Cmd::ScrollLines(-1)),
    (S::sca(K::Up), Cmd::MaximizeVertically),
    (S::plain(K::Down), mv(M::Down, false)),
    (S::s(K::Down), mv(M::Down, true)),
    (S::c(K::Down), Cmd::ScrollLines(1)),
    (S::sc(K::Down), mv(M::Down2, true)),
    (S::a(K::Down), box_move(M::Down)),
    (S::sa(K::Down), line(LineOp::LineMove { up: false })),
    (S::ca(K::Down), Cmd::ScrollLines(1)),
    (S::sca(K::Down), Cmd::MinimizeAll),
    (S::plain(K::Home), mv(M::LineStart, false)),
    (S::s(K::Home), mv(M::LineStart, true)),
    (S::c(K::Home), mv(M::DocStart, false)),
    (S::sc(K::Home), mv(M::DocStart, true)),
    (S::a(K::Home), box_move(M::LineStart)),
    (S::sa(K::Home), box_move(M::LineStart)),
    (S::ca(K::Home), box_move(M::DocStart)),
    (S::sca(K::Home), box_move(M::DocStart)),
    (S::plain(K::End), mv(M::LineEnd, false)),
    (S::s(K::End), mv(M::LineEnd, true)),
    (S::c(K::End), mv(M::DocEnd, false)),
    (S::sc(K::End), mv(M::DocEnd, true)),
    (S::a(K::End), box_move(M::LineEnd)),
    (S::sa(K::End), box_move(M::LineEnd)),
    (S::ca(K::End), box_move(M::DocEnd)),
    (S::sca(K::End), box_move(M::DocEnd)),
    (S::plain(K::PageUp), mv(M::PageUp, false)),
    (S::s(K::PageUp), mv(M::PageUp, true)),
    (S::c(K::PageUp), mv(M::HalfPageUp, false)),
    (S::sc(K::PageUp), mv(M::HalfPageUp, true)),
    (S::a(K::PageUp), box_move(M::PageUp)),
    (S::sa(K::PageUp), box_move(M::PageUp)),
    (S::ca(K::PageUp), mv(M::HalfPageUp, false)),
    (S::sca(K::PageUp), mv(M::HalfPageUp, true)),
    (S::plain(K::PageDown), mv(M::PageDown, false)),
    (S::s(K::PageDown), mv(M::PageDown, true)),
    (S::c(K::PageDown), mv(M::HalfPageDown, false)),
    (S::sc(K::PageDown), mv(M::HalfPageDown, true)),
    (S::a(K::PageDown), box_move(M::PageDown)),
    (S::sa(K::PageDown), box_move(M::PageDown)),
    (S::ca(K::PageDown), mv(M::HalfPageDown, false)),
    (S::sca(K::PageDown), mv(M::HalfPageDown, true)),
];

/// Ctrl・Shift+Ctrl の英字・数字・記号・テンキー。Ctrl+記号のうち、記号のキーで当たるものは、修飾を外して届く文字で見る
const CTRL_KEY_ROWS: &[(S, Cmd)] = &[
    (S::c(K::Letter('A')), edit(Command::SelectAll)),
    (S::sc(K::Letter('A')), edit(Command::SelectAll)),
    (S::c(K::Letter('B')), Cmd::Browse),
    (S::c(K::Letter('C')), Cmd::Copy),
    (S::sc(K::Letter('C')), Cmd::Copy),
    (S::c(K::Letter('D')), range(RangeKind::Word, true)),
    (S::sc(K::Letter('D')), range(RangeKind::Word, false)),
    (S::c(K::Letter('E')), Cmd::RowCut),
    (S::sc(K::Letter('E')), line(LineOp::RowDelete)),
    (S::c(K::Letter('F')), Cmd::FindPanel),
    (S::c(K::Letter('G')), Cmd::GrepPanel),
    (S::c(K::Letter('H')), Cmd::CenterLine),
    (S::sc(K::Letter('H')), Cmd::OpenHeaderSource),
    (S::c(K::Letter('I')), line(LineOp::RowDuplicate)),
    (S::c(K::Letter('J')), Cmd::JumpPanel),
    (S::c(K::Letter('K')), range(RangeKind::ToLineEnd, true)),
    (S::sc(K::Letter('K')), range(RangeKind::ToLineEnd, false)),
    (S::c(K::Letter('N')), Cmd::New),
    (S::c(K::Letter('O')), Cmd::Open),
    (S::c(K::Letter('R')), Cmd::ReplacePanel),
    (S::c(K::Letter('S')), Cmd::Save),
    (S::sc(K::Letter('S')), Cmd::SaveAs),
    (S::c(K::Letter('T')), Cmd::TagJump),
    (S::sc(K::Letter('T')), Cmd::TagJumpBack),
    (S::c(K::Letter('U')), range(RangeKind::ToLineHead, true)),
    (S::sc(K::Letter('U')), range(RangeKind::ToLineHead, false)),
    (S::c(K::Letter('V')), Cmd::Paste),
    (S::sc(K::Letter('V')), Cmd::Paste),
    (S::c(K::Letter('W')), Cmd::SelectWord),
    (S::sc(K::Letter('W')), Cmd::SelectNextMatch),
    (S::c(K::Letter('X')), Cmd::Cut),
    (S::sc(K::Letter('X')), Cmd::Cut),
    (S::c(K::Letter('Y')), edit(Command::Redo)),
    (S::c(K::Letter('Z')), edit(Command::Undo)),
    (S::sc(K::Letter('Z')), edit(Command::Redo)),
    (S::c(K::Digit(4)), Cmd::TypeList),
    (S::c(K::Digit(5)), Cmd::TypeSettings),
    (S::c(K::Digit(6)), Cmd::CommonSettings),
    (S::c(K::Digit(7)), Cmd::FontSettings),
    // 英語の配列の Shift+Ctrl+2・Shift+Ctrl+6 は、`@`・`^` と同じキー
    (S::sc(K::Digit(2)), Cmd::CopyAs(CopyKind::SelectedLines)),
    (S::sc(K::Digit(6)), Cmd::CopyAs(CopyKind::PathWithPos)),
    (S::c(K::Symbol('-')), Cmd::CopyFileName),
    (S::sc(K::Symbol('-')), Cmd::Split(SplitMenu::Horz)),
    (S::c(K::Symbol('^')), Cmd::CopyAs(CopyKind::PathWithPos)),
    (S::sc(K::Symbol('^')), Cmd::CopyAs(CopyKind::PathWithPos)),
    (S::c(K::Symbol('\\')), Cmd::CopyFilePath),
    (S::sc(K::Symbol('\\')), Cmd::Split(SplitMenu::Vert)),
    (S::c(K::Symbol('@')), Cmd::CopyAs(CopyKind::SelectedLines)),
    (S::sc(K::Symbol('@')), Cmd::CopyAs(CopyKind::SelectedLines)),
    (S::c(K::Symbol('[')), Cmd::BracketMatch),
    (S::c(K::Symbol(']')), Cmd::BracketMatch),
    (S::sc(K::Symbol(';')), Cmd::Split(SplitMenu::Both)),
    (S::c(K::Symbol(':')), Cmd::CopyAs(CopyKind::Numbered)),
    (S::sc(K::Symbol(':')), Cmd::CopyAs(CopyKind::Numbered)),
    (S::c(K::Symbol('.')), Cmd::CopyAs(CopyKind::Quoted)),
    (S::c(K::Symbol('/')), Cmd::Complete),
    (S::sc(K::Symbol('=')), Cmd::Table(TableOp::Insert)),
    (S::c(K::NumPlus), Cmd::Table(TableOp::Insert)),
    (S::sc(K::NumPlus), Cmd::Table(TableOp::Insert)),
    (S::c(K::NumMinus), Cmd::CopyFileName),
    (S::sc(K::NumMinus), Cmd::Split(SplitMenu::Horz)),
];

/// Alt が付く英字・記号。Ctrl+Alt の組は、AltGr で別の文字が出る配列では、その文字になるので当たらない
const ALT_KEY_ROWS: &[(S, Cmd)] = &[
    (S::a(K::Letter('P')), Cmd::JumpHistoryPrev),
    (S::a(K::Letter('N')), Cmd::JumpHistoryNext),
    (S::a(K::Letter('L')), line(LineOp::TrimBlank { head: true })),
    (
        S::a(K::Letter('R')),
        line(LineOp::TrimBlank { head: false }),
    ),
    (
        S::a(K::Letter('A')),
        line(LineOp::Sort { descending: false }),
    ),
    (
        S::a(K::Letter('D')),
        line(LineOp::Sort { descending: true }),
    ),
    (S::a(K::Letter('M')), line(LineOp::RemoveDuplicates)),
    (S::sa(K::Letter('I')), Cmd::CursorsAtLineEnds),
    (S::a(K::Symbol(';')), Cmd::InsertDateTime { time: false }),
    (S::a(K::Symbol(':')), Cmd::InsertDateTime { time: true }),
    // `:` は、配列によって Shift が付いて届く
    (S::sa(K::Symbol(':')), Cmd::InsertDateTime { time: true }),
    (S::ca(K::Letter('X')), Cmd::Wrap(WrapMode::None)),
    (
        S::ca(K::Letter('S')),
        Cmd::Wrap(WrapMode::Column(WRAP_COLUMN_FROM_SETTINGS)),
    ),
    (S::ca(K::Letter('W')), Cmd::Wrap(WrapMode::Window)),
    (S::ca(K::Letter('E')), Cmd::Cascade),
    (S::ca(K::Letter('H')), Cmd::TileStacked),
    (S::ca(K::Letter('T')), Cmd::TileSideBySide),
    (S::ca(K::Letter('L')), chars(CharConv::Lower)),
    (S::sca(K::Letter('L')), chars(CharConv::Upper)),
];

/// 既定の本文テーブルに追加したキー(切り取り・コピー・貼り付けの別キー、表示トグル、右クリックメニュー、
/// 閉じて開く・終了・開き直す・バージョン情報・折り返し桁数切り替えなど)。メニューのショートカット表示では
/// `LABEL_ORDER` の次の優先度となり、この定義順で選択される
const ADDED_KEY_ROWS: &[(S, Cmd)] = &[
    (S::plain(K::F(7)), Cmd::Cut),
    (S::s(K::Delete), Cmd::Cut),
    (S::plain(K::F(8)), Cmd::Copy),
    (S::c(K::Insert), Cmd::Copy),
    (S::plain(K::F(9)), Cmd::Paste),
    (S::s(K::Insert), Cmd::Paste),
    (S::c(K::Digit(1)), Cmd::ToggleToolbar),
    (S::c(K::Digit(2)), Cmd::ToggleFunctionKeys),
    (S::c(K::Digit(3)), Cmd::ToggleStatusBar),
    (S::c(K::Letter('Q')), Cmd::CopyKeyBindings),
    (S::sc(K::Letter('M')), Cmd::KeyMacroRecord),
    (S::sc(K::Letter('L')), Cmd::KeyMacroRun),
    (S::c(K::Letter('M')), Cmd::KeyMacroSave),
    (S::c(K::Letter('L')), Cmd::KeyMacroLoad),
    (S::a(K::Digit(1)), Cmd::UserMenu(1)),
    (S::a(K::Digit(2)), Cmd::UserMenu(2)),
    (S::a(K::Digit(3)), Cmd::UserMenu(3)),
    (S::a(K::Digit(4)), Cmd::UserMenu(4)),
    (S::a(K::Digit(5)), Cmd::UserMenu(5)),
    (S::a(K::Digit(6)), Cmd::UserMenu(6)),
    (S::a(K::Digit(7)), Cmd::UserMenu(7)),
    (S::a(K::Digit(8)), Cmd::UserMenu(8)),
    (S::a(K::Digit(9)), Cmd::UserMenu(9)),
    (S::a(K::Digit(0)), Cmd::UserMenu(10)),
    (S::sa(K::Digit(1)), Cmd::UserMenu(11)),
    (S::sa(K::Digit(2)), Cmd::UserMenu(12)),
    (S::sa(K::Digit(3)), Cmd::UserMenu(13)),
    (S::sa(K::Digit(4)), Cmd::UserMenu(14)),
    (S::sa(K::Digit(5)), Cmd::UserMenu(15)),
    (S::sa(K::Digit(6)), Cmd::UserMenu(16)),
    (S::sa(K::Digit(7)), Cmd::UserMenu(17)),
    (S::sa(K::Digit(8)), Cmd::UserMenu(18)),
    (S::sa(K::Digit(9)), Cmd::UserMenu(19)),
    (S::sa(K::Digit(0)), Cmd::UserMenu(20)),
    (S::sc(K::Digit(1)), Cmd::UserMenu(21)),
    (S::sc(K::Digit(3)), Cmd::UserMenu(23)),
    (S::sc(K::Digit(4)), Cmd::TabMenu),
    (S::plain(K::Apps), Cmd::ContextMenu),
    (S::s(K::Apps), Cmd::ContextMenu),
    (S::c(K::Apps), Cmd::ContextMenu),
    (S::sc(K::Apps), Cmd::ContextMenu),
    (S::a(K::Apps), Cmd::ContextMenu),
    (S::sa(K::Apps), Cmd::ContextMenu),
    (S::ca(K::Apps), Cmd::ContextMenu),
    (S::sca(K::Apps), Cmd::ContextMenu),
    (S::sc(K::F(4)), Cmd::CloseAndOpen),
    (S::ca(K::F(4)), Cmd::ExitApp),
    (S::ca(K::F(7)), Cmd::Reopen(CharCode::Utf7)),
    (S::ca(K::F(8)), Cmd::Reopen(CharCode::Utf8)),
    (S::ca(K::F(9)), Cmd::Reopen(CharCode::Utf16Le)),
    (S::ca(K::F(10)), Cmd::Reopen(CharCode::EucJp)),
    (S::ca(K::F(11)), Cmd::Reopen(CharCode::Jis)),
    (S::ca(K::F(12)), Cmd::Reopen(CharCode::Sjis)),
    (S::sc(K::F(1)), Cmd::About),
    (S::ca(K::Letter('U')), Cmd::CycleWrapColumn),
];

/// 既定の本文の表にある、マウスのキー(右クリックはどの修飾でも右クリックメニュー、Alt が付かないダブル・トリプル・
/// クアドラプルクリックは単語・行・全体の選択)。マウスのキーは本文の表だけにあり、本文の上でだけ効く。
/// メニューの右のキーの表示には出ない
const MOUSE_KEY_ROWS: &[(S, Cmd)] = &[
    (S::plain(K::RightClick), Cmd::ContextMenu),
    (S::s(K::RightClick), Cmd::ContextMenu),
    (S::c(K::RightClick), Cmd::ContextMenu),
    (S::sc(K::RightClick), Cmd::ContextMenu),
    (S::a(K::RightClick), Cmd::ContextMenu),
    (S::sa(K::RightClick), Cmd::ContextMenu),
    (S::ca(K::RightClick), Cmd::ContextMenu),
    (S::sca(K::RightClick), Cmd::ContextMenu),
    (S::plain(K::DoubleClick), Cmd::SelectWord),
    (S::s(K::DoubleClick), Cmd::SelectWord),
    (S::c(K::DoubleClick), Cmd::SelectWord),
    (S::sc(K::DoubleClick), Cmd::SelectWord),
    (S::plain(K::TripleClick), Cmd::SelectLine),
    (S::s(K::TripleClick), Cmd::SelectLine),
    (S::c(K::TripleClick), Cmd::SelectLine),
    (S::sc(K::TripleClick), Cmd::SelectLine),
    (S::plain(K::QuadClick), edit(Command::SelectAll)),
    (S::s(K::QuadClick), edit(Command::SelectAll)),
    (S::c(K::QuadClick), edit(Command::SelectAll)),
    (S::sc(K::QuadClick), edit(Command::SelectAll)),
];

// ---- 表形式表示の表の既定 ----

/// 表のペインで、本文の表と違う結果になるキー。Alt+矢印・修飾なしの End などは、何もせずに受ける
const TABLE_KEY_ROWS: &[(S, Binding)] = &[
    (S::plain(K::Left), step(-1, 0, false)),
    (S::s(K::Left), step(-1, 0, true)),
    (S::c(K::Left), edge(-1, 0, false)),
    (S::sc(K::Left), edge(-1, 0, true)),
    (S::a(K::Left), NOTHING),
    (S::sa(K::Left), NOTHING),
    (S::ca(K::Left), NOTHING),
    (S::sca(K::Left), NOTHING),
    (S::plain(K::Right), step(1, 0, false)),
    (S::s(K::Right), step(1, 0, true)),
    (S::c(K::Right), edge(1, 0, false)),
    (S::sc(K::Right), edge(1, 0, true)),
    (S::a(K::Right), NOTHING),
    (S::sa(K::Right), NOTHING),
    (S::ca(K::Right), NOTHING),
    (S::sca(K::Right), NOTHING),
    (S::plain(K::Up), step(0, -1, false)),
    (S::s(K::Up), step(0, -1, true)),
    (S::c(K::Up), edge(0, -1, false)),
    (S::sc(K::Up), edge(0, -1, true)),
    (S::a(K::Up), NOTHING),
    (S::sa(K::Up), NOTHING),
    (S::ca(K::Up), NOTHING),
    (S::sca(K::Up), NOTHING),
    (S::plain(K::Down), step(0, 1, false)),
    (S::s(K::Down), step(0, 1, true)),
    (S::c(K::Down), edge(0, 1, false)),
    (S::sc(K::Down), edge(0, 1, true)),
    // Alt+↓ は列の絞り込みのダイアログを開く
    (
        S::a(K::Down),
        Binding::Run(Cmd::Table(TableOp::FilterColumn)),
    ),
    (S::sa(K::Down), NOTHING),
    (S::ca(K::Down), NOTHING),
    (S::sca(K::Down), NOTHING),
    (S::plain(K::Home), goto(Move::LineHome, false)),
    (S::s(K::Home), goto(Move::LineHome, true)),
    (S::c(K::Home), goto(Move::DocHome, false)),
    (S::sc(K::Home), goto(Move::DocHome, true)),
    (S::plain(K::End), NOTHING),
    (S::s(K::End), NOTHING),
    (S::c(K::End), goto(Move::DocEnd, false)),
    (S::sc(K::End), goto(Move::DocEnd, true)),
    (S::a(K::End), NOTHING),
    (S::sa(K::End), NOTHING),
    (S::ca(K::End), NOTHING),
    (S::sca(K::End), NOTHING),
    (
        S::plain(K::PageUp),
        goto(Move::PageRows { forward: false }, false),
    ),
    (
        S::s(K::PageUp),
        goto(Move::PageRows { forward: false }, true),
    ),
    (
        S::a(K::PageUp),
        goto(Move::PageCols { forward: false }, false),
    ),
    (
        S::sa(K::PageUp),
        goto(Move::PageCols { forward: false }, true),
    ),
    (
        S::plain(K::PageDown),
        goto(Move::PageRows { forward: true }, false),
    ),
    (
        S::s(K::PageDown),
        goto(Move::PageRows { forward: true }, true),
    ),
    (
        S::a(K::PageDown),
        goto(Move::PageCols { forward: true }, false),
    ),
    (
        S::sa(K::PageDown),
        goto(Move::PageCols { forward: true }, true),
    ),
    (S::plain(K::Enter), goto(Move::Enter { back: false }, false)),
    (S::s(K::Enter), goto(Move::Enter { back: true }, false)),
    (S::plain(K::Tab), goto(Move::Tab { back: false }, false)),
    (S::s(K::Tab), goto(Move::Tab { back: true }, false)),
    (S::c(K::Space), cell(TableKey::Select(Select::Column))),
    (S::s(K::Space), cell(TableKey::Select(Select::Row))),
    (S::plain(K::Esc), cell(TableKey::Select(Select::Clear))),
    (S::plain(K::F(2)), cell(TableKey::Edit)),
    (S::plain(K::Backspace), cell(TableKey::Erase)),
    (S::plain(K::Delete), cell(TableKey::ClearCells)),
    (S::c(K::Letter('A')), cell(TableKey::Select(Select::All))),
    // Ctrl+- は、表の行か列を削除する(本文では、このファイル名をコピーする)
    (
        S::c(K::Symbol('-')),
        Binding::Run(Cmd::Table(TableOp::Delete)),
    ),
    (S::c(K::NumMinus), Binding::Run(Cmd::Table(TableOp::Delete))),
    // Alt+A・Alt+D は、本文では行のソート。表のペインでは、今のセルの列での並べ替え
    (
        S::a(K::Letter('A')),
        Binding::Run(Cmd::Table(TableOp::SortAscending)),
    ),
    (
        S::a(K::Letter('D')),
        Binding::Run(Cmd::Table(TableOp::SortDescending)),
    ),
    // 本文のコピーの Ctrl+記号は、表のペインでは何もしない
    (S::c(K::Symbol('@')), NOTHING),
    (S::sc(K::Symbol('@')), NOTHING),
    (S::sc(K::Digit(2)), NOTHING),
    (S::c(K::Symbol('.')), NOTHING),
    (S::c(K::Symbol(':')), NOTHING),
    (S::sc(K::Symbol(':')), NOTHING),
    (S::c(K::Symbol('\\')), NOTHING),
    (S::c(K::Symbol('^')), NOTHING),
    (S::sc(K::Symbol('^')), NOTHING),
    (S::sc(K::Digit(6)), NOTHING),
    (S::c(K::Symbol('/')), NOTHING),
];

// ---- キーの表示の順 ----

/// 同じコマンドに複数のキーがあるときに、表示に出すキーを選ぶ順(先のものを出す。ここに無いキーは、あとの順)
/// 表形式表示の表の既定のキーのうち、キーの表示に出すもの(`LABEL_ORDER` の次に、この並びの順で選ぶ)
const TABLE_LABEL_KEYS: &[S] = &[S::a(K::Down)];

const LABEL_ORDER: &[S] = &[
    S::c(K::Letter('N')),
    S::c(K::Letter('O')),
    S::c(K::Letter('S')),
    S::sc(K::Letter('S')),
    S::c(K::Letter('B')),
    S::a(K::Enter),
    S::plain(K::F(5)),
    S::c(K::Letter('Z')),
    S::c(K::Letter('Y')),
    S::c(K::Letter('X')),
    S::c(K::Letter('C')),
    S::c(K::Letter('V')),
    S::plain(K::Delete),
    S::c(K::Letter('A')),
    S::s(K::F(9)),
    S::c(K::Backspace),
    S::c(K::Delete),
    S::plain(K::Tab),
    S::s(K::Tab),
    S::plain(K::Insert),
    S::c(K::Letter('F')),
    S::plain(K::F(3)),
    S::s(K::F(3)),
    S::c(K::Letter('R')),
    S::c(K::F(3)),
    S::sc(K::F(3)),
    S::a(K::Letter('P')),
    S::a(K::Letter('N')),
    S::c(K::F(2)),
    S::plain(K::F(2)),
    S::s(K::F(2)),
    S::sc(K::F(2)),
    S::a(K::F(2)),
    S::plain(K::F(11)),
    S::plain(K::F(12)),
    S::s(K::F(12)),
    S::c(K::Letter('J')),
    S::c(K::Letter('G')),
    S::c(K::Symbol('[')),
    S::c(K::Digit(4)),
    S::c(K::Digit(5)),
    S::c(K::Digit(6)),
    S::c(K::Digit(7)),
    S::ca(K::Letter('X')),
    S::ca(K::Letter('S')),
    S::ca(K::Letter('W')),
    S::sa(K::F(4)),
    S::plain(K::F(4)),
    S::s(K::F(4)),
    S::s(K::F(5)),
    S::c(K::F(5)),
    S::plain(K::F(1)),
    S::c(K::F(1)),
    S::a(K::F(1)),
    S::sa(K::F(1)),
    S::s(K::F(11)),
    S::sc(K::Letter('H')),
    S::sc(K::Symbol(';')),
    S::c(K::Tab),
    S::sc(K::Tab),
    S::ca(K::Letter('E')),
    S::ca(K::Letter('H')),
    S::ca(K::Letter('T')),
    S::sca(K::Up),
    S::sca(K::Right),
    S::sca(K::Down),
    S::plain(K::Backspace),
    S::sa(K::Up),
    S::sa(K::Down),
    S::c(K::Letter('E')),
    S::sc(K::Letter('E')),
    S::c(K::Letter('I')),
    S::s(K::F(10)),
    S::c(K::Letter('D')),
    S::sc(K::Letter('D')),
    S::c(K::Letter('U')),
    S::sc(K::Letter('U')),
    S::c(K::Letter('K')),
    S::sc(K::Letter('K')),
    S::c(K::Letter('W')),
    S::sc(K::Letter('W')),
    S::sa(K::Letter('I')),
    S::s(K::F(8)),
    S::c(K::F(6)),
    S::ca(K::Letter('L')),
    S::c(K::F(7)),
    S::sca(K::Letter('L')),
    S::c(K::F(8)),
    S::c(K::F(9)),
    S::c(K::F(10)),
    S::c(K::F(11)),
    S::c(K::F(12)),
    S::ca(K::F(5)),
    S::sca(K::F(5)),
    S::a(K::F(12)),
    S::a(K::F(11)),
    S::a(K::F(10)),
    S::a(K::F(9)),
    S::a(K::F(8)),
    S::a(K::F(7)),
    S::sa(K::F(11)),
    S::sa(K::F(10)),
    S::sa(K::F(8)),
    S::sa(K::F(7)),
    S::a(K::F(6)),
    S::a(K::F(5)),
    S::a(K::Letter('L')),
    S::a(K::Letter('R')),
    S::a(K::Letter('A')),
    S::a(K::Letter('D')),
    S::a(K::Letter('M')),
    S::a(K::Symbol(';')),
    S::a(K::Symbol(':')),
    S::c(K::Left),
    S::c(K::Right),
    S::plain(K::Home),
    S::plain(K::End),
    S::plain(K::PageUp),
    S::plain(K::PageDown),
    S::c(K::Home),
    S::c(K::End),
    S::c(K::Letter('H')),
    S::plain(K::F(6)),
    S::c(K::Enter),
    S::s(K::F(6)),
    S::sc(K::Up),
    S::sc(K::Down),
    S::sc(K::Left),
    S::sc(K::Right),
    S::s(K::Home),
    S::s(K::End),
    S::s(K::PageUp),
    S::s(K::PageDown),
    S::sc(K::Home),
    S::sc(K::End),
    // 表の行・列の挿入と削除、Ctrl+記号、Space による字下げ
    S::c(K::NumPlus),
    S::c(K::Symbol('-')),
    S::c(K::Symbol('@')),
    S::c(K::Symbol('.')),
    S::c(K::Symbol(':')),
    S::c(K::Symbol('\\')),
    S::c(K::Symbol('^')),
    S::plain(K::Space),
    S::s(K::Space),
    // 入力補完(ツール(T) の項目)
    S::c(K::Space),
];

#[cfg(test)]
#[path = "../../../test/app/unit/keytable/tests.rs"]
pub(crate) mod tests;
