//! 表の書き換え(行・列の挿入と削除、値の消去、貼り付け)を、1 回の元に戻す操作として適用する。
//!
//! `csv` が生成する「本文の範囲 → 置換文字列」の並びを `BulkBuilder` に集め、`TextBuffer::replaced` で新しい本文を作って
//! `apply_bulk` で適用する(すべて置換と同じ構成)。置換セル数の少ない行操作などは UI スレッドで、
//! 列操作と大きい範囲の操作は本文スナップショットに対してバックグラウンドスレッドで生成する。
//! バックグラウンド実行中は編集を受け付けず(`Editor::set_busy`)、スクロールのみ可能で、ステータスバーに進捗を表示し、Esc で中止できる。
//! 元に戻す記録が上限を超える場合は、適用前に「元に戻せません」と確認する。

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use reppuu_config::{Id, tr};
use reppuu_core::{BulkBuilder, BulkEdit, EolKind, Selection, TextBuffer};
use reppuu_csv::{
    BufRecords, Control, EditCtx, EditError, Format, PasteSource, Visibility, clear_cells,
    delete_columns, delete_rows, insert_columns, insert_rows, paste, sort_records,
};
use reppuu_view::{CellPos, SelSpan, strings};

use crate::app::Win;
use crate::edit::Notice;
use crate::tablemarks::MarksPatch;
use crate::tablestate::{EditKey, WidthShift, WidthSnap};

/// UI スレッドで処理する置換セル数(行の挿入・削除は行数)の上限。これを超えるものはバックグラウンドで処理する
pub(crate) const TABLE_UI_CELLS_MAX: usize = 10_000;

/// 貼り付ける値
pub(crate) enum PasteBody {
    /// 値の表
    Table(Vec<Vec<String>>),
    /// 1 つの値を `rows` × `cols` のセルのすべてに入れる
    Fill {
        value: String,
        rows: usize,
        cols: usize,
    },
}

/// 連続するレコードのまとまり: 先頭レコードの番号と件数
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub first: usize,
    pub count: usize,
}

/// 書き換えるレコード区間の並び(番号の昇順)。絞り込んでいないときは 1 つ。
/// 絞り込み中は非表示レコードを間に挟み、連続する可視レコード区間ごとに分かれる
#[derive(Clone, Debug)]
pub(crate) struct Runs {
    /// 最初のまとまりにある先頭レコードの本文開始位置(空行は本文末尾)
    pub start: usize,
    pub runs: Vec<Run>,
}

impl Runs {
    /// 読むレコードの数の合計
    pub(crate) fn total(&self) -> usize {
        self.runs.iter().map(|r| r.count).sum()
    }
}

/// 各まとまりの先頭レコードの開始位置。最初のまとまりの開始位置(`runs.start`)から、
/// レコードを連続して読み進めながら求める(非表示レコードも読み飛ばす)
pub(crate) fn run_starts(buf: &TextBuffer, format: Format, runs: &Runs) -> Vec<usize> {
    let Some(first) = runs.runs.first() else {
        return Vec::new();
    };
    if runs.runs.len() == 1 {
        return vec![runs.start];
    }
    let mut out = Vec::with_capacity(runs.runs.len());
    let mut next = 0;
    for (number, rec) in (first.first..).zip(BufRecords::new(buf, format, runs.start)) {
        if next >= runs.runs.len() {
            break;
        }
        if number == runs.runs[next].first {
            out.push(rec.start());
            next += 1;
        }
    }
    out
}

/// まとまりごとに `f(開始位置, まとまり)` を実行する。キャンセルフラグが立ったら中止する
fn each_run(
    buf: &TextBuffer,
    format: Format,
    runs: &Runs,
    cancel: &AtomicBool,
    f: &mut dyn FnMut(usize, &Run) -> Result<(), EditError>,
) -> Result<(), EditError> {
    for (run, start) in runs.runs.iter().zip(run_starts(buf, format, runs)) {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(EditError::Canceled);
        }
        f(start, run)?;
    }
    Ok(())
}

/// 表の書き換え。位置はすべてレコードの始まり(空の行は本文の終わり)で指す
pub(crate) enum TableEdit {
    /// 値を消す: まとまりごとのレコードの列 `cols`
    Clear { runs: Runs, cols: Range<usize> },
    /// 行の挿入: `at` の前に空のレコードを `count` 個(フィールドは `fields` 個)
    InsertRows {
        at: usize,
        fields: usize,
        count: usize,
    },
    /// 行の削除
    DeleteRows { runs: Runs },
    /// 列の挿入
    InsertCols { at: usize, count: usize },
    /// 列の削除
    DeleteCols { first: usize, count: usize },
    /// 貼り付け: まとまりのレコードの列 `column` から右下へ、値の行を順に入れる。
    /// まとまりの合計より値の行が多いときは、余りを本文末尾にレコードとして追加する
    Paste {
        runs: Runs,
        column: usize,
        body: PasteBody,
    },
    /// 並べ替え: `start`(番号 `first`)から `rows` 個のレコードを、列 `column` の値の順で再配置する。
    /// `hidden` があるときは、非表示レコードを動かさない
    Sort {
        start: usize,
        first: usize,
        rows: usize,
        column: usize,
        descending: bool,
        hidden: Option<Arc<Visibility>>,
    },
}

impl TableEdit {
    /// 置換セル数によらずバックグラウンドで行うか(全レコードを読む列操作)
    fn always_background(&self) -> bool {
        matches!(
            self,
            TableEdit::InsertCols { .. } | TableEdit::DeleteCols { .. }
        )
    }
}

/// 書き換えの入力データ(バックグラウンドスレッドへ渡す)
pub(crate) struct TableJob {
    pub edit: TableEdit,
    /// 文書の読み方
    pub format: Format,
    /// 追加する改行(文書の入力改行コード)
    pub eol: EolKind,
}

/// 書き換えのあとの選び方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reselect {
    /// 範囲はそのまま(書き換えでずれたセルに合わせる)
    Keep,
    /// どのペインも現在のセル・範囲・表示位置を同じ行列のまま維持し、本文キャレットを現在セルのフィールド先頭に再配置する
    /// (中身だけが入れ替わる並べ替え)
    KeepAll,
    /// 範囲を選び直す。`cur` が今のセル(貼り付けは、貼った範囲の左上)
    Range { anchor: CellPos, cur: CellPos },
}

/// 書き換えのあとにすることの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableAfter {
    pub select: Reselect,
    pub widths: WidthShift,
    /// 絞り込みフラグへの固定パッチ(レコード数の変わらない操作は変更なしの既定値)
    pub marks: MarksPatch,
}

/// 生成した書き換え内容
pub(crate) struct TableBuilt {
    pub new_buffer: TextBuffer,
    /// 元に戻す用の記録
    pub bulk: BulkEdit,
}

/// 書き換えを作れなかった理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableFail {
    Edit(EditError),
    /// 元に戻す用の記録を作成できない(間隔や長さが 4GB を超える)
    TooLarge,
}

/// 生成結果(書き換え不要だったときは `Ok(None)`)
pub(crate) type TableDone = Result<Option<TableBuilt>, TableFail>;

/// 元に戻せないことの確認待ちになっている書き換え内容
pub(crate) struct PendingTable {
    built: TableBuilt,
    after: TableAfter,
}

/// 本文スナップショット `buf` から書き換え列と新しい本文を生成する(UI スレッド・バックグラウンド共通)。
/// `cancel` が立つと途中で中止する
pub(crate) fn run_table_job(
    buf: &TextBuffer,
    job: &TableJob,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> TableDone {
    let ctx = EditCtx {
        buf,
        format: job.format,
        eol: job.eol,
    };
    let control = Control {
        cancel: Some(cancel),
        progress: Some(progress),
    };
    let mut builder = BulkBuilder::new();
    let mut sink = |range: Range<usize>, text: &str| {
        builder.push(range.clone(), &buf.slice(range), text);
    };
    let made = match &job.edit {
        TableEdit::Clear { runs, cols } => each_run(buf, job.format, runs, cancel, &mut |s, r| {
            clear_cells(&ctx, s, r.count, cols.clone(), &control, &mut sink)
        }),
        TableEdit::InsertRows { at, fields, count } => {
            insert_rows(&ctx, *at, *fields, *count, &mut sink);
            Ok(())
        }
        TableEdit::DeleteRows { runs } => each_run(buf, job.format, runs, cancel, &mut |s, r| {
            delete_rows(&ctx, s, r.count, &control, &mut sink)
        }),
        TableEdit::InsertCols { at, count } => {
            insert_columns(&ctx, *at, *count, &control, &mut sink)
        }
        TableEdit::DeleteCols { first, count } => {
            delete_columns(&ctx, *first, *count, &control, &mut sink)
        }
        TableEdit::Paste { runs, column, body } => {
            // 値の行 `from` から `take` 行の、貼り付ける値
            let source = |from: usize, take: usize| match body {
                PasteBody::Table(rows) => PasteSource::Table(&rows[from..from + take]),
                PasteBody::Fill { value, cols, .. } => PasteSource::Fill {
                    value,
                    rows: take,
                    cols: *cols,
                },
            };
            let total = match body {
                PasteBody::Table(rows) => rows.len(),
                PasteBody::Fill { rows, .. } => *rows,
            };
            let mut done = 0;
            let mut made = each_run(buf, job.format, runs, cancel, &mut |s, r| {
                let take = r.count.min(total - done);
                paste(&ctx, s, *column, &source(done, take), &control, &mut sink)?;
                done += take;
                Ok(())
            });
            // 可視レコードが足りない分は本文末尾にレコードを追加する
            if made.is_ok() && done < total {
                let end = buf.len_bytes();
                made = paste(
                    &ctx,
                    end,
                    *column,
                    &source(done, total - done),
                    &control,
                    &mut sink,
                );
            }
            made
        }
        TableEdit::Sort {
            start,
            first,
            rows,
            column,
            descending,
            hidden,
        } => sort_records(
            &ctx,
            *start,
            *first,
            *rows,
            *column,
            *descending,
            hidden.as_deref(),
            &control,
            &mut sink,
        ),
    };
    made.map_err(TableFail::Edit)?;
    let bulk = builder.finish().ok_or(TableFail::TooLarge)?;
    if bulk.is_empty() {
        return Ok(None);
    }
    let new_buffer = buf.replaced(bulk.forward_pieces());
    Ok(Some(TableBuilt { new_buffer, bulk }))
}

impl Win {
    /// 表を書き換える。`cells` は置換セル数(行の挿入・削除は行数)の見込み。列操作と UI スレッド処理の上限を超えるものは
    /// バックグラウンドで開始し、それ以外はその場で実行する。編集を受け付けない場合は何もしない
    pub(crate) fn table_run_edit(&mut self, edit: TableEdit, cells: usize, after: TableAfter) {
        if !self.editor.editable() {
            return;
        }
        let job = TableJob {
            format: self.csv_format(),
            eol: self.editor.doc.input_eol,
            edit,
        };
        if job.edit.always_background() || cells > TABLE_UI_CELLS_MAX {
            self.start_table_bg(job, after);
            return;
        }
        let done = run_table_job(
            &self.editor.doc.buffer,
            &job,
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        );
        self.finish_table(done, after);
    }

    /// 生成結果を受け取る(バックグラウンド時は中止応答が来る前の結果)。元に戻す記録が上限を超える場合は適用前に確認する
    pub(crate) fn finish_table(&mut self, done: TableDone, after: TableAfter) {
        match done {
            Err(TableFail::Edit(EditError::Canceled)) => {
                self.editor.set_busy(false);
                self.paint_all();
            }
            Err(fail) => {
                self.editor.set_busy(false);
                match fail {
                    TableFail::Edit(EditError::NeedsQuote) => {
                        self.table_status(Id::TableNeedsQuote);
                    }
                    TableFail::Edit(_) => self.table_status(Id::TableTooManyColumns),
                    TableFail::TooLarge => self
                        .notices
                        .push(Notice::Error(strings::replace_too_large().to_string())),
                }
                self.paint_all();
            }
            Ok(None) => {
                // 書き換え不要(同一値の貼り付けなど)。選択と列幅だけ適用する
                self.editor.set_busy(false);
                self.table_after_edit(&after);
                self.paint_all();
            }
            Ok(Some(built)) => {
                if !self.editor.bulk_exceeds_limit(built.bulk.bytes()) {
                    self.apply_table(built, true, after);
                } else {
                    // 適用前に「この操作は元に戻せません」と確認する(編集禁止フラグは回答が出るまで解除しない)
                    self.editor.set_busy(true);
                    self.pending_table = Some(PendingTable { built, after });
                    self.notices.push(Notice::ConfirmTable);
                }
            }
        }
    }

    /// ステータスバーに通知を出す
    pub(crate) fn table_status(&mut self, id: Id) {
        self.status_notice = Some(tr(id).to_string());
        self.repaint_status();
    }

    /// 確認結果に従って書き換え内容を適用または破棄する
    pub(crate) fn confirm_table(&mut self) {
        let Some(p) = self.pending_table.take() else {
            return;
        };
        if self.ask_no_undo() {
            // 元に戻せない(記録しない)
            self.apply_table(p.built, false, p.after);
        } else {
            self.editor.set_busy(false);
            self.paint_all();
        }
    }

    /// 生成した書き換え内容を適用する。`keep_undo` が false なら元に戻す記録を残さない(履歴を破棄する)
    fn apply_table(&mut self, built: TableBuilt, keep_undo: bool, after: TableAfter) {
        self.editor.set_busy(false);
        let bulk = keep_undo.then_some(built.bulk);
        let first_changed = bulk.as_ref().map(BulkEdit::first_start);
        let new_buffer = built.new_buffer;
        // 本文キャレットは書き換え後に現在セルの位置へ再配置する。それまでは本文範囲内に収めておく
        let caret = new_buffer.align_down(self.editor.caret().min(new_buffer.len_bytes()));
        // 絞り込みフラグは条件再判定せず、操作ごとの固定パッチで更新する
        self.table.filter.patch = Some(after.marks.clone());
        self.editor
            .apply_bulk(new_buffer, bulk, Selection::at(caret));
        self.after_bulk_swap(first_changed);
        self.table.filter.patch = None;
        let widths_before = self.table.width_snap();
        self.table_after_edit(&after);
        self.note_width_undo(keep_undo, after.widths, widths_before);
        self.paint_all();
    }

    /// 列操作による列幅変化を元に戻す・やり直し用に記録する。元に戻せない適用(履歴破棄)時は
    /// 記録済みの変化も破棄する。列幅を変えない操作は記録しない
    fn note_width_undo(&mut self, keep_undo: bool, shift: WidthShift, before: WidthSnap) {
        if !keep_undo {
            self.table.forget_width_steps();
            return;
        }
        if shift == WidthShift::None {
            return;
        }
        if let Some(key) = self.editor.history().peek_undo().and_then(EditKey::of) {
            self.table.note_width_step(key, before);
        }
    }

    /// 今のペイン以外の表のペインの本文のキャレットを、そのペインの今のセルのフィールドの始まりに置く
    pub(crate) fn table_place_other_carets(&mut self) {
        let mut others = self.editor.other_panes().to_vec();
        for (slot, n) in others.iter_mut().zip(self.other_numbers()) {
            if let Some(v) = self.pane_table(n)
                && let Some(pos) = self.pos_of_cell(v.cur)
            {
                slot.sel = Selection::at(pos);
            }
        }
        let here = self.editor.pane_sel();
        self.editor.set_panes(here, others);
    }

    /// 書き換え後の列幅シフトと現在セル・範囲の調整
    fn table_after_edit(&mut self, after: &TableAfter) {
        let conditions = self.table.filter.filters.len();
        self.table.shift_widths(after.widths);
        // 列削除で条件付き列が消えたら、残りの条件で再適用する
        if self.table.filter.filters.len() != conditions {
            let (on, filters) = (self.table.filter.on, self.table.filter.filters.clone());
            self.table_filter_apply(on, filters, false);
        }
        let n = self.focus_pane();
        // 現在ペインの現在セルは再選択対象(無ければ現状維持)に合わせる。他ペインは本文キャレットから再計算する
        self.table.cell_hint = match after.select {
            Reselect::Keep | Reselect::KeepAll => self.pane_table(n).map(|v| v.cur),
            Reselect::Range { cur, .. } => Some(cur),
        };
        self.table_resync_cells(after.select == Reselect::KeepAll);
        if let Reselect::Range { anchor, cur } = after.select {
            self.table_edit_view(true, |v, _, _, _| {
                v.anchor = anchor;
                v.cur = cur;
                v.span = SelSpan::Cells;
                v.tab_origin = None;
            });
        }
        self.table_clamp_all();
        if after.select == Reselect::KeepAll {
            self.table_place_other_carets();
        }
        // 本文のキャレットを今のセルのフィールドの始まりに置く
        self.table_cell_moved(n);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tablejob/tests.rs"]
mod tests;
