//! 文字列のドラッグ&ドロップ。
//!
//! - ウィンドウ内での移動・コピー: 選択範囲内を押して OS の閾値距離だけ動かすとドラッグを開始する。
//!   ウィンドウ内にいる間はここで(マウスイベントにより)ドロップ位置の線・上下端でのスクロール・移動/コピーを扱い、
//!   ボタンを離した位置にドロップする。Esc または右ボタンでキャンセルする。ウィンドウ外へ出たら OS のドラッグ
//!   (`DoDragDrop`。モーダルループ)へ引き継ぎ、他ウィンドウ・他アプリへのドロップを可能にする
//!   (復帰後、相手側で移動された場合は元の文字列を削除する)。
//! - 他アプリ・他ウィンドウからのドロップ: OS のドロップターゲットが `UserEvent` で通知する。
//!   ドロップ位置の線と端スクロールはウィンドウ内ドラッグと共通。文字列はその位置に挿入して選択し、
//!   ファイルは既存の「ドロップされたパス」の経路で開く。

use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

use reppuu_config::{Id, tr};
use reppuu_core::{Command, to_clipboard_eol_with};
use reppuu_platform::{DragResult, DropEvent, DropPayload, PopupItem, Rect};
use reppuu_view::{caret_rect_at, strings};
use winit::dpi::PhysicalPosition;
use winit::window::CursorIcon;

use crate::app::Win;
use crate::edit::{AUTOSCROLL_INTERVAL, Notice};

/// 選択の中で押したが、まだドラッグを始める距離を動かしていない
#[derive(Clone, Copy)]
pub(crate) struct DndPress {
    pub at: PhysicalPosition<f64>,
    /// 押した本文の位置
    pos: Option<usize>,
    /// Ctrl を押して押した
    add: bool,
}

/// 右ドロップのメニューで選べるもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropChoice {
    /// パス名を貼り付ける
    Path,
    /// ファイル名(パスなし)を貼り付ける
    FileName,
    /// ファイルを開く
    Open,
}

/// ドロップ・コピーされたファイル・フォルダ名を `eol` 区切りで連結した文字列にする
/// (末尾に改行は付けない)。`names_only` が true ならパスを除いたファイル名(フォルダ名)
pub(crate) fn paths_text(paths: &[PathBuf], names_only: bool, eol: &str) -> String {
    paths
        .iter()
        .map(|p| {
            if names_only {
                p.file_name()
                    .map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy())
                    .into_owned()
            } else {
                p.to_string_lossy().into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(eol)
}

/// ウィンドウ内で実行中のドラッグ状態
#[derive(Clone)]
pub(crate) struct DndState {
    /// 渡す文字列(矩形は行ごとに CRLF)
    pub text: String,
    pub boxed: bool,
    /// 通常の選択の範囲(矩形のときは使わない)
    pub from: Range<usize>,
}

impl Win {
    /// クライアント座標 (x, y)(物理ピクセル)がウィンドウ内か
    fn inside_window(&self, p: PhysicalPosition<f64>) -> bool {
        self.gfx.as_ref().is_some_and(|g| {
            p.x >= 0.0
                && p.y >= 0.0
                && p.x < f64::from(g.size.width)
                && p.y < f64::from(g.size.height)
        })
    }

    /// 選択の中を押したか(ドラッグ&ドロップ編集がオンで、選択があり、押した所が選択の中)
    pub(crate) fn dnd_hits_selection(&self) -> bool {
        if !self.prefs.dnd_edit || self.table_active() {
            return false;
        }
        if let Some(bs) = self.editor.box_sel() {
            let Some((row, col)) = self.mouse_box_pos() else {
                return false;
            };
            return !bs.is_zero_width()
                && row >= bs.top()
                && row <= bs.bottom()
                && col >= bs.left()
                && col < bs.right();
        }
        self.mouse_text_pos()
            .is_some_and(|(pos, _)| self.selection_at(pos).is_some())
    }

    /// 選択の中で押した: ドラッグを始める距離を動かすまで待つ
    pub(crate) fn dnd_begin_press(&mut self) {
        self.dnd_press = Some(DndPress {
            at: self.mouse,
            pos: self.mouse_text_pos().map(|(p, _)| p),
            add: self.modifiers.control_key(),
        });
        self.mouse_capture.capture(self.owner());
    }

    /// ドラッグ中か、ドラッグを始める前の押しているところか
    pub(crate) fn dnd_active(&self) -> bool {
        self.dnd.is_some() || self.dnd_press.is_some()
    }

    /// マウスが動いた(ドラッグの最中、または選択の中を押している間)
    pub(crate) fn dnd_mouse_move(&mut self) {
        if self.dnd.is_none() {
            let Some(press) = self.dnd_press else { return };
            let (tx, ty) = reppuu_platform_win::drag_threshold();
            if (self.mouse.x - press.at.x).abs() < f64::from(tx)
                && (self.mouse.y - press.at.y).abs() < f64::from(ty)
            {
                return;
            }
            // ドラッグを始める
            self.dnd_press = None;
            // 複数カーソルは、押した選択だけを残して 1 つに戻してから持ち出す
            if self.editor.cursor_count() > 1
                && let Some(sel) = press.pos.and_then(|p| self.selection_at(p))
            {
                let before = self.begin_snapshot();
                let out = self.editor.select_range(sel.anchor, sel.caret);
                self.after_command(before, out, false);
            }
            let Some(state) = self.dnd_state() else {
                self.mouse_capture.release();
                return;
            };
            self.dnd = Some(state);
        }
        // ウィンドウ外へ出たら OS のドラッグへ引き継ぐ(ドロップ元にする設定がオフならウィンドウ内限定)
        if !self.inside_window(self.mouse) {
            if self.prefs.dnd_source {
                self.dnd_hand_off();
            } else {
                self.set_drop_pos(None);
                self.set_dnd_cursor(CursorIcon::NoDrop);
            }
            return;
        }
        self.update_drop_target();
        let icon = if self.drop_pos.is_none() {
            CursorIcon::NoDrop
        } else if self.modifiers.control_key() {
            CursorIcon::Copy
        } else {
            CursorIcon::Move
        };
        self.set_dnd_cursor(icon);
    }

    /// ドラッグする文字列
    fn dnd_state(&mut self) -> Option<DndState> {
        if self.editor.box_sel().is_some() {
            let text = self.exec(|e, ctx| e.box_text(ctx))?.1?;
            return Some(DndState {
                text,
                boxed: true,
                from: 0..0,
            });
        }
        let sel = self.editor.selection();
        (!sel.is_empty()).then(|| DndState {
            text: self.editor.selected_text(),
            boxed: false,
            from: sel.start()..sel.end(),
        })
    }

    /// マウス位置からドロップ位置と端スクロールの有無を更新する
    fn update_drop_target(&mut self) {
        let editable = self.editor.editable();
        let pos = if editable {
            self.mouse_text_pos().map(|(p, _)| p)
        } else {
            None
        };
        // 通常選択では選択範囲の内部・境界にはドロップできない
        let pos = pos.filter(|p| {
            self.dnd
                .as_ref()
                .is_none_or(|d| d.boxed || !(d.from.start..=d.from.end).contains(p))
        });
        self.set_drop_pos(pos);
        self.update_drop_scroll();
    }

    /// 上下端の外にいる間、一定間隔でスクロールする(ウィンドウ内ドラッグ・外部からのドラッグ共通)
    fn update_drop_scroll(&mut self) {
        let moving = self.autoscroll_step() != (0, 0);
        match (moving, self.drop_scroll_next) {
            (true, None) => self.drop_scroll_next = Some(Instant::now() + AUTOSCROLL_INTERVAL),
            (false, Some(_)) => self.drop_scroll_next = None,
            _ => {}
        }
    }

    /// 端のスクロールの時刻(`autoscroll_tick` から)
    pub(crate) fn drop_scroll_tick(&mut self, now: Instant) {
        let Some(due) = self.drop_scroll_next else {
            return;
        };
        if now < due {
            return;
        }
        let (dy, dx) = self.autoscroll_step();
        self.drop_scroll_next = ((dy, dx) != (0, 0)).then_some(now + AUTOSCROLL_INTERVAL);
        if dy != 0 {
            self.scroll_by_rows(dy);
        }
        if dx != 0 {
            self.scroll_by_cols(dx);
        }
        self.update_drop_target();
    }

    /// ドロップ位置インジケーター線を更新する(旧位置と新位置のみ再描画)
    pub(crate) fn set_drop_pos(&mut self, pos: Option<usize>) {
        if self.drop_pos == pos {
            return;
        }
        let old = self.drop_line_rect();
        self.drop_pos = pos;
        let new = self.drop_line_rect();
        let rects: Vec<Rect> = [old, new].into_iter().flatten().collect();
        if !rects.is_empty() {
            self.paint(&rects);
        }
    }

    /// ドロップ位置インジケーター線の矩形(画面外なら None)
    pub(crate) fn drop_line_rect(&self) -> Option<Rect> {
        let pos = self.drop_pos?;
        self.with_params(|p| caret_rect_at(p, pos)).flatten()
    }

    fn set_dnd_cursor(&self, icon: CursorIcon) {
        if let Some(w) = &self.window {
            w.set_cursor(icon);
        }
    }

    /// ボタンを離した。ドラッグ開始前なら通常クリック、開始後ならドロップを実行する
    pub(crate) fn dnd_release(&mut self) -> bool {
        if let Some(press) = self.dnd_press.take() {
            self.mouse_capture.release();
            self.dnd_click(press);
            return true;
        }
        let Some(state) = self.dnd.take() else {
            return false;
        };
        self.mouse_capture.release();
        self.drop_scroll_next = None;
        let target = self.drop_pos;
        self.set_drop_pos(None);
        self.set_dnd_cursor(CursorIcon::Text);
        if let Some(pos) = target {
            let copy = self.modifiers.control_key();
            self.perform_drop(state.boxed, state.from, pos, copy);
        }
        true
    }

    /// 同一文書内へドロップする(ウィンドウ内で離した場合、および持ち出したドラッグが同じウィンドウへ戻った場合)
    fn perform_drop(&mut self, boxed: bool, from: Range<usize>, pos: usize, copy: bool) {
        let result = if boxed {
            self.exec(|e, ctx| e.drop_box(ctx, pos, copy))
        } else {
            self.exec(|e, _| e.drop_move(from, pos, copy))
        };
        if let Some((before, out)) = result {
            self.after_command(before, out, true);
        }
    }

    /// 動かさずに離した: その位置にキャレットを置く(選択を外す)。
    /// 複数カーソルで Ctrl を押していたら、押した選択のカーソルを外す
    fn dnd_click(&mut self, press: DndPress) {
        let Some((pos, upstream)) = self.mouse_text_pos() else {
            return;
        };
        let before = self.begin_snapshot();
        match press.pos {
            Some(pressed) if press.add && self.editor.cursor_count() > 1 => {
                self.editor.remove_selection_at(pressed);
            }
            _ => self.editor.set_caret_at(pos, false, upstream),
        }
        self.last_click = Some((Instant::now(), self.mouse));
        self.click_count = 1;
        let out = reppuu_core::Outcome {
            moved: true,
            ..reppuu_core::Outcome::default()
        };
        self.after_command(before, out, false);
    }

    /// Esc・右ボタンで取りやめる。取りやめたら true
    pub(crate) fn dnd_cancel(&mut self) -> bool {
        let was = self.dnd_press.take().is_some() | self.dnd.take().is_some();
        if was {
            self.mouse_capture.release();
            self.drop_scroll_next = None;
            self.set_drop_pos(None);
            self.set_dnd_cursor(CursorIcon::Text);
        }
        was
    }

    /// ウィンドウ外へ出た: OS のドラッグへ引き継ぐ(イベント処理を抜けてから実行)
    fn dnd_hand_off(&mut self) {
        let Some(state) = self.dnd.take() else { return };
        self.mouse_capture.release();
        self.drop_scroll_next = None;
        self.set_drop_pos(None);
        self.set_dnd_cursor(CursorIcon::Text);
        // 移動を許すのは、書き換えられるとき
        let can_move = self.editor.editable();
        self.notices.push(Notice::DragOut {
            text: state.text,
            boxed: state.boxed,
            can_move,
            from: state.from,
        });
    }

    /// OS のドラッグ(モーダル)を実行する。相手側で移動されたら元文字列を削除し、
    /// 同一ウィンドウへドロップされた場合はウィンドウ内ドラッグと同じく移動・コピーする
    pub(crate) fn drag_out(&mut self, text: &str, boxed: bool, can_move: bool, from: Range<usize>) {
        let data = if boxed {
            text.to_string()
        } else {
            to_clipboard_eol_with(text, self.editor.doc.buffer.eol_mode())
        };
        let result = self.drag_drop.drag_text(&data, boxed, can_move);
        // ドラッグの最中にボタンを離したので、押している状態を残さない
        self.text_drag = None;
        self.dnd_press = None;
        match result {
            DragResult::Moved if self.editor.editable() => self.run_edit(Command::Delete),
            DragResult::DroppedOnSelf { x, y, copy } => {
                self.mouse = PhysicalPosition::new(f64::from(x), f64::from(y));
                if let Some((pos, _)) = self.mouse_text_pos() {
                    self.perform_drop(boxed, from, pos, copy);
                }
            }
            _ => {}
        }
        self.paint_all();
    }

    /// 外部アプリ・他ウィンドウから届いたドラッグ&ドロップイベントを処理する
    pub(crate) fn on_drop_event(&mut self, ev: DropEvent) {
        // キーマクロの実行中はドロップを受け付けない
        if self.macro_running() {
            return;
        }
        match ev {
            DropEvent::Over { x, y, .. } => {
                self.mouse = PhysicalPosition::new(f64::from(x), f64::from(y));
                self.update_drop_target();
            }
            DropEvent::Leave => {
                self.drop_scroll_next = None;
                self.set_drop_pos(None);
            }
            DropEvent::Drop {
                x,
                y,
                keys,
                payload,
            } => {
                self.mouse = PhysicalPosition::new(f64::from(x), f64::from(y));
                self.drop_scroll_next = None;
                self.set_drop_pos(None);
                match payload {
                    // 右ボタンドロップはイベント処理を抜けてからドロップ位置でメニューを出す
                    DropPayload::Files(paths) if keys.right => {
                        let pos = self.mouse_text_pos().map(|(p, _)| p);
                        self.notices.push(Notice::DropMenu { x, y, pos, paths });
                    }
                    DropPayload::Files(paths) => self.dropped.extend(paths),
                    DropPayload::Text { text, boxed } => self.drop_text_here(&text, boxed),
                }
            }
        }
    }

    /// 右ドロップのメニューを表示し、選択アクションを実行する。パス名・ファイル名はドロップ位置(`pos`)に挿入して選択する
    /// (複数件は改行で区切り、入力改行コードで連結)。「ファイルを開く」は左ボタンドロップと同じ
    pub(crate) fn drop_files_menu(
        &mut self,
        x: i32,
        y: i32,
        pos: Option<usize>,
        paths: Vec<PathBuf>,
    ) {
        let can_insert = pos.is_some() && self.editor.editable() && !self.table_active();
        let mut items = vec![
            PopupItem::new(tr(Id::MenuDropPath), false),
            PopupItem::new(tr(Id::MenuDropFile), false),
            PopupItem::new(tr(Id::MenuDropOpen), false),
        ];
        items[0].enabled = can_insert;
        items[1].enabled = can_insert;
        let choice = match self.popup_menu.show(self.owner(), &items, x, y) {
            Ok(Some(0)) => DropChoice::Path,
            Ok(Some(1)) => DropChoice::FileName,
            Ok(Some(2)) => DropChoice::Open,
            Ok(_) => return,
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::menu_failed(&e.to_string())));
                return;
            }
        };
        self.apply_drop_choice(choice, pos, paths);
    }

    /// 右ドロップのメニューの選びを行う
    fn apply_drop_choice(&mut self, choice: DropChoice, pos: Option<usize>, paths: Vec<PathBuf>) {
        match choice {
            DropChoice::Open => self.dropped.extend(paths),
            DropChoice::Path | DropChoice::FileName => {
                let Some(pos) = pos else { return };
                let eol = self.editor.doc.input_eol.as_str();
                let text = paths_text(&paths, choice == DropChoice::FileName, eol);
                if let Some((before, out)) =
                    self.exec(|e, ctx| e.drop_insert(ctx, pos, &text, false))
                {
                    self.after_command(before, out, true);
                }
            }
        }
    }

    /// エクスプローラーでコピーしたファイル・フォルダーを貼り付けたとき、パス名を入れる
    /// (複数は行に分け、入力改行コードでつなぐ)。入れたら true
    pub(crate) fn paste_clipboard_paths(&mut self) -> bool {
        let Ok(Some(paths)) = self.clipboard.get_files(self.owner()) else {
            return false;
        };
        let eol = self.editor.doc.input_eol.as_str();
        let text = paths_text(&paths, false, eol);
        if let Some((before, out)) = self.exec(|e, _| e.paste(&text)) {
            self.after_command(before, out, true);
        }
        true
    }

    /// 外部からドロップされた文字列をマウス位置へ挿入する
    fn drop_text_here(&mut self, text: &str, boxed: bool) {
        if !self.editor.editable() {
            return;
        }
        let Some((pos, _)) = self.mouse_text_pos() else {
            return;
        };
        if let Some((before, out)) = self.exec(|e, ctx| e.drop_insert(ctx, pos, text, boxed)) {
            self.after_command(before, out, true);
        }
    }

    /// 文字列ドロップを受け入れ可能かどうかを OS のドロップターゲットへ伝える(変化時のみ)
    pub(crate) fn sync_drop_accepting(&mut self) {
        let ok = self.editor.editable() && !self.table_active();
        if self.drop_accepting != Some(ok) {
            self.drop_accepting = Some(ok);
            self.drag_drop.set_accepting_text(ok);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/dnd/tests.rs"]
mod tests;
