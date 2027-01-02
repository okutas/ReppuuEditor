//! 複数カーソル編集の計画生成。編集前の本文から各カーソルの置換範囲と挿入文字列を算出し、
//! 単一の置換リストと編集後のキャレット位置へ統合する。コピー文字列生成も担当する。
//! 本文もエディタの状態も書き換えない。

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::boxplan::PieceList;
use crate::columns::{ColumnMetric, col_at};
use crate::editor::{Command, Editor, ExecCtx};
use crate::eol::{EolMode, eol_len_before_with, find_eol_with};
use crate::history::Selection;
use crate::lineplan::line_bounds;
use crate::multicursor::TextCursor;
use crate::nav;

/// カーソル 1 つ分の置換
struct CursorPiece {
    range: Range<usize>,
    text: String,
    /// 書き換えたあとのキャレットの位置(`text` の先頭からのバイト数)
    caret: usize,
}

impl CursorPiece {
    /// `range` を `text` に置き換えて、キャレットをその後ろに置く
    fn replace(range: Range<usize>, text: String) -> Self {
        let caret = text.len();
        Self { range, text, caret }
    }
}

/// すべてのカーソルの書き換え
#[derive(Default)]
pub(crate) struct CursorPlan {
    /// 置換の並び(位置の順で、重ならない)
    pub pieces: PieceList,
    /// カーソルごとの、書き換えたあとのキャレットの位置(位置の順)
    pub carets: Vec<usize>,
    /// すべてのカーソルが、ほかと重ならない置換を 1 つずつ持つ
    pub each: bool,
    /// どのキャレットも、入れた文字列の後ろにある
    pub at_end: bool,
    /// キャレットを、新しい本文の表示行のこの桁へ寄せる(行を消すとき)。寄せないときは空
    pub keep_cols: Vec<u32>,
}

/// カーソルごとの置換(位置の順)を、1 つの置換の並びにする。範囲が重なる置換は 1 つに合わせて、
/// 入れる文字列はカーソルの順につなぐ(隣り合うだけなら別の置換)
fn arrange(requests: Vec<CursorPiece>) -> CursorPlan {
    /// 合わせた置換 1 つと、そこにあるキャレット(入れる文字列の先頭からのバイト数)
    struct Group {
        range: Range<usize>,
        text: String,
        carets: Vec<usize>,
    }
    let count = requests.len();
    let at_end = requests.iter().all(|r| r.caret == r.text.len());
    let mut groups: Vec<Group> = Vec::with_capacity(count);
    for request in requests {
        let mut group = Group {
            range: request.range,
            text: request.text,
            carets: vec![request.caret],
        };
        while let Some(mut top) = groups.pop_if(|top| group.range.start < top.range.end) {
            let shift = top.text.len();
            top.carets.extend(group.carets.iter().map(|c| c + shift));
            top.text.push_str(&group.text);
            top.range = top.range.start.min(group.range.start)..top.range.end.max(group.range.end);
            group = top;
        }
        groups.push(group);
    }
    let merged = groups.len() < count;
    let mut plan = CursorPlan {
        carets: Vec::with_capacity(count),
        at_end,
        ..CursorPlan::default()
    };
    // ここまでの置換で、本文が長くなった量
    let mut shift = 0isize;
    for g in groups {
        let start = g.range.start.saturating_add_signed(shift);
        plan.carets.extend(g.carets.iter().map(|c| start + c));
        shift += g.text.len() as isize - g.range.len() as isize;
        if !g.range.is_empty() || !g.text.is_empty() {
            plan.pieces.push((g.range, g.text));
        }
    }
    plan.each = !merged && plan.pieces.len() == count;
    plan
}

/// 桁 `col` から `text` を並べたあとの桁
fn advance_col(text: &str, col: u32, metric: &dyn ColumnMetric) -> u32 {
    text.graphemes(true)
        .fold(col, |col, g| col + metric.measure(g, col).0)
}

/// 文字列を、カーソル 1 つに 1 行ずつ分ける。行の数が `count` でなければ None(全体を使う)。
/// 終わりの改行 1 つは行に数えない。`with_eol` なら、行に改行を含める
fn split_lines(text: &str, count: usize, mode: EolMode, with_eol: bool) -> Option<Vec<&str>> {
    let bounds = line_bounds(text, mode);
    (bounds.len() == count).then(|| {
        bounds
            .into_iter()
            .map(|(start, end, next)| &text[start..if with_eol { next } else { end }])
            .collect()
    })
}

/// 改行を `eol_len` バイトの改行にそろえたあとの長さ(文字列は作らない)
fn normalized_len(text: &str, eol_len: usize, mode: EolMode) -> usize {
    let b = text.as_bytes();
    let mut len = text.len();
    let mut at = 0;
    while let Some((p, n)) = find_eol_with(&b[at..], mode) {
        len = len - n + eol_len;
        at += p + n;
    }
    len
}

/// コピーする選択文字列を改行で連結する。前の文字列が改行で終わる場合と末尾には付与しない
fn join_copied(parts: impl Iterator<Item = String>, eol: &str, mode: EolMode) -> String {
    let mut out = String::new();
    for (i, part) in parts.enumerate() {
        if i > 0 && eol_len_before_with(out.as_bytes(), out.len(), mode) == 0 {
            out.push_str(eol);
        }
        out.push_str(&part);
    }
    out
}

impl Editor {
    /// 同じ文字列を打つときの、カーソル 1 つ分の置換。上書きで置き換える範囲は `limit` を越えない
    fn typed_piece(
        &self,
        sel: Selection,
        limit: usize,
        text: &str,
        ctx: Option<&ExecCtx>,
    ) -> CursorPiece {
        if !sel.is_empty() {
            return CursorPiece::replace(sel.start()..sel.end(), text.to_string());
        }
        let start = sel.caret;
        if !self.overwrite {
            return CursorPiece::replace(start..start, text.to_string());
        }
        let end = self.overwrite_end_from(start, text, limit);
        let pad = if self.edits.overwrite_fill_space {
            self.overwrite_pad(start..end, text, ctx)
        } else {
            0
        };
        CursorPiece {
            range: start..end,
            text: format!("{text}{}", " ".repeat(pad)),
            caret: text.len(),
        }
    }

    /// 次のカーソルの始まり(最後のカーソルは本文の終わり)
    fn next_start(&self, cursors: &[TextCursor], i: usize) -> usize {
        cursors
            .get(i + 1)
            .map_or(self.doc.buffer.len_bytes(), |c| c.sel.start())
    }

    /// すべてのカーソルに `text` を打つ
    pub(crate) fn plan_typed(
        &self,
        cursors: &[TextCursor],
        text: &str,
        ctx: Option<&ExecCtx>,
    ) -> CursorPlan {
        let requests = cursors
            .iter()
            .enumerate()
            .map(|(i, c)| self.typed_piece(c.sel, self.next_start(cursors, i), text, ctx))
            .collect();
        arrange(requests)
    }

    /// すべてのカーソルに Tab を入れる。空白に置き換えるときは、カーソルごとに次のタブの位置まで
    pub(crate) fn plan_tab(&self, cursors: &[TextCursor], ctx: &ExecCtx) -> CursorPlan {
        let buf = &self.doc.buffer;
        let mut requests = Vec::with_capacity(cursors.len());
        // 前のカーソルで書き換えた範囲の終わりと、入れた文字列の後ろの桁(書き換えたあとの本文で)
        let mut prev: Option<(usize, u32)> = None;
        for (i, c) in cursors.iter().enumerate() {
            let start = c.sel.start();
            let col = if !self.indent.replace_tabs {
                0
            } else {
                match prev {
                    Some((end, col)) if buf.line_of(end) == buf.line_of(start) => {
                        advance_col(&buf.slice(end..start), col, ctx.columns)
                    }
                    _ => col_at(buf, ctx.columns, buf.line_of(start), start),
                }
            };
            let tab = self.tab_text_at(col);
            let piece = self.typed_piece(c.sel, self.next_start(cursors, i), &tab, Some(ctx));
            prev = Some((piece.range.end, col + piece.text.len() as u32));
            requests.push(piece);
        }
        arrange(requests)
    }

    /// すべてのカーソルで改行する。各行のインデントを引き継ぎ、設定が有効なら直前の空白を削除する
    pub(crate) fn plan_newline(&self, cursors: &[TextCursor]) -> CursorPlan {
        let buf = &self.doc.buffer;
        let eol = self.doc.input_eol.as_str();
        // 前のカーソルの (行の頭, 改行する位置, 字下げ, 直前の空白の長さ)。
        // 同じ行の次のカーソルは、前の位置から先だけを調べる
        let mut prev: Option<(usize, usize, String, usize)> = None;
        let mut requests = Vec::with_capacity(cursors.len());
        for c in cursors {
            let pos = c.sel.start();
            let ls = buf.line_start(buf.line_of(pos));
            let same = prev.take().filter(|p| p.0 == ls);
            let from = same.as_ref().map_or(ls, |p| p.1);
            let mut indent = String::new();
            if self.indent.auto_indent {
                // 字下げが前の位置まで続いていたときだけ、その先も字下げに含まれる
                let reaches = same.as_ref().is_none_or(|p| p.2.len() == p.1 - ls);
                indent = same.as_ref().map_or_else(String::new, |p| p.2.clone());
                if reaches {
                    indent.push_str(&self.auto_indent_chars(&buf.slice(from..pos)));
                }
            }
            let mut blank = 0;
            if self.indent.trim_on_newline {
                blank = self.blank_run_between(from, pos);
                if blank == pos - from {
                    blank += same.as_ref().map_or(0, |p| p.3);
                }
            }
            requests.push(CursorPiece::replace(
                pos - blank..c.sel.end(),
                format!("{eol}{indent}"),
            ));
            prev = Some((ls, pos, indent, blank));
        }
        arrange(requests)
    }

    /// 削除のコマンドを、すべてのカーソルで行う。選択があるカーソルは選択を、無いカーソルは
    /// コマンドの範囲を消す(`Command::Delete` などの削除でないコマンドは渡さない)
    pub(crate) fn plan_delete(&self, cursors: &[TextCursor], cmd: Command) -> CursorPlan {
        let buf = &self.doc.buffer;
        let requests = cursors
            .iter()
            .map(|c| {
                let at = c.sel.caret;
                let range = if !c.sel.is_empty() {
                    c.sel.start()..c.sel.end()
                } else {
                    match cmd {
                        Command::Backspace => nav::prev_boundary(buf, at)..at,
                        Command::Delete => at..nav::next_boundary(buf, at),
                        Command::DeleteWordLeft => nav::word_left(buf, at)..at,
                        Command::DeleteWordRight => at..nav::word_right(buf, at),
                        _ => at..at,
                    }
                };
                CursorPiece::replace(range, String::new())
            })
            .collect();
        arrange(requests)
    }

    /// すべてのカーソルの選択を消す(選択の無いカーソルは残る)
    pub(crate) fn plan_delete_selections(&self, cursors: &[TextCursor]) -> CursorPlan {
        let requests = cursors
            .iter()
            .map(|c| CursorPiece::replace(c.sel.start()..c.sel.end(), String::new()))
            .collect();
        arrange(requests)
    }

    /// 貼り付けで挿入する合計バイト数。文字列を生成せずサイズだけで算出する
    pub(crate) fn cursor_paste_len(&self, text: &str, count: usize, normalize: bool) -> usize {
        let mode = self.doc.buffer.eol_mode();
        let bounds = line_bounds(text, mode);
        if bounds.len() == count {
            return bounds.iter().map(|&(start, end, _)| end - start).sum();
        }
        let len = if normalize {
            normalized_len(text, self.doc.input_eol.as_str().len(), mode)
        } else {
            text.len()
        };
        len.saturating_mul(count)
    }

    /// 貼り付け。行の数がカーソルの数と同じなら 1 行ずつ、違えばすべてのカーソルに全体を入れる。
    /// `whole` は、全体を入れるときの文字列(改行をそろえたもの)を作る
    pub(crate) fn plan_paste(
        &self,
        cursors: &[TextCursor],
        text: &str,
        whole: impl FnOnce() -> String,
    ) -> CursorPlan {
        let range = |c: &TextCursor| c.sel.start()..c.sel.end();
        let requests = match split_lines(text, cursors.len(), self.doc.buffer.eol_mode(), false) {
            Some(lines) => cursors
                .iter()
                .zip(lines)
                .map(|(c, line)| CursorPiece::replace(range(c), line.to_string()))
                .collect(),
            None => {
                let whole = whole();
                cursors
                    .iter()
                    .map(|c| CursorPiece::replace(range(c), whole.clone()))
                    .collect()
            }
        };
        arrange(requests)
    }

    /// カーソルのある論理行の番号(位置の順。同じ行は 1 回)
    fn cursor_lines(&self, cursors: &[TextCursor]) -> Vec<usize> {
        let mut lines: Vec<usize> = cursors
            .iter()
            .map(|c| self.doc.buffer.line_of(c.sel.caret))
            .collect();
        lines.dedup();
        lines
    }

    /// 行単位フラグ付き文字列の貼り付け: 各カーソルがある論理行の先頭に挿入する(`text` は末尾改行必須)。
    /// 行の数がカーソルのある行の数と同じなら 1 行ずつ、違えばすべての行に全体を入れる。
    /// カーソルは元の文字に付いていく。入れる量が `limit` を超えるなら None
    pub(crate) fn plan_line_paste(
        &self,
        cursors: &[TextCursor],
        text: &str,
        limit: usize,
    ) -> Option<CursorPlan> {
        let buf = &self.doc.buffer;
        let lines = self.cursor_lines(cursors);
        let split = split_lines(text, lines.len(), buf.eol_mode(), true);
        let total = match split {
            Some(_) => text.len(),
            None => text.len().saturating_mul(lines.len()),
        };
        if total > limit {
            return None;
        }
        let mut plan = CursorPlan::default();
        for (i, &line) in lines.iter().enumerate() {
            let at = buf.line_start(line);
            let part = split.as_ref().map_or(text, |s| s[i]);
            plan.pieces.push((at..at, part.to_string()));
        }
        let mut pieces = plan.pieces.iter().peekable();
        let mut shift = 0;
        for c in cursors {
            while let Some((_, t)) = pieces.next_if(|(r, _)| r.start <= c.sel.caret) {
                shift += t.len();
            }
            plan.carets.push(c.sel.caret + shift);
        }
        Some(plan)
    }

    /// カーソルのある論理行を消す(改行を含む)。改行の無い最後の行を消すときは、前の行の改行も消す。
    /// キャレットは、下から上がってくる行の、元の桁に近い所
    pub(crate) fn plan_line_delete(&self, cursors: &[TextCursor], ctx: &ExecCtx) -> CursorPlan {
        let buf = &self.doc.buffer;
        let lines = self.cursor_lines(cursors);
        // 続いた行は 1 つの範囲にする
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for &line in &lines {
            match spans.last_mut() {
                Some(s) if line == s.1 + 1 => s.1 = line,
                _ => spans.push((line, line)),
            }
        }
        let mut plan = CursorPlan::default();
        for &(first, last) in &spans {
            let mut start = buf.line_start(first);
            let end = if last + 1 < buf.len_lines() {
                buf.line_start(last + 1)
            } else {
                buf.len_bytes()
            };
            if end == buf.len_bytes() && buf.eol_len_before(end) == 0 && start > 0 {
                start -= buf.eol_len_before(start);
            }
            if start < end {
                plan.pieces.push((start..end, String::new()));
            }
        }
        // キャレットは、消した範囲の頭に寄せてから、元の桁へ
        let mut pieces = plan.pieces.iter().peekable();
        let mut removed = 0;
        let layout = self.env(ctx, None).layout();
        for c in cursors {
            let at = c.sel.caret;
            while let Some((r, _)) = pieces.next_if(|(r, _)| r.end < at) {
                removed += r.len();
            }
            let at = pieces
                .peek()
                .filter(|(r, _)| r.start <= at)
                .map_or(at, |(r, _)| r.start);
            plan.carets.push(at - removed);
            plan.keep_cols
                .push(layout.locate(c.sel.caret, c.caret_upstream).1);
        }
        plan
    }

    /// 全カーソル分のコピー文字列と行単位フラグ。選択ありカーソルの文字列を位置順に連結する。
    /// `wrap_breaks` が真なら折り返し位置にも改行を入れる。選択が全く無く `empty_line` が真なら
    /// 各カーソルの論理行(重複排除)を返す。コピー対象が無ければ `None`
    pub fn cursors_copy_text(
        &self,
        ctx: &ExecCtx,
        empty_line: bool,
        wrap_breaks: bool,
    ) -> Option<(String, bool)> {
        let buf = &self.doc.buffer;
        let mode = buf.eol_mode();
        let eol = self.doc.input_eol.as_str();
        let cursors = self.base_cursors().0;
        let mut selected = cursors.iter().filter(|c| !c.sel.is_empty()).peekable();
        if selected.peek().is_some() {
            let mut env = self.env(ctx, None);
            env.boxsel = None;
            let parts = selected.map(|c| {
                env.sel = c.sel;
                wrap_breaks
                    .then(|| env.wrap_break_text())
                    .flatten()
                    .unwrap_or_else(|| buf.slice(c.sel.start()..c.sel.end()))
            });
            return Some((join_copied(parts, eol, mode), false));
        }
        if !empty_line {
            return None;
        }
        let mut out = String::new();
        for line in self.cursor_lines(&cursors) {
            let start = buf.line_start(line);
            let end = if line + 1 < buf.len_lines() {
                buf.line_start(line + 1)
            } else {
                buf.len_bytes()
            };
            if start == end {
                continue;
            }
            out.push_str(&buf.slice(start..end));
            if eol_len_before_with(out.as_bytes(), out.len(), mode) == 0 {
                out.push_str(eol);
            }
        }
        (!out.is_empty()).then_some((out, true))
    }
}
