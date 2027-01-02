//! ウィンドウ一覧(ウィンドウ(W) の末尾にある下の階層・ウィンドウ一覧のポップアップ)の項目の文字と、
//! 次/前のウィンドウの決め方。OS に依らない純粋な関数。
//!
//! 一覧は、開いた順に「&1 C:\folder\file.txt」の形。アクセスキーは 1〜9・0・A〜Z の 36 個で、37 個目からは無し。
//! 無題は「(無題)」、変更があれば名前の前に「*」(タイトルと同じ)。長いパスの縮め方とパスの中の `&` の扱いは、
//! 最近使ったファイルのメニューと同じ。今のウィンドウには印(チェック)を付ける。

use reppuu_platform::{DynamicItem, DynamicSlot, MenuId, PopupItem};
use reppuu_view::strings;

use crate::app::WinKey;
use crate::titles::NameStyle;

/// メニューバーのウィンドウ一覧の下の階層の識別(最近使ったファイル・フォルダーの次)
pub(crate) const SLOT_WINDOWS: DynamicSlot = 3;
/// その下の階層の項目の番号の始まり(項目 i の番号は始まり + i)。静的な項目・最近使ったファイル・フォルダーと重ならない範囲
pub(crate) const MENU_ID_WINDOW: MenuId = 4000;
/// 一覧に並べるウィンドウの数の上限(これを超えるぶんは、番号の範囲に収まらないので、並べない)
pub(crate) const WINDOW_MENU_MAX: usize = 1000;

/// 一覧に出すウィンドウ 1 つの情報(ハブが収集して全ウィンドウに配布する)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WinInfo {
    pub key: WinKey,
    /// 文書のパス(無題・名前の無い文書は None)
    pub path: Option<String>,
    /// 変更がある
    pub modified: bool,
    /// Grep の結果のウィンドウの名前(「【Grep】条件」。パスが無いときに、「(無題)」の代わりに出す)
    pub result_title: Option<String>,
    /// アウトプットウィンドウ(`result_title` が「【アウトプット】」のもの。題の書式の条件 `w` の 2)
    pub output_window: bool,
    /// ビューモードで開いている(タブの文字に印を付ける)
    pub view_mode: bool,
    /// 上書き禁止(ビューモードでなければ、タブの文字に印を付ける)
    pub read_only: bool,
    /// グループ化のとき、属するグループの番号(グループを作った順。0 から)。グループ化しないときは None
    pub group: Option<usize>,
    /// タイプ別設定の名前(画面の言語に合わせたもの。題の書式の `$B`)
    pub type_name: String,
    /// 無題の文書の通し番号(1 から。パスのある文書でも、無題だったときの番号を持ち続ける。題の書式の `$n`)。まだ付けていなければ 0
    pub untitled_no: u32,
    /// 復元した文書(題の書式の `$q`)
    pub recovered: bool,
    /// ディスク上の最終更新日時(読み込み・保存で更新される。題の書式の `$D`・`$T`)
    pub stamp: Option<std::time::SystemTime>,
    /// キーマクロを記録している(題の書式の `$m` に印を足し、条件 `M` を真にする)
    pub macro_recording: bool,
}

/// パスの最後の名前(ファイル名)
pub(crate) fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// メニューの項目の文字にするため、`&`(アクセスキーの印)を 2 つにする
pub(crate) fn escape_amp(text: &str) -> String {
    text.replace('&', "&&")
}

impl WinInfo {
    /// パス名: 文書のパス。無ければ Grep の結果の題、それも無ければ「(無題)」
    pub(crate) fn full_name(&self) -> String {
        match (&self.path, &self.result_title) {
            (Some(path), _) => path.clone(),
            (None, Some(title)) => title.clone(),
            (None, None) => strings::untitled().to_string(),
        }
    }

    /// 変更の印(変更があれば名前の前に付ける。タイトルと同じ「*」)
    pub(crate) fn modified_mark(&self) -> &'static str {
        if self.modified { "*" } else { "" }
    }
}

/// 一覧の項目 `index`(0 から)のアクセスキー: 1〜9、0、A〜Z の順(36 個)。37 個目からは無い
pub(crate) fn access_key(index: usize) -> Option<char> {
    match index {
        0..=8 => Some((b'1' + index as u8) as char),
        9 => Some('0'),
        10..=35 => Some((b'A' + (index - 10) as u8) as char),
        _ => None,
    }
}

/// 一覧の項目の文字列: 「&1 パス」。無題は「(無題)」、変更があれば名前の前に「*」。
/// パスは簡易表示(置換・長いパスの省略)にし、パスの `&` は `&&` にする
pub(crate) fn window_label(index: usize, info: &WinInfo, names: &NameStyle) -> String {
    window_label_keyed(access_key(index), info, names)
}

/// 一覧の項目の文字列の、アクセスキー `key`(無ければ付けない)を決める形(`window_label` と同じ書き方)
pub(crate) fn window_label_keyed(key: Option<char>, info: &WinInfo, names: &NameStyle) -> String {
    let full = info.full_name();
    let name = escape_amp(&if info.path.is_some() {
        names.display(&full)
    } else {
        full
    });
    let star = info.modified_mark();
    match key {
        Some(key) => format!("&{key} {star}{name}"),
        None => format!("{star}{name}"),
    }
}

/// 一覧の並び: ウィンドウ(`infos` の番号)と、グループが替わる所の区切りの線(None)。
/// 区切りは、グループ化のとき(`group` がある)だけ、前のウィンドウと違うグループの前に入る
pub(crate) fn list_layout(infos: &[WinInfo]) -> Vec<Option<usize>> {
    let mut out = Vec::new();
    for (i, info) in infos.iter().take(WINDOW_MENU_MAX).enumerate() {
        if i > 0 && info.group.is_some() && infos[i - 1].group != info.group {
            out.push(None);
        }
        out.push(Some(i));
    }
    out
}

/// メニューバーの一覧(実行時に変わる下の階層)に渡す項目。`infos` の並び(グループ化のときは、グループごとに
/// 区切りの線で分ける)。`current` のウィンドウに印を付ける。アクセスキーは区切りをまたいで通しで付く
pub(crate) fn window_items(
    infos: &[WinInfo],
    current: WinKey,
    names: &NameStyle,
) -> Vec<DynamicItem> {
    list_layout(infos)
        .into_iter()
        .map(|slot| match slot {
            None => DynamicItem::separator(),
            Some(i) => DynamicItem {
                id: MENU_ID_WINDOW.saturating_add(MenuId::try_from(i).unwrap_or(MenuId::MAX)),
                label: window_label(i, &infos[i], names),
                enabled: true,
                checked: infos[i].key == current,
                separator: false,
                icon: None,
            },
        })
        .collect()
}

/// ウィンドウ一覧のポップアップの項目(メニューバーの一覧と同じ並び・文字・印・区切り)
pub(crate) fn window_popup(
    infos: &[WinInfo],
    current: WinKey,
    names: &NameStyle,
) -> Vec<PopupItem> {
    list_layout(infos)
        .into_iter()
        .map(|slot| match slot {
            None => PopupItem::separator(),
            Some(i) => PopupItem::new(window_label(i, &infos[i], names), infos[i].key == current),
        })
        .collect()
}

/// ポップアップの項目の番号(区切りの線も数える)から、選ばれたウィンドウ(`infos` の番号)。区切りの線なら None
pub(crate) fn popup_window(infos: &[WinInfo], popup_index: usize) -> Option<usize> {
    list_layout(infos).get(popup_index).copied().flatten()
}

/// 項目の番号 `id` から、一覧の何番目(開いた順。0 から)が選ばれたかを求める(一覧の項目でなければ None)。
/// `count` はウィンドウの数
pub(crate) fn window_target(id: MenuId, count: usize) -> Option<usize> {
    id.checked_sub(MENU_ID_WINDOW)
        .map(|n| n as usize)
        .filter(|&n| n < count.min(WINDOW_MENU_MAX))
}

/// 次(`forward`)・前のウィンドウ(開いた順。最後の次は最初、最初の前は最後)。
/// ウィンドウが 1 つ・`current` が並びに無いときは None
pub(crate) fn step_window(order: &[WinKey], current: WinKey, forward: bool) -> Option<WinKey> {
    let n = order.len();
    if n <= 1 {
        return None;
    }
    let at = order.iter().position(|k| *k == current)?;
    let next = if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    };
    Some(order[next])
}

#[cfg(test)]
#[path = "../../../test/app/unit/winlist/testing.rs"]
pub(crate) mod testing;

#[cfg(test)]
#[path = "../../../test/app/unit/winlist/tests.rs"]
mod tests;
