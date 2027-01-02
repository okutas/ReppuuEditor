//! 行頭状態のチェックポイント表。本文 4KB ごとの次のトークン境界に色分け状態を記録する。
//! 描画時は描画位置直前の最も近いチェックポイントから前方へ走査するだけで済む。
//!
//! チェックポイントは行の途中にも配置するため、長い行でも間隔が一定になる。表のサイズは本文サイズだけで決まり、
//! 行の長さや行数には依存しない(100MB で約 25,000 個)。編集時は書き換え範囲内のチェックポイントを削除し、
//! 後続は位置だけずらして「未検証」として残す。書き換え位置から次のチェックポイントまで再計算し、
//! 状態が一致すればその後ろはそのまま再利用できる。

use std::fmt::Debug;
use std::sync::Arc;

use crate::highlight::Highlighter;
use crate::state::{LineState, Scan};

/// 区切りの間隔(バイト)
pub const MARK_BYTES: usize = 4096;
/// チェックポイントの最小間隔(バイト)。1 回の走査が末尾のトークン境界で少し読み残して `MARK_BYTES` に
/// わずかに足りなくても、次回を待たずに配置する(間隔が 2 倍近く開くのを防ぐため)
const MARK_MIN: usize = MARK_BYTES / 2;
/// 本文を読み込むチャンクサイズ(バイト)
const PIECE: usize = 64 * 1024;
/// 状態を進める 1 回の走査サイズ(バイト)。チェックポイントはこの単位で配置する
const STEP: usize = MARK_BYTES;
/// 走査完了位置が本文末尾に届いていなくても完了とみなす許容幅(バイト)。
/// 末尾のトークン境界で読み残した分に相当し、これを超えて未走査が残ることはない
pub const TAIL_SLACK: usize = 64;
/// バックグラウンド走査で結果を通知する間隔(バイト)
const REPORT_BYTES: usize = 1 << 20;
/// 編集後に UI スレッドで同期再計算してよい長さの上限(バイト)
const SYNC_MAX: usize = 64 * 1024;

/// 本文読み取りの抽象インタフェース。位置はバイト単位
pub trait TextSource {
    fn len(&self) -> usize;
    /// 本文が空か
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// `from..to` の文字列(どちらも文字境界)
    fn read(&self, from: usize, to: usize) -> String;
    /// `pos` 以下で文字境界となる最大の位置
    fn align_down(&self, pos: usize) -> usize;
}

/// チェックポイント表が保持する途中状態の要件
pub trait TableState: Copy + Eq + Default + Debug {
    /// 再計算結果が未検証のチェックポイント状態と一致(収束)とみなすか。既定は `==`。
    /// チェックポイントごとの集計値(`start_segment` で 0 にリセットされるもの)は比較しない
    fn converged(&self, other: &Self) -> bool {
        self == other
    }

    /// チェックポイントを配置した直後に呼ばれ、次の区間までの集計を 0 から開始する
    fn start_segment(&mut self) {}
}

impl TableState for Scan {}

/// 本文を読んで状態を進めるスキャナ。チェックポイント表の配置・更新・再計算はこの型だけ差し替えて共有する
pub trait Scanner {
    type State: TableState;

    /// `text` を `state` から読み進め、読み終えたバイト数を返す。`more` は、後ろに本文が続くか
    /// (続くときは、切れ目で意味が決まらない記号の手前で止めてよい)
    fn advance(&self, state: &mut Self::State, text: &str, more: bool) -> usize;
}

impl Scanner for Highlighter {
    type State = Scan;

    fn advance(&self, state: &mut Scan, text: &str, more: bool) -> usize {
        Highlighter::advance(self, state, text, more)
    }
}

impl<T: Scanner + ?Sized> Scanner for Arc<T> {
    type State = T::State;

    fn advance(&self, state: &mut T::State, text: &str, more: bool) -> usize {
        (**self).advance(state, text, more)
    }
}

/// チェックポイント 1 件: 本文上の位置とその位置での途中状態(色分け状態など)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark<S = Scan> {
    pub pos: usize,
    pub scan: S,
}

impl Mark {
    /// 本文の先頭(色分けの状態)
    pub const ORIGIN: Mark = Mark {
        pos: 0,
        scan: Scan::line_head(LineState::Normal),
    };
}

impl<S: TableState> Mark<S> {
    /// 本文の先頭
    pub fn origin() -> Self {
        Mark {
            pos: 0,
            scan: S::default(),
        }
    }
}

/// 再計算結果の通知イベント
#[derive(Debug)]
pub enum CountEvent<S = Scan> {
    /// 検証済みの末尾から `upto` までを、このチェックポイント列で置き換える(`upto` を含む)
    Marks { upto: usize, marks: Vec<Mark<S>> },
    /// 再計算した状態が未検証のチェックポイントと収束した。最後のチェックポイント `tail` まで検証済みになる
    Reconverged { tail: usize },
}

/// 位置 `*pos`(状態 `scan`)から `to` まで走査を進める。チェックポイント配置の判定のため、進めるたびに `on_step` を呼ぶ
/// (false を返すと中断。チェックポイントを置いたら状態の `start_segment` を呼ぶ)。`final_cut` が false のときは、
/// `to` 手前で切れている可能性のあるトークンを読み残す(`*pos` は `to` に届かないことがある)。中断したら false
pub fn count<T: Scanner + ?Sized>(
    hl: &T,
    src: &dyn TextSource,
    pos: &mut usize,
    scan: &mut T::State,
    to: usize,
    final_cut: bool,
    on_step: &mut dyn FnMut(usize, &mut T::State) -> bool,
) -> bool {
    let to = to.min(src.len());
    while *pos < to {
        let mut end = (*pos + PIECE).min(to);
        if end < to {
            end = src.align_down(end);
            if end <= *pos {
                end = to;
            }
        }
        let piece = src.read(*pos, end);
        if piece.is_empty() {
            return true;
        }
        let last_piece = end == to;
        let mut off = 0;
        while off < piece.len() {
            let remaining = piece.len() - off;
            let mut sub = if remaining <= STEP + STEP / 2 {
                remaining
            } else {
                STEP
            };
            while sub < remaining && !piece.is_char_boundary(off + sub) {
                sub += 1;
            }
            let at_end = off + sub == piece.len();
            let more = !(at_end && last_piece && final_cut);
            let mut used = hl.advance(scan, &piece[off..off + sub], more);
            if used == 0 && more {
                if at_end && last_piece {
                    // 末尾のトークン境界なので読み残す
                    return true;
                }
                if at_end && off > 0 {
                    // 次のチャンクを連結して再走査する
                    break;
                }
                used = hl.advance(scan, &piece[off..off + sub], false);
            }
            off += used;
            *pos += used;
            if !on_step(*pos, scan) {
                return false;
            }
        }
    }
    true
}

/// `start`(検証済みチェックポイント)から再計算する。`old` は未検証のチェックポイント列(位置の昇順)で、
/// 到達するたびに状態を比較し、一致(収束)すれば残りを検証済みとして打ち切る。`limit` を超えては走査しない。
/// 結果は `emit` に通知する。`stop` が true になったら中断して false を返す
pub fn recount<T: Scanner + ?Sized>(
    hl: &T,
    src: &dyn TextSource,
    start: Mark<T::State>,
    old: &[Mark<T::State>],
    limit: usize,
    stop: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(CountEvent<T::State>),
) -> bool {
    let len = src.len().min(limit);
    let old = &old[..old.partition_point(|m| m.pos <= len)];
    let mut cur = start;
    // チェックポイントに持たせる集計は、この再計算の起点からの分だけにする
    cur.scan.start_segment();
    let mut idx = 0;
    let mut batch: Vec<Mark<T::State>> = Vec::new();
    let (mut last_mark, mut reported) = (start.pos, start.pos);
    loop {
        let next = old.get(idx).copied();
        let target = next.map_or(len, |m| m.pos);
        if cur.pos < target {
            let completed = count(
                hl,
                src,
                &mut cur.pos,
                &mut cur.scan,
                target,
                next.is_some(),
                &mut |pos, scan| {
                    if pos - last_mark >= MARK_MIN {
                        batch.push(Mark { pos, scan: *scan });
                        scan.start_segment();
                        last_mark = pos;
                    }
                    if pos - reported >= REPORT_BYTES {
                        if last_mark != pos {
                            batch.push(Mark { pos, scan: *scan });
                            scan.start_segment();
                            last_mark = pos;
                        }
                        emit(CountEvent::Marks {
                            upto: pos,
                            marks: std::mem::take(&mut batch),
                        });
                        reported = pos;
                    }
                    !stop()
                },
            );
            if !completed {
                return false;
            }
        }
        let Some(m) = next else { break };
        if cur.scan.converged(&m.scan) {
            batch.push(Mark {
                pos: m.pos,
                scan: cur.scan,
            });
            emit(CountEvent::Marks {
                upto: m.pos,
                marks: std::mem::take(&mut batch),
            });
            let tail = old[old.len() - 1];
            emit(CountEvent::Reconverged { tail: tail.pos });
            cur = tail;
            idx = old.len();
            (last_mark, reported) = (tail.pos, tail.pos);
        } else {
            batch.push(Mark {
                pos: m.pos,
                scan: cur.scan,
            });
            cur.scan.start_segment();
            last_mark = m.pos;
            idx += 1;
        }
    }
    if cur.pos > reported || !batch.is_empty() {
        if last_mark != cur.pos {
            batch.push(Mark {
                pos: cur.pos,
                scan: cur.scan,
            });
        }
        emit(CountEvent::Marks {
            upto: cur.pos,
            marks: batch,
        });
    }
    true
}

/// チェックポイント表
#[derive(Clone, Debug)]
pub struct StateTable<S = Scan> {
    /// 位置の昇順
    marks: Vec<Mark<S>>,
    /// ここまでのチェックポイントは現在の本文で検証済み(これより後ろは編集でずれただけの未検証)
    verified: usize,
}

impl<S> Default for StateTable<S> {
    fn default() -> Self {
        Self {
            marks: Vec::new(),
            verified: 0,
        }
    }
}

impl<S: TableState> StateTable<S> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.marks.clear();
        self.verified = 0;
    }

    /// チェックポイント数
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// チェックポイント列(位置の昇順)
    pub fn marks(&self) -> &[Mark<S>] {
        &self.marks
    }

    /// 検証済みの末尾位置(バイト)
    pub fn verified_to(&self) -> usize {
        self.verified
    }

    /// `pos` 以下の検証済みチェックポイントのうち最も後ろのもの(無ければ本文の先頭)
    pub fn nearest(&self, pos: usize) -> Mark<S> {
        let limit = pos.min(self.verified);
        let i = self.marks.partition_point(|m| m.pos <= limit);
        if i == 0 {
            Mark::origin()
        } else {
            self.marks[i - 1]
        }
    }

    /// 再計算の入力: 検証済みの最後のチェックポイントと未検証のチェックポイント列
    pub fn work(&self) -> (Mark<S>, &[Mark<S>]) {
        let i = self.marks.partition_point(|m| m.pos <= self.verified);
        let start = if i == 0 {
            Mark::origin()
        } else {
            self.marks[i - 1]
        };
        (start, &self.marks[i..])
    }

    /// 再計算が必要か(未検証のチェックポイントがあるか、本文末尾まで走査できていない)
    pub fn needs_work(&self, len: usize) -> bool {
        let tail = self.marks.last().map_or(0, |m| m.pos);
        tail > self.verified || tail + TAIL_SLACK < len
    }

    /// 本文の `a..b_old`(編集前位置)を `delta` バイト差の文字列に書き換えたことを反映する。
    /// 範囲内のチェックポイントは削除し、後続は位置をずらして未検証とする
    pub fn edit(&mut self, a: usize, b_old: usize, delta: isize) {
        let lo = self.marks.partition_point(|m| m.pos <= a);
        let hi = self.marks.partition_point(|m| m.pos < b_old).max(lo);
        self.marks.drain(lo..hi);
        for m in &mut self.marks[lo..] {
            m.pos = m.pos.saturating_add_signed(delta);
        }
        let before = if lo > 0 { self.marks[lo - 1].pos } else { 0 };
        self.verified = self.verified.min(before);
    }

    /// 本文の `pos` より後ろを差し替えた。`pos` より後ろのチェックポイントを削除する(`pos` 以前は残す)
    pub fn cut(&mut self, pos: usize) {
        let keep = self.marks.partition_point(|m| m.pos <= pos);
        self.marks.truncate(keep);
        let last = self.marks.last().map_or(0, |m| m.pos);
        self.verified = self.verified.min(last);
    }

    /// 再計算結果のイベントを適用する
    pub fn apply(&mut self, event: CountEvent<S>) {
        match event {
            CountEvent::Marks { upto, marks } => {
                let lo = self.marks.partition_point(|m| m.pos <= self.verified);
                let hi = self.marks.partition_point(|m| m.pos <= upto).max(lo);
                self.marks.splice(lo..hi, marks);
                self.verified = self.verified.max(upto);
            }
            CountEvent::Reconverged { tail } => {
                self.verified = self.verified.max(tail);
            }
        }
    }

    /// 編集直後に UI スレッドで最初の未検証チェックポイントまで同期再計算する(遠すぎる場合はバックグラウンドへ任せる)
    pub fn settle_near<T: Scanner<State = S> + ?Sized>(&mut self, hl: &T, src: &dyn TextSource) {
        let (start, old) = self.work();
        let (first, limit): (Vec<Mark<S>>, usize) = match old.first() {
            Some(m) if m.pos - start.pos <= SYNC_MAX => (vec![*m], m.pos),
            None if src.len().saturating_sub(start.pos) <= SYNC_MAX => (Vec::new(), src.len()),
            Some(_) | None => return,
        };
        let mut events = Vec::new();
        recount(hl, src, start, &first, limit, &|| false, &mut |e| {
            events.push(e);
        });
        let mut reconverged = false;
        for e in events {
            reconverged |= matches!(e, CountEvent::Reconverged { .. });
            self.apply(e);
        }
        // 状態が収束したため、後続のチェックポイントもすべて検証済み
        if reconverged {
            let last = self.marks.last().map_or(0, |m| m.pos);
            self.verified = self.verified.max(last);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/syntax/unit/marks/tests.rs"]
mod tests;
