//! ミニマップ: ウィンドウ右端に文書を縮小した色帯で表示するコンポーネント。
//!
//! 1 行(折り返し時は 1 表示行。以下「単位行」)を高さ 2 論理ピクセルの帯として 3 論理ピクセル間隔で並べる。
//! 1 桁 = 1 論理ピクセル(全角は 2)で、左からマーク欄・余白・本文帯。文字は描画せず、非空白の連続区間を
//! その色(ハイライト色と本文背景色を 50% ずつブレンドした色)の横線として塗る。
//!
//! 縮尺・位置と単位行の対応・帯矩形・マーク・ツールチップ文字列・キャッシュ再構築の判定は、
//! ウィンドウ無しで検証可能な純粋関数・型に分離している。保持するのは「表示可能な行数分のみ」(`MinimapCache`)。

use std::collections::VecDeque;
use std::ops::Range;

use reppuu_core::{DiffRange, MarkColor};
use reppuu_platform::{Color, DrawItem, Palette, Rect};

use crate::columns::Columns;
use crate::highlight::{HighlightQuery, StyleSpan, clip_spans};
use crate::screen::{
    ScreenParams, diff_color, diff_mark_at, floor_char_boundary, is_modified_line, line_columns,
};

/// 単位行を並べる間隔・帯の高さ・印の欄の幅・本文との余白(論理ピクセル)
pub const ROW_PITCH_DIP: f64 = 3.0;
pub const ROW_HEIGHT_DIP: f64 = 2.0;
pub const MARK_WIDTH_DIP: f64 = 4.0;
pub const MARK_GAP_DIP: f64 = 2.0;
/// 左の境の線の太さ(物理ピクセル)
pub const BORDER_PX: i32 = 1;
/// 1 行の矩形の数の上限(超えた分は描かない)
pub const RUNS_MAX: usize = 48;
/// ツールチップに出す行の数と、1 行の文字数の上限
pub const TIP_LINES: usize = 3;
pub const TIP_CHARS: usize = 120;
/// 1 行から読むバイト数の最小(幅に入る桁の分に足りなくても、これだけは読む)
const HEAD_BYTES_MIN: usize = 256;
/// 1 桁あたりに読むバイト数の上限
const BYTES_PER_COL: usize = 4;

/// ミニマップの四角と表示スケール。寸法はここから求める(物理ピクセル)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapGeom {
    pub rect: Rect,
    pub scale: f64,
}

fn px(dip: f64, scale: f64) -> i32 {
    ((dip * scale.max(0.1)).round() as i32).max(1)
}

impl MinimapGeom {
    /// 単位行を並べる間隔
    pub fn pitch(&self) -> i32 {
        px(ROW_PITCH_DIP, self.scale)
    }

    /// 帯の高さ
    pub fn row_h(&self) -> i32 {
        px(ROW_HEIGHT_DIP, self.scale).min(self.pitch())
    }

    /// 入る単位行の数 M
    pub fn capacity(&self) -> usize {
        (self.rect.h.max(0) / self.pitch()) as usize
    }

    /// 印の欄の左端と幅
    pub fn mark_x(&self) -> i32 {
        self.rect.x + BORDER_PX
    }

    pub fn mark_w(&self) -> i32 {
        px(MARK_WIDTH_DIP, self.scale)
    }

    /// 本文の帯の左端(桁 0 の左端)
    pub fn text_x(&self) -> i32 {
        self.mark_x() + self.mark_w() + px(MARK_GAP_DIP, self.scale)
    }

    /// 本文の帯に入る桁数(1 桁 = 1 論理ピクセル)
    pub fn cols(&self) -> u32 {
        let width = (self.rect.right() - self.text_x()).max(0);
        (f64::from(width) / self.scale.max(0.1)).floor() as u32
    }

    /// 桁 `col` の左端の x
    pub fn col_x(&self, col: u32) -> i32 {
        self.text_x() + (f64::from(col) * self.scale.max(0.1)).round() as i32
    }

    /// ミニマップの先頭の単位行が `first` のとき、単位行 `unit` の上端の y
    pub fn row_y(&self, unit: usize, first: usize) -> i32 {
        let diff = unit as i64 - first as i64;
        let rows = i32::try_from(diff).unwrap_or(if diff < 0 { i32::MIN } else { i32::MAX });
        self.rect.y + rows * self.pitch()
    }

    /// 縦の位置 `y` にある単位行(全体で `total` 個、ミニマップの先頭が `first`)。
    /// 行の無い所は最後の行。ミニマップの外の上は先頭、下は入る最後の行。行が 1 つも無ければ None
    pub fn unit_at(&self, y: i32, first: usize, total: usize) -> Option<usize> {
        if total == 0 {
            return None;
        }
        let off = ((y - self.rect.y).max(0) / self.pitch()) as usize;
        let last_in_window = first + self.capacity().saturating_sub(1);
        Some((first + off).min(last_in_window).min(total - 1))
    }
}

/// ミニマップの先頭の単位行。全体の単位行数 `n`・ミニマップに入る数 `m`・本文 1 ページの行数 `v`・本文の先頭行 `t` から。
/// `n` が `m` 以下なら先頭から全部。それより多いときは `round((n - m) × t ÷ max(1, n - v))` を 0〜`n - m` に収める
pub fn first_row(n: usize, m: usize, v: usize, t: usize) -> usize {
    if n <= m {
        return 0;
    }
    let denom = n.saturating_sub(v).max(1) as f64;
    let first = ((n - m) as f64 * t as f64 / denom).round();
    (first as usize).min(n - m)
}

/// 今のペインの画面に入っている単位行の範囲(本文の先頭が `t`、1 ページが `v`、全体が `n`)。無ければ None
pub fn view_units(t: usize, v: usize, n: usize) -> Option<Range<usize>> {
    let start = t.min(n);
    let end = t.saturating_add(v.max(1)).min(n);
    (start < end).then_some(start..end)
}

/// 色を半分ずつ混ぜる(帯の色: 文字の色と本文の背景色)
pub fn mix(a: Color, b: Color) -> Color {
    let half = |x: u8, y: u8| ((u16::from(x) + u16::from(y)) / 2) as u8;
    Color::rgb(half(a.r, b.r), half(a.g, b.g), half(a.b, b.b))
}

/// 帯の矩形 1 つ: 桁 `col` から `cols` 桁、色 `color`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub col: u32,
    pub cols: u32,
    pub color: Color,
}

/// マークの種類(マーク欄に表示する)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Bookmark,
    Diff(MarkColor),
    Modified,
}

/// 論理行 `line` のマーク。重複時は ブックマーク → 差分マーク → 変更行 の優先順で 1 つ選ぶ
pub fn mark_of(
    line: usize,
    bookmarks: &[usize],
    diff: &[DiffRange],
    modified: &[(usize, usize)],
) -> Option<MarkKind> {
    if bookmarks.binary_search(&line).is_ok() {
        Some(MarkKind::Bookmark)
    } else if let Some(m) = diff_mark_at(diff, line) {
        Some(MarkKind::Diff(m.color))
    } else if is_modified_line(modified, line) {
        Some(MarkKind::Modified)
    } else {
        None
    }
}

/// 印の色: ブックマーク・差分の印・変更した行の行番号の文字の色
pub fn mark_color(kind: MarkKind, pal: &Palette) -> Color {
    match kind {
        MarkKind::Bookmark => pal.bookmark.fg,
        MarkKind::Diff(c) => diff_color(pal, c).fg,
        MarkKind::Modified => pal.line_number_modified.fg,
    }
}

/// キャッシュ済みの単位行 1 行分: 帯の矩形リストと所属する論理行(マークは描画時に論理行から引く)
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MmRow {
    pub runs: Vec<Run>,
    pub line: usize,
}

/// 印のもとになる並び(今の文書のブックマーク・差分の印・変更した行)
#[derive(Clone, Copy, Debug)]
pub struct MarkSources<'a> {
    pub bookmarks: &'a [usize],
    pub diff: &'a [DiffRange],
    pub modified: &'a [(usize, usize)],
}

impl MarkSources<'_> {
    /// 論理行 `line` の印
    pub fn mark_of(&self, line: usize) -> Option<MarkKind> {
        mark_of(line, self.bookmarks, self.diff, self.modified)
    }

    /// 並びの見分け(変わったら印を描き直す)
    pub fn signature(&self) -> u64 {
        marks_signature(self.bookmarks, self.diff, self.modified)
    }
}

/// 空白(半角・全角・タブ・制御文字)か
fn is_blank(c: char) -> bool {
    c.is_whitespace() || c.is_control()
}

/// 1 行(か、折り返した表示行 1 つ)の帯の矩形の並び。`text` は読んだ文字列(先頭の桁が `col0`)で、
/// 字下げ(折り返した行) `indent` 桁を足した桁から数える。幅 `cols` 桁に入る分だけ。`spans` は色の範囲(`text` の中の
/// バイトの範囲。昇順で重ならない)。色の無い所は `default_fg`。空白の所は出さず、同じ色の続きは 1 つにまとめ、
/// `RUNS_MAX` 個まで。色は `bg`(本文の背景色)と半分ずつ混ぜる
#[allow(clippy::too_many_arguments)]
pub fn row_runs(
    columns: &Columns,
    text: &str,
    col0: u32,
    indent: u32,
    spans: &[StyleSpan],
    cols: u32,
    default_fg: Color,
    bg: Color,
) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut at = 0;
    for cell in columns.layout_from(text, col0, col0.saturating_add(cols)) {
        let col = indent + (cell.col - col0);
        if col >= cols {
            break;
        }
        let blank = cell.is_tab
            || text[cell.start..cell.end]
                .chars()
                .next()
                .is_none_or(is_blank);
        if blank {
            continue;
        }
        while at < spans.len() && spans[at].0.end <= cell.start {
            at += 1;
        }
        let fg = match spans.get(at) {
            Some((range, item)) if range.start <= cell.start => item.fg,
            _ => default_fg,
        };
        let color = mix(fg, bg);
        let width = cell.cols.min(cols - col);
        match runs.last_mut() {
            Some(last) if last.color == color && last.col + last.cols == col => {
                last.cols += width;
            }
            _ => {
                if runs.len() >= RUNS_MAX {
                    break;
                }
                runs.push(Run {
                    col,
                    cols: width,
                    color,
                });
            }
        }
    }
    runs
}

/// 論理行 `line` から `TIP_LINES` 行(全体 `total` 行を超えない)の範囲
pub fn tip_range(line: usize, total: usize) -> Range<usize> {
    let start = line.min(total);
    start..start.saturating_add(TIP_LINES).min(total)
}

/// ツールチップの文字: 1 行ごとに `TIP_CHARS` 文字まで、タブは空白 1 つにして、改行でつなぐ
pub fn tooltip_text(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| {
            l.chars()
                .take(TIP_CHARS)
                .map(|c| if c == '\t' { ' ' } else { c })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 印のもとになる並び(ブックマーク・差分の印・変更した行)の見分け。変わったら印を描き直す
pub fn marks_signature(
    bookmarks: &[usize],
    diff: &[DiffRange],
    modified: &[(usize, usize)],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bookmarks.hash(&mut h);
    for r in diff {
        (r.first, r.last, r.mark.color as u8, r.mark.glyph as u8).hash(&mut h);
    }
    modified.hash(&mut h);
    h.finish()
}

/// 次に描き直す単位行
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Dirty {
    #[default]
    None,
    /// 入る行の全部
    All,
    /// この範囲の単位行
    Rows(Vec<Range<usize>>),
}

/// 編集後の再構築方針
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditRebuild {
    /// この範囲の単位行だけ
    Rows(Range<usize>),
    /// この単位行から下
    From(usize),
    /// 全部
    All,
}

/// 編集 `change` のあとに作り直す所。`first_unit` は書き換えた最初の論理行の最初の単位行、`new_units` は書き換えたあとの
/// その範囲の単位行の数。`down` は、書き換えた所より下も変わるか(表示行の位置がずれる・色分けの状態が変わる)。
/// 行の数が変わらない書き換えはその行だけ、行の数が変わる書き換えは書き換えた行から下、全体の入れ替えは全部
pub fn edit_rebuild(
    change: reppuu_core::LineChange,
    first_unit: usize,
    new_units: usize,
    down: bool,
) -> EditRebuild {
    use reppuu_core::LineChange;
    match change {
        LineChange::Span { old, new, .. } if old == new && !down => {
            EditRebuild::Rows(first_unit..first_unit + new_units.max(1))
        }
        LineChange::Span { .. } => EditRebuild::From(first_unit),
        LineChange::None | LineChange::All => EditRebuild::All,
    }
}

/// ウィンドウごとに保持するミニマップ表示行のキャッシュ。先頭単位行が動いた場合は行数分シフトし、
/// 新しく表示領域に入った行だけを構築する。再構築対象・再描画対象を追跡する
#[derive(Clone, Debug, Default)]
pub struct MinimapCache {
    /// 貯めている先頭の単位行
    first: usize,
    /// `first` から並ぶ単位行(`None` はまだ作っていない・作り直す)
    rows: VecDeque<Option<MmRow>>,
    dirty: Dirty,
    /// 前に塗った表示範囲(単位行)
    view: Option<Range<usize>>,
    /// 貯めたものの前提(幅・スケール・折り返し・文書のタイプなど)。変わったら捨てる
    key: u64,
}

impl MinimapCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 貯めている先頭の単位行
    pub fn first(&self) -> usize {
        self.first
    }

    /// 貯めている行の数(入る行の数と全体の行数の小さいほう)
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 単位行 `unit` の貯めたもの(まだ作っていない・範囲の外は None)
    pub fn get(&self, unit: usize) -> Option<&MmRow> {
        unit.checked_sub(self.first)
            .and_then(|i| self.rows.get(i))
            .and_then(Option::as_ref)
    }

    /// 前に塗った表示範囲
    pub fn view(&self) -> Option<Range<usize>> {
        self.view.clone()
    }

    /// すべて破棄して次回全体を再描画する
    pub fn invalidate_all(&mut self) {
        self.rows.iter_mut().for_each(|r| *r = None);
        self.dirty = Dirty::All;
    }

    /// キャッシュは保持したまま次回全体を再描画する(マーク変更時)
    pub fn repaint_all(&mut self) {
        self.dirty = Dirty::All;
    }

    /// 描画条件のキー(`key`)が変わっていれば全破棄する。変わったら true
    pub fn set_key(&mut self, key: u64) -> bool {
        if self.key == key {
            return false;
        }
        self.key = key;
        self.invalidate_all();
        true
    }

    /// 範囲 `range` の単位行を作り直す(貯めている範囲に重なる分)。その行を描き直す
    pub fn invalidate_rows(&mut self, range: Range<usize>) {
        let end = self.first + self.rows.len();
        let (a, b) = (range.start.max(self.first), range.end.min(end));
        if a >= b {
            return;
        }
        for u in a..b {
            self.rows[u - self.first] = None;
        }
        self.touch(a..b);
    }

    /// 単位行 `unit` から下を作り直す
    pub fn invalidate_from(&mut self, unit: usize) {
        self.invalidate_rows(unit..usize::MAX);
    }

    /// 編集で作り直す所を当てる
    pub fn apply(&mut self, rebuild: &EditRebuild) {
        match rebuild {
            EditRebuild::Rows(r) => self.invalidate_rows(r.clone()),
            EditRebuild::From(u) => self.invalidate_from(*u),
            EditRebuild::All => self.invalidate_all(),
        }
    }

    fn touch(&mut self, range: Range<usize>) {
        match &mut self.dirty {
            Dirty::All => {}
            Dirty::None => self.dirty = Dirty::Rows(vec![range]),
            Dirty::Rows(v) => v.push(range),
        }
    }

    /// 貯める範囲を、先頭が `first`・行の数が `count` に合わせる。先頭が変わったら、行の数だけずらして
    /// (入りきらないほど動いたら全部捨てて)全体を描き直す。行の数が変わったときも全体を描き直す。変わったら true
    pub fn set_window(&mut self, first: usize, count: usize) -> bool {
        let mut changed = false;
        if first != self.first {
            let delta = first.abs_diff(self.first);
            if delta >= self.rows.len().max(1) {
                self.rows.iter_mut().for_each(|r| *r = None);
            } else if first > self.first {
                for _ in 0..delta {
                    self.rows.pop_front();
                }
            } else {
                for _ in 0..delta {
                    self.rows.push_front(None);
                }
            }
            self.first = first;
            changed = true;
        }
        if self.rows.len() != count {
            self.rows.resize(count, None);
            changed = true;
        }
        if changed {
            self.dirty = Dirty::All;
        }
        changed
    }

    /// 表示範囲(単位行)が変わった。塗りが変わった行を描き直す
    pub fn set_view(&mut self, view: Option<Range<usize>>) {
        if self.view == view {
            return;
        }
        match (self.view.clone(), view.clone()) {
            (Some(a), Some(b)) => {
                if a.start != b.start {
                    self.touch(a.start.min(b.start)..a.start.max(b.start));
                }
                if a.end != b.end {
                    self.touch(a.end.min(b.end)..a.end.max(b.end));
                }
            }
            (Some(r), None) | (None, Some(r)) => self.touch(r),
            (None, None) => {}
        }
        self.view = view;
    }

    /// まだ作っていない単位行の範囲(昇順。単位行の番号で)
    pub fn missing(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            if row.is_some() {
                continue;
            }
            let unit = self.first + i;
            match out.last_mut() {
                Some(last) if last.end == unit => last.end += 1,
                _ => out.push(unit..unit + 1),
            }
        }
        out
    }

    /// 単位行 `first_unit` から並ぶ行を入れる(範囲の外は捨てる)
    pub fn put(&mut self, first_unit: usize, rows: Vec<MmRow>) {
        for (k, row) in rows.into_iter().enumerate() {
            let Some(i) = (first_unit + k).checked_sub(self.first) else {
                continue;
            };
            if let Some(slot) = self.rows.get_mut(i) {
                *slot = Some(row);
            }
        }
    }

    /// 再描画対象を取り出す(取り出し後は空になる)
    pub fn take_dirty(&mut self) -> Dirty {
        std::mem::take(&mut self.dirty)
    }

    /// 描き直す所があるか
    pub fn is_dirty(&self) -> bool {
        self.dirty != Dirty::None
    }
}

/// `Dirty` を、ミニマップの先頭が `first` のときの画面の矩形にする。ミニマップの四角に収める
pub fn dirty_rects(dirty: &Dirty, g: &MinimapGeom, first: usize) -> Vec<Rect> {
    match dirty {
        Dirty::None => Vec::new(),
        Dirty::All => vec![g.rect],
        Dirty::Rows(ranges) => ranges
            .iter()
            .filter_map(|r| {
                let y0 = g.row_y(r.start.max(first), first);
                let y1 = g.row_y(r.end.max(first).min(first + g.capacity()), first);
                let band = Rect::new(g.rect.x, y0, g.rect.w, (y1 - y0).max(0));
                band.intersect(&g.rect)
            })
            .collect(),
    }
}

/// 単位行 `range` の帯の矩形の並びを作る。1 行の本文は、幅に入る桁の分だけ読む。
/// 折り返しているとき(`p.wrap`)は表示行ごと、そうでなければ論理行ごと
pub fn build_rows(p: &ScreenParams, g: &MinimapGeom, range: Range<usize>) -> Vec<MmRow> {
    if range.is_empty() {
        return Vec::new();
    }
    if p.wrap.spec.is_on() && p.wrap.index.is_some() {
        build_wrapped(p, g, range)
    } else {
        build_plain(p, g, range)
    }
}

/// 論理行ごと(折り返さないとき)
fn build_plain(p: &ScreenParams, g: &MinimapGeom, range: Range<usize>) -> Vec<MmRow> {
    let buf = &p.doc.buffer;
    let pal = p.palette;
    let cols = g.cols();
    let cap = (cols as usize * BYTES_PER_COL).max(HEAD_BYTES_MIN);
    buf.lines_from(range.start, range.len(), cap)
        .into_iter()
        .map(|line| {
            let long = line
                .long
                .then(|| buf.long_line(line.start))
                .flatten()
                .map(|ll| ll.window(buf, 0, cols));
            let is_long = long.is_some();
            let (start, col0, text, partial) = match long {
                Some((rel, col0, text)) => (line.start + rel, col0, text, true),
                None => (line.start, 0, line.text.clone(), line.truncated),
            };
            let spans = p.edit.highlight.map_or_else(Vec::new, |highlight| {
                highlight(&HighlightQuery {
                    line: line.number,
                    line_start: line.start,
                    start,
                    text: &text,
                    partial,
                })
            });
            let columns = line_columns(p.columns, is_long);
            MmRow {
                runs: row_runs(
                    columns,
                    &text,
                    col0,
                    0,
                    &spans,
                    cols,
                    pal.text.fg,
                    pal.text.bg,
                ),
                line: line.number,
            }
        })
        .collect()
}

/// 表示行ごと(折り返しているとき)。単位行の番号は、文書の先頭から数えた表示行の通し番号
fn build_wrapped(p: &ScreenParams, g: &MinimapGeom, range: Range<usize>) -> Vec<MmRow> {
    let (Some(index), buf, pal) = (p.wrap.index, &p.doc.buffer, p.palette) else {
        return Vec::new();
    };
    let layout = p.wrap.layout_estimate(buf, p.columns);
    let cols = g.cols();
    let row_cap = (cols as usize * BYTES_PER_COL).max(HEAD_BYTES_MIN);
    let total_lines = buf.len_lines();
    // 最初の単位行がある論理行と、その中の表示行の番号
    let (mut line, _) = index.locate_row(range.start as u64, &layout);
    let base = index.row_of_line(line, &layout).value as usize;
    let mut from = u32::try_from(range.start.saturating_sub(base)).unwrap_or(u32::MAX);
    from = from.min(layout.rows_in_line(line).saturating_sub(1));
    let mut out: Vec<MmRow> = Vec::with_capacity(range.len());
    while out.len() < range.len() && line < total_lines {
        let want = u32::try_from(range.len() - out.len()).unwrap_or(u32::MAX);
        let spans = layout.rows(line, from, want);
        if spans.is_empty() {
            // 表示行を返さない行(表の見込みとずれたとき)も 1 つ数えて進む
            out.push(MmRow {
                runs: Vec::new(),
                line,
            });
            line += 1;
            from = 0;
            continue;
        }
        let line_start = buf.line_start(line);
        let whole = buf
            .lines_from(line, 1, usize::MAX)
            .pop()
            .filter(|l| !l.long);
        // 普通の行は、行全体で色分けを求めて表示行ごとに切る(長い行は表示行ごとに求める)
        let styled_all: Vec<StyleSpan> = match (&whole, p.edit.highlight) {
            (Some(l), Some(highlight)) => highlight(&HighlightQuery {
                line,
                line_start: l.start,
                start: l.start,
                text: &l.text,
                partial: l.truncated,
            }),
            _ => Vec::new(),
        };
        let columns = line_columns(p.columns, whole.is_none());
        for s in &spans {
            if out.len() >= range.len() {
                break;
            }
            let (text, styled): (String, Vec<StyleSpan>) = if let Some(l) = &whole {
                let end = floor_char_boundary(&l.text, s.end.min(l.text.len()));
                let start = floor_char_boundary(&l.text, s.start.min(end));
                let stop = floor_char_boundary(&l.text[start..end], row_cap) + start;
                (
                    l.text[start..stop].to_string(),
                    clip_spans(&styled_all, start..stop),
                )
            } else {
                let stop = s.end.min(s.start + row_cap);
                let text = buf.slice(line_start + s.start..line_start + stop);
                let styled = p.edit.highlight.map_or_else(Vec::new, |highlight| {
                    highlight(&HighlightQuery {
                        line,
                        line_start,
                        start: line_start + s.start,
                        text: &text,
                        partial: true,
                    })
                });
                (text, styled)
            };
            out.push(MmRow {
                runs: row_runs(
                    columns,
                    &text,
                    0,
                    s.indent,
                    &styled,
                    cols,
                    pal.text.fg,
                    pal.text.bg,
                ),
                line,
            });
        }
        line += 1;
        from = 0;
    }
    out
}

/// まだ作っていない単位行を作って貯める。`total` は全体の単位行の数(これを超える行は作らない)
pub fn fill_missing(cache: &mut MinimapCache, p: &ScreenParams, g: &MinimapGeom, total: usize) {
    for range in cache.missing() {
        let range = range.start..range.end.min(total);
        if range.is_empty() {
            continue;
        }
        let rows = build_rows(p, g, range.clone());
        cache.put(range.start, rows);
    }
}

/// ミニマップの描画命令を `items` に追加する(背景はそのまま、`dirty` と重なる部分のみ)。
/// 描画順は 表示範囲の塗り → 左端の境界線 → マーク → 帯。`cache` に構築済みの行だけを描画する。マークは `marks` から論理行で参照する
pub fn push_minimap(
    items: &mut Vec<DrawItem>,
    g: &MinimapGeom,
    cache: &MinimapCache,
    pal: &Palette,
    marks: &MarkSources,
    dirty: Rect,
) {
    let Some(clip) = g.rect.intersect(&dirty) else {
        return;
    };
    let first = cache.first();
    let pitch = g.pitch();
    let fill = |items: &mut Vec<DrawItem>, r: Rect, color: Color| {
        if let Some(r) = r.intersect(&clip) {
            items.push(DrawItem::FillRect {
                x: r.x as f32,
                y: r.y as f32,
                w: r.w as f32,
                h: r.h as f32,
                color,
            });
        }
    };
    // 表示範囲(ミニマップの横いっぱい)
    if let Some(view) = cache.view() {
        let end = first + g.capacity();
        let (a, b) = (view.start.max(first), view.end.min(end));
        if a < b {
            let y0 = g.row_y(a, first);
            let y1 = g.row_y(b, first);
            fill(
                items,
                Rect::new(
                    g.rect.x + BORDER_PX,
                    y0,
                    (g.rect.w - BORDER_PX).max(0),
                    y1 - y0,
                ),
                pal.minimap_view.bg,
            );
        }
    }
    // 左端の境の線
    fill(
        items,
        Rect::new(g.rect.x, g.rect.y, BORDER_PX, g.rect.h),
        pal.line_number_border.fg,
    );
    let row_h = g.row_h();
    for i in 0..cache.len() {
        let unit = first + i;
        let y = g.row_y(unit, first);
        if y + pitch <= clip.y || y >= clip.bottom() {
            continue;
        }
        let Some(row) = cache.get(unit) else {
            continue;
        };
        if let Some(kind) = marks.mark_of(row.line) {
            fill(
                items,
                Rect::new(g.mark_x(), y, g.mark_w(), row_h),
                mark_color(kind, pal),
            );
        }
        for run in &row.runs {
            let x0 = g.col_x(run.col);
            let x1 = g.col_x(run.col + run.cols).max(x0 + 1);
            fill(items, Rect::new(x0, y, x1 - x0, row_h), run.color);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/minimap/tests.rs"]
mod tests;
