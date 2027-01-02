//! 行操作・整形・変換の計画生成。本文と選択状態だけから書き換え箇所(置換リスト)を算出する。
//!
//! 字下げと同じく `Env` に `plan_xxx` を追加する形で構成し、生成した計画は 1 回の Undo 単位として適用する。
//! 対象行の判定ルール(複数論理行にまたがる選択で終端が行頭の場合はその行を含めない)は
//! `boxplan::line_span` を字下げと共有する。

use std::cell::Cell;
use std::ops::Range;

use reppuu_encoding::{Conversion, ConvertError, convert};

use crate::boxplan::{
    BoxAfter, CANCEL_EVERY, Env, LineFeed, PieceList, Plan, count_lines_with, line_span, row_cells,
};
use crate::boxsel::{BoxPos, BoxSel};
use crate::buffer::TextBuffer;
use crate::charconv::{CharConv, convert_chars};
use crate::editor::{Editor, ExecCtx, Outcome, PendingOp};
use crate::eol::{EolMode, eol_len_before_with, find_eol_with};
use crate::history::Selection;
use crate::nav::word_range_at;
use crate::textops::{head_blank_len, spaces_to_tabs_with, tabs_to_spaces_with, tail_blank_len};
use crate::wrap::{RowLayout, RowRef, WrapSpec, line_rows_with};

/// 選択(または対象の行)に当てる、行の操作・整形・変換
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    /// 行削除(折り返し単位)。行切り取りはクリップボードにコピーしてから実行する
    RowDelete,
    /// 行の二重化(折り返し単位)
    RowDuplicate,
    /// 行の上下移動(論理行)
    LineMove {
        up: bool,
    },
    /// 左(`head`)・右の空白の削除
    TrimBlank {
        head: bool,
    },
    /// 選択行のソート
    Sort {
        descending: bool,
    },
    /// 連続した重複行の削除
    RemoveDuplicates,
    /// 文字の種類の変換
    Chars(CharConv),
    TabsToSpaces,
    SpacesToTabs,
    /// 選んだ文字列の文字コード変換(バイトの見方での読み替え)
    CodeConvert(Conversion),
}

impl LineOp {
    /// バックグラウンド実行中にステータスバーへ「並べ替え中」と表示する操作か
    pub fn is_sort(&self) -> bool {
        matches!(self, LineOp::Sort { .. })
    }
}

/// 選択範囲にかかる論理行 1 行分(`Editor::selected_segments`)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedSegment {
    /// 論理行の番号(0 から)
    pub line: usize,
    /// 本文内での選択範囲(矩形選択時は矩形内)
    pub range: Range<usize>,
    /// 行頭、内容末尾(改行手前)、次の行頭(最終行は本文末尾)
    pub line_start: usize,
    pub line_end: usize,
    pub next_start: usize,
}

/// 行ごとに付ける前置き(引用符・行番号)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinePrefix {
    Quote(String),
    Number,
}

/// 範囲の種類(単語の切り取り・削除、行頭まで・行末まで)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeKind {
    Word,
    ToLineHead,
    ToLineEnd,
}

/// 行の切り取り・削除の計画。
pub(crate) struct RowCut {
    pub plan: Plan,
    /// クリップボードに入れる範囲(本文での位置)
    pub copy: Range<usize>,
    /// 行単位フラグを付けるか(範囲が改行で終わるとき)
    pub line_mark: bool,
}

/// 対象行の範囲、その本文、行ごとの (行頭, 改行手前, 改行後ろ)
type LinesText = (Range<usize>, String, Vec<(usize, usize, usize)>);

/// 置換リスト適用後の位置。置換範囲内にあった位置は、置換後文字列の先頭に寄せる
fn map_pos(pieces: &PieceList, pos: usize) -> usize {
    let mut p = pos as isize;
    for (r, t) in pieces {
        if r.start >= pos {
            break;
        }
        if r.end <= pos {
            p += t.len() as isize - r.len() as isize;
        } else {
            p -= (pos - r.start) as isize;
            break;
        }
    }
    p.max(0) as usize
}

fn map_selection(pieces: &PieceList, sel: Selection) -> Selection {
    Selection {
        anchor: map_pos(pieces, sel.anchor),
        caret: map_pos(pieces, sel.caret),
    }
}

/// 位置 `pos` の直前にある改行のバイト数(CRLF は 2、NEL は 2、LS・PS は 3、無ければ 0)
fn eol_before(buf: &TextBuffer, pos: usize) -> usize {
    buf.eol_len_before(pos)
}

/// 文字列末尾の改行(無ければ空)
fn trailing_eol(s: &str, mode: EolMode) -> &str {
    &s[s.len() - eol_len_before_with(s.as_bytes(), s.len(), mode)..]
}

/// 文字列が改行で終わるか
pub(crate) fn ends_with_eol(s: &str, mode: EolMode) -> bool {
    eol_len_before_with(s.as_bytes(), s.len(), mode) > 0
}

/// 文字列を行に分割した (行頭, 改行手前, 改行後ろ) の一覧。末尾改行後の空部分は行に数えない
pub(crate) fn line_bounds(text: &str, mode: EolMode) -> Vec<(usize, usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    while let Some((p, n)) = find_eol_with(&b[start..], mode) {
        out.push((start, start + p, start + p + n));
        start += p + n;
    }
    if start < b.len() {
        out.push((start, b.len(), b.len()));
    }
    out
}

/// 区画(行やレコード)を指定順に並べ替えたときの置換を生成する。
///
/// - `text`: 区画を含む本文範囲の文字列。`base` は本文先頭からの開始位置
/// - `bounds`: 区画ごとの (開始, 本体末尾, 改行を含む末尾)。`text` 内の昇順オフセット。
///   区画間のすき間は移動せずそのままコピーする
/// - `order`: 並べ替え順。`order[k]` は k 番目の位置に置く元の区画番号
/// - `eol`: 改行の無い区画が末尾以外に置かれる際に付与する改行
///
/// 各区画は自身の改行とともに移動する。末尾区画に改行が無い場合は、並べ替え後も
/// 末尾区画に改行が無い形を維持する。変更箇所だけを 1 つの置換(本文範囲と挿入文字列)として返し、
/// 変化が無ければ `None` を返す
pub fn reorder_pieces(
    text: &str,
    base: usize,
    bounds: &[(usize, usize, usize)],
    order: &[usize],
    eol: &str,
) -> Option<(Range<usize>, String)> {
    let n = bounds.len();
    if n == 0 || order.len() != n {
        return None;
    }
    let last_bare = bounds[n - 1].1 == bounds[n - 1].2;
    // k 番目の位置に入る文字列を連結する 2 断片として返す
    let new_parts = |k: usize| -> (&str, &str) {
        let (s, body_end, full_end) = bounds[order[k]];
        if k == n - 1 && last_bare {
            (&text[s..body_end], "")
        } else if body_end == full_end {
            (&text[s..body_end], eol)
        } else {
            (&text[s..full_end], "")
        }
    };
    let same = |k: usize| -> bool {
        let (a, b) = new_parts(k);
        let old = &text[bounds[k].0..bounds[k].2];
        old.len() == a.len() + b.len() && old.starts_with(a) && old.ends_with(b)
    };
    let first = (0..n).find(|&k| !same(k))?;
    let last = (0..n).rev().find(|&k| !same(k))?;
    let mut out = String::new();
    for k in first..=last {
        let (a, b) = new_parts(k);
        out.push_str(a);
        out.push_str(b);
        if k < last {
            out.push_str(&text[bounds[k].2..bounds[k + 1].0]);
        }
    }
    Some((base + bounds[first].0..base + bounds[last].2, out))
}

/// 範囲 `start..end`(行の内容)の頭の空白のバイト数。バッファから窓ごとに読む
fn blank_forward(buf: &TextBuffer, start: usize, end: usize) -> usize {
    const WINDOW: usize = 512;
    let mut pos = start;
    while pos < end {
        let stop = if pos + WINDOW >= end {
            end
        } else {
            buf.align_down(pos + WINDOW)
        };
        let s = buf.slice(pos..stop);
        let n = head_blank_len(&s);
        pos += n;
        if n < s.len() {
            break;
        }
    }
    pos - start
}

/// 範囲 `start..end`(行の内容)の終わりの空白のバイト数
fn blank_backward(buf: &TextBuffer, start: usize, end: usize) -> usize {
    const WINDOW: usize = 512;
    let mut pos = end;
    while pos > start {
        let from = if pos - start <= WINDOW {
            start
        } else {
            buf.align_up(pos - WINDOW)
        };
        let s = buf.slice(from..pos);
        let n = tail_blank_len(&s);
        pos -= n;
        if n < s.len() {
            break;
        }
    }
    end - pos
}

impl<'a> Env<'a> {
    // ---- 対象の範囲 ----

    /// 論理行操作(整形・ソート・重複行削除・上下移動)の対象 (先頭行, 末尾行)。
    /// 矩形選択ではかかる論理行すべて。選択が無いときは `caret_line` が真ならキャレット行、偽なら対象なし
    fn target_lines(&self, caret_line: bool) -> Option<(usize, usize)> {
        if let Some(bs) = self.boxsel {
            return Some((bs.top().line, bs.bottom().line));
        }
        if self.sel.is_empty() {
            return caret_line.then(|| {
                let l = self.buf.line_of(self.sel.caret);
                (l, l)
            });
        }
        let span = line_span(self.buf, self.sel.start(), self.sel.end());
        Some((span.first, span.last))
    }

    /// 論理行 `first`〜`last` の全体(先頭行の行頭から最終行の改行後まで)
    fn lines_extent(&self, first: usize, last: usize) -> Range<usize> {
        let buf = self.buf;
        let end = if last + 1 < buf.len_lines() {
            buf.line_start(last + 1)
        } else {
            buf.len_bytes()
        };
        buf.line_start(first)..end
    }

    /// 折り返し単位の行操作の対象 (先頭表示行, 末尾表示行)。
    /// 選択が無ければキャレットの表示行、終端が表示行頭ならその行は除外、矩形選択ではかかる表示行すべて
    fn target_rows(&self, layout: &RowLayout, upstream: bool) -> (RowRef, RowRef) {
        if let Some(bs) = self.boxsel {
            return (bs.top(), bs.bottom());
        }
        if self.sel.is_empty() {
            let r = layout.locate(self.sel.caret, upstream).0;
            return (r, r);
        }
        let (s, e) = (self.sel.start(), self.sel.end());
        let r0 = layout.locate(s, false).0;
        let mut r1 = layout.locate(e, false).0;
        if r1 > r0 && layout.row_range(r1).start == e {
            r1 = layout.step(r1, -1);
        }
        (r0, r1)
    }

    /// 表示行 `r` の全体(行の頭から、次の表示行の頭か改行の後ろまで)
    fn row_extent(&self, layout: &RowLayout, r: RowRef) -> Range<usize> {
        let start = layout.row_range(r).start;
        let end = if layout.is_last_row(r) {
            self.lines_extent(r.line, r.line).end
        } else {
            layout
                .row_range(RowRef {
                    line: r.line,
                    row: r.row + 1,
                })
                .start
        };
        start..end
    }

    /// 新しい本文 `nb` 上で `pos` が属する表示行のうち、桁 `col` に最も近い位置
    pub(crate) fn place_near(&self, nb: &TextBuffer, pos: usize, col: u32) -> usize {
        let layout = RowLayout::new(nb, self.metric, self.wrap).with_rules(self.rules);
        let r = layout.locate(pos, false).0;
        layout.pos_at(r, f64::from(col), false).0
    }

    // ---- 行の切り取り・削除・二重化(折り返し単位) ----

    /// 行切り取り・行削除(折り返し単位)。対象の表示行を、行の終わりまで含めて消す。
    /// 文書の最後の行(改行が無い)を消すときは、その前の行の改行も消す。
    /// 消したあと、キャレットは同じ行(下の行が上がってくる)の、元の桁に近い所。
    /// `upstream` はキャレットが表示行の終わりにあるか(`Editor::caret_upstream`)
    pub fn plan_row_cut(&self, upstream: bool) -> Option<RowCut> {
        let buf = self.buf;
        let layout = self.layout();
        let (r0, r1) = self.target_rows(&layout, upstream);
        let copy = self.row_extent(&layout, r0).start..self.row_extent(&layout, r1).end;
        if copy.is_empty() {
            return None;
        }
        let line_mark = eol_before(buf, copy.end) > 0;
        let mut del = copy.clone();
        if !line_mark
            && copy.end == buf.len_bytes()
            && del.start == buf.line_start(r0.line)
            && del.start > 0
        {
            del.start -= eol_before(buf, del.start);
        }
        let (_, col) = layout.locate(self.sel.caret, upstream);
        let new = buf.replaced([(del.clone(), "")]);
        let pos = self.place_near(&new, del.start, col);
        Some(RowCut {
            plan: Plan {
                pieces: vec![(del, String::new())],
                after: Selection {
                    anchor: pos,
                    caret: pos,
                },
                boxed: BoxAfter::Clear,
            },
            copy,
            line_mark,
        })
    }

    /// 行の二重化(折り返し単位)。対象の表示行と同じ文字列を直前に挿入する。
    /// 末尾が改行でない行(折り返し途中・改行なしの最終行)には入力改行コードを付与して挿入する。
    /// 選択とキャレットは元の行に留まり(挿入分だけ下へ移動)、矩形選択は同じ桁のまま挿入行数分だけ下へ移動する
    pub fn plan_row_duplicate(&self, upstream: bool) -> Plan {
        let buf = self.buf;
        let layout = self.layout();
        let (r0, r1) = self.target_rows(&layout, upstream);
        let ext = self.row_extent(&layout, r0).start..self.row_extent(&layout, r1).end;
        let mut ins = buf.slice(ext.clone());
        if eol_before(buf, ext.end) == 0 || ext.is_empty() {
            ins.push_str(self.eol.as_str());
        }
        let n = ins.len();
        let at = ext.start;
        let down = |p: usize| if p >= at { p + n } else { p };
        // 矩形は、入れた論理行の数だけ下へ送った同じ桁の矩形にする
        let boxed = match self.boxsel {
            Some(bs) => {
                let k = count_lines_with(&ins, self.buf.eol_mode());
                let moved = |p: BoxPos| {
                    let row = p.row;
                    let row = if row.line == r0.line && row.row >= r0.row {
                        RowRef {
                            line: row.line + k,
                            row: row.row - r0.row,
                        }
                    } else if row.line > r0.line {
                        RowRef {
                            line: row.line + k,
                            row: row.row,
                        }
                    } else {
                        row
                    };
                    BoxPos { row, col: p.col }
                };
                BoxAfter::Set(BoxSel {
                    anchor: moved(bs.anchor),
                    caret: moved(bs.caret),
                })
            }
            None => BoxAfter::Clear,
        };
        Plan {
            pieces: vec![(at..at, ins)],
            after: Selection {
                anchor: down(self.sel.anchor),
                caret: down(self.sel.caret),
            },
            boxed,
        }
    }

    // ---- 行の上下移動(論理行) ----

    /// 対象論理行ブロックを 1 行上(または下)の論理行と入れ替える。
    /// 選択とキャレットは移動先の行に追従する。文書先頭(または末尾)では何もしない。
    /// 文書最終行に改行が無い場合は入れ替え後も末尾改行なしを保つ。矩形選択は解除する
    pub fn plan_line_move(&self, up: bool) -> Option<Plan> {
        let buf = self.buf;
        let (l0, l1) = self.target_lines(true)?;
        let n = buf.len_lines();
        // 最後の改行のあとの空の行は、動かさず、入れ替えの相手にもしない
        let empty_last = n > 1 && buf.line_start(n - 1) == buf.len_bytes();
        if (up && l0 == 0) || (!up && l1 + 1 >= n) || (empty_last && l1 + usize::from(!up) == n - 1)
        {
            return None;
        }
        let block = self.lines_extent(l0, l1);
        // 入れ替える 2 つの範囲(前, 後ろ)。入れ替えると 後ろ + 前 の並びになる
        let (x, y) = if up {
            (self.lines_extent(l0 - 1, l0 - 1), block.clone())
        } else {
            (block.clone(), self.lines_extent(l1 + 1, l1 + 1))
        };
        let (xt, yt) = (buf.slice(x.clone()), buf.slice(y.clone()));
        // 後ろの範囲に改行が無い(文書の最後の行)ときは、前の範囲の最後の改行を間に移す
        let lacks_eol = y.is_empty() || eol_before(buf, y.end) == 0;
        let joint = if lacks_eol {
            trailing_eol(&xt, buf.eol_mode())
        } else {
            ""
        };
        let mut text = String::with_capacity(xt.len() + yt.len());
        text.push_str(&yt);
        text.push_str(joint);
        text.push_str(&xt[..xt.len() - joint.len()]);
        let region_end = x.start + text.len();
        let block_new = if up {
            x.start
        } else {
            x.start + yt.len() + joint.len()
        };
        let map = |p: usize| (block_new + p.saturating_sub(block.start)).min(region_end);
        Some(Plan {
            pieces: vec![(x.start..y.end, text)],
            after: Selection {
                anchor: map(self.sel.anchor),
                caret: map(self.sel.caret),
            },
            boxed: BoxAfter::Clear,
        })
    }

    // ---- 単語・行頭・行末までの範囲 ----

    /// 単語の切り取り・削除の範囲。選択があれば選択、無ければキャレットの位置の単語。空なら None。
    /// 矩形のときは None(矩形の削除を使う)
    pub fn range_word(&self) -> Option<Range<usize>> {
        if self.boxsel.is_some() {
            return None;
        }
        if !self.sel.is_empty() {
            return Some(self.sel.start()..self.sel.end());
        }
        let (s, e) = word_range_at(self.buf, self.sel.caret);
        (s < e).then_some(s..e)
    }

    /// 行頭までの切り取り・削除の範囲(論理行の頭からキャレットまで)。選択があれば選択
    pub fn range_to_line_head(&self) -> Option<Range<usize>> {
        if self.boxsel.is_some() {
            return None;
        }
        if !self.sel.is_empty() {
            return Some(self.sel.start()..self.sel.end());
        }
        let caret = self.sel.caret;
        let head = self.buf.line_start(self.buf.line_of(caret));
        (head < caret).then_some(head..caret)
    }

    /// 行末までの切り取り・削除の範囲(キャレットから改行の手前まで)。選択があれば選択
    pub fn range_to_line_end(&self) -> Option<Range<usize>> {
        if self.boxsel.is_some() {
            return None;
        }
        if !self.sel.is_empty() {
            return Some(self.sel.start()..self.sel.end());
        }
        let caret = self.sel.caret;
        let end = self.buf.line_end(self.buf.line_of(caret));
        (caret < end).then_some(caret..end)
    }

    // ---- 整形 ----

    /// 対象行を再選択する範囲(先頭行の行頭から最終行の次の行頭まで)。
    /// 選択が無いときはキャレットだけを動かす。矩形は同じ桁のまま残す
    fn after_lines(&self, pieces: &PieceList, ext: Range<usize>) -> (Selection, BoxAfter) {
        if let Some(bs) = self.boxsel {
            return (map_selection(pieces, self.sel), BoxAfter::Set(bs));
        }
        if self.sel.is_empty() {
            return (map_selection(pieces, self.sel), BoxAfter::Clear);
        }
        (
            Selection {
                anchor: map_pos(pieces, ext.start),
                caret: map_pos(pieces, ext.end),
            },
            BoxAfter::Clear,
        )
    }

    /// 左(`head`)または右の空白(半角空白・全角空白・タブ)の削除。
    /// 対象の行: 選択が無ければキャレットの論理行、あれば選択のかかる論理行、矩形はかかる論理行すべて
    pub fn plan_trim_blank(&self, head: bool) -> Option<Plan> {
        let buf = self.buf;
        let (l0, l1) = self.target_lines(true)?;
        let mut feed = LineFeed::new(buf, l0, 4096);
        let mut pieces = PieceList::new();
        for line_no in l0..=l1 {
            if (line_no - l0) % CANCEL_EVERY == CANCEL_EVERY - 1 && self.canceled() {
                return None;
            }
            let line = feed.next_line()?;
            let complete = !line.truncated && !line.long;
            let end = if complete {
                line.start + line.text.len()
            } else {
                buf.line_end(line.number)
            };
            if head {
                let n = if complete {
                    head_blank_len(&line.text)
                } else {
                    blank_forward(buf, line.start, end)
                };
                if n > 0 {
                    pieces.push((line.start..line.start + n, String::new()));
                }
            } else {
                let n = if complete {
                    tail_blank_len(&line.text)
                } else {
                    blank_backward(buf, line.start, end)
                };
                if n > 0 {
                    pieces.push((end - n..end, String::new()));
                }
            }
        }
        if pieces.is_empty() {
            return None;
        }
        let (after, boxed) = self.after_lines(&pieces, self.lines_extent(l0, l1));
        Some(Plan {
            pieces,
            after,
            boxed,
        })
    }

    /// 対象の行(論理行 2 つ以上)の本文と、行ごとの (頭, 改行の手前, 改行の後ろ)。
    /// 行が 2 つに満たなければ None
    fn lines_with_bounds(&self) -> Option<LinesText> {
        let (l0, l1) = self.target_lines(false)?;
        if l1 <= l0 {
            return None;
        }
        let ext = self.lines_extent(l0, l1);
        let text = self.buf.slice(ext.clone());
        let bounds = line_bounds(&text, self.buf.eol_mode());
        (bounds.len() >= 2).then_some((ext, text, bounds))
    }

    /// 矩形のとき、各論理行の矩形の中の文字列(行が矩形に届かなければ空)
    fn box_keys(&self, first_line: usize, count: usize) -> Option<Vec<String>> {
        let bs = self.boxsel?;
        let layout = self.layout();
        let (left, right) = (bs.left(), bs.right());
        let mut keys = Vec::with_capacity(count);
        for i in 0..count {
            if i % CANCEL_EVERY == CANCEL_EVERY - 1 && self.canceled() {
                return None;
            }
            let r = RowRef {
                line: first_line + i,
                row: 0,
            };
            let rc = row_cells(
                &layout,
                self.buf,
                self.metric,
                self.wrap,
                r,
                left,
                right + 1,
            );
            let mut key = String::new();
            rc.push_slice(self.buf, rc.cut(left, right), &mut key);
            keys.push(key);
        }
        Some(keys)
    }

    /// 選択行のソート(昇順・降順)。改行の手前までの文字列を Unicode の符号の順で比べ、大小を区別し、
    /// 同じ行は元の順を保つ。矩形のときは各行の矩形の中の文字列をキーにする。
    /// 各行は自分の改行を持って動く。範囲の最後の行に改行が無いときは、並べたあとも最後に改行が無い形にする。
    /// 並べても順が変わらないときは None
    pub fn plan_sort(&self, descending: bool) -> Option<Plan> {
        let (ext, text, bounds) = self.lines_with_bounds()?;
        let n = bounds.len();
        let box_keys = match self.boxsel {
            Some(bs) => Some(self.box_keys(bs.top().line, n)?),
            None => None,
        };
        let key = |i: usize| -> &str {
            match &box_keys {
                Some(k) => k[i].as_str(),
                None => &text[bounds[i].0..bounds[i].1],
            }
        };
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            if descending {
                key(b).cmp(key(a))
            } else {
                key(a).cmp(key(b))
            }
        });
        if self.canceled() || order.iter().enumerate().all(|(k, &i)| k == i) {
            return None;
        }
        let piece = reorder_pieces(&text, ext.start, &bounds, &order, self.eol.as_str())?;
        let pieces = vec![piece];
        let (after, boxed) = self.after_lines(&pieces, ext);
        Some(Plan {
            pieces,
            after,
            boxed,
        })
    }

    /// 連続した重複行の削除。対象の行のうち、すぐ上の行と同じ(改行の手前までが同じ)行を消す。
    /// 残すのは最初の行。改行が無い最後の行を消すときは、直前の行の改行も消す
    pub fn plan_remove_duplicates(&self) -> Option<Plan> {
        let (ext, text, bounds) = self.lines_with_bounds()?;
        let body = |i: usize| &text[bounds[i].0..bounds[i].1];
        let n = bounds.len();
        let mut pieces = PieceList::new();
        let mut i = 1;
        while i < n {
            if i % CANCEL_EVERY == CANCEL_EVERY - 1 && self.canceled() {
                return None;
            }
            if body(i) != body(i - 1) {
                i += 1;
                continue;
            }
            let run_start = i;
            while i + 1 < n && body(i + 1) == body(run_start - 1) {
                i += 1;
            }
            let mut start = ext.start + bounds[run_start].0;
            let end = ext.start + bounds[i].2;
            if bounds[i].1 == bounds[i].2 {
                start -= eol_before(self.buf, start);
            }
            pieces.push((start..end, String::new()));
            i += 1;
        }
        if pieces.is_empty() {
            return None;
        }
        let (after, boxed) = self.after_lines(&pieces, ext);
        Some(Plan {
            pieces,
            after,
            boxed,
        })
    }

    // ---- 範囲の文字列の変換 ----

    /// 選択範囲(矩形選択時は各行の矩形内)の文字列を `map(文字列, 論理行頭からの桁)` で変換する。
    /// 選択が無いときと、変わらないときは None。通常の選択は、書き換えた範囲を選んだ形にする。矩形は同じ桁のまま残す
    pub fn plan_map_text(&self, map: &dyn Fn(&str, u32) -> String) -> Option<Plan> {
        let buf = self.buf;
        if let Some(bs) = self.boxsel {
            let mut pieces = PieceList::new();
            let (left, right) = (bs.left(), bs.right());
            let bottom = bs.bottom();
            let mut walker = self.walker(bs.top(), left, right + 1);
            let mut n = 0usize;
            while let Some((r, rc)) = walker.next_row() {
                if r > bottom {
                    break;
                }
                n += 1;
                if n.is_multiple_of(CANCEL_EVERY) && self.canceled() {
                    return None;
                }
                let range = rc.cut(left, right);
                if range.is_empty() {
                    continue;
                }
                let col = if self.wrap.is_on() {
                    crate::columns::col_at(buf, self.metric, r.line, range.start)
                } else {
                    rc.cells
                        .iter()
                        .find(|c| c.0 == range.start)
                        .map_or(left, |c| c.1)
                };
                let mut old = String::new();
                rc.push_slice(buf, range.clone(), &mut old);
                let new = map(&old, col);
                if new != old {
                    pieces.push((range, new));
                }
            }
            if pieces.is_empty() {
                return None;
            }
            return Some(Plan {
                after: map_selection(&pieces, self.sel),
                pieces,
                boxed: BoxAfter::Set(bs),
            });
        }
        if self.sel.is_empty() {
            return None;
        }
        let (s, e) = (self.sel.start(), self.sel.end());
        let old = buf.slice(s..e);
        let col = crate::columns::col_at(buf, self.metric, buf.line_of(s), s);
        let new = map(&old, col);
        if new == old {
            return None;
        }
        let after = Selection {
            anchor: s,
            caret: s + new.len(),
        };
        Some(Plan {
            pieces: vec![(s..e, new)],
            after,
            boxed: BoxAfter::Clear,
        })
    }
}

impl<'a> Env<'a> {
    /// `op` の計画。`upstream` はキャレットが表示行の終わりにあるか。
    /// 文字コード変換で変換できない文字があるときは Err
    pub(crate) fn plan_line_op(
        &self,
        op: LineOp,
        upstream: bool,
    ) -> Result<Option<Plan>, ConvertError> {
        Ok(match op {
            LineOp::RowDelete => self.plan_row_cut(upstream).map(|c| c.plan),
            LineOp::RowDuplicate => Some(self.plan_row_duplicate(upstream)),
            LineOp::LineMove { up } => self.plan_line_move(up),
            LineOp::TrimBlank { head } => self.plan_trim_blank(head),
            LineOp::Sort { descending } => self.plan_sort(descending),
            LineOp::RemoveDuplicates => self.plan_remove_duplicates(),
            LineOp::Chars(conv) => self.plan_map_text(&|s, _| convert_chars(conv, s)),
            LineOp::TabsToSpaces => self.plan_map_text(&|s, col| {
                tabs_to_spaces_with(s, col, self.metric, self.buf.eol_mode())
            }),
            LineOp::SpacesToTabs => self.plan_map_text(&|s, col| {
                spaces_to_tabs_with(
                    s,
                    col,
                    self.indent.tab_width,
                    self.metric,
                    self.buf.eol_mode(),
                )
            }),
            LineOp::CodeConvert(kind) => return self.plan_code_convert(kind),
        })
    }

    /// 選択(矩形は対象外)の文字列を文字コード変換した計画。変換できない文字があれば Err
    fn plan_code_convert(&self, kind: Conversion) -> Result<Option<Plan>, ConvertError> {
        if self.boxsel.is_some() {
            return Ok(None);
        }
        let failed = Cell::new(None);
        let plan = self.plan_map_text(&|s, _| match convert(kind, s) {
            Ok(t) => t,
            Err(e) => {
                failed.set(Some(e));
                s.to_string()
            }
        });
        match failed.get() {
            Some(e) => Err(e),
            None => Ok(plan),
        }
    }

    /// 範囲の種類 `kind` の範囲
    pub(crate) fn range_of(&self, kind: RangeKind) -> Option<Range<usize>> {
        match kind {
            RangeKind::Word => self.range_word(),
            RangeKind::ToLineHead => self.range_to_line_head(),
            RangeKind::ToLineEnd => self.range_to_line_end(),
        }
    }

    /// 選択のかかる論理行の全体(選択を行の全体に選び直すときの範囲)。選択が無ければ None
    pub(crate) fn lines_range(&self) -> Option<Range<usize>> {
        if self.sel.is_empty() && self.boxsel.is_none() {
            return None;
        }
        let (l0, l1) = self.target_lines(false)?;
        Some(self.lines_extent(l0, l1))
    }

    /// 選択のかかる表示行を、行ごとに `prefix` を付けて並べた文字列。折り返しの位置にも入力改行コードを足す。
    /// 行番号は論理行の番号(1 から)を右にそろえ、折り返しの続きの行は空白でそろえる。
    /// 選択も矩形も無ければ None
    pub(crate) fn prefixed_text(&self, prefix: &LinePrefix) -> Option<String> {
        let (l0, l1) = self.target_lines(false)?;
        let buf = self.buf;
        let layout = self.layout();
        let width = (l1 + 1).to_string().len();
        let eol = self.eol.as_str();
        let mut out = String::new();
        // 行は続けて読む(1 行ずつ `line_start` を引かない)。次の行の頭は、1 行先読みして知る
        let mut feed = LineFeed::new(buf, l0, usize::MAX);
        let mut current = feed.next_line();
        for line in l0..=l1 {
            let Some(l) = current.take() else { break };
            current = feed.next_line();
            let start = l.start;
            let end = if l.long {
                buf.line_end(line)
            } else {
                start + l.text.len()
            };
            let next = current.as_ref().map_or(buf.len_bytes(), |n| n.start);
            // 表示行の、行頭からの範囲。折り返さないときは行の全体の 1 つ
            let rows: Vec<(usize, usize)> = if !self.wrap.is_on() {
                Vec::new()
            } else if l.long {
                layout
                    .rows(line, 0, u32::MAX)
                    .iter()
                    .map(|s| (s.start, s.end))
                    .collect()
            } else {
                line_rows_with(
                    &l.text,
                    self.wrap,
                    self.metric,
                    self.rules,
                    line + 1 < buf.len_lines(),
                )
                .iter()
                .map(|s| (s.start, s.end))
                .collect()
            };
            let count = rows.len().max(1);
            for i in 0..count {
                let head = match prefix {
                    LinePrefix::Quote(q) => q.clone(),
                    LinePrefix::Number if i == 0 => format!("{:>width$}: ", line + 1),
                    LinePrefix::Number => " ".repeat(width + 2),
                };
                out.push_str(&head);
                let (a, b) = rows.get(i).copied().unwrap_or((0, end - start));
                if l.long {
                    out.push_str(&buf.slice(start + a..start + b));
                } else {
                    out.push_str(&l.text[a..b]);
                }
                if i + 1 < count {
                    out.push_str(eol);
                } else {
                    // 論理行の終わりは、本文の改行のまま
                    out.push_str(&buf.slice(end..next));
                }
            }
        }
        Some(out)
    }

    /// 選択の範囲を、折り返しの位置に入力改行コードを足した文字列にする。折り返していないとき・矩形のときは None
    pub(crate) fn wrap_break_text(&self) -> Option<String> {
        if !self.wrap.is_on() || self.boxsel.is_some() || self.sel.is_empty() {
            return None;
        }
        let buf = self.buf;
        let layout = self.layout();
        let (s, e) = (self.sel.start(), self.sel.end());
        let r0 = layout.locate(s, false).0;
        let mut r1 = layout.locate(e, false).0;
        if r1 > r0 && layout.row_range(r1).start == e {
            r1 = layout.step(r1, -1);
        }
        let mut out = String::new();
        let mut r = r0;
        loop {
            let rs = layout.row_range(r);
            let (a, b) = (s.max(rs.start), e.min(rs.end));
            if a < b {
                out.push_str(&buf.slice(a..b));
            }
            if layout.is_last_row(r) {
                // 論理行の終わりの改行(選択に入る分)
                let next = if r.line + 1 < buf.len_lines() {
                    buf.line_start(r.line + 1)
                } else {
                    buf.len_bytes()
                };
                let (a, b) = (s.max(rs.end), e.min(next));
                if a < b {
                    out.push_str(&buf.slice(a..b));
                }
            } else if r < r1 && e > rs.end {
                out.push_str(self.eol.as_str());
            }
            if r >= r1 {
                break;
            }
            let next = layout.step(r, 1);
            if next == r {
                break;
            }
            r = next;
        }
        Some(out)
    }
}

impl Editor {
    /// 折り返さない指定の ctx(論理行を単位にする操作に使う)
    fn unwrapped<'a>(ctx: &ExecCtx<'a>) -> ExecCtx<'a> {
        ExecCtx {
            columns: ctx.columns,
            page_rows: ctx.page_rows,
            wrap: WrapSpec::OFF,
        }
    }

    /// 行操作・整形・変換 `op` を 1 回の Undo 単位として適用する。記録上限を超える場合は確認を要求する。
    /// 対象が無い・変わらないときは何もしない
    pub fn line_op(&mut self, op: &LineOp, ctx: &ExecCtx, force: bool) -> Outcome {
        self.try_line_op(op, ctx, force).unwrap_or_default()
    }

    /// `line_op` の、文字コード変換で変換できない文字があったとき Err を返す版(何も書き換えない)
    pub fn try_line_op(
        &mut self,
        op: &LineOp,
        ctx: &ExecCtx,
        force: bool,
    ) -> Result<Outcome, ConvertError> {
        self.apply_line_op(*op, ctx, force, PendingOp::Line(*op))
    }

    /// `try_line_op` の、確認が要るときに作る `PendingOp` を指定する版
    fn apply_line_op(
        &mut self,
        op: LineOp,
        ctx: &ExecCtx,
        force: bool,
        pending: PendingOp,
    ) -> Result<Outcome, ConvertError> {
        if !self.editable() {
            return Ok(Outcome::default());
        }
        let upstream = self.caret_upstream;
        let Some(Plan {
            pieces,
            after,
            boxed,
        }) = self.env(ctx, None).plan_line_op(op, upstream)?
        else {
            return Ok(Outcome::default());
        };
        let out = self.commit_pieces(&pieces, after, force, || pending);
        if out.edited {
            self.set_box_after(boxed, ctx);
        }
        Ok(out)
    }

    /// 行切り取り・行コピー(折り返し単位)のコピー文字列と、行単位フラグを付けるか。対象が無ければ `None`
    pub fn row_copy(&self, ctx: &ExecCtx) -> Option<(String, bool)> {
        let cut = self.env(ctx, None).plan_row_cut(self.caret_upstream)?;
        Some((self.doc.buffer.slice(cut.copy), cut.line_mark))
    }

    /// 選択が無いときのコピー・切り取りでコピーするキャレットの論理行(改行付き。改行が無ければ入力改行コードを追加する)
    pub fn caret_line_text(&self, ctx: &ExecCtx) -> Option<String> {
        let plain = Self::unwrapped(ctx);
        let (mut text, _) = {
            let cut = self.env(&plain, None).plan_row_cut(false)?;
            (self.doc.buffer.slice(cut.copy), cut.line_mark)
        };
        if !ends_with_eol(&text, self.doc.buffer.eol_mode()) {
            text.push_str(self.doc.input_eol.as_str());
        }
        Some(text)
    }

    /// 選択が無いときの切り取りで、キャレットの論理行を消す。カーソルが 2 つ以上なら、すべてのカーソルの行
    pub fn delete_caret_line(&mut self, ctx: &ExecCtx, force: bool) -> Outcome {
        if !self.extra_cursors().is_empty() {
            if !self.editable() {
                return Outcome::default();
            }
            return self.delete_lines_at_cursors(&Self::unwrapped(ctx), force);
        }
        self.apply_line_op(
            LineOp::RowDelete,
            &Self::unwrapped(ctx),
            force,
            PendingOp::CaretLineDelete,
        )
        .unwrap_or_default()
    }

    /// 範囲の種類 `kind` の範囲(単語・行頭まで・行末まで)。選択があれば選択。矩形・空の範囲は None
    pub fn range_of_kind(&self, kind: RangeKind, ctx: &ExecCtx) -> Option<Range<usize>> {
        self.env(ctx, None).range_of(kind)
    }

    /// 選択のかかる論理行の全体の範囲(選択が無ければ None)
    pub fn selected_lines_range(&self, ctx: &ExecCtx) -> Option<Range<usize>> {
        self.env(ctx, None).lines_range()
    }

    /// 選択のかかる行に前置きを付けた文字列(選択は変えない)
    pub fn prefixed_lines(&self, prefix: &LinePrefix, ctx: &ExecCtx) -> Option<String> {
        self.env(ctx, None).prefixed_text(prefix)
    }

    /// 選択範囲を行ごとに分割した結果(論理行番号、本文範囲、行頭・内容末尾・次の行頭)。
    /// 矩形選択時は各表示行の矩形内。選択も矩形も無ければ空。呼び出し側が再取得しなくて済むよう行頭等も保持する
    pub fn selected_segments(&self, ctx: &ExecCtx) -> Vec<SelectedSegment> {
        let env = self.env(ctx, None);
        let buf = env.buf;
        let mut out = Vec::new();
        if let Some(bs) = env.boxsel {
            let (left, right) = (bs.left(), bs.right());
            let bottom = bs.bottom();
            let mut walker = env.walker(bs.top(), left, right + 1);
            while let Some((r, rc)) = walker.next_row() {
                if r > bottom {
                    break;
                }
                let next_start = if r.line + 1 < buf.len_lines() {
                    buf.line_start(r.line + 1)
                } else {
                    buf.len_bytes()
                };
                out.push(SelectedSegment {
                    line: r.line,
                    range: rc.cut(left, right),
                    line_start: buf.line_start(r.line),
                    line_end: buf.line_end(r.line),
                    next_start,
                });
            }
        } else if !env.sel.is_empty() {
            let (s, e) = (env.sel.start(), env.sel.end());
            let span = line_span(buf, s, e);
            // 行は続けて読む(1 行ずつ `line_start` を引かない)。次の行の頭は、1 行先読みして知る
            let mut feed = LineFeed::new(buf, span.first, usize::MAX);
            let mut current = feed.next_line();
            for line in span.first..=span.last {
                let Some(l) = current.take() else { break };
                current = feed.next_line();
                let ls = l.start;
                let le = if l.long {
                    buf.line_end(line)
                } else {
                    ls + l.text.len()
                };
                out.push(SelectedSegment {
                    line,
                    range: s.max(ls)..e.min(le),
                    line_start: ls,
                    line_end: le,
                    next_start: current.as_ref().map_or(buf.len_bytes(), |n| n.start),
                });
            }
        }
        out
    }

    /// 選択範囲の折り返し位置に入力改行コードを追加した文字列(折り返しオフ時は `None`)
    pub fn wrap_break_selected(&self, ctx: &ExecCtx) -> Option<String> {
        self.env(ctx, None).wrap_break_text()
    }

    /// 行単位フラグ付き文字列の貼り付け: キャレットがある論理行の先頭に挿入する。キャレットは元の文字に追従する。
    /// 選択がある・矩形のときは普通の貼り付けに任せる(None を返す)
    pub fn paste_line(&mut self, text: &str, force: bool) -> Option<Outcome> {
        if !self.editable() {
            return Some(Outcome::default());
        }
        if !self.extra_cursors().is_empty() {
            return self.paste_line_at_cursors(text, force);
        }
        if self.boxsel.is_some() || !self.sel.is_empty() || text.is_empty() {
            return None;
        }
        let mut text = text.to_string();
        if !ends_with_eol(&text, self.doc.buffer.eol_mode()) {
            text.push_str(self.doc.input_eol.as_str());
        }
        let buf = &self.doc.buffer;
        let at = buf.line_start(buf.line_of(self.sel.caret));
        let n = text.len();
        let caret = self.sel.caret + n;
        let pending = text.clone();
        let after = Selection {
            anchor: caret,
            caret,
        };
        Some(self.commit_pieces(&vec![(at..at, text)], after, force, || {
            PendingOp::PasteLine(pending)
        }))
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/lineplan/tests.rs"]
mod tests;
