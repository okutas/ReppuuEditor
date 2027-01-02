//! シンタックスハイライトの呼び出し口。描画する行(または長い行の部分ウィンドウ)ごとに、
//! 行頭状態から色範囲を算出して `view` に返す。
//!
//! 行頭状態は、チェックポイント表(`hlstate.rs`)の直近エントリから前方スキャンして求める。
//! 1 回の描画パス内では先頭行で 1 度だけスキャンし、後続行は直前の行末状態を引き継ぐ
//! (行ごとに再計算しない)。チェックポイントから 1MB を超えて離れた箇所は仮に「通常」状態として扱う。

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use reppuu_core::{Document, TextBuffer};
use reppuu_platform::{ColorItem, Palette};
use reppuu_syntax::{
    HUE_COUNT, Highlighter, Hue, LineState, Mark, Scan, Span, StateTable, TextSource, count,
};
use reppuu_view::{HighlightQuery, StyleSpan};

use crate::app::Win;

/// UI スレッドでチェックポイントから前方スキャンする量の上限(バイト)。これを超える箇所は仮に「通常」とする
const COUNT_LIMIT: usize = 1024 * 1024;
/// 長い行のウィンドウを色分けする際に前後へ加えるオーバーラップ(バイト)。境界で語や URL が途切れないための余白
const OVERLAP: usize = 512;
/// 長い行のウィンドウを色分けする際に後方へ追加で先読みする量(バイト)。折り返した長い行を表示行ごとに
/// 問い合わせる際、後続の表示行が同じ計算結果で済むようにする
const AHEAD: usize = 16 * 1024;

/// 指定位置から URL を検出する際、行全体をスキャンする行長上限(バイト)。これを超える行は位置前後のウィンドウのみをスキャンする
const URL_LINE_MAX: usize = 64 * 1024;
/// 長い行から URL を検出する際の位置前後ウィンドウ長(バイト)
const URL_WINDOW: usize = 4 * 1024;

/// 本文を `TextSource` として読む
pub(crate) struct BufSource<'a>(pub &'a TextBuffer);

impl TextSource for BufSource<'_> {
    fn len(&self) -> usize {
        self.0.len_bytes()
    }

    fn read(&self, from: usize, to: usize) -> String {
        self.0.slice(from..to)
    }

    fn align_down(&self, pos: usize) -> usize {
        self.0.align_down(pos)
    }
}

/// 位置 `pos` の色分けの途中の状態を、`from` から前向きに数えて求める
fn count_from(hl: &Highlighter, buf: &TextBuffer, from: Mark, pos: usize) -> Scan {
    let (mut at, mut scan) = (from.pos, from.scan);
    count(
        hl,
        &BufSource(buf),
        &mut at,
        &mut scan,
        pos,
        true,
        &mut |_, _| true,
    );
    scan
}

/// 位置 `pos` を仮状態で描画した際、正しく描画できるようになる検証済み位置
/// (ここまで検証が進めば、直近チェックポイントからのスキャン量が上限内に収まる)
pub(crate) fn provisional_need(pos: usize) -> usize {
    pos.saturating_sub(COUNT_LIMIT)
}

/// 仮状態で描画した箇所(`need`)を、検証済み位置が `verified` に達したタイミングで再描画すべきか
pub(crate) fn repaint_due(need: Option<usize>, verified: usize) -> bool {
    need.is_some_and(|n| verified >= n)
}

/// 位置 `pos` での途中状態。チェックポイント表の直近エントリからスキャンする。
/// チェックポイントが遠すぎる(スキャン量が上限を超える)場合は None
pub(crate) fn scan_at(
    hl: &Highlighter,
    table: Option<&StateTable>,
    buf: &TextBuffer,
    pos: usize,
) -> Option<Scan> {
    scan_within(hl, table, buf, pos, COUNT_LIMIT)
}

/// `scan_at` の、数える量の上限を指定する版
fn scan_within(
    hl: &Highlighter,
    table: Option<&StateTable>,
    buf: &TextBuffer,
    pos: usize,
    limit: usize,
) -> Option<Scan> {
    let mark = table.map_or(Mark::ORIGIN, |t| t.nearest(pos));
    (pos - mark.pos <= limit).then(|| count_from(hl, buf, mark, pos))
}

/// 行頭の状態の求め方
struct LineStarts<'a> {
    buf: &'a TextBuffer,
    hl: &'a Highlighter,
    table: Option<&'a StateTable>,
    /// 仮状態を使ったとき、正しく描けるようになる検証済み位置(最も後ろの位置)
    provisional: &'a Cell<Option<usize>>,
    /// 直前に色分けした行の次行の行頭状態: (行番号, 状態)
    next: RefCell<Option<(usize, LineState)>>,
    /// チェックポイントからの前方スキャン量上限(バイト)
    limit: usize,
}

impl<'a> LineStarts<'a> {
    /// 行 `line` の行頭の状態
    fn line_head(&self, line: usize) -> LineState {
        if !self.hl.spans_lines() {
            return LineState::Normal;
        }
        if let Some((next, state)) = *self.next.borrow()
            && next == line
        {
            return state;
        }
        let pos = self.buf.line_start(line);
        if let Some(scan) = scan_within(self.hl, self.table, self.buf, pos, self.limit) {
            scan.state
        } else {
            self.note_provisional(pos);
            LineState::Normal
        }
    }

    /// 位置 `pos` で仮の状態を使ったことを覚える
    fn note_provisional(&self, pos: usize) {
        let need = provisional_need(pos);
        self.provisional
            .set(Some(self.provisional.get().map_or(need, |p| p.max(need))));
    }

    /// 行 `line`(行頭が `line_start`)の、位置 `start` から色分けを始めるときの位置
    fn window(&self, line: usize, line_start: usize, start: usize) -> Scan {
        let buf = self.buf;
        if let Some(table) = self.table {
            // 区切りは長い行の中にもある
            return scan_within(self.hl, Some(table), buf, start, self.limit).unwrap_or_else(
                || {
                    self.note_provisional(start);
                    Scan::mid_line(LineState::Normal)
                },
            );
        }
        // 区切りの表が無い(行をまたぐものが無い)タイプでも、行の途中の状態(行コメントの途中など)は行頭から数える
        let head = Mark {
            pos: line_start,
            scan: Scan::line_head(self.line_head(line)),
        };
        // 表が無いので、バックグラウンド結果では直らない(再描画の目印は付けない)
        if start - line_start > self.limit {
            return Scan::mid_line(LineState::Normal);
        }
        count_from(self.hl, buf, head, start)
    }

    /// 行 `line` を色分けし終えたときの状態(行末の遷移の前)から、次の行の行頭の状態を覚える
    fn done(&self, line: usize, end: LineState) {
        *self.next.borrow_mut() = Some((line + 1, self.hl.line_end(end)));
    }
}

/// 本文の位置 `pos`(文字の先頭)にある URL の、(本文の中の範囲, OS に渡して開く文字列)。無ければ None。
/// 行が短ければ行全体を、長い行は `pos` 前後のウィンドウ区間を、行頭(または区間先頭)の状態から色分けして引く
pub(crate) fn url_at_pos(
    hl: &Highlighter,
    table: Option<&StateTable>,
    buf: &TextBuffer,
    pos: usize,
) -> Option<(usize, usize, String)> {
    let line = buf.line_of(pos);
    let line_start = buf.line_start(line);
    let line_end = buf.line_end(line);
    // 行の終わり(改行の上を含む)には文字が無い
    if pos < line_start || pos >= line_end {
        return None;
    }
    // 仮の状態の印は使わない
    let provisional = Cell::new(None);
    let starts = LineStarts {
        buf,
        hl,
        table,
        provisional: &provisional,
        next: RefCell::new(None),
        limit: COUNT_LIMIT,
    };
    let (from, to) = if line_end - line_start <= URL_LINE_MAX {
        (line_start, line_end)
    } else {
        let from = if pos - line_start <= URL_WINDOW {
            line_start
        } else {
            buf.align_down(pos - URL_WINDOW)
        };
        let to = if line_end - pos <= URL_WINDOW {
            line_end
        } else {
            buf.align_down(pos + URL_WINDOW).max(pos)
        };
        (from, to)
    };
    let scan = if from == line_start {
        Scan::line_head(starts.line_head(line))
    } else {
        starts.window(line, line_start, from)
    };
    let text = buf.slice(from..to);
    let hit = hl.url_at(scan, &text, pos - from)?;
    Some((from + hit.start, from + hit.end, hit.open))
}

/// 長い行のウィンドウに前後オーバーラップを加えて色分けした結果(本文位置基準)
struct Windowed {
    line_start: usize,
    /// 結果が確かな範囲(重なりの内側)
    valid: (usize, usize),
    spans: Vec<(usize, usize, ColorItem)>,
}

/// 1 回の描画パスで使用する色分けコンテキスト
pub(crate) struct HighlightCtx<'a> {
    hl: &'a Highlighter,
    starts: LineStarts<'a>,
    /// 色の種類(`Hue::index` の順)ごとの色の項目
    items: Vec<ColorItem>,
    /// 直前のウィンドウ区間の色分け結果
    window: RefCell<Option<Windowed>>,
}

impl<'a> HighlightCtx<'a> {
    pub(crate) fn new(
        doc: &'a Document,
        hl: &'a Highlighter,
        palette: &Palette,
        table: Option<&'a StateTable>,
        provisional: &'a Cell<Option<usize>>,
    ) -> Self {
        let items = (0..HUE_COUNT)
            .map(|i| {
                Hue::from_index(i)
                    .and_then(|h| palette.item(h.name()))
                    .copied()
                    .unwrap_or(palette.text)
            })
            .collect();
        Self {
            hl,
            starts: LineStarts {
                buf: &doc.buffer,
                hl,
                table,
                provisional,
                next: RefCell::new(None),
                limit: COUNT_LIMIT,
            },
            items,
            window: RefCell::new(None),
        }
    }

    /// 区切りから数える量の上限を外す(コピーの間だけ使う。仮の状態にならず、正しい色になる)
    pub(crate) fn unlimited(mut self) -> Self {
        self.starts.limit = usize::MAX;
        self
    }

    fn item(&self, span: &Span) -> ColorItem {
        self.items[span.hue.index()]
    }

    /// 問いの行(か窓)の色の範囲
    pub(crate) fn spans(&self, q: &HighlightQuery) -> Vec<StyleSpan> {
        if q.partial {
            return self.window_spans(q);
        }
        let mut scan = Scan::line_head(self.starts.line_head(q.line));
        let mut spans = Vec::new();
        self.hl.highlight(&mut scan, q.text, &mut spans);
        // 行全体を読んだので、次の行の行頭の状態が分かる
        self.starts.done(q.line, scan.state);
        spans
            .into_iter()
            .map(|s| (s.start..s.end, self.item(&s)))
            .collect()
    }

    /// 長い行のウィンドウ(または途中打ち切り行)の色範囲を返す。前後にオーバーラップを加えた文字列を色分けし、
    /// ウィンドウ内の範囲のみを返す。続けて要求されたウィンドウが前回結果の有効範囲に収まる場合は再利用する
    fn window_spans(&self, q: &HighlightQuery) -> Vec<StyleSpan> {
        let end = q.start + q.text.len();
        let hit = self.window.borrow().as_ref().is_some_and(|w| {
            w.line_start == q.line_start && w.valid.0 <= q.start && end <= w.valid.1
        });
        if !hit {
            self.color_window(q, end);
        }
        let cache = self.window.borrow();
        let Some(w) = cache.as_ref() else {
            return Vec::new();
        };
        w.spans
            .iter()
            .filter_map(|&(a, b, item)| {
                let (a, b) = (a.max(q.start), b.min(end));
                (a < b).then(|| ((a - q.start)..(b - q.start), item))
            })
            .collect()
    }

    fn color_window(&self, q: &HighlightQuery, end: usize) {
        let buf = self.starts.buf;
        let line_end = buf.line_end(q.line);
        let ext_start = if q.start <= q.line_start + OVERLAP {
            q.line_start
        } else {
            buf.align_down(q.start - OVERLAP)
        };
        let want_end = end + OVERLAP + AHEAD;
        let ext_end = if want_end >= line_end {
            line_end
        } else {
            buf.align_down(want_end).max(end)
        };
        let text = buf.slice(ext_start..ext_end);
        let mut scan = if ext_start == q.line_start {
            Scan::line_head(self.starts.line_head(q.line))
        } else {
            self.starts.window(q.line, q.line_start, ext_start)
        };
        let mut found = Vec::new();
        self.hl.highlight(&mut scan, &text, &mut found);
        let spans = found
            .iter()
            .map(|s| (s.start + ext_start, s.end + ext_start, self.item(s)))
            .collect();
        let valid = (
            if ext_start == q.line_start {
                ext_start
            } else {
                ext_start + OVERLAP
            },
            if ext_end == line_end {
                ext_end
            } else {
                ext_end - OVERLAP
            },
        );
        *self.window.borrow_mut() = Some(Windowed {
            line_start: q.line_start,
            valid,
            spans,
        });
    }
}

impl Win {
    /// 現在の文書タイプの色分けルール。色分けしないタイプの場合は None
    pub(crate) fn highlighter(&self) -> Option<Arc<Highlighter>> {
        // 色分けの区切りは、文書の指定(改行として見る範囲)で作ったものを使う
        self.prefs
            .highlights_for(self.editor.doc.buffer.eol_mode())
            .get(self.type_index())
            .filter(|h| !h.is_inert())
    }

    /// 本文の位置 `pos`(文字の先頭)にある URL の、(文書の中の範囲, 開く文字列)。
    /// 色分けしないタイプ・URL でないときは None
    pub(crate) fn url_at(&self, pos: usize) -> Option<(usize, usize, String)> {
        let hl = self.highlighter()?;
        let table = self.hl_state.as_ref().map(|s| &s.table);
        url_at_pos(&hl, table, &self.editor.doc.buffer, pos)
    }

    /// 行 `line` の次行の行頭状態(その行の行末状態)。行をまたぐ状態を持たないタイプ・最終行・
    /// チェックポイントが遠くて仮状態になる場合は None
    pub(crate) fn hl_next_head(&self, line: usize) -> Option<LineState> {
        let st = self.hl_state.as_ref()?;
        let buf = &self.editor.doc.buffer;
        if line + 1 >= buf.len_lines() {
            return None;
        }
        scan_at(&st.scanner, Some(&st.table), buf, buf.line_start(line + 1)).map(|s| s.state)
    }

    /// スマートインデントのために、キャレットの行の頭の色分けの状態(コメント・文字列の中か)を、エディタへ渡す。
    /// 色分けしないタイプ・行をまたぐ状態を持たないタイプ・区切りが遠くて分からないときは、普通として渡す
    pub(crate) fn feed_line_head(&mut self) {
        if self.tview().indent.smart != reppuu_core::SmartIndent::Cpp {
            return;
        }
        let line = self
            .editor
            .doc
            .buffer
            .line_of(self.editor.selection().start());
        let state = if line == 0 {
            Some(LineState::Normal)
        } else {
            self.hl_next_head(line - 1)
        };
        let head = match state {
            Some(LineState::Block(_)) => reppuu_core::LineHead::Block,
            Some(LineState::Str(_)) => reppuu_core::LineHead::Str,
            _ => reppuu_core::LineHead::Normal,
        };
        self.editor.set_line_head(line, head);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/highlight/tests.rs"]
mod tests;
