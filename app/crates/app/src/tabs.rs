//! タブバーの中身の決め方。OS に依らない純粋な関数。
//!
//! タブ文字(変更マーク・名前・ビューモードなどの印)、ツールチップのパス名、アイコンの選び方、
//! 設定からコンポーネント設定への変換、右端の▼で出す一覧項目(タブ名・パス名・ソート・現在タブのチェック・グループ区切り)。

use std::path::Path;

use reppuu_config::{Id, tr};
use reppuu_platform::PopupItem;
use reppuu_ui::{EndButton, TabBarOptions, TabBarSide, TabHit, TabIcon, TabItem};

use crate::app::WinKey;
use crate::config::{TabPosition, TabPrefs};
use crate::titles::{TitleEnv, tab_title_text};
use crate::winlist::WinInfo;

/// Grep 結果タブのアイコン(ツールバーの Grep と同じアイコン)
const RESULT_ICON: char = '\u{E838}';
/// 無題のタブのアイコンに使う拡張子
const UNTITLED_EXT: &str = "txt";

/// タブの文字・パス名の一覧を作るのに使う、タブの題の書式と、展開に使う設定・OS の値
pub(crate) struct TabCtx<'a> {
    pub format: &'a str,
    pub env: &'a TitleEnv<'a>,
}

/// タブに出す文字: タブの題の書式(既定は、変更があれば先頭に「*」、名前(ファイル名)、ビューモードなら
/// 「 (ビューモード)」、上書き禁止なら「 (上書き禁止)」。両方ならビューモードだけ)を展開したもの
pub(crate) fn tab_text(info: &WinInfo, ctx: &TabCtx) -> String {
    tab_title_text(ctx.format, info, ctx.env)
}

/// タブのアイコン: 拡張子に OS が関連付けているアイコン。無題は `.txt`、Grep 結果は Grep のアイコン
fn tab_icon(info: &WinInfo) -> TabIcon {
    match &info.path {
        Some(path) => TabIcon::File(
            Path::new(path)
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default(),
        ),
        None if info.result_title.is_some() => TabIcon::Glyph(RESULT_ICON),
        None => TabIcon::File(UNTITLED_EXT.to_string()),
    }
}

/// コンポーネントに渡すタブ配列
pub(crate) fn tab_items(infos: &[WinInfo], ctx: &TabCtx) -> Vec<TabItem> {
    infos
        .iter()
        .map(|info| TabItem {
            text: tab_text(info, ctx),
            icon: tab_icon(info),
        })
        .collect()
}

/// 設定からコンポーネント設定を作る
pub(crate) fn tab_options(prefs: &TabPrefs, end_button: EndButton) -> TabBarOptions {
    TabBarOptions {
        icon: prefs.icon,
        same_width: prefs.same_width,
        close_button: prefs.close_button,
        multi_line: prefs.multi_line,
        side: match prefs.position {
            TabPosition::Top => TabBarSide::Top,
            TabPosition::Bottom => TabBarSide::Bottom,
            TabPosition::Right => TabBarSide::Right,
            TabPosition::Left => TabBarSide::Left,
        },
        end_button,
    }
}

/// 右端のボタン: グループ化で、閉じるボタンが今のタブだけを閉じる設定(`close_one`)のオフのときは、
/// 今のタブを閉じる[×]。それ以外は、編集の全終了[XX]
pub(crate) fn end_button_for(grouping: bool, close_one: bool) -> EndButton {
    if grouping && !close_one {
        EndButton::CloseTab
    } else {
        EndButton::QuitAll
    }
}

/// 中ボタンで閉じるタブの番号(`shown_tabs` の番号)。`pressed` は押した所、`released` は離した所の当たり。
/// 同じタブ(本体か、そのタブの閉じるボタン)の上で押して離したときだけ。
/// 押した所と離した所が違う・タブの無い所・ボタン(▼・右端・送り)の上は None
pub(crate) fn middle_click_close(
    pressed: Option<TabHit>,
    released: Option<TabHit>,
) -> Option<usize> {
    let tab_of = |hit: Option<TabHit>| match hit {
        Some(TabHit::Tab(i) | TabHit::TabClose(i)) => Some(i),
        _ => None,
    };
    let index = tab_of(pressed)?;
    (tab_of(released) == Some(index)).then_some(index)
}

/// 「このファイル名をコピー」(`full` が偽。パスを除いたファイル名)・「このファイルのパス名をコピー」(`full`。フルパス)で
/// クリップボードへコピーする文字列
pub(crate) fn file_text(path: &Path, full: bool) -> String {
    if full {
        return path.display().to_string();
    }
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// 「ファイルの場所を開く」: ファイルのある文書なら、そのパスを `store` に渡して開く。開いたら true
/// (ファイルの無い文書では何もしない。開けなかったら false)
pub(crate) fn reveal_in_folder(
    store: &dyn reppuu_platform::FileStore,
    path: Option<&Path>,
) -> bool {
    path.is_some_and(|p| store.reveal_file(p).is_ok())
}

/// 一覧の項目を選んだときの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabListAction {
    /// もう一方の一覧(タブ名 ⇄ パス名)に切り替えて再表示する
    SwitchList,
    /// そのウィンドウ(タブ)を前に出す
    Activate(WinKey),
    /// すべてのグループのタブをグループごとに区切って再表示する
    ShowAll,
}

/// タブバーに並べるタブ: グループ化のときは、`own` のウィンドウと同じグループのタブ(グループの並び)、
/// そうでなければすべてのウィンドウ。`infos` はウィンドウの情報(グループ化のときは、グループごと・タブの並び)
pub(crate) fn tabs_to_show(infos: &[WinInfo], own: WinKey, grouping: bool) -> Vec<WinInfo> {
    let group = infos.iter().find(|w| w.key == own).and_then(|w| w.group);
    match group {
        Some(g) if grouping => infos
            .iter()
            .filter(|w| w.group == Some(g))
            .cloned()
            .collect(),
        _ => infos.to_vec(),
    }
}

/// ウィンドウの情報を、グループごとに分ける(グループを作った順。グループの無いものは 1 つにまとめる)
pub(crate) fn group_sections(infos: &[WinInfo]) -> Vec<Vec<WinInfo>> {
    let mut out: Vec<(Option<usize>, Vec<WinInfo>)> = Vec::new();
    for info in infos {
        match out.iter_mut().find(|(g, _)| *g == info.group) {
            Some((_, v)) => v.push(info.clone()),
            None => out.push((info.group, vec![info.clone()])),
        }
    }
    out.into_iter().map(|(_, v)| v).collect()
}

/// 右端の▼の一覧。`actions` は `items` と同じ並び(区切りは None)
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabList {
    pub items: Vec<PopupItem>,
    pub actions: Vec<Option<TabListAction>>,
}

/// ソートキー: 名前のある文書が先、無題・Grep 結果は後ろ(元の並びのまま)。名前は大文字小文字を区別しない
fn sort_key(info: &WinInfo, paths: bool) -> (bool, String) {
    match &info.path {
        Some(path) if paths => (false, path.to_lowercase()),
        Some(path) => (false, crate::winlist::file_name(path).to_lowercase()),
        None => (true, String::new()),
    }
}

/// 右端の▼の一覧項目を作る。`sections` はグループごとのウィンドウ(区切り線で分けて並べる。
/// グループ化しないときは 1 つ)。`paths` ならパス名一覧、そうでなければタブ名一覧。
/// `sort` なら各区間内を名前順に並べる。先頭に一覧切り替え項目と区切り線を付ける。
/// `current` のウィンドウにチェックマークを付ける。アクセスキーは付けない
pub(crate) fn tab_list(
    sections: &[Vec<WinInfo>],
    current: WinKey,
    paths: bool,
    sort: bool,
    show_all_item: bool,
    ctx: &TabCtx,
) -> TabList {
    let mut items = vec![
        PopupItem::new(
            tr(if paths {
                Id::TabListToNames
            } else {
                Id::TabListToPaths
            }),
            false,
        ),
        PopupItem::separator(),
    ];
    let mut actions = vec![Some(TabListAction::SwitchList), None];
    let mut first_section = true;
    for section in sections.iter().filter(|s| !s.is_empty()) {
        if !first_section {
            items.push(PopupItem::separator());
            actions.push(None);
        }
        first_section = false;
        let mut infos: Vec<&WinInfo> = section.iter().collect();
        if sort {
            infos.sort_by_key(|info| sort_key(info, paths));
        }
        for info in infos {
            let label = if paths {
                // パスは簡易表示(置換・長いパスの省略)にする。パスの無いウィンドウの名前はそのまま
                match &info.path {
                    Some(path) => ctx.env.names.display(path),
                    None => info.full_name(),
                }
            } else {
                tab_text(info, ctx)
            };
            items.push(PopupItem::new(
                crate::winlist::escape_amp(&label),
                info.key == current,
            ));
            actions.push(Some(TabListAction::Activate(info.key)));
        }
    }
    // 今のグループだけを出しているときは、末尾に「すべて表示」
    if show_all_item {
        items.push(PopupItem::separator());
        actions.push(None);
        items.push(PopupItem::new(tr(Id::TabListShowAll), false));
        actions.push(Some(TabListAction::ShowAll));
    }
    TabList { items, actions }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tabs/tests.rs"]
mod tests;
