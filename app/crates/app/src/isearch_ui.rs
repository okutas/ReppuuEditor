//! インクリメンタルサーチと `Win` の連携: 開始・キー入力・IME・検索・終了。
//! 状態と判定(キーの振り分け、ステータスバーの表示文字列、検索方式、結果の適用)は `isearch.rs`(UI 非依存)に置く。
//!
//! 検索処理は通常の検索と同じ経路(`FindJob`)を使う: UI スレッドで `FIND_UI_BUDGET` まで走査し、見つからなければ残りをバックグラウンドで検索する。
//! ただし結果は `finish_search` を使わずに適用する(メッセージボックスの表示やパネルを閉じる処理を避けるため)。
//! 「現在の検索」(検索パネル・F3 と共有する検索語と設定)は、終了するまで書き換えない。

use std::sync::atomic::AtomicBool;

use reppuu_platform::Rect;
use reppuu_search::{FindJob, Step};
use reppuu_view::strings;
use winit::event::{Ime, KeyEvent};

use crate::app::Win;
use crate::bg::{FIND_UI_BUDGET, FindPurpose};
use crate::extlib::MigemoPattern;
use crate::isearch::{ISearch, ISearchKind, KeyAction, Outcome, classify_key};

impl Win {
    /// 変換中の文字列があるか(あれば、変換中のキーは IME が扱う)
    pub(crate) fn isearch_composing(&self) -> bool {
        self.isearch.as_ref().is_some_and(|s| s.preedit.is_some())
    }

    /// インクリメンタルサーチ中の IME 候補ウィンドウの位置(ステータスバー上で検索語の直後)。未開始なら None
    pub(crate) fn isearch_ime_rect(&self) -> Option<Rect> {
        let st = self.isearch.as_ref()?;
        let (gfx, geo) = (self.gfx.as_ref()?, self.geometry()?);
        let cw = gfx.metrics.cell_width;
        let status = geo.status();
        // 語の左端は、ステータスバーの余白(半角 1 桁)の右
        let margin = cw.round();
        let typed = gfx.columns.plain().total_cols(&st.typed_text()) as f32 * cw;
        Some(Rect::new(
            status.x + (margin + typed) as i32,
            status.y,
            margin.max(1.0) as i32,
            status.h,
        ))
    }

    /// 「MIGEMO を使えません」の通知を出す。インクリメンタルサーチの途中なら、先にサーチを通常終了する
    /// (サーチ中はステータスバーに検索語が表示され、通知が隠れてしまうため)
    fn migemo_unavailable_notice(&mut self, reason: &str) {
        self.end_isearch();
        self.show_status_notice(strings::migemo_unavailable(reason));
    }

    /// MIGEMO の辞書を開いておく(未オープンならここで DLL と辞書を読み込む)。開けなければ通知を出して false
    fn migemo_ready(&mut self) -> bool {
        let opened = self.migemo.borrow_mut().session().map(|_| ());
        match opened {
            Ok(()) => true,
            Err(reason) => {
                self.migemo_unavailable_notice(&reason);
                false
            }
        }
    }

    /// MIGEMO で検索語から検索パターンを生成する(辞書を使えなければ理由を返す)。辞書が何も返さないときは `Ok(None)`
    fn migemo_pattern_of(&self, word: &str) -> Result<Option<MigemoPattern>, String> {
        self.migemo
            .borrow_mut()
            .session()
            .map(|session| session.pattern(word))
    }

    /// インクリメンタルサーチの 6 つのコマンド(`backward`: 後方、`kind`: 通常・正規表現・MIGEMO)。
    /// 未開始なら開始し、開始済みなら向きと種類をコマンドに合わせて次の一致へ移動する
    /// (語が空なら「現在の検索」の語を取り込んで検索する。MIGEMO の場合は取り込まない)。すべて置換中は開始しない。
    /// MIGEMO の辞書を開けなければ、開始も種類の変更も行わない
    pub(crate) fn isearch_command(&mut self, backward: bool, kind: ISearchKind) {
        if self.editor.is_busy() {
            return;
        }
        if kind == ISearchKind::Migemo && !self.migemo_ready() {
            return;
        }
        let Some(st) = self.isearch.as_mut() else {
            self.isearch_begin(backward, kind);
            return;
        };
        st.set_command(backward, kind);
        if st.word.is_empty() {
            // MIGEMO は現在の検索語を取り込まない(正規表現のことがあり、ローマ字として解釈できないため)
            if kind == ISearchKind::Migemo || self.search.query.is_empty() {
                self.repaint_status();
                return;
            }
            st.word.clone_from(&self.search.query);
            self.isearch_find(None);
        } else {
            self.isearch_find(Some(backward));
        }
    }

    /// インクリメンタルサーチを開始する: キャレット位置を起点にし、パネルにフォーカスがあれば本文へ移す(パネルは開いたまま)。
    /// 検索マークは終了までインクリメンタルサーチの語のものに切り替える(開始前のマークは退避しておく)
    fn isearch_begin(&mut self, backward: bool, kind: ISearchKind) {
        if self.panel.is_some() && self.panel_focus {
            self.set_panel_focus(false);
        }
        self.blur_search_box();
        let saved = self.marks.take();
        let caret = self.editor.caret();
        self.isearch = Some(ISearch::new(backward, kind, caret, saved));
        self.paint_all();
        // 候補ウィンドウの位置はステータスバーの検索語の直後
        self.update_ime_area();
    }

    /// キー入力。インクリメンタルサーチ中なら振り分けて処理し、消費したら true(終了してから通常処理するキーは false)
    pub(crate) fn isearch_key(&mut self, event: &KeyEvent) -> bool {
        if self.isearch.is_none() {
            return false;
        }
        match classify_key(&event.logical_key, event.text.as_deref(), self.modifiers) {
            KeyAction::Add(text) => {
                self.isearch_add(&text);
                true
            }
            KeyAction::Backspace => {
                self.isearch_backspace();
                true
            }
            KeyAction::Finish => {
                self.end_isearch();
                true
            }
            KeyAction::Ignore => true,
            KeyAction::EndAndPass => {
                self.end_isearch();
                false
            }
        }
    }

    /// IME 入力(インクリメンタルサーチ中): 変換中文字列はステータスバーへ表示し、確定文字列は検索語に追加する
    pub(crate) fn isearch_ime(&mut self, ime: Ime) {
        let Some(st) = self.isearch.as_mut() else {
            return;
        };
        let mut add = None;
        match ime {
            Ime::Enabled => {}
            Ime::Disabled => st.preedit = None,
            Ime::Preedit(text, _) => st.preedit = (!text.is_empty()).then_some(text),
            Ime::Commit(text) => {
                st.preedit = None;
                add = Some(text);
            }
        }
        match add {
            Some(text) => self.isearch_add(&text),
            None => self.repaint_status(),
        }
        self.update_ime_area();
    }

    /// 検索語に文字列を追加して起点から再検索する
    pub(crate) fn isearch_add(&mut self, text: &str) {
        if let Some(st) = self.isearch.as_mut() {
            st.push(text);
        }
        self.isearch_find(None);
        self.update_ime_area();
    }

    /// 検索語の末尾の書記素を削除して起点から再検索する。語が空になったらキャレットを最初の起点に戻す(選択は解除される)
    fn isearch_backspace(&mut self) {
        let Some(st) = self.isearch.as_mut() else {
            return;
        };
        if !st.pop() {
            return;
        }
        if st.word.is_empty() {
            st.origin = st.first_origin;
            let first = st.first_origin;
            self.abort_isearch_background();
            self.isearch_clear_result();
            self.editor.jump_to(first);
            self.reset_blink();
            self.ensure_caret_visible();
            self.paint_all();
        } else {
            self.isearch_find(None);
        }
    }

    /// 語が空になったときの後始末(結果と検索マークを消す)
    fn isearch_clear_result(&mut self) {
        if let Some(st) = self.isearch.as_mut() {
            st.clear_result();
        }
        self.marks = None;
    }

    /// 現在の検索語で検索する。`next` が None なら文字入力時の検索(現在の起点から)。
    /// Some(向き) なら次の一致へ移る検索(見つかったら起点をそこへ更新する)
    fn isearch_find(&mut self, next: Option<bool>) {
        // 前回のバックグラウンド検索を中止する
        self.abort_background();
        let case_sensitive = self.search.opts.case_sensitive;
        let eol_mode = self.editor.doc.buffer.eol_mode();
        let Some((kind, word)) = self.isearch.as_ref().map(|st| (st.kind, st.word.clone())) else {
            return;
        };
        if word.is_empty() {
            self.isearch_clear_result();
            self.paint_all();
            return;
        }
        // 正規表現・MIGEMO のインクリメンタルサーチ時のみ正規表現ライブラリを使う(語が空のときは読み込まない)
        let library = self.regex_library_for(kind.uses_regex());
        // MIGEMO は UI スレッドで検索語からパターンを生成する(1 回あたりは短時間)。辞書を開き直せなければサーチを終了して通知する
        let migemo = match (kind == ISearchKind::Migemo)
            .then(|| self.migemo_pattern_of(&word))
            .transpose()
        {
            Ok(pattern) => pattern,
            Err(reason) => {
                self.migemo_unavailable_notice(&reason);
                return;
            }
        };
        let Some(st) = self.isearch.as_mut() else {
            return;
        };
        let built = match migemo {
            None => st
                .matcher_with(case_sensitive, eol_mode, library.as_ref())
                .map(Some),
            Some(pattern) => {
                st.migemo.clone_from(&pattern);
                match pattern {
                    Some(p) => ISearch::migemo_matcher(&p, eol_mode, library.as_ref()).map(Some),
                    None => Ok(None),
                }
            }
        };
        let matcher = match built {
            Ok(Some(m)) => m,
            Ok(None) => {
                // 辞書が空を返した場合(辞書が利用不能になった場合も含む): 検索せず不一致と同じ状態にする
                st.clear_result();
                st.outcome = Outcome::NotFound;
                self.marks = None;
                self.paint_all();
                return;
            }
            Err(_) => {
                // 入力途中の不正な正規表現: 選択位置を動かさず、検索マークも出さない
                st.clear_result();
                st.outcome = Outcome::BadRegex;
                self.marks = None;
                self.paint_all();
                return;
            }
        };
        let req = match next {
            Some(backward) => st.next_request(backward),
            None => st.typing_request(),
        };
        let serial = st.begin_search(next.is_some());
        // 一致箇所は検索マークの色ですべて強調表示する
        self.marks = Some(matcher.clone());
        let mut job = FindJob::new(matcher, req, self.search.window);
        let step = job.run(
            &self.editor.doc.buffer,
            FIND_UI_BUDGET,
            &AtomicBool::new(false),
        );
        if matches!(step, Step::Pending) {
            self.start_find_bg(job, req.dir, FindPurpose::ISearch { serial });
            self.paint_all();
            return;
        }
        self.isearch_step(serial, step);
    }

    /// 検索結果の適用(UI スレッドで完了したか、バックグラウンドから届いた結果)。古い世代の結果は破棄する。
    /// 一致があれば選択し(通常の検索と同じ選択方法)、見える位置までスクロールする。なければ選択は動かさない
    pub(crate) fn isearch_step(&mut self, serial: u64, step: Step) {
        let Some(st) = self.isearch.as_mut() else {
            return;
        };
        if st.serial != serial {
            return;
        }
        let found = st.apply_step(step);
        if let Some(r) = found {
            self.editor.set_caret(r.end, false);
            self.editor.set_caret(r.start, true);
            self.reset_blink();
            self.ensure_caret_visible();
        }
        self.paint_all();
    }

    /// インクリメンタルサーチを終了する(一致箇所は選択したまま)。語が空でなければ語と正規表現フラグを「現在の検索」に反映し(F3 で継続可能)、
    /// 検索履歴に追加し、キャレットが最初の起点から移動していれば最初の起点を移動履歴に記録する。
    /// 語が空なら検索マークを開始前の状態に戻す。バックグラウンド検索は中止する
    pub(crate) fn end_isearch(&mut self) {
        let Some(st) = self.isearch.take() else {
            return;
        };
        // バックグラウンドで動いているのが別処理(該当行マークなど)なら中止しない
        self.abort_isearch_background();
        let effects = st.end_effects(self.editor.caret());
        if effects.restore_marks {
            self.marks = st.saved_marks;
        }
        if let Some(q) = effects.query {
            self.search.query.clone_from(&q.word);
            self.search.opts.regex = q.regex;
            // MIGEMO で作ったパターンは、検索の履歴に入れない
            if q.remember {
                self.remember_find_word(&q.word);
            }
            // 開いているパネルにも反映する
            self.set_panel_query_text(&q.word);
            self.sync_panel_checks();
            // キーマクロには終了時点の検索として、条件付きの「次を検索」を 1 件記録する
            if !q.word.is_empty() {
                self.record_find(reppuu_search::Direction::Forward);
            }
        }
        // 本文は書き換えていないので、最初の起点の位置はずれていない
        if let Some(pos) = effects.jump_origin {
            self.editor.record_jump(pos);
        }
        if st.preedit.is_some() {
            self.update_ime_area();
        }
        self.paint_all();
    }
}
