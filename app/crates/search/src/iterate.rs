//! 置換の繰返し: 一致を置換したあと、置換後の文字の後ろから、置換後の文字列を見ながら次の一致を検索する。
//!
//! 照合は行ごとに行う。行内で「置換後の現在の行頭からの文字列」+「元の行の残り」を作業用文字列とし、
//! その中で置換後の文字の後ろから検索する。一致は必ず元の行の残りに収まる（置換で挿入した文字は検索しない）ため、
//! 元の行の範囲へ戻せる。結果は「元の行の範囲 → 挿入文字列」の列で、呼び出し側が 1 つの編集操作にまとめる。

use std::borrow::Cow;
use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_core::{EolKind, TextBuffer};
use reppuu_encoding::base_char;

use crate::find::ScanEnd;
use crate::matcher::Matcher;
use crate::replace::Replacement;
use crate::scan::{Match, WindowConfig, line_extent, slice_in, translate};

/// 一致 1 件（位置は元の行内のバイト位置）
pub struct IterHit<'a> {
    /// 一致の全体
    pub range: Range<usize>,
    /// グループごとの範囲（`0` は全体）。一致しなかったグループは `None`。
    /// 置換後の文字列にかかるグループ（後読み内のグループなど）も `None`
    pub groups: &'a [Option<Range<usize>>],
}

/// 作業用文字列で検索するために、ラウンドトリップしない SJIS の符号を表す文字を本来の文字に読み替える
fn to_search_text(s: &str) -> Cow<'_, str> {
    // ラウンドトリップしない SJIS の符号を表す文字は UTF-8 で先頭バイトが 0xF4
    if s.as_bytes().contains(&0xF4) {
        Cow::Owned(s.chars().map(base_char).collect())
    } else {
        Cow::Borrowed(s)
    }
}

/// `s` の最後の改行（CR・LF）の直後の位置。改行が無ければ `None`
fn after_last_eol(s: &str) -> Option<usize> {
    s.rfind(['\r', '\n']).map(|i| i + 1)
}

/// 1 行 `line`（改行を除く。超長大行ではウィンドウの文字列）の `start` 以降を、置換の繰返しで置換する列を算出する。
///
/// - `start`: 検索開始位置（行内、文字境界）。これより前は置換しない
/// - `limit`: 一致の終了位置の上限（行内）。これを超える一致が出たらそこで終了する
/// - `skip_empty_at_start`: 直前の一致が長さ 0 で `start` にあったか（true なら `start` の長さ 0 の一致は採用せず、1 文字進める）
/// - `want_groups`: `make` に渡す一致にグループの範囲を含めるか
/// - `make`: 一致 1 件の置換後文字列を、渡された文字列の末尾に追加する
///
/// 前から順に、一致を置換したら、挿入した文字の後ろから、置換後の文字列を含む行で次の一致を検索する
/// （`^`・`\b`・後読みは置換後の文字列を参照する）。置換後文字列に改行が含まれる場合は、作業用文字列の先頭を
/// その最後の改行の直後に切り詰めるため、`^` は改行直後で一致する。長さ 0 の一致を置換したあと、次の一致が同じ位置で
/// 長さ 0 なら、1 文字進めてから再検索する。結果は元の行の範囲の昇順で、重複しない
pub fn replace_iteratively(
    line: &str,
    start: usize,
    limit: usize,
    skip_empty_at_start: bool,
    matcher: &Matcher,
    want_groups: bool,
    mut make: impl FnMut(&IterHit<'_>, &mut String),
) -> Vec<(Range<usize>, String)> {
    let mut trans = String::new();
    let mut marks = Vec::new();
    let hay = translate(line, 0, &mut trans, &mut marks);
    // 作業用文字列: 最初の一致までは `hay.text` そのもの。`plen` は置換後の文字列長、
    // `cur` は `hay.text` における元の行の残りの開始位置（常に `作業用[plen..] == hay.text[cur..]`）
    let mut work: Option<String> = None;
    let mut plen = hay.text_pos(start.min(line.len()));
    let mut cur = plen;
    let mut skip_empty = skip_empty_at_start;
    let mut pieces: Vec<(Range<usize>, String)> = Vec::new();
    let mut groups: Vec<Option<Range<usize>>> = Vec::new();
    let mut hit_groups: Vec<Option<Range<usize>>> = Vec::new();
    loop {
        let text: &str = work.as_deref().unwrap_or(hay.text);
        let found = matcher.search(text, plen, want_groups.then_some(&mut groups));
        let Some(r) = found else { break };
        if r.start < plen {
            break;
        }
        if std::mem::take(&mut skip_empty) && r.start == plen && r.is_empty() {
            // 長さ 0 の一致を置換した直後に同じ位置で長さ 0 の一致が出た場合は採用せず、1 文字進める
            let Some(c) = text[plen..].chars().next() else {
                break;
            };
            plen += c.len_utf8();
            cur += c.len_utf8();
            continue;
        }
        let (off, end) = (cur + (r.start - plen), cur + (r.end - plen));
        let range = hay.to_buf(off)..hay.to_buf(end);
        if range.end > limit {
            break;
        }
        hit_groups.clear();
        if want_groups {
            hit_groups.extend(groups.iter().map(|g| {
                g.as_ref()
                    .filter(|g| g.start >= plen)
                    .map(|g| hay.to_buf(cur + (g.start - plen))..hay.to_buf(cur + (g.end - plen)))
            }));
        }
        let mut out = String::new();
        make(
            &IterHit {
                range: range.clone(),
                groups: &hit_groups,
            },
            &mut out,
        );
        let inserted = to_search_text(&out);
        let w = work.get_or_insert_with(|| hay.text.to_string());
        w.replace_range(r.start..r.end, &inserted);
        plen = r.start + inserted.len();
        cur = end;
        skip_empty = range.is_empty();
        if let Some(cut) = after_last_eol(&inserted) {
            let at = r.start + cut;
            w.drain(..at);
            plen -= at;
        }
        pieces.push((range, out));
    }
    pieces
}

/// 1 行分の出力結果
struct LineOut {
    /// 呼び出し側が止めた
    stopped: bool,
    /// 最後の置換が長さ 0 の場合、その本文上の位置（超長大行の次のウィンドウへ引き継ぐ）
    empty_at: Option<usize>,
}

/// 置換の繰返し処理のコンテキスト
struct Ctx<'a> {
    buf: &'a TextBuffer,
    matcher: &'a Matcher,
    repl: &'a Replacement,
    eol: EolKind,
    want_groups: bool,
}

impl Ctx<'_> {
    /// `text`(本文の `base` から)の `start..limit` を置換の繰返しで置換し、結果を `f` に渡す
    fn emit(
        &self,
        text: &str,
        base: usize,
        (start, limit): (usize, usize),
        skip_empty: bool,
        m: &mut Match,
        f: &mut impl FnMut(Range<usize>, &str) -> ControlFlow<()>,
    ) -> LineOut {
        let pieces = replace_iteratively(
            text,
            start,
            limit,
            skip_empty,
            self.matcher,
            self.want_groups,
            |hit, out| {
                m.range = base + hit.range.start..base + hit.range.end;
                m.groups.clear();
                m.groups.extend(
                    hit.groups
                        .iter()
                        .map(|g| g.as_ref().map(|g| base + g.start..base + g.end)),
                );
                self.repl.expand(self.matcher, m, self.buf, self.eol, out);
            },
        );
        let mut empty_at = None;
        for (r, s) in &pieces {
            let range = base + r.start..base + r.end;
            empty_at = range.is_empty().then_some(range.start);
            if f(range, s).is_break() {
                return LineOut {
                    stopped: true,
                    empty_at,
                };
            }
        }
        LineOut {
            stopped: false,
            empty_at,
        }
    }
}

/// `range`（本文の位置）内の一致を行ごとに置換の繰返しで処理し、置換箇所（本文の範囲 → 挿入文字列）を
/// 前から順に `f` に渡す（重複しない昇順）。一致は `range` に収まるもののみ。範囲の端にかかる行も、行全体で照合する。
/// ウィンドウより長い行は、ウィンドウサイズごとに区切って（前に重なりを追加して文脈を参照させ）それぞれ置換するため、
/// 区切りをまたぐ一致は取得しない。`cancel` は行ごとに確認する
#[allow(clippy::too_many_arguments)]
pub fn for_each_iterative(
    buf: &TextBuffer,
    matcher: &Matcher,
    range: Range<usize>,
    cfg: WindowConfig,
    repl: &Replacement,
    eol: EolKind,
    cancel: &AtomicBool,
    mut f: impl FnMut(Range<usize>, &str) -> ControlFlow<()>,
) -> ScanEnd {
    let total = buf.len_bytes();
    let end = range.end.min(total);
    let start = range.start.min(end);
    let (r0, r1) = (buf.align_up(start), buf.align_down(end));
    if r0 > r1 {
        return ScanEnd::Completed;
    }
    let cx = Ctx {
        buf,
        matcher,
        repl,
        eol,
        want_groups: repl.uses_groups(),
    };
    let mut raw = String::new();
    let mut m = Match::default();
    let mut ls = buf.line_start(buf.line_of(r0));
    while ls <= r1 {
        if cancel.load(Ordering::Relaxed) {
            return ScanEnd::Canceled;
        }
        let (le, eoln) = line_extent(buf, ls);
        // 行の内容のうち、置換する範囲
        let (a, b) = (r0.max(ls), r1.min(le));
        if a <= b {
            let out = if le - ls <= cfg.window {
                let line = slice_in(buf, &mut raw, ls, le);
                cx.emit(line, ls, (a - ls, b - ls), false, &mut m, &mut f)
            } else {
                long_line(&cx, &cfg, (ls, le), (a, b), &mut raw, &mut m, &mut f)
            };
            if out.stopped {
                return ScanEnd::Stopped;
            }
        }
        if eoln == 0 {
            break;
        }
        ls = le + eoln;
    }
    ScanEnd::Completed
}

/// ウィンドウより長い行 `line`（本文の位置）の `own`（置換対象範囲）を、ウィンドウサイズごとに区切って置換する
fn long_line(
    cx: &Ctx<'_>,
    cfg: &WindowConfig,
    line: (usize, usize),
    own: (usize, usize),
    raw: &mut String,
    m: &mut Match,
    f: &mut impl FnMut(Range<usize>, &str) -> ControlFlow<()>,
) -> LineOut {
    let (ls, le) = line;
    let (a, b) = own;
    let buf = cx.buf;
    let mut s = a;
    let mut carried: Option<usize> = None;
    loop {
        // この区切りの終了位置。進めないほどウィンドウが小さい場合も、最低 1 文字は進める
        let e = if b - s <= cfg.window {
            b
        } else {
            let x = buf.align_down(s + cfg.window);
            if x > s { x } else { buf.align_up(s + 1).min(b) }
        };
        // 前後にオーバーラップを追加して文脈・先読みを参照させる（採用する一致は区切り内のみ）
        let from = buf.align_down(s.saturating_sub(cfg.overlap)).max(ls);
        let to = if e >= le {
            le
        } else {
            buf.align_up((e + cfg.overlap).min(le))
        };
        let text = slice_in(buf, raw, from, to);
        let out = cx.emit(text, from, (s - from, e - from), carried == Some(s), m, f);
        if out.stopped || e >= b {
            return out;
        }
        carried = out.empty_at.filter(|p| *p == e);
        s = e;
    }
}
