//! 分割ペインの配置・分割バー・分割スイッチの仕様。OS 非依存の純粋関数で構成され、
//! ウィンドウ構築や描画層には触れない。
//!
//! ペイン番号は左上 0・右上 1・左下 2・右下 3。上下分割は上 0・下 2、左右分割は左 0・右 1。
//! 分割状態は、横分割バー(上下分割)と縦分割バー(左右分割)の位置比率で保持する。

use reppuu_platform::{DrawList, Palette, Rect};

use crate::geometry::Geometry;
use crate::screen::fill;

/// 分割バーの太さ(DIP)
pub const BAR_DIP: f64 = 6.0;
/// ペインの本文の最小の桁数
pub const MIN_COLS: u32 = 8;
/// ペインの本文の最小の行数
pub const MIN_LINES: i32 = 2;
/// 分けたときの分割バーの位置の比(中央)
pub const CENTER: f32 = 0.5;

/// 分割バーの太さ(物理ピクセル。最低 1)
pub fn bar_px(scale: f64) -> i32 {
    ((BAR_DIP * scale).round() as i32).max(1)
}

/// ペインの番号の行(0 が上)
pub fn row_of(number: usize) -> usize {
    number / 2
}

/// ペインの番号の列(0 が左)
pub fn col_of(number: usize) -> usize {
    number % 2
}

/// 行と列からペインの番号
pub fn number_of(row: usize, col: usize) -> usize {
    row * 2 + col
}

/// 分け方。分割バーの位置を、分ける領域に対する比(0〜1)で持つ
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Split {
    /// 横の分割バー(上下に分ける)の位置。上のペインの高さの割合
    pub horz: Option<f32>,
    /// 縦の分割バー(左右に分ける)の位置。左のペインの幅の割合
    pub vert: Option<f32>,
}

impl Split {
    /// 分けているか
    pub fn is_split(&self) -> bool {
        self.horz.is_some() || self.vert.is_some()
    }

    /// 分割バーが 2 本ともあるか(縦横)
    pub fn is_both(&self) -> bool {
        self.horz.is_some() && self.vert.is_some()
    }

    pub fn rows(&self) -> usize {
        if self.horz.is_some() { 2 } else { 1 }
    }

    pub fn cols(&self) -> usize {
        if self.vert.is_some() { 2 } else { 1 }
    }

    /// ペインの番号(昇順。左上 → 右上 → 左下 → 右下の順)
    pub fn numbers(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for r in 0..self.rows() {
            for c in 0..self.cols() {
                out.push(number_of(r, c));
            }
        }
        out
    }
}

/// メニュー・キーの分割の 3 つ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitMenu {
    /// 上下に分割(横の分割バー)
    Horz,
    /// 左右に分割(縦の分割バー)
    Vert,
    /// 縦横に分割
    Both,
}

/// 分け方の 1 回の変更
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SplitEdit {
    /// 横の分割バーを足す(上下に分ける)。位置は比
    AddHorz { ratio: f32 },
    /// 縦の分割バーを足す(左右に分ける)
    AddVert { ratio: f32 },
    /// 横の分割バーを外す。`keep_row` の段が残る
    DropHorz { keep_row: usize },
    /// 縦の分割バーを外す。`keep_col` の列が残る
    DropVert { keep_col: usize },
}

/// 変更後のペインの中身の出どころ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneSource {
    /// 変更前のそのペイン(番号は変更前のもの)
    Old(usize),
    /// 新規ペイン。現在のペインのキャレット・選択・表示位置をコピーする
    CopyCurrent,
}

/// 分け方を変えたあとの様子
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub split: Split,
    /// 変更後のペインの番号(昇順)と、その中身の出どころ
    pub panes: Vec<(usize, PaneSource)>,
    /// 変更後の今のペインの番号
    pub current: usize,
}

/// 分割状態 `old` に `edit` を適用した結果。無効な変更(既存バーの追加、存在しないバーの削除等)は None。
/// 追加時は現在のペインを元の位置(上・左)に残し、新ペインをそのコピーにする。
/// 削除時は残る側の同列(同行)ペインをカレントペインにする(残る側にあった場合はそのまま)
pub fn transition(old: Split, edit: SplitEdit, current: usize) -> Option<Transition> {
    match edit {
        SplitEdit::AddHorz { ratio } if old.horz.is_none() => {
            let split = Split {
                horz: Some(ratio),
                ..old
            };
            let mut panes = Vec::new();
            for c in 0..old.cols() {
                panes.push((number_of(0, c), PaneSource::Old(number_of(0, c))));
            }
            for c in 0..old.cols() {
                panes.push((number_of(1, c), PaneSource::CopyCurrent));
            }
            Some(Transition {
                split,
                panes,
                current,
            })
        }
        SplitEdit::AddVert { ratio } if old.vert.is_none() => {
            let split = Split {
                vert: Some(ratio),
                ..old
            };
            let mut panes = Vec::new();
            for r in 0..old.rows() {
                panes.push((number_of(r, 0), PaneSource::Old(number_of(r, 0))));
                panes.push((number_of(r, 1), PaneSource::CopyCurrent));
            }
            Some(Transition {
                split,
                panes,
                current,
            })
        }
        SplitEdit::DropHorz { keep_row } if old.horz.is_some() && keep_row < 2 => {
            let split = Split { horz: None, ..old };
            let panes = (0..old.cols())
                .map(|c| (number_of(0, c), PaneSource::Old(number_of(keep_row, c))))
                .collect();
            Some(Transition {
                split,
                panes,
                current: number_of(0, col_of(current)),
            })
        }
        SplitEdit::DropVert { keep_col } if old.vert.is_some() && keep_col < 2 => {
            let split = Split { vert: None, ..old };
            let panes = (0..old.rows())
                .map(|r| (number_of(r, 0), PaneSource::Old(number_of(r, keep_col))))
                .collect();
            Some(Transition {
                split,
                panes,
                current: number_of(row_of(current), 0),
            })
        }
        _ => None,
    }
}

/// メニュー・キーの分割の項目を選んだときの、順に当てる変更。
/// 上下・左右は、バーが無ければ中央に足し、あれば外す(今のペインのある側が残る)。
/// 縦横は、2 本ともあれば両方を外し、そうでなければ無いほうを足す
pub fn menu_edits(split: Split, menu: SplitMenu, current: usize) -> Vec<SplitEdit> {
    let add_h = SplitEdit::AddHorz { ratio: CENTER };
    let add_v = SplitEdit::AddVert { ratio: CENTER };
    let drop_h = SplitEdit::DropHorz {
        keep_row: row_of(current),
    };
    let drop_v = SplitEdit::DropVert {
        keep_col: col_of(current),
    };
    match menu {
        SplitMenu::Horz if split.horz.is_none() => vec![add_h],
        SplitMenu::Horz => vec![drop_h],
        SplitMenu::Vert if split.vert.is_none() => vec![add_v],
        SplitMenu::Vert => vec![drop_v],
        SplitMenu::Both if split.is_both() => vec![drop_h, drop_v],
        SplitMenu::Both => {
            let mut out = Vec::new();
            if split.horz.is_none() {
                out.push(add_h);
            }
            if split.vert.is_none() {
                out.push(add_v);
            }
            out
        }
    }
}

/// ペインの本文の最小の大きさ (幅, 高さ)。`geo` は分けていない(ペインの四角が無い)ときの区画。
/// 高さはルーラー(出しているとき)+ 2 行 + 横スクロールバー、幅は行番号の欄 + 8 桁 + 縦スクロールバー
pub fn pane_min_size(geo: &Geometry) -> (i32, i32) {
    let h = geo.rows_offset() + MIN_LINES * geo.line_height() + geo.hbar_height();
    let gutter = geo.text_x() - geo.pane_rect().x;
    let w = gutter + (MIN_COLS as f32 * geo.metrics.cell_width).ceil() as i32 + geo.bar();
    (w, h)
}

/// 分割バーで分ける領域のうち、最初の側の大きさ。最小の大きさが両側に取れないときは、比のまま切り詰める
fn first_size(total: i32, ratio: f32, bar: i32, min: i32) -> i32 {
    let avail = (total - bar).max(0);
    let first = (f64::from(ratio) * f64::from(avail)).round() as i32;
    if avail >= 2 * min {
        first.clamp(min, avail - min)
    } else {
        first.clamp(0, avail)
    }
}

/// 最初の側の大きさ `first` を、比にする(`first_size` の逆)
pub fn ratio_of(first: i32, total: i32, bar: i32) -> f32 {
    let avail = (total - bar).max(1);
    (first as f32 / avail as f32).clamp(0.0, 1.0)
}

/// ペインの並びと分割バーの位置
#[derive(Clone, Debug, PartialEq)]
pub struct PaneLayout {
    /// 分ける領域(編集の領域)
    pub area: Rect,
    /// 分割バーの太さ
    pub bar: i32,
    /// (番号, 四角)。番号の昇順
    pub panes: Vec<(usize, Rect)>,
    pub horz_bar: Option<Rect>,
    pub vert_bar: Option<Rect>,
}

/// 編集領域 `area` を分割設定 `split` で分割する。`min` はペイン最小サイズ (幅, 高さ)
pub fn layout(area: Rect, split: &Split, bar: i32, min: (i32, i32)) -> PaneLayout {
    let (min_w, min_h) = min;
    let rows: Vec<(i32, i32)> = match split.horz {
        Some(r) => {
            let first = first_size(area.h, r, bar, min_h);
            vec![
                (area.y, first),
                (area.y + first + bar, (area.h - first - bar).max(0)),
            ]
        }
        None => vec![(area.y, area.h)],
    };
    let cols: Vec<(i32, i32)> = match split.vert {
        Some(r) => {
            let first = first_size(area.w, r, bar, min_w);
            vec![
                (area.x, first),
                (area.x + first + bar, (area.w - first - bar).max(0)),
            ]
        }
        None => vec![(area.x, area.w)],
    };
    let mut panes = Vec::new();
    for (r, &(y, h)) in rows.iter().enumerate() {
        for (c, &(x, w)) in cols.iter().enumerate() {
            panes.push((number_of(r, c), Rect::new(x, y, w, h)));
        }
    }
    let horz_bar = split
        .horz
        .map(|_| Rect::new(area.x, rows[0].0 + rows[0].1, area.w, bar));
    let vert_bar = split
        .vert
        .map(|_| Rect::new(cols[0].0 + cols[0].1, area.y, bar, area.h));
    PaneLayout {
        area,
        bar,
        panes,
        horz_bar,
        vert_bar,
    }
}

/// 分割バーの当たり
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitBarHit {
    Horz,
    Vert,
    /// 2 本の交わる所
    Cross,
}

impl PaneLayout {
    /// ペイン `number` の四角
    pub fn rect_of(&self, number: usize) -> Option<Rect> {
        self.panes
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, r)| *r)
    }

    /// 点 (x, y) の下のペインの番号
    pub fn pane_at(&self, x: i32, y: i32) -> Option<usize> {
        self.panes
            .iter()
            .find(|(_, r)| r.contains_point(x, y))
            .map(|(n, _)| *n)
    }

    /// 点 (x, y) の下の分割バー。交わる所は、2 本のバーそれぞれを太さの半分だけ広げた四角の重なり
    pub fn bar_at(&self, x: i32, y: i32) -> Option<SplitBarHit> {
        let half = self.bar / 2;
        if let (Some(h), Some(v)) = (self.horz_bar, self.vert_bar) {
            let cross = Rect::new(v.x - half, h.y - half, v.w + self.bar, h.h + self.bar);
            if cross.contains_point(x, y) {
                return Some(SplitBarHit::Cross);
            }
        }
        if self.horz_bar.is_some_and(|r| r.contains_point(x, y)) {
            return Some(SplitBarHit::Horz);
        }
        if self.vert_bar.is_some_and(|r| r.contains_point(x, y)) {
            return Some(SplitBarHit::Vert);
        }
        None
    }
}

/// 分割バーをドラッグして離したときの結果
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragResult {
    /// この比に動かす
    Move(f32),
    /// どちらかの側が最小の大きさを下回った。`keep_first` なら最初(上・左)の側が残り、もう一方は消える
    Crush { keep_first: bool },
}

/// 分割バーを、領域(始まり `start`、長さ `total`)の中で、ポインターの位置 `pos`(バーの中央)まで動かしたときの結果。
/// 両側に最小の大きさ `min` が取れない小さな領域では、つぶさずに比を詰めるだけ
pub fn drag_bar(start: i32, total: i32, bar: i32, min: i32, pos: i32) -> DragResult {
    let avail = (total - bar).max(0);
    let first = pos - start - bar / 2;
    if avail < 2 * min {
        return DragResult::Move(ratio_of(first.clamp(0, avail), total, bar));
    }
    if first < min {
        DragResult::Crush { keep_first: false }
    } else if avail - first < min {
        DragResult::Crush { keep_first: true }
    } else {
        DragResult::Move(ratio_of(first, total, bar))
    }
}

/// ドラッグ中に表示するインジケータ矩形。`horizontal` なら横分割バー(上下分割)、そうでなければ縦。
/// 領域内に収める
pub fn drag_marker(area: Rect, bar: i32, horizontal: bool, pos: i32) -> Rect {
    if horizontal {
        let y = (pos - bar / 2).clamp(area.y, (area.bottom() - bar).max(area.y));
        Rect::new(area.x, y, area.w, bar)
    } else {
        let x = (pos - bar / 2).clamp(area.x, (area.right() - bar).max(area.x));
        Rect::new(x, area.y, bar, area.h)
    }
}

/// 分割スイッチを出すペインの番号 (横の分割バーを足すもの, 縦の分割バーを足すもの)。
/// 横のスイッチは、横の分割バーが無いとき、最上段の右端のペインの縦スクロールバーの上端に。
/// 縦のスイッチは、縦の分割バーが無いとき、最下段の左端のペインの横スクロールバーの左端に
pub fn switch_panes(split: Split) -> (Option<usize>, Option<usize>) {
    (
        split.horz.is_none().then(|| number_of(0, split.cols() - 1)),
        split.vert.is_none().then(|| number_of(split.rows() - 1, 0)),
    )
}

/// スクロールの同期の相手: (ペインの番号, 縦をそろえる, 横をそろえる)。
/// 縦は同じ段(左右に並んだ)ペイン、横は同じ列(上下に並んだ)ペイン。`vertical`・`horizontal` は動いた向きと設定の両方が成り立つとき
pub fn sync_partners(
    split: Split,
    source: usize,
    vertical: bool,
    horizontal: bool,
) -> Vec<(usize, bool, bool)> {
    split
        .numbers()
        .into_iter()
        .filter(|&n| n != source)
        .filter_map(|n| {
            let v = vertical && row_of(n) == row_of(source);
            let h = horizontal && col_of(n) == col_of(source);
            (v || h).then_some((n, v, h))
        })
        .collect()
}

/// Ctrl+Tab・Shift+Ctrl+Tab の行き先
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneStep {
    /// このウィンドウの別のペインへ
    Pane(usize),
    /// 次(前)のウィンドウへ
    OtherWindow,
}

/// 今のペイン `current` から、番号の順(`forward` でなければ逆順)で次のペインへ。
/// 端のペインからは、ほかのウィンドウがあれば(`other_windows`)そちらへ。無ければ反対の端のペインへ回る
pub fn step_pane(split: Split, current: usize, forward: bool, other_windows: bool) -> PaneStep {
    let numbers = split.numbers();
    let at = numbers.iter().position(|&n| n == current).unwrap_or(0);
    let next = if forward {
        (at + 1 < numbers.len()).then(|| numbers[at + 1])
    } else {
        at.checked_sub(1).map(|i| numbers[i])
    };
    match next {
        Some(n) => PaneStep::Pane(n),
        None if other_windows => PaneStep::OtherWindow,
        None if forward => PaneStep::Pane(numbers[0]),
        None => PaneStep::Pane(numbers[numbers.len() - 1]),
    }
}

/// 論理行 `first` から `old` 行を `new` 行に置き換えたとき、ほかのペインの先頭の論理行 `top` が、
/// 同じ文字を見続けるようにずらした先。先頭より上の編集は行数の差だけずらし、先頭の行や下の編集では動かさない。
/// 先頭が置き換えた範囲の中にあったときは、範囲の始まりからの距離を保って範囲に収める
pub fn follow_top(top: usize, first: usize, old: usize, new: usize) -> usize {
    if top >= first + old {
        top - old + new
    } else if top > first {
        first + (top - first).min(new)
    } else {
        top
    }
}

/// 分割バー・分割スイッチ・ドラッグの印の描画に渡す四角
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitChrome {
    pub bars: Vec<Rect>,
    pub switches: Vec<Rect>,
    /// ドラッグの途中の印(本文の上に重ねる)
    pub marks: Vec<Rect>,
}

/// 分割バー・分割スイッチ・ドラッグインジケータの描画命令を `dirty` と重なる分だけ `list` 末尾に追加する。
/// 色はパレットの現在色(バーとスイッチはステータスバー境界線色、インジケータはスクロールバーのつまみ色。
/// スクロールバーの溝と同化しない色)
pub fn push_split_chrome(list: &mut DrawList, chrome: &SplitChrome, pal: &Palette, dirty: Rect) {
    for r in chrome.bars.iter().chain(&chrome.switches) {
        if let Some(c) = r.intersect(&dirty) {
            list.items.push(fill(c, pal.status_bar_border.fg));
        }
    }
    for r in &chrome.marks {
        if let Some(c) = r.intersect(&dirty) {
            list.items.push(fill(c, pal.scroll_bar.fg));
        }
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/panes/tests.rs"]
mod tests;
