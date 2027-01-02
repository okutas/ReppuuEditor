//! 表の絞り込み: 有効/無効の切り替え・選択セル値での絞り込み・解除・再適用・列の絞り込みダイアログと、
//! 条件に照らして可視フラグを生成する処理。
//!
//! 絞り込み状態(有効/無効・列条件・可視フラグ)は `TableDoc.filter`(文書ごと。表のペイン間で共通)。
//! 可視フラグ生成は、本文が 64KB までは UI スレッド、それより大きければバックグラウンドスレッド
//! (`FilterJob`。本文スナップショット・キャンセルフラグ・進捗・UI スレッドへの起動通知)で実行する。
//! ウィンドウごとに同時実行は 1 つで、新しく適用したら前の処理を停止する。
//! 実行中も表は前の見え方のまま使用できる。中止(Esc)したら、適用前の条件と見え方を維持する。
//! ダイアログの値一覧の収集は、ダイアログ表示中だけ動く別のバックグラウンドスレッドで行う。

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use reppuu_config::{Id, tr, trf};
use reppuu_csv::{
    BufRecords, CollectedValue, ColumnCondition, ColumnFilter, CompareOp, CompareSpec, Control,
    EditError, ValueSet, Visibility, apply_filters, buffer_field_value, collect_values,
};
use reppuu_platform::{
    TABLE_FILTER_OPS, TableFilterClosed, TableFilterHandlers, TableFilterMode, TableFilterSpec,
    TableFilterValues,
};
use reppuu_search::grep::group_digits;
use reppuu_view::{CellPos, reveal};

use crate::app::{UserEvent, Win};
use crate::edit::Notice;
use crate::manual::{self, HelpDialog};
use crate::split::PANES_MAX;
use crate::tablerows::{record_of_row, row_of_record};
use crate::tagfile::CancelOnDrop;

/// UI スレッドで適用してよい本文サイズ(バイト)
const SMALL_BODY: usize = 64 * 1024;
/// 進捗表示を更新する間隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// ダイアログの題に添える見出しの値の長さ(文字)
const HEADER_TITLE_CHARS: usize = 32;

/// 比べ方の並び(ダイアログの比べ方の一覧と同じ順)
const OPS: [CompareOp; TABLE_FILTER_OPS] = [
    CompareOp::Equal,
    CompareOp::NotEqual,
    CompareOp::Contains,
    CompareOp::NotContains,
    CompareOp::StartsWith,
    CompareOp::EndsWith,
    CompareOp::Greater,
    CompareOp::GreaterEqual,
    CompareOp::Less,
    CompareOp::LessEqual,
];

/// 比べ方の文言の ID(`OPS` と同じ順)
const OP_TEXTS: [Id; TABLE_FILTER_OPS] = [
    Id::TableFilterOpEquals,
    Id::TableFilterOpNotEquals,
    Id::TableFilterOpContains,
    Id::TableFilterOpNotContains,
    Id::TableFilterOpBegins,
    Id::TableFilterOpEnds,
    Id::TableFilterOpGreater,
    Id::TableFilterOpGreaterEq,
    Id::TableFilterOpLess,
    Id::TableFilterOpLessEq,
];

/// バックグラウンドで可視フラグを生成している処理
pub(crate) struct FilterJob {
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    rx: Receiver<Result<Visibility, EditError>>,
    /// 始めたときの本文の世代
    generation: u64,
    /// 適用完了後の有効/無効・列条件(実行中はまだ現在の状態へ反映しない)
    on: bool,
    filters: Vec<ColumnFilter>,
    /// 適用完了時にステータスバーへ件数を通知するか
    announce: bool,
}

/// 見出しの値を題に添える形にする(改行・タブは空白 1 つ、長いときは「…」で切る)
fn header_title_text(value: &str) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut prev_cr = false;
    for c in value.chars() {
        let c = match c {
            '\n' if prev_cr => {
                prev_cr = false;
                continue;
            }
            '\r' => {
                prev_cr = true;
                ' '
            }
            '\n' | '\t' => {
                prev_cr = false;
                ' '
            }
            c => {
                prev_cr = false;
                c
            }
        };
        if chars == HEADER_TITLE_CHARS {
            out.push('…');
            return out;
        }
        out.push(c);
        chars += 1;
    }
    out
}

/// ダイアログの値一覧を収集するバックグラウンド処理の受け取り側(呼び出し側が保持する)
struct ValueSession {
    rx: Receiver<Result<reppuu_csv::ValueCollection, EditError>>,
    /// 一覧に出した値(`TableFilterValues::items` と同じ並び)
    values: RefCell<Vec<CollectedValue>>,
    /// その列の今の条件が値の一覧なら、その値(初めのチェックに使う)
    initial: Option<ValueSet>,
    /// ドロップするとバックグラウンドスレッドに中止を通知する
    _cancel: CancelOnDrop,
}

impl ValueSession {
    /// 届いていれば、ダイアログに渡す形にして返す
    fn receive(&self) -> Option<TableFilterValues> {
        let collection = match self.rx.try_recv() {
            Ok(Ok(c)) => c,
            Err(TryRecvError::Empty) => return None,
            // 中止・スレッドの終わり: 空の一覧にして、集めている表示を終える
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                return Some(TableFilterValues::default());
            }
        };
        let checked = collection
            .values
            .iter()
            .map(|v| {
                self.initial
                    .as_ref()
                    .is_none_or(|set| set.contains(&v.text))
            })
            .collect();
        let blank = collection
            .has_empty
            .then(|| self.initial.as_ref().is_none_or(ValueSet::has_empty));
        let items = collection
            .values
            .iter()
            .map(CollectedValue::display)
            .collect();
        *self.values.borrow_mut() = collection.values;
        Some(TableFilterValues {
            items,
            checked,
            blank,
            overflow: collection.overflow,
        })
    }
}

impl Win {
    // ---- 状態の読み出し ----

    /// 列 `col` の今の条件
    fn column_condition(&self, col: usize) -> Option<&ColumnCondition> {
        self.table
            .filter
            .filters
            .iter()
            .find(|f| f.column == col)
            .map(|f| &f.condition)
    }

    /// 条件のある列の条件から、列 `col` のものを除いたもの
    fn filters_without(&self, col: usize) -> Vec<ColumnFilter> {
        self.table
            .filter
            .filters
            .iter()
            .filter(|f| f.column != col)
            .cloned()
            .collect()
    }

    // ---- コマンド ----

    /// 絞り込みの入り切り。入にするときはボタンを出すだけ(条件も印も無い)。切にするときは条件をすべて外して、
    /// すべてのレコードを見せる
    pub(crate) fn table_filter_toggle(&mut self) {
        if self.table.filter.on {
            self.table_filter_apply(false, Vec::new(), false);
        } else {
            self.table.filter.on = true;
            self.paint_all();
            self.sync_menu();
        }
    }

    /// 今のセルの値だけを選んだ値の一覧にして、その列を絞り込む。ほかの列の条件は残す。切なら入にして掛ける
    pub(crate) fn table_filter_by_value(&mut self) {
        let Some(view) = self.pane_table(self.focus_pane()) else {
            return;
        };
        let col = view.cur.col;
        let value = self.cell_value(view.cur);
        let set = if value.is_empty() {
            ValueSet::new([], true)
        } else {
            ValueSet::new([value.as_str()], false)
        };
        let mut filters = self.filters_without(col);
        filters.push(ColumnFilter {
            column: col,
            condition: ColumnCondition::Values(set),
        });
        self.table_filter_apply(true, filters, true);
    }

    /// すべての列の条件を外す(入のまま)
    pub(crate) fn table_filter_remove(&mut self) {
        self.table_filter_apply(self.table.filter.on, Vec::new(), true);
    }

    /// 現在の本文で条件に照らして可視状態を再判定する
    pub(crate) fn table_filter_reapply(&mut self) {
        let (on, filters) = (self.table.filter.on, self.table.filter.filters.clone());
        self.table_filter_apply(on, filters, true);
    }

    /// 列の絞り込みのダイアログを、イベントの処理を抜けてから出す。`from_button` はボタンから開いたとき
    pub(crate) fn table_filter_column(&mut self, col: Option<usize>, from_button: bool) {
        let col = col.or_else(|| self.pane_table(self.focus_pane()).map(|v| v.cur.col));
        if let Some(col) = col {
            self.notices.push(Notice::TableFilter { col, from_button });
        }
    }

    // ---- 掛ける ----

    /// 有効/無効 `on`・列条件 `filters` で可視フラグを再構築して適用する(`announce` なら件数を通知する)。
    /// 条件が無ければ可視フラグは保持しない。本文が小さければ UI スレッドで、大きければバックグラウンドで実行する
    pub(crate) fn table_filter_apply(
        &mut self,
        on: bool,
        filters: Vec<ColumnFilter>,
        announce: bool,
    ) {
        self.drop_filter_job();
        if filters.is_empty() {
            self.finish_filter(on, filters, None, announce);
            return;
        }
        let keep_first = self.table.header;
        let format = self.csv_format();
        if self.editor.doc.buffer.len_bytes() <= SMALL_BODY {
            let done = apply_filters(
                &self.editor.doc.buffer,
                format,
                &filters,
                keep_first,
                &Control::default(),
            );
            if let Ok(marks) = done {
                self.finish_filter(on, filters, Some(marks), announce);
            }
            return;
        }
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (cancel.clone(), progress.clone());
        let job_filters = filters.clone();
        let (tx, rx) = channel();
        let (proxy, key) = (self.proxy.clone(), self.key);
        let spawned = std::thread::Builder::new()
            .name("table-filter".to_string())
            .spawn(move || {
                let control = Control {
                    cancel: Some(flag.as_ref()),
                    progress: Some(count.as_ref()),
                };
                let done = apply_filters(&snapshot, format, &job_filters, keep_first, &control);
                let _ = tx.send(done);
                let _ = proxy.send_event(UserEvent::TableFilter(key));
            });
        if spawned.is_err() {
            return;
        }
        self.filter_job = Some(FilterJob {
            cancel,
            progress,
            rx,
            generation: self.generation,
            on,
            filters,
            announce,
        });
        self.filter_status = Some(trf(Id::TableFiltering, &["0"]));
        self.filter_tick = Some(Instant::now() + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// 実行中のバックグラウンド処理を結果を適用せずに停止する(進捗表示も消す)。停止したら true
    fn drop_filter_job(&mut self) -> bool {
        self.filter_tick = None;
        let had_status = self.filter_status.take().is_some();
        let stopped = match self.filter_job.take() {
            Some(job) => {
                job.cancel.store(true, Ordering::Release);
                true
            }
            None => false,
        };
        if had_status {
            self.repaint_status();
        }
        stopped
    }

    /// Esc・ウィンドウ終了・文書切り替え時: バックグラウンドの絞り込み処理を停止する。停止したら true
    /// (条件と見え方は適用前のまま)
    pub(crate) fn stop_filter_job(&mut self) -> bool {
        self.drop_filter_job()
    }

    /// バックグラウンド実行中、「絞り込み中 N 行」の進捗表示を更新する
    pub(crate) fn filter_progress_tick(&mut self, now: Instant) {
        let Some(due) = self.filter_tick else { return };
        if now < due {
            return;
        }
        let Some(job) = &self.filter_job else {
            self.filter_tick = None;
            return;
        };
        let n = job.progress.load(Ordering::Relaxed);
        self.filter_status = Some(trf(Id::TableFiltering, &[&n.to_string()]));
        self.filter_tick = Some(now + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// バックグラウンド処理からの通知: 結果が来ていれば適用する。実行中に本文が書き換わっていたら結果を破棄し、
    /// 新しい本文で再適用する
    pub(crate) fn pump_filter(&mut self) {
        let Some(job) = &self.filter_job else {
            return;
        };
        let done = match job.rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.drop_filter_job();
                self.macro_resume();
                return;
            }
        };
        let Some(job) = self.filter_job.take() else {
            return;
        };
        self.filter_tick = None;
        self.filter_status = None;
        self.repaint_status();
        match done {
            Ok(marks) if job.generation == self.generation => {
                self.finish_filter(job.on, job.filters, Some(marks), job.announce);
            }
            Ok(_) => self.table_filter_apply(job.on, job.filters, job.announce),
            Err(_) => {}
        }
        self.macro_resume();
    }

    /// 可視フラグを適用する: 有効/無効・条件・フラグを更新し、全表ペインの選択セルを移して再描画する
    fn finish_filter(
        &mut self,
        on: bool,
        filters: Vec<ColumnFilter>,
        marks: Option<Visibility>,
        announce: bool,
    ) {
        let old = self.table.filter.marks.clone();
        self.table.filter.on = on;
        self.table.filter.filters = filters;
        self.table.filter.marks = marks.map(Arc::new);
        self.remap_filter_cells(old.as_deref());
        if announce {
            self.announce_filtered();
        }
        self.paint_all();
        self.sync_menu();
    }

    /// 印が替わったので、どの表のペインも、今のセルのレコードが見えていればそのレコードの行に、
    /// 隠れたらその後ろで最初に見えるレコードの行(無ければ空の行)に移し、範囲を外す。
    /// 今のペインは、今のセルが見えるようにスクロールし、本文のキャレットを今のセルのフィールドの始まりに置く
    fn remap_filter_cells(&mut self, old: Option<&Visibility>) {
        if !self.any_table() {
            return;
        }
        let new = self.table.filter.marks.clone();
        let size = self.table_size();
        let current = self.panes.current;
        for n in 0..PANES_MAX {
            let Some(mut v) = self.pane_table(n) else {
                continue;
            };
            let record = record_of_row(old, v.cur.row);
            let row = row_of_record(new.as_deref(), record).min(size.last_row());
            let top_record = record_of_row(old, v.top);
            v.select_only(CellPos::new(row, v.cur.col));
            v.top = row_of_record(new.as_deref(), top_record);
            if n == current
                && let Some(frame) = self.table_frame(n)
            {
                reveal(&frame, &self.table.widths, &mut v, size);
            }
            self.panes.tables[n] = Some(v);
        }
        self.table_clamp_all();
        let n = self.focus_pane();
        self.table_cell_moved(n);
        self.table_place_other_carets();
    }

    /// ステータスバーに「{全体} 件のうち {見える数} 件を表示しています」を出す(見出し行を固定していれば、見出しを数えない)
    fn announce_filtered(&mut self) {
        let records = self.record_total();
        let visible = self
            .table
            .filter
            .marks
            .as_ref()
            .map_or(records, |m| m.visible_count());
        let header = usize::from(self.table.header && records > 0);
        let text = trf(
            Id::TableFiltered,
            &[
                &group_digits(records - header),
                &group_digits(visible.saturating_sub(header)),
            ],
        );
        self.show_status_notice(text);
    }

    // ---- 切にする・表のペインが無くなる・また作る ----

    /// 絞り込みを無効にする(文書切り替え・形式変更時): 条件・可視フラグを破棄し、全レコードを表示する
    pub(crate) fn table_filter_reset(&mut self) {
        self.drop_filter_job();
        let f = &self.table.filter;
        if !f.on && f.filters.is_empty() && f.marks.is_none() {
            return;
        }
        let old = self.table.filter.marks.take();
        self.table.filter = crate::tablestate::TableFilter::default();
        self.remap_filter_cells(old.as_deref());
        self.paint_all();
        self.sync_menu();
    }

    /// 表のペインが無くなった: 実行中の処理を停止し、可視フラグを破棄する(有効/無効と条件は残す)
    pub(crate) fn table_filter_panes_gone(&mut self) {
        self.drop_filter_job();
        self.table.filter.marks = None;
    }

    /// 表のペインを再作成した・見出し行固定を切り替えた: 条件があれば再適用する(選択セルは移さない場合も同じ)。
    /// バックグラウンドで新しい条件を適用中なら、その有効/無効と条件で再適用する(古い条件に戻さない)
    pub(crate) fn table_filter_reapply_quiet(&mut self) {
        let (on, filters, announce) = match &self.filter_job {
            Some(job) => (job.on, job.filters.clone(), job.announce),
            None => (
                self.table.filter.on,
                self.table.filter.filters.clone(),
                false,
            ),
        };
        if filters.is_empty() {
            return;
        }
        self.table_filter_apply(on, filters, announce);
    }

    /// 可視フラグを破棄して全レコードを表示する。どの表ペインも、現在のセルと先頭行を
    /// 古いフラグのレコード番号のまま全表示時の行へ移す(表ペインが無ければ移さない)
    pub(crate) fn table_filter_drop_marks(&mut self) {
        let Some(old) = self.table.filter.marks.take() else {
            return;
        };
        if self.any_table() {
            self.remap_filter_cells(Some(&old));
        }
    }

    /// 条件があるのに可視フラグが無い(元に戻す・やり直しで条件が戻った)場合は再適用する。
    /// 実行中は何もしない
    pub(crate) fn table_filter_settle(&mut self) {
        if self.filter_job.is_none()
            && self.table.filter.marks.is_none()
            && !self.table.filter.filters.is_empty()
        {
            self.table_filter_reapply_quiet();
        }
    }

    // ---- 列の絞り込みのダイアログ ----

    /// ダイアログの表示位置(スクリーン座標): ボタンから開くときはボタン左下、そうでなければ列ヘッダー帯の左下
    fn filter_anchor(&self, col: usize, from_button: bool) -> (i32, i32) {
        let n = self.focus_pane();
        let (x, y) = match (self.table_frame(n), self.pane_table(n)) {
            (Some(frame), Some(view)) => {
                let size = self.table_size();
                let spots = frame.columns(&self.table.widths, view.left, size.cols);
                let below = frame.area.y + frame.lh;
                match spots.iter().find(|s| s.col == col) {
                    Some(s) => match frame.filter_button(s).filter(|_| from_button) {
                        Some(b) => (b.x, b.bottom()),
                        None => (s.x, below),
                    },
                    None => (frame.cells_x(), below),
                }
            }
            _ => (0, 0),
        };
        self.main_ops.client_to_screen(self.owner(), x, y)
    }

    /// タイトル: 「列の絞り込み: {N} 列目」。見出し行を固定していて見出しの値があれば添える
    fn filter_title(&self, col: usize) -> String {
        let number = (col + 1).to_string();
        let heading = self.table.header.then(|| {
            let buf = &self.editor.doc.buffer;
            let format = self.csv_format();
            BufRecords::new(buf, format, 0)
                .next()
                .and_then(|rec| {
                    rec.fields
                        .get(col)
                        .map(|f| buffer_field_value(buf, f, format))
                })
                .map(|v| header_title_text(&v))
                .unwrap_or_default()
        });
        let column = match heading.filter(|h| !h.is_empty()) {
            Some(h) => trf(Id::TableFilterColumnHeader, &[&number, &h]),
            None => trf(Id::TableFilterColumn, &[&number]),
        };
        trf(Id::TableFilterTitle, &[&column])
    }

    /// 列 `col` の絞り込みダイアログを表示し、結果を適用する(モーダル。イベント処理を抜けてから呼ぶ)
    pub(crate) fn table_filter_dialog(&mut self, col: usize, from_button: bool) {
        if !self.table_active() || self.editor.doc.is_loading() {
            return;
        }
        // 表示中に値を収集するバックグラウンドスレッド(他列の条件に合うレコードの値。この列の条件は見ない)
        let snapshot = self.editor.doc.buffer.clone();
        let format = self.csv_format();
        let others = self.filters_without(col);
        let skip_first = self.table.header;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("table-filter-values".to_string())
            .spawn(move || {
                let control = Control {
                    cancel: Some(flag.as_ref()),
                    progress: None,
                };
                let done = collect_values(&snapshot, format, col, &others, skip_first, &control);
                let _ = tx.send(done);
            });
        if spawned.is_err() {
            return;
        }
        let existing = self.column_condition(col).cloned();
        let (mode, op, operand) = match &existing {
            Some(ColumnCondition::Compare(spec)) => (
                TableFilterMode::Condition,
                OPS.iter().position(|o| *o == spec.op()).unwrap_or(0),
                spec.operand().to_string(),
            ),
            _ => (TableFilterMode::Values, 0, String::new()),
        };
        let session = ValueSession {
            rx,
            values: RefCell::new(Vec::new()),
            initial: match &existing {
                Some(ColumnCondition::Values(set)) => Some(set.clone()),
                _ => None,
            },
            _cancel: CancelOnDrop(cancel),
        };
        let spec = TableFilterSpec {
            title: self.filter_title(col),
            anchor: self.filter_anchor(col, from_button),
            sort_asc_text: tr(Id::TableFilterSortAsc).to_string(),
            sort_desc_text: tr(Id::TableFilterSortDesc).to_string(),
            sort_enabled: self.editor.editable(),
            by_values_text: tr(Id::TableFilterByValues).to_string(),
            search_label: tr(Id::TableFilterSearch).to_string(),
            select_all_text: tr(Id::TableFilterSelectAll).to_string(),
            blank_text: tr(Id::TableFilterBlank).to_string(),
            collecting_text: tr(Id::TableFilterCollecting).to_string(),
            too_many_text: trf(
                Id::TableFilterTooMany,
                &[&group_digits(reppuu_csv::DISTINCT_VALUES_MAX)],
            ),
            by_condition_text: tr(Id::TableFilterByCondition).to_string(),
            op_texts: OP_TEXTS.map(|id| tr(id).to_string()),
            clear_text: tr(Id::TableFilterClear).to_string(),
            clear_enabled: existing.is_some(),
            ok_text: tr(Id::DialogOk).to_string(),
            cancel_text: tr(Id::DialogCancel).to_string(),
            mode,
            op,
            operand,
        };
        let handlers = TableFilterHandlers {
            receive: &|| session.receive(),
        };
        let answer = manual::with_dialog(HelpDialog::TableFilter, || {
            self.dlg_table_filter
                .show_table_filter(self.owner(), &spec, &handlers)
        });
        match answer {
            Ok(closed) => {
                let values = session.values.take();
                self.apply_filter_answer(col, closed, &values);
            }
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// ダイアログの結果を適用する。`values` は一覧に表示した値(インデックスが答えの番号と対応)
    fn apply_filter_answer(
        &mut self,
        col: usize,
        closed: TableFilterClosed,
        values: &[CollectedValue],
    ) {
        let mut filters = self.filters_without(col);
        match closed {
            TableFilterClosed::Cancel => {}
            // この列で、すべてのレコードを並べ替える(ダイアログの中の操作なので、キーマクロには記録しない)
            TableFilterClosed::Sort { descending } => self.table_sort_in(col, descending, true),
            TableFilterClosed::ClearColumn => {
                let on = self.table.filter.on;
                self.table_filter_apply(on, filters, true);
            }
            TableFilterClosed::AllValues => self.table_filter_apply(true, filters, true),
            TableFilterClosed::Values { items, blank } => {
                let set = ValueSet::new(
                    items
                        .iter()
                        .filter_map(|&i| values.get(i))
                        .map(|v| v.text.as_str()),
                    blank,
                );
                filters.push(ColumnFilter {
                    column: col,
                    condition: ColumnCondition::Values(set),
                });
                self.table_filter_apply(true, filters, true);
            }
            TableFilterClosed::Condition { op, operand } => {
                let op = OPS.get(op).copied().unwrap_or(CompareOp::Equal);
                filters.push(ColumnFilter {
                    column: col,
                    condition: ColumnCondition::Compare(CompareSpec::new(op, &operand)),
                });
                self.table_filter_apply(true, filters, true);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tablefilter/tests.rs"]
mod tests;
