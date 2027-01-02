//! 表形式表示のセルの編集: 入力欄の開閉・キー・IME・確定と取り消し。
//!
//! 入力欄は現在のセルの上に重ねる(中身は `ui` の `TextField`。改行を持てる形)。確定時は現在のセルの本文範囲を
//! その時点の本文から再取得し、`csv` の `edit_cell` が生成した書き換えを 1 回の元に戻す操作として適用する。
//! 範囲の値の消去・行と列・貼り付けは `tableops.rs`。

use reppuu_config::{Id, tr};
use reppuu_core::{Command, MoveKind, Selection};
use reppuu_csv::{BufRecords, EditCtx, EditError, PieceList, buffer_field_value, edit_cell};
use reppuu_platform::Rect;
use reppuu_ui::{Env, TextField};
use reppuu_view::{CellFieldRect, CellPos, Move, Preedit, TableFrame, TableView};
use winit::event::{Ime, KeyEvent};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed};

use crate::app::Win;
use crate::tabbar_ui::panel_measure;
use crate::tablemarks::MarksPatch;
use crate::tablerows::RowIndex;

/// 入力欄の開き方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditMode {
    /// 文字を打って始めた(矢印で確定して動く)
    Input,
    /// F2・ダブルクリックで始めた(← → は欄の中のキャレットが動く)
    Edit,
}

/// 開いている入力欄
pub(crate) struct CellEdit {
    pub field: TextField,
    pub mode: EditMode,
}

/// 入力欄の中のキーの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellKey {
    /// 欄の中のコマンド(文字の削除・キャレットの動き・元に戻す・改行など)
    Field(Command),
    /// 確定して、今のセルを動かす
    Commit(Move),
    /// 取り消す
    Cancel,
    /// 入力モードと編集モードを入れ替える
    ToggleMode,
    Copy,
    Cut,
    Paste,
    /// 何もせずに受ける
    Consume,
}

/// 入力欄が開いているときのキーを、動きにする。欄に関わらないキー(文字・ほかのコマンドのキー)は None
pub(crate) fn cell_key_for(key: &WKey, mods: ModifiersState, mode: EditMode) -> Option<CellKey> {
    let (ctrl, shift, alt) = (mods.control_key(), mods.shift_key(), mods.alt_key());
    let plain = !ctrl && !shift && !alt;
    let go = |kind| {
        Some(CellKey::Field(Command::Move {
            kind,
            extend: shift,
        }))
    };
    match key {
        WKey::Named(named) => match named {
            WNamed::Escape if plain => Some(CellKey::Cancel),
            WNamed::F2 if plain => Some(CellKey::ToggleMode),
            // Alt+Enter は欄の中の改行。それ以外の修飾付きの Enter は何もしない
            WNamed::Enter if alt && !ctrl && !shift => Some(CellKey::Field(Command::Newline)),
            WNamed::Enter if !ctrl && !alt => Some(CellKey::Commit(Move::Enter { back: shift })),
            WNamed::Enter => Some(CellKey::Consume),
            WNamed::Tab if !ctrl && !alt => Some(CellKey::Commit(Move::Tab { back: shift })),
            WNamed::ArrowLeft | WNamed::ArrowRight => {
                let forward = matches!(named, WNamed::ArrowRight);
                if alt {
                    Some(CellKey::Consume)
                } else if ctrl {
                    go(if forward {
                        MoveKind::WordRight
                    } else {
                        MoveKind::WordLeft
                    })
                } else if mode == EditMode::Input && !shift {
                    // 入力モードの矢印は、確定してその向きへ動く
                    Some(CellKey::Commit(Move::Step {
                        dx: if forward { 1 } else { -1 },
                        dy: 0,
                    }))
                } else {
                    go(if forward {
                        MoveKind::Right
                    } else {
                        MoveKind::Left
                    })
                }
            }
            // ↑ ↓ は、どちらのモードも確定してその向きへ動く
            WNamed::ArrowUp | WNamed::ArrowDown if plain => Some(CellKey::Commit(Move::Step {
                dx: 0,
                dy: if matches!(named, WNamed::ArrowDown) {
                    1
                } else {
                    -1
                },
            })),
            WNamed::ArrowUp | WNamed::ArrowDown | WNamed::PageUp | WNamed::PageDown => {
                Some(CellKey::Consume)
            }
            // 値は 1 行に描くので、Home・End は値の先頭・終わり
            WNamed::Home if !alt => go(MoveKind::DocStart),
            WNamed::End if !alt => go(MoveKind::DocEnd),
            WNamed::Backspace if !alt => Some(CellKey::Field(if ctrl {
                Command::DeleteWordLeft
            } else {
                Command::Backspace
            })),
            WNamed::Delete if !alt => Some(CellKey::Field(if ctrl {
                Command::DeleteWordRight
            } else {
                Command::Delete
            })),
            _ => None,
        },
        WKey::Character(c) if ctrl && !alt && !shift => match c.to_ascii_lowercase().as_str() {
            "c" => Some(CellKey::Copy),
            "x" => Some(CellKey::Cut),
            "v" => Some(CellKey::Paste),
            "z" => Some(CellKey::Field(Command::Undo)),
            "y" => Some(CellKey::Field(Command::Redo)),
            "a" => Some(CellKey::Field(Command::SelectAll)),
            _ => None,
        },
        _ => None,
    }
}

/// 確定できない理由(欄は開いたまま通知を出す)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitBlock {
    /// 囲み文字なしで、区切り文字・改行を含む値
    NeedsQuote,
    /// レコードがまだ数えていない所にある
    Uncounted,
    /// 列の数の上限を超える
    TooManyColumns,
}

impl CommitBlock {
    /// 通知メッセージの ID
    pub(crate) fn message(self) -> Id {
        match self {
            CommitBlock::NeedsQuote => Id::TableNeedsQuote,
            CommitBlock::Uncounted => Id::TableUncounted,
            CommitBlock::TooManyColumns => Id::TableTooManyColumns,
        }
    }
}

/// 行 `row` のレコードの始まり。空の行(数え終えた表の、レコードの数以降)は本文の終わり。
/// 数えていない所のレコードは引けない
pub(crate) fn record_pos(
    index: &RowIndex,
    buf: &reppuu_core::TextBuffer,
    row: usize,
) -> Result<usize, CommitBlock> {
    let count = index.count();
    if count.exact && row >= count.value as usize {
        Ok(buf.len_bytes())
    } else {
        index.start(row as u64).ok_or(CommitBlock::Uncounted)
    }
}

/// セル `cell` を値 `value` にする書き換えを、その時点の本文から生成する(現在セルの本文範囲の再取得を含む)。
/// 空行(数え終えた表でレコード数以降の行)は本文末尾に追加する。書けない場合はその理由を返す
pub(crate) fn plan_commit(
    index: &RowIndex,
    buf: &reppuu_core::TextBuffer,
    format: reppuu_csv::Format,
    eol: reppuu_core::EolKind,
    cell: CellPos,
    value: &str,
) -> Result<PieceList, CommitBlock> {
    // 数えていない所のレコードは書けない
    let start = record_pos(index, buf, cell.row)?;
    let ctx = EditCtx { buf, format, eol };
    let mut pieces = PieceList::default();
    edit_cell(&ctx, start, cell.col, value, &mut pieces).map_err(|e| match e {
        EditError::NeedsQuote => CommitBlock::NeedsQuote,
        EditError::TooManyColumns => CommitBlock::TooManyColumns,
        EditError::Canceled => CommitBlock::Uncounted,
    })?;
    Ok(pieces)
}

/// 入力欄を開くセルの値(囲みを外した形)を読む。レコードを引けないときは空
fn read_value(
    buf: &reppuu_core::TextBuffer,
    format: reppuu_csv::Format,
    start: Option<usize>,
    column: usize,
) -> String {
    let Some(rec) = start.and_then(|s| BufRecords::new(buf, format, s).next()) else {
        return String::new();
    };
    rec.fields
        .get(column)
        .map_or_else(String::new, |f| buffer_field_value(buf, f, format))
}

/// 入力欄の配置を計算するための情報
struct FieldInputs {
    frame: TableFrame,
    widths: Vec<u32>,
    view: TableView,
    cols: usize,
    cell: CellPos,
}

impl Win {
    // ---- 入力欄の配置と描画 ----

    fn cell_field_inputs(&self) -> Option<FieldInputs> {
        let n = self.focus_pane();
        self.table.edit.as_ref()?;
        let size = self.table_size();
        let view = self.pane_table(n)?;
        // 欄を置くセルは、書き換えでずれた今のセル
        Some(FieldInputs {
            frame: self.table_frame(n)?,
            widths: self.table.widths.clone(),
            view,
            cols: size.cols,
            cell: view.cur,
        })
    }

    /// 入力欄に `f` を適用する(欄・寸法・配置を渡す)。欄が開いていない・セルが見えていないときは None
    pub(crate) fn cell_field_apply<R>(
        &mut self,
        f: impl FnOnce(&mut TextField, &Env, &CellFieldRect) -> R,
    ) -> Option<R> {
        let inputs = self.cell_field_inputs()?;
        let Win {
            gfx,
            palette,
            table,
            ..
        } = self;
        let gfx = gfx.as_ref()?;
        let edit = table.edit.as_mut()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette,
            ui: measure.ui(),
        };
        let rect = inputs.frame.cell_field(
            &inputs.widths,
            &inputs.view,
            inputs.cols,
            inputs.cell,
            edit.field.text_cols(&env),
        )?;
        Some(f(&mut edit.field, &env, &rect))
    }

    /// 欄の中身が変わった: 横スクロール位置を調整して再描画し、IME 候補ウィンドウの位置を合わせる
    pub(crate) fn cell_edit_changed(&mut self) {
        self.cell_field_apply(|f, env, r| f.sync_scroll(env, r.inner.w));
        self.reset_blink();
        let n = self.focus_pane();
        self.table_repaint(n);
        self.update_ime_area();
    }

    /// 入力欄のキャレットの物理座標(IME 候補ウィンドウの位置に使う)
    pub(crate) fn cell_ime_rect(&self) -> Option<Rect> {
        let inputs = self.cell_field_inputs()?;
        let gfx = self.gfx.as_ref()?;
        let edit = self.table.edit.as_ref()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        let rect = inputs.frame.cell_field(
            &inputs.widths,
            &inputs.view,
            inputs.cols,
            inputs.cell,
            edit.field.text_cols(&env),
        )?;
        let x = rect.inner.x + edit.field.caret_x(&env, rect.inner.w);
        Some(Rect::new(x, rect.inner.y, 1, rect.inner.h))
    }

    /// 入力欄に変換中の文字列があるか(変換中のキーは IME が扱う)
    pub(crate) fn cell_composing(&self) -> bool {
        self.table
            .edit
            .as_ref()
            .is_some_and(|e| e.field.has_preedit())
    }

    // ---- 始める ----

    /// 現在のセルの入力欄を開く。開いたら(すでに開いていても)true。上書き禁止・ビューモード・読み込み中・
    /// 裏の処理中は始めない(本文の編集と同じく通知は出さない)
    pub(crate) fn table_start_edit(&mut self, mode: EditMode) -> bool {
        if self.table.edit.is_some() {
            return true;
        }
        if !self.editor.editable() {
            return false;
        }
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            return false;
        };
        let cell = view.cur;
        let value = match mode {
            EditMode::Input => String::new(),
            EditMode::Edit => self.cell_value(cell),
        };
        let mut field = TextField::new(1, true, false);
        field.set_multiline(true);
        field.set_input_eol(self.editor.doc.input_eol);
        field.set_eol_mode(self.editor.doc.buffer.eol_mode());
        field.set_text(&value, false);
        self.table.edit = Some(CellEdit { field, mode });
        self.cell_edit_changed();
        true
    }

    /// セル `cell` の今の値(囲みを外した形。全部読む)
    pub(crate) fn cell_value(&self, cell: CellPos) -> String {
        let buf = &self.editor.doc.buffer;
        self.with_record_index(|i, format| {
            read_value(buf, format, i.start(cell.row as u64), cell.col)
        })
    }

    // ---- 文字・IME ----

    /// キーで打った文字(表のペイン)。入力欄が開いていなければ入力モードで開いて、打った文字から始める
    pub(crate) fn table_on_text(&mut self, text: &str) {
        if !self.table_start_edit(EditMode::Input) {
            return;
        }
        self.cell_field_apply(|f, _, _| f.type_text(text));
        self.cell_edit_changed();
    }

    /// IME イベント通知(表のペイン)。変換開始時に入力モードで欄を開き、変換中の文字列を欄内に描く
    pub(crate) fn table_on_ime(&mut self, ime: Ime) {
        match ime {
            Ime::Enabled => {}
            Ime::Disabled => {
                if let Some(e) = self.table.edit.as_mut() {
                    e.field.set_preedit(None);
                    self.cell_edit_changed();
                }
            }
            Ime::Preedit(text, cursor) => {
                if text.is_empty() {
                    if let Some(e) = self.table.edit.as_mut() {
                        e.field.set_preedit(None);
                        self.cell_edit_changed();
                    }
                } else if self.table_start_edit(EditMode::Input) {
                    if let Some(e) = self.table.edit.as_mut() {
                        e.field.set_preedit(Some(Preedit { text, cursor }));
                    }
                    self.cell_edit_changed();
                }
            }
            Ime::Commit(text) => {
                if self.table_start_edit(EditMode::Input) {
                    self.cell_field_apply(|f, _, _| f.commit_text(&text));
                    self.cell_edit_changed();
                }
            }
        }
    }

    // ---- 欄の中のキー ----

    /// 入力欄が開いているときのキー処理。扱ったら true(文字・他コマンドのキーは false で通常処理へ回す)
    pub(crate) fn cell_edit_key(&mut self, event: &KeyEvent) -> bool {
        let Some(mode) = self.table.edit.as_ref().map(|e| e.mode) else {
            return false;
        };
        let Some(key) = cell_key_for(&event.logical_key, self.modifiers, mode) else {
            return false;
        };
        match key {
            CellKey::Field(cmd) => {
                self.cell_field_apply(|f, env, _| f.exec(cmd, env));
                self.cell_edit_changed();
            }
            CellKey::Commit(mv) => {
                if self.table_commit() {
                    self.table_do_move(mv, false);
                }
            }
            CellKey::Cancel => self.table_cancel_edit(),
            CellKey::ToggleMode => {
                if let Some(e) = self.table.edit.as_mut() {
                    e.mode = match e.mode {
                        EditMode::Input => EditMode::Edit,
                        EditMode::Edit => EditMode::Input,
                    };
                }
            }
            CellKey::Copy => self.cell_copy(false),
            CellKey::Cut => self.cell_copy(true),
            CellKey::Paste => self.cell_paste(),
            CellKey::Consume => {}
        }
        true
    }

    /// 欄が開いている間の、メニュー・ツールバーからの元に戻す・やり直し: 欄の中の取り消し・やり直しにする
    /// (確定しない)。扱ったら true
    pub(crate) fn cell_field_undo(&mut self, cmd: Command) -> bool {
        if self.table.edit.is_none() || !matches!(cmd, Command::Undo | Command::Redo) {
            return false;
        }
        self.cell_field_apply(|f, env, _| f.exec(cmd, env));
        self.cell_edit_changed();
        true
    }

    /// 欄の中の選択範囲をクリップボードへコピーする(`cut` なら削除も行う)
    fn cell_copy(&mut self, cut: bool) {
        let owner = self.owner();
        let text = self.cell_field_apply(|f, _, _| f.copy_text());
        if let Some(Some(t)) = text {
            match self.clipboard.set_text(owner, &t) {
                // 切り取りは、クリップボードへ入れられたときだけ選択を消す
                Ok(()) if cut => {
                    self.cell_field_apply(|f, _, _| f.delete_selection());
                }
                Ok(()) => {}
                Err(e) => self.notices.push(crate::edit::Notice::Error(
                    reppuu_view::strings::copy_failed(&e.to_string()),
                )),
            }
        }
        self.cell_edit_changed();
    }

    /// クリップボードの文字列を欄に貼る(改行・タブも値の文字として入れる)
    fn cell_paste(&mut self) {
        match self.clipboard.get_text(self.owner()) {
            Ok(Some(t)) => {
                self.cell_field_apply(|f, _, _| f.paste(&t));
                self.cell_edit_changed();
            }
            Ok(None) => {}
            Err(e) => self.notices.push(crate::edit::Notice::Error(
                reppuu_view::strings::paste_failed(&e.to_string()),
            )),
        }
    }

    /// 入力欄内でのマウス押下。欄内ならキャレットを置いて true。欄外のセル・帯の押下は確定してから
    /// 通常の処理へ進める(確定できなければ true を返し、欄を開いたままにする)
    pub(crate) fn cell_edit_press(&mut self, x: i32, y: i32, on_cells: bool) -> bool {
        if self.table.edit.is_none() {
            return false;
        }
        let shift = self.modifiers.shift_key();
        let inside = self.cell_field_apply(|f, env, r| {
            if r.boxr.contains_point(x, y) {
                f.click_at(env, x - r.inner.x, r.inner.w, shift);
                true
            } else {
                false
            }
        });
        if inside == Some(true) {
            self.cell_edit_changed();
            return true;
        }
        on_cells && !self.table_commit()
    }

    /// 入力欄を開いて、クリックした位置にキャレットを置く(ダブルクリック)
    pub(crate) fn table_start_edit_at(&mut self, x: i32) {
        if !self.table_start_edit(EditMode::Edit) {
            return;
        }
        self.cell_field_apply(|f, env, r| f.click_at(env, x - r.inner.x, r.inner.w, false));
        self.cell_edit_changed();
    }

    // ---- 確定・取り消し ----

    /// 欄を閉じる(書き換えない)
    pub(crate) fn table_cancel_edit(&mut self) {
        if self.table.edit.take().is_some() {
            let n = self.focus_pane();
            self.table_repaint(n);
            self.update_ime_area();
        }
    }

    /// 欄が開いていれば確定する。開いていない・確定できた・書き換えが不要だった場合は true。
    /// 囲み文字なしで区切り文字・改行を含む値は、書かずに通知を出して false(欄は開いたまま)
    pub(crate) fn table_commit(&mut self) -> bool {
        let Some(edit) = self.table.edit.as_ref() else {
            return true;
        };
        let value = edit.field.text();
        let n = self.focus_pane();
        let Some(view) = self.pane_table(n) else {
            self.table.edit = None;
            return true;
        };
        let cell = view.cur;
        // 現在のセルの本文範囲をその時点の本文から再取得し、書き換え内容を生成する
        let made = {
            let buf = &self.editor.doc.buffer;
            let eol = self.editor.doc.input_eol;
            self.with_record_index(|i, format| plan_commit(i, buf, format, eol, cell, &value))
        };
        // 書けない場合は確定せずに通知を出して欄を開いたままにする(入力した値を破棄しない)
        let pieces: PieceList = match made {
            Ok(p) => p,
            Err(block) => {
                self.status_notice = Some(tr(block.message()).to_string());
                self.repaint_status();
                return false;
            }
        };
        self.table.edit = None;
        // 書き換えは 1 件。元に戻す 1 回にする
        if let Some((range, text)) = pieces.0.into_iter().next() {
            self.table.cell_hint = Some(cell);
            let after = Selection::at(range.start);
            // 絞り込みの印: 書いたレコードは、条件に合わなくても見える。空の行に書くと、レコードが 1 つ増える(見える)
            let counts = self.with_record_index(|i, _| (i.count(), i.records()));
            let appended = counts.0.exact && cell.row >= counts.0.value as usize;
            self.table.filter.patch = Some(if appended {
                MarksPatch::insert(counts.1.value as usize, 1)
            } else {
                MarksPatch::default()
            });
            if let Some((before, out)) = self.exec(|e, _| e.replace_range(range, &text, after)) {
                self.after_command(before, out, false);
            }
            self.table.filter.patch = None;
            self.table_cell_moved(n);
        } else {
            self.table_repaint(n);
        }
        self.update_ime_area();
        true
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tableedit/tests.rs"]
mod tests;
