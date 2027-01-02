//! ツールバー検索ボックス: 入力欄状態、キー振り分け、フォーカス、検索実行、履歴挿入、IME、マウス処理。
//!
//! 配置・当たり判定・描画は `ui` の `Toolbar`、並び順定義は `toolbar_ui.rs`。
//! 入力欄本体(`TextField`)はウィンドウごとに保持する。キーからアクションへの判定は UI 非依存関数(`box_key_for`)。

use reppuu_platform::Rect;
use reppuu_search::Direction;
use reppuu_ui::{
    ControlId, Env, FieldHistory, FieldHit, FieldKey, Key, Mods, NamedKey, TextField, Toolbar,
    history_key,
};
use reppuu_view::{Preedit, strings};
use winit::event::{Ime, KeyEvent};

use crate::app::Win;
use crate::edit::Notice;
use crate::search_ui::{typed_text, ui_key};
use crate::tabbar_ui::panel_measure;

/// 入力欄幅(半角桁数)
pub(crate) const SEARCH_BOX_COLS: u32 = 20;

/// 履歴一覧(`Notice::WordHistory`)・履歴語挿入でこの入力欄を指す識別子(パネル内コントロールと重複しない値)
pub(crate) const ID_TOOLBAR_SEARCH: ControlId = ControlId(101);

/// 検索ボックスの状態
pub(crate) struct SearchBox {
    /// 入力欄本体(初期状態は空。他箇所での検索では書き換えない)
    pub field: TextField,
    /// キー入力がこの欄に向かうか(本文・パネル・検索ボックスのいずれか 1 つ)
    pub focus: bool,
    /// 欄内でマウスボタンを押下中か(解放までドラッグ移動を欄が処理する)
    pub drag: bool,
}

impl Default for SearchBox {
    fn default() -> Self {
        let mut field = TextField::new(SEARCH_BOX_COLS, true, false);
        field.set_history(true);
        Self {
            field,
            focus: false,
            drag: false,
        }
    }
}

/// 欄にフォーカスがあるときのキーの振り分け先
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxKey {
    /// 欄の文字列で下検索(Enter)
    FindNext,
    /// 欄の文字列で上検索(Shift+Enter)
    FindPrev,
    /// フォーカスを本文へ戻す(Esc)
    ToBody,
    /// 履歴操作キー(↑ ↓ は欄へ挿入、Alt+↓ は一覧表示)
    History(FieldHistory),
    /// 編集キーとして欄へ渡す。未処理なら他コマンド・文字入力として扱う
    Edit,
}

/// キー `key`(修飾キー `mods`)の振り分け先。Ctrl・Alt を伴う Enter・Esc は欄の編集キーや他コマンドへ回す
pub(crate) fn box_key_for(key: Key, mods: Mods) -> BoxKey {
    if let Some(step) = history_key(key, mods) {
        return BoxKey::History(step);
    }
    match key {
        Key::Named(NamedKey::Enter) if !mods.ctrl && !mods.alt => {
            if mods.shift {
                BoxKey::FindPrev
            } else {
                BoxKey::FindNext
            }
        }
        Key::Named(NamedKey::Escape) if !mods.ctrl && !mods.alt => BoxKey::ToBody,
        _ => BoxKey::Edit,
    }
}

impl Win {
    /// 検索ボックスが表示対象か(ツールバー表示中かつ設定有効)
    pub(crate) fn search_box_shown(&self) -> bool {
        self.toolbar_visible() && self.prefs.toolbar_search_box
    }

    /// 欄で IME 変換中か(変換中のキーは IME が処理する)
    pub(crate) fn search_box_composing(&self) -> bool {
        self.search_box.focus && self.search_box.field.has_preedit()
    }

    /// 欄に対して `f` を実行する(欄・ツールバー・寸法を渡す)。描画コンテキスト未生成時は None
    fn with_search_box<R>(
        &mut self,
        f: impl FnOnce(&mut TextField, &Toolbar, &Env) -> R,
    ) -> Option<R> {
        let Win {
            gfx,
            palette,
            search_box,
            toolbar,
            ..
        } = self;
        let gfx = gfx.as_ref()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette,
            ui: measure.ui(),
        };
        Some(f(&mut search_box.field, toolbar, &env))
    }

    /// 欄内キャレットの矩形(IME 候補ウィンドウの位置)。非フォーカス時・未配置時は None
    pub(crate) fn search_box_ime_rect(&self) -> Option<Rect> {
        if !self.search_box.focus {
            return None;
        }
        let gfx = self.gfx.as_ref()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        self.toolbar.field_caret_rect(&env, &self.search_box.field)
    }

    /// レイアウト再配置に合わせて横スクロール位置を補正する
    pub(crate) fn sync_search_box_scroll(&mut self) {
        self.with_search_box(|f, toolbar, env| toolbar.sync_field_scroll(env, f));
    }

    // ---- フォーカス ----

    /// 検索ボックス移動コマンド: ツールバーと検索ボックスが表示中で配置済みの場合のみフォーカスを移す
    pub(crate) fn go_to_search_box(&mut self) {
        if !self.search_box_shown() {
            return;
        }
        self.layout_toolbar();
        if self.toolbar.field_rect().is_some() {
            self.focus_search_box();
        }
    }

    /// フォーカスを欄へ移す(本文・パネルからは外れる)。既にフォーカス済みなら何もしない
    pub(crate) fn focus_search_box(&mut self) {
        if self.search_box.focus {
            return;
        }
        self.set_panel_focus(false);
        self.search_box.focus = true;
        let mode = self.editor.doc.buffer.eol_mode();
        self.search_box.field.set_eol_mode(mode);
        self.sync_ime_allowed();
        self.reset_blink();
        self.update_ime_area();
        self.repaint_toolbar();
        self.repaint_body_caret_line();
    }

    /// フォーカスを本文へ戻す。解除したら true(再描画も実行)
    pub(crate) fn blur_search_box(&mut self) -> bool {
        if !self.drop_search_box_focus() {
            return false;
        }
        self.repaint_toolbar();
        self.repaint_body_caret_line();
        true
    }

    /// 欄からフォーカスを外す(状態更新のみ。再描画は呼び出し側)。解除したら true
    pub(crate) fn drop_search_box_focus(&mut self) -> bool {
        if !self.search_box.focus {
            return false;
        }
        self.search_box.focus = false;
        if std::mem::take(&mut self.search_box.drag) {
            self.mouse_capture.release();
        }
        // 変換中文字列は破棄する
        self.search_box.field.set_preedit(None);
        self.sync_ime_allowed();
        self.reset_blink();
        self.update_ime_area();
        true
    }

    // ---- キー・文字・IME ----

    /// フォーカス時のキー処理。編集キーは欄が消費し、Enter/Shift+Enter で検索、Esc で本文復帰。
    /// その他のコマンドキーは検索パネル入力欄と同様の扱い
    pub(crate) fn search_box_keyboard(&mut self, event: &KeyEvent) {
        let mods = self.ui_mods();
        // Ctrl+Alt の組み合わせは欄の移動に奪われる前にウィンドウ操作へ回す
        if self.run_window_chord(event, mods) {
            return;
        }
        if let Some(key) = ui_key(&event.logical_key) {
            match box_key_for(key, mods) {
                BoxKey::FindNext => return self.search_from_box(Direction::Forward),
                BoxKey::FindPrev => return self.search_from_box(Direction::Backward),
                BoxKey::ToBody => {
                    self.blur_search_box();
                    return;
                }
                BoxKey::History(step) => return self.field_history_event(ID_TOOLBAR_SEARCH, step),
                BoxKey::Edit => {
                    if let Some(k) = self.with_search_box(|f, _, env| f.key(key, mods, env))
                        && k.handled
                    {
                        self.apply_search_box_key(k);
                        return;
                    }
                }
            }
        }
        // それ以外(移動・削除・入力・Undo・コピーなど)は本文へ流さない
        if self.run_outside_body(event) {
            return;
        }
        // Alt+文字はメニューのアクセスキー用なので文字入力しない
        if let Some(text) = typed_text(event, mods) {
            self.with_search_box(|f, _, _| f.type_text(text));
            self.search_box_changed();
        }
    }

    /// 欄が処理したキー結果(クリップボード操作・再描画)を反映する
    fn apply_search_box_key(&mut self, k: FieldKey) {
        if let Some(text) = k.copy {
            match self.clipboard.set_text(self.owner(), &text) {
                // 切り取りはクリップボード書き込み成功時のみ選択範囲を削除する
                Ok(()) if k.cut => {
                    self.with_search_box(|f, _, _| f.delete_selection());
                }
                Ok(()) => {}
                Err(e) => self
                    .notices
                    .push(Notice::Error(strings::copy_failed(&e.to_string()))),
            }
        }
        if k.paste {
            match self.clipboard.get_text(self.owner()) {
                Ok(Some(text)) => {
                    self.with_search_box(|f, _, _| f.paste(&text));
                }
                Ok(None) => {}
                Err(e) => self
                    .notices
                    .push(Notice::Error(strings::paste_failed(&e.to_string()))),
            }
        }
        self.search_box_changed();
    }

    /// 内容・キャレット・選択の変化時: 横スクロール位置補正、点滅リセット、IME 位置更新、再描画を行う
    fn search_box_changed(&mut self) {
        self.sync_search_box_scroll();
        self.reset_blink();
        self.update_ime_area();
        self.repaint_toolbar();
    }

    /// IME 通知(変換中・確定)を欄へ渡す
    pub(crate) fn search_box_ime(&mut self, ime: Ime) {
        self.with_search_box(|f, _, _| match ime {
            Ime::Enabled => {}
            Ime::Disabled => f.set_preedit(None),
            Ime::Preedit(text, cursor) => {
                f.set_preedit((!text.is_empty()).then_some(Preedit { text, cursor }));
            }
            Ime::Commit(text) => {
                f.commit_text(&text);
            }
        });
        self.search_box_changed();
    }

    // ---- 探す・履歴 ----

    /// 欄の文字列で検索する(「次を検索」「前を検索」と同じ経路)。条件は現在の検索条件。空文字なら何もしない。
    /// 検索後もフォーカスは欄に残す
    fn search_from_box(&mut self, dir: Direction) {
        let query = self.search_box.field.text();
        if query.is_empty() {
            return;
        }
        self.search.query = query;
        // キーマクロにはその時点の条件付きの「次を検索」「前を検索」として記録する
        if !self.editor.is_busy() {
            self.record_find(dir);
        }
        self.run_search(dir, false);
    }

    /// 履歴から選んだ語を欄へ設定して全選択する(検索はしない)。`focus` が true ならフォーカスも移す
    pub(crate) fn put_search_box_word(&mut self, word: &str, focus: bool) {
        if focus {
            self.focus_search_box();
        }
        self.search_box.field.set_text(word, true);
        self.search_box_changed();
    }

    // ---- マウス ----

    /// 欄内マウス押下。フォーカスを移し、テキスト領域ならキャレットを配置してボタン解放までドラッグ処理する。
    /// ▼部分なら履歴一覧を表示する(イベント処理後)
    pub(crate) fn search_box_press(&mut self, part: FieldHit, x: i32) {
        self.focus_search_box();
        match part {
            FieldHit::Arrow => self.notices.push(Notice::WordHistory(ID_TOOLBAR_SEARCH)),
            FieldHit::Text => {
                let shift = self.modifiers.shift_key();
                self.with_search_box(|f, toolbar, env| toolbar.click_field(env, f, x, shift));
                self.search_box.drag = true;
                self.mouse_capture.capture(self.owner());
                self.search_box_changed();
            }
        }
    }

    /// ドラッグ中: 押下位置から現在位置まで選択する
    pub(crate) fn search_box_drag_to(&mut self, x: i32) {
        self.with_search_box(|f, toolbar, env| toolbar.click_field(env, f, x, true));
        self.search_box_changed();
    }

    /// マウスボタン解放
    pub(crate) fn search_box_release(&mut self) {
        self.search_box.drag = false;
        self.mouse_capture.release();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/search_box/tests.rs"]
mod tests;
