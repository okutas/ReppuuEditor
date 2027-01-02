//! グループ管理テーブルとグループ操作のルール。OS に依存しない純粋な関数群。
//!
//! グループはタブ(= 1 ウィンドウ)を並べた集合であり、表示されるのは各グループのアクティブタブのみ。
//! テーブルはグループの作成順、各グループ内はタブの並び順(左から)で保持する。
//! テーブルの所有とウィンドウの表示・非表示制御はハブが担う(このモジュールはテーブル内容のみを更新する)。

use crate::app::WinKey;
use crate::openfile::{OpenPlace, decide_place};

/// グループ 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    /// タブの並び(左から)
    pub tabs: Vec<WinKey>,
    /// 今のタブ(`tabs` の番号)
    pub current: usize,
}

impl Group {
    fn current_key(&self) -> WinKey {
        self.tabs[self.current]
    }
}

/// タブを外した結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Removed {
    /// 外したタブがあったグループの番号(外す前の番号)
    pub group: usize,
    /// タブが無くなって、グループが消えた
    pub group_gone: bool,
    /// 外したタブが今のタブだったとき、新しく今のタブになったタブ(右のタブ、無ければ左のタブ)
    pub now_current: Option<WinKey>,
}

/// グループ管理テーブル(作成順)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GroupTable {
    groups: Vec<Group>,
}

impl GroupTable {
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// タブ `key` があるグループの番号
    pub fn group_of(&self, key: WinKey) -> Option<usize> {
        self.groups.iter().position(|g| g.tabs.contains(&key))
    }

    /// タブ `key` の (グループの番号, グループの中の番号)
    pub fn tab_index(&self, key: WinKey) -> Option<(usize, usize)> {
        self.groups
            .iter()
            .enumerate()
            .find_map(|(g, grp)| grp.tabs.iter().position(|k| *k == key).map(|i| (g, i)))
    }

    /// グループ `group` の今のタブ
    pub fn current_of(&self, group: usize) -> Option<WinKey> {
        self.groups.get(group).map(Group::current_key)
    }

    /// `key` は、自分のグループの今のタブか
    pub fn is_current(&self, key: WinKey) -> bool {
        self.group_of(key)
            .and_then(|g| self.current_of(g))
            .is_some_and(|c| c == key)
    }

    /// `key` と同じグループのタブの並び(グループが無ければ空)
    pub fn tabs_of(&self, key: WinKey) -> &[WinKey] {
        self.group_of(key)
            .map_or(&[], |g| self.groups[g].tabs.as_slice())
    }

    /// 新しいグループを、末尾に作る(タブは `key` だけ)。作ったグループの番号
    pub fn add_group(&mut self, key: WinKey) -> usize {
        self.groups.push(Group {
            tabs: vec![key],
            current: 0,
        });
        self.groups.len() - 1
    }

    /// グループ `group` にタブ `key` を追加する(`pos` の位置。None は末尾)。追加したタブがアクティブタブになる
    pub fn add_tab(&mut self, group: usize, key: WinKey, pos: Option<usize>) {
        let Some(g) = self.groups.get_mut(group) else {
            return;
        };
        let at = pos.map_or(g.tabs.len(), |p| p.min(g.tabs.len()));
        g.tabs.insert(at, key);
        g.current = at;
    }

    /// タブ `key` を外す。今のタブを外したら、右のタブ(無ければ左)が今のタブになる。タブが無くなったグループは消える
    pub fn remove(&mut self, key: WinKey) -> Option<Removed> {
        let (g, i) = self.tab_index(key)?;
        let grp = &mut self.groups[g];
        grp.tabs.remove(i);
        if grp.tabs.is_empty() {
            self.groups.remove(g);
            return Some(Removed {
                group: g,
                group_gone: true,
                now_current: None,
            });
        }
        let was_current = grp.current == i;
        if was_current {
            grp.current = i.min(grp.tabs.len() - 1);
        } else if i < grp.current {
            grp.current -= 1;
        }
        Some(Removed {
            group: g,
            group_gone: false,
            now_current: was_current.then(|| grp.current_key()),
        })
    }

    /// タブ `key` を、自分のグループの今のタブにする。表に無ければ false
    pub fn set_current(&mut self, key: WinKey) -> bool {
        match self.tab_index(key) {
            Some((g, i)) => {
                self.groups[g].current = i;
                true
            }
            None => false,
        }
    }

    /// グループの中で、次(`forward`)・前のタブ。端では反対の端へ回る。タブが 1 つなら None
    pub fn step_tab(&self, key: WinKey, forward: bool) -> Option<WinKey> {
        let (g, i) = self.tab_index(key)?;
        let tabs = &self.groups[g].tabs;
        let n = tabs.len();
        (n > 1).then(|| {
            tabs[if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            }]
        })
    }

    /// グループを作った順の、次(`forward`)・前のグループの今のタブ。端では反対の端へ回る。グループが 1 つなら None
    pub fn step_group(&self, key: WinKey, forward: bool) -> Option<WinKey> {
        let g = self.group_of(key)?;
        let n = self.groups.len();
        (n > 1)
            .then(|| {
                if forward {
                    (g + 1) % n
                } else {
                    (g + n - 1) % n
                }
            })
            .and_then(|t| self.current_of(t))
    }

    /// タブ `key` をグループの中の `to` 番目へ動かす(範囲に収める)。今のタブは変わらない。動いたら true
    pub fn reorder(&mut self, key: WinKey, to: usize) -> bool {
        let Some((g, _)) = self.tab_index(key) else {
            return false;
        };
        let grp = &mut self.groups[g];
        let current = grp.current_key();
        if !reorder_keys(&mut grp.tabs, key, to) {
            return false;
        }
        grp.current = grp.tabs.iter().position(|t| *t == current).unwrap_or(0);
        true
    }

    /// タブ `key` を、左(`forward` が偽)・右に 1 つ動かす。端なら false
    pub fn move_tab(&mut self, key: WinKey, forward: bool) -> bool {
        let Some((g, _)) = self.tab_index(key) else {
            return false;
        };
        let grp = &mut self.groups[g];
        let current = grp.current_key();
        if !move_key(&mut grp.tabs, key, forward) {
            return false;
        }
        grp.current = grp.tabs.iter().position(|t| *t == current).unwrap_or(0);
        true
    }

    /// タブ `key` を今のグループから外して、新しいグループ(末尾)にする(分ける)。グループのタブが 1 つだけなら何もしない。
    /// 外した元のグループの今のタブが替わったかは、戻りの `Removed::now_current`。作った新しいグループの番号と一緒に返す
    pub fn separate(&mut self, key: WinKey) -> Option<(usize, Removed)> {
        let g = self.group_of(key)?;
        if self.groups[g].tabs.len() < 2 {
            return None;
        }
        let removed = self.remove(key)?;
        Some((self.add_group(key), removed))
    }

    /// タブ `key` を、グループ `to_group` の `pos`(None は末尾)へ移す(結合)。移したタブがそのグループの今のタブになる。
    /// 元のグループにタブが無くなれば、そのグループは消える(`to_group` は、消える前の番号)。同じグループなら並べ替え。
    /// 移せたら Some(移したあとの、移した先のグループの番号と、元のグループから外した結果)
    pub fn join(
        &mut self,
        key: WinKey,
        to_group: usize,
        pos: Option<usize>,
    ) -> Option<(usize, Option<Removed>)> {
        let from = self.group_of(key)?;
        if to_group >= self.groups.len() {
            return None;
        }
        if from == to_group {
            if let Some(p) = pos {
                self.reorder(key, p);
            }
            self.set_current(key);
            return Some((to_group, None));
        }
        let removed = self.remove(key)?;
        let target = if removed.group_gone && removed.group < to_group {
            to_group - 1
        } else {
            to_group
        };
        self.add_tab(target, key, pos);
        Some((target, Some(removed)))
    }

    /// すべてのウィンドウ `order`(開いた順)を、`current` のウィンドウのグループ 1 つにまとめる(グループ化を入れたとき)。
    /// 今のタブは `current`
    pub fn merge_all(&mut self, order: &[WinKey], current: WinKey) {
        self.groups.clear();
        if order.is_empty() {
            return;
        }
        let current = order.iter().position(|k| *k == current).unwrap_or(0);
        self.groups.push(Group {
            tabs: order.to_vec(),
            current,
        });
    }
}

/// 開く依頼の開く先
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenWhere {
    /// すでに開いているウィンドウ(隠れていれば、そのタブへ切り替えて前に出す)
    Existing(WinKey),
    /// 頼んだウィンドウ自身(空の文書)
    Current(WinKey),
    /// 頼んだウィンドウのグループの、新しいタブ
    NewTab(WinKey),
    /// 新しいウィンドウ(グループ化のときは、新しいグループ)
    NewWindow,
}

/// 開くリクエストをどこで開くか判定する。
/// - `found`: 同じファイルを既に開いているウィンドウ
/// - `allow_current`: 依頼元ウィンドウが空ならそこで開いてよいか
/// - `current_empty`: 依頼元ウィンドウが空か
/// - `grouping`: グループ化が有効か
/// - `new_group`: 新しいグループで開くか(外部起動時の設定 `open_new_window`)
/// - `origin`: 依頼元ウィンドウ
pub(crate) fn decide_target(
    found: Option<WinKey>,
    allow_current: bool,
    current_empty: bool,
    grouping: bool,
    new_group: bool,
    origin: WinKey,
) -> OpenWhere {
    match (
        decide_place(found.is_some(), allow_current, current_empty),
        found,
    ) {
        (OpenPlace::Existing, Some(key)) => OpenWhere::Existing(key),
        (OpenPlace::Current, _) => OpenWhere::Current(origin),
        _ if grouping && !new_group => OpenWhere::NewTab(origin),
        _ => OpenWhere::NewWindow,
    }
}

/// 起動引数 `-GROUP` が選んだ、開く先のグループ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupChoice {
    /// 指定なし(グループ化無効時を含む。通常の配置ルールに従う)
    Unspecified,
    /// 今の(最後に前に出ていた)グループ
    Current,
    /// グループの並びの `n` 番目(0 から)
    Nth(usize),
    /// 新しいグループ
    New,
}

/// `-GROUP=<番号>` から、開くグループを決める。グループ化していないときは無視する(指定なし)。
/// 番号は 1 から数えた、グループの並び(タブバーに出る順)の番号。0 は今のグループ。
/// グループの数 `group_count` より大きい(使っていない)番号は、新しいグループ
pub(crate) fn decide_group(
    grouping: bool,
    number: Option<usize>,
    group_count: usize,
) -> GroupChoice {
    match number {
        Some(n) if grouping => {
            if n == 0 {
                GroupChoice::Current
            } else if n <= group_count {
                GroupChoice::Nth(n - 1)
            } else {
                GroupChoice::New
            }
        }
        _ => GroupChoice::Unspecified,
    }
}

/// 開く先 `target`(新規タブ・新規ウィンドウの場合)を `-GROUP` の指定 `choice` に従って調整する。
/// `origin` は依頼元(現在)のウィンドウ、`nth` は指定番号グループのアクティブタブ、
/// `made` はこの起動で先に作成した新規グループのタブ(新規グループ指定時、2 つ目以降のファイルはそのグループのタブにする)。
/// 既存ファイルを前面に出す場合や現在の空ウィンドウで開く場合はそのまま返す
pub(crate) fn target_in_group(
    target: OpenWhere,
    choice: GroupChoice,
    origin: WinKey,
    nth: Option<WinKey>,
    made: Option<WinKey>,
) -> OpenWhere {
    if !matches!(target, OpenWhere::NewTab(_) | OpenWhere::NewWindow) {
        return target;
    }
    match choice {
        GroupChoice::Unspecified => target,
        GroupChoice::Current => OpenWhere::NewTab(origin),
        GroupChoice::Nth(_) => nth.map_or(target, OpenWhere::NewTab),
        GroupChoice::New => made.map_or(OpenWhere::NewWindow, OpenWhere::NewTab),
    }
}

/// 空の新しいウィンドウを、`-GROUP` の選び `choice` に従って置く場所(指定なしは、ふだんの `fallback`)。
/// `nth` は選んだ番号のグループの今のタブ
pub(crate) fn place_in_group(
    choice: GroupChoice,
    origin: WinKey,
    nth: Option<WinKey>,
    fallback: Place,
) -> Place {
    match choice {
        GroupChoice::Unspecified => fallback,
        GroupChoice::Current => Place::TabOf(origin),
        GroupChoice::Nth(_) => nth.map_or(fallback, Place::TabOf),
        GroupChoice::New => Place::NewGroup,
    }
}

/// ウィンドウが保持する自グループの概要情報(ハブから渡される)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GroupInfo {
    /// グループ化のとき
    pub grouping: bool,
    /// 自分のグループのタブの数
    pub tabs_in_group: usize,
    /// グループの数
    pub groups: usize,
}

/// 閉じる範囲
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseScope {
    /// そのタブだけ
    Tab,
    /// タイトルバーの閉じる・Alt+F4 での、そのタブだけ(`Tab` と同じだが、グループの最後の空の(無題)も閉じる)
    TabByWindowButton,
    /// 今のグループのすべてのタブ(すべて閉じる)
    AllInGroup,
    /// 今のグループの、今のタブ以外
    OthersInGroup,
    /// 今のグループの、今のタブより左・右のタブ
    LeftOfCurrent,
    RightOfCurrent,
    /// グループを閉じる(今のグループのすべてのタブ。(無題)は残さない)
    Group,
    /// すべてのグループのすべてのタブ(編集の全終了)
    AllGroups,
}

/// 閉じるタブを、閉じる順に返す。`subject` は操作したタブ(今のタブ)。`order` はウィンドウを開いた順。
/// グループ化しないときは、グループの代わりにすべてのウィンドウ(開いた順)を使い、グループを閉じるは使えない(空)。
/// 今のタブを含むときは、今のタブを最後にする
pub(crate) fn close_targets(
    table: &GroupTable,
    order: &[WinKey],
    grouping: bool,
    scope: CloseScope,
    subject: WinKey,
) -> Vec<WinKey> {
    let members: Vec<WinKey> = if grouping && !table.tabs_of(subject).is_empty() {
        table.tabs_of(subject).to_vec()
    } else {
        order.to_vec()
    };
    let pos = members.iter().position(|k| *k == subject);
    let others = || -> Vec<WinKey> { members.iter().copied().filter(|k| *k != subject).collect() };
    let with_subject_last = |mut v: Vec<WinKey>| -> Vec<WinKey> {
        if members.contains(&subject) {
            v.push(subject);
        }
        v
    };
    match scope {
        CloseScope::Tab | CloseScope::TabByWindowButton => vec![subject],
        CloseScope::AllInGroup => with_subject_last(others()),
        CloseScope::OthersInGroup => others(),
        CloseScope::LeftOfCurrent => pos.map_or_else(Vec::new, |p| members[..p].to_vec()),
        CloseScope::RightOfCurrent => pos.map_or_else(Vec::new, |p| members[p + 1..].to_vec()),
        CloseScope::Group if grouping => with_subject_last(others()),
        CloseScope::Group => Vec::new(),
        CloseScope::AllGroups if grouping && !table.is_empty() => {
            all_groups_order(table, order, subject)
        }
        CloseScope::AllGroups => {
            let mut v: Vec<WinKey> = order.iter().copied().filter(|k| *k != subject).collect();
            if order.contains(&subject) {
                v.push(subject);
            }
            v
        }
    }
}

/// すべてのグループを閉じる順(グループ化有効時): グループ作成順に、各グループ内で「非表示タブ → アクティブタブ」。
/// 操作対象(`subject`)のグループを最後にし、`subject` 自身を末尾に置く。アクティブタブより先に非表示タブを閉じるため、
/// 閉じる途中で背後のタブが表示されることはない。表に無いウィンドウ(`order` のみに含まれるもの)は末尾の直前に追加する
fn all_groups_order(table: &GroupTable, order: &[WinKey], subject: WinKey) -> Vec<WinKey> {
    let subject_group = table.group_of(subject);
    let mut out: Vec<WinKey> = Vec::new();
    let push_group = |g: usize, out: &mut Vec<WinKey>| {
        let grp = &table.groups()[g];
        let cur = grp.tabs[grp.current];
        out.extend(
            grp.tabs
                .iter()
                .copied()
                .filter(|k| *k != cur && *k != subject),
        );
        if cur != subject {
            out.push(cur);
        }
    };
    for g in (0..table.len()).filter(|g| Some(*g) != subject_group) {
        push_group(g, &mut out);
    }
    if let Some(g) = subject_group {
        push_group(g, &mut out);
    }
    let unlisted: Vec<WinKey> = order
        .iter()
        .copied()
        .filter(|k| !out.contains(k) && *k != subject)
        .collect();
    out.extend(unlisted);
    out.push(subject);
    out
}

/// タイトルバーの閉じるボタン・Alt+F4 の閉じる範囲(グループ化のとき): 設定 `close_one` がオンなら今のタブだけ、
/// オフならグループ
pub(crate) fn window_close_scope(close_one: bool) -> CloseScope {
    if close_one {
        CloseScope::TabByWindowButton
    } else {
        CloseScope::Group
    }
}

/// `order` のうち、見えているウィンドウだけ(並べる・すべて最小化の対象。隠れているタブは含めない)
pub(crate) fn visible_targets(
    order: &[WinKey],
    is_visible: &dyn Fn(WinKey) -> bool,
) -> Vec<WinKey> {
    order.iter().copied().filter(|k| is_visible(*k)).collect()
}

/// グループの最後のタブを閉じるときの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LastTab {
    /// ふつうに閉じる(ウィンドウを閉じる)
    Close,
    /// ウィンドウを閉じずに、(無題)の文書にする(変更があれば保存の確認をする)
    ToUntitled,
    /// 何もしない(既に変更の無い(無題)の文書)
    Nothing,
}

/// タブを 1 つ閉じるとき、そのタブはグループの最後の 1 つで、(無題)を残すか。`tabs_in_group` は閉じる前のタブの数、
/// `doc_is_empty` は、そのウィンドウの文書が無題で変更も無いか。グループを閉じる・編集の全終了は、残さない
pub(crate) fn last_tab_action(
    grouping: bool,
    retain_empty: bool,
    scope: CloseScope,
    tabs_in_group: usize,
    doc_is_empty: bool,
) -> LastTab {
    let keeps = !matches!(scope, CloseScope::Group | CloseScope::AllGroups);
    if grouping && retain_empty && keeps && tabs_in_group <= 1 {
        if doc_is_empty {
            // 既に空の(無題)は、メニューやタブの[×]では何もしないが、タイトルバーの閉じるではウィンドウを閉じる
            if scope == CloseScope::TabByWindowButton {
                LastTab::Close
            } else {
                LastTab::Nothing
            }
        } else {
            LastTab::ToUntitled
        }
    } else {
        LastTab::Close
    }
}

/// 新しいウィンドウを置く場所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// 新しいグループ(グループ化しないときは、ふつうの新しいウィンドウ)
    NewGroup,
    /// このウィンドウのグループの新しいタブ(グループ化しないときは、ふつうの新しいウィンドウ)
    TabOf(WinKey),
}

/// 空の新しいウィンドウを頼まれたときの置き場所: 「新規ウインドウを開く」(`group_requested`)は新しいグループ、
/// 「新規作成」は頼んだウィンドウのグループの新しいタブ
pub(crate) fn new_window_place(group_requested: bool, origin: WinKey) -> Place {
    if group_requested {
        Place::NewGroup
    } else {
        Place::TabOf(origin)
    }
}

/// タブの操作(メニューから)。基準は頼んだウィンドウ(今のタブ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabOp {
    /// 今のタブを右・左へ 1 つ動かす
    MoveRight,
    MoveLeft,
    /// 次・前のグループを前に出す
    NextGroup,
    PrevGroup,
    /// 今のタブを新しいグループにする
    Separate,
    /// 今のタブを次・前のグループの末尾へ移す
    JoinNext,
    JoinPrev,
}

/// タブのドラッグ完了時のリクエスト(ウィンドウからハブへ渡す)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabDrop {
    /// つかんだタブのウィンドウ
    pub key: WinKey,
    /// つかんだタブの、タブバーの中の番号
    pub from: usize,
    /// 離した点が頼んだウィンドウのタブバーの上のとき、入る位置
    pub slot: Option<usize>,
    /// 離した点が頼んだウィンドウのタブバーの中か(ボタンの上など、入る位置が無い所を含む)
    pub on_bar: bool,
    /// 離した点(画面の座標)
    pub at: (i32, i32),
    /// つかんだ位置のクライアント座標(分離時、新ウィンドウの同じ位置がドロップ地点に来るように配置する)
    pub grab_client: (i32, i32),
}

/// ドラッグしたタブを離した点にあるもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropPoint {
    /// 元のタブバー(ドラッグ開始時と同じタブバー)上。`slot` は挿入位置(タブ手前の番号)
    OwnBar { slot: usize },
    /// 他グループのタブバー(同一プロセス内)上。`group` はグループ番号、`slot` は挿入位置
    OtherBar { group: usize, slot: usize },
    /// それ以外(デスクトップ、他アプリ、本文上、別プロセスのウィンドウ上)
    Outside,
}

/// ドラッグしたタブを離したときの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropAction {
    /// 何もしない
    Nothing,
    /// 同じタブバーの中で、`to` 番目へ並び替える
    Reorder { to: usize },
    /// ほかのグループの `pos` 番目へ移す(結合)
    Join { group: usize, pos: usize },
    /// グループから外して、新しいグループにする(分離)
    Separate,
}

/// ドラッグの離した所の判定。`grouping`: グループ化のとき、`tabs_in_group`: つかんだタブのグループのタブの数、
/// `from`: つかんだタブの、タブバーの中の番号。グループ化しないときは、同じタブバーの中の並び替えだけ
pub(crate) fn decide_drop(
    grouping: bool,
    tabs_in_group: usize,
    from: usize,
    point: DropPoint,
) -> DropAction {
    match point {
        DropPoint::OwnBar { slot } => {
            // 入る位置は「タブの前」なので、自分より後ろの位置は、自分を抜いた分だけ前へ詰まる
            let to = if slot > from { slot - 1 } else { slot };
            if to == from {
                DropAction::Nothing
            } else {
                DropAction::Reorder { to }
            }
        }
        DropPoint::OtherBar { group, slot } if grouping => DropAction::Join { group, pos: slot },
        DropPoint::Outside if grouping && tabs_in_group >= 2 => DropAction::Separate,
        _ => DropAction::Nothing,
    }
}

/// グループ化しないときのウィンドウの並び: タブバーを出しているときは、並べ替えられるタブの並び `tab_order`、
/// 出していないときは開いた順 `order`(グループ化のときは、この並びは使わず、グループの表を使う)
pub(crate) fn listing_of(
    grouping: bool,
    tab_bar: bool,
    tab_order: &[WinKey],
    order: &[WinKey],
) -> Vec<WinKey> {
    if !grouping && tab_bar {
        tab_order.to_vec()
    } else {
        order.to_vec()
    }
}

/// タブの並び `keys`(グループ化しないときの、並べ替えられる並び)で、`key` を `to` 番目へ動かす(範囲に収める)。動いたら true
pub(crate) fn reorder_keys(keys: &mut Vec<WinKey>, key: WinKey, to: usize) -> bool {
    let Some(i) = keys.iter().position(|k| *k == key) else {
        return false;
    };
    let to = to.min(keys.len() - 1);
    if to == i {
        return false;
    }
    let k = keys.remove(i);
    keys.insert(to, k);
    true
}

/// `key` を右(`forward`)・左へ 1 つ動かす。端なら false
pub(crate) fn move_key(keys: &mut Vec<WinKey>, key: WinKey, forward: bool) -> bool {
    let Some(i) = keys.iter().position(|k| *k == key) else {
        return false;
    };
    if forward {
        reorder_keys(keys, key, i + 1)
    } else {
        i > 0 && reorder_keys(keys, key, i - 1)
    }
}

/// 次・前のウィンドウ: グループ化のときはグループの中で回る。そうでなければ開いた順(`order`)で回る。移る先が無ければ None
pub(crate) fn step_target(
    table: &GroupTable,
    order: &[WinKey],
    grouping: bool,
    current: WinKey,
    forward: bool,
) -> Option<WinKey> {
    if grouping {
        return table.step_tab(current, forward);
    }
    crate::winlist::step_window(order, current, forward)
}

#[cfg(test)]
#[path = "../../../test/app/unit/groups/tests.rs"]
mod tests;
