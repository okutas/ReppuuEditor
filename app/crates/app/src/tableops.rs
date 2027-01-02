//! 表のペインの操作: 行・列の挿入と削除、値を消す、コピー・切り取り・貼り付け、列幅の自動調整、並べ替え。
//!
//! 範囲(`TableView::range`)から書き換えの指定(`TableEdit`)を作り、`tablejob.rs` に渡して当てる。
//! 書き換え列を生成する部分は `csv`、適用する部分(UI スレッドかバックグラウンドか、確認、1 回の元に戻す操作)は `tablejob.rs`。

use std::ops::Range;

use reppuu_config::Id;
use reppuu_csv::{
    EditCtx, TABLE_COLUMNS_MAX, Visibility, parse_tab_text, range_tab_text, record_field_count,
};
use reppuu_view::{CellPos, CellRange, SelSpan, TableSize, TableView, strings};

use crate::app::Win;
use crate::edit::Notice;
use crate::keymap::TableOp;
use crate::tableedit::{CommitBlock, record_pos};
use crate::tablejob::{
    PasteBody, Reselect, Run, Runs, TABLE_UI_CELLS_MAX, TableAfter, TableEdit, run_starts,
};
use crate::tablemarks::{MarksPatch, PatchRange};
use crate::tablestate::WidthShift;

/// 非表示レコードを挟む複数区間を UI スレッドで処理してよい、先頭区間の開始から末尾区間の終了までの本文サイズ上限(バイト)
const RUNS_SPAN_MAX: usize = 64 * 1024;
/// 1 回の行挿入で追加できる行数の上限(Excel の行数)
const INSERT_ROWS_MAX: usize = 1_048_576;
/// 1 回にコピーできるセルの数の上限(文字列が大きくなりすぎないように)
const COPY_CELLS_MAX: usize = 50_000_000;

/// 操作の対象(今のペインの表と、選んでいる範囲)
struct Target {
    view: TableView,
    size: TableSize,
    range: CellRange,
}

impl Target {
    /// 範囲が列や表の全体に及ぶ(レコードの数が見込みの間は、全体がどこまでか決まらない)
    fn whole(&self) -> bool {
        matches!(self.view.span, SelSpan::Cols | SelSpan::All)
    }
}

/// キーの挿入・削除が列に効く選び方か: 列番号の帯・Ctrl+Space で列を選んでいるときだけ。
/// 表の全体と、たまたま全レコードに及ぶセルの範囲(レコードが 1 つの表など)は行
fn selects_cols(view: &TableView) -> bool {
    view.span == SelSpan::Cols
}

/// 絞り込み中の、表の行 `first_row` から `n` 行(見えるレコードの行だけ)のレコードを、続いたレコードの
/// まとまりに分ける(隠れたレコードがはさまるところで分かれる)
fn visible_runs(marks: &Visibility, first_row: usize, n: usize) -> Vec<Run> {
    let end = (first_row + n).min(marks.visible_count());
    let mut runs: Vec<Run> = Vec::new();
    let Some(mut record) = marks.record_of_row(first_row).filter(|_| first_row < end) else {
        return runs;
    };
    for _ in first_row..end {
        match runs.last_mut() {
            Some(r) if r.first + r.count == record => r.count += 1,
            _ => runs.push(Run {
                first: record,
                count: 1,
            }),
        }
        match marks.first_visible_from(record + 1) {
            Some(next) => record = next,
            None => break,
        }
    }
    runs
}

/// 書き換え後に範囲も現在セルも再選択しないときの指定
fn keep(widths: WidthShift) -> TableAfter {
    TableAfter {
        select: Reselect::Keep,
        widths,
        marks: MarksPatch::default(),
    }
}

impl CommitBlock {
    /// 操作(コピー・貼り付け・行と列など)が中断されたときの通知メッセージ ID
    fn op_message(self) -> Id {
        match self {
            CommitBlock::Uncounted => Id::TableUncountedOp,
            other => other.message(),
        }
    }
}

impl Win {
    /// 今のペインの表と範囲(今のペインが表でなければ None)
    fn table_target(&self) -> Option<Target> {
        let view = self.pane_table(self.focus_pane())?;
        let size = self.table_size();
        Some(Target {
            view,
            size,
            range: view.range(size),
        })
    }

    /// 表のペインの行・列の操作を行う
    pub(crate) fn table_op(&mut self, op: TableOp) {
        if !self.table_active() {
            return;
        }
        match op {
            TableOp::Insert if self.table_selects_cols() => self.table_insert_cols(),
            TableOp::Insert | TableOp::InsertRows => self.table_insert_rows(),
            TableOp::Delete if self.table_selects_cols() => self.table_delete_cols(),
            TableOp::Delete | TableOp::DeleteRows => self.table_delete_rows(),
            TableOp::InsertCols => self.table_insert_cols(),
            TableOp::DeleteCols => self.table_delete_cols(),
            TableOp::FitColumns => self.table_fit_selected(),
            TableOp::SortAscending => self.table_sort(false),
            TableOp::SortDescending => self.table_sort(true),
            TableOp::Filter => self.table_filter_toggle(),
            TableOp::FilterColumn => self.table_filter_column(None, false),
            TableOp::FilterByValue => self.table_filter_by_value(),
            TableOp::RemoveFilter => self.table_filter_remove(),
            TableOp::ReapplyFilter => self.table_filter_reapply(),
        }
    }

    // ---- 並べ替え ----

    /// 今のセルの列の値の順に、レコードを並べ替える。並べるのは、範囲が 2 行以上にかかるとき(列・表の全体を除く)は
    /// 範囲の行のレコード、それ以外はすべてのレコード。見出し行を固定しているときは、先頭のレコードを並べない。
    /// 空の行は含まない。並べるレコードが 2 つより少ないときは何もしない
    fn table_sort(&mut self, descending: bool) {
        let Some(col) = self.pane_table(self.focus_pane()).map(|v| v.cur.col) else {
            return;
        };
        self.table_sort_in(col, descending, false);
    }

    /// 列 `column` の値の順に並べ替える。`whole` のとき(絞り込みのダイアログのボタンから)は、範囲に関わらず
    /// すべてのレコードを並べる
    pub(crate) fn table_sort_in(&mut self, column: usize, descending: bool, whole: bool) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        let by_range = !whole && t.range.rows() >= 2 && !t.whole();
        let header = self.table.header;
        let range = t.range;
        // (最初のレコードの始まり, 最初のレコードの番号, 読むレコードの数)。範囲・表の全体は表の行で決め、
        // レコードに直す(絞り込み中は、間の隠れたレコードも読む数に入り、並べる対象からは印で外す)
        let planned: Result<Option<(usize, usize, usize)>, CommitBlock> =
            self.with_record_index(|i, _| {
                let count = i.count();
                let rows = count.value as usize;
                let (mut first, end) = if by_range {
                    if !count.exact && range.last.row >= rows {
                        return Err(CommitBlock::Uncounted);
                    }
                    (range.first.row, (range.last.row + 1).min(rows))
                } else {
                    if !count.exact {
                        return Err(CommitBlock::Uncounted);
                    }
                    (0, rows)
                };
                if header && first == 0 {
                    first = 1;
                }
                if end < first + 2 {
                    return Ok(None);
                }
                let first_record = i.record_of_row(first);
                let last_record = i.record_of_row(end - 1);
                let start = i.start(first as u64).ok_or(CommitBlock::Uncounted)?;
                Ok(Some((start, first_record, last_record - first_record + 1)))
            });
        match planned {
            Ok(Some((start, first, rows))) => {
                let edit = TableEdit::Sort {
                    start,
                    first,
                    rows,
                    column,
                    descending,
                    hidden: self.table.filter.marks.clone(),
                };
                let after = TableAfter {
                    select: Reselect::KeepAll,
                    widths: WidthShift::None,
                    marks: MarksPatch::default(),
                };
                self.table_run_edit(edit, rows, after);
            }
            Ok(None) => {}
            Err(block) => self.table_status(block.op_message()),
        }
    }

    /// キーの挿入・削除が列に効くか(列番号の帯・Ctrl+Space で列を選んでいるときだけ。
    /// 表の全体を選んだときや、たまたま全レコードに及ぶセルの範囲は行)
    fn table_selects_cols(&self) -> bool {
        self.table_target().is_some_and(|t| selects_cols(&t.view))
    }

    // ---- 行 ----

    /// 範囲の行数分だけ、範囲先頭行の前に空レコードを追加する
    fn table_insert_rows(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        let count = t.range.rows().min(INSERT_ROWS_MAX);
        let planned: Result<(usize, usize, usize), CommitBlock> = {
            let buf = &self.editor.doc.buffer;
            let eol = self.editor.doc.input_eol;
            self.with_record_index(|i, format| {
                let at = record_pos(i, buf, t.range.first.row)?;
                // 空のレコードのフィールド数は、今のセルが属するレコード(空の行のときは最後のレコード)と同じ
                let fields = if t.size.records == 0 {
                    1
                } else {
                    let row = if t.size.exact {
                        t.view.cur.row.min(t.size.last_record())
                    } else {
                        t.view.cur.row
                    };
                    let start = record_pos(i, buf, row)?;
                    record_field_count(&EditCtx { buf, format, eol }, start).max(1)
                };
                Ok((at, fields, i.record_of_row(t.range.first.row)))
            })
        };
        match planned {
            Ok((at, fields, record)) => {
                let edit = TableEdit::InsertRows { at, fields, count };
                // 追加したレコードは、条件に合わなくても表示される
                let after = TableAfter {
                    marks: MarksPatch::insert(record, count),
                    ..keep(WidthShift::None)
                };
                self.table_run_edit(edit, count, after);
            }
            Err(block) => self.table_status(block.op_message()),
        }
    }

    /// 範囲の行のレコードを、終わりの改行ごと消す
    fn table_delete_rows(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        match self.edit_runs(&t) {
            Ok(Some(runs)) => {
                let rows = runs.total();
                // 消したレコードの印は除く(まとまりごと)
                let after = TableAfter {
                    marks: MarksPatch::from_ranges(
                        runs.runs
                            .iter()
                            .map(|r| PatchRange {
                                at: r.first,
                                remove: r.count,
                                add: 0,
                            })
                            .collect(),
                    ),
                    ..keep(WidthShift::None)
                };
                let rows = self.cells_for_runs(&runs, rows);
                self.table_run_edit(TableEdit::DeleteRows { runs }, rows, after);
            }
            Ok(None) => {}
            Err(block) => self.table_status(block.op_message()),
        }
    }

    /// 書き換えを UI スレッドとバックグラウンドのどちらで処理するか決める数(`table_run_edit` の `cells`)。
    /// 区間が 2 つ以上で、先頭区間の開始から末尾区間の終了までの本文が 64KB を超えるときは、
    /// 間の非表示レコードを読むためセル数によらずバックグラウンドで実行する(上限を超える値にする)
    fn cells_for_runs(&self, runs: &Runs, cells: usize) -> usize {
        let Some(last) = runs.runs.last().filter(|_| runs.runs.len() >= 2) else {
            return cells;
        };
        let len = self.editor.doc.buffer.len_bytes();
        let end = self
            .with_record_index(|i, _| i.raw().start((last.first + last.count) as u64))
            .unwrap_or(len);
        if end.saturating_sub(runs.start) > RUNS_SPAN_MAX {
            cells.max(TABLE_UI_CELLS_MAX + 1)
        } else {
            cells
        }
    }

    /// 範囲の行のうち、レコードがある行のレコードを、続いたまとまりに分けたもの。レコードが無ければ None。
    /// 絞り込み中は、見えるレコードだけを数える(隠れたレコードがはさまるところで、まとまりが分かれる)。
    /// 数え終えていない所にかかる範囲は、決められないので止める
    fn edit_runs(&self, t: &Target) -> Result<Option<Runs>, CommitBlock> {
        let Some(marks) = self.table.filter.marks.clone() else {
            return Ok(self.existing_rows(t)?.map(|(start, rows)| Runs {
                start,
                runs: vec![Run {
                    first: t.range.first.row,
                    count: rows,
                }],
            }));
        };
        let range = t.range;
        self.with_record_index(|i, _| {
            let count = i.count();
            let rows = count.value as usize;
            if !count.exact && (t.whole() || range.last.row >= rows) {
                return Err(CommitBlock::Uncounted);
            }
            if range.first.row >= rows {
                return Ok(None);
            }
            let last = range.last.row.min(rows - 1);
            let runs = visible_runs(&marks, range.first.row, last - range.first.row + 1);
            let Some(first) = runs.first() else {
                return Ok(None);
            };
            let start = i
                .raw()
                .start(first.first as u64)
                .ok_or(CommitBlock::Uncounted)?;
            Ok(Some(Runs { start, runs }))
        })
    }

    /// 範囲の行のうち、レコードがある行の始まりと数。レコードが無ければ None。
    /// 数え終えていない所にかかる範囲は、決められないので止める
    fn existing_rows(&self, t: &Target) -> Result<Option<(usize, usize)>, CommitBlock> {
        let range = t.range;
        self.with_record_index(|i, _| {
            let count = i.count();
            let records = count.value as usize;
            if !count.exact && (t.whole() || range.last.row >= records) {
                return Err(CommitBlock::Uncounted);
            }
            if range.first.row >= records {
                return Ok(None);
            }
            let start = i
                .start(range.first.row as u64)
                .ok_or(CommitBlock::Uncounted)?;
            Ok(Some((
                start,
                range.last.row.min(records - 1) - range.first.row + 1,
            )))
        })
    }

    // ---- 列 ----

    /// 範囲の列数分だけ、範囲先頭列の前に空列を追加する(列幅も一緒にずらす)
    fn table_insert_cols(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        let (at, count) = (t.range.first.col, t.range.cols());
        if at + count > TABLE_COLUMNS_MAX {
            self.table_status(Id::TableTooManyColumns);
            return;
        }
        let edit = TableEdit::InsertCols { at, count };
        self.table_run_edit(edit, 0, keep(WidthShift::Insert { at, count }));
    }

    /// 範囲の列のフィールドを、各レコードから消す(列幅も一緒にずらす)
    fn table_delete_cols(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        let (first, count) = (t.range.first.col, t.range.cols());
        let edit = TableEdit::DeleteCols { first, count };
        self.table_run_edit(edit, 0, keep(WidthShift::Delete { first, count }));
    }

    /// 選択列(列未選択なら現在セルの列)の幅を再調整する
    fn table_fit_selected(&mut self) {
        let Some(t) = self.table_target() else { return };
        self.table_fit_columns(t.range.first.col..t.range.last.col + 1);
    }

    // ---- 値を消す ----

    /// 範囲のセル値を空にする。全体を 1 回の元に戻す操作にまとめる。
    /// 置換セル数が多いときはバックグラウンドで実行する
    pub(crate) fn table_clear_range(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        match self.edit_runs(&t) {
            Ok(Some(runs)) => {
                let cols = t.range.first.col..t.range.last.col + 1;
                let cells = runs.total().saturating_mul(t.range.cols());
                let cells = self.cells_for_runs(&runs, cells);
                let edit = TableEdit::Clear { runs, cols };
                self.table_run_edit(edit, cells, keep(WidthShift::None));
            }
            Ok(None) => {}
            Err(block) => self.table_status(block.op_message()),
        }
    }

    // ---- コピー・切り取り・貼り付け ----

    /// 範囲のセル値をタブ区切り文字列(Excel 互換形式)にする。大きすぎる・未計測範囲にかかるときは
    /// ステータスバーに通知して None
    pub(crate) fn table_copy_text(&mut self) -> Option<String> {
        let t = self.table_target()?;
        let r = t.range;
        if r.rows().saturating_mul(r.cols()) > COPY_CELLS_MAX {
            self.table_status(Id::TableCopyTooBig);
            return None;
        }
        if !t.size.exact && t.whole() {
            self.table_status(Id::TableUncountedOp);
            return None;
        }
        let buf = &self.editor.doc.buffer;
        // 数え終えていない間は、次の行の始まりが引けること(最後の行のレコードが終わりまで数えてある)を確かめる
        if !t.size.exact
            && let Err(block) = self.with_record_index(|i, _| record_pos(i, buf, r.last.row + 1))
        {
            self.table_status(block.op_message());
            return None;
        }
        let cols = r.first.col..r.last.col + 1;
        // 絞り込み中は、範囲の行のうち見えるレコードだけを、続いた行としてコピーする
        if let Some(marks) = self.table.filter.marks.clone() {
            let format = self.csv_format();
            let planned = self.with_record_index(|i, _| {
                let runs = visible_runs(&marks, r.first.row, r.rows());
                match runs.first() {
                    None => Ok(Runs { start: 0, runs }),
                    Some(first) => i
                        .raw()
                        .start(first.first as u64)
                        .map(|start| Runs { start, runs })
                        .ok_or(CommitBlock::Uncounted),
                }
            });
            let runs = match planned {
                Ok(p) => p,
                Err(block) => {
                    self.table_status(block.op_message());
                    return None;
                }
            };
            let mut text = String::new();
            for (run, start) in runs.runs.iter().zip(run_starts(buf, format, &runs)) {
                text.push_str(&range_tab_text(
                    buf,
                    format,
                    Some(start),
                    run.count,
                    cols.clone(),
                ));
            }
            // 範囲にかかる空の行(レコードの無い行)は、空の行としてコピーする
            let empty_rows =
                (r.last.row + 1).saturating_sub(r.first.row.max(marks.visible_count()));
            if empty_rows > 0 {
                text.push_str(&range_tab_text(buf, format, None, empty_rows, cols));
            }
            return Some(text);
        }
        let start = self.with_record_index(|i, _| record_pos(i, buf, r.first.row));
        let start = match start {
            Ok(s) => s,
            Err(block) => {
                self.table_status(block.op_message());
                return None;
            }
        };
        Some(range_tab_text(
            buf,
            self.csv_format(),
            Some(start),
            r.rows(),
            cols,
        ))
    }

    /// 範囲のセルの値を、タブ区切りの文字列にしてクリップボードへ入れる。入れたら true
    fn table_copy_range(&mut self) -> bool {
        let Some(text) = self.table_copy_text() else {
            return false;
        };
        match self.clipboard.set_text(self.owner(), &text) {
            Ok(()) => true,
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::copy_failed(&e.to_string())));
                false
            }
        }
    }

    /// コピー
    pub(crate) fn table_copy(&mut self) {
        self.table_copy_range();
    }

    /// 切り取り: コピーして、すぐ値を消す(コピーできなければ消さない)
    pub(crate) fn table_cut(&mut self) {
        if self.editor.editable() && self.table_copy_range() {
            self.table_clear_range();
        }
    }

    /// 貼り付け: クリップボード文字列をタブ区切り・`"` 囲みとして読み、現在セル(範囲があれば左上)から右下へ入れる。
    /// 単一値で範囲選択しているときは範囲の全セルに入れる。足りないフィールド・レコードは追加する
    pub(crate) fn table_paste(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some(t) = self.table_target() else { return };
        let text = match self.clipboard.get_text(self.owner()) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::paste_failed(&e.to_string())));
                return;
            }
        };
        let mut rows = parse_tab_text(&text);
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        let r = t.range;
        let first = r.first;
        let (body, cells, select) = if rows.len() == 1 && width == 1 && r.rows() * r.cols() > 1 {
            // 範囲のすべてのセルに同じ値を入れる(範囲はそのまま)
            if !t.size.exact && t.whole() {
                self.table_status(Id::TableUncountedOp);
                return;
            }
            let value = rows.pop().and_then(|mut v| v.pop()).unwrap_or_default();
            let body = PasteBody::Fill {
                value,
                rows: r.rows(),
                cols: r.cols(),
            };
            (body, r.rows() * r.cols(), Reselect::Keep)
        } else {
            // 貼った範囲を選び、左上を今のセルにする
            let cells = rows.len() * width;
            let last = CellPos::new(
                first.row + rows.len() - 1,
                (first.col + width - 1).min(TABLE_COLUMNS_MAX - 1),
            );
            let select = Reselect::Range {
                anchor: last,
                cur: first,
            };
            (PasteBody::Table(rows), cells, select)
        };
        let paste_rows = match &body {
            PasteBody::Table(rows) => rows.len(),
            PasteBody::Fill { rows, .. } => *rows,
        };
        // 今のセル(範囲があれば左上)の行から下の、見えるレコードのまとまりと、見えるレコードが足りなくて
        // 本文の終わりに足すレコードの数、レコードの数
        let marks = self.table.filter.marks.clone();
        let planned: Result<(Runs, usize, usize), CommitBlock> = {
            let buf = &self.editor.doc.buffer;
            self.with_record_index(|i, _| {
                let total = i.records().value as usize;
                match &marks {
                    None => {
                        let start = record_pos(i, buf, first.row)?;
                        let record = first.row;
                        let runs = vec![Run {
                            first: record,
                            count: paste_rows,
                        }];
                        let appended = (record + paste_rows).saturating_sub(total);
                        Ok((Runs { start, runs }, appended, total))
                    }
                    Some(m) => {
                        let runs = visible_runs(m, first.row, paste_rows);
                        let covered: usize = runs.iter().map(|r| r.count).sum();
                        let start = match runs.first() {
                            Some(r) => i
                                .raw()
                                .start(r.first as u64)
                                .ok_or(CommitBlock::Uncounted)?,
                            None => buf.len_bytes(),
                        };
                        Ok((Runs { start, runs }, paste_rows - covered, total))
                    }
                }
            })
        };
        match planned {
            Ok((runs, appended, total)) => {
                let cells = self.cells_for_runs(&runs, cells);
                let edit = TableEdit::Paste {
                    runs,
                    column: first.col,
                    body,
                };
                // 本文末尾に追加したレコードは、条件に合わなくても表示される
                let after = TableAfter {
                    select,
                    widths: WidthShift::None,
                    marks: MarksPatch::insert(total, appended),
                };
                self.table_run_edit(edit, cells, after);
            }
            Err(block) => self.table_status(block.op_message()),
        }
    }

    // ---- 列幅 ----

    /// 列 `cols` の幅を、サンプルと現在のペインに表示中のレコード値に合わせて再調整する
    pub(crate) fn table_fit_columns(&mut self, cols: Range<usize>) {
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            return;
        };
        let Some(frame) = self.table_frame(n) else {
            return;
        };
        let top = view.top.max(frame.first_top());
        let bottom = top + frame.visible_rows();
        let buf = &self.editor.doc.buffer;
        // 見えているレコードの本文の範囲。始まりか終わりを区切りの表から引けないとき(数え終えていない所)は、
        // 本文を読まずに見本だけで合わせる
        let visible = self.with_record_index(|i, _| {
            Some(record_pos(i, buf, top).ok()?..record_pos(i, buf, bottom).ok()?)
        });
        // 絞り込み中は、範囲の中の隠れたレコードを数えない(範囲の始まりのレコードの番号を添える)
        let marks = self.table.filter.marks.clone();
        let hidden = marks
            .as_deref()
            .map(|m| (crate::tablerows::record_of_row(Some(m), top), m));
        let Some(gfx) = self.gfx.as_ref() else { return };
        let sample = reppuu_csv::sample(buf);
        let widths = reppuu_csv::fitted_column_widths_marked(
            &sample,
            buf,
            visible,
            hidden,
            cols.clone(),
            self.csv_format(),
            gfx.columns.plain(),
        );
        for (col, w) in cols.zip(widths) {
            self.table_set_width(col, w);
        }
        self.paint_all();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tableops/tests.rs"]
mod tests;
