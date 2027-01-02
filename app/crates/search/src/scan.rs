//! 本文（チャンク列）の行単位走査と、照合単位の定義。
//!
//! 照合は「単位」ごとに行う。単位は次のいずれか。
//! - 非正規表現検索: チャンク内の、改行で終わる複数行（チャンクの `&str` をそのまま使用）
//! - 1 行（チャンク内に収まればチャンクの `&str`、またがる場合は作業用バッファにコピー）
//! - 超長大行のウィンドウ 1 つ（行長がウィンドウサイズを超える場合。担当範囲にオーバーラップを追加してコピー）
//!
//! 行の途中から検索する場合も行全体を haystack にして開始位置を指定する（`^` や後読みが正しい位置を参照するため）。
//! haystack にラウンドトリップしない SJIS の符号を表す文字が含まれるときだけ、本来の文字へ読み替えたコピーで照合し、
//! 一致位置は本文上の位置へ変換する。

use std::cell::Cell;
use std::ops::Range;

use memchr::memchr_iter;
use reppuu_core::{EolMode, TextBuffer, find_eol_with, rfind_eol_with};
use reppuu_encoding::base_char;

use crate::matcher::Matcher;

/// 超長大行のウィンドウ設定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowConfig {
    /// ウィンドウ 1 つのサイズ（バイト）。行長がこれを超えたらウィンドウをスライドして照合する
    pub window: usize,
    /// 担当範囲の前後に追加するオーバーラップ（バイト）。これより長い一致は、超長大行では見つからないことがある
    pub overlap: usize,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            window: 1 << 20,
            overlap: 64 << 10,
        }
    }
}

/// 担当範囲の最小長（オーバーラップが大きすぎても進行できるようにする）
const MIN_OWN: usize = 16;

impl WindowConfig {
    /// ウィンドウ 1 つの担当範囲の長さ
    pub(crate) fn own_len(&self) -> usize {
        self.window.saturating_sub(2 * self.overlap).max(MIN_OWN)
    }
}

/// 一致情報。範囲は本文上のバイト位置（ラウンドトリップしない SJIS の符号を表す文字も読み替え前のまま）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Match {
    /// 一致の全体
    pub range: Range<usize>,
    /// グループごとの範囲（`0` は全体）。グループを要求した場合のみ格納。一致しなかったグループは `None`
    pub groups: Vec<Option<Range<usize>>>,
}

/// 照合対象文字列。ラウンドトリップしない SJIS の符号を表す文字を読み替えた場合は、`marks` で本文位置へ変換する
pub(crate) struct Hay<'a> {
    pub text: &'a str,
    /// `text` の先頭に対応する本文位置
    base: usize,
    /// 読み替えた文字ごとの `(読み替え後文字列での終了位置, 元文字列での終了位置)`。
    /// 空なら読み替えなし
    marks: &'a [(usize, usize)],
}

impl Hay<'_> {
    /// `text` 内の位置を本文位置に変換する
    pub fn to_buf(&self, t: usize) -> usize {
        if self.marks.is_empty() {
            return self.base + t;
        }
        let i = self.marks.partition_point(|m| m.0 <= t);
        let (t0, o0) = if i == 0 { (0, 0) } else { self.marks[i - 1] };
        self.base + o0 + (t - t0)
    }

    /// 本文位置を `text` 内の位置に変換する
    pub fn text_pos(&self, p: usize) -> usize {
        let o = p - self.base;
        if self.marks.is_empty() {
            return o;
        }
        let i = self.marks.partition_point(|m| m.1 <= o);
        let (t0, o0) = if i == 0 { (0, 0) } else { self.marks[i - 1] };
        t0 + (o - o0)
    }
}

/// 再利用する作業用バッファ
#[derive(Default)]
pub(crate) struct TextScratch {
    /// チャンクをまたぐ行・ウィンドウのコピー
    raw: String,
    /// ラウンドトリップしない SJIS の符号を表す文字を読み替えたコピー
    trans: String,
    marks: Vec<(usize, usize)>,
}

#[derive(Default)]
pub(crate) struct Scratch {
    text: TextScratch,
    found: Match,
}

/// `a..b`（文字境界）を `out` の末尾に追加する
pub(crate) fn copy_range(buf: &TextBuffer, a: usize, b: usize, out: &mut String) {
    let mut pos = a;
    let mut ci = buf.chunk_index_at(a);
    while pos < b {
        let (Some(cs), Some(t)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
            break;
        };
        let end = b.min(cs + t.len());
        out.push_str(&t[pos - cs..end - cs]);
        pos = end;
        ci += 1;
    }
}

/// `a..b` の文字列を取得する。1 つのチャンクに収まれば借用し、またがる場合は `raw` にコピーする
pub(crate) fn slice_in<'a>(
    buf: &'a TextBuffer,
    raw: &'a mut String,
    a: usize,
    b: usize,
) -> &'a str {
    if a >= b {
        return "";
    }
    let ci = buf.chunk_index_at(a);
    if let (Some(cs), Some(t)) = (buf.chunk_start(ci), buf.chunk_str(ci))
        && b <= cs + t.len()
    {
        return &t[a - cs..b - cs];
    }
    raw.clear();
    copy_range(buf, a, b, raw);
    raw.as_str()
}

/// `src`（本文位置 `base` から）にラウンドトリップしない SJIS の符号を表す文字があれば、本来の文字に読み替えたコピーを作成する。
/// 無ければコピーしない（UTF-8 で先頭バイトが 0xF4 の文字のみを調べる）
pub(crate) fn translate<'a>(
    src: &'a str,
    base: usize,
    trans: &'a mut String,
    marks: &'a mut Vec<(usize, usize)>,
) -> Hay<'a> {
    marks.clear();
    let mut last = 0;
    let mut started = false;
    for i in memchr_iter(0xF4, src.as_bytes()) {
        // 0xF4 は先頭バイトなので、i は常に文字境界
        let Some(c) = src[i..].chars().next() else {
            continue;
        };
        let b = base_char(c);
        if b == c {
            continue;
        }
        if !started {
            trans.clear();
            started = true;
        }
        trans.push_str(&src[last..i]);
        trans.push(b);
        last = i + c.len_utf8();
        marks.push((trans.len(), last));
    }
    if !started {
        return Hay {
            text: src,
            base,
            marks: &[],
        };
    }
    trans.push_str(&src[last..]);
    Hay {
        text: trans.as_str(),
        base,
        marks: marks.as_slice(),
    }
}

/// 本文の `a..b`（文字境界）を照合用文字列に準備する
fn prepare<'a>(buf: &'a TextBuffer, ts: &'a mut TextScratch, a: usize, b: usize) -> Hay<'a> {
    let TextScratch { raw, trans, marks } = ts;
    let src = slice_in(buf, raw, a, b);
    translate(src, a, trans, marks)
}

/// 行頭 `ls` の行について、本文内容の終了位置（改行の手前）と改行のバイト長（本文末尾で改行が無ければ 0）を返す。
/// チャンクは CR と LF の間で分割されないため、チャンク末尾の CR は単独 CR の改行。
/// 本文のモードが `Unicode` なら、NEL・LS・PS も改行として扱う（長さは 2・3 バイト）
pub(crate) fn line_extent(buf: &TextBuffer, ls: usize) -> (usize, usize) {
    let total = buf.len_bytes();
    if ls >= total {
        return (total, 0);
    }
    let mut pos = ls;
    let mut ci = buf.chunk_index_at(ls);
    let mode = buf.eol_mode();
    while let (Some(cs), Some(t)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
        let bytes = &t.as_bytes()[pos - cs..];
        if let Some((p, n)) = find_eol_with(bytes, mode) {
            return (pos + p, n);
        }
        pos = cs + t.len();
        ci += 1;
    }
    (total, 0)
}

/// 走査位置。`ls` は行頭、`p` はここから先で始まる一致を探す位置（`ls <= p`）。
/// 超長大行の途中からの継続では `le`（行内容の終了位置）も保持する
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pos {
    pub ls: usize,
    pub p: usize,
    pub le: Option<usize>,
}

impl Pos {
    pub fn line_start(ls: usize) -> Pos {
        Pos {
            ls,
            p: ls,
            le: None,
        }
    }
}

/// 一致の開始位置・終了位置の上限
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// 一致の開始位置がこれ未満のもののみを採用する
    pub start_hi: usize,
    /// 一致の終了位置がこれ以下のもののみを採用する
    pub end_hi: usize,
}

/// 単位 1 つを走査した結果
pub(crate) struct Unit {
    /// 次の走査位置。`None` なら走査完了（本文末尾または上限に到達）
    pub next: Option<Pos>,
    /// 走査したバイト数（予算計算用）
    pub consumed: usize,
    /// `visit` が false を返して止まった
    pub stopped: bool,
}

/// `hay` の `from_t` 以降の一致を順に `visit` に渡す。`visit` が false を返したら true を返して停止する。
/// 一致の開始が `lim.start_hi` 以上、または終了が `lim.end_hi` を超えたら終了する。
/// `drop_right` が true なら、`hay` の右端に接する一致が出た時点で終了する（ウィンドウ右端が本来の行末でない場合）。
/// `skip_line` があり、`visit` が継続（true）を返す際に true になっていたら、そのフラグを下ろして `hay` 上の同じ行の残りをスキップする
/// （次の行頭から探す。1 行に 1 件分かれば足りる呼び出しを、1 文字ごとに一致する条件でも高速化する）
#[allow(clippy::too_many_arguments)]
fn run_matches(
    hay: &Hay,
    m: &Matcher,
    from_t: usize,
    start_hi: usize,
    end_hi: usize,
    drop_right: bool,
    want_groups: bool,
    skip_line: Option<&Cell<bool>>,
    eol_mode: EolMode,
    found: &mut Match,
    visit: &mut dyn FnMut(&Match) -> bool,
) -> bool {
    let mut t = from_t;
    loop {
        let groups = if want_groups {
            Some(&mut found.groups)
        } else {
            None
        };
        let Some(r) = m.search(hay.text, t, groups) else {
            return false;
        };
        let s = hay.to_buf(r.start);
        if s >= start_hi {
            return false;
        }
        if drop_right && r.end >= hay.text.len() {
            return false;
        }
        let e = hay.to_buf(r.end);
        if e > end_hi {
            return false;
        }
        found.range = s..e;
        if want_groups {
            for g in found.groups.iter_mut().flatten() {
                *g = hay.to_buf(g.start)..hay.to_buf(g.end);
            }
        }
        if !visit(found) {
            return true;
        }
        if skip_line.is_some_and(|c| c.replace(false)) {
            // 一致の終了位置から最初の改行の次へ進む（改行のバイト長分をスキップ。CRLF は 2 バイトとも）。
            // 改行が無ければ終了
            let rest = &hay.text.as_bytes()[r.end..];
            let Some((i, n)) = find_eol_with(rest, eol_mode) else {
                return false;
            };
            t = r.end + i + n;
            continue;
        }
        t = if r.end > r.start {
            r.end
        } else {
            // 長さ 0 の一致は 1 文字進めて、同じ位置で停止し続けないようにする
            match hay.text[r.end..].chars().next() {
                Some(c) => r.end + c.len_utf8(),
                None => return false,
            }
        };
    }
}

/// 超長大行 `ls..le` のウィンドウ 1 つを照合する。担当範囲は `own`（行末の長さ 0 の一致を担当するため `le + 1` まで指定可）。
/// ウィンドウは担当範囲の前後にオーバーラップを追加したもの（行端でクリップする）。
/// 開始位置が担当範囲内にある一致のみを採用する
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_window(
    buf: &TextBuffer,
    m: &Matcher,
    cfg: &WindowConfig,
    scratch: &mut Scratch,
    line: Range<usize>,
    own: Range<usize>,
    lim: &Limits,
    want_groups: bool,
    skip_line: Option<&Cell<bool>>,
    visit: &mut dyn FnMut(&Match) -> bool,
) -> bool {
    let (ls, le) = (line.start, line.end);
    let a = buf.align_down(own.start.saturating_sub(cfg.overlap).max(ls));
    let b = if own.end > le {
        le
    } else {
        buf.align_up((own.end + cfg.overlap).min(le))
    };
    let Scratch { text, found } = scratch;
    let hay = prepare(buf, text, a, b);
    // ウィンドウ右端が本来の行末でない場合、右端に接する一致は破棄する
    let drop_right = b < le;
    run_matches(
        &hay,
        m,
        hay.text_pos(own.start),
        own.end.min(lim.start_hi),
        lim.end_hi,
        drop_right,
        want_groups,
        skip_line,
        buf.eol_mode(),
        found,
        visit,
    )
}

/// `st` から単位 1 つを走査し、採用した一致を `visit` に渡す（`visit` は継続するなら true）
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_unit(
    buf: &TextBuffer,
    m: &Matcher,
    cfg: &WindowConfig,
    scratch: &mut Scratch,
    st: Pos,
    lim: &Limits,
    want_groups: bool,
    skip_line: Option<&Cell<bool>>,
    visit: &mut dyn FnMut(&Match) -> bool,
) -> Unit {
    let total = buf.len_bytes();
    let ls = st.ls;
    let end = Unit {
        next: None,
        consumed: 0,
        stopped: false,
    };
    if st.p >= lim.start_hi || ls > total {
        return end;
    }

    // 非正規表現検索: チャンク内の、改行で終わる複数行をまとめて照合する
    // （検索語に改行が含まれないため、結果は行単位に照合した場合と同一）
    if m.is_literal() && st.p == ls && st.le.is_none() && ls < total {
        let ci = buf.chunk_index_at(ls);
        if let (Some(cs), Some(t)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
            let off = ls - cs;
            if let Some((q, n)) = rfind_eol_with(&t.as_bytes()[off..], buf.eol_mode()) {
                let seg_end = off + q + n;
                let Scratch { text, found } = scratch;
                let TextScratch { trans, marks, .. } = text;
                let hay = translate(&t[off..seg_end], ls, trans, marks);
                let stopped = run_matches(
                    &hay,
                    m,
                    0,
                    lim.start_hi,
                    lim.end_hi,
                    false,
                    want_groups,
                    skip_line,
                    buf.eol_mode(),
                    found,
                    visit,
                );
                return Unit {
                    next: Some(Pos::line_start(cs + seg_end)),
                    consumed: seg_end - off,
                    stopped,
                };
            }
        }
    }

    let (le, eoln) = match st.le {
        Some(le) => (le, buf.eol_len_at(le)),
        None => line_extent(buf, ls),
    };
    let next_line = (eoln > 0).then(|| Pos::line_start(le + eoln));
    let consumed = (le + eoln - ls).max(1);
    // CRLF の途中など、行内容の終了位置より後ろから始まる場合
    if st.p > le {
        return Unit {
            next: next_line,
            consumed,
            stopped: false,
        };
    }

    if le - ls <= cfg.window {
        let Scratch { text, found } = scratch;
        let hay = prepare(buf, text, ls, le);
        let stopped = run_matches(
            &hay,
            m,
            hay.text_pos(st.p),
            lim.start_hi,
            lim.end_hi,
            false,
            want_groups,
            skip_line,
            buf.eol_mode(),
            found,
            visit,
        );
        return Unit {
            next: next_line,
            consumed,
            stopped,
        };
    }

    // 超長大行: 担当範囲 st.p..own_end を、前後にオーバーラップを追加したウィンドウで照合する
    let own_end = buf.align_up((st.p + cfg.own_len()).min(le));
    let last = own_end >= le;
    let own_hi = if last { le + 1 } else { own_end };
    // 採用した一致の最大終了位置。担当範囲の終わりをまたぐ一致があれば、次のウィンドウはその後ろから開始する
    // （同じ範囲に重なる一致の二重出力を防ぐため）
    let mut max_end = 0usize;
    let stopped = scan_window(
        buf,
        m,
        cfg,
        scratch,
        ls..le,
        st.p..own_hi,
        lim,
        want_groups,
        skip_line,
        &mut |found| {
            max_end = max_end.max(found.range.end);
            visit(found)
        },
    );
    let next_p = own_end.max(max_end);
    Unit {
        next: if last {
            next_line
        } else {
            Some(Pos {
                ls,
                p: next_p,
                le: Some(le),
            })
        },
        consumed: (next_p - st.p).max(1),
        stopped,
    }
}
