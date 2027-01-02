//! 置換パネルと、個別置換・すべて置換。
//! 検索状態(検索語・条件・「見つからないときにメッセージを表示」「先頭(末尾)から再検索する」)は検索パネルと共通。
//! 置換パネル固有の状態(置換後文字列・置換対象・自動的に閉じる・クリップボード)は `ReplaceState`。
//! すべて置換の本体はバックグラウンドスレッド(`bg.rs`)にあり、ここは開始処理と結果適用を担う。

use std::ops::Range;
use std::sync::atomic::AtomicBool;

use std::ops::ControlFlow;
use std::sync::Arc;

use reppuu_config::{Id, tr};
use reppuu_core::Selection;
use reppuu_search::{Direction, Matcher, Replacement, Step, for_each_match};
use reppuu_ui::{ControlId, Panel, PanelEvent, PanelLayout, PanelRow};
use reppuu_view::strings;

use crate::app::Win;
use crate::bg::{
    FindPurpose, PendingBulk, ReplaceDone, ReplaceParams, ReplaceTarget, iterative_applies,
    piece_for,
};
use crate::edit::Notice;
use crate::find::{FindError, initial_query};
use crate::keymacro::ArgValue;
use crate::keymap::MacroOp;
use crate::search_ui::{PanelKind, QUERY_COLS};
use crate::word_history::{HISTORY_ARROW, replace_word_to_remember};

pub(crate) const R_FIND: ControlId = ControlId(21);
pub(crate) const R_WITH: ControlId = ControlId(22);
pub(crate) const R_CLIP: ControlId = ControlId(23);
pub(crate) const R_WORD: ControlId = ControlId(24);
pub(crate) const R_CASE: ControlId = ControlId(25);
pub(crate) const R_REGEX: ControlId = ControlId(26);
pub(crate) const R_MSG: ControlId = ControlId(27);
pub(crate) const R_AUTO: ControlId = ControlId(28);
pub(crate) const R_WRAP: ControlId = ControlId(29);
pub(crate) const R_TARGET: ControlId = ControlId(30);
pub(crate) const R_SCOPE: ControlId = ControlId(31);
pub(crate) const R_UP: ControlId = ControlId(32);
pub(crate) const R_DOWN: ControlId = ControlId(33);
pub(crate) const R_REPLACE: ControlId = ControlId(34);
pub(crate) const R_ALL: ControlId = ControlId(35);
pub(crate) const R_CLOSE: ControlId = ControlId(36);
pub(crate) const R_BOOKMARK: ControlId = ControlId(37);
const R_FIND_HISTORY: ControlId = ControlId(38);
const R_WITH_HISTORY: ControlId = ControlId(39);
pub(crate) const R_ITER: ControlId = ControlId(40);
/// ラジオ行の見出し(テキストのみのラベル)
const R_TARGET_HEAD: ControlId = ControlId(45);
const R_SCOPE_HEAD: ControlId = ControlId(46);
/// 入力欄右側のボタン 1 行あたりの個数
const REPLACE_BUTTONS_PER_ROW: usize = 3;

/// 置換パネルの状態(アプリ終了まで保持する)
pub(crate) struct ReplaceState {
    /// 置換後の文字列(前回の値)
    pub with: String,
    /// クリップボードから貼り付ける(置換開始時にクリップボード文字列を置換後に使用する)
    pub paste_clipboard: bool,
    /// 置換パネルを自動的に閉じる(すべて置換後のみ。検索パネルの同名設定とは独立)
    pub auto_close: bool,
    /// 置換対象(0 選択文字、1 選択始点挿入、2 選択終点追加、3 行削除)
    pub target: usize,
    /// 置換後の本文を再検索して置換を繰り返す(正規表現かつ置換対象が選択文字のときのみ有効)
    pub iterative: bool,
}

impl Default for ReplaceState {
    fn default() -> Self {
        Self {
            with: String::new(),
            paste_clipboard: false,
            auto_close: true,
            target: 0,
            iterative: false,
        }
    }
}

impl Win {
    /// 置換パネルの構成を構築する。初期値は「現在の検索」と `ReplaceState` から設定する
    fn build_replace_panel(&self) -> Panel {
        let s = &self.search;
        let r = &self.replace;
        let mut p = Panel::new();
        p.add_field(R_FIND, tr(Id::PanelReplaceFind), QUERY_COLS, true, false)
            .add_button(R_FIND_HISTORY, HISTORY_ARROW, false)
            .add_button(R_UP, tr(Id::PanelUp), false)
            .add_button(R_DOWN, tr(Id::PanelDown), true)
            .add_button(R_BOOKMARK, tr(Id::PanelBookmark), false)
            .add_field(R_WITH, tr(Id::PanelReplaceWith), QUERY_COLS, true, false)
            .add_button(R_WITH_HISTORY, HISTORY_ARROW, false)
            .add_button(R_REPLACE, tr(Id::PanelReplace), false)
            .add_button(R_ALL, tr(Id::PanelReplaceAll), false)
            .add_button(R_CLOSE, tr(Id::PanelClose), false)
            .add_check(R_WORD, tr(Id::PanelWord), s.opts.whole_word)
            .add_check(R_CASE, tr(Id::PanelCase), s.opts.case_sensitive)
            .add_check(R_REGEX, tr(Id::PanelRegex), s.opts.regex)
            .add_check(R_ITER, tr(Id::PanelReplaceIterative), r.iterative)
            .add_check(R_CLIP, tr(Id::PanelPasteClip), r.paste_clipboard)
            .add_check(R_MSG, tr(Id::PanelNotify), s.show_message)
            .add_check(R_AUTO, tr(Id::PanelAutoCloseReplace), r.auto_close)
            .add_check(R_WRAP, tr(Id::PanelWrapSearch), s.wrap)
            .add_label(R_TARGET_HEAD, tr(Id::PanelReplaceTargetHead))
            .add_radio(
                R_TARGET,
                &[
                    tr(Id::PanelMethodOverwrite),
                    tr(Id::PanelMethodInsertBefore),
                    tr(Id::PanelMethodInsertAfter),
                    tr(Id::PanelMethodDeleteLine),
                ],
                r.target,
            )
            .add_label(R_SCOPE_HEAD, tr(Id::PanelReplaceScopeHead))
            .add_radio(
                R_SCOPE,
                &[tr(Id::PanelScopeSelection), tr(Id::PanelScopeAll)],
                1,
            );
        p.set_layout(
            PanelLayout::new(REPLACE_BUTTONS_PER_ROW)
                .row(PanelRow::field(
                    R_FIND,
                    &[R_FIND_HISTORY],
                    &[R_UP, R_DOWN, R_BOOKMARK],
                ))
                .row(PanelRow::field(
                    R_WITH,
                    &[R_WITH_HISTORY],
                    &[R_REPLACE, R_ALL, R_CLOSE],
                ))
                .row(PanelRow::Separator)
                .row(PanelRow::checks(&[R_WORD, R_CASE, R_REGEX]))
                .row(PanelRow::checks(&[R_ITER, R_CLIP]))
                .row(PanelRow::checks(&[R_MSG, R_AUTO, R_WRAP]))
                .row(PanelRow::radio(Some(R_TARGET_HEAD), R_TARGET))
                .row(PanelRow::radio(Some(R_SCOPE_HEAD), R_SCOPE)),
        );
        p.set_enabled(R_WORD, !s.opts.regex);
        p.set_enabled(R_ITER, s.opts.regex);
        p.enable_history(R_FIND);
        p.enable_history(R_WITH);
        p
    }

    /// Ctrl+R: 置換パネルを開く(既に開いていればフォーカスを移して初期値を再設定する)。
    /// 検索パネルが開いている場合は置換パネルへ切り替える(検索語は引き継ぐ)
    pub(crate) fn open_replace_panel(&mut self) {
        let sel = self.editor.selection();
        let switching = self.panel.is_some() && self.panel_kind != PanelKind::Replace;
        let carried = if switching {
            self.panel_query_text()
        } else {
            None
        };
        let buf = &self.editor.doc.buffer;
        let query = carried.unwrap_or_else(|| {
            initial_query(
                buf,
                sel,
                &self.search.query,
                self.prefs.search_default_from_cursor,
            )
        });
        // 範囲の初期値: 複数行にまたがる選択があれば「選択範囲」、なければ「ファイル全体」
        let multi_line = !sel.is_empty() && buf.line_of(sel.start()) != buf.line_of(sel.end());
        if self.panel.is_none() || switching {
            self.panel = Some(self.build_replace_panel());
            self.panel_kind = PanelKind::Replace;
            self.sync_panel_eol_mode();
        }
        self.reset_search_start();
        let with = self.replace.with.clone();
        if let Some(p) = &mut self.panel {
            p.set_text(R_FIND, &query, true);
            p.set_text(R_WITH, &with, false);
            p.set_selected(R_SCOPE, if multi_line { 0 } else { 1 });
            p.focus_control(R_FIND, true);
        }
        self.panel_focus = true;
        self.drop_search_box_focus();
        self.refresh_replace_buttons();
        self.layout_panel();
        self.sync_ime_allowed();
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 各ボタンの有効/無効を更新する: 読み込み中・置換中は置換不可。
    /// 範囲が「選択範囲」の場合は上検索・下検索・個別置換は無効(すべて置換のみ)
    pub(crate) fn refresh_replace_buttons(&mut self) {
        if self.panel_kind != PanelKind::Replace {
            return;
        }
        let loading = self.editor.doc.is_loading();
        let busy = self.editor.is_busy();
        let Some(p) = &mut self.panel else { return };
        let in_selection = p.selected(R_SCOPE) == Some(0);
        let free = !busy && !in_selection;
        p.set_enabled(R_UP, free);
        p.set_enabled(R_DOWN, free);
        // 該当行マークは文書全体が対象のため、「選択範囲」指定時でも有効
        p.set_enabled(R_BOOKMARK, !busy);
        p.set_enabled(R_REPLACE, free && !loading);
        p.set_enabled(R_ALL, !busy && !loading);
    }

    pub(crate) fn replace_panel_event(&mut self, ev: &PanelEvent) {
        match *ev {
            PanelEvent::Check(id, v) => {
                let s = &mut self.search;
                match id {
                    R_CLIP => self.replace.paste_clipboard = v,
                    R_WORD => s.opts.whole_word = v,
                    R_CASE => s.opts.case_sensitive = v,
                    R_REGEX => {
                        s.opts.regex = v;
                        if let Some(p) = &mut self.panel {
                            p.set_enabled(R_WORD, !v);
                            p.set_enabled(R_ITER, v);
                        }
                    }
                    R_ITER => self.replace.iterative = v,
                    R_MSG => s.show_message = v,
                    R_AUTO => self.replace.auto_close = v,
                    R_WRAP => s.wrap = v,
                    _ => {}
                }
            }
            PanelEvent::Radio(id, i) => match id {
                R_TARGET => self.replace.target = i,
                R_SCOPE => {
                    // 未選択時は「選択範囲」を選択不可にする
                    if i == 0
                        && self.editor.selection().is_empty()
                        && let Some(p) = &mut self.panel
                    {
                        p.set_selected(R_SCOPE, 1);
                    }
                    self.refresh_replace_buttons();
                }
                _ => {}
            },
            PanelEvent::Button(id) => match id {
                R_UP => self.replace_find(Direction::Backward),
                R_DOWN => self.replace_find(Direction::Forward),
                R_BOOKMARK => {
                    self.note_search_start();
                    self.sync_replace_inputs();
                    self.mark_matching_lines();
                }
                R_REPLACE => self.do_replace_one(),
                R_ALL => self.do_replace_all(),
                R_FIND_HISTORY => self.notices.push(Notice::WordHistory(R_FIND)),
                R_WITH_HISTORY => self.notices.push(Notice::WordHistory(R_WITH)),
                R_CLOSE => self.close_search_panel(),
                _ => {}
            },
            PanelEvent::History(id, step) => self.field_history_event(id, step),
            _ => {}
        }
    }

    /// 入力欄の置換前・置換後を検索状態および置換状態へ反映する
    fn sync_replace_inputs(&mut self) {
        // キーマクロ実行中はパネル入力欄ではなく手順の引数を使用する
        if self.macro_running() {
            return;
        }
        if let Some(p) = &self.panel {
            if let Some(t) = p.text(R_FIND) {
                self.search.query = t;
            }
            if let Some(t) = p.text(R_WITH) {
                self.replace.with = t;
            }
        }
    }

    /// 置換パネルでの上検索・下検索(パネルは閉じない)
    fn replace_find(&mut self, dir: Direction) {
        self.note_search_start();
        self.sync_replace_inputs();
        // キーマクロにはその時点の条件付きの「次を検索」「前を検索」として記録する
        if !self.search.query.is_empty() && !self.editor.is_busy() {
            self.record_find(dir);
        }
        self.run_search(dir, false);
    }

    /// 置換・すべて置換をその時点の条件(検索条件と置換後)付きでキーマクロへ記録する。`all` が true ならすべて置換
    fn record_replace(&mut self, all: bool) {
        if !self.macro_recording {
            return;
        }
        let mut args = self.search_args();
        args.push(("with", ArgValue::Text(self.replace.with.clone())));
        args.push(("clipboard", ArgValue::Bool(self.replace.paste_clipboard)));
        if all {
            let in_selection = self.panel.as_ref().and_then(|p| p.selected(R_SCOPE)) == Some(0);
            args.push(("in_selection", ArgValue::Bool(in_selection)));
            args.push((
                "target",
                ArgValue::Int(i64::try_from(self.replace.target).unwrap_or(0)),
            ));
            args.push(("iterative", ArgValue::Bool(self.replace.iterative)));
        }
        let op = if all {
            MacroOp::ReplaceAll
        } else {
            MacroOp::ReplaceOne
        };
        self.record_op(op, args);
    }

    /// 置換後文字列(「クリップボードから貼り付ける」有効時はクリップボード内容)。取得失敗時は None
    fn replacement_text(&mut self) -> Option<String> {
        if !self.replace.paste_clipboard {
            return Some(self.replace.with.clone());
        }
        match self.clipboard.get_text(self.owner()) {
            Ok(t) => Some(t.unwrap_or_default()),
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::clipboard_read_failed(
                        &e.to_string(),
                    )));
                None
            }
        }
    }

    /// 置換開始前の共通準備: 入力欄を取り込み、マッチャーと置換文字列を生成する。
    /// 検索語が空・正規表現エラー時は通知を予約して None。
    /// 読み込み中・置換中・ビューモード時は通知せず None(編集不可のため)
    fn prepare_replace(&mut self) -> Option<(Arc<Matcher>, Replacement)> {
        let prepared = self.prepare_replace_inner();
        // 置換不可時は実行中のキーマクロを停止する
        if prepared.is_none() {
            self.macro_fail();
        }
        prepared
    }

    fn prepare_replace_inner(&mut self) -> Option<(Arc<Matcher>, Replacement)> {
        if !self.editor.editable() {
            return None;
        }
        self.sync_replace_inputs();
        // 置換前・置換後の文字列はそれぞれ履歴へ登録する(空や正規表現エラー時も同様)
        self.remember_search_query();
        // 「クリップボードから貼り付ける」有効時は入力欄の値を使わないため履歴登録しない
        if let Some(with) =
            replace_word_to_remember(self.replace.paste_clipboard, &self.replace.with)
        {
            let with = with.to_string();
            self.remember_replace_word(&with);
        }
        // マッチャーと置換文字列は現在文書の改行モードで生成する
        let eol_mode = self.editor.doc.buffer.eol_mode();
        let library = self.regex_library_for(self.search.opts.regex);
        let matcher = match self.search.matcher_with(eol_mode, library.as_ref()) {
            Ok(m) => m,
            Err(FindError::EmptyQuery) => {
                self.notices
                    .push(Notice::Message(strings::replace_empty().to_string()));
                return None;
            }
            Err(FindError::Pattern(e)) => {
                self.notices.push(Notice::RegexError(format!(
                    "{}\n{e}",
                    strings::regex_error()
                )));
                return None;
            }
        };
        let text = self.replacement_text()?;
        let repl = Replacement::parse_with(&text, self.search.opts.regex, eol_mode);
        // 置換時に検索マークを更新する
        self.marks = Some(matcher.clone());
        Some((matcher, repl))
    }

    // ---- 置換(1件ずつ) ----

    /// 「置換」ボタン: 選択があればキャレットを先頭へ戻して選択を解除し、常に下検索する。
    /// 見つからなければ通常の「次を検索」と同じ通知を出して終了する。
    /// 見つかれば一致箇所を置換し、直ちに次の下検索を行う。
    /// 検索は UI スレッドで一定量進め、残りはバックグラウンドで行う。続きは `after_replace_first_find` / `after_replace_next_find`
    pub(crate) fn do_replace_one(&mut self) {
        self.collapse_to_primary_cursor();
        self.note_search_start();
        let Some((matcher, repl)) = self.prepare_replace() else {
            return;
        };
        self.record_replace(false);
        let sel = self.editor.selection();
        if !sel.is_empty() {
            self.editor.set_caret(sel.start(), false);
        }
        self.run_find(
            Direction::Forward,
            FindPurpose::ReplaceFirst { matcher, repl },
        );
    }

    /// 置換の 1 回目の下検索結果。見つかれば置換して 2 回目を開始し、見つからなければ通常の通知を出す
    pub(crate) fn after_replace_first_find(
        &mut self,
        step: Step,
        matcher: &Matcher,
        repl: &Replacement,
    ) {
        match step {
            Step::Found { range, .. } => self.replace_match(matcher, repl, range),
            Step::NotFound => self.finish_search(Step::NotFound, Direction::Forward, false),
            Step::Pending | Step::Canceled => {}
        }
    }

    /// 置換の 2 回目の下検索結果。見つかれば選択し、無ければ「最後まで置換しました。」を表示する
    pub(crate) fn after_replace_next_find(&mut self, step: Step) {
        match step {
            Step::Found { .. } => self.finish_search(step, Direction::Forward, false),
            Step::NotFound => {
                if self.search.show_message {
                    self.notices
                        .push(Notice::Message(strings::replace_reached_end().to_string()));
                } else {
                    self.status_notice = Some(strings::not_found_forward().to_string());
                    self.message_box.beep();
                }
                self.paint_all();
            }
            Step::Pending | Step::Canceled => {}
        }
    }

    /// 一致範囲 `range` を置換対象に従って置換し(1 回の元に戻す単位)、次の一致を検索して選択する
    fn replace_match(&mut self, matcher: &Matcher, repl: &Replacement, range: Range<usize>) {
        let expanded = self.expand_at(matcher, repl, range.clone());
        let target = ReplaceTarget::from_index(self.replace.target);
        let mut floor = 0;
        let Some((rg, ins)) = piece_for(
            target,
            &self.editor.doc.buffer,
            &range,
            &expanded,
            &mut floor,
        ) else {
            return;
        };
        // 次の検索起点(置換箇所の後ろ。選択始点挿入時は元の一致の後ろ)
        let after = match target {
            ReplaceTarget::Selection | ReplaceTarget::InsertAfter => rg.start + ins.len(),
            ReplaceTarget::InsertBefore => rg.start + ins.len() + range.len(),
            ReplaceTarget::DeleteLine => rg.start,
        };
        let ins = ins.to_string();
        if let Some((before, out)) =
            self.exec(|e, _| e.replace_range(rg, &ins, Selection::at(after)))
        {
            self.after_command(before, out, true);
        }
        // 長さ 0 の一致を置換した際は同じ位置で停滞しないよう次の検索でスキップする
        self.search.note_replaced(range.is_empty().then_some(after));
        // 直ちに次の下検索を開始する(UI スレッドで一定量進め、残りはバックグラウンド)
        self.run_find(Direction::Forward, FindPurpose::ReplaceNext);
    }

    /// 一致範囲 `range` の置換後文字列を展開する(キャプチャグループは置換前の本文から取得)
    fn expand_at(&self, matcher: &Matcher, repl: &Replacement, range: Range<usize>) -> String {
        let buf = &self.editor.doc.buffer;
        let eol = self.editor.doc.input_eol;
        let mut out = String::new();
        for_each_match(
            buf,
            matcher,
            range.clone(),
            self.search.window,
            repl.uses_groups(),
            &AtomicBool::new(false),
            |m| {
                if m.range == range {
                    repl.expand(matcher, m, buf, eol, &mut out);
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        out
    }

    // ---- すべて置換 ----

    /// 「すべて置換」ボタン。バックグラウンドスレッドで開始する(置換中は編集不可)
    fn do_replace_all(&mut self) {
        let in_selection = self.panel.as_ref().and_then(|p| p.selected(R_SCOPE)) == Some(0);
        self.replace_all(in_selection);
    }

    /// すべて置換。`in_selection` が true なら選択範囲内のみ(パネルボタンとキーマクロで共通)
    pub(crate) fn replace_all(&mut self, in_selection: bool) {
        self.collapse_to_primary_cursor();
        self.note_search_start();
        let Some((matcher, repl)) = self.prepare_replace() else {
            return;
        };
        self.record_replace(true);
        let sel = self.editor.selection();
        let range = if in_selection && !sel.is_empty() {
            sel.start()..sel.end()
        } else {
            0..self.editor.doc.buffer.len_bytes()
        };
        let target = ReplaceTarget::from_index(self.replace.target);
        self.start_replace_bg(ReplaceParams {
            matcher,
            replacement: repl,
            eol: self.editor.doc.input_eol,
            range,
            target,
            window: self.search.window,
            iterative: iterative_applies(self.replace.iterative, self.search.opts.regex, target),
        });
        self.refresh_replace_buttons();
        if let Some(r) = self.panel_rect() {
            self.paint(&[r]);
        }
    }

    /// すべて置換の結果を受け取る(キャンセル時も途中結果)。Undo 記録が上限を超える場合は適用前に確認する
    pub(crate) fn finish_replace_all(&mut self, done: ReplaceDone, canceled: bool) {
        let auto_close = self.replace.auto_close && !canceled;
        if let Some(e) = done.error {
            self.editor.set_busy(false);
            self.refresh_replace_buttons();
            self.notices.push(Notice::Error(e));
            self.paint_all();
            self.macro_fail();
            return;
        }
        let Some(new_buffer) = done.new_buffer else {
            // 0 件でも通知する
            self.editor.set_busy(false);
            self.refresh_replace_buttons();
            self.notices
                .push(Notice::Message(strings::replaced_count(0)));
            if auto_close {
                self.close_search_panel();
            } else {
                self.paint_all();
            }
            return;
        };
        let too_big = match &done.bulk {
            Some(b) => self.editor.bulk_exceeds_limit(b.bytes()),
            None => true,
        };
        if too_big {
            // 適用前に「この操作は元に戻せません」を確認する(置換中フラグは回答まで維持)
            self.pending_bulk = Some(PendingBulk {
                new_buffer,
                after: done.after,
                count: done.count,
                auto_close,
            });
            self.notices.push(Notice::ConfirmBulk);
            return;
        }
        self.apply_bulk_result(new_buffer, done.bulk, done.after, done.count, auto_close);
    }

    /// 確認結果に応じてすべて置換の結果を適用または破棄する
    pub(crate) fn confirm_bulk(&mut self) {
        let Some(p) = self.pending_bulk.take() else {
            return;
        };
        if self.ask_no_undo() {
            // 元に戻せない(Undo 履歴に記録しない)
            self.apply_bulk_result(p.new_buffer, None, p.after, p.count, p.auto_close);
        } else {
            self.editor.set_busy(false);
            self.refresh_replace_buttons();
            self.paint_all();
            // 適用しなかったため実行中のキーマクロを停止する
            self.macro_fail();
        }
        // 確認待ちだったキーマクロをここから再開する
        self.macro_resume();
    }

    /// 新しい本文を適用する。キャレットは最終置換箇所の後ろへ移し、完了通知を予約する
    fn apply_bulk_result(
        &mut self,
        new_buffer: reppuu_core::TextBuffer,
        bulk: Option<reppuu_core::BulkEdit>,
        after: usize,
        count: usize,
        auto_close: bool,
    ) {
        let pos = new_buffer.skip_crlf_middle(after.min(new_buffer.len_bytes()));
        self.editor.set_busy(false);
        // 移動前位置を移動履歴へ記録する(書き換えで位置が補正されるため先に記録)
        self.record_jump_origin();
        // 色分け状態は最初の変更箇所より前を保持する(記録なし置換では範囲不明のため再構築)
        let first_changed = bulk.as_ref().map(reppuu_core::BulkEdit::first_start);
        self.filter_note_before();
        self.editor.apply_bulk(new_buffer, bulk, Selection::at(pos));
        self.after_bulk_swap(first_changed);
        self.ensure_caret_visible();
        self.refresh_replace_buttons();
        self.notices
            .push(Notice::Message(strings::replaced_count(count)));
        if auto_close {
            self.close_search_panel();
        } else {
            self.paint_all();
        }
    }
}
