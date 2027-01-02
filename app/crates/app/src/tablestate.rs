//! 表形式表示: 文書(ウィンドウ)ごとの列幅・見出し固定と、ペインごとの表状態の管理、切り替え、スクロール。
//!
//! 表の状態(表モードか、現在セル・範囲の起点、先頭レコード・左端列)はペインごとに持ち(`PaneState::tables`)、
//! 表示位置(`Viewport`)には載せない。ペイン番号で引くため、ペインの退避・入れ替えの影響を受けない。
//! 分割構成を変えたときは、新しいペイン番号へマッピングし直す(`apply_split_edits`)。

use std::sync::Arc;

use reppuu_core::{Command, Edit, Rewrite, Selection, TextBuffer};
use reppuu_csv::{
    ColumnFilter, CsvScanner, Format, Quote, RecordCount, RecordIndex, TABLE_COLUMN_WIDTH_DEFAULT,
    TABLE_COLUMNS_MAX, Visibility, column_at, column_widths_with, field_start, sample,
    shift_filters_for_delete, shift_filters_for_insert,
};
use reppuu_platform::Rect;
use reppuu_view::{
    CellPos, Geometry, PaneSource, SelSpan, TableFrame, TableSize, TableView, clamp_left,
    clamp_top, columns_total, reveal, sync_partners,
};

use crate::app::Win;
use crate::highlight::BufSource;
use crate::split::PANES_MAX;
use crate::tableedit::CellEdit;
use crate::tablemarks::MarksPatch;
use crate::tablerows::RowIndex;

/// 手で変えられる列幅の範囲(桁)
const COLUMN_WIDTH_RANGE: std::ops::RangeInclusive<u32> = 1..=200;

/// 表のマウス操作の途中(ボタンを押している間)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableDrag {
    /// セルのドラッグ(範囲を選ぶ)
    Cells,
    /// 列番号の帯のドラッグ(列を選ぶ。起点の列)
    Cols(usize),
    /// 行番号の帯のドラッグ(行を選ぶ。起点の行)
    Rows(usize),
    /// 列の境のドラッグ。印の x を動かし、離したときに幅を決める
    Resize { col: usize, x: i32 },
}

/// 列の挿入・削除に合わせた、列幅のずらし
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidthShift {
    /// ずらさない
    None,
    /// 列 `at` の前に `count` 列を足した
    Insert { at: usize, count: usize },
    /// 列 `first` から `count` 列を消した
    Delete { first: usize, count: usize },
}

/// 元に戻す・やり直しで列幅を戻すために覚えておく、列の操作の数の上限(古いものから捨てる)
const WIDTH_STEPS_MAX: usize = 32;

/// 元に戻す記録のうち、まとめた書き換えの識別キー(記録そのものはコピーしない)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditKey {
    len: usize,
    bytes: usize,
    first_start: usize,
    before: Selection,
    after: Selection,
}

impl EditKey {
    /// 記録 `e` の印。まとめた書き換えでなければ None
    pub(crate) fn of(e: &Edit) -> Option<Self> {
        match &e.eol {
            Some(Rewrite::Bulk(b)) => Some(Self {
                len: b.len(),
                bytes: b.bytes(),
                first_start: b.first_start(),
                before: e.before,
                after: e.after,
            }),
            _ => None,
        }
    }
}

/// 列幅のスナップショット(列幅・推定列数・絞り込み列条件)
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WidthSnap {
    widths: Vec<u32>,
    max_fields: usize,
    filters: Vec<ColumnFilter>,
}

/// 列操作の前後の列幅。元に戻す・やり直し対象の記録キーと対にして覚える
struct WidthStep {
    key: EditKey,
    before: WidthSnap,
    after: WidthSnap,
}

/// 絞り込みの状態(文書ごと。表のペインで共通)
#[derive(Clone, Debug, Default)]
pub(crate) struct TableFilter {
    /// 絞り込みが入か(入のとき、列番号の帯にボタンを出す)
    pub on: bool,
    /// 列の条件(条件のある列ごとに 1 つ)
    pub filters: Vec<ColumnFilter>,
    /// 見えるかどうかの印。None はすべてのレコードが見える(表の行の番号 = レコードの番号)
    pub marks: Option<Arc<Visibility>>,
    /// 書き換え前の本文スナップショット(フラグがあるときのみ。変更範囲を求めるのに使う)
    pub before: Option<TextBuffer>,
    /// 表操作の書き換えがフラグに与える固定パッチ(書き換えの入口で 1 回使用)
    pub patch: Option<MarksPatch>,
    /// 次の本文の書き換えで今のセルが隠れたレコードになるとき、そのレコードを見せる(元に戻す・やり直し)
    pub reveal_edit: bool,
    /// 書き換えのあとのキャレットを見せる間は、隠れたレコードを見せない(元に戻す・やり直しのときだけ見せる)
    pub suppress_reveal: bool,
}

impl TableFilter {
    /// 条件のある列の番号(昇順)
    pub(crate) fn active_cols(&self) -> Vec<usize> {
        let mut cols: Vec<usize> = self.filters.iter().map(|f| f.column).collect();
        cols.sort_unstable();
        cols.dedup();
        cols
    }
}

/// 表形式表示の文書(ウィンドウ)ごとの保持データ
pub(crate) struct TableDoc {
    /// 絞り込みの状態。文書を替えると切に戻る
    pub filter: TableFilter,
    /// 列幅(桁)。見本から決め、手で変えた幅も入る。見本に無い列は既定
    pub widths: Vec<u32>,
    /// サンプルから再計算する必要がある(再読み込み・タイプ変更・形式変更。サンプルがそろうまで待機)
    pub widths_due: bool,
    /// それまでに描いたレコードのフィールドの数の最大(列の数の見込み)
    pub max_fields: usize,
    /// 見出し行を固定しているか(今の文書だけの切り替え)
    pub header: bool,
    /// マウスの操作の途中
    pub drag: Option<TableDrag>,
    /// 開いているセルの入力欄(編集は今のペインのセルだけ)
    pub edit: Option<CellEdit>,
    /// 書き換え後、現在ペインの選択セルをこのセルにする(本文キャレットから再計算しない)。1 回で破棄する
    pub cell_hint: Option<CellPos>,
    /// 元に戻せる列の操作の列幅の変化(新しいものが後ろ)。文書を替えると捨てる
    width_undo: Vec<WidthStep>,
    /// やり直せる列の操作の列幅の変化(元に戻したもの。後ろが次にやり直すもの)
    width_redo: Vec<WidthStep>,
}

impl TableDoc {
    pub(crate) fn new(header: bool) -> Self {
        Self {
            filter: TableFilter::default(),
            width_undo: Vec::new(),
            width_redo: Vec::new(),
            widths: Vec::new(),
            widths_due: true,
            max_fields: 0,
            header,
            drag: None,
            edit: None,
            cell_hint: None,
        }
    }

    /// 文書を切り替えた: 列幅・推定列数を破棄する
    pub(crate) fn reset(&mut self, header: bool) {
        *self = Self::new(header);
    }

    /// 現在の列幅のスナップショット
    pub(crate) fn width_snap(&self) -> WidthSnap {
        WidthSnap {
            widths: self.widths.clone(),
            max_fields: self.max_fields,
            filters: self.filter.filters.clone(),
        }
    }

    fn restore_widths(&mut self, snap: &WidthSnap) {
        self.widths.clone_from(&snap.widths);
        self.max_fields = snap.max_fields;
        self.filter.filters.clone_from(&snap.filters);
    }

    /// 列操作を元に戻す記録付きで適用した: 操作前の列幅 `before` と現在の列幅を記録キー `key` と対で記録する。
    /// やり直し履歴は破棄する
    pub(crate) fn note_width_step(&mut self, key: EditKey, before: WidthSnap) {
        let after = self.width_snap();
        self.width_redo.clear();
        self.width_undo.push(WidthStep { key, before, after });
        if self.width_undo.len() > WIDTH_STEPS_MAX {
            self.width_undo.remove(0);
        }
    }

    /// 元に戻せない適用・履歴破棄時: 記録していた列幅変化も破棄する
    pub(crate) fn forget_width_steps(&mut self) {
        self.width_undo.clear();
        self.width_redo.clear();
    }

    /// 次に元に戻す(`undo`)・やり直す記録の印が `key` で、覚えている列の操作のものか
    pub(crate) fn width_step_matches(&self, undo: bool, key: EditKey) -> bool {
        let stack = if undo {
            &self.width_undo
        } else {
            &self.width_redo
        };
        stack.last().is_some_and(|s| s.key == key)
    }

    /// 列の操作を元に戻した(`undo`)・やり直した: 操作の前(やり直しは後)の列幅に戻す
    pub(crate) fn step_widths(&mut self, undo: bool) {
        if undo {
            if let Some(s) = self.width_undo.pop() {
                self.restore_widths(&s.before);
                self.width_redo.push(s);
            }
        } else if let Some(s) = self.width_redo.pop() {
            self.restore_widths(&s.after);
            self.width_undo.push(s);
        }
    }

    /// 列の挿入・削除に合わせて、列幅と列の数の見込みをずらす(挿入した列の幅は、見本に無い列と同じ既定)
    pub(crate) fn shift_widths(&mut self, shift: WidthShift) {
        match shift {
            WidthShift::None => {}
            WidthShift::Insert { at, count } => {
                shift_filters_for_insert(&mut self.filter.filters, at, count);
                if at < self.widths.len() {
                    self.widths.splice(
                        at..at,
                        std::iter::repeat_n(TABLE_COLUMN_WIDTH_DEFAULT, count),
                    );
                    self.widths.truncate(TABLE_COLUMNS_MAX);
                }
                // 見込みの列より左に入れたときだけ、列の数が増える(その列のフィールドが無いレコードは変わらない)
                if self.max_fields > at {
                    self.max_fields = (self.max_fields + count).min(TABLE_COLUMNS_MAX);
                }
            }
            WidthShift::Delete { first, count } => {
                shift_filters_for_delete(&mut self.filter.filters, first, count);
                let end = first.saturating_add(count).min(self.widths.len());
                if first < end {
                    self.widths.drain(first..end);
                }
                self.max_fields -= self.max_fields.saturating_sub(first).min(count);
            }
        }
    }
}

/// ペインの区画から、表の寸法を決める。パネルが本文の上端を隠している間は、その下から
pub(crate) fn table_frame_for(
    geo: &Geometry,
    records: usize,
    header: bool,
    scale: f64,
) -> TableFrame {
    let lh = geo.line_height().max(1);
    let r = geo.rows_area();
    let pad = i32::try_from(geo.top_pad)
        .unwrap_or(i32::MAX)
        .saturating_mul(lh)
        .min(r.h);
    let area = Rect::new(r.x, r.y + pad, r.w, r.h - pad);
    TableFrame::new(
        area,
        lh,
        geo.metrics.cell_width,
        records,
        header,
        scale as f32,
    )
}

/// ペインごとの表の状態の並び(ペインの番号で引く。None はテキスト)
pub(crate) type PaneTables = [Option<TableView>; PANES_MAX];

/// どれかのペインが表か
pub(crate) fn has_table(tables: &[Option<TableView>]) -> bool {
    tables.iter().any(Option::is_some)
}

/// 形式判定とレコード区切り表を使うか: 列ごとに色分けする文書か、表のペインがあるとき
pub(crate) fn state_wanted(column_colors: bool, tables: &[Option<TableView>]) -> bool {
    column_colors || has_table(tables)
}

/// 書き換え後の今のセル: 本文のキャレットが今のセル位置(`cur_pos`。書き換え後の本文で求めたもの)と
/// 同じなら、今のセル(フィールドの足りない右のセルの列を含む)はそのまま。違うとき(元に戻す・やり直しで
/// 変わった所へ動いたときなど)だけ、キャレットから求め直す
pub(crate) fn follow_cell(
    cur: CellPos,
    cur_pos: Option<usize>,
    caret: usize,
    from_caret: impl FnOnce() -> CellPos,
) -> CellPos {
    if cur_pos == Some(caret) {
        cur
    } else {
        from_caret()
    }
}

/// 表の外形(レコードの数が見込みなら、そう印を付ける)
pub(crate) fn table_size_of(count: RecordCount, cols: usize) -> TableSize {
    let size = TableSize::new(count.value as usize, cols);
    if count.exact { size } else { size.estimated() }
}

/// 本文の位置 `pos` にあるセル(表の行の番号, 列)。レコードの番号を引けないときは行の番号で見積もる。
/// レコードの数が見込みのときは、見込みの数で行を縮めない(数え終えるまで、見込みが小さいことがあるため)。
/// 隠れているレコードの位置は、その後ろで最初に見えるレコードの行
pub(crate) fn cell_at(index: &RowIndex, buf: &TextBuffer, format: Format, pos: usize) -> CellPos {
    let row = index
        .of(pos)
        .map_or_else(|| buf.line_of(pos), |r| r as usize);
    let row = table_size_of(index.count(), 1).cap_row(row, row);
    // レコードの始まりを引けないときは、その行の頭から数える
    let start = index
        .start(row as u64)
        .unwrap_or_else(|| buf.line_start(buf.line_of(pos)));
    CellPos::new(row, column_at(buf, format, start, pos))
}

/// セル `cell` のフィールドの始まりの本文の位置。空の行は本文の終わり。レコードを引けなければ None
pub(crate) fn pos_of(
    index: &RowIndex,
    buf: &TextBuffer,
    format: Format,
    cell: CellPos,
) -> Option<usize> {
    let count = index.count();
    // 空の行は本文の終わり。レコードの数が見込みの間は、見込みより先でも、レコードを引けるなら引く
    if count.exact && cell.row >= count.value as usize {
        return Some(buf.len_bytes());
    }
    let s = index.start(cell.row as u64)?;
    Some(field_start(buf, format, s, cell.col))
}

/// 分割構成を変えたあとの表の状態: 新しいペイン番号へ、元ペイン(追加ペインは現在ペイン)の状態をコピーする
pub(crate) fn remap_tables(
    old: &PaneTables,
    panes: &[(usize, PaneSource)],
    current: usize,
) -> PaneTables {
    let mut out: PaneTables = Default::default();
    for (new_n, src) in panes {
        out[*new_n] = match src {
            PaneSource::Old(o) => old[*o],
            PaneSource::CopyCurrent => old[current],
        };
    }
    out
}

/// 文書を替えたあとの表の状態: 同じファイルの再読み込みは維持し、別の文書ではすべてテキストに戻す
pub(crate) fn tables_after_replace(tables: PaneTables, same_file: bool) -> PaneTables {
    if same_file {
        tables
    } else {
        Default::default()
    }
}

impl Win {
    // ---- ペインごとの表の状態 ----

    /// ペイン `n` の表の状態(テキストのペインは None)
    pub(crate) fn pane_table(&self, n: usize) -> Option<TableView> {
        self.panes.tables.get(n).copied().flatten()
    }

    /// 今動かしているペインが表か
    pub(crate) fn table_active(&self) -> bool {
        self.pane_table(self.focus_pane()).is_some()
    }

    /// どれかのペインが表か(区切りの表を持つ条件)
    pub(crate) fn any_table(&self) -> bool {
        has_table(&self.panes.tables)
    }

    // ---- レコード索引 ----

    /// レコード索引(区切り表があれば表から、囲み文字なしや表が無ければ行から)を、表の行番号で引く形で渡して
    /// `f` を実行する。絞り込み中は可視レコードだけを数えた表の行番号で引く
    pub(crate) fn with_record_index<R>(&self, f: impl FnOnce(&RowIndex, Format) -> R) -> R {
        let buf = &self.editor.doc.buffer;
        let format = self.csv_format();
        let src = BufSource(buf);
        let scanner = CsvScanner::new(format);
        let marks = self.table.filter.marks.as_deref();
        match self
            .csv_marks
            .as_ref()
            .filter(|m| m.scanner == scanner && format.quote != Quote::None)
        {
            Some(m) => f(
                &RowIndex::new(
                    &RecordIndex::Table {
                        table: &m.table,
                        scanner: &m.scanner,
                        src: &src,
                    },
                    marks,
                ),
                format,
            ),
            None => f(&RowIndex::new(&RecordIndex::Lines(buf), marks), format),
        }
    }

    /// 表の外形(表の行の数と列の数)。絞り込み中は、見えるレコードの数
    pub(crate) fn table_size(&self) -> TableSize {
        let count = self.with_record_index(|i, _| i.count());
        table_size_of(
            count,
            columns_total(self.table.widths.len(), self.table.max_fields),
        )
    }

    /// レコードの数(絞り込みに関わらない。数え終えていなければ見込み)
    pub(crate) fn record_total(&self) -> usize {
        self.with_record_index(|i, _| i.records().value as usize)
    }

    /// ペイン `n` の表の寸法。行番号の帯の幅は、レコードの数(絞り込みに関わらない)の桁数で決める
    pub(crate) fn table_frame(&self, n: usize) -> Option<TableFrame> {
        let geo = self.pane_geometry(n)?;
        let scale = self.gfx.as_ref()?.scale;
        Some(table_frame_for(
            &geo,
            self.record_total(),
            self.table.header,
            scale,
        ))
    }

    /// 今のペインが表のとき、ドラッグの自動スクロールの基準にするセルの領域
    pub(crate) fn table_scroll_area(&self) -> Option<Rect> {
        let n = self.focus_pane();
        self.pane_table(n)?;
        Some(self.table_frame(n)?.scroll_cells())
    }

    /// 最後のレコードのフィールドの数(Ctrl+End の行き先)
    pub(crate) fn last_record_fields(&self, size: TableSize) -> usize {
        if size.records == 0 {
            return 1;
        }
        self.with_record_index(|i, format| {
            i.start(size.last_record() as u64)
                .and_then(|s| {
                    reppuu_csv::BufRecords::new(&self.editor.doc.buffer, format, s).next()
                })
                .map_or(1, |r| r.fields.len())
        })
    }

    // ---- 列幅 ----

    /// 元に戻す・やり直し(`c`)で次に当たる記録(まとめた操作なら、まとめた分すべて。当たる順)の印と、その向き
    /// (元に戻すなら true)。当てたあとに、記録 1 件ごとに、列幅を覚えている列の操作のものなら
    /// `TableDoc::step_widths` で列幅を戻す(`step_widths_for`)
    pub(crate) fn table_width_keys_for(&self, c: Command) -> Option<(bool, Vec<EditKey>)> {
        let undo = match c {
            Command::Undo => true,
            Command::Redo => false,
            _ => return None,
        };
        let keys: Vec<EditKey> = self
            .editor
            .history()
            .next_chain(undo)
            .into_iter()
            .filter_map(EditKey::of)
            .collect();
        (!keys.is_empty()).then_some((undo, keys))
    }

    /// `table_width_keys_for` の記録を、当たる順に 1 件ずつ見て、列幅を覚えているものなら列幅を戻す
    pub(crate) fn step_widths_for(&mut self, undo: bool, keys: &[EditKey]) {
        for key in keys {
            if self.table.width_step_matches(undo, *key) {
                self.table.step_widths(undo);
            }
        }
    }

    /// サンプルから列幅を再計算する(再読み込み・タイプ変更・形式変更のあと。サンプルがそろうのを待つ)
    pub(crate) fn table_widths_due(&mut self) {
        self.table.widths_due = true;
        // 読み方が替わる(判定し直した・指定した・タイプが替わった・文書を開き直した)と、列の番号の意味が変わり得るので、
        // 絞り込みは切にする
        self.table_filter_reset();
    }

    /// サンプルがそろっていれば、再計算が必要な列幅を算出する(描画前に呼ぶ)
    pub(crate) fn sync_table_state(&mut self) {
        if !self.any_table() || !self.table.widths_due || !self.sample_ready() {
            return;
        }
        let Some(gfx) = self.gfx.as_ref() else { return };
        let format = self.csv_format();
        let s = sample(&self.editor.doc.buffer);
        self.table.widths = column_widths_with(
            &s,
            format,
            gfx.columns.plain(),
            self.editor.doc.buffer.eol_mode(),
        );
        self.table.widths_due = false;
    }

    /// 列 `col` の幅を手で変える
    pub(crate) fn table_set_width(&mut self, col: usize, width: u32) {
        let width = width.clamp(*COLUMN_WIDTH_RANGE.start(), *COLUMN_WIDTH_RANGE.end());
        if self.table.widths.len() <= col {
            self.table
                .widths
                .resize(col + 1, TABLE_COLUMN_WIDTH_DEFAULT);
        }
        self.table.widths[col] = width;
        self.table.max_fields = self.table.max_fields.max(col + 1);
    }

    /// 文書を替えた。別の文書なら全ペインをテキストに戻して見出し固定も設定値に戻す。
    /// 同じファイルの再読み込みは表モードのまま現在セル・範囲・位置と見出し固定を残し(新しい本文を読み終えたら
    /// 大きさに収める)、列幅はサンプルから再計算する
    pub(crate) fn table_doc_replaced(&mut self, same_file: bool) {
        let header = if same_file {
            self.table.header
        } else {
            self.tview().csv_header
        };
        self.panes.tables = tables_after_replace(self.panes.tables, same_file);
        self.stop_filter_job();
        self.table.reset(header);
    }

    /// 今のタイプの設定が変わった: 見出しの固定を、そのタイプの設定に戻す
    pub(crate) fn table_type_changed(&mut self) {
        self.table.header = self.tview().csv_header;
        self.table_widths_due();
        self.table_clamp_all();
    }

    // ---- 切り替え ----

    /// 今のペインの表示を、テキストと表で切り替える
    pub(crate) fn toggle_table(&mut self) {
        if self.moving_other_pane() {
            return;
        }
        let n = self.panes.current;
        if self.panes.tables.get(n).copied().flatten().is_some() {
            self.leave_table(n);
        } else {
            self.enter_table(n);
        }
    }

    /// 本文の位置 `pos` にあるセル(レコードの番号, 列)。レコードの番号を引けないときは行の番号で見積もる
    fn cell_at_pos(&self, pos: usize) -> CellPos {
        let buf = &self.editor.doc.buffer;
        self.with_record_index(|i, format| cell_at(i, buf, format, pos))
    }

    /// セル `cell` のフィールドの始まりの本文の位置。空の行は本文の終わり。引けなければ None
    pub(crate) fn pos_of_cell(&self, cell: CellPos) -> Option<usize> {
        let buf = &self.editor.doc.buffer;
        self.with_record_index(|i, format| pos_of(i, buf, format, cell))
    }

    /// ペイン `n` を表にする。キャレットのある所のセルを今のセルにして見せる
    fn enter_table(&mut self, n: usize) {
        self.end_isearch();
        // 表のペインでは、複数カーソルは使えない
        self.stop_cursor_drag();
        self.editor.collapse_cursors();
        self.panes.tables[n] = Some(TableView::default());
        // 読み方を決め(色分けしない文書は、ここで判定する)、区切りの表を作る
        self.csv_detect_if_due();
        self.sync_csv_state();
        self.sync_table_state();
        let cell = self.cell_at_pos(self.editor.caret());
        let size = self.table_size();
        let frame = self.table_frame(n);
        let widths = self.table.widths.clone();
        if let (Some(v), Some(frame)) = (self.panes.tables[n].as_mut(), frame) {
            v.select_only(cell);
            reveal(&frame, &widths, v, size);
        }
        // 表ペインを再作成したら、条件があれば再適用する
        if self.table.filter.marks.is_none() {
            self.table_filter_reapply_quiet();
        }
        self.table_changed_all();
    }

    /// ペイン `n` をテキストに戻す。今のセルのフィールドの始まりにキャレットを置いて見せる
    fn leave_table(&mut self, n: usize) {
        let Some(v) = self.panes.tables[n].take() else {
            return;
        };
        if let Some(pos) = self.pos_of_cell(v.cur) {
            self.editor.set_caret_at(pos, false, false);
        }
        // 表ペインが無くなったら、絞り込みフラグは破棄する(有効/無効と条件は残す)
        if !self.any_table() {
            self.table_filter_panes_gone();
        }
        // 区切りの表は、表のペインが無くなり色分けも使わなければ捨てる
        self.sync_csv_state();
        self.ensure_caret_visible();
        self.table_changed_all();
    }

    /// 切り替え・見出しの固定のあとの後始末
    fn table_changed_all(&mut self) {
        self.reset_blink();
        self.relayout_panel();
        self.paint_all();
        self.sync_menu();
    }

    /// 見出し行の固定の入り切り(今の文書だけ)
    pub(crate) fn toggle_table_header(&mut self) {
        self.table.header = !self.table.header;
        // 見出し行固定が替わると先頭レコードを条件判定するかが変わるため、再適用する
        self.table_filter_reapply_quiet();
        self.table_clamp_all();
        self.paint_all();
        self.sync_menu();
    }

    /// 全ペインの表の状態を範囲に収める(書き換え・大きさの変化・見出しの固定のあと)
    pub(crate) fn table_clamp_all(&mut self) {
        // 読み込み中と、レコードの数え途中は、数がまだ見込みなので収めない(開き直しで残した位置を縮めないため)
        if !self.any_table() || self.editor.doc.is_loading() {
            return;
        }
        let size = self.table_size();
        if !size.exact {
            return;
        }
        for n in 0..PANES_MAX {
            let Some(frame) = self.table_frame(n) else {
                continue;
            };
            let Some(v) = self.panes.tables[n].as_mut() else {
                continue;
            };
            let cap =
                |c: CellPos| CellPos::new(c.row.min(size.last_row()), c.col.min(size.last_col()));
            v.cur = cap(v.cur);
            v.anchor = cap(v.anchor);
            v.top = clamp_top(&frame, size.records, v.top);
            v.left = clamp_left(v.left, size.cols);
        }
    }

    // ---- スクロール ----

    /// ペイン `n` の先頭のレコードと左端の列を動かす(`None` は動かさない)。範囲に収め、同期の相手も動かして描き直す
    pub(crate) fn table_scroll_to(&mut self, n: usize, top: Option<usize>, left: Option<usize>) {
        let Some(old) = self.pane_table(n) else {
            return;
        };
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return;
        };
        let mut new = old;
        if let Some(t) = top {
            new.top = clamp_top(&frame, size.records, t);
        }
        if let Some(l) = left {
            new.left = clamp_left(l, size.cols);
        }
        if new == old {
            return;
        }
        self.panes.tables[n] = Some(new);
        self.sync_table_scroll(n, &old, &new);
        self.table_repaint(n);
    }

    /// ペイン `n` を `rows` レコード・`cols` 列だけスクロールする
    pub(crate) fn table_scroll_by(&mut self, n: usize, rows: i64, cols: i64) {
        let Some(v) = self.pane_table(n) else { return };
        let top = (v.top as i64 + rows).max(0) as usize;
        let left = (v.left as i64 + cols).max(0) as usize;
        self.table_scroll_to(n, (rows != 0).then_some(top), (cols != 0).then_some(left));
    }

    /// スクロールの同期: 表のペイン同士だけ、縦はレコード・横は列をそろえる
    fn sync_table_scroll(&mut self, source: usize, old: &TableView, new: &TableView) {
        if !self.is_split() {
            return;
        }
        let partners = sync_partners(
            self.panes.split,
            source,
            old.top != new.top && self.prefs.sync_vscroll,
            old.left != new.left && self.prefs.sync_hscroll,
        );
        let mut moved = Vec::new();
        for (n, v, h) in partners {
            if let Some(t) = self.panes.tables[n].as_mut() {
                if v {
                    t.top = new.top;
                }
                if h {
                    t.left = new.left;
                }
                moved.push(n);
            }
        }
        if !moved.is_empty() {
            self.table_clamp_all();
            for n in moved {
                self.table_repaint(n);
            }
        }
    }

    /// ペイン `n` を描き直す(表のペインは、変わるたびにペインの全体を描き直す)
    pub(crate) fn table_repaint(&mut self, n: usize) {
        if let Some(geo) = self.pane_geometry(n) {
            self.paint(&[geo.pane_rect()]);
        }
    }

    /// 本文が書き換わったあと、表ペインの現在セルを本文キャレットから再計算する(書き換えでずれたセルを追う。
    /// 元に戻す・やり直しは変更箇所のセルになる)。セルが変わらなければ範囲などは維持する。
    /// 現在ペインは `cell_hint` があればそのセルを使う。現在ペインのセルが変わったら見える位置までスクロールする。
    /// `keep_all` のときは、どのペインも現在セルを再計算せずそのまま保つ
    pub(crate) fn table_resync_cells(&mut self, keep_all: bool) {
        if !self.any_table() {
            return;
        }
        let hint = self.table.cell_hint.take();
        for n in 0..PANES_MAX {
            let Some(mut v) = self.pane_table(n) else {
                continue;
            };
            let cell = match hint {
                _ if keep_all => v.cur,
                Some(h) if n == self.panes.current => h,
                _ => {
                    let caret = self.sel_of(n).sel.caret;
                    follow_cell(v.cur, self.pos_of_cell(v.cur), caret, || {
                        self.cell_at_pos(caret)
                    })
                }
            };
            if cell == v.cur {
                continue;
            }
            v.select_only(cell);
            self.panes.tables[n] = Some(v);
            if n == self.panes.current {
                let size = self.table_size();
                if let Some(frame) = self.table_frame(n)
                    && let Some(view) = self.panes.tables[n].as_mut()
                {
                    reveal(&frame, &self.table.widths, view, size);
                }
            }
        }
    }

    /// 今のセルを動かしたあとの後始末: 本文のキャレットを今のセルのフィールドの始まりに置き、ステータスバーと表を描き直す
    pub(crate) fn table_cell_moved(&mut self, n: usize) {
        if n == self.panes.current
            && let Some(v) = self.pane_table(n)
            && let Some(pos) = self.pos_of_cell(v.cur)
        {
            self.editor.set_caret_at(pos, false, false);
        }
        self.table_repaint(n);
        if let Some(geo) = self.pane_geometry(n) {
            self.paint(&[geo.status()]);
        }
        self.sync_menu();
    }

    /// 範囲を広げる・現在セルを動かす操作を現在のペインの表へ適用する。`f` が状態を更新し、
    /// そのあと現在セルが見えるようスクロールし、変化があれば再描画する
    pub(crate) fn table_edit_view(
        &mut self,
        reveal_cell: bool,
        f: impl FnOnce(&mut TableView, TableSize, &TableFrame, &[u32]),
    ) {
        let n = self.focus_pane();
        let Some(old) = self.pane_table(n) else {
            return;
        };
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return;
        };
        let widths = self.table.widths.clone();
        let mut v = old;
        f(&mut v, size, &frame, &widths);
        if reveal_cell {
            reveal(&frame, &widths, &mut v, size);
        }
        if v == old {
            return;
        }
        self.panes.tables[n] = Some(v);
        if (v.top, v.left) != (old.top, old.left) {
            self.sync_table_scroll(n, &old, &v);
        }
        if v.cur != old.cur {
            self.table_cell_moved(n);
        } else {
            self.table_repaint(n);
        }
    }

    /// 表全体を選択する(すべて選択コマンド)
    pub(crate) fn table_select_all(&mut self) {
        self.table_edit_view(false, |v, _, _, _| reppuu_view::select_all(v));
    }

    /// 範囲が複数のセルか(Esc で範囲を外すかの判断)
    pub(crate) fn table_has_range(&self) -> bool {
        let n = self.focus_pane();
        self.pane_table(n)
            .is_some_and(|v| v.span != SelSpan::Cells || v.anchor != v.cur)
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tablestate/tests.rs"]
mod tests;
