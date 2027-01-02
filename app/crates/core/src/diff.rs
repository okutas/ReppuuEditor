//! 2 つの本文の行単位の差分算出(純粋関数。バックグラウンドスレッドで実行可能)。
//!
//! 本文のチャンクから行を切り出し(長い行も分割しない)、オプションに従って正規化し、内容ごとに ID を割り当てて
//! ID 列同士を比較する。前後の共通行を除き、両方に 1 回だけ現れる行(アンカー行)で区間に分割し、
//! 各区間で最短の追加・削除列を求める。区間の計算コスト(区間行数 × 探索深さ)が上限を超えた場合は、
//! その区間を 1 つのハンク(変更)にまとめる。
//!
//! 改行コードの違いと、最後の改行の有無は差分にしない。最後の改行の後ろにある空行は数えない。

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::buffer::TextBuffer;
use crate::columns::ColumnMetric;
use crate::eol::find_eol_with;
use crate::textops::{is_blank, tabs_to_spaces};

/// 区間の手間の上限の既定
pub const DEFAULT_DIFF_BUDGET: u64 = 200_000_000;

/// 中止された
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Canceled;

/// 比べ方のオプション
#[derive(Clone)]
pub struct DiffOptions {
    /// 大文字と小文字を同じとみなす
    pub ignore_case: bool,
    /// 行の中の空白をすべて除いて比べる
    pub ignore_space: bool,
    /// 続いた空白を 1 つの半角空白とみなし、行末の空白を除いて比べる
    pub ignore_space_change: bool,
    /// 空の行(空白だけの行を含む)だけの塊は差分にしない
    pub ignore_blank_lines: bool,
    /// タブを空白に広げてから比べる。広げる幅を決める桁の数え方(None なら広げない)
    pub tab_metric: Option<Arc<dyn ColumnMetric + Send + Sync>>,
    /// 区間の手間の上限
    pub budget: u64,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            ignore_case: false,
            ignore_space: false,
            ignore_space_change: false,
            ignore_blank_lines: false,
            tab_metric: None,
            budget: DEFAULT_DIFF_BUDGET,
        }
    }
}

impl DiffOptions {
    /// 行の中身を整える必要があるか
    fn needs_normalize(&self) -> bool {
        self.ignore_case
            || self.ignore_space
            || self.ignore_space_change
            || self.tab_metric.is_some()
    }
}

/// 差分の塊 1 つ。行の番号は 0 から。どちらかの範囲は空でもよい
/// (編集中側が空なら「相手にだけある行」、相手側が空なら「編集中にだけある行」、両方あれば「変更」)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// 編集中の本文の行の範囲
    pub edit: Range<usize>,
    /// 相手の本文の行の範囲
    pub other: Range<usize>,
}

/// 差分を求めた結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffResult {
    /// ハンクの並び(行昇順。隣接するものは無い)
    pub hunks: Vec<Hunk>,
    /// 計算コスト上限で打ち切り、1 つのハンクにまとめた区間数
    pub truncated: usize,
    /// 編集中の本文の行数(最後の改行の後ろにある空行は数えない)
    pub edit_lines: usize,
    /// 相手の本文の行の数
    pub other_lines: usize,
}

/// 2 つの本文の差分を求める。`edit` は編集中の本文、`other` は相手の本文。
/// `cancel` が立ったら Err。`progress` には読み込み済みの行数を加算する
pub fn diff_buffers(
    edit: &TextBuffer,
    other: &TextBuffer,
    opts: &DiffOptions,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<DiffResult, Canceled> {
    let mut state = State::new(edit, other, opts);
    state.read_side(0, cancel, progress)?;
    state.read_side(1, cancel, progress)?;
    let State {
        interner,
        ids: [ids_a, ids_b],
        blank: [blank_a, blank_b],
        ..
    } = state;
    let n_ids = interner.len();
    drop(interner);
    let (mut hunks, truncated) = diff_ids(&ids_a, &ids_b, n_ids, cancel, opts.budget)?;
    if opts.ignore_blank_lines {
        hunks.retain(|h| {
            !(blank_a[h.edit.clone()].iter().all(|b| *b)
                && blank_b[h.other.clone()].iter().all(|b| *b))
        });
    }
    Ok(DiffResult {
        hunks,
        truncated,
        edit_lines: ids_a.len(),
        other_lines: ids_b.len(),
    })
}

// ---- 行に切る・整える・番号を振る ----

/// 行の内容を正規化する(適用順: タブ展開 → 空白処理 → 大文字小文字)。`raw` が UTF-8 でなければそのまま
fn normalize(raw: &[u8], opts: &DiffOptions, out: &mut Vec<u8>) {
    out.clear();
    let Ok(text) = std::str::from_utf8(raw) else {
        out.extend_from_slice(raw);
        return;
    };
    let expanded: String;
    let mut text = text;
    if let Some(metric) = &opts.tab_metric
        && text.contains('\t')
    {
        expanded = tabs_to_spaces(text, 0, &**metric);
        text = &expanded;
    }
    if opts.ignore_space {
        for c in text.chars().filter(|c| !is_blank(*c)) {
            push_char(out, c);
        }
    } else if opts.ignore_space_change {
        let mut in_run = false;
        for c in text.chars() {
            if is_blank(c) {
                in_run = true;
            } else {
                if in_run {
                    out.push(b' ');
                    in_run = false;
                }
                push_char(out, c);
            }
        }
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    if opts.ignore_case
        && let Ok(s) = std::str::from_utf8(out)
    {
        let lower = s.to_lowercase();
        out.clear();
        out.extend_from_slice(lower.as_bytes());
    }
}

fn push_char(out: &mut Vec<u8>, c: char) {
    let mut b = [0u8; 4];
    out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
}

/// 行が空(空白だけを含む)か
fn is_blank_line(raw: &[u8]) -> bool {
    match std::str::from_utf8(raw) {
        Ok(s) => s.chars().all(is_blank),
        Err(_) => false,
    }
}

/// 64 ビットのハッシュ(8 バイトずつ混ぜる)
fn hash_bytes(b: &[u8]) -> u64 {
    const K1: u64 = 0xE703_7ED1_A0B4_28DB;
    const K2: u64 = 0xA076_1D64_78BD_642F;
    let mut h = (b.len() as u64).wrapping_mul(K2) ^ K1;
    let (words, rest) = b.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(K1);
        h ^= h >> 29;
    }
    let mut last = 0u64;
    for (i, &x) in rest.iter().enumerate() {
        last |= u64::from(x) << (8 * i);
    }
    h = (h ^ last).wrapping_mul(K2);
    h ^= h >> 32;
    h = h.wrapping_mul(K1);
    h ^ (h >> 29)
}

/// 行の中身に番号を振る表。ハッシュが同じで中身が違うときは別の番号にする(中身を比べて確かめる)。
/// 中身そのものは持たず、最初に現れた行の位置だけを覚える
struct Interner {
    /// 開番地法の表。0 は空、そうでなければ番号 + 1
    table: Vec<u32>,
    /// 番号ごとのハッシュの 32 ビット
    tags: Vec<u32>,
    /// 番号ごとに最初に現れた行(最上位ビットが相手側、残りが行の中身の先頭のバイト位置)
    reps: Vec<u64>,
}

impl Interner {
    fn new() -> Self {
        Self {
            table: vec![0; 1024],
            tags: Vec::new(),
            reps: Vec::new(),
        }
    }

    /// 振った番号の数
    fn len(&self) -> usize {
        self.reps.len()
    }

    /// `tag` の行に番号を振る。同じ中身の行がすでにあれば、その番号(`same` は、最初に現れた行が同じ中身かを確かめる)
    fn intern(&mut self, tag: u32, rep: u64, mut same: impl FnMut(u64) -> bool) -> u32 {
        if (self.reps.len() + 1) * 2 > self.table.len() {
            self.grow();
        }
        let mask = self.table.len() - 1;
        let mut i = tag as usize & mask;
        loop {
            let slot = self.table[i];
            if slot == 0 {
                let id = u32::try_from(self.reps.len()).unwrap_or(u32::MAX);
                self.table[i] = id + 1;
                self.tags.push(tag);
                self.reps.push(rep);
                return id;
            }
            let id = (slot - 1) as usize;
            if self.tags[id] == tag && same(self.reps[id]) {
                return id as u32;
            }
            i = (i + 1) & mask;
        }
    }

    fn grow(&mut self) {
        let size = self.table.len() * 2;
        let mask = size - 1;
        let mut table = vec![0u32; size];
        for (id, &tag) in self.tags.iter().enumerate() {
            let mut i = tag as usize & mask;
            while table[i] != 0 {
                i = (i + 1) & mask;
            }
            table[i] = u32::try_from(id).unwrap_or(u32::MAX).saturating_add(1);
        }
        self.table = table;
    }
}

/// `start` から始まる行の内容(改行を除く)を `out` にコピーする(チャンク境界をまたいでもよい)
fn raw_line_at(buf: &TextBuffer, start: usize, out: &mut Vec<u8>) {
    out.clear();
    let mut ci = buf.chunk_index_at(start);
    let mut pos = start;
    while let (Some(cs), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
        let rest = &text.as_bytes()[pos.saturating_sub(cs)..];
        match find_eol_with(rest, buf.eol_mode()) {
            Some((p, _)) => {
                out.extend_from_slice(&rest[..p]);
                return;
            }
            None => out.extend_from_slice(rest),
        }
        pos = cs + text.len();
        ci += 1;
    }
}

/// 本文 2 つの行を読んで、番号の並びにする作業の状態
struct State<'a> {
    opts: &'a DiffOptions,
    needs_normalize: bool,
    bufs: [&'a TextBuffer; 2],
    interner: Interner,
    /// 側ごとの、各行の番号
    ids: [Vec<u32>; 2],
    /// 側ごとの、各行が空か(空白行無視のときだけ作る)
    blank: [Vec<bool>; 2],
    /// 今の行を整えた中身
    key: Vec<u8>,
    /// 確かめる相手の行の中身と、整えた中身
    rep_raw: Vec<u8>,
    rep_key: Vec<u8>,
}

impl<'a> State<'a> {
    fn new(edit: &'a TextBuffer, other: &'a TextBuffer, opts: &'a DiffOptions) -> Self {
        Self {
            opts,
            needs_normalize: opts.needs_normalize(),
            bufs: [edit, other],
            interner: Interner::new(),
            ids: [Vec::new(), Vec::new()],
            blank: [Vec::new(), Vec::new()],
            key: Vec::new(),
            rep_raw: Vec::new(),
            rep_key: Vec::new(),
        }
    }

    /// 側 `side` の本文を、チャンクから改行で行に切って、番号を振る。行の途中でチャンクが切れてもよい
    fn read_side(
        &mut self,
        side: usize,
        cancel: &AtomicBool,
        progress: &AtomicUsize,
    ) -> Result<(), Canceled> {
        const CHECK_LINES: usize = 4096;
        let buf = self.bufs[side];
        let mut carry: Vec<u8> = Vec::new();
        let mut line_start = 0usize;
        let mut count = 0usize;
        for ci in 0..buf.chunk_count() {
            let (Some(cs), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
                continue;
            };
            let t = text.as_bytes();
            let mut pos = 0;
            loop {
                if let Some((p, n)) = find_eol_with(&t[pos..], buf.eol_mode()) {
                    if carry.is_empty() {
                        self.push_line(side, &t[pos..pos + p], line_start);
                    } else {
                        carry.extend_from_slice(&t[pos..pos + p]);
                        self.push_line(side, &carry, line_start);
                        carry.clear();
                    }
                    pos += p + n;
                    line_start = cs + pos;
                    count += 1;
                    if count.is_multiple_of(CHECK_LINES) {
                        progress.fetch_add(CHECK_LINES, Ordering::Relaxed);
                        if cancel.load(Ordering::Relaxed) {
                            return Err(Canceled);
                        }
                    }
                } else {
                    carry.extend_from_slice(&t[pos..]);
                    break;
                }
            }
        }
        // 改行で終わらない最後の行(改行で終わるときの後ろの空の行は数えない)
        if !carry.is_empty() {
            self.push_line(side, &carry, line_start);
            count += 1;
        }
        progress.fetch_add(count % CHECK_LINES, Ordering::Relaxed);
        Ok(())
    }

    /// 行 1 つに番号を振って覚える
    fn push_line(&mut self, side: usize, raw: &[u8], start: usize) {
        let key: &[u8] = if self.needs_normalize {
            normalize(raw, self.opts, &mut self.key);
            &self.key
        } else {
            raw
        };
        let h = hash_bytes(key);
        let tag = (h ^ (h >> 32)) as u32;
        let rep = ((side as u64) << 63) | start as u64;
        let id = self.interner.intern(tag, rep, |rep| {
            let (s, at) = ((rep >> 63) as usize, (rep & !(1u64 << 63)) as usize);
            raw_line_at(self.bufs[s], at, &mut self.rep_raw);
            let found: &[u8] = if self.needs_normalize {
                normalize(&self.rep_raw, self.opts, &mut self.rep_key);
                &self.rep_key
            } else {
                &self.rep_raw
            };
            found == key
        });
        self.ids[side].push(id);
        if self.opts.ignore_blank_lines {
            self.blank[side].push(is_blank_line(raw));
        }
    }
}

// ---- 番号の並びを比べる ----

/// ハンクを追加する。直前のハンクと隣接する(間に共通行が無い)場合は統合する
fn push_hunk(out: &mut Vec<Hunk>, edit: Range<usize>, other: Range<usize>) {
    if edit.is_empty() && other.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.edit.end == edit.start
        && last.other.end == other.start
    {
        last.edit.end = edit.end;
        last.other.end = other.end;
        return;
    }
    out.push(Hunk { edit, other });
}

/// 番号の並び `a`・`b` の差分(塊の並びと、打ち切った区間の数)
fn diff_ids(
    a: &[u32],
    b: &[u32],
    n_ids: usize,
    cancel: &AtomicBool,
    budget: u64,
) -> Result<(Vec<Hunk>, usize), Canceled> {
    let mut hunks = Vec::new();
    let mut truncated = 0;
    // 前後の同じ行を除く
    let lo = common_prefix(a, b);
    let tail = common_suffix(&a[lo..], &b[lo..]);
    let (ea, eb) = (a.len() - tail, b.len() - tail);
    if lo == ea && lo == eb {
        return Ok((hunks, 0));
    }
    let (mid_a, mid_b) = (&a[lo..ea], &b[lo..eb]);
    let mut solver = Solver::new(cancel, budget);
    let (mut pa, mut pb) = (0usize, 0usize);
    for (i, j) in find_anchors(mid_a, mid_b, n_ids) {
        solver.region(
            &mid_a[pa..i],
            &mid_b[pb..j],
            (lo + pa, lo + pb),
            &mut hunks,
            &mut truncated,
        )?;
        (pa, pb) = (i + 1, j + 1);
    }
    solver.region(
        &mid_a[pa..],
        &mid_b[pb..],
        (lo + pa, lo + pb),
        &mut hunks,
        &mut truncated,
    )?;
    Ok((hunks, truncated))
}

fn common_prefix(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn common_suffix(a: &[u32], b: &[u32]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// 両方に 1 回だけ現れる ID の行(アンカー行)のうち、両方で順序が同じになる最長の並び。
/// (`a` の中の位置, `b` の中の位置)の並び
fn find_anchors(a: &[u32], b: &[u32], n_ids: usize) -> Vec<(usize, usize)> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut count_a = vec![0u8; n_ids];
    let mut count_b = vec![0u8; n_ids];
    let mut pos_b = vec![0u32; n_ids];
    for &id in a {
        let c = &mut count_a[id as usize];
        *c = (*c + 1).min(2);
    }
    for (j, &id) in b.iter().enumerate() {
        let c = &mut count_b[id as usize];
        *c = (*c + 1).min(2);
        pos_b[id as usize] = u32::try_from(j).unwrap_or(u32::MAX);
    }
    let pairs: Vec<(u32, u32)> = a
        .iter()
        .enumerate()
        .filter(|(_, id)| count_a[**id as usize] == 1 && count_b[**id as usize] == 1)
        .map(|(i, id)| (u32::try_from(i).unwrap_or(u32::MAX), pos_b[*id as usize]))
        .collect();
    drop((count_a, count_b, pos_b));
    // 最長増加部分列(`b` の位置が増える並び)
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![u32::MAX; pairs.len()];
    for (p, &(_, j)) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&t| pairs[t].1 < j);
        if at > 0 {
            prev[p] = u32::try_from(tails[at - 1]).unwrap_or(u32::MAX);
        }
        if at == tails.len() {
            tails.push(p);
        } else {
            tails[at] = p;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(c) = cur {
        out.push((pairs[c].0 as usize, pairs[c].1 as usize));
        cur = (prev[c] != u32::MAX).then(|| prev[c] as usize);
    }
    out.reverse();
    out
}

/// 区間ごとに比べる作業
struct Solver<'a> {
    cancel: &'a AtomicBool,
    myers: Myers<'a>,
}

impl<'a> Solver<'a> {
    fn new(cancel: &'a AtomicBool, budget: u64) -> Self {
        Self {
            cancel,
            myers: Myers {
                cancel,
                budget,
                spent: 0,
                forward: Vec::new(),
                backward: Vec::new(),
            },
        }
    }

    /// 区間 `a`・`b`(全体の先頭位置 `at`)を比較し、ハンクを `hunks` に追加する。
    /// 計算コスト上限を超えた場合は、前後の共通行を除いた区間を 1 つのハンクにまとめて `truncated` を増やす
    fn region(
        &mut self,
        a: &[u32],
        b: &[u32],
        at: (usize, usize),
        hunks: &mut Vec<Hunk>,
        truncated: &mut usize,
    ) -> Result<(), Canceled> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Canceled);
        }
        let head = common_prefix(a, b);
        let tail = common_suffix(&a[head..], &b[head..]);
        let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
        let (a0, b0) = (at.0 + head, at.1 + head);
        if a.is_empty() || b.is_empty() {
            push_hunk(hunks, a0..a0 + a.len(), b0..b0 + b.len());
            return Ok(());
        }
        self.myers.spent = 0;
        let mut found = Vec::new();
        match self.myers.split(a, b, (a0, b0), &mut found) {
            Ok(()) => {
                for h in found {
                    push_hunk(hunks, h.edit, h.other);
                }
            }
            Err(Stop::Canceled) => return Err(Canceled),
            Err(Stop::OverBudget) => {
                *truncated += 1;
                push_hunk(hunks, a0..a0 + a.len(), b0..b0 + b.len());
            }
        }
        Ok(())
    }
}

enum Stop {
    Canceled,
    OverBudget,
}

/// 外れた点(表の外)を表す値
const DEAD: isize = isize::MIN / 4;

/// 最短の追加・削除列を、中央の一致列(対角線上の蛇)を探して分割統治で求める。
/// 作業メモリは区間行数に比例する量のみ
struct Myers<'a> {
    cancel: &'a AtomicBool,
    /// 区間の手間の上限と、今の区間で使った分(区間の行の数 × 探した深さの合計)
    budget: u64,
    spent: u64,
    forward: Vec<isize>,
    backward: Vec<isize>,
}

impl Myers<'_> {
    /// `a`・`b` の塊を `out` に足す。`at` は `a`・`b` の先頭の、全体の中の位置
    fn split(
        &mut self,
        a: &[u32],
        b: &[u32],
        at: (usize, usize),
        out: &mut Vec<Hunk>,
    ) -> Result<(), Stop> {
        let head = common_prefix(a, b);
        let tail = common_suffix(&a[head..], &b[head..]);
        let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
        let (a0, b0) = (at.0 + head, at.1 + head);
        if a.is_empty() || b.is_empty() {
            push_hunk(out, a0..a0 + a.len(), b0..b0 + b.len());
            return Ok(());
        }
        let (x0, y0, x1, y1) = self.middle(a, b)?;
        self.split(&a[..x0], &b[..y0], (a0, b0), out)?;
        self.split(&a[x1..], &b[y1..], (a0 + x1, b0 + y1), out)
    }

    /// 真ん中の一致の並びの、始まりと終わり(`a`・`b` の中の位置)
    fn middle(&mut self, a: &[u32], b: &[u32]) -> Result<(usize, usize, usize, usize), Stop> {
        let n = a.len() as isize;
        let m = b.len() as isize;
        let delta = n - m;
        let odd = delta & 1 != 0;
        // 探す深さは、手間の残りで届く深さまで(届かなければ打ち切り)。表もその大きさだけ取る
        let reachable = (self.budget.saturating_sub(self.spent) / (n + m) as u64 + 1)
            .min(isize::MAX as u64) as isize;
        let max_d = ((n + m + 1) / 2).min(reachable);
        let off = max_d + 1;
        let size = (2 * max_d + 3) as usize;
        if self.forward.len() < size {
            self.forward.resize(size, 0);
            self.backward.resize(size, 0);
        }
        self.forward[(off + 1) as usize] = 0;
        self.backward[(off + 1) as usize] = 0;
        for d in 0..=max_d {
            self.spent += (n + m) as u64;
            if self.spent > self.budget {
                return Err(Stop::OverBudget);
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Stop::Canceled);
            }
            // 前から
            let mut k = -d;
            while k <= d {
                let idx = (off + k) as usize;
                let mut x = if d == 0 {
                    0
                } else {
                    reach(&self.forward, idx, k, d, n, m)
                };
                if x != DEAD {
                    let (sx, sy) = (x, x - k);
                    let mut y = sy;
                    while x < n && y < m && a[x as usize] == b[y as usize] {
                        x += 1;
                        y += 1;
                    }
                    self.forward[idx] = x;
                    if odd {
                        let kr = delta - k;
                        if kr > -d && kr < d && x + self.backward[(off + kr) as usize] >= n {
                            return Ok((sx as usize, sy as usize, x as usize, y as usize));
                        }
                    }
                } else {
                    self.forward[idx] = DEAD;
                }
                k += 2;
            }
            // 後ろから
            let mut k = -d;
            while k <= d {
                let idx = (off + k) as usize;
                let mut x = if d == 0 {
                    0
                } else {
                    reach(&self.backward, idx, k, d, n, m)
                };
                if x != DEAD {
                    let (sx, sy) = (x, x - k);
                    let mut y = sy;
                    while x < n && y < m && a[(n - 1 - x) as usize] == b[(m - 1 - y) as usize] {
                        x += 1;
                        y += 1;
                    }
                    self.backward[idx] = x;
                    if !odd {
                        let kf = delta - k;
                        if kf >= -d && kf <= d && x + self.forward[(off + kf) as usize] >= n {
                            return Ok((
                                (n - x) as usize,
                                (m - y) as usize,
                                (n - sx) as usize,
                                (m - sy) as usize,
                            ));
                        }
                    }
                } else {
                    self.backward[idx] = DEAD;
                }
                k += 2;
            }
        }
        // 必ず途中で見つかる。見つからなければ打ち切りとして扱う
        Err(Stop::OverBudget)
    }
}

/// 斜め `k`・深さ `d`(1 以上)で、一つ前の深さの両隣から行ける、いちばん先の x。
/// 表の外(x が 0〜`n`、y が 0〜`m` の外)に出るものは使わない。どれも使えなければ `DEAD`
fn reach(v: &[isize], idx: usize, k: isize, d: isize, n: isize, m: isize) -> isize {
    let ok = |x: isize| x >= 0 && x <= n && x - k >= 0 && x - k <= m;
    let mut best = DEAD;
    // 右へ(隣の斜め k - 1 から)
    if k > -d {
        let x = v[idx - 1] + 1;
        if ok(x) {
            best = x;
        }
    }
    // 下へ(隣の斜め k + 1 から)
    if k < d {
        let x = v[idx + 1];
        if ok(x) && x > best {
            best = x;
        }
    }
    best
}

#[cfg(test)]
#[path = "../../../test/core/unit/diff/tests.rs"]
mod tests;
