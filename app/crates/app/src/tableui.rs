//! 表形式表示のキーとマウス: 今のセル・範囲の動き、列の境のドラッグ、スクロールバー、ホイール。
//!
//! 表のペインでは、表のキーを本文のキーより先に取る。本文のキャレットは今のセルが持つフィールドの始まりに置いたまま
//! (本文の位置で動く機能が、そのまま使えるように)。本文をキャレットの所で書き換える操作は、表のペインでは通さない。

use std::time::Instant;

use reppuu_view::{
    BarHit, HitParams, Move, Pages, Select, TableHit, apply_move, apply_select, click_cell,
    select_columns, select_rows, table_horizontal_scroll, table_vertical_scroll, top_from_scroll,
};
use winit::event::KeyEvent;
use winit::window::CursorIcon;

use crate::app::{BarDrag, Win};
use crate::edit::{AUTOSCROLL_INTERVAL, TextDrag};
use crate::keymap::{AppCommand, TableKey};
use crate::keyname::KeyStroke;
use crate::keytable::{self, Binding};
use crate::tableedit::EditMode;
use crate::tablestate::TableDrag;
use reppuu_core::Command;

/// 表のペインでのコマンドの扱い
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Intercept {
    /// 表の全体を選ぶ
    SelectAll,
    /// 本文には通さない
    Block,
    /// 範囲のセルの値を消す
    Clear,
    /// 範囲のセルをタブ区切りの文字列でコピーする
    Copy,
    /// コピーして、すぐ値を消す
    Cut,
    /// タブ区切りの文字列を、今のセルから貼る
    Paste,
    /// いつもどおり通す
    Pass,
}

/// コマンドの、表のペインでの扱い。元に戻す・やり直しと、本文のコマンドでないもの(検索・置換・ジャンプなど)は通し、
/// 本文のコマンドは「すべて選択」と切り取り・コピー・貼り付け・値を消すのほかすべて止める(コマンドが増えても漏れないように)。
/// 矩形貼り付けと、表のペインで使わないブックマークも止める
pub(crate) fn intercept_of(cmd: AppCommand) -> Intercept {
    match cmd {
        AppCommand::Edit(Command::SelectAll) => Intercept::SelectAll,
        AppCommand::Edit(Command::Undo | Command::Redo) => Intercept::Pass,
        // 編集(E)の「削除」は、範囲のセルの値を消す
        AppCommand::Edit(Command::Delete) => Intercept::Clear,
        AppCommand::Copy => Intercept::Copy,
        AppCommand::Cut => Intercept::Cut,
        AppCommand::Paste => Intercept::Paste,
        AppCommand::Edit(_)
        | AppCommand::PasteBox
        | AppCommand::RowCut
        | AppCommand::Line(_)
        | AppCommand::RangeEdit { .. }
        | AppCommand::InsertDateTime { .. }
        | AppCommand::InsertRecent { .. }
        | AppCommand::ControlCode
        | AppCommand::DecodeSave { .. }
        | AppCommand::CopyAs(_)
        | AppCommand::SelectWord
        | AppCommand::SelectLine
        | AppCommand::SelectNextMatch
        | AppCommand::CursorsAtLineEnds
        | AppCommand::CenterLine
        | AppCommand::Complete
        | AppCommand::Reconvert
        | AppCommand::BookmarkToggle
        | AppCommand::BookmarkNext
        | AppCommand::BookmarkPrev
        | AppCommand::BookmarkClear
        | AppCommand::BookmarkList
        | AppCommand::Compare
        | AppCommand::DiffDialog
        | AppCommand::DiffNext
        | AppCommand::DiffPrev
        | AppCommand::DiffReset => Intercept::Block,
        _ => Intercept::Pass,
    }
}

impl Win {
    // ---- キー ----

    /// 表ペインのキー処理(`stroke` は押したキーの名前)。扱ったら true(本文のコマンドには回さない)。
    /// 入力欄が開いていれば欄のキーを優先。閉じていれば表形式表示専用のキーテーブルだけを参照する
    pub(crate) fn table_key(&mut self, event: &KeyEvent, stroke: Option<KeyStroke>) -> bool {
        if !self.table_active() {
            return false;
        }
        if self.table.edit.is_some() {
            return self.cell_edit_key(event);
        }
        match stroke.and_then(keytable::lookup_table) {
            // 範囲の外す Esc で、外す範囲が無いときは、本文の表のいつもの Esc へ回す
            Some(Binding::Run(AppCommand::Cell(key))) if self.cell_key_falls_back(key) => false,
            Some(Binding::Run(cmd)) => {
                self.run_command(cmd);
                true
            }
            Some(Binding::Nothing) => true,
            None => false,
        }
    }

    /// セルの動きのコマンドが、表のペインでは働かず、いつもの Esc(パネルを閉じる・中止など)に回るか。
    /// 範囲を外す Esc で、外す範囲が無いとき、またはバックグラウンドでの書き換え中・絞り込み中(中止を優先する)
    fn cell_key_falls_back(&self, key: TableKey) -> bool {
        key == TableKey::Select(Select::Clear)
            && (!self.table_has_range() || self.table_job_running() || self.filter_job.is_some())
    }

    /// 表のペインのセルの動きを行う。表のペインが働いていて、入力欄が閉じているときだけ働く
    pub(crate) fn run_cell(&mut self, key: TableKey) {
        if !self.table_active() || self.table.edit.is_some() {
            return;
        }
        if self.cell_key_falls_back(key) {
            self.run_command(AppCommand::Cancel);
            return;
        }
        match key {
            TableKey::Edit => {
                self.table_start_edit(EditMode::Edit);
            }
            TableKey::Erase => {
                self.table_start_edit(EditMode::Input);
            }
            TableKey::ClearCells => self.table_clear_range(),
            TableKey::Select(sel) => self.table_edit_view(false, |v, _, _, _| apply_select(v, sel)),
            TableKey::Move { mv, extend } => self.table_do_move(mv, extend),
        }
    }

    /// 今のセルを動かす(範囲を広げるなら `extend`)。見えるようにスクロールする
    pub(crate) fn table_do_move(&mut self, mv: Move, extend: bool) {
        let last_fields = if mv == Move::DocEnd {
            self.last_record_fields(self.table_size())
        } else {
            1
        };
        self.table_edit_view(true, |v, size, frame, widths| {
            let pages = Pages {
                rows: frame.full_rows(),
                cols: frame.full_cols(widths, v.left, size.cols),
                last_record_fields: last_fields,
            };
            apply_move(v, mv, extend, size, pages);
        });
    }

    /// 表のペイン `n` の、1 ページ分のレコード数と列数(スクロールバーの空き部分のクリックと同じ)。
    /// 表のペインでなければ None
    pub(crate) fn table_wheel_page(&self, n: usize) -> Option<(i64, i64)> {
        let view = self.pane_table(n)?;
        let size = self.table_size();
        let frame = self.table_frame(n)?;
        let rows = table_vertical_scroll(&frame, size.records, view.top).page;
        let cols = table_horizontal_scroll(&frame, &self.table.widths, view.left, size.cols).page;
        Some((
            i64::try_from(rows).unwrap_or(i64::MAX),
            i64::try_from(cols).unwrap_or(i64::MAX),
        ))
    }

    /// 表のペインでは通さないコマンドを受ける(本文をキャレットの所で書き換える操作、本文のキャレット・矩形の動き)。
    /// 「すべて選択」は表の全体を選ぶ。受けたら true。元に戻す・やり直し・検索・置換・ジャンプなどは通す
    pub(crate) fn table_intercepts(&mut self, cmd: AppCommand) -> bool {
        if !self.table_active() {
            return false;
        }
        match intercept_of(cmd) {
            Intercept::SelectAll => {
                self.table_select_all();
                true
            }
            Intercept::Clear => {
                self.table_clear_range();
                true
            }
            Intercept::Copy => {
                self.table_copy();
                true
            }
            Intercept::Cut => {
                self.table_cut();
                true
            }
            Intercept::Paste => {
                self.table_paste();
                true
            }
            Intercept::Block => true,
            Intercept::Pass => false,
        }
    }

    // ---- マウス ----

    /// 表のペインの押下。ペインの中なら true(本文のクリックには回さない)
    pub(crate) fn table_mouse_press(&mut self, x: i32, y: i32) -> bool {
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            return false;
        };
        let Some(geo) = self.pane_geometry(n) else {
            return false;
        };
        if !geo.pane_rect().contains_point(x, y) {
            return false;
        }
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return true;
        };
        let widths = self.table.widths.clone();
        // スクロールバー
        let (vbar, hbar) = (geo.vbar(), geo.hbar());
        if vbar.contains_point(x, y) {
            let s = table_vertical_scroll(&frame, size.records, view.top);
            let page = s.page as i64;
            match s.hit(vbar.h, y - vbar.y) {
                BarHit::Thumb { grab } => self.begin_table_bar_drag(true, grab),
                BarHit::Before => self.table_scroll_by(n, -page, 0),
                BarHit::After => self.table_scroll_by(n, page, 0),
            }
            return true;
        }
        if hbar.contains_point(x, y) {
            let s = table_horizontal_scroll(&frame, &widths, view.left, size.cols);
            let page = s.page as i64;
            match s.hit(hbar.w, x - hbar.x) {
                BarHit::Thumb { grab } => self.begin_table_bar_drag(false, grab),
                BarHit::Before => self.table_scroll_by(n, 0, -page),
                BarHit::After => self.table_scroll_by(n, 0, page),
            }
            return true;
        }
        let hit = HitParams {
            frame: &frame,
            widths: &widths,
            view: &view,
            size,
            filter: self.table.filter.on,
        }
        .hit(x, y);
        // 入力欄が開いているとき: 欄の中の押下はキャレット、欄の外のセル・帯の押下は確定してから
        if self.table.edit.is_some() {
            let on_cells = matches!(
                hit,
                Some(
                    TableHit::Cell(_)
                        | TableHit::ColBand(_)
                        | TableHit::RowBand(_)
                        | TableHit::FilterButton(_)
                        | TableHit::Corner
                )
            );
            if self.cell_edit_press(x, y, on_cells) {
                return true;
            }
        }
        let Some(hit) = hit else { return true };
        let shift = self.modifiers.shift_key();
        let now = Instant::now();
        let double = self.is_double_click(self.last_click, now);
        self.last_click = Some((now, self.mouse));
        match hit {
            TableHit::Border(col) => {
                if double {
                    self.last_click = None;
                    self.table_fit_column(col);
                } else {
                    self.begin_table_drag(TableDrag::Resize { col, x }, false);
                }
                return true;
            }
            // 絞り込みのボタン: その列の絞り込みのダイアログを開く
            TableHit::FilterButton(col) => {
                self.table_filter_column(Some(col), true);
                return true;
            }
            TableHit::Corner => {
                self.table_edit_view(false, |v, _, _, _| reppuu_view::select_all(v));
            }
            TableHit::ColBand(col) => {
                let from = if shift { view.anchor.col } else { col };
                self.table_edit_view(false, |v, _, _, _| select_columns(v, from, col));
                self.begin_table_drag(TableDrag::Cols(from), true);
            }
            TableHit::RowBand(row) => {
                let from = if shift { view.anchor.row } else { row };
                self.table_edit_view(false, |v, _, _, _| select_rows(v, from, row));
                self.begin_table_drag(TableDrag::Rows(from), true);
            }
            TableHit::Cell(cell) => {
                self.table_edit_view(false, |v, _, _, _| click_cell(v, cell, shift));
                if double && view.cur == cell {
                    // 同じセルのダブルクリック: 編集モードで入力欄を開き、クリックした位置にキャレットを置く
                    self.last_click = None;
                    self.table_start_edit_at(x);
                } else {
                    self.begin_table_drag(TableDrag::Cells, true);
                }
            }
        }
        true
    }

    /// ドラッグを開始する。範囲選択ドラッグは、枠外での自動スクロール機構(`text_drag`)を利用する
    fn begin_table_drag(&mut self, drag: TableDrag, autoscroll: bool) {
        self.table.drag = Some(drag);
        if autoscroll {
            self.text_drag = Some(TextDrag::default());
        }
        self.mouse_capture.capture(self.owner());
    }

    fn begin_table_bar_drag(&mut self, vertical: bool, grab: i32) {
        self.bar_drag = Some(BarDrag { vertical, grab });
        self.mouse_capture.capture(self.owner());
    }

    /// 縦(横)スクロールバーのつまみを、マウスの位置までドラッグした
    pub(crate) fn table_bar_drag_move(&mut self, d: BarDrag) {
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            return;
        };
        let Some(geo) = self.pane_geometry(n) else {
            return;
        };
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return;
        };
        if d.vertical {
            let vbar = geo.vbar();
            let s = table_vertical_scroll(&frame, size.records, view.top);
            let at = s.pos_for_thumb_start(vbar.h, self.mouse.y as i32 - vbar.y - d.grab);
            self.table_scroll_to(n, Some(top_from_scroll(&frame, at)), None);
        } else {
            let hbar = geo.hbar();
            let widths = self.table.widths.clone();
            let s = table_horizontal_scroll(&frame, &widths, view.left, size.cols);
            let at = s.pos_for_thumb_start(hbar.w, self.mouse.x as i32 - hbar.x - d.grab);
            self.table_scroll_to(n, None, Some(at));
        }
    }

    /// 表のドラッグの最中のマウスの動き。扱ったら true
    pub(crate) fn table_drag_move(&mut self) -> bool {
        let Some(drag) = self.table.drag else {
            return false;
        };
        // 入力欄が開いている間は、セルの範囲を動かさない
        if self.table.edit.is_some() && !matches!(drag, TableDrag::Resize { .. }) {
            return true;
        }
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            return false;
        };
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return true;
        };
        let widths = self.table.widths.clone();
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        let hit = HitParams {
            frame: &frame,
            widths: &widths,
            view: &view,
            size,
            filter: self.table.filter.on,
        };
        match drag {
            TableDrag::Cells => {
                let cell = hit.nearest_cell(x, y);
                self.table_edit_view(false, |v, _, _, _| click_cell(v, cell, true));
            }
            TableDrag::Cols(from) => {
                let col = hit.nearest_cell(x, frame.body_y()).col;
                self.table_edit_view(false, |v, _, _, _| select_columns(v, from, col));
            }
            TableDrag::Rows(from) => {
                let row = hit.nearest_cell(frame.cells_x(), y).row;
                self.table_edit_view(false, |v, _, _, _| select_rows(v, from, row));
            }
            TableDrag::Resize { col, .. } => {
                // 印は、列の左端より右に置く
                let left = frame
                    .columns(&widths, view.left, size.cols)
                    .into_iter()
                    .find(|s| s.col == col)
                    .map_or(frame.cells_x(), |s| s.x);
                let min_x = left + frame.col_px(1);
                self.table.drag = Some(TableDrag::Resize {
                    col,
                    x: x.max(min_x),
                });
                self.table_repaint(n);
            }
        }
        // 枠の外へ出ている間は、一定の間隔で自動スクロールする
        if !matches!(drag, TableDrag::Resize { .. }) {
            let moving = self.autoscroll_step() != (0, 0);
            if let Some(d) = &mut self.text_drag {
                match (moving, d.autoscroll_next) {
                    (true, None) => d.autoscroll_next = Some(Instant::now() + AUTOSCROLL_INTERVAL),
                    (false, Some(_)) => d.autoscroll_next = None,
                    _ => {}
                }
            }
        }
        true
    }

    /// 自動スクロールの 1 回分(表のドラッグ)
    pub(crate) fn table_autoscroll(&mut self, dy: i64, dx: i64) {
        let n = self.focus_pane();
        self.table_scroll_by(n, dy, dx);
        self.table_drag_move();
    }

    /// 左ボタンを離した。列の境のドラッグなら幅を決める。扱ったら true
    pub(crate) fn table_mouse_release(&mut self) -> bool {
        let Some(drag) = self.table.drag.take() else {
            return false;
        };
        if let TableDrag::Resize { col, x } = drag {
            let n = self.focus_pane();
            if let Some(view) = self.pane_table(n) {
                let size = self.table_size();
                let widths = self.table.widths.clone();
                if let Some(frame) = self.table_frame(n)
                    && let Some(spot) = frame
                        .columns(&widths, view.left, size.cols)
                        .into_iter()
                        .find(|s| s.col == col)
                {
                    let cols = ((x - spot.x) as f32 / frame.cw).round().max(1.0) as u32;
                    self.table_set_width(col, cols);
                }
            }
            self.paint_all();
        }
        self.text_drag = None;
        self.mouse_capture.release();
        true
    }

    /// 列 `col` の幅を、サンプルと現在のペインに表示中のレコード値に合わせて再調整する(境界のダブルクリック)
    pub(crate) fn table_fit_column(&mut self, col: usize) {
        self.table_fit_columns(col..col + 1);
    }

    /// 右ボタンを押した。表のペインのセル・帯・隅の上なら、押したペインを今のペインにし、押した所が範囲の外なら
    /// 今のセルを動かして(帯なら、その列・行の全体を選んで)true を返す(右クリックのメニューは、離したときに出す)。
    /// 表のペインの外・スクロールバーの上などは false
    pub(crate) fn table_right_press(&mut self, x: i32, y: i32) -> bool {
        let n = self.pane_at_mouse().unwrap_or(self.panes.current);
        let Some(view) = self.pane_table(n) else {
            return false;
        };
        let Some(geo) = self.pane_geometry(n) else {
            return false;
        };
        if !geo.pane_rect().contains_point(x, y) {
            return false;
        }
        let size = self.table_size();
        let Some(frame) = self.table_frame(n) else {
            return false;
        };
        let widths = self.table.widths.clone();
        let hit = HitParams {
            frame: &frame,
            widths: &widths,
            view: &view,
            size,
            filter: self.table.filter.on,
        }
        .hit(x, y);
        if hit.is_none() {
            return false;
        }
        // 入力欄が開いていれば、先に確定する(確定できなければ、メニューを出さず欄を開いたままにする)
        if self.table.edit.is_some() && !self.table_commit() {
            self.right_in_text = false;
            return true;
        }
        if n != self.panes.current && self.preedit.is_none() {
            self.set_current_pane(n);
        }
        if n != self.focus_pane() {
            self.right_in_text = false;
            return true;
        }
        // 押す前のペインの表の状態(今のペインを替えても、ペインごとの状態は変わらない)
        let range = view.range(size);
        match hit {
            Some(TableHit::Cell(cell)) if !range.contains(cell) => {
                self.table_edit_view(false, |v, _, _, _| click_cell(v, cell, false));
            }
            Some(TableHit::ColBand(col)) if !(range.first.col..=range.last.col).contains(&col) => {
                self.table_edit_view(false, |v, _, _, _| select_columns(v, col, col));
            }
            Some(TableHit::RowBand(row)) if !(range.first.row..=range.last.row).contains(&row) => {
                self.table_edit_view(false, |v, _, _, _| select_rows(v, row, row));
            }
            Some(TableHit::Corner) => {
                self.table_edit_view(false, |v, _, _, _| reppuu_view::select_all(v));
            }
            _ => {}
        }
        // メニューは、ボタンを離したときに出す
        self.right_in_text = true;
        true
    }

    /// アプリケーションキーで右クリックのメニューを出す位置(物理ピクセル): 今のセルの左下。
    /// 今のペインが表でないか、今のセルが見えていないときは None
    pub(crate) fn table_cell_menu_pos(&self) -> Option<(i32, i32)> {
        let n = self.focus_pane();
        let view = self.pane_table(n)?;
        let size = self.table_size();
        let frame = self.table_frame(n)?;
        let spot = frame
            .columns(&self.table.widths, view.left, size.cols)
            .into_iter()
            .find(|s| s.col == view.cur.col)?;
        let y = frame.row_y(view.cur.row, view.top)?;
        Some((spot.x, y + frame.lh))
    }

    /// ポインター形状。表のペイン上は矢印、列境の上(と、境をドラッグ中)は左右の矢印。表のペイン外は None
    pub(crate) fn table_cursor(&self, x: i32, y: i32) -> Option<CursorIcon> {
        if matches!(self.table.drag, Some(TableDrag::Resize { .. })) {
            return Some(CursorIcon::EwResize);
        }
        let n = self.pane_at_mouse().unwrap_or(self.panes.current);
        let view = self.pane_table(n)?;
        let geo = self.pane_geometry(n)?;
        if !geo.pane_rect().contains_point(x, y) {
            return None;
        }
        let size = self.table_size();
        let frame = self.table_frame(n)?;
        let hit = HitParams {
            frame: &frame,
            widths: &self.table.widths,
            view: &view,
            size,
            filter: self.table.filter.on,
        }
        .hit(x, y);
        Some(if matches!(hit, Some(TableHit::Border(_))) {
            CursorIcon::EwResize
        } else {
            CursorIcon::Default
        })
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tableui/tests.rs"]
mod tests;
