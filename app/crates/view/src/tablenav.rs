//! 表形式表示におけるキー操作でのカレントセル・選択範囲の移動。キー名に依存しない(app がキー入力を操作に変換する)。
//!
//! 挙動は Excel に準拠するが、Ctrl+矢印は値のある端ではなく表の端まで移動する。
//! 右は列数まで、下は空行まで。Tab で右移動後の Enter は、Tab を開始した列の次レコードへ移動する。

use crate::table::{CellPos, SelSpan, TableSize, TableView};

/// 今のセルの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// 矢印: 1 つ動かす(`dx`・`dy` は -1・0・1)
    Step { dx: i32, dy: i32 },
    /// Ctrl+矢印: その向きの表の端まで
    Edge { dx: i32, dy: i32 },
    /// Home: 同じレコードの 1 列目
    LineHome,
    /// Ctrl+Home: 最初のレコードの 1 列目
    DocHome,
    /// Ctrl+End: 最後のレコードの最後のフィールド
    DocEnd,
    /// PageUp / PageDown: ペインの行の数だけ(`forward` が下)
    PageRows { forward: bool },
    /// Alt+PageUp / Alt+PageDown: ペインに見えている列の数だけ(`forward` が右)
    PageCols { forward: bool },
    /// Enter / Shift+Enter: 下 / 上へ
    Enter { back: bool },
    /// Tab / Shift+Tab: 右 / 左へ
    Tab { back: bool },
}

/// 範囲を選ぶ動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// Ctrl+Space: 今のセルの列の全体
    Column,
    /// Shift+Space: 今のセルの行の全体
    Row,
    /// Ctrl+A: 表の全体
    All,
    /// Esc: 範囲を外す(今のセルだけにする)
    Clear,
}

/// ページ送りの単位(ペインサイズで決まる)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    pub rows: usize,
    pub cols: usize,
    /// 最後のレコードのフィールドの数(Ctrl+End の行き先の列)
    pub last_record_fields: usize,
}

fn step(v: usize, d: i32, max: usize) -> usize {
    if d < 0 {
        v.saturating_sub(d.unsigned_abs() as usize)
    } else {
        (v + d as usize).min(max)
    }
}

/// カレントセルを移動する。`extend` が true なら選択範囲を拡張する(アンカーは固定)。Tab の開始列は Tab 以外の移動で解除する
pub fn apply_move(view: &mut TableView, mv: Move, extend: bool, size: TableSize, pages: Pages) {
    // 行は、動かしたあとにまとめて下の端に収める(レコードの数が見込みのときは、今の行より上へ縮めない)
    let (rows_max, cols_max) = (usize::MAX, size.last_col());
    let cur = view.cur;
    let origin = view.tab_origin;
    let mut next = cur;
    let mut keep_origin = None;
    match mv {
        Move::Step { dx, dy } => {
            next = CellPos::new(step(cur.row, dy, rows_max), step(cur.col, dx, cols_max));
        }
        Move::Edge { dx, dy } => {
            if dx < 0 {
                next.col = 0;
            } else if dx > 0 {
                next.col = cols_max;
            }
            if dy < 0 {
                next.row = 0;
            } else if dy > 0 {
                next.row = size.last_record();
                // 見込みの間は、今の行がそれより下にあれば動かさない
                if !size.exact {
                    next.row = next.row.max(cur.row);
                }
            }
        }
        Move::LineHome => next.col = 0,
        Move::DocHome => next = CellPos::new(0, 0),
        Move::DocEnd => {
            next = CellPos::new(
                size.last_record(),
                pages.last_record_fields.max(1).min(size.cols) - 1,
            );
        }
        Move::PageRows { forward } => {
            let d = i32::try_from(pages.rows.max(1)).unwrap_or(i32::MAX);
            next.row = step(cur.row, if forward { d } else { -d }, rows_max);
        }
        Move::PageCols { forward } => {
            let d = i32::try_from(pages.cols.max(1)).unwrap_or(i32::MAX);
            next.col = step(cur.col, if forward { d } else { -d }, cols_max);
        }
        Move::Enter { back } => {
            next.row = step(cur.row, if back { -1 } else { 1 }, rows_max);
            // Tab で右へ進んできたなら、Tab を始めた列へ戻る
            if let Some(col) = origin.filter(|_| !back) {
                next.col = col.min(cols_max);
            }
        }
        Move::Tab { back } => {
            next.col = step(cur.col, if back { -1 } else { 1 }, cols_max);
            keep_origin = Some(origin.unwrap_or(cur.col));
        }
    }
    next.row = size.cap_row(next.row, cur.row);
    view.cur = next;
    if !extend {
        view.anchor = next;
    }
    // 範囲の全体の指定は、広げる動きでは矩形に戻す
    view.span = SelSpan::Cells;
    view.tab_origin = keep_origin;
}

/// 範囲を選ぶ(Ctrl+Space・Shift+Space・Ctrl+A・Esc)。今のセルは動かさない
pub fn apply_select(view: &mut TableView, sel: Select) {
    view.tab_origin = None;
    match sel {
        Select::Column => {
            view.anchor.col = view.cur.col;
            view.span = SelSpan::Cols;
        }
        Select::Row => {
            view.anchor.row = view.cur.row;
            view.span = SelSpan::Rows;
        }
        Select::All => view.span = SelSpan::All,
        Select::Clear => {
            view.anchor = view.cur;
            view.span = SelSpan::Cells;
        }
    }
}

/// 列番号の帯のクリック・ドラッグ: 起点の列から `col` までの列の全体を選ぶ(Shift で広げるときは起点を動かさない)
pub fn select_columns(view: &mut TableView, from: usize, col: usize) {
    view.anchor.col = from;
    view.cur.col = col;
    view.span = SelSpan::Cols;
    view.tab_origin = None;
}

/// 行番号の帯のクリック・ドラッグ: 起点の行から `row` までの行の全体を選ぶ
pub fn select_rows(view: &mut TableView, from: usize, row: usize) {
    view.anchor.row = from;
    view.cur.row = row;
    view.span = SelSpan::Rows;
    view.tab_origin = None;
}

/// 左上の隅のクリック: 表の全体を選ぶ(今のセルは動かさない)
pub fn select_all(view: &mut TableView) {
    view.span = SelSpan::All;
    view.tab_origin = None;
}

/// セルのクリック・ドラッグ: 今のセルを `cell` にする。`extend` なら範囲を広げ、そうでなければ 1 つだけ選ぶ
pub fn click_cell(view: &mut TableView, cell: CellPos, extend: bool) {
    view.cur = cell;
    if !extend {
        view.anchor = cell;
    }
    view.span = SelSpan::Cells;
    view.tab_origin = None;
}

#[cfg(test)]
#[path = "../../../test/view/unit/tablenav/tests.rs"]
mod tests;
