//! 矩形編集・インデントの計画生成。本文と選択状態だけから置換リストを算出する。
//!
//! 計画は `Env`(本文スナップショット・選択・桁計算)だけで算出できるため、対象行が多い操作はバックグラウンドスレッドで
//! 計画を作成し(`BigJob`)、UI スレッドで 1 回の編集として適用する(すべて置換と同じ構成)。
//! 対象行が少ない操作は `Editor` が UI スレッドで直接算出して適用する。
//!
//! 折り返さないときは、行を `line_start` で探さずに順に読み(`LineFeed`)、矩形の右の桁に着くまでしか読まない。

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_encoding::ConvertError;

use unicode_segmentation::UnicodeSegmentation;

use crate::boxsel::{BoxPos, BoxSel, IndentOptions};
use crate::buffer::{Line, TextBuffer};
use crate::bulk::{BulkBuilder, BulkEdit};
use crate::columns::{ColumnMetric, col_at, long_line_metric};
use crate::editor::{Command, Editor, ExecCtx, Outcome};
use crate::eol::{EolKind, EolMode, find_eol_with};
use crate::history::{History, Selection};
use crate::lineplan::LineOp;
use crate::wrap::{RowLayout, RowRef, Walker, WrapSpec};
use crate::wraprules::{WrapRules, flat_cols_of};

/// これ以上の行にかかる矩形・字下げは、裏で求める。UI のスレッドで直接行って 0.1 秒を超えない行数にした:
/// 計画を求める時間は 1 行あたり 0.4〜0.7 µs(半角 1 桁・タブ 4 桁の桁の数え方で、5万行の削除 18ms・コピー 13ms・字下げ 6ms)で、
/// 実際のフォントの桁計算で 2〜3 倍遅くなっても、5万行で約 50ms、その後の再描画(約 25ms)を含めても 0.1 秒に収まる
pub const BIG_ROWS: usize = 50_000;

/// 裏で求めるとき、中止を確かめる間隔(行)
pub(crate) const CANCEL_EVERY: usize = 4096;
/// 順に読むときの、1回に読む行数
const FEED_BATCH: usize = 256;
/// 切り詰めて読んだ行の終わりから、これだけ手前までの書記素だけを使う(続きで幅が変わるのを避ける。バイト)
const TRUNC_MARGIN: usize = 16;

/// 置換リスト(置換前の本文での範囲 → 挿入文字列。位置昇順)
pub(crate) type PieceList = Vec<(Range<usize>, String)>;

/// 選択対象の論理行範囲(インデントや整形・ソートなどの行操作で共通の判定規則)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineSpan {
    /// 最初の行
    pub first: usize,
    /// 最後の行(終わりが行頭なら、その行は含めない)
    pub last: usize,
    /// 選択が 2 つ以上の論理行にかかるか(終わりが行頭の行を含めて数える)
    pub multi: bool,
    /// 終わりが行頭にあって、その行を除いたか
    pub trimmed: bool,
}

/// 選択 `s..e` のかかる論理行。複数の論理行にかかるとき、選択の終わりが行頭ならその行は含めない
pub(crate) fn line_span(buf: &TextBuffer, s: usize, e: usize) -> LineSpan {
    let (first, raw_last) = (buf.line_of(s), buf.line_of(e));
    let multi = raw_last > first;
    let trimmed = multi && e == buf.line_start(raw_last);
    LineSpan {
        first,
        last: if trimmed { raw_last - 1 } else { raw_last },
        multi,
        trimmed,
    }
}

/// 表示行 1 つの書記素とその桁
pub(crate) struct RowCells {
    /// 表示行の内容の範囲(本文の先頭からのバイト位置。改行を含まない)
    pub range: Range<usize>,
    /// (書記素の先頭の位置, 桁, 桁数)。折り返さないとき、桁 `stop` に着いたあとの最初の 1 つまで
    pub cells: Vec<(usize, u32, u32)>,
    /// 表示行の桁数。桁 `stop` に着く前に終わっていれば正確、着いたときは `stop` 以上のどれか(読むのをやめた所)
    pub total: u32,
    /// 読み込んだ文字列と、本文内での先頭位置(本文を再参照せずに切り出すため)
    text: String,
    base: usize,
}

impl RowCells {
    /// 始まりの桁が [left, right) に入る書記素の範囲
    pub fn cut(&self, left: u32, right: u32) -> Range<usize> {
        let from = self
            .cells
            .iter()
            .find(|c| c.1 >= left)
            .map_or(self.range.end, |c| c.0);
        let to = self
            .cells
            .iter()
            .find(|c| c.1 >= right)
            .map_or(self.range.end, |c| c.0);
        from..to.max(from)
    }

    /// 桁 `col` に文字を入れる位置(桁が全角・タブの途中なら、その書記素の手前)。行の終わりより右は行末。
    /// 最初の書記素より左(折り返した行の字下げの部分)は、最初の書記素の手前
    pub fn insert_pos(&self, col: u32) -> usize {
        if col >= self.total {
            return self.range.end;
        }
        self.cells
            .iter()
            .rev()
            .find(|c| c.1 <= col)
            .or(self.cells.first())
            .map_or(self.range.end, |c| c.0)
    }

    /// 範囲 `r` の文字列を `out` の末尾に追加する。読み込み済み範囲に収まる場合はそこから、そうでなければ本文から取得する
    pub fn push_slice(&self, buf: &TextBuffer, r: Range<usize>, out: &mut String) {
        if r.start >= self.base && r.end <= self.base + self.text.len() {
            out.push_str(&self.text[r.start - self.base..r.end - self.base]);
        } else {
            out.push_str(&buf.slice(r));
        }
    }
}

/// 折り返さない普通の行 `line`(先頭の一部だけ読んだものでもよい)の書記素と桁。桁 `stop` に着いたあとの最初の 1 つまで読む。
/// 長い行や切り詰め範囲不足の場合は None(`row_cells` で再取得する)
fn cells_of_line(metric: &dyn ColumnMetric, line: Line, stop: u32) -> Option<RowCells> {
    if line.long {
        return None;
    }
    let mut cells = Vec::new();
    let mut col = 0u32;
    let mut reached = false;
    for (i, g) in line.text.grapheme_indices(true) {
        // 切り詰めた行の終わり近くの書記素は、続きで幅が変わりうるので使わない
        if line.truncated && i + g.len() + TRUNC_MARGIN > line.text.len() {
            return None;
        }
        let (cols, _) = metric.measure(g, col);
        let at_stop = col >= stop;
        cells.push((line.start + i, col, cols));
        col += cols;
        if at_stop {
            reached = true;
            break;
        }
    }
    if line.truncated && !reached {
        return None;
    }
    Some(RowCells {
        range: line.start..line.start + line.text.len(),
        cells,
        total: col,
        base: line.start,
        text: line.text,
    })
}

/// 表示行 `r` の書記素と桁。折り返さないときの長い行(区間に分けた行)は、桁 [left, stop) にかかる区間だけを読む
/// (行全体を読まない。`cells` はその区間の書記素だけ、`total` は行の桁数)。それ以外は、桁 `stop` に着いたあとの
/// 最初の 1 つまで読む(折り返しているときは表示行の中の桁)
pub(crate) fn row_cells(
    layout: &RowLayout,
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    spec: WrapSpec,
    r: RowRef,
    left: u32,
    stop: u32,
) -> RowCells {
    // 区間に分けた長い行は、桁そろえをしない数え方で数える
    let metric = if buf.long_line(buf.line_start(r.line)).is_some() {
        long_line_metric(metric)
    } else {
        metric
    };
    if !spec.is_on() {
        let start = buf.line_start(r.line);
        let range = start..buf.line_end(r.line);
        if let Some(ll) = buf.long_line(start) {
            let (off, col0, text) = ll.window(buf, left, stop.max(left + 1));
            let mut cells = Vec::new();
            let mut col = col0;
            for (i, g) in text.grapheme_indices(true) {
                let (cols, _) = metric.measure(g, col);
                cells.push((start + off + i, col, cols));
                col += cols;
            }
            return RowCells {
                range,
                cells,
                total: ll.total_cols(),
                text,
                base: start + off,
            };
        }
    }
    if let Some(w) = spec.width()
        && !layout.rules.is_current()
    {
        return row_cells_with_rules(layout, buf, metric, w, r, stop);
    }
    let range = if spec.is_on() {
        layout.row_range(r)
    } else {
        buf.line_start(r.line)..buf.line_end(r.line)
    };
    let text = buf.slice(range.clone());
    let mut cells = Vec::new();
    let mut col = 0;
    match spec.width() {
        Some(w) => {
            let mut walker = Walker::new(w, metric, 0);
            for (i, g) in text.grapheme_indices(true) {
                let at_stop = col >= stop;
                let p = walker.place(g);
                cells.push((range.start + i, p.col, p.cols));
                col = p.col + p.cols;
                if at_stop {
                    break;
                }
            }
        }
        None => {
            for (i, g) in text.grapheme_indices(true) {
                let at_stop = col >= stop;
                let (cols, _) = metric.measure(g, col);
                cells.push((range.start + i, col, cols));
                col += cols;
                if at_stop {
                    break;
                }
            }
        }
    }
    RowCells {
        base: range.start,
        range,
        cells,
        total: col,
        text,
    }
}

/// 折り返しルールが通常と異なる場合の `row_cells`。桁は字下げを加算した表示上の桁
/// (字下げ部分には書記素が無い)。`total` も字下げ加算後の桁
fn row_cells_with_rules(
    layout: &RowLayout,
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    w: u32,
    r: RowRef,
    stop: u32,
) -> RowCells {
    let line_start = buf.line_start(r.line);
    let (range, indent) = if let Some(s) = layout.row_span(r) {
        (line_start + s.start..line_start + s.end, s.indent)
    } else {
        let end = buf.line_end(r.line);
        (end..end, 0)
    };
    let text = buf.slice(range.clone());
    let usable = w.saturating_sub(indent);
    let mut cells = Vec::new();
    let mut flat = 0u32;
    for (i, g) in text.grapheme_indices(true) {
        let at_stop = indent + flat >= stop;
        let cols = flat_cols_of(metric, g, flat, usable);
        cells.push((range.start + i, indent + flat, cols));
        flat += cols;
        if at_stop {
            break;
        }
    }
    RowCells {
        base: range.start,
        range,
        cells,
        total: indent + flat,
        text,
    }
}

/// 桁の数え方を使わない計画(字下げ)のための仮の数え方
pub(crate) struct NoMetric;

impl ColumnMetric for NoMetric {
    fn measure(&self, _grapheme: &str, _col: u32) -> (u32, bool) {
        (1, false)
    }
}

pub(crate) static NO_METRIC: NoMetric = NoMetric;

/// 表示行 `r` の桁数(行末へ動くとき)。長い行(折り返さない)は、区間の情報から出す
pub(crate) fn row_total(
    layout: &RowLayout,
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    spec: WrapSpec,
    r: RowRef,
) -> u32 {
    let long = !spec.is_on() && buf.long_line(buf.line_start(r.line)).is_some();
    row_cells(
        layout,
        buf,
        metric,
        spec,
        r,
        0,
        if long { 1 } else { u32::MAX },
    )
    .total
}

/// 行を順に読む(折り返さないとき)。1 行ずつ `line_start` で探さず、続けて読む。普通の行は先頭の `cap` バイトまで
pub(crate) struct LineFeed<'a> {
    buf: &'a TextBuffer,
    next: usize,
    batch: std::vec::IntoIter<Line>,
    cap: usize,
}

impl<'a> LineFeed<'a> {
    pub(crate) fn new(buf: &'a TextBuffer, first: usize, cap: usize) -> Self {
        Self {
            buf,
            next: first,
            batch: Vec::new().into_iter(),
            cap,
        }
    }

    pub(crate) fn next_line(&mut self) -> Option<Line> {
        if let Some(l) = self.batch.next() {
            return Some(l);
        }
        let v = self.buf.lines_from(self.next, FEED_BATCH, self.cap);
        if v.is_empty() {
            return None;
        }
        self.next += v.len();
        self.batch = v.into_iter();
        self.batch.next()
    }
}

/// 状態の変化: 計画を当てたあとの矩形
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxAfter {
    /// 矩形を外す
    Clear,
    /// この矩形にして、選択を矩形の角から再計算する
    Set(BoxSel),
}

/// 書き換えの計画
pub(crate) struct Plan {
    pub pieces: PieceList,
    /// 当てたあとの選択(置換後の本文での位置)
    pub after: Selection,
    pub boxed: BoxAfter,
}

/// 計画算出に必要な環境(本文スナップショット・選択・矩形・桁計算)
#[derive(Clone, Copy)]
pub(crate) struct Env<'a> {
    pub buf: &'a TextBuffer,
    pub metric: &'a dyn ColumnMetric,
    pub wrap: WrapSpec,
    /// 折り返しの決まり
    pub rules: &'a WrapRules,
    pub boxsel: Option<BoxSel>,
    pub sel: Selection,
    pub indent: &'a IndentOptions,
    pub eol: EolKind,
    /// バックグラウンド算出時の中止フラグ
    pub cancel: Option<&'a AtomicBool>,
}

impl<'a> Env<'a> {
    pub(crate) fn canceled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Acquire))
    }

    pub(crate) fn layout(&self) -> RowLayout<'a> {
        RowLayout::new(self.buf, self.metric, self.wrap).with_rules(self.rules)
    }

    /// 表示行 `from` から順に、書記素と桁を読む(桁 `left`〜`stop` が要るとき)
    pub fn walker(&self, from: RowRef, left: u32, stop: u32) -> RowWalker<'a> {
        let env = *self;
        if self.wrap.is_on() {
            RowWalker {
                env,
                left,
                stop,
                cur: Some(from),
                feed: None,
            }
        } else {
            // 通常行は桁 stop に到達する見込みの長さだけ読む(不足した場合は再読み込みする)
            let cap = (stop as usize).saturating_mul(4).saturating_add(64);
            RowWalker {
                env,
                left,
                stop,
                cur: None,
                feed: Some(LineFeed::new(self.buf, from.line, cap)),
            }
        }
    }

    /// 矩形のかかる表示行を上から順に読む。`f` が false を返したら止める。中止されたら false
    fn each_box_row(
        &self,
        bs: &BoxSel,
        left: u32,
        stop: u32,
        mut f: impl FnMut(&RowCells),
    ) -> bool {
        let mut w = self.walker(bs.top(), left, stop);
        let (bottom, mut n) = (bs.bottom(), 0usize);
        while let Some((r, rc)) = w.next_row() {
            if r > bottom {
                break;
            }
            f(&rc);
            n += 1;
            if n % CANCEL_EVERY == 0 && self.canceled() {
                return false;
            }
        }
        true
    }

    // ---- コピー ----

    /// 矩形内の文字列: 各表示行にある矩形内の文字を、行ごとに CRLF でつなぐ(最後の行の後ろにも CRLF)。
    /// 矩形が無い・中止されたときは None
    pub fn box_text(&self) -> Option<String> {
        let bs = self.boxsel?;
        let mut out = String::new();
        let ok = self.each_box_row(&bs, bs.left(), bs.right() + 1, |rc| {
            let cut = rc.cut(bs.left(), bs.right());
            rc.push_slice(self.buf, cut, &mut out);
            out.push_str("\r\n");
        });
        ok.then_some(out)
    }

    // ---- 削除・入力・貼り付け ----

    /// 矩形を消す計画。行はつなげない。キャレットは矩形の左上、矩形は外す
    pub fn plan_box_delete(&self) -> Option<Plan> {
        let bs = self.boxsel?;
        let (left, right) = (bs.left(), bs.right());
        let mut del = PieceList::new();
        let mut top_left = None;
        let ok = self.each_box_row(&bs, left, right + 1, |rc| {
            if top_left.is_none() {
                top_left = Some(rc.insert_pos(left));
            }
            let cut = rc.cut(left, right);
            if !cut.is_empty() {
                del.push((cut, String::new()));
            }
        });
        if !ok {
            return None;
        }
        let at = top_left.unwrap_or(0);
        let after = Selection::at(shift(&del, at));
        Some(Plan {
            pieces: del,
            after,
            boxed: BoxAfter::Clear,
        })
    }

    /// 矩形の各行の左の桁に文字列を入れる計画(行の終わりより右に矩形がある行には入れない)。
    /// 入れたあと、矩形を入れた幅だけ右へずらす
    pub fn plan_box_insert(&self, text: &str) -> Option<Plan> {
        let bs = self.boxsel?;
        if text.is_empty() {
            return None;
        }
        let left = bs.left();
        let mut pieces = PieceList::new();
        let ok = self.each_box_row(&bs, left, left + 1, |rc| {
            if rc.total >= left {
                let p = rc.insert_pos(left);
                pieces.push((p..p, text.to_string()));
            }
        });
        if !ok {
            return None;
        }
        // 入れた文字列の桁数(タブは左の桁から数える)
        let mut col = left;
        for g in text.graphemes(true) {
            col += self.metric.measure(g, col).0;
        }
        let w = col - left;
        let moved = BoxSel {
            anchor: BoxPos {
                row: bs.anchor.row,
                col: bs.anchor.col + w,
            },
            caret: BoxPos {
                row: bs.caret.row,
                col: bs.caret.col + w,
            },
        };
        Some(Plan {
            pieces,
            after: self.sel,
            boxed: BoxAfter::Set(moved),
        })
    }

    /// 矩形貼り付けの計画。選択があれば先に消し、その左上から、文字列の行を 1 行ずつ下へ、キャレットの桁に入れる。
    /// 短い行は半角空白で桁まで埋め、行が足りなければ入力改行コードで足す。貼ったあと、キャレットは貼り始めの位置
    pub fn plan_paste_box(&self, text: &str) -> Option<Plan> {
        let buf = self.buf;
        let segs = split_lines_with(text, buf.eol_mode());
        // 貼り始めの位置と桁、先に消すもの(元の本文での範囲)
        let mut del = PieceList::new();
        let (start_pos, col);
        if let Some(bs) = self.boxsel {
            let (left, right) = (bs.left(), bs.right());
            let mut p0 = None;
            let ok = self.each_box_row(&bs, left, right + 1, |rc| {
                if p0.is_none() {
                    p0 = Some(rc.insert_pos(left));
                }
                let cut = rc.cut(left, right);
                if !cut.is_empty() {
                    del.push((cut, String::new()));
                }
            });
            if !ok {
                return None;
            }
            start_pos = p0.unwrap_or(0);
            col = left;
        } else {
            let s = self.sel.start();
            if !self.sel.is_empty() {
                del.push((s..self.sel.end(), String::new()));
            }
            start_pos = s;
            col = col_at(buf, self.metric, buf.line_of(s), s);
        }
        // 消したあとの本文で、挿入の位置を求める
        let b1 = if del.is_empty() {
            None
        } else {
            Some(buf.replaced(del.iter().map(|(r, t)| (r.clone(), t.as_str()))))
        };
        let b1_ref: &TextBuffer = b1.as_ref().unwrap_or(buf);
        let env1 = Env {
            buf: b1_ref,
            ..*self
        };
        let (row0, _) = env1
            .layout()
            .locate(start_pos.min(b1_ref.len_bytes()), false);
        let eol = self.eol.as_str();
        let mut walker = env1.walker(row0, col, col + 1);
        let mut ins: Vec<(usize, String)> = Vec::new();
        let mut tail = String::new();
        let mut at_end = false;
        for (i, seg) in segs.iter().enumerate() {
            if i % CANCEL_EVERY == CANCEL_EVERY - 1 && self.canceled() {
                return None;
            }
            let rc = if at_end {
                None
            } else {
                walker.next_row().map(|(_, rc)| rc)
            };
            let Some(rc) = rc else {
                // 文書末を超えた: 行を追加する
                at_end = true;
                tail.push_str(eol);
                tail.push_str(&spaces(col));
                tail.push_str(seg);
                continue;
            };
            if seg.is_empty() {
                continue;
            }
            let (p, pad) = if rc.total < col {
                (rc.range.end, spaces(col - rc.total))
            } else {
                (rc.insert_pos(col), String::new())
            };
            ins.push((p, format!("{pad}{seg}")));
        }
        if !tail.is_empty() {
            let end = b1_ref.len_bytes();
            match ins.last_mut() {
                Some((p, t)) if *p == end => t.push_str(&tail),
                _ => ins.push((end, tail)),
            }
        }
        let pieces = compose(&del, ins);
        let after = Selection::at(shift(&pieces, start_pos));
        Some(Plan {
            pieces,
            after,
            boxed: BoxAfter::Clear,
        })
    }

    /// 矩形を消して、その左上に `text` を入れる計画(矩形選択中の Enter、矩形でない文字列の貼り付け)。
    /// キャレットは入れた文字列の後ろ
    pub fn plan_box_replace(&self, text: &str) -> Option<Plan> {
        let bs = self.boxsel?;
        let (left, right) = (bs.left(), bs.right());
        let mut del = Vec::new();
        let mut top_left = None;
        let ok = self.each_box_row(&bs, left, right + 1, |rc| {
            if top_left.is_none() {
                top_left = Some(rc.insert_pos(left));
            }
            let cut = rc.cut(left, right);
            if !cut.is_empty() {
                del.push(cut);
            }
        });
        if !ok {
            return None;
        }
        let at = top_left.unwrap_or(0);
        let del: PieceList = del.into_iter().map(|r| (r, String::new())).collect();
        let pieces = compose(&del, vec![(at, text.to_string())]);
        // 消す範囲は挿入位置以降なので、挿入位置の前の増減は無い
        Some(Plan {
            pieces,
            after: Selection::at(at + text.len()),
            boxed: BoxAfter::Clear,
        })
    }

    // ---- 字下げ ----

    /// 2 行以上の選択の字下げ(Tab・Space)と逆字下げ(Shift+Tab・Shift+Space)の計画。
    /// 対象の行: 選択のかかる論理行。終わりが行頭ならその行は除く。空の行には入れない。
    /// あとで、対象行の全体(先頭行の頭から、最終行の次の行頭まで)を選んだままにする
    pub fn plan_indent(&self, space: bool, reverse: bool) -> Option<Plan> {
        let buf = self.buf;
        let (s, e) = (self.sel.start(), self.sel.end());
        if self.boxsel.is_some() || self.sel.is_empty() {
            return None;
        }
        let span = line_span(buf, s, e);
        if !span.multi {
            return None;
        }
        let (l0, l1, e_at_start) = (span.first, span.last, span.trimmed);
        let tab_w = self.indent.tab_width.max(1) as usize;
        let ins_text = if space {
            " ".to_string()
        } else if self.indent.replace_tabs {
            " ".repeat(tab_w)
        } else {
            "\t".to_string()
        };
        // 行の先頭の数バイトだけ読めばよい(逆字下げは、消す空白の数を見る)
        let mut feed = LineFeed::new(buf, l0, if reverse { tab_w + 1 } else { 1 });
        let mut pieces = PieceList::new();
        for line_no in l0..=l1 {
            if (line_no - l0) % CANCEL_EVERY == CANCEL_EVERY - 1 && self.canceled() {
                return None;
            }
            let line = feed.next_line()?;
            let ls = line.start;
            // 空の行(内容が無く、長い行でもない)には入れない
            if line.text.is_empty() && !line.truncated && !line.long {
                continue;
            }
            if !reverse {
                pieces.push((ls..ls, ins_text.clone()));
                continue;
            }
            // 長い行は先頭を読んでいないので、本文から見る
            let head: std::borrow::Cow<[u8]> = if line.long {
                let le = buf.line_end(line_no);
                let n = (le - ls).min(tab_w + 1);
                std::borrow::Cow::Owned((0..n).filter_map(|i| buf.byte_at(ls + i)).collect())
            } else {
                std::borrow::Cow::Borrowed(line.text.as_bytes())
            };
            let n = if space {
                usize::from(head.first() == Some(&b' '))
            } else if head.first() == Some(&b'\t') {
                1
            } else {
                head.iter().take(tab_w).take_while(|&&b| b == b' ').count()
            };
            // 字下げの文字として設定した文字(「その他のインデント対象文字」)も 1 文字消す
            let n = if n == 0 && !self.indent.extra_chars.is_empty() && !line.long {
                line.text
                    .chars()
                    .next()
                    .filter(|c| self.indent.extra_chars.contains(*c))
                    .map_or(0, char::len_utf8)
            } else {
                n
            };
            if n > 0 {
                pieces.push((ls..ls + n, String::new()));
            }
        }
        if pieces.is_empty() {
            return None;
        }
        let start = buf.line_start(l0);
        let end = if e_at_start {
            e
        } else if l1 + 1 < buf.len_lines() {
            buf.line_start(l1 + 1)
        } else {
            buf.len_bytes()
        };
        let after = Selection {
            anchor: shift(&pieces, start),
            caret: shift(&pieces, end),
        };
        Some(Plan {
            pieces,
            after,
            boxed: BoxAfter::Clear,
        })
    }
}

/// 表示行を上から順に 1 つずつ読む(`Env::walker`)
pub(crate) struct RowWalker<'a> {
    env: Env<'a>,
    left: u32,
    stop: u32,
    /// 折り返しているとき: 次に返す表示行
    cur: Option<RowRef>,
    /// 折り返さないとき: 行の供給
    feed: Option<LineFeed<'a>>,
}

impl RowWalker<'_> {
    /// 次の表示行と、その書記素・桁。文書の終わりを過ぎたら None
    pub fn next_row(&mut self) -> Option<(RowRef, RowCells)> {
        let env = self.env;
        if let Some(feed) = &mut self.feed {
            let line = feed.next_line()?;
            let r = RowRef {
                line: line.number,
                row: 0,
            };
            let rc = cells_of_line(env.metric, line, self.stop).unwrap_or_else(|| {
                let layout = env.layout();
                row_cells(
                    &layout, env.buf, env.metric, env.wrap, r, self.left, self.stop,
                )
            });
            return Some((r, rc));
        }
        let r = self.cur?;
        let layout = env.layout();
        let rc = row_cells(
            &layout, env.buf, env.metric, env.wrap, r, self.left, self.stop,
        );
        let next = layout.step(r, 1);
        self.cur = (next != r).then_some(next);
        Some((r, rc))
    }
}

/// 文字列を矩形貼り付けの行に分ける(CRLF・LF・CR のどれも区切り。最後の区切りの後ろの空は数えない)。
/// 改行の範囲は `mode`(`Unicode` なら NEL・LS・PS も区切り)
pub(crate) fn split_lines_with(text: &str, mode: EolMode) -> Vec<&str> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut start = 0;
    while let Some((p, n)) = find_eol_with(&b[start..], mode) {
        out.push(&text[start..start + p]);
        start += p + n;
    }
    if start < text.len() || out.is_empty() {
        out.push(&text[start..]);
    }
    out
}

/// 文字列の行の数(`split_lines_with` の長さ。文字列を作らずに数える。改行の範囲は `mode`)
pub(crate) fn count_lines_with(text: &str, mode: EolMode) -> usize {
    let b = text.as_bytes();
    let (mut n, mut start) = (0usize, 0usize);
    while let Some((p, len)) = find_eol_with(&b[start..], mode) {
        n += 1;
        start += p + len;
    }
    if start < text.len() || n == 0 {
        n + 1
    } else {
        n
    }
}

/// 元の本文での削除範囲の並びと、削除後の本文での挿入並び(位置順)を、元の本文に対する置換並びにまとめる
fn compose(del: &PieceList, ins: Vec<(usize, String)>) -> PieceList {
    let mut out = Vec::with_capacity(del.len() + ins.len());
    let (mut di, mut rem) = (0usize, 0usize);
    for (p, text) in ins {
        while di < del.len() && del[di].0.start - rem < p {
            rem += del[di].0.len();
            out.push((del[di].0.clone(), String::new()));
            di += 1;
        }
        if di < del.len() && del[di].0.start - rem == p {
            rem += del[di].0.len();
            out.push((del[di].0.clone(), text));
            di += 1;
        } else {
            out.push((p + rem..p + rem, text));
        }
    }
    for d in &del[di..] {
        out.push((d.0.clone(), String::new()));
    }
    out
}

/// 置換リスト適用後の位置: 先頭が `pos` より前の置換による増減を加算する
pub(crate) fn shift(pieces: &PieceList, pos: usize) -> usize {
    let mut p = pos as isize;
    for (r, t) in pieces {
        if r.start >= pos {
            break;
        }
        p += t.len() as isize - r.len() as isize;
    }
    p.max(0) as usize
}

/// 桁数 `n` の半角空白
pub(crate) fn spaces(n: u32) -> String {
    " ".repeat(n as usize)
}

/// 置換リストから Undo 記録を作成する。中止されたら Err、大きすぎて記録できなければ Ok(None)
pub(crate) fn make_bulk(
    buf: &TextBuffer,
    pieces: &PieceList,
    cancel: Option<&AtomicBool>,
) -> Result<Option<BulkEdit>, ()> {
    let mut builder = BulkBuilder::new();
    for (i, (r, t)) in pieces.iter().enumerate() {
        if i % CANCEL_EVERY == CANCEL_EVERY - 1 && cancel.is_some_and(|c| c.load(Ordering::Acquire))
        {
            return Err(());
        }
        builder.push(r.clone(), &buf.slice(r.clone()), t);
    }
    Ok(builder.finish())
}

// ---- 裏で求める大きな操作 ----

/// バックグラウンド実行対象の操作
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BigOp {
    /// 矩形のコピー
    BoxCopy,
    /// 矩形の切り取り(コピーしてから消す)
    BoxCut,
    /// 矩形の削除(Delete・Backspace など。確認のあとにやり直すための `Command`)
    BoxDelete(Command),
    /// 矩形の各行の左の桁に入れる
    BoxInsert(String),
    /// 矩形貼り付け
    BoxPaste(String),
    /// 2 行以上の選択の字下げ・逆字下げ
    Indent { space: bool, reverse: bool },
    /// 行の操作・整形・変換。`upstream` は、キャレットが表示行の終わりにあるか
    Line { op: LineOp, upstream: bool },
}

impl BigOp {
    /// 文書を書き換える操作か(コピーは書き換えない)
    pub fn edits(&self) -> bool {
        !matches!(self, BigOp::BoxCopy)
    }
}

/// 選択がこのバイト数以上なら、行数が少なくても裏で求める
pub const BIG_BYTES: usize = 16 * 1024 * 1024;

/// バックグラウンド算出リクエスト(本文スナップショットとその時点の選択)
pub struct BigJob {
    op: BigOp,
    buf: TextBuffer,
    boxsel: Option<BoxSel>,
    sel: Selection,
    indent: IndentOptions,
    eol: EolKind,
    wrap: WrapSpec,
    rules: WrapRules,
    /// 元に戻すの記録の上限(`History::limit`)
    limit: usize,
}

/// バックグラウンド算出した編集結果
pub struct BigEdit {
    /// 切り取りのとき、コピーした文字列
    pub text: Option<String>,
    pub new_buffer: TextBuffer,
    /// 元に戻すの記録。大きすぎる(`too_big`)ときは None
    pub bulk: Option<BulkEdit>,
    /// 元に戻すの記録が上限を超える(当てる前に確認が要る)
    pub too_big: bool,
    pub after: Selection,
    pub boxed: BoxAfter,
}

/// バックグラウンド算出結果
pub enum BigDone {
    /// 中止された
    Canceled,
    /// コピーした文字列
    Text(String),
    /// 本文は変わらない。`text`(切り取りでコピーした文字列)があればクリップボードへ置き、
    /// `after` があれば選択をそこへ置き、`clear_box` なら矩形を外す
    NoEdit {
        text: Option<String>,
        after: Option<Selection>,
        clear_box: bool,
    },
    Edit(Box<BigEdit>),
    /// 文字コード変換で、変換できない文字があった(本文は変わらない)
    Failed(ConvertError),
}

impl BigJob {
    pub(crate) fn new(op: BigOp, buf: TextBuffer, env: &Env, limit: usize) -> Self {
        Self {
            op,
            buf,
            boxsel: env.boxsel,
            sel: env.sel,
            indent: env.indent.clone(),
            eol: env.eol,
            wrap: env.wrap,
            rules: env.rules.clone(),
            limit,
        }
    }

    pub fn op(&self) -> &BigOp {
        &self.op
    }

    /// 計画を実行する(バックグラウンドスレッドから呼ぶ)。`metric` は UI と同じ桁計算、`cancel` が立ったら Canceled
    pub fn run(&self, metric: &dyn ColumnMetric, cancel: &AtomicBool) -> BigDone {
        let env = Env {
            buf: &self.buf,
            metric,
            wrap: self.wrap,
            rules: &self.rules,
            boxsel: self.boxsel,
            sel: self.sel,
            indent: &self.indent,
            eol: self.eol,
            cancel: Some(cancel),
        };
        let canceled = || cancel.load(Ordering::Acquire);
        // (計画, 切り取りでコピーする文字列, 書き換えが無いときに選択を動かすか, 矩形を外すか)
        let (plan, text, move_sel, clear_box) = match &self.op {
            BigOp::BoxCopy => {
                return match env.box_text() {
                    Some(t) => BigDone::Text(t),
                    None => none_or_canceled(canceled()),
                };
            }
            BigOp::BoxCut => {
                let Some(t) = env.box_text() else {
                    return none_or_canceled(canceled());
                };
                (env.plan_box_delete(), Some(t), true, true)
            }
            BigOp::BoxDelete(_) => (env.plan_box_delete(), None, true, true),
            BigOp::BoxInsert(t) => (env.plan_box_insert(t), None, false, false),
            BigOp::BoxPaste(t) => (env.plan_paste_box(t), None, false, true),
            BigOp::Indent { space, reverse } => {
                (env.plan_indent(*space, *reverse), None, false, false)
            }
            BigOp::Line { op, upstream } => match env.plan_line_op(*op, *upstream) {
                Ok(plan) => (plan, None, false, false),
                Err(e) => return BigDone::Failed(e),
            },
        };
        let Some(plan) = plan else {
            return none_or_canceled(canceled());
        };
        // 書き換えが無いとき(矩形の外だけ、など)
        if plan
            .pieces
            .iter()
            .all(|(r, t)| r.is_empty() && t.is_empty())
        {
            return BigDone::NoEdit {
                text,
                after: move_sel.then_some(plan.after),
                clear_box,
            };
        }
        let bulk = match make_bulk(&self.buf, &plan.pieces, Some(cancel)) {
            Ok(b) => b,
            Err(()) => return BigDone::Canceled,
        };
        let too_big = bulk
            .as_ref()
            .is_none_or(|b| History::new(self.limit).exceeds_limit(b.bytes()));
        if canceled() {
            return BigDone::Canceled;
        }
        let new_buffer = self
            .buf
            .replaced(plan.pieces.iter().map(|(r, t)| (r.clone(), t.as_str())));
        BigDone::Edit(Box::new(BigEdit {
            text,
            new_buffer,
            bulk: if too_big { None } else { bulk },
            too_big,
            after: plan.after,
            boxed: plan.boxed,
        }))
    }
}

impl Editor {
    /// 矩形のかかる表示行の数(折り返しているときは、`BIG_ROWS` を超えたら `BIG_ROWS`)。矩形が無ければ None
    fn box_row_count(&self, ctx: &ExecCtx) -> Option<usize> {
        let bs = self.boxsel?;
        if !ctx.wrap.is_on() {
            return Some(bs.bottom().line.saturating_sub(bs.top().line) + 1);
        }
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        Some(
            layout
                .distance(bs.top(), bs.bottom(), BIG_ROWS as u64)
                .map_or(BIG_ROWS, |d| d.unsigned_abs() as usize + 1),
        )
    }

    /// コマンド `cmd` が、矩形・字下げの操作として裏へ回せるものなら、その操作(行数の多さは `is_big` で見る)。
    /// 矩形選択中の削除・Tab・Space は矩形の操作、2 行以上の選択の Tab・Space・Shift+Tab・Shift+Space は字下げ
    pub fn big_op_for(&self, cmd: Command, ctx: &ExecCtx) -> Option<BigOp> {
        if self.boxsel.is_some() {
            return match cmd {
                Command::Backspace
                | Command::Delete
                | Command::DeleteWordLeft
                | Command::DeleteWordRight => Some(BigOp::BoxDelete(cmd)),
                Command::Tab
                | Command::Indent {
                    space: false,
                    reverse: false,
                } => Some(BigOp::BoxInsert(self.tab_text(ctx, self.box_top_left(ctx)))),
                Command::Indent {
                    space: true,
                    reverse: false,
                } => Some(BigOp::BoxInsert(" ".to_string())),
                _ => None,
            };
        }
        match cmd {
            Command::Tab if self.has_multiline_selection() => Some(BigOp::Indent {
                space: false,
                reverse: false,
            }),
            Command::Indent { space, reverse } => Some(BigOp::Indent { space, reverse }),
            _ => None,
        }
    }

    /// 打った(確定した)文字列が、矩形の各行への入力として裏へ回せるものなら、その操作
    pub fn big_op_for_text(&self, text: &str) -> Option<BigOp> {
        (self.boxsel.is_some() && !text.is_empty()).then(|| BigOp::BoxInsert(text.to_string()))
    }

    /// 操作が、裏で求めるほど行数の多いものか(`BIG_ROWS` 行以上。前提の矩形・選択が無ければ false)
    pub fn is_big(&self, op: &BigOp, ctx: &ExecCtx) -> bool {
        let rows = match op {
            BigOp::BoxCopy | BigOp::BoxCut | BigOp::BoxDelete(_) | BigOp::BoxInsert(_) => {
                self.box_row_count(ctx)
            }
            BigOp::BoxPaste(text) => {
                let lines = count_lines_with(text, self.doc.buffer.eol_mode());
                Some(self.box_row_count(ctx).unwrap_or(0).max(lines))
            }
            BigOp::Indent { .. } => self.has_multiline_selection().then(|| {
                let buf = &self.doc.buffer;
                buf.line_of(self.sel.end()) - buf.line_of(self.sel.start()) + 1
            }),
            BigOp::Line { .. } => {
                // 選択のかかる行の数(矩形は表示行の数)。選択が大きいときは行数が少なくても裏で求める
                if self.boxsel.is_some() {
                    self.box_row_count(ctx)
                } else if self.sel.is_empty() {
                    None
                } else if self.sel.len() >= BIG_BYTES {
                    Some(BIG_ROWS)
                } else {
                    let buf = &self.doc.buffer;
                    Some(buf.line_of(self.sel.end()) - buf.line_of(self.sel.start()) + 1)
                }
            }
        };
        rows.is_some_and(|n| n >= BIG_ROWS)
    }

    /// 行の操作・整形・変換 `op` が、裏へ回せるものなら、その操作
    pub fn big_op_for_line(&self, op: &LineOp) -> BigOp {
        BigOp::Line {
            op: *op,
            upstream: self.caret_upstream,
        }
    }

    /// バックグラウンド算出リクエストを作成する(本文のチャンクは共有し、構造のみ複製)
    pub fn big_job(&self, op: BigOp, ctx: &ExecCtx) -> BigJob {
        let env = self.env(ctx, None);
        BigJob::new(op, self.doc.buffer.clone(), &env, self.history.limit())
    }

    /// バックグラウンド算出した編集結果を当てる(1 回の元に戻す単位。本文は入れ替えるだけ)。`edit.bulk` が None なら履歴を捨てる
    pub fn apply_big(&mut self, edit: BigEdit, ctx: &ExecCtx) -> Outcome {
        let out = self.apply_bulk(edit.new_buffer, edit.bulk, edit.after);
        self.set_box_after(edit.boxed, ctx);
        out
    }

    /// バックグラウンド算出結果が「本文は変わらない」だったとき: 選択を動かし、矩形を外す
    pub fn apply_big_noedit(&mut self, after: Option<Selection>, clear_box: bool) -> Outcome {
        let before_box = self.boxsel;
        let mut moved = self.collapse_cursors();
        if let Some(a) = after {
            moved |= self.sel != a;
            self.sel = a;
            self.history.break_group();
        }
        if clear_box {
            self.boxsel = None;
        }
        Outcome {
            moved: moved || (clear_box && before_box.is_some()),
            ..Outcome::default()
        }
    }
}

fn none_or_canceled(canceled: bool) -> BigDone {
    if canceled {
        BigDone::Canceled
    } else {
        BigDone::NoEdit {
            text: None,
            after: None,
            clear_box: false,
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/boxplan/tests.rs"]
mod tests;
