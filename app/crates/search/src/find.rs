//! 上下・折り返し検索と、範囲内の一致を順に列挙する関数。
//!
//! `FindJob` は途中で中断し、続きから再開できる（UI スレッドで少量だけ検索し、残りをバックグラウンドで処理するため）。
//! 進捗は位置情報のみで保持するため、続きは同じ内容の別スナップショット（`clone`）に対して実行してよい。

use std::cell::Cell;
use std::ops::{ControlFlow, Range};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use reppuu_core::{LineWalker, TextBuffer};

use crate::matcher::Matcher;
use crate::scan::{Limits, Match, Pos, Scratch, WindowConfig, line_extent, scan_unit, scan_window};

/// 検索の向き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

/// 検索リクエスト
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindRequest {
    /// 下検索: 選択の終わりかキャレット。上検索: 選択の始めかキャレット
    pub from: usize,
    pub dir: Direction,
    /// 末尾（上検索は先頭）まで見つからなければ、反対側の端から `from` まで再検索する
    pub wrap: bool,
    /// 直前の一致が長さ 0 で `from` にあったとき true（同じ位置で停止し続けないため。下検索で有効）
    pub skip_empty_at_from: bool,
}

/// `FindJob::run` の結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// 見つかった（範囲は本文内のバイト位置）。`wrapped` は反対側の端から再検索して見つかったか
    Found {
        range: Range<usize>,
        wrapped: bool,
    },
    NotFound,
    /// 予算を使い切った。続きは次の `run` で実行する
    Pending,
    Canceled,
}

/// 上検索で 1 回に調べるブロックの大きさ（バイト）
const BACK_BLOCK: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
enum State {
    /// まだ開始していない
    Init,
    /// 下検索。`wrap` は折り返し後（0 から `from` の手前まで）
    Fwd {
        pos: Pos,
        wrap: bool,
    },
    /// 上検索。先頭が `top` 未満で `floor` 以上の一致を、後ろから探す。
    /// `long` は、現在調べている超長大行の範囲
    Back {
        top: usize,
        floor: usize,
        long: Option<(usize, usize)>,
        wrap: bool,
    },
    Done,
}

/// 進捗を保持する検索ジョブ。`Send`（バックグラウンドスレッドへ渡せる）
pub struct FindJob {
    matcher: Arc<Matcher>,
    req: FindRequest,
    cfg: WindowConfig,
    scratch: Scratch,
    state: State,
    /// 最初に決定した `from`（文字境界に調整済み）
    from: usize,
    /// 完了時の結果（完了後の `run` は同じ結果を返す）
    result: Option<Step>,
}

impl FindJob {
    pub fn new(matcher: Arc<Matcher>, req: FindRequest, cfg: WindowConfig) -> Self {
        Self {
            matcher,
            req,
            cfg,
            scratch: Scratch::default(),
            state: State::Init,
            from: req.from,
            result: None,
        }
    }

    /// 最大 `budget` バイト分だけ調べる（単位の途中では止めないため、少し超えることがある）。
    /// 完了しなければ `Pending` を返す（続きは次の `run` で実行する）
    pub fn run(&mut self, buf: &TextBuffer, budget: usize, cancel: &AtomicBool) -> Step {
        if let Some(r) = &self.result {
            return r.clone();
        }
        if matches!(self.state, State::Init) {
            self.init(buf);
        }
        let mut spent = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Step::Canceled;
            }
            let outcome = match self.state {
                State::Fwd { pos, wrap } => self.step_forward(buf, pos, wrap, &mut spent),
                State::Back {
                    top,
                    floor,
                    long,
                    wrap,
                } => self.step_backward(buf, top, floor, long, wrap, &mut spent),
                State::Init | State::Done => unreachable!(),
            };
            if let Some(done) = outcome {
                self.state = State::Done;
                self.result = Some(done.clone());
                return done;
            }
            if spent >= budget {
                return Step::Pending;
            }
        }
    }

    fn init(&mut self, buf: &TextBuffer) {
        let total = buf.len_bytes();
        self.from = buf.align_down(self.req.from.min(total));
        self.state = match self.req.dir {
            Direction::Forward => {
                let ls = buf.line_start(buf.line_of(self.from));
                State::Fwd {
                    pos: Pos {
                        ls,
                        p: self.from,
                        le: None,
                    },
                    wrap: false,
                }
            }
            Direction::Backward => State::Back {
                top: self.from,
                floor: 0,
                long: None,
                wrap: false,
            },
        };
    }

    /// 下検索の単位を 1 つ調べる。完了したら結果を返す
    fn step_forward(
        &mut self,
        buf: &TextBuffer,
        pos: Pos,
        wrap: bool,
        spent: &mut usize,
    ) -> Option<Step> {
        let from = self.from;
        let skip_empty = !wrap && self.req.skip_empty_at_from;
        let lim = Limits {
            start_hi: if wrap { from } else { usize::MAX },
            end_hi: usize::MAX,
        };
        let mut found = None;
        let unit = scan_unit(
            buf,
            &self.matcher,
            &self.cfg,
            &mut self.scratch,
            pos,
            &lim,
            false,
            None,
            &mut |m| {
                if skip_empty && m.range.start == from && m.range.end == from {
                    return true;
                }
                found = Some(m.range.clone());
                false
            },
        );
        if let Some(range) = found {
            return Some(Step::Found {
                range,
                wrapped: wrap,
            });
        }
        *spent += unit.consumed;
        match unit.next {
            Some(next) => {
                self.state = State::Fwd { pos: next, wrap };
                None
            }
            None if !wrap && self.req.wrap && from > 0 => {
                self.state = State::Fwd {
                    pos: Pos::line_start(0),
                    wrap: true,
                };
                None
            }
            None => Some(Step::NotFound),
        }
    }

    /// 上検索で、末尾側の 1 ブロック（複数行、または超長大行のウィンドウ 1 つ）を調べる。完了したら結果を返す
    fn step_backward(
        &mut self,
        buf: &TextBuffer,
        top: usize,
        floor: usize,
        long: Option<(usize, usize)>,
        wrap: bool,
        spent: &mut usize,
    ) -> Option<Step> {
        if top <= floor {
            // このフェーズの検索範囲を調べ終わった
            if !wrap && self.req.wrap {
                self.state = State::Back {
                    top: buf.len_bytes() + 1,
                    floor: self.from,
                    long: None,
                    wrap: true,
                };
                return None;
            }
            return Some(Step::NotFound);
        }
        let total = buf.len_bytes();
        // 先頭が top 未満の一致のうち、最も後ろの候補がある行
        let last = (top - 1).min(total);
        let (ls_l, le_l) = match long {
            Some((a, b)) if a <= last && last <= b => (a, b),
            _ => {
                let ls = buf.line_start(buf.line_of(last));
                (ls, line_extent(buf, ls).0)
            }
        };
        let mut best: Option<Range<usize>> = None;
        let new_top;
        let mut new_long = None;
        if le_l - ls_l > self.cfg.window {
            // 超長大行: 後ろ側のウィンドウから順に調べる
            let hi = top.min(le_l + 1);
            let lo = buf
                .align_up(hi.saturating_sub(self.cfg.own_len()).max(ls_l))
                .min(hi);
            let lim = Limits {
                start_hi: hi,
                end_hi: usize::MAX,
            };
            scan_window(
                buf,
                &self.matcher,
                &self.cfg,
                &mut self.scratch,
                ls_l..le_l,
                lo..hi,
                &lim,
                false,
                None,
                &mut |m| {
                    if m.range.start >= floor {
                        best = Some(m.range.clone());
                    }
                    true
                },
            );
            new_top = lo;
            if lo > ls_l {
                new_long = Some((ls_l, le_l));
            }
        } else {
            // 複数行を先頭から順に調べ、最後の一致を取得する
            let mut s = buf.line_start(buf.line_of(top.saturating_sub(BACK_BLOCK).min(total)));
            if top - s > self.cfg.window {
                // ウィンドウより長いブロックは読まない（間に超長大行がある可能性がある）。この行だけを対象にする
                s = ls_l;
            }
            let lim = Limits {
                start_hi: top,
                end_hi: usize::MAX,
            };
            let mut pos = Pos::line_start(s);
            loop {
                let unit = scan_unit(
                    buf,
                    &self.matcher,
                    &self.cfg,
                    &mut self.scratch,
                    pos,
                    &lim,
                    false,
                    None,
                    &mut |m| {
                        if m.range.start >= floor {
                            best = Some(m.range.clone());
                        }
                        true
                    },
                );
                match unit.next {
                    Some(n) => pos = n,
                    None => break,
                }
            }
            new_top = s;
        }
        *spent += (top - new_top).max(1);
        if let Some(range) = best {
            return Some(Step::Found {
                range,
                wrapped: wrap,
            });
        }
        self.state = State::Back {
            top: new_top,
            floor,
            long: new_long,
            wrap,
        };
        None
    }
}

/// `for_each_match` の終わり方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanEnd {
    /// 範囲の終わりまで調べた
    Completed,
    /// 呼び出し側が `Break` を返して止めた
    Stopped,
    Canceled,
}

/// 文書全体で `matcher` に一致する行（一致の開始位置の論理行。0 始まり）を、昇順・重複なしで収集する。
/// 1 行に複数箇所一致しても 1 件とし、複数行にまたがる一致は開始行のみを含める。一致の走査方法は `for_each_match` と同じ。
/// 行番号は一致を前から順に走査しつつ、本文の改行を数え進めて算出する（一致ごとに先頭から再計算しない）。
/// 見つけた行数を `progress` に格納する。`cancel` が立って中止されたら `None`
pub fn matching_lines(
    buf: &TextBuffer,
    matcher: &Matcher,
    cfg: WindowConfig,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Option<Vec<usize>> {
    let mut walker = LineWalker::new(buf);
    let mut lines: Vec<usize> = Vec::new();
    let end = for_each_match(buf, matcher, 0..buf.len_bytes(), cfg, false, cancel, |m| {
        let (line, _) = walker.line(m.range.start);
        if lines.last() != Some(&line) {
            lines.push(line);
            progress.store(lines.len(), Ordering::Relaxed);
        }
        ControlFlow::Continue(())
    });
    (end != ScanEnd::Canceled).then_some(lines)
}

/// `range`（本文の位置）に **完全に収まる** 一致を、前から順に `f` に渡す（重複しない一致）。
/// 長さ 0 の一致は同じ位置で繰り返さない。範囲の端にかかる行も、行全体で照合する。
/// `want_groups` が true なら、`Match::groups` にグループの範囲（本文の位置）を格納する。
/// `cancel` はチャンク・ウィンドウ 1 つごと程度に確認する
pub fn for_each_match(
    buf: &TextBuffer,
    matcher: &Matcher,
    range: Range<usize>,
    cfg: WindowConfig,
    want_groups: bool,
    cancel: &AtomicBool,
    f: impl FnMut(&Match) -> ControlFlow<()>,
) -> ScanEnd {
    for_each_match_in(buf, matcher, range, cfg, want_groups, cancel, None, f)
}

/// `for_each_match` の、行ごとに 1 件分かれば足りる版。`f` が `skip_line` を true にして継続（`Continue`）すると、
/// その行の残りの一致をスキップし、次の行から探す（「.」のように 1 文字ごとに一致する条件でも高速）。
/// 超長大行はウィンドウごとにスキップする（次のウィンドウの最初の一致は再び `f` に渡る）
pub(crate) fn for_each_match_skipping(
    buf: &TextBuffer,
    matcher: &Matcher,
    range: Range<usize>,
    cfg: WindowConfig,
    cancel: &AtomicBool,
    skip_line: &Cell<bool>,
    f: impl FnMut(&Match) -> ControlFlow<()>,
) -> ScanEnd {
    for_each_match_in(buf, matcher, range, cfg, false, cancel, Some(skip_line), f)
}

#[allow(clippy::too_many_arguments)]
fn for_each_match_in(
    buf: &TextBuffer,
    matcher: &Matcher,
    range: Range<usize>,
    cfg: WindowConfig,
    want_groups: bool,
    cancel: &AtomicBool,
    skip_line: Option<&Cell<bool>>,
    mut f: impl FnMut(&Match) -> ControlFlow<()>,
) -> ScanEnd {
    let total = buf.len_bytes();
    let end = range.end.min(total);
    let start = range.start.min(end);
    let (r0, r1) = (buf.align_up(start), buf.align_down(end));
    if r0 > r1 {
        return ScanEnd::Completed;
    }
    let lim = Limits {
        start_hi: r1 + 1,
        end_hi: r1,
    };
    let mut scratch = Scratch::default();
    let mut pos = Pos {
        ls: buf.line_start(buf.line_of(r0)),
        p: r0,
        le: None,
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return ScanEnd::Canceled;
        }
        let unit = scan_unit(
            buf,
            matcher,
            &cfg,
            &mut scratch,
            pos,
            &lim,
            want_groups,
            skip_line,
            &mut |m| f(m).is_continue(),
        );
        if unit.stopped {
            return ScanEnd::Stopped;
        }
        match unit.next {
            Some(n) => pos = n,
            None => return ScanEnd::Completed,
        }
    }
}
