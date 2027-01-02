//! 文書全体の表示行数の索引表。折り返し有効時のみ使用する。
//!
//! 全行分の対応表は持たない。論理行を 128 行前後のブロックに区切り、ブロックごとの表示行数だけを持つ
//! (100MB・約 250 万行で約 2 万ブロック、1MB 未満)。未計算ブロックは既知ブロックの 1 行平均で見積もる。
//! 編集時は変更されたブロックのみ再構築する(各ブロックは番号 `id` を持ち、バックグラウンド結果はこの番号で適用する。
//! 未編集ブロックの結果は編集中も破棄しない)。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use reppuu_core::{
    CURRENT_RULES, ColumnMetric, LineChange, LongWrap, RowLayout, TextBuffer, WrapRules, WrapSpec,
    count_rows_with, extend_long_wrap_with,
};

/// ブロックの行数の目安
pub const BLOCK_LINES: usize = 128;
/// 編集後に UI スレッド上で同期的に再計算してよい行数の上限(3 ブロック分)
const RECOUNT_NOW_LINES: usize = BLOCK_LINES * 3;
/// バックグラウンド再計算の結果に折り返し情報を保持する長い行の最小区間数(メモリ節約のため)
const WRAP_KEEP_SEGS: usize = 16;

/// 数えた結果(行・表示行の数の見込み)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub value: u64,
    /// 手前の未計算のブロックが無く、正確か
    pub exact: bool,
}

/// バックグラウンド再計算の 1 ジョブ(1 ブロック)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work {
    pub id: u64,
    pub first_line: usize,
    pub lines: usize,
}

/// ブロックを数えた結果。`wraps` は、区間の多い長い行の、完成した折り返しの情報(行頭の位置, 番号, 情報)
pub struct BlockCount {
    pub rows: u64,
    pub wraps: Vec<(usize, u64, Arc<LongWrap>)>,
}

/// 論理行 `first` から `lines` 行の表示行数を数える。`stop` が true を返したら None(中断)。
/// UI スレッドでもバックグラウンドスレッドでも使用する
pub fn count_block(
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    spec: WrapSpec,
    first: usize,
    lines: usize,
    stop: &dyn Fn() -> bool,
) -> Option<BlockCount> {
    count_block_with(buf, metric, spec, &CURRENT_RULES, first, lines, stop)
}

/// `count_block` の折り返しルール指定版
pub fn count_block_with(
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    spec: WrapSpec,
    rules: &WrapRules,
    first: usize,
    lines: usize,
    stop: &dyn Fn() -> bool,
) -> Option<BlockCount> {
    let Some(w) = spec.width() else {
        return Some(BlockCount {
            rows: lines as u64,
            wraps: Vec::new(),
        });
    };
    let mut rows = 0u64;
    let mut wraps = Vec::new();
    let line_count = buf.len_lines();
    for (i, line) in buf
        .lines_from(first, lines, usize::MAX)
        .into_iter()
        .enumerate()
    {
        if stop() {
            return None;
        }
        if line.long
            && let Some(ll) = buf.long_line(line.start)
        {
            let lw =
                extend_long_wrap_with(buf, ll, metric, w, rules, ll.wrap(), ll.seg_count(), stop);
            let n = lw.total_rows()?;
            rows += u64::from(n);
            let stored = ll
                .wrap()
                .is_some_and(|x| x.width == w && x.rules == *rules && x.is_complete());
            if ll.seg_count() >= WRAP_KEEP_SEGS && !stored {
                wraps.push((ll.start(), ll.serial(), lw));
            }
        } else {
            // 改行があるか: 次にも行があるか
            let has_eol = first + i + 1 < line_count;
            rows += u64::from(count_rows_with(&line.text, spec, metric, rules, has_eol));
        }
    }
    Some(BlockCount { rows, wraps })
}

#[derive(Clone, Copy, Debug)]
struct Block {
    id: u64,
    lines: usize,
    /// 数えた表示行の数。未計算なら None
    rows: Option<u64>,
}

/// 未計算のブロック内にある長い行の、表示行数の見込み(縦スクロールバーの範囲のため。ブロックの番号で持つ)
#[derive(Clone, Copy, Debug, Default)]
struct LongEst {
    /// ブロックの先頭の行からの相対で、ここより前の長い行は見積もり済み
    done_rel: usize,
    /// 見積もった長い行の数
    n: u32,
    /// その表示行の数の合計
    rows: u64,
}

/// 前置き和の 1 つ分: (行数, 表示行の数の見込み, 未計算のブロックが手前に無いか)
type PrefixEntry = (usize, u64, bool);

/// 各ブロックの手前までの前置き和。末尾に全体の番兵を付ける
type Prefix = Vec<PrefixEntry>;

/// 文書全体の表示行の数の表
#[derive(Debug)]
pub struct RowIndex {
    epoch: u64,
    spec: WrapSpec,
    /// 表示行を数えるときの折り返しの決まり
    rules: WrapRules,
    blocks: Vec<Block>,
    next_id: u64,
    lines_total: usize,
    /// 問い合わせごとの再計算を避けるための累積和キャッシュ(読み取りメソッドからも更新するため内部可変)
    prefix: RefCell<Prefix>,
    prefix_dirty: Cell<bool>,
    /// 既知のブロックの合計 (行数, 表示行の数)
    known_lines: u64,
    known_rows: u64,
    /// 未計算のブロックの長い行の見込み(ブロックの番号 → 見込み)。長い行が少ない文書だけが使う
    long_est: HashMap<u64, LongEst>,
}

impl Default for RowIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl RowIndex {
    pub fn new() -> Self {
        Self {
            epoch: 0,
            spec: WrapSpec::OFF,
            rules: WrapRules::CURRENT,
            blocks: Vec::new(),
            next_id: 1,
            lines_total: 0,
            prefix: RefCell::new(Vec::new()),
            prefix_dirty: Cell::new(true),
            known_lines: 0,
            known_rows: 0,
            long_est: HashMap::new(),
        }
    }

    /// 未計算のブロック `b` の、表示行の数の見込み。長い行は見積もった数、ほかの行は平均
    fn block_est(&self, b: &Block, avg: f64) -> f64 {
        match self.long_est.get(&b.id) {
            Some(e) => b.lines.saturating_sub(e.n as usize) as f64 * avg + e.rows as f64,
            None => b.lines as f64 * avg,
        }
    }

    /// 未計算のブロックの中の長い行 `long_lines`(行番号。小さい順)の表示行の数を、`layout` で見積もって覚える。
    /// 縦スクロールバーの範囲が、数え終わる前でも長い行の中で動くようにするため。見積もるのは 1 回に `budget` 行まで
    /// (`layout.rows_in_line` は保存された情報の近くだけを歩く)。見積もり済みの行は飛ばす
    pub fn note_long_lines(&mut self, layout: &RowLayout, long_lines: &[usize], mut budget: usize) {
        if !self.spec.is_on() || self.blocks.is_empty() {
            return;
        }
        self.rebuild_prefix();
        let mut changed = false;
        for &line in long_lines {
            if line >= self.lines_total {
                break;
            }
            let (bi, first) = {
                let prefix = self.prefix.borrow();
                let bi = self.block_of_line(&prefix, line);
                (bi, prefix[bi].0)
            };
            let b = self.blocks[bi];
            let rel = line - first;
            let e = self.long_est.get(&b.id).copied().unwrap_or_default();
            if b.rows.is_some() || rel < e.done_rel {
                continue;
            }
            if budget == 0 {
                break;
            }
            budget -= 1;
            let rows = u64::from(layout.rows_in_line(line));
            self.long_est.insert(
                b.id,
                LongEst {
                    done_rel: rel + 1,
                    n: e.n + 1,
                    rows: e.rows + rows,
                },
            );
            changed = true;
        }
        if changed {
            self.prefix_dirty.set(true);
        }
    }

    /// バックグラウンド結果が現在の表に対応するか判定する世代番号(古い結果を破棄するため)
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn spec(&self) -> WrapSpec {
        self.spec
    }

    /// 表示行を数えている折り返しの決まり
    pub fn rules(&self) -> &WrapRules {
        &self.rules
    }

    fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn unknown_blocks(&mut self, mut lines: usize, out: &mut Vec<Block>) {
        while lines > 0 {
            let n = lines.min(BLOCK_LINES);
            let id = self.new_id();
            out.push(Block {
                id,
                lines: n,
                rows: None,
            });
            lines -= n;
        }
    }

    /// 折り返し桁・タブ幅・フォント・あいまい幅が変わった、または全体を作り直した。すべて未計算にして番号を進める
    /// (折り返しの決まりは、今と同じ決まりにする)
    pub fn reset(&mut self, spec: WrapSpec, total_lines: usize) {
        self.reset_with(spec, WrapRules::CURRENT, total_lines);
    }

    /// `reset` の、折り返しの決まり付きの版(決まりが変わったときも、桁が変わったときと同じく作り直す)
    pub fn reset_with(&mut self, spec: WrapSpec, rules: WrapRules, total_lines: usize) {
        self.epoch += 1;
        self.spec = spec;
        self.rules = rules;
        self.lines_total = total_lines;
        self.long_est.clear();
        let mut blocks = Vec::new();
        // 折り返さないときは表を持たない(行数がそのまま表示行の数)
        if spec.is_on() {
            self.unknown_blocks(total_lines, &mut blocks);
        }
        self.blocks = blocks;
        self.changed();
    }

    /// ブロック変更時のフラグ設定(累積和と既知合計を再計算対象にする)
    fn changed(&mut self) {
        self.prefix_dirty.set(true);
        let (mut l, mut r) = (0u64, 0u64);
        for b in &self.blocks {
            if let Some(rows) = b.rows {
                l += b.lines as u64;
                r += rows;
            }
        }
        self.known_lines = l;
        self.known_rows = r;
    }

    /// 読み込みで本文が伸びた。最後のブロックは最後の行が伸びている途中なので、いつも作り直し(未計算に戻し)、
    /// 行が増えていれば増えた分を未計算で足す
    pub fn grow_to(&mut self, total_lines: usize) {
        if !self.spec.is_on() {
            self.lines_total = total_lines;
            return;
        }
        if total_lines < self.lines_total {
            return;
        }
        if let Some(last) = self.blocks.pop() {
            self.lines_total -= last.lines;
            self.long_est.remove(&last.id);
        }
        let mut blocks = std::mem::take(&mut self.blocks);
        self.unknown_blocks(total_lines - self.lines_total, &mut blocks);
        self.blocks = blocks;
        self.lines_total = total_lines;
        self.changed();
    }

    pub fn total_lines(&self) -> usize {
        self.lines_total
    }

    /// 未計算のブロックがあるか
    pub fn has_pending(&self) -> bool {
        self.blocks.iter().any(|b| b.rows.is_none())
    }

    /// 未計算のブロックを文書の順に最大 `max` 個
    pub fn pending_work(&self, max: usize) -> Vec<Work> {
        self.rebuild_prefix();
        let prefix = self.prefix.borrow();
        let mut out = Vec::new();
        for (i, b) in self.blocks.iter().enumerate() {
            if b.rows.is_none() {
                out.push(Work {
                    id: b.id,
                    first_line: prefix[i].0,
                    lines: b.lines,
                });
                if out.len() >= max {
                    break;
                }
            }
        }
        out
    }

    /// バックグラウンド結果を適用する。世代番号不一致・ブロック不在・計算済みの場合は適用しない(false)。
    /// `hint` は前回適用位置の次(順次適用時の探索コスト削減用)
    pub fn apply_result(&mut self, epoch: u64, id: u64, rows: u64, hint: &mut usize) -> bool {
        if epoch != self.epoch {
            return false;
        }
        let at = if self.blocks.get(*hint).is_some_and(|b| b.id == id) {
            Some(*hint)
        } else {
            self.blocks.iter().position(|b| b.id == id)
        };
        let Some(i) = at else { return false };
        *hint = i + 1;
        let b = &mut self.blocks[i];
        if b.rows.is_some() {
            return false;
        }
        b.rows = Some(rows);
        self.long_est.remove(&b.id);
        self.known_lines += b.lines as u64;
        self.known_rows += rows;
        self.prefix_dirty.set(true);
        true
    }

    /// 既知のブロックの、1行あたりの表示行の数の平均(未計算の見込みに使う。まだ無ければ 1)
    fn average(&self) -> f64 {
        if self.known_lines == 0 {
            1.0
        } else {
            (self.known_rows as f64 / self.known_lines as f64).max(1.0)
        }
    }

    fn rebuild_prefix(&self) {
        if !self.prefix_dirty.get() {
            return;
        }
        let avg = self.average();
        let (mut lines, mut rows, mut exact) = (0usize, 0f64, true);
        let mut prefix = self.prefix.borrow_mut();
        prefix.clear();
        prefix.reserve(self.blocks.len() + 1);
        for b in &self.blocks {
            prefix.push((lines, rows.round() as u64, exact));
            lines += b.lines;
            if let Some(r) = b.rows {
                rows += r as f64;
            } else {
                rows += self.block_est(b, avg);
                exact = false;
            }
        }
        // 末尾の番兵(全体)
        prefix.push((lines, rows.round() as u64, exact));
        self.prefix_dirty.set(false);
    }

    /// 全体の表示行の数
    pub fn total_rows(&self) -> Estimate {
        self.rebuild_prefix();
        let (_, rows, exact) = self.prefix.borrow().last().copied().unwrap_or((0, 0, true));
        Estimate {
            value: rows.max(1),
            exact,
        }
    }

    /// 行 `line` を含むブロックの番号(`prefix` は作ってあること)
    fn block_of_line(&self, prefix: &Prefix, line: usize) -> usize {
        let n = self.blocks.len();
        prefix[..n]
            .partition_point(|&(l, _, _)| l <= line)
            .saturating_sub(1)
    }

    /// 行 `line` の最初の表示行について、文書の先頭からの通し番号(0から)。ブロック内の行は `layout` で数える
    pub fn row_of_line(&self, line: usize, layout: &RowLayout) -> Estimate {
        self.rebuild_prefix();
        let avg = self.average();
        let prefix = self.prefix.borrow();
        let line = line.min(self.lines_total.saturating_sub(1));
        if self.blocks.is_empty() {
            return Estimate {
                value: 0,
                exact: true,
            };
        }
        let b = self.block_of_line(&prefix, line);
        let block = self.blocks[b];
        let (first, base, exact) = prefix[b];
        let within = if block.rows.is_some() {
            (first..line)
                .map(|l| u64::from(layout.rows_in_line(l)))
                .sum::<u64>()
        } else {
            // 未計算: ブロックの 1 行あたりの見込みで(長い行の見込みを含む)
            let per = self.block_est(&block, avg) / block.lines.max(1) as f64;
            (((line - first) as f64) * per).round() as u64
        };
        Estimate {
            value: base + within,
            exact: exact && block.rows.is_some(),
        }
    }

    /// 通し番号 `row` の表示行がある論理行と、正確か。未計算のブロックの中は見込み
    pub fn locate_row(&self, row: u64, layout: &RowLayout) -> (usize, bool) {
        self.rebuild_prefix();
        if self.blocks.is_empty() {
            return (0, true);
        }
        let avg = self.average();
        let prefix = self.prefix.borrow();
        // row を超えない最後のブロック
        let n = self.blocks.len();
        let b = prefix[..n]
            .partition_point(|&(_, r, _)| r <= row)
            .saturating_sub(1);
        let block = self.blocks[b];
        let (first, base, exact) = prefix[b];
        let rest = row.saturating_sub(base);
        if block.rows.is_some() {
            let mut acc = 0u64;
            for l in first..first + block.lines {
                let n = u64::from(layout.rows_in_line(l));
                if rest < acc + n {
                    return (l, exact);
                }
                acc += n;
            }
            (first + block.lines - 1, exact)
        } else {
            let per = self.block_est(&block, avg) / block.lines.max(1) as f64;
            let l = first + ((rest as f64 / per) as usize).min(block.lines - 1);
            (l, false)
        }
    }

    /// 編集で論理行が変わった。触ったブロックだけを作り直す。
    /// つないだブロックは 128 行前後ずつに分け直す。行が少なく長い行を含まなければ、その場で数える。
    /// `layout` は編集のあとの本文。戻りは、**画面の下の表示行の位置がずれるかもしれないか**
    /// (論理行の数が変わった、触った行の表示行の数が変わった、または判断できない)。
    /// false なら、触った論理行の中だけが変わった(同じ数の論理行・同じ数の表示行)
    pub fn apply_change(&mut self, change: LineChange, layout: &RowLayout) -> bool {
        if !self.spec.is_on() {
            self.lines_total = layout.buf.len_lines();
            return false;
        }
        match change {
            LineChange::None => false,
            LineChange::All => {
                let (spec, rules) = (self.spec, self.rules.clone());
                self.reset_with(spec, rules, layout.buf.len_lines());
                true
            }
            LineChange::Span { first, old, new } => self.apply_span(first, old, new, layout),
        }
    }

    fn apply_span(&mut self, first: usize, old: usize, new: usize, layout: &RowLayout) -> bool {
        self.rebuild_prefix();
        let new_total = (self.lines_total + new).saturating_sub(old);
        if self.blocks.is_empty() || first >= self.lines_total {
            // 表の外(読み込みの途中など)は、全体の行数に合わせて足りない分を未計算で足す
            self.grow_to(new_total.max(layout.buf.len_lines()));
            return true;
        }
        let (lo, hi, start_line) = {
            let prefix = self.prefix.borrow();
            let end_line = (first + old).min(self.lines_total);
            let lo = self.block_of_line(&prefix, first);
            let hi = self.block_of_line(&prefix, end_line.saturating_sub(1).max(first));
            (lo, hi, prefix[lo].0)
        };
        let merged_lines: usize = self.blocks[lo..=hi].iter().map(|b| b.lines).sum();
        let lines = (merged_lines + new).saturating_sub(old);
        // 128 行前後ずつに分ける(行が無くなったら、ブロックも無くす)
        let mut pieces = Vec::new();
        if lines > 0 {
            let count = lines.div_ceil(BLOCK_LINES);
            let (base, extra) = (lines / count, lines % count);
            for i in 0..count {
                let n = base + usize::from(i < extra);
                let id = self.new_id();
                pieces.push(Block {
                    id,
                    lines: n,
                    rows: None,
                });
            }
        }
        // その場で数える(行が少なく、長い行を含まないとき)
        if lines <= RECOUNT_NOW_LINES
            && !(start_line..start_line + lines).any(|l| layout.is_long_line(l))
        {
            let mut at = start_line;
            for p in &mut pieces {
                if let Some(c) = count_block_with(
                    layout.buf,
                    layout.metric,
                    layout.spec,
                    &self.rules,
                    at,
                    p.lines,
                    &|| false,
                ) {
                    p.rows = Some(c.rows);
                }
                at += p.lines;
            }
        }
        for b in &self.blocks[lo..=hi] {
            self.long_est.remove(&b.id);
        }
        // 触ったブロックの表示行の数が、編集の前後で同じか。論理行の数が変わらず、前も後も数えてあるときだけ
        // 同じと言う。ブロックより下の表示行の位置は動かない。範囲(キー入力では、書き換えた行の前後 1 行ずつを含む)の
        // 中で行ごとの内訳が変わることはあるので、呼び出し側は範囲の行を描き直す
        let old_rows: Option<u64> = self.blocks[lo..=hi].iter().map(|b| b.rows).sum();
        let new_rows: Option<u64> = pieces.iter().map(|p| p.rows).sum();
        let same_rows = old == new && old_rows.is_some() && old_rows == new_rows;
        self.blocks.splice(lo..=hi, pieces);
        self.lines_total = new_total;
        self.changed();
        // 本文の行数と合わなくなっていたら(想定外の経路)、作り直す
        if self.lines_total != layout.buf.len_lines() {
            let (spec, rules) = (self.spec, self.rules.clone());
            self.reset_with(spec, rules, layout.buf.len_lines());
            return true;
        }
        !same_rows
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/rowindex/tests.rs"]
mod tests;
