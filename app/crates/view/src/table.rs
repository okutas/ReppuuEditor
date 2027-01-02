//! 表形式表示の状態と寸法: カレントセル・選択範囲・表示位置、ヘッダー帯と列の配置、当たり判定、スクロール範囲。
//!
//! 描画(`tablepaint.rs`)と app のキー・マウス処理で共通の寸法を使うため、ウィンドウ非依存の純粋関数にしている。
//! 行はレコード番号(0 始まり)、列はフィールド番号(0 始まり)。最終レコードの直下に、未作成レコード用の
//! 「空行」を 1 行だけ置く(番号はレコード数と同じ)。

use reppuu_csv::{TABLE_COLUMN_WIDTH_DEFAULT, TABLE_COLUMNS_MAX};
use reppuu_platform::Rect;

use crate::scroll::Scroll;

/// 行番号帯の幅に追加する桁数(レコード番号の桁数に加算)
const BAND_PAD_COLS: usize = 2;
/// カレントセルの枠線幅(表示スケール 1 時の物理ピクセル)
const CURSOR_THICKNESS: f32 = 2.0;
/// 列境界ドラッグのヒット幅(境界の左右。表示スケール 1 時の物理ピクセル)
const BORDER_GRAB: f32 = 3.0;

/// セルの位置
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellPos {
    pub row: usize,
    pub col: usize,
}

impl CellPos {
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// 範囲が、列や行の全体に及ぶか
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelSpan {
    /// 起点のセルと今のセルを対角とする矩形
    #[default]
    Cells,
    /// 起点と今のセルの列の全体(すべてのレコード)
    Cols,
    /// 起点と今のセルの行の全体(すべての列)
    Rows,
    /// 表の全体
    All,
}

/// 範囲の矩形(両端を含む)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRange {
    pub first: CellPos,
    pub last: CellPos,
}

impl CellRange {
    pub fn contains(&self, c: CellPos) -> bool {
        (self.first.row..=self.last.row).contains(&c.row)
            && (self.first.col..=self.last.col).contains(&c.col)
    }

    pub fn rows(&self) -> usize {
        self.last.row - self.first.row + 1
    }

    pub fn cols(&self) -> usize {
        self.last.col - self.first.col + 1
    }
}

/// 表の外形: レコード数と列数(今のセルの移動・範囲の矩形の上限)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSize {
    /// レコードの数(空の行を含まない)。`exact` でなければ、数え終えるまでの見込み
    pub records: usize,
    /// 列の数(1 以上)
    pub cols: usize,
    /// レコードの数が数え終えた正確な数か
    pub exact: bool,
}

impl TableSize {
    pub fn new(records: usize, cols: usize) -> Self {
        Self {
            records,
            cols: cols.clamp(1, TABLE_COLUMNS_MAX),
            exact: true,
        }
    }

    /// レコードの数が見込みの外形にする
    pub fn estimated(mut self) -> Self {
        self.exact = false;
        self
    }

    /// 行 `row` を下の端に収める。レコードの数が見込みのときは、見込みの数で止めてよいが、
    /// すでにある行 `keep`(今のセルの行など)より上へは縮めない(数え終えるまで、見込みが小さいことがあるため)
    pub fn cap_row(&self, row: usize, keep: usize) -> usize {
        if self.exact {
            row.min(self.last_row())
        } else {
            row.min(self.last_row().max(keep))
        }
    }

    /// 今のセルが行ける最後の行(空の行)
    pub fn last_row(&self) -> usize {
        self.records
    }

    /// 最後のレコード(レコードが無ければ空の行 = 0)
    pub fn last_record(&self) -> usize {
        self.records.saturating_sub(1)
    }

    pub fn last_col(&self) -> usize {
        self.cols - 1
    }
}

/// ペイン 1 つの表の状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableView {
    /// 今のセル
    pub cur: CellPos,
    /// 範囲の起点のセル
    pub anchor: CellPos,
    pub span: SelSpan,
    /// 縦にスクロールしたときの先頭のレコード(見出し行を固定しているときは、2 番目のレコード以降)
    pub top: usize,
    /// 横にスクロールしたときの左端の列
    pub left: usize,
    /// Tab で右へ進んでいるとき、Tab を始めた列(そのあとの Enter で、この列の次のレコードへ)
    pub tab_origin: Option<usize>,
}

impl TableView {
    /// 今のセルだけを選んだ状態にする(範囲と Tab の始まりを外す)
    pub fn select_only(&mut self, cell: CellPos) {
        self.cur = cell;
        self.anchor = cell;
        self.span = SelSpan::Cells;
        self.tab_origin = None;
    }

    /// 選んだ範囲の矩形(行と列の全体を選んでいるときは、表の外形まで広げる)
    pub fn range(&self, size: TableSize) -> CellRange {
        let (r0, r1) = ordered(self.anchor.row, self.cur.row);
        let (c0, c1) = ordered(self.anchor.col, self.cur.col);
        let (last_rec, last_col) = (size.last_record(), size.last_col());
        match self.span {
            SelSpan::Cells => CellRange {
                first: CellPos::new(r0, c0),
                last: CellPos::new(r1, c1),
            },
            SelSpan::Cols => CellRange {
                first: CellPos::new(0, c0),
                last: CellPos::new(last_rec, c1),
            },
            SelSpan::Rows => CellRange {
                first: CellPos::new(r0, 0),
                last: CellPos::new(r1, last_col),
            },
            SelSpan::All => CellRange {
                first: CellPos::new(0, 0),
                last: CellPos::new(last_rec, last_col),
            },
        }
    }
}

fn ordered(a: usize, b: usize) -> (usize, usize) {
    if a <= b { (a, b) } else { (b, a) }
}

/// 列の数: 見本から決めた幅の数と、これまでに描いたレコードのフィールドの数の大きいほう
pub fn columns_total(widths_len: usize, max_fields: usize) -> usize {
    widths_len.max(max_fields).clamp(1, TABLE_COLUMNS_MAX)
}

/// 数 `n` の十進の桁数
fn digits_of(n: usize) -> usize {
    n.max(1).ilog10() as usize + 1
}

/// 列の幅(桁)。見本に無い列は既定
pub fn width_of(widths: &[u32], col: usize) -> u32 {
    widths
        .get(col)
        .copied()
        .unwrap_or(TABLE_COLUMN_WIDTH_DEFAULT)
}

/// 見えている列 1 つ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSpot {
    pub col: usize,
    pub x: i32,
    pub w: i32,
}

/// 表の寸法(帯・見出し行・セルの領域)。大きさはすべて物理ピクセル
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableFrame {
    /// 表の領域(帯を含む。スクロールバーの内側)
    pub area: Rect,
    /// 行の高さ
    pub lh: i32,
    /// 半角 1 桁の幅
    pub cw: f32,
    /// 行番号の帯の幅
    pub band_w: i32,
    /// 見出し行を固定しているか
    pub frozen: bool,
    /// 表示スケール(枠の太さ・境をつかむ幅に掛ける)
    pub scale: f32,
}

impl TableFrame {
    /// `records` は行番号の帯の幅を決めるための、レコードの数(空の行の番号まで入る桁数にする)
    pub fn new(area: Rect, lh: i32, cw: f32, records: usize, frozen: bool, scale: f32) -> Self {
        let digits = digits_of(records + 1) + BAND_PAD_COLS;
        Self {
            area,
            lh: lh.max(1),
            cw,
            band_w: (digits as f32 * cw).round() as i32,
            frozen,
            scale,
        }
    }

    /// 桁数 `cols` の幅(ピクセル)
    pub fn col_px(&self, cols: u32) -> i32 {
        (cols as f32 * self.cw).round() as i32
    }

    /// セルの領域の左端
    pub fn cells_x(&self) -> i32 {
        self.area.x + self.band_w
    }

    /// 左上の隅
    pub fn corner(&self) -> Rect {
        Rect::new(
            self.area.x,
            self.area.y,
            self.band_w.min(self.area.w),
            self.lh,
        )
    }

    /// 列番号の帯(隅の右)
    pub fn col_band(&self) -> Rect {
        let x = self.cells_x();
        Rect::new(x, self.area.y, (self.area.right() - x).max(0), self.lh)
    }

    /// 固定した見出し行の上端(固定しないときは本文の最初の行の上端と同じ)
    pub fn header_y(&self) -> i32 {
        self.area.y + self.lh
    }

    /// スクロールする行の上端(固定した見出し行の下)
    pub fn body_y(&self) -> i32 {
        self.header_y() + if self.frozen { self.lh } else { 0 }
    }

    /// セルを描く領域(列番号の帯の下、行番号の帯の右。固定した見出し行を含む)
    pub fn cells(&self) -> Rect {
        let x = self.cells_x();
        let y = self.header_y();
        Rect::new(
            x,
            y,
            (self.area.right() - x).max(0),
            (self.area.bottom() - y).max(0),
        )
    }

    /// スクロールするセルの領域(固定した見出し行の下。ドラッグで外へ出たかの判定に使う)
    pub fn scroll_cells(&self) -> Rect {
        let x = self.cells_x();
        let y = self.body_y();
        Rect::new(
            x,
            y,
            (self.area.right() - x).max(0),
            (self.area.bottom() - y).max(0),
        )
    }

    /// 行番号の帯(隅の下)
    pub fn row_band(&self) -> Rect {
        let y = self.header_y();
        Rect::new(
            self.area.x,
            y,
            self.band_w.min(self.area.w),
            (self.area.bottom() - y).max(0),
        )
    }

    /// スクロールする行のうち、一部でも見える行の数
    pub fn visible_rows(&self) -> usize {
        let h = (self.area.bottom() - self.body_y()).max(0);
        ((h + self.lh - 1) / self.lh) as usize
    }

    /// スクロールする行のうち、完全に見える行の数(最低 1。ページ送りの単位)
    pub fn full_rows(&self) -> usize {
        let h = (self.area.bottom() - self.body_y()).max(0);
        ((h / self.lh) as usize).max(1)
    }

    /// スクロールできる先頭のレコードの最小(見出し行を固定していれば 2 番目)
    pub fn first_top(&self) -> usize {
        usize::from(self.frozen)
    }

    /// 先頭が `top` のとき、レコード `row` の行の上端。画面の上に出ている行は None
    pub fn row_y(&self, row: usize, top: usize) -> Option<i32> {
        if self.frozen && row == 0 {
            return Some(self.header_y());
        }
        let top = top.max(self.first_top());
        (row >= top).then(|| {
            let rows = i32::try_from(row - top).unwrap_or(i32::MAX);
            self.body_y() + rows.saturating_mul(self.lh)
        })
    }

    /// 縦の位置 `y` にある行(見出し行を固定していれば先頭の行も)。行の領域の外は None
    pub fn row_at_y(&self, top: usize, y: i32) -> Option<usize> {
        if y < self.header_y() {
            return None;
        }
        if self.frozen && y < self.body_y() {
            return Some(0);
        }
        let top = top.max(self.first_top());
        let k = (y - self.body_y()) / self.lh;
        Some(top + usize::try_from(k).unwrap_or(0))
    }

    /// 列 `s` の絞り込みボタン配置(列番号帯の列右端。幅・高さとも行の高さ)。列幅がボタン幅の 2 倍未満なら None
    pub fn filter_button(&self, s: &ColumnSpot) -> Option<Rect> {
        (s.w >= 2 * self.lh).then(|| Rect::new(s.x + s.w - self.lh, self.area.y, self.lh, self.lh))
    }

    /// 今のセルの枠の太さ
    pub fn cursor_thickness(&self) -> i32 {
        (CURSOR_THICKNESS * self.scale).round().max(1.0) as i32
    }

    /// 列の境をつかめる幅(境の左右それぞれ)
    pub fn border_grab(&self) -> i32 {
        (BORDER_GRAB * self.scale).round().max(1.0) as i32
    }

    /// 左端が `left` のときの、見えている列(領域の右端にかかる列まで)
    pub fn columns(&self, widths: &[u32], left: usize, cols: usize) -> Vec<ColumnSpot> {
        let mut out = Vec::new();
        let mut x = self.cells_x();
        let mut col = left;
        while col < cols && x < self.area.right() {
            let w = self.col_px(width_of(widths, col)).max(1);
            out.push(ColumnSpot { col, x, w });
            x += w;
            col += 1;
        }
        out
    }

    /// 横の位置 `x` にある列。列の領域の外は None
    pub fn col_at_x(&self, widths: &[u32], left: usize, cols: usize, x: i32) -> Option<usize> {
        if x < self.cells_x() {
            return None;
        }
        self.columns(widths, left, cols)
            .into_iter()
            .find(|s| x >= s.x && x < s.x + s.w)
            .map(|s| s.col)
    }

    /// 左端が `left` のとき、完全に見える列の数(最低 1。Alt+PageUp/PageDown の単位)
    pub fn full_cols(&self, widths: &[u32], left: usize, cols: usize) -> usize {
        self.columns(widths, left, cols)
            .iter()
            .filter(|s| s.x + s.w <= self.area.right())
            .count()
            .max(1)
    }
}

/// セルの入力欄の置き場所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellFieldRect {
    /// 枠(セルの上に重ねる)
    pub boxr: Rect,
    /// 文字を置く範囲(セルの文字と同じ左端・高さ)
    pub inner: Rect,
}

impl TableFrame {
    /// セル `cell` の入力欄配置。左端・高さはセルと同じ。値が長い場合はセル領域の右端まで右へ拡張する
    /// (`text_cols` は入力欄の文字桁数)。セルが画面外なら None
    pub fn cell_field(
        &self,
        widths: &[u32],
        view: &TableView,
        cols: usize,
        cell: CellPos,
        text_cols: u32,
    ) -> Option<CellFieldRect> {
        let y = self.row_y(cell.row, view.top)?;
        if y >= self.area.bottom() {
            return None;
        }
        let spot = self
            .columns(widths, view.left, cols)
            .into_iter()
            .find(|s| s.col == cell.col)?;
        let pad = self.col_px(1);
        // 左の空き 1 桁 + 文字 + 右の空き 1 桁
        let want = self.col_px(text_cols) + 2 * pad;
        let w = want.max(spot.w).min((self.area.right() - spot.x).max(1));
        let boxr = Rect::new(spot.x, y, w, self.lh);
        let line = self.cursor_thickness();
        let inner = Rect::new(spot.x + pad, y, (w - pad - line).max(1), self.lh);
        Some(CellFieldRect { boxr, inner })
    }
}

/// マウスの位置が当たった所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableHit {
    /// 左上の隅
    Corner,
    /// 列番号の帯
    ColBand(usize),
    /// 行番号の帯
    RowBand(usize),
    /// 列番号の帯の中の、列 `n` の右の境
    Border(usize),
    /// 列番号の帯の中の、列 `n` の絞り込みのボタン
    FilterButton(usize),
    /// セル(空の行を含む)
    Cell(CellPos),
}

/// 表の当たり判定の材料
#[derive(Clone, Copy)]
pub struct HitParams<'a> {
    pub frame: &'a TableFrame,
    pub widths: &'a [u32],
    pub view: &'a TableView,
    pub size: TableSize,
    /// 絞り込みのボタンを出しているか
    pub filter: bool,
}

impl HitParams<'_> {
    /// 点 (x, y) が当たった所。表の領域の外と、空の行より下・最後の列より右は None
    pub fn hit(&self, x: i32, y: i32) -> Option<TableHit> {
        let f = self.frame;
        if !f.area.contains_point(x, y) {
            return None;
        }
        let cols = self.size.cols;
        if y < f.header_y() {
            if x < f.cells_x() {
                return Some(TableHit::Corner);
            }
            let spots = f.columns(self.widths, self.view.left, cols);
            let grab = f.border_grab();
            // 境は、隣の列の中より優先する
            if let Some(s) = spots
                .iter()
                .find(|s| (x - (s.x + s.w)).abs() <= grab && s.x + s.w > f.cells_x())
            {
                return Some(TableHit::Border(s.col));
            }
            let spot = spots.iter().find(|s| x >= s.x && x < s.x + s.w)?;
            if self.filter
                && let Some(b) = f.filter_button(spot)
                && b.contains_point(x, y)
            {
                return Some(TableHit::FilterButton(spot.col));
            }
            return Some(TableHit::ColBand(spot.col));
        }
        let row = f.row_at_y(self.view.top, y)?;
        if row > self.size.last_row() {
            return None;
        }
        if x < f.cells_x() {
            return Some(TableHit::RowBand(row));
        }
        let col = f.col_at_x(self.widths, self.view.left, cols, x)?;
        Some(TableHit::Cell(CellPos::new(row, col)))
    }

    /// 点 (x, y) にいちばん近いセル(ドラッグで範囲の外へ出たときも、端のセルにする)
    pub fn nearest_cell(&self, x: i32, y: i32) -> CellPos {
        let f = self.frame;
        let cols = self.size.cols;
        let row = if y < f.body_y() && !(f.frozen && y >= f.header_y()) {
            self.view.top.max(f.first_top())
        } else {
            f.row_at_y(self.view.top, y)
                .unwrap_or(self.view.top)
                .min(self.size.last_row())
        };
        let spots = f.columns(self.widths, self.view.left, cols);
        let col = if x < f.cells_x() {
            self.view.left
        } else {
            f.col_at_x(self.widths, self.view.left, cols, x)
                .or_else(|| spots.last().map(|s| s.col))
                .unwrap_or(self.view.left)
        };
        CellPos::new(row, col.min(self.size.last_col()))
    }
}

/// 縦スクロールバーの状態(先頭のレコードがつまみの位置)
pub fn vertical_scroll(frame: &TableFrame, records: usize, top: usize) -> Scroll {
    let first = frame.first_top();
    let page = frame.full_rows();
    // 動かせる行は、見出し行(固定)を除いたレコードと空の行
    let total = records + 1 - first.min(records + 1);
    Scroll {
        pos: top.max(first) - first,
        max: total.saturating_sub(page),
        page,
    }
}

/// つまみの位置から先頭のレコードにする
pub fn top_from_scroll(frame: &TableFrame, pos: usize) -> usize {
    pos + frame.first_top()
}

/// 横スクロールバーの状態(左端の列がつまみの位置)
pub fn horizontal_scroll(frame: &TableFrame, widths: &[u32], left: usize, cols: usize) -> Scroll {
    let page = frame.full_cols(widths, left, cols);
    Scroll {
        pos: left,
        max: cols.saturating_sub(1),
        page,
    }
}

/// 先頭のレコードを範囲に収める
pub fn clamp_top(frame: &TableFrame, records: usize, top: usize) -> usize {
    let first = frame.first_top();
    let page = frame.full_rows();
    // 空の行がいちばん下に来る所まで
    let max = (records + 1).saturating_sub(page).max(first);
    top.clamp(first, max)
}

/// 左端の列を範囲に収める
pub fn clamp_left(left: usize, cols: usize) -> usize {
    left.min(cols.saturating_sub(1))
}

/// 今のセルが見えるように、先頭のレコードと左端の列を動かす(動かす量は最小)
pub fn reveal(frame: &TableFrame, widths: &[u32], view: &mut TableView, size: TableSize) {
    let first = frame.first_top();
    let page = frame.full_rows();
    let row = view.cur.row;
    if !(frame.frozen && row == 0) {
        if row < view.top {
            view.top = row.max(first);
        } else if row >= view.top + page {
            view.top = row + 1 - page;
        }
    }
    // 見込みの数より先に今のセルがあるときは、範囲に収めない(今のセルを見える位置に置くことを優先する)
    if row <= size.last_row() {
        view.top = clamp_top(frame, size.records, view.top);
    }
    let col = view.cur.col;
    if col < view.left {
        view.left = col;
    } else {
        // 今の列の右端が領域に入るまで、左端を右へ送る(今の列より右へは送らない)
        while view.left < col {
            let fits = frame
                .columns(widths, view.left, size.cols)
                .iter()
                .any(|s| s.col == col && s.x + s.w <= frame.area.right());
            if fits {
                break;
            }
            view.left += 1;
        }
    }
    view.left = clamp_left(view.left, size.cols);
}

#[cfg(test)]
#[path = "../../../test/view/unit/table/tests.rs"]
mod tests;
