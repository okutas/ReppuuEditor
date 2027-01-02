//! 検索パネル、次を検索・前を検索、検索マーク、パネルへの入力振り分け。
//! 検索状態と結果の判定ロジックは `find.rs`(ウィンドウ無しでテスト可能)。ここは画面・キー・マウス・IME との接続を担う。

use std::ops::{ControlFlow, Range};
use std::sync::atomic::AtomicBool;

use reppuu_config::{Id, tr};
use reppuu_core::{Command, TextBuffer};
use reppuu_platform::Rect;
use reppuu_search::{Direction, Matcher, WindowConfig, for_each_match};
use reppuu_ui::{
    ControlId, Env, Input, Key, Mods, NamedKey, Panel, PanelEvent, PanelLayout, PanelRow, Response,
};
use reppuu_view::{Geometry, Preedit, strings};
use winit::event::{Ime, KeyEvent};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::app::Win;
use crate::bg::{FIND_UI_BUDGET, FindPurpose};
use crate::edit::Notice;
use crate::find::{FindError, initial_query, selection_first_line};
use crate::keymap::{AppCommand, MacroOp};
use crate::keyname::{KeyBase, KeyStroke, stroke_of_event};
use crate::keytable::{self, Binding};
use crate::tabbar_ui::panel_measure;
use crate::word_history::HISTORY_ARROW;

pub(crate) const ID_QUERY: ControlId = ControlId(1);
const ID_UP: ControlId = ControlId(2);
const ID_DOWN: ControlId = ControlId(3);
const ID_CLOSE: ControlId = ControlId(4);
const ID_WORD: ControlId = ControlId(5);
const ID_CASE: ControlId = ControlId(6);
const ID_REGEX: ControlId = ControlId(7);
const ID_MSG: ControlId = ControlId(8);
const ID_AUTO: ControlId = ControlId(9);
const ID_WRAP: ControlId = ControlId(10);
const ID_BOOKMARK: ControlId = ControlId(11);
const ID_QUERY_HISTORY: ControlId = ControlId(12);

/// 条件(N)入力欄の幅(半角桁数)
pub(crate) const QUERY_COLS: u32 = 40;
/// 検索パネルの入力欄右ボタン 1 行あたりの個数
const SEARCH_BUTTONS_PER_ROW: usize = 4;

/// 開いているパネルの種類(同時表示は 1 つ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelKind {
    Find,
    Replace,
    Jump,
    Grep,
    /// Grep 置換(Grep と同じコントロールに置換後文字列などを追加したもの)
    GrepReplace,
}

/// バイト範囲 `r` にかかる一致(検索マーク描画用)。
/// 超長行の区間(`long`)では一致が境界をまたぐ場合があるため、前後にオーバーラップを足して照合し、
/// 区間と重なる一致だけを返す
pub(crate) fn marks_in(
    buf: &TextBuffer,
    m: &Matcher,
    r: Range<usize>,
    long: bool,
    cfg: WindowConfig,
) -> Vec<Range<usize>> {
    let (a, b) = if long {
        (r.start.saturating_sub(cfg.overlap), r.end + cfg.overlap)
    } else {
        (r.start, r.end)
    };
    let cancel = AtomicBool::new(false);
    let mut out = Vec::new();
    for_each_match(buf, m, a..b, cfg, false, &cancel, |x| {
        if x.range.end > r.start && x.range.start < r.end {
            out.push(x.range.clone());
        }
        ControlFlow::Continue(())
    });
    out
}

/// 検索を開始できなかったときの通知(空語: 入力促し、正規表現エラー: 原因付き)
pub(crate) fn find_error_notice(e: FindError) -> Notice {
    match e {
        FindError::EmptyQuery => Notice::Message(strings::find_empty().to_string()),
        FindError::Pattern(e) => Notice::RegexError(format!("{}\n{e}", strings::regex_error())),
    }
}

/// winit のキーをパネルのキー型へ変換する
pub(crate) fn ui_key(key: &WKey) -> Option<Key> {
    Some(match key {
        WKey::Named(n) => Key::Named(match n {
            WNamed::ArrowLeft => NamedKey::ArrowLeft,
            WNamed::ArrowRight => NamedKey::ArrowRight,
            WNamed::ArrowUp => NamedKey::ArrowUp,
            WNamed::ArrowDown => NamedKey::ArrowDown,
            WNamed::Home => NamedKey::Home,
            WNamed::End => NamedKey::End,
            WNamed::Backspace => NamedKey::Backspace,
            WNamed::Delete => NamedKey::Delete,
            WNamed::Enter => NamedKey::Enter,
            WNamed::Tab => NamedKey::Tab,
            WNamed::Escape => NamedKey::Escape,
            WNamed::Space => return Some(Key::Char(' ')),
            _ => return None,
        }),
        WKey::Character(s) => Key::Char(s.chars().next()?),
        _ => return None,
    })
}

/// パネルフォーカス時に、パネル側で未処理だったキーで実行を許可するコマンド
/// (検索操作、Esc、ファイル操作、付属ヘルプなど。移動・削除・文字入力などは本文へ流さない)
pub(crate) fn allowed_in_panel(cmd: AppCommand) -> bool {
    matches!(
        cmd,
        AppCommand::Cancel
            | AppCommand::New
            | AppCommand::Open
            | AppCommand::Save
            | AppCommand::SaveAs
            // ファイル操作と再描画
            | AppCommand::FileProperties
            | AppCommand::Browse
            | AppCommand::Redraw
            | AppCommand::FindPanel
            | AppCommand::FindNext
            | AppCommand::FindPrev
            | AppCommand::MarkToggle
            | AppCommand::BookmarkToggle
            | AppCommand::BookmarkNext
            | AppCommand::BookmarkPrev
            | AppCommand::BookmarkClear
            | AppCommand::SearchStartReturn
            | AppCommand::BookmarkList
            | AppCommand::Outline
            | AppCommand::ToggleOutline
            | AppCommand::FileTree
            | AppCommand::ReplacePanel
            | AppCommand::JumpPanel
            | AppCommand::GrepPanel
            | AppCommand::TagJump
            | AppCommand::TagJumpBack
            | AppCommand::DirectTagJump
            | AppCommand::KeywordTagJump
            | AppCommand::MakeTagFile
            | AppCommand::CloseAndTagJump
            | AppCommand::OpenList
            | AppCommand::FocusSearchBox
            | AppCommand::BracketMatch
            | AppCommand::TypeList
            | AppCommand::TypeSettings
            // ウィンドウ操作(本文と同じく有効)
            | AppCommand::CloseAll
            | AppCommand::NextWindow
            | AppCommand::PrevWindow
            | AppCommand::Cascade
            | AppCommand::TileStacked
            | AppCommand::TileSideBySide
            | AppCommand::MaximizeVertically
            | AppCommand::MaximizeHorizontally
            | AppCommand::MinimizeAll
            | AppCommand::Split(_)
            // 付属のヘルプ
            | AppCommand::Manual(_)
    )
}

/// 押下キーの `KeyStroke`。無名キーや文字入力専用キーは None
pub(crate) fn stroke_of(event: &KeyEvent, mods: ModifiersState) -> Option<KeyStroke> {
    stroke_of_event(
        &event.logical_key,
        &event.key_without_modifiers(),
        event.physical_key,
        mods,
    )
}

/// キーに割り当てられたバインディング。表ペインでは表形式用テーブルからセル移動以外の行を優先参照する
/// (セル移動は表のキーとして先に扱う)。該当行が無ければ本文テーブルを引く
fn binding_for(stroke: KeyStroke, table_pane: bool) -> Option<Binding> {
    match keytable::lookup(stroke, table_pane) {
        Some(Binding::Run(AppCommand::Cell(_))) => keytable::lookup(stroke, false),
        found => found,
    }
}

/// Space・Shift+Space による SPACE インデントか(複数行選択時のみ動作し、それ以外は空白入力になる)
fn is_space_indent_key(stroke: KeyStroke, cmd: AppCommand) -> bool {
    stroke.base == KeyBase::Space
        && matches!(cmd, AppCommand::Edit(Command::Indent { space: true, .. }))
}

/// キー押下に割り当てられたバインディング。SPACE インデントキーは割り当て無し扱い(空白入力へ回す)
pub(crate) fn command_for_key(
    event: &KeyEvent,
    mods: ModifiersState,
    table_pane: bool,
) -> Option<Binding> {
    let stroke = stroke_of(event, mods)?;
    let binding = binding_for(stroke, table_pane)?;
    match binding {
        Binding::Run(cmd) if is_space_indent_key(stroke, cmd) => None,
        _ => Some(binding),
    }
}

/// キーで入力される文字。Ctrl・Alt 非押下かつ非空で制御文字を含まない場合のみ返す
/// (Alt+文字はメニューやパネルのアクセスキー用なので文字入力しない)
pub(crate) fn typed_text(event: &KeyEvent, mods: Mods) -> Option<&str> {
    if mods.ctrl || mods.alt {
        return None;
    }
    event
        .text
        .as_deref()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

impl Win {
    /// OS が先に捕捉するキー(Alt+F4・Alt+F10)の押下処理。本文キーと同じ規則で割り当てを引き、
    /// コマンドがあれば実行する(メニュー選択と同様)。未割り当て・何もしない行は無視する
    pub(crate) fn on_os_key(&mut self, key: reppuu_platform::OsKey) {
        // キーマクロ実行中はキーを受け付けない
        if self.macro_running() {
            return;
        }
        let stroke = KeyStroke::of_os_key(key);
        if let Some(Binding::Run(cmd)) = binding_for(stroke, self.table_active()) {
            self.clear_status_notice();
            self.run_command(cmd);
        }
    }

    // ---- パネルの状態 ----

    /// 検索パネルの構成を構築する。値は現在の検索状態から設定する
    fn build_search_panel(&self) -> Panel {
        let s = &self.search;
        let mut p = Panel::new();
        // 追加順が Tab 移動順(視覚順)
        p.add_field(ID_QUERY, tr(Id::PanelFindQuery), QUERY_COLS, true, false)
            .add_button(ID_QUERY_HISTORY, HISTORY_ARROW, false)
            .add_button(ID_UP, tr(Id::PanelUp), false)
            .add_button(ID_DOWN, tr(Id::PanelDown), true)
            .add_button(ID_BOOKMARK, tr(Id::PanelBookmark), false)
            .add_button(ID_CLOSE, tr(Id::PanelClose), false)
            .add_check(ID_WORD, tr(Id::PanelWord), s.opts.whole_word)
            .add_check(ID_CASE, tr(Id::PanelCase), s.opts.case_sensitive)
            .add_check(ID_REGEX, tr(Id::PanelRegex), s.opts.regex)
            .add_check(ID_MSG, tr(Id::PanelNotify), s.show_message)
            .add_check(ID_AUTO, tr(Id::PanelAutoCloseFind), s.auto_close)
            .add_check(ID_WRAP, tr(Id::PanelWrapSearch), s.wrap);
        p.set_layout(
            PanelLayout::new(SEARCH_BUTTONS_PER_ROW)
                .row(PanelRow::field(
                    ID_QUERY,
                    &[ID_QUERY_HISTORY],
                    &[ID_UP, ID_DOWN, ID_BOOKMARK, ID_CLOSE],
                ))
                .row(PanelRow::Separator)
                .row(PanelRow::checks(&[ID_WORD, ID_CASE, ID_REGEX]))
                .row(PanelRow::checks(&[ID_MSG, ID_AUTO, ID_WRAP])),
        );
        // 正規表現有効時は単語単位検索を使用不可にする
        p.set_enabled(ID_WORD, !s.opts.regex);
        p.enable_history(ID_QUERY);
        p
    }

    /// パネル領域の矩形(非表示時は None)
    pub(crate) fn panel_rect(&self) -> Option<Rect> {
        self.panel.as_ref().map(reppuu_ui::Panel::band)
    }

    pub(crate) fn panel_contains(&self, x: i32, y: i32) -> bool {
        self.panel.as_ref().is_some_and(|p| p.contains_point(x, y))
    }

    /// パネルが本文の上端を隠している行数
    pub(crate) fn panel_hidden_rows(&self, geo: &Geometry) -> usize {
        let lh = geo.line_height().max(1);
        self.panel
            .as_ref()
            .map_or(0, |p| ((p.height() + lh - 1) / lh).max(0) as usize)
    }

    /// ウィンドウサイズ・表示スケール変更時: パネルを再レイアウトし、隠れた行にキャレットがあれば可視位置へ移動する
    /// (再描画は呼び出し側)
    pub(crate) fn relayout_panel(&mut self) {
        if self.panel.is_some() {
            self.layout_panel();
            self.ensure_caret_visible();
        }
    }

    pub(crate) fn layout_panel(&mut self) {
        let Some(geo) = self.geometry() else { return };
        let kind = self.panel_kind;
        let (Some(gfx), Some(panel)) = (self.gfx.as_ref(), self.panel.as_mut()) else {
            return;
        };
        let rows = geo.rows_area();
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        panel.set_check_columns_unlimited(false);
        let height = panel.layout(rows.x, rows.y, rows.w, &env);
        // Grep パネルは項目が多く、高さがクライアント領域の半分を超える場合は
        // 本文領域を確保するためチェック列数上限を外して幅いっぱいに並べる
        if matches!(kind, PanelKind::Grep | PanelKind::GrepReplace)
            && 2 * i64::from(height) > i64::from(gfx.size.height)
        {
            panel.set_check_columns_unlimited(true);
            panel.layout(rows.x, rows.y, rows.w, &env);
        }
        // 描画コンテキストの借用を終えてから(measure を先に破棄)、パネル高に合わせて先頭余白行数を同期する
        drop(measure);
        self.sync_top_pad();
    }

    pub(crate) fn panel_handle(&mut self, input: Input) -> Option<Response> {
        let (Some(gfx), Some(panel)) = (self.gfx.as_ref(), self.panel.as_mut()) else {
            return None;
        };
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        Some(panel.handle(input, &env))
    }

    /// IME を許可するか: 本文・ツールバー検索ボックスにフォーカスがある場合は許可。
    /// パネルフォーカス時は、フォーカス中のコントロールが IME を使用する場合のみ許可
    pub(crate) fn sync_ime_allowed(&mut self) {
        let allowed = self.search_box.focus
            || !(self.panel_focus && self.panel.is_some())
            || self
                .panel
                .as_ref()
                .is_some_and(reppuu_ui::Panel::focus_uses_ime);
        if allowed != self.ime_allowed {
            self.ime_allowed = allowed;
            if let Some(w) = &self.window {
                w.set_ime_allowed(allowed);
            }
        }
    }

    /// フォーカス先(パネルまたは本文)を切り替え、外観(キャレット・フォーカス枠)を再描画する
    pub(crate) fn set_panel_focus(&mut self, focus: bool) {
        // パネルへフォーカスが移る際はツールバー検索ボックスのフォーカスを外す
        if focus && self.drop_search_box_focus() {
            self.repaint_toolbar();
        }
        if self.panel_focus == focus {
            return;
        }
        self.panel_focus = focus;
        if !focus {
            // 変換中文字列は破棄する
            self.panel_composing = false;
            let _ = self.panel_handle(Input::Preedit(None));
        }
        self.reset_blink();
        self.sync_ime_allowed();
        self.update_ime_area();
        if let Some(r) = self.panel_rect() {
            self.paint(&[r]);
        }
        self.repaint_body_caret_line();
    }

    /// 本文キャレット行を再描画する(フォーカス切り替えでキャレットを表示/消去するとき)
    pub(crate) fn repaint_body_caret_line(&mut self) {
        if let Some(geo) = self.geometry() {
            self.repaint_cursor_lines(&geo, false);
        }
    }

    // ---- 開く・閉じる ----

    /// 開いているパネルの検索語入力欄の文字列(別パネルへ切り替える際の引き継ぎ用)
    pub(crate) fn panel_query_text(&self) -> Option<String> {
        let p = self.panel.as_ref()?;
        match self.panel_kind {
            PanelKind::Find => p.text(ID_QUERY),
            PanelKind::Replace => p.text(crate::replace_ui::R_FIND),
            PanelKind::Grep | PanelKind::GrepReplace => p.text(crate::grep_panel::G_QUERY),
            PanelKind::Jump => None,
        }
    }

    /// 開いているパネルの検索語入力欄を更新する(Ctrl+F3 など)
    pub(crate) fn set_panel_query_text(&mut self, query: &str) {
        let kind = self.panel_kind;
        let Some(p) = &mut self.panel else { return };
        match kind {
            PanelKind::Find => p.set_text(ID_QUERY, query, false),
            PanelKind::Replace => p.set_text(crate::replace_ui::R_FIND, query, false),
            PanelKind::Grep | PanelKind::GrepReplace => {
                p.set_text(crate::grep_panel::G_QUERY, query, false);
            }
            PanelKind::Jump => {}
        }
    }

    /// 開いているパネルの単語単位・大小文字・正規表現チェックを現在の検索状態に合わせる
    pub(crate) fn sync_panel_checks(&mut self) {
        let o = self.search.opts;
        let kind = self.panel_kind;
        let Some(p) = &mut self.panel else { return };
        let (word, case, regex) = match kind {
            PanelKind::Find => (ID_WORD, ID_CASE, ID_REGEX),
            PanelKind::Replace => (
                crate::replace_ui::R_WORD,
                crate::replace_ui::R_CASE,
                crate::replace_ui::R_REGEX,
            ),
            PanelKind::Grep | PanelKind::GrepReplace => (
                crate::grep_panel::G_WORD,
                crate::grep_panel::G_CASE,
                crate::grep_panel::G_REGEX,
            ),
            PanelKind::Jump => return,
        };
        p.set_checked(word, o.whole_word);
        p.set_checked(case, o.case_sensitive);
        p.set_checked(regex, o.regex);
        p.set_enabled(word, !o.regex);
        // 置換パネルの「繰り返し置換」は正規表現有効時のみ操作可能
        if kind == PanelKind::Replace {
            p.set_enabled(crate::replace_ui::R_ITER, o.regex);
        }
    }

    /// Ctrl+F: 検索パネルを開く(既に開いていればフォーカスを移し、初期値を再設定する)。
    /// 置換パネルが開いている場合は検索パネルへ切り替える(検索語は引き継ぐ)
    pub(crate) fn open_search_panel(&mut self) {
        let switching = self.panel.is_some() && self.panel_kind != PanelKind::Find;
        let carried = if switching {
            self.panel_query_text()
        } else {
            None
        };
        let query = carried.unwrap_or_else(|| {
            initial_query(
                &self.editor.doc.buffer,
                self.editor.selection(),
                &self.search.query,
                self.prefs.search_default_from_cursor,
            )
        });
        if self.panel.is_none() || switching {
            self.panel = Some(self.build_search_panel());
            self.panel_kind = PanelKind::Find;
            self.sync_panel_eol_mode();
        }
        self.reset_search_start();
        if let Some(p) = &mut self.panel {
            // すぐ打ち直せるよう入力欄を全選択して開く
            p.set_text(ID_QUERY, &query, true);
            p.focus_control(ID_QUERY, true);
        }
        self.panel_focus = true;
        self.drop_search_box_focus();
        self.layout_panel();
        self.sync_ime_allowed();
        self.reset_blink();
        // パネルで隠れた行にキャレットがあれば可視位置へ移動する
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 開いているパネルの入力欄へ現在文書の改行モードを伝える
    /// (パネル生成時・文書差し替え時に呼ぶ)
    pub(crate) fn sync_panel_eol_mode(&mut self) {
        let mode = self.editor.doc.buffer.eol_mode();
        self.search_box.field.set_eol_mode(mode);
        if let Some(p) = &mut self.panel {
            p.set_eol_mode(mode);
        }
    }

    /// パネルを閉じてフォーカスを本文へ戻す
    pub(crate) fn close_search_panel(&mut self) {
        self.panel = None;
        // 検索フォルダ検証中であれば結果を破棄する
        self.grep_check = None;
        // 余白行を解除する(余白領域を表示していた場合は文書先頭が上端に来る)
        self.sync_top_pad();
        self.panel_focus = false;
        self.panel_composing = false;
        if self.panel_drag {
            self.panel_drag = false;
            self.mouse_capture.release();
        }
        self.sync_ime_allowed();
        self.reset_blink();
        self.paint_all();
    }

    // ---- 検索 ----

    /// F3・Shift+F3: 現在の検索語で検索する。検索語が空なら検索パネルを開く(パネルは自動クローズしない)
    pub(crate) fn find_command(&mut self, dir: Direction) {
        if self.search.query.is_empty() {
            self.open_search_panel();
            return;
        }
        self.run_search(dir, false);
    }

    /// パネルボタン: 入力欄の文字列を検索語にして検索する
    fn search_from_panel(&mut self, dir: Direction) {
        self.note_search_start();
        if let Some(t) = self.panel.as_ref().and_then(|p| p.text(ID_QUERY)) {
            self.search.query = t;
        }
        // 実行した操作をその時点の条件付きの「次を検索」「前を検索」としてキーマクロへ記録する
        if !self.search.query.is_empty() && !self.editor.is_busy() {
            self.record_find(dir);
        }
        self.run_search(dir, true);
    }

    /// パネルボタン「該当行マーク」: 入力欄の文字列を検索語にし、一致する全行にマークを付ける
    fn mark_lines_from_panel(&mut self) {
        self.note_search_start();
        if let Some(t) = self.panel.as_ref().and_then(|p| p.text(ID_QUERY)) {
            self.search.query = t;
        }
        if !self.search.query.is_empty() {
            let args = self.search_args();
            self.record_op(MacroOp::MarkLines, args);
        }
        self.mark_matching_lines();
    }

    /// 検索を開始し、UI スレッドで一定量進めた後に未完了ならバックグラウンドで続行する。
    /// 結果反映は `finish_search`。すべて置換中は検索しない
    pub(crate) fn run_search(&mut self, dir: Direction, from_panel: bool) {
        self.run_find(dir, FindPurpose::Normal { from_panel });
    }

    /// 用途を指定して検索を開始する。UI スレッドで一定量進めた後に未完了ならバックグラウンドで続行する
    pub(crate) fn run_find(&mut self, dir: Direction, purpose: FindPurpose) {
        if self.editor.is_busy() {
            return;
        }
        // パネル・検索ボックスからの検索も主カーソルのみに戻してから実行する
        self.collapse_to_primary_cursor();
        // 成否・正規表現妥当性にかかわらず検索語を履歴へ記録する
        self.remember_search_query();
        let eol_mode = self.editor.doc.buffer.eol_mode();
        let library = self.regex_library_for(self.search.opts.regex);
        let mut job =
            match self
                .search
                .begin_with(self.editor.selection(), dir, eol_mode, library.as_ref())
            {
                Ok(job) => job,
                Err(e) => {
                    self.notices.push(find_error_notice(e));
                    self.macro_fail();
                    return;
                }
            };
        // 使用したマッチャーを検索マークとして保持する
        if let Ok(m) = self.search.matcher_with(eol_mode, library.as_ref()) {
            self.marks = Some(m);
        }
        // 進行中のバックグラウンド検索があれば中止する
        self.abort_background();
        let cancel = AtomicBool::new(false);
        let step = job.run(&self.editor.doc.buffer, FIND_UI_BUDGET, &cancel);
        if matches!(step, reppuu_search::Step::Pending) {
            self.start_find_bg(job, dir, purpose);
            return;
        }
        self.on_find_step(step, dir, purpose);
    }

    /// 検索結果を受け取った(UI スレッドでの完了またはバックグラウンド通知)。用途ごとの後続処理を行う
    pub(crate) fn on_find_step(
        &mut self,
        step: reppuu_search::Step,
        dir: Direction,
        purpose: FindPurpose,
    ) {
        match purpose {
            FindPurpose::Normal { from_panel } => self.finish_search(step, dir, from_panel),
            FindPurpose::ReplaceFirst { matcher, repl } => {
                self.after_replace_first_find(step, &matcher, &repl);
            }
            FindPurpose::ReplaceNext => self.after_replace_next_find(step),
            FindPurpose::ISearch { serial } => self.isearch_step(serial, step),
        }
    }

    /// 検索結果を画面へ反映する(一致選択、通知、警告音、パネルクローズ)
    pub(crate) fn finish_search(
        &mut self,
        step: reppuu_search::Step,
        dir: Direction,
        from_panel: bool,
    ) {
        let report = self.search.finish(step, dir);
        let found = report.select.is_some();
        if let Some(r) = report.select {
            // 移動前位置を移動履歴に記録する
            self.record_jump_origin();
            // 一致全体を選択し、キャレットは先頭側に置く(アンカーが終端)
            self.editor.set_caret(r.end, false);
            self.editor.set_caret(r.start, true);
            self.reset_blink();
            self.ensure_caret_visible();
        }
        self.status_notice = report.status;
        if let Some(m) = report.message {
            self.notices.push(Notice::Message(m));
        }
        if report.beep {
            self.message_box.beep();
        }
        // 検索パネルのボタンで見つかった場合のみ「自動的に閉じる」に従う(置換パネルは自動では閉じない)
        if found && from_panel && self.search.auto_close && self.panel_kind == PanelKind::Find {
            self.close_search_panel();
        } else {
            self.paint_all();
        }
        // 見つからなかった場合は実行中のキーマクロを停止する
        if !found {
            self.macro_fail();
        }
    }

    /// Ctrl+F3: 選択範囲があれば先頭 1 行で検索マークを付ける(正規表現と単語単位は解除)。無ければ解除する
    pub(crate) fn toggle_mark(&mut self) {
        let sel = self.editor.selection();
        let query = selection_first_line(&self.editor.doc.buffer, sel);
        if query.is_empty() {
            self.marks = None;
        } else {
            self.search.set_mark_query(query.clone());
            // 検索マーク時は正規表現を無効にしているためライブラリは使用しない
            if let Ok(m) = self
                .search
                .matcher_with(self.editor.doc.buffer.eol_mode(), None)
            {
                self.marks = Some(m);
            }
            // 開いているパネルにも反映する
            self.set_panel_query_text(&query);
            self.sync_panel_checks();
        }
        self.paint_all();
    }

    /// ステータスバーの通知を消去する(次のキー入力・クリック時)
    pub(crate) fn clear_status_notice(&mut self) {
        if self.status_notice.take().is_some()
            && let Some(geo) = self.geometry()
        {
            self.paint(&[geo.status()]);
        }
    }

    // ---- キー ----

    /// キー押下処理(`accepts_key` 通過後)。パネルフォーカス時はパネルへ、それ以外は本文コマンドへ振り分ける
    pub(crate) fn on_keyboard(&mut self, event: &KeyEvent) {
        self.clear_status_notice();
        // キー入力時はスムーズスクロールの残りを即時消化してから処理する
        self.smooth_finish();
        // インクリメンタルサーチ中は文字・Backspace・Enter・Esc をここで処理する。
        // それ以外のキーはサーチ終了後に下で通常処理する
        if self.isearch_key(event) {
            return;
        }
        // ツールバー検索ボックスにフォーカスがある場合は欄が優先処理する
        if self.search_box.focus {
            self.search_box_keyboard(event);
            return;
        }
        if self.panel.is_some() && self.panel_focus {
            self.panel_keyboard(event);
            return;
        }
        // 押したキーの名前は、ここで 1 回だけ決める
        let stroke = stroke_of(event, self.modifiers);
        // 表ペインでは表操作キー(カレントセル・範囲移動)を本文キーより優先する
        if self.table_key(event, stroke) {
            return;
        }
        // 単語補完ポップアップ表示中はそちらのキー処理を優先する
        if self.completion_key(event) {
            return;
        }
        let bound = stroke.and_then(|s| binding_for(s, self.table_active()).map(|b| (s, b)));
        // 結果ウィンドウの Enter(修飾キーなし)は改行ではなく該当行でタグジャンプする
        if self.enter_is_tag_jump(&event.logical_key) {
            self.tag_jump_from_result();
        } else if let Some((stroke, binding)) = bound {
            match binding {
                Binding::Nothing => {}
                // 2 行以上の選択の Space・Shift+Space(SPACE インデント)。働かないときは文字の入力
                Binding::Run(cmd) if is_space_indent_key(stroke, cmd) => {
                    if !self.space_indent(event.text.as_deref()) {
                        self.type_key_text(event);
                    }
                }
                Binding::Run(cmd) => self.run_command(cmd),
            }
        } else {
            self.type_key_text(event);
        }
    }

    /// このキー押下が実行中オートスクロールの終了キーに該当するか
    /// (検索ボックス・パネルフォーカス時は対象外)
    pub(crate) fn key_is_auto_scroll(&self, event: &KeyEvent) -> bool {
        self.auto_scroll.is_some()
            && !self.search_box.focus
            && !(self.panel.is_some() && self.panel_focus)
            && matches!(
                command_for_key(event, self.modifiers, self.table_active()),
                Some(Binding::Run(AppCommand::AutoScroll))
            )
    }

    /// キー入力文字を本文へ挿入する。Alt+文字はメニューアクセスキー(Windows 標準)のため本文へ入れない
    fn type_key_text(&mut self, event: &KeyEvent) {
        if let Some(text) = typed_text(event, self.ui_mods()) {
            self.on_text(text);
        }
    }

    /// 現在の修飾キー状態を `ui` 用の `Mods` へ変換する
    pub(crate) fn ui_mods(&self) -> Mods {
        let m = self.modifiers;
        Mods {
            ctrl: m.control_key(),
            shift: m.shift_key(),
            alt: m.alt_key(),
        }
    }

    /// Ctrl+Alt の組み合わせがパネル内でも許可されるウィンドウ操作コマンドに該当すれば実行して true。
    /// それ以外は false
    pub(crate) fn run_window_chord(&mut self, event: &KeyEvent, mods: Mods) -> bool {
        if mods.ctrl
            && mods.alt
            && let Some(stroke) = stroke_of(event, self.modifiers)
            && let Some(cmd) = keytable::lookup_text(stroke)
            && allowed_in_panel(cmd)
        {
            self.run_command(cmd);
            return true;
        }
        false
    }

    /// キーに割り当てがあれば true を返す(本文へ流さないため)。パネル内で許可されるコマンドのみ実行する
    pub(crate) fn run_outside_body(&mut self, event: &KeyEvent) -> bool {
        let Some(binding) = command_for_key(event, self.modifiers, self.table_active()) else {
            return false;
        };
        if let Binding::Run(cmd) = binding
            && allowed_in_panel(cmd)
        {
            self.run_command(cmd);
        }
        true
    }

    /// パネルフォーカス時のキー処理: 先にパネルへ渡し、未処理なら検索・Esc・ファイル操作コマンドのみ実行する
    fn panel_keyboard(&mut self, event: &KeyEvent) {
        let mods = self.ui_mods();
        // パネルアクセスキー(Alt+文字)や欄内移動に奪われる前に、Ctrl+Alt のウィンドウ操作を受ける
        if self.run_window_chord(event, mods) {
            return;
        }
        if let Some(key) = ui_key(&event.logical_key)
            && let Some(r) = self.panel_handle(Input::Key { key, mods })
            && self.apply_panel_response(r)
        {
            return;
        }
        // それ以外(移動・削除・入力・Undo・コピーなど)は本文に入れない
        if self.run_outside_body(event) {
            return;
        }
        // Alt+文字はパネルのアクセスキーとして上で処理済み。未処理分を文字入力しない
        if let Some(text) = typed_text(event, mods)
            && let Some(r) = self.panel_handle(Input::Text(text.to_string()))
        {
            self.apply_panel_response(r);
        }
    }

    /// パネルの応答結果を適用する。パネルが入力を処理したかを返す
    pub(crate) fn apply_panel_response(&mut self, first: Response) -> bool {
        let handled = first.handled;
        let mut r = first;
        loop {
            for ev in std::mem::take(&mut r.events) {
                self.on_panel_event(&ev);
            }
            let mut copied = false;
            if let Some(text) = r.copy.take() {
                match self.clipboard.set_text(self.owner(), &text) {
                    Ok(()) => copied = true,
                    Err(e) => self
                        .notices
                        .push(Notice::Error(strings::copy_failed(&e.to_string()))),
                }
            }
            if r.redraw
                && let Some(rect) = self.panel_rect()
            {
                self.paint(&[rect]);
            }
            // 切り取りはクリップボード書き込み成功時のみ選択削除する(削除後のイベントを次の応答へ回す)
            if copied
                && r.cut
                && self.panel.is_some()
                && let Some(next) = self.panel_handle(Input::DeleteSelection)
            {
                r = next;
                continue;
            }
            if r.paste && self.panel.is_some() {
                match self.clipboard.get_text(self.owner()) {
                    Ok(Some(t)) => {
                        if let Some(next) = self.panel_handle(Input::Paste(t)) {
                            r = next;
                            continue;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => self
                        .notices
                        .push(Notice::Error(strings::paste_failed(&e.to_string()))),
                }
            }
            break;
        }
        if self.panel.is_some() {
            self.reset_blink();
            self.sync_ime_allowed();
            self.update_ime_area();
        }
        handled
    }

    fn on_panel_event(&mut self, ev: &PanelEvent) {
        match self.panel_kind {
            PanelKind::Find => self.find_panel_event(ev),
            PanelKind::Replace => self.replace_panel_event(ev),
            PanelKind::Jump => self.jump_panel_event(ev),
            PanelKind::Grep | PanelKind::GrepReplace => self.grep_panel_event(ev),
        }
    }

    fn find_panel_event(&mut self, ev: &PanelEvent) {
        match *ev {
            PanelEvent::Check(id, v) => {
                let s = &mut self.search;
                match id {
                    ID_WORD => s.opts.whole_word = v,
                    ID_CASE => s.opts.case_sensitive = v,
                    ID_REGEX => {
                        s.opts.regex = v;
                        if let Some(p) = &mut self.panel {
                            p.set_enabled(ID_WORD, !v);
                        }
                    }
                    ID_MSG => s.show_message = v,
                    ID_AUTO => s.auto_close = v,
                    ID_WRAP => s.wrap = v,
                    _ => {}
                }
            }
            PanelEvent::Button(id) => match id {
                ID_UP => self.search_from_panel(Direction::Backward),
                ID_DOWN => self.search_from_panel(Direction::Forward),
                ID_BOOKMARK => self.mark_lines_from_panel(),
                ID_QUERY_HISTORY => self.notices.push(Notice::WordHistory(ID_QUERY)),
                ID_CLOSE => self.close_search_panel(),
                _ => {}
            },
            PanelEvent::History(id, step) => self.field_history_event(id, step),
            _ => {}
        }
    }

    // ---- マウス・IME ----

    /// パネル領域内のマウス押下。フォーカスをパネルへ移し、ボタン解放までパネルが移動イベントを受け取る
    pub(crate) fn panel_mouse_down(&mut self, x: i32, y: i32) {
        self.set_panel_focus(true);
        self.panel_drag = true;
        self.mouse_capture.capture(self.owner());
        let shift = self.modifiers.shift_key();
        if let Some(r) = self.panel_handle(Input::MouseDown { x, y, shift }) {
            self.apply_panel_response(r);
        }
    }

    pub(crate) fn panel_mouse_move(&mut self) {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if let Some(r) = self.panel_handle(Input::MouseMove { x, y }) {
            self.apply_panel_response(r);
        }
    }

    pub(crate) fn panel_mouse_up(&mut self) {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if let Some(r) = self.panel_handle(Input::MouseUp { x, y }) {
            self.apply_panel_response(r);
        }
    }

    /// パネル入力欄での IME イベント(変換中・確定)
    pub(crate) fn panel_ime(&mut self, ime: Ime) {
        let input = match ime {
            Ime::Enabled => return,
            Ime::Disabled => {
                self.panel_composing = false;
                Input::Preedit(None)
            }
            Ime::Preedit(text, cursor) => {
                self.panel_composing = !text.is_empty();
                Input::Preedit((!text.is_empty()).then_some(Preedit { text, cursor }))
            }
            Ime::Commit(text) => {
                self.panel_composing = false;
                Input::Commit(text)
            }
        };
        if let Some(r) = self.panel_handle(input) {
            self.apply_panel_response(r);
        }
        self.reset_blink();
        self.update_ime_area();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/search_ui/tests.rs"]
mod tests;
