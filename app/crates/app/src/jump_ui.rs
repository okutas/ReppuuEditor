//! 行ジャンプのパネル。
//! 行番号は改行単位(論理行。1 から)。数字だけの入力欄(IME は使わない)と、ジャンプ(J)・閉じる(X)。

use reppuu_config::{Id, tr};
use reppuu_core::{RowLayout, RowRef};
use reppuu_ui::{ControlId, Panel, PanelEvent, PanelLayout, PanelRow};
use reppuu_view::RowIndex;
use reppuu_view::strings;

use crate::app::Win;
use crate::edit::Notice;
use crate::keymacro::{ArgValue, UNIT_LOGICAL, UNIT_WRAPPED};
use crate::keymap::MacroOp;
use crate::search_ui::PanelKind;

pub(crate) const J_LINE: ControlId = ControlId(41);
pub(crate) const J_GO: ControlId = ControlId(42);
pub(crate) const J_CLOSE: ControlId = ControlId(43);
/// 行番号の単位のラジオ(折り返し単位 / 改行単位)
pub(crate) const J_UNIT: ControlId = ControlId(44);

/// 行番号の入力欄の幅(半角の桁数)
const LINE_COLS: u32 = 12;
/// 入力欄の行に並べる右側のボタン数(1 行あたり)
const JUMP_BUTTONS_PER_ROW: usize = 2;
/// ジャンプした行が画面の上下の端に来ないようにする余白の行数(画面が小さいときは、画面の 1/4)
const JUMP_MARGIN_ROWS: usize = 3;

/// ジャンプ先の行(0 から)。`text` は入力欄の文字列、`lines` は本文の行数。
/// 数字として読めない・空なら None。0 以下は 1 行目、最後より大きければ最後の行
pub(crate) fn parse_jump_line(text: &str, lines: usize) -> Option<usize> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // 桁あふれは「最後の行より大きい」とみなす
    let n = t.parse::<usize>().unwrap_or(usize::MAX);
    Some(n.saturating_sub(1).min(lines.saturating_sub(1)))
}

/// 折り返し単位の行番号 `n`(0 から。文書の先頭から数えた表示行の番号)に当たる表示行。
/// 対象より手前に未計測のブロックがある場合は推定値を用い、その論理行の先頭表示行を返す。
/// `est` は推定版、`exact` は正確版の `RowLayout`
pub(crate) fn row_for_number(
    index: &RowIndex,
    est: &RowLayout,
    exact: &RowLayout,
    n: u64,
) -> RowRef {
    let (line, known) = index.locate_row(n, est);
    let row = if known {
        let start = index.row_of_line(line, est).value;
        n.saturating_sub(start)
            .min(u64::from(exact.rows_in_line(line)).saturating_sub(1)) as u32
    } else {
        0
    };
    RowRef { line, row }
}

/// ジャンプ後の表示先頭行。すでに見えていて上下端から `margin` 行より内側にあれば動かさない。
/// 動かすときは、その行が画面の上から 1/3 の所に来るようにする
pub(crate) fn jump_top(top: usize, rows: usize, line: usize, margin: usize) -> usize {
    let margin = margin.min(rows / 4);
    if line >= top + margin && line + margin < top + rows {
        return top;
    }
    line.saturating_sub(rows / 3)
}

impl Win {
    fn build_jump_panel(&self) -> Panel {
        let mut p = Panel::new();
        // 行番号は半角の数字だけ(IME を使わない)
        // 追加順が Tab 移動順(見た目の順)になる
        p.add_field(J_LINE, tr(Id::PanelLineNumber), LINE_COLS, false, true)
            .add_button(J_GO, tr(Id::PanelJump), true)
            .add_button(J_CLOSE, tr(Id::PanelClose), false)
            .add_radio(
                J_UNIT,
                &[tr(Id::PanelJumpLayout), tr(Id::PanelJumpCrlf)],
                if self.jump_wrap_unit { 0 } else { 1 },
            );
        p.set_layout(
            PanelLayout::new(JUMP_BUTTONS_PER_ROW)
                .with_field_max_cols(LINE_COLS)
                .row(PanelRow::field(J_LINE, &[], &[J_GO, J_CLOSE]))
                .row(PanelRow::radio(None, J_UNIT)),
        );
        p
    }

    /// Ctrl+J: 行ジャンプのパネルを開く(ほかのパネルと入れ替える)。前回の値を入れる
    pub(crate) fn open_jump_panel(&mut self) {
        if self.panel.is_none() || self.panel_kind != PanelKind::Jump {
            self.panel = Some(self.build_jump_panel());
            self.panel_kind = PanelKind::Jump;
            self.sync_panel_eol_mode();
        }
        let last = self.jump_text.clone();
        if let Some(p) = &mut self.panel {
            p.set_text(J_LINE, &last, true);
            p.focus_control(J_LINE, true);
        }
        self.panel_focus = true;
        self.drop_search_box_focus();
        self.layout_panel();
        self.sync_ime_allowed();
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }

    pub(crate) fn jump_panel_event(&mut self, ev: &PanelEvent) {
        match *ev {
            PanelEvent::Button(J_GO) => self.do_jump(),
            PanelEvent::Button(J_CLOSE) => self.close_search_panel(),
            // 行番号の単位(アプリ終了まで保持する)
            PanelEvent::Radio(J_UNIT, i) => self.jump_wrap_unit = i == 0,
            _ => {}
        }
    }

    /// 折り返し単位の行番号 `n`(0 始まり)の表示行にキャレットを移動する。未計測の箇所は推定行へ移る。
    /// 戻り値は、その表示行
    fn jump_to_wrapped_row(&mut self, n: u64) -> Option<RowRef> {
        let gfx = self.gfx.as_ref()?;
        let spec = self.rows.spec();
        let est = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        let target = row_for_number(&self.rows, &est, &layout, n);
        let pos = layout.row_range(target).start;
        self.editor.set_caret(pos, false);
        Some(target)
    }

    /// ジャンプ後の表示先頭位置(折り返し有効時)。すでに見えていて上下端の余白より内側にあれば動かさず、
    /// 動かすときは、その表示行が画面の上から 1/3 の所に来るようにする
    fn jump_view_wrapped(&mut self, target: RowRef) {
        let (Some(geo), Some(gfx)) = (self.geometry(), self.gfx.as_ref()) else {
            return;
        };
        let layout =
            RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, self.rows.spec())
                .with_rules(self.rows.rules());
        let rows = geo.full_rows();
        let margin = JUMP_MARGIN_ROWS.min(rows / 4);
        let (pad_left, base) = crate::layout::body_top(&geo, &self.viewport);
        let at = (target >= base)
            .then(|| layout.distance(base, target, rows as u64 + 1))
            .flatten()
            .map(|d| pad_left as i64 + d);
        let keep = at.is_some_and(|a| a >= margin as i64 && a + (margin as i64) < rows as i64);
        let (top, row) = if keep {
            (self.viewport.top_line, self.viewport.top_row)
        } else {
            let (r, rest) = layout.step_rest(target, -((rows / 3) as i64));
            if rest < 0 {
                (geo.top_pad - (-rest as usize).min(geo.top_pad), 0)
            } else {
                (r.line + geo.top_pad, r.row)
            }
        };
        self.scroll_to_pos(top, row, 0);
    }

    /// ジャンプ(表のペイン): 番号をレコードの番号として、そのレコードの先頭のセルへ移る。パネルを閉じる。
    /// レコード数が未計測の範囲は、本文の行番号から推定する
    fn do_table_jump(&mut self, text: &str) {
        // 入力された番号はレコード番号として扱う(絞り込み中でも表上の表示行番号ではない)
        let Some(row) = parse_jump_line(text, self.record_total().max(1)) else {
            self.notices
                .push(Notice::Message(strings::jump_invalid().to_string()));
            self.macro_fail();
            return;
        };
        self.jump_text = text.trim().to_string();
        self.record_jump_origin();
        let buf = &self.editor.doc.buffer;
        let pos = self
            .with_record_index(|i, _| i.raw().start(row as u64))
            .unwrap_or_else(|| buf.line_start(row.min(buf.len_lines() - 1)));
        self.editor.set_caret(pos, false);
        self.close_search_panel();
        self.ensure_caret_visible();
        self.reset_blink();
        self.paint_all();
    }

    /// ジャンプ(J): その行の行頭にキャレットを置き、選択を外す。パネルを閉じる。
    /// 読み込み中は読み込み済みの末尾行までに制限する
    fn do_jump(&mut self) {
        let text = self
            .panel
            .as_ref()
            .and_then(|p| p.text(J_LINE))
            .unwrap_or_default();
        self.jump_to_line_text(&text, self.jump_wrap_unit);
    }

    /// 行番号の文字列 `text` の行へ移る(パネルのボタンと、キーマクロの実行で共通)。`wrapped` は折り返し単位の行番号
    pub(crate) fn jump_to_line_text(&mut self, text: &str, wrapped: bool) {
        let text = text.to_string();
        // 表ペインでは番号をレコード番号としてジャンプする
        if self.table_active() {
            self.do_table_jump(&text);
            return;
        }
        self.collapse_to_primary_cursor();
        // 折り返し単位の行番号: 折り返しているときだけ(折り返さないときは行と同じ)
        let by_rows = wrapped && self.rows.spec().is_on();
        let lines = if by_rows {
            self.rows.total_rows().value as usize
        } else {
            self.editor.doc.buffer.len_lines()
        };
        let Some(line) = parse_jump_line(&text, lines) else {
            // パネルは開いたまま
            self.notices
                .push(Notice::Message(strings::jump_invalid().to_string()));
            self.macro_fail();
            return;
        };
        self.jump_text = text.trim().to_string();
        // キーマクロには行番号(1 始まり)と単位を引数として記録する
        let unit = if by_rows { UNIT_WRAPPED } else { UNIT_LOGICAL };
        self.record_op(
            MacroOp::JumpToLine,
            vec![
                (
                    "line",
                    ArgValue::Int(i64::try_from(line + 1).unwrap_or(i64::MAX)),
                ),
                ("unit", ArgValue::Text(unit.to_string())),
            ],
        );
        // 移る前の位置を移動履歴に記録する
        self.record_jump_origin();
        if by_rows {
            let target = self.jump_to_wrapped_row(line as u64);
            self.close_search_panel();
            if let Some(t) = target {
                self.jump_view_wrapped(t);
            }
            self.reset_blink();
            self.paint_all();
            return;
        }
        let pos = self.editor.doc.buffer.line_start(line);
        self.editor.set_caret(pos, false);
        // パネルを閉じてから、表示位置を決める
        self.close_search_panel();
        if let Some(geo) = self.geometry() {
            let top = jump_top(
                self.viewport.top_line,
                geo.full_rows(),
                line,
                JUMP_MARGIN_ROWS,
            );
            // 行頭にキャレットを置いたため、横スクロール位置を左端へ戻す(行頭が見えていなければ戻す)
            self.scroll_to(top, 0);
        }
        self.reset_blink();
        self.paint_all();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/jump_ui/tests.rs"]
mod tests;
