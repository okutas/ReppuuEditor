//! 本文が書き換わったときの、絞り込みの可視フラグの更新処理。
//!
//! 表操作の書き換えは、操作ごとの固定パッチ(`MarksPatch`)で更新し、条件再判定は行わない
//! (編集・追加したレコードは条件に合わなくても表示する)。
//! その他の書き換え(テキストペインでの編集・置換・元に戻す・やり直しなど)は、変更範囲にかかるレコードだけを
//! 新しい本文で再判定して差し替える。範囲より前のフラグはそのまま、後ろのフラグは番号をずらして保持する。
//! 更新できない・負荷が高い場合は、フラグを破棄して全表示し、再適用する。
//!
//! 書き換え前の本文は事前にスナップショット(`TableFilter::before`)へ退避し、書き換え後に
//! 変更前後のチャンクを比較して変更範囲を求める(書き換え入口の種類には依存しない)。
//! 範囲先頭レコードの番号とパース状態は、書き換え前の区切り表から引く
//! (区切り表を書き換えに合わせて更新する前に計画を立てる)。

use std::ops::Range;
use std::sync::Arc;

use reppuu_core::TextBuffer;
use reppuu_csv::{
    BufRecords, ColumnFilter, CsvScanner, CsvState, EditSpan, Format, Quote, RecordIndex,
    Visibility, edit_span, record_matches, state_at,
};
use reppuu_syntax::TextSource;

use crate::app::Win;
use crate::highlight::BufSource;

/// 変更範囲を再判定する本文サイズの上限(バイト)
const REGION_LIMIT: usize = 64 * 1024;

/// フラグ差し替え 1 件: レコード番号 `at` から `remove` 個を除き、そこへ可視フラグ true を `add` 個挿入する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PatchRange {
    pub at: usize,
    pub remove: usize,
    pub add: usize,
}

/// 表操作の書き換えが可視フラグに適用する固定パッチ(書き換え前のレコード番号の昇順)。既定値は変更なし
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MarksPatch(Vec<PatchRange>);

impl MarksPatch {
    /// レコードを `at` に `count` 個追加する(追加分は表示)
    pub(crate) fn insert(at: usize, count: usize) -> Self {
        Self::from_ranges(vec![PatchRange {
            at,
            remove: 0,
            add: count,
        }])
    }

    /// 差し替えの並びから作る(変更のない項目は破棄する)
    pub(crate) fn from_ranges(ranges: Vec<PatchRange>) -> Self {
        Self(
            ranges
                .into_iter()
                .filter(|r| r.remove > 0 || r.add > 0)
                .collect(),
        )
    }

    /// 後ろの差し替えから順に、(差し替える範囲, 入れる印)にする(前の番号が変わらないように)
    fn edits_back_to_front(&self) -> Vec<(Range<usize>, Vec<bool>)> {
        self.0
            .iter()
            .rev()
            .map(|r| (r.at..r.at + r.remove, vec![true; r.add]))
            .collect()
    }
}

/// 書き換えに対する可視フラグの更新方針
#[derive(Debug)]
pub(crate) enum MarksPlan {
    /// 更新しない(フラグ無し・本文変更なし)
    None,
    /// フラグを破棄して再適用する
    Reapply,
    /// 表操作による固定パッチ
    Patch(MarksPatch),
    /// 変更範囲にかかるレコードを新しい本文で再判定する
    Region {
        /// 変更範囲の先頭を含むレコード番号
        first: usize,
        /// 末尾改行の後ろへ追記した場合(番号 `first` がレコード数と等しかった)のみ、その開始位置。
        /// それ以外は更新後の区切り表から引く(前の本文で引いた位置は CR と LF が 1 つの改行になるとずれる)
        tail_start: Option<usize>,
        span: EditSpan,
    },
}

/// 書き換える前と後の本文で、チャンクを共有していない範囲 (始まり, 前の終わり, 後の終わり)。
/// 範囲が小さければ、同じ文字を前後から取り除く。同じなら None
fn changed_span(old: &TextBuffer, new: &TextBuffer) -> Option<(usize, usize, usize)> {
    let oc: Vec<_> = old.chunks().collect();
    let nc: Vec<_> = new.chunks().collect();
    let mut head = 0;
    while head < oc.len() && head < nc.len() && Arc::ptr_eq(oc[head], nc[head]) {
        head += 1;
    }
    let mut tail = 0;
    while tail < oc.len() - head
        && tail < nc.len() - head
        && Arc::ptr_eq(oc[oc.len() - 1 - tail], nc[nc.len() - 1 - tail])
    {
        tail += 1;
    }
    if head == oc.len() && head == nc.len() {
        return None;
    }
    let start = old.chunk_start(head).unwrap_or_else(|| old.len_bytes());
    let end_of = |buf: &TextBuffer, count: usize| {
        if tail == 0 {
            buf.len_bytes()
        } else {
            buf.chunk_start(count - tail)
                .unwrap_or_else(|| buf.len_bytes())
        }
    };
    let (old_end, new_end) = (end_of(old, oc.len()), end_of(new, nc.len()));
    if old_end - start > REGION_LIMIT || new_end - start > REGION_LIMIT {
        return Some((start, old_end, new_end));
    }
    let (a, b) = (old.slice(start..old_end), new.slice(start..new_end));
    let mut p = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while !a.is_char_boundary(p) {
        p -= 1;
    }
    let mut q = a.as_bytes()[p..]
        .iter()
        .rev()
        .zip(b.as_bytes()[p..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    while !a.is_char_boundary(a.len() - q) {
        q -= 1;
    }
    if p == a.len() && p == b.len() {
        return None;
    }
    Some((start + p, start + a.len() - q, start + b.len() - q))
}

/// 本文 `buf` の位置 `from` 以降を先頭 0 として読めるようにするアダプタ
struct FromSource<'a> {
    buf: &'a TextBuffer,
    from: usize,
}

impl TextSource for FromSource<'_> {
    fn len(&self) -> usize {
        self.buf.len_bytes() - self.from
    }

    fn read(&self, from: usize, to: usize) -> String {
        self.buf.slice(self.from + from..self.from + to)
    }

    fn align_down(&self, pos: usize) -> usize {
        self.buf.align_down(self.from + pos) - self.from
    }
}

/// 書き換え前本文 `before`・書き換え後本文 `new`・書き換え前の区切り表 `old_index` から、
/// 変更範囲にかかるレコードを再判定する計画を立てる(`Patch` は表操作の固定パッチなのでここでは作らない)。
/// 範囲先頭レコードの番号とパース状態を `old_index` から引き、`edit_span` で前後のレコード数を求める。
/// 本文が変わっていなければ `None`。判定不能または対象範囲が大きすぎる場合は `Reapply`
pub(crate) fn plan_marks_edit(
    before: &TextBuffer,
    new: &TextBuffer,
    old_index: &RecordIndex,
    format: Format,
) -> MarksPlan {
    let Some((mut s, old_end, new_end)) = changed_span(before, new) else {
        return MarksPlan::None;
    };
    if old_end - s > REGION_LIMIT || new_end - s > REGION_LIMIT {
        return MarksPlan::Reapply;
    }
    // 範囲の始まりが CR と LF の間なら、CR の前から
    if s > 0 && before.byte_at(s - 1) == Some(b'\r') && before.byte_at(s) == Some(b'\n') {
        s -= 1;
    }
    let Some(first) = old_index.of(s) else {
        return MarksPlan::Reapply;
    };
    let total = old_index.count().value;
    let (start, at_end) = match old_index.start(first) {
        Some(p) => (p, false),
        // 末尾の改行の後ろ(空の行)に書き足した
        None if first == total && s == before.len_bytes() => (s, true),
        None => return MarksPlan::Reapply,
    };
    // 範囲先頭でのパース状態
    let state = match old_index {
        RecordIndex::Table {
            table,
            scanner,
            src,
        } => state_at(table, scanner, *src, s),
        // 囲み文字なし: レコードは行。行頭から範囲先頭までを読んで求める
        RecordIndex::Lines(_) => {
            if s - start > REGION_LIMIT {
                return MarksPlan::Reapply;
            }
            let mut state = CsvState::default();
            CsvScanner::new(format).advance_records(&mut state, &before.slice(start..s), u32::MAX);
            state
        }
    };
    let after_cr = s > 0 && before.byte_at(s - 1) == Some(b'\r');
    let tail = FromSource {
        buf: new,
        from: new_end,
    };
    let Some(span) = edit_span(
        format,
        state,
        after_cr,
        &before.slice(s..old_end),
        &new.slice(s..new_end),
        &tail,
        true,
    ) else {
        return MarksPlan::Reapply;
    };
    // 再判定するレコードの本文が大きすぎる場合は再適用する
    if new_end + span.tail_sync - start > REGION_LIMIT {
        return MarksPlan::Reapply;
    }
    MarksPlan::Region {
        first: first as usize,
        tail_start: at_end.then_some(start),
        span,
    }
}

/// 計画 `plan` に従い、現在の可視フラグ `marks` を更新後の本文 `new` と区切り表索引 `new_index` に合わせて補正する。
/// 補正できない場合(`Reapply`、番号の不整合、確定済みレコード数との不一致)は None を返す
/// (呼び出し側でフラグを破棄して再適用する)。`Region` では更新後本文の `first` 番レコード開始位置を
/// `new_index` から引き(引けなければ末尾追記位置を使用)、そこから読んだレコードだけを `filters` で再判定する。
/// `keep_first` が true の場合は先頭レコードを常に表示する
pub(crate) fn apply_marks_plan(
    marks: &Visibility,
    plan: &MarksPlan,
    new: &TextBuffer,
    new_index: &RecordIndex,
    format: Format,
    filters: &[ColumnFilter],
    keep_first: bool,
) -> Option<Visibility> {
    // 先頭の前にレコードを追加したとき、先頭でなくなったレコード(常時表示フラグのまま)を再判定する: (番号, フラグ)
    let mut reeval: Option<(usize, bool)> = None;
    let edits: Vec<(Range<usize>, Vec<bool>)> = match plan {
        MarksPlan::None => return Some(marks.clone()),
        MarksPlan::Reapply => return None,
        MarksPlan::Patch(patch) => patch.edits_back_to_front(),
        MarksPlan::Region {
            first,
            tail_start,
            span,
        } => {
            let start = new_index.start(*first as u64).or(*tail_start)?;
            let flags: Vec<bool> = BufRecords::new(new, format, start)
                .take(span.new_records as usize)
                .enumerate()
                .map(|(k, rec)| {
                    (keep_first && first + k == 0) || record_matches(filters, new, format, &rec)
                })
                .collect();
            if flags.len() != span.new_records as usize {
                return None;
            }
            if keep_first && *first == 0 && span.old_records == 0 && span.new_records > 0 {
                let old_head = span.new_records as usize;
                if let Some(rec) = new_index
                    .start(old_head as u64)
                    .and_then(|s| BufRecords::new(new, format, s).next())
                {
                    reeval = Some((old_head, record_matches(filters, new, format, &rec)));
                }
            }
            vec![(*first..first + span.old_records as usize, flags)]
        }
    };
    let mut fixed = marks.clone();
    for (range, flags) in &edits {
        if range.end > fixed.record_count() {
            return None;
        }
        fixed.replace(range.clone(), flags);
    }
    if let Some((record, visible)) = reeval {
        fixed.set(record, visible);
    }
    // 見出し行を固定しているときは、直したあとも先頭のレコードを見せる
    if keep_first && fixed.record_count() > 0 {
        fixed.set(0, true);
    }
    let count = new_index.count();
    if count.exact && fixed.record_count() as u64 != count.value {
        return None;
    }
    Some(fixed)
}

impl Win {
    /// 書き換え前に呼ぶ: 絞り込みフラグがあれば、変更前本文のスナップショットを退避する(チャンク共有のため低コスト)
    pub(crate) fn filter_note_before(&mut self) {
        self.table.filter.before = self
            .table
            .filter
            .marks
            .is_some()
            .then(|| self.editor.doc.buffer.clone());
    }

    /// 書き換え後、区切り表を更新する前に呼ぶ: 可視フラグの更新方針を決める
    pub(crate) fn filter_plan_edit(&mut self) -> MarksPlan {
        if self.table.filter.marks.is_none() {
            self.table.filter.before = None;
            self.table.filter.patch = None;
            return MarksPlan::None;
        }
        if let Some(patch) = self.table.filter.patch.take() {
            self.table.filter.before = None;
            return MarksPlan::Patch(patch);
        }
        let Some(before) = self.table.filter.before.take() else {
            return MarksPlan::Reapply;
        };
        let format = self.csv_format();
        // 書き換え前のレコード索引: 囲み文字ありは区切り表から、なしは行から
        let src = BufSource(&before);
        let table = self
            .csv_marks
            .as_ref()
            .filter(|m| m.scanner == CsvScanner::new(format));
        let index = match (format.quote, table) {
            (Quote::None, _) => RecordIndex::Lines(&before),
            (_, Some(m)) => RecordIndex::Table {
                table: &m.table,
                scanner: &m.scanner,
                src: &src,
            },
            (_, None) => return MarksPlan::Reapply,
        };
        plan_marks_edit(&before, &self.editor.doc.buffer, &index, format)
    }

    /// 書き換え後、区切り表を更新した後に呼ぶ: 決定した方針でフラグを更新する。更新できなければ
    /// フラグを破棄し(選択セルを全表示時の行へ移し)、再適用する
    pub(crate) fn filter_finish_edit(&mut self, plan: MarksPlan) {
        if matches!(plan, MarksPlan::None) {
            return;
        }
        let Some(marks) = self.table.filter.marks.clone() else {
            return;
        };
        let (new_buf, format) = (&self.editor.doc.buffer, self.csv_format());
        let (filters, keep_first) = (&self.table.filter.filters, self.table.header);
        let fixed = self.with_record_index(|i, _| {
            apply_marks_plan(&marks, &plan, new_buf, i.raw(), format, filters, keep_first)
        });
        match fixed {
            Some(v) => self.table.filter.marks = Some(Arc::new(v)),
            None => {
                // 完了まで全レコードを表示して再適用する
                self.table_filter_drop_marks();
                self.table_filter_reapply_quiet();
            }
        }
    }

    /// 本文位置で動く機能が非表示レコードを選択セルにする場合、そのレコードを表示状態にする
    /// (条件に合わなくても表示。再適用すると条件どおりになる)。他ペインの現在セルは同一レコードのまま行を合わせる
    pub(crate) fn reveal_caret_record(&mut self) {
        let Some(marks) = self.table.filter.marks.clone() else {
            return;
        };
        let caret = self.editor.caret();
        let Some(record) = self
            .with_record_index(|i, _| i.raw().of(caret))
            .map(|r| r as usize)
        else {
            return;
        };
        if marks.is_visible(record) || record >= marks.record_count() {
            return;
        }
        let mut arc = marks.clone();
        Arc::make_mut(&mut arc).set(record, true);
        self.table.filter.marks = Some(arc);
        let current = self.panes.current;
        let new = self.table.filter.marks.clone();
        for n in 0..crate::split::PANES_MAX {
            if n == current {
                continue;
            }
            let Some(mut v) = self.pane_table(n) else {
                continue;
            };
            let rec = crate::tablerows::record_of_row(Some(&marks), v.cur.row);
            let row = crate::tablerows::row_of_record(new.as_deref(), rec);
            v.select_only(reppuu_view::CellPos::new(row, v.cur.col));
            let top = crate::tablerows::record_of_row(Some(&marks), v.top);
            v.top = crate::tablerows::row_of_record(new.as_deref(), top);
            self.panes.tables[n] = Some(v);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tablemarks/tests.rs"]
mod tests;
