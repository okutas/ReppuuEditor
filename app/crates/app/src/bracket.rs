//! 対括弧検索(移動)と、キャレット隣接括弧の強調表示。
//!
//! 本文は一定サイズのチャンクごとに読み込み、入れ子を計測する `reppuu_syntax::BracketScan` へ渡す。
//! 検索は UI スレッド上で一定量だけ走査し、完了しなければバックグラウンドで継続する(次を検索と同じ構成)。
//! 強調表示は画面に見えている範囲のみで探索した結果を `Win` に保持し、変化時に前後の括弧行を再描画する。

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_core::{TextBuffer, WrapRules, WrapSpec};
use reppuu_platform::Rect;
use reppuu_syntax::{BracketScan, ScanDir, bracket_of};
use reppuu_view::{BracketPair, ScreenParams, strings, visible_cell, visible_text_range};

use crate::app::Win;

/// UI スレッドで対括弧検索を走査する上限(バイト)。見つからなければ続きをバックグラウンドで探す
pub(crate) const BRACKET_UI_BUDGET: usize = 1024 * 1024;
/// 強調表示のために走査する上限(バイト)。上限までに対が見つからなければ強調しない
const HIGHLIGHT_SCAN_MAX: usize = 1024 * 1024;
/// 本文から一度に読み込むチャンクサイズの上限(バイト。中止フラグの確認間隔)
const PIECE_MAX: usize = 64 * 1024;

/// キャレットに隣接する括弧
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Adjacent {
    /// 括弧の本文上の位置
    pub pos: usize,
    pub ch: char,
    /// キャレット直後の括弧か(false なら直前)
    pub after: bool,
}

/// 位置 `pos` の直後の文字
fn char_after(buf: &TextBuffer, pos: usize) -> Option<char> {
    if pos >= buf.len_bytes() {
        return None;
    }
    let ci = buf.chunk_index_at(pos);
    let start = buf.chunk_start(ci)?;
    buf.chunk_str(ci)?.get(pos - start..)?.chars().next()
}

/// 位置 `pos` の直前の文字
fn char_before(buf: &TextBuffer, pos: usize) -> Option<char> {
    if pos == 0 || pos > buf.len_bytes() {
        return None;
    }
    let ci = buf.chunk_index_at(pos - 1);
    let start = buf.chunk_start(ci)?;
    buf.chunk_str(ci)?.get(..pos - start)?.chars().next_back()
}

/// キャレット `caret` に隣接する括弧: 直後の文字が括弧ならそれを、そうでなければ直前の文字が括弧ならそれを返す
pub(crate) fn adjacent_bracket(buf: &TextBuffer, caret: usize) -> Option<Adjacent> {
    let caret = caret.min(buf.len_bytes());
    if let Some(ch) = char_after(buf, caret)
        && bracket_of(ch).is_some()
    {
        return Some(Adjacent {
            pos: caret,
            ch,
            after: true,
        });
    }
    let ch = char_before(buf, caret)?;
    bracket_of(ch)?;
    Some(Adjacent {
        pos: caret - ch.len_utf8(),
        ch,
        after: false,
    })
}

/// 対括弧検索の結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BracketStep {
    /// 対になる括弧の本文上の位置
    Found(usize),
    /// 範囲の端まで走査しても見つからなかった
    NotFound,
    /// 走査量の上限に達した(続きあり)
    Pending,
    /// 中止された
    Canceled,
}

/// 対括弧検索のジョブ(進捗を保持し、中断位置から継続可能)
#[derive(Clone, Copy, Debug)]
pub(crate) struct BracketJob {
    scan: BracketScan,
    /// 次に読む位置(前方検索時は範囲の始端、後方検索時は終端)
    cursor: usize,
    /// 探索境界(前方検索時は範囲の終端、後方検索時は始端)
    bound: usize,
    /// 発見した対括弧の位置からキャレット配置位置までのオフセット
    land: usize,
}

impl BracketJob {
    /// 隣接括弧 `adj` の対を、本文範囲 `limit` 内で探す。括弧でなければ None。
    /// 発見後のキャレット位置は、直後の括弧起点なら対括弧の直前、直前の括弧起点なら対括弧の直後
    pub(crate) fn new(adj: &Adjacent, limit: Range<usize>) -> Option<Self> {
        let scan = BracketScan::from_bracket(adj.ch)?;
        let (cursor, bound) = match scan.dir() {
            ScanDir::Forward => (adj.pos + adj.ch.len_utf8(), limit.end),
            ScanDir::Backward => (adj.pos, limit.start),
        };
        let land = if adj.after {
            0
        } else {
            scan.partner().len_utf8()
        };
        Some(Self {
            scan,
            cursor,
            bound,
            land,
        })
    }

    /// 発見した対括弧の位置からキャレット配置位置までのオフセット
    pub(crate) fn land(&self) -> usize {
        self.land
    }

    /// 探索対象の対括弧文字
    pub(crate) fn partner(&self) -> char {
        self.scan.partner()
    }

    /// 最大 `budget` バイト走査する。`cancel` が立ったら中止する。上限到達で続きがあれば `Pending`
    pub(crate) fn run(
        &mut self,
        buf: &TextBuffer,
        budget: usize,
        cancel: &AtomicBool,
    ) -> BracketStep {
        let mut left = budget;
        match self.scan.dir() {
            ScanDir::Forward => {
                while self.cursor < self.bound {
                    if cancel.load(Ordering::Acquire) {
                        return BracketStep::Canceled;
                    }
                    if left == 0 {
                        return BracketStep::Pending;
                    }
                    let ci = buf.chunk_index_at(self.cursor);
                    let (Some(start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
                        break;
                    };
                    let from = self.cursor - start;
                    let end = (self.bound - start).min(text.len());
                    // チャンク終端は文字境界まで進める(最低 1 文字は進む)
                    let mut to = end.min(from.saturating_add(PIECE_MAX.min(left)));
                    while !text.is_char_boundary(to) {
                        to += 1;
                    }
                    if to <= from {
                        break;
                    }
                    if let Some(q) = self.scan.feed(&text[from..to], start + from) {
                        return BracketStep::Found(q);
                    }
                    left = left.saturating_sub(to - from);
                    self.cursor = start + to;
                }
            }
            ScanDir::Backward => {
                while self.cursor > self.bound {
                    if cancel.load(Ordering::Acquire) {
                        return BracketStep::Canceled;
                    }
                    if left == 0 {
                        return BracketStep::Pending;
                    }
                    let ci = buf.chunk_index_at(self.cursor - 1);
                    let (Some(start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
                        break;
                    };
                    let to = self.cursor - start;
                    // チャンク始端は文字境界まで戻す(最低 1 文字は進む)
                    let want = self
                        .bound
                        .max(start)
                        .max(self.cursor.saturating_sub(PIECE_MAX.min(left)));
                    let mut from = want - start;
                    while !text.is_char_boundary(from) {
                        from -= 1;
                    }
                    if from >= to {
                        break;
                    }
                    if let Some(q) = self.scan.feed(&text[from..to], start + from) {
                        return BracketStep::Found(q);
                    }
                    left = left.saturating_sub(to - from);
                    self.cursor = start + from;
                }
            }
        }
        BracketStep::NotFound
    }
}

/// 強調表示する対括弧: キャレット隣接括弧とその対。画面の可視範囲内のみで上限バイト数まで走査し、
/// いずれかが画面外、または上限までに見つからない場合は None
pub(crate) fn bracket_pair(p: &ScreenParams) -> Option<BracketPair> {
    let buf = &p.doc.buffer;
    let adj = adjacent_bracket(buf, p.edit.selection.caret)?;
    visible_cell(p, adj.pos)?;
    let range = visible_text_range(p)?;
    let mut job = BracketJob::new(&adj, range)?;
    // 走査量は上限まで。上限で見つからなければ(続きがあっても)強調しない
    let BracketStep::Found(q) = job.run(buf, HIGHLIGHT_SCAN_MAX, &AtomicBool::new(false)) else {
        return None;
    };
    visible_cell(p, q)?;
    Some([
        (adj.pos, adj.pos + adj.ch.len_utf8()),
        (q, q + job.partner().len_utf8()),
    ])
}

/// 強調位置を再計算するかを判定する状態スナップショット
#[derive(Clone, Debug, PartialEq, Eq)]
enum HighlightKey {
    /// 強調しないタイプ
    Off,
    On {
        caret: usize,
        generation: u64,
        bytes: usize,
        top_line: usize,
        top_row: u32,
        left_col: u32,
        rows: usize,
        cols: u32,
        top_pad: usize,
        text_x: i32,
        cell_width_bits: u32,
        tab_width: u32,
        wrap: WrapSpec,
        /// 折り返しルール(異なると表示行の切れ目が変わる)
        rules: WrapRules,
        composing: bool,
    },
}

/// 強調中の対括弧(計算時の状態と結果)
#[derive(Default)]
pub(crate) struct BracketState {
    /// 結果計算時の状態。None(未計算・無効化済み)なら次回描画時に再計算する
    last: Option<HighlightKey>,
    /// 強調中の 2 つの括弧
    pub(crate) pair: Option<BracketPair>,
}

impl BracketState {
    /// 次回描画時に再計算するよう無効化する
    pub(crate) fn invalidate(&mut self) {
        self.last = None;
    }
}

impl Win {
    // ---- 対括弧の検索(移動) ----

    /// 対括弧検索(Ctrl+[・Ctrl+])。キャレット隣接括弧の対へキャレットを移動する(選択解除)。
    /// 隣に括弧がなければ警告音のみ。UI スレッドで一定量走査し、続きはバックグラウンドで探索する
    pub(crate) fn find_matching_bracket(&mut self) {
        if self.editor.is_busy() {
            return;
        }
        let buf = &self.editor.doc.buffer;
        let Some(adj) = adjacent_bracket(buf, self.editor.selection().caret) else {
            self.bracket_beep();
            return;
        };
        let Some(mut job) = BracketJob::new(&adj, 0..buf.len_bytes()) else {
            return;
        };
        // 実行中のバックグラウンド処理があれば中止する
        self.abort_background();
        let step = job.run(
            &self.editor.doc.buffer,
            BRACKET_UI_BUDGET,
            &AtomicBool::new(false),
        );
        if step == BracketStep::Pending {
            self.start_bracket_bg(job);
            return;
        }
        self.on_bracket_step(step, job.land());
    }

    /// 対括弧探索の結果を反映する(UI スレッドで完了、またはバックグラウンドから受信)
    pub(crate) fn on_bracket_step(&mut self, step: BracketStep, land: usize) {
        match step {
            BracketStep::Found(pos) => {
                // 移動履歴には入れない
                self.status_notice = None;
                self.editor.set_caret(pos + land, false);
                self.reset_blink();
                self.ensure_caret_visible();
                self.paint_all();
            }
            BracketStep::NotFound => {
                self.status_notice = Some(strings::bracket_not_found().to_string());
                self.bracket_beep();
                self.repaint_status();
            }
            BracketStep::Pending | BracketStep::Canceled => self.repaint_status(),
        }
    }

    /// 警告音
    fn bracket_beep(&self) {
        self.message_box.beep();
    }

    // ---- 対括弧の強調 ----

    fn highlight_key(&self) -> Option<HighlightKey> {
        if !self.tview().bracket_highlight {
            return Some(HighlightKey::Off);
        }
        let geo = self.geometry()?;
        let gfx = self.gfx.as_ref()?;
        let vp = &self.viewport;
        Some(HighlightKey::On {
            caret: self.editor.selection().caret,
            generation: self.generation,
            bytes: self.editor.doc.buffer.len_bytes(),
            top_line: vp.top_line,
            top_row: vp.top_row,
            left_col: vp.left_col,
            rows: geo.visible_rows(),
            cols: geo.visible_cols(),
            top_pad: geo.top_pad,
            text_x: geo.text_x(),
            cell_width_bits: geo.metrics.cell_width.to_bits(),
            tab_width: gfx.columns.tab_width(),
            wrap: self.rows.spec(),
            rules: self.rows.rules().clone(),
            composing: self.preedit.as_ref().is_some_and(|p| !p.text.is_empty()),
        })
    }

    /// 状態が変わっていれば強調する括弧を再計算して保持する。強調する 2 つの括弧が変化したときは、
    /// 前回と今回の括弧がある行(再描画範囲)を返す。描画前に呼ぶ
    pub(crate) fn sync_bracket_highlight(&mut self) -> Vec<Rect> {
        let Some(key) = self.highlight_key() else {
            return Vec::new();
        };
        if self.brackets.last.as_ref() == Some(&key) {
            return Vec::new();
        }
        let new = match &key {
            HighlightKey::On {
                composing: false, ..
            } => self.with_params(bracket_pair).flatten(),
            _ => None,
        };
        let old = std::mem::replace(&mut self.brackets.pair, new);
        self.brackets.last = Some(key);
        if old == new {
            return Vec::new();
        }
        let mut rects: Vec<Rect> = Vec::new();
        for pair in [old, new].into_iter().flatten() {
            for rect in self.bracket_rows(&pair) {
                if !rects.contains(&rect) {
                    rects.push(rect);
                }
            }
        }
        rects
    }

    /// 強調する 2 つの括弧がある画面行の矩形(行番号欄と本文の幅)
    fn bracket_rows(&self, pair: &BracketPair) -> Vec<Rect> {
        self.with_params(|p| {
            let geo = p.geometry;
            let area = geo.rows_area();
            pair.iter()
                .filter_map(|&(start, _)| visible_cell(p, start))
                .map(|(row, _)| Rect::new(area.x, geo.row_y(row), area.w, geo.line_height()))
                .collect()
        })
        .unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/bracket/tests.rs"]
mod tests;
