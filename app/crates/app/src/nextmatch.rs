//! カーソルを増やすコマンド: 次の一致を選択、および各行末にカーソルを配置。
//!
//! 次の一致の検索は「次を検索」と同様に、UI スレッドで一定量だけ検索し、終わらなければバックグラウンドで続行する。
//! 現在の検索語・条件・検索履歴・検索マークは変更しない。

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use reppuu_core::{CursorChange, CursorSnapshot, TextBuffer};
use reppuu_search::{
    Direction, FindJob, FindRequest, Matcher, PatternError, SearchOptions, Step, WindowConfig,
};
use reppuu_view::strings;

use crate::app::Win;
use crate::bg::{BgJob, BgKind, FIND_UI_BUDGET};
use crate::find::FindError;
use crate::search_ui::find_error_notice;

/// 次の一致検索のステップ結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NextMatchStep {
    Found(Range<usize>),
    NotFound,
    /// 検索量の上限に達した(続きあり)
    Pending,
    Canceled,
}

/// 次の一致の検索ジョブ(進捗状態を持ち、続きから再開できる)。
/// 主カーソル選択の末尾から後方へ検索し、文書末尾まで見つからなければ先頭から主カーソル選択の手前まで検索する。
/// 既存のカーソル選択と重なる一致はスキップする
pub(crate) struct NextMatchJob {
    matcher: Arc<Matcher>,
    window: WindowConfig,
    /// 現在のカーソル選択(位置順、互いに重ならない)
    taken: Vec<Range<usize>>,
    /// 主カーソル選択の開始位置(先頭へラップした後は、この手前で始まる一致まで対象)
    origin: usize,
    /// 次の検索開始位置
    from: usize,
    /// 先頭へラップアラウンドしたか
    wrapped: bool,
    /// 中断中の検索ジョブ(上限到達後の続き)
    find: Option<FindJob>,
}

impl NextMatchJob {
    fn new(
        matcher: Arc<Matcher>,
        window: WindowConfig,
        taken: Vec<Range<usize>>,
        primary: Range<usize>,
    ) -> Self {
        Self {
            matcher,
            window,
            taken,
            origin: primary.start,
            from: primary.end,
            wrapped: false,
            find: None,
        }
    }

    /// 最大 `budget` バイト程度を検索する
    pub(crate) fn run(
        &mut self,
        buf: &TextBuffer,
        budget: usize,
        cancel: &AtomicBool,
    ) -> NextMatchStep {
        let mut left = budget;
        loop {
            if self.wrapped && self.from >= self.origin {
                return NextMatchStep::NotFound;
            }
            let mut find = match self.find.take() {
                Some(f) => f,
                None => FindJob::new(
                    self.matcher.clone(),
                    FindRequest {
                        from: self.from,
                        dir: Direction::Forward,
                        wrap: false,
                        skip_empty_at_from: false,
                    },
                    self.window,
                ),
            };
            // 走査したバイト数
            let scanned = match find.run(buf, left, cancel) {
                Step::Canceled => return NextMatchStep::Canceled,
                Step::Pending => {
                    self.find = Some(find);
                    return NextMatchStep::Pending;
                }
                Step::NotFound => {
                    if self.wrapped {
                        return NextMatchStep::NotFound;
                    }
                    let scanned = buf.len_bytes().saturating_sub(self.from);
                    self.wrapped = true;
                    self.from = 0;
                    scanned
                }
                Step::Found { range, .. } => {
                    if self.wrapped && range.start >= self.origin {
                        return NextMatchStep::NotFound;
                    }
                    let Some(end) = self.overlapped_end(&range) else {
                        return NextMatchStep::Found(range);
                    };
                    // 重なったカーソル選択の後ろから再検索する
                    let scanned = range.end.saturating_sub(self.from);
                    self.from = end;
                    scanned
                }
            };
            left = left.saturating_sub(scanned);
            if left == 0 {
                return NextMatchStep::Pending;
            }
        }
    }

    /// 一致 `m` と重なるカーソル選択があれば、その終端位置を返す
    fn overlapped_end(&self, m: &Range<usize>) -> Option<usize> {
        let i = self.taken.partition_point(|t| t.end <= m.start);
        self.taken.get(i).filter(|t| t.start < m.end).map(|t| t.end)
    }
}

impl Win {
    /// 次の一致を選択する。未選択のカーソルがあれば、その位置の単語を選択する。
    /// すべてのカーソルに選択があれば、主カーソルの選択文字列を検索し、カーソル選択として追加する
    pub(crate) fn select_next_match(&mut self) {
        if self.editor.is_busy() {
            return;
        }
        if self.editor.box_sel().is_some() || self.selections().any(|s| s.is_empty()) {
            let found = self.editor.select_words_at_cursors(true);
            self.show_added_cursors();
            if !found {
                self.next_match_failed();
            }
            return;
        }
        let sel = self.editor.selection();
        let primary = sel.start()..sel.end();
        let buf = &self.editor.doc.buffer;
        // 論理行単位で検索するため、改行を含む選択は対象外
        if buf.line_of(primary.start) != buf.line_of(primary.end) {
            self.next_match_failed();
            return;
        }
        let options = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            regex: false,
        };
        let matcher = match Matcher::new_with(&self.editor.selected_text(), options, buf.eol_mode())
        {
            Ok(m) => Arc::new(m),
            Err(e) => {
                self.notices.push(find_error_notice(match e {
                    PatternError::Empty => FindError::EmptyQuery,
                    PatternError::Syntax(e) => FindError::Pattern(e),
                }));
                self.macro_fail();
                return;
            }
        };
        let mut taken: Vec<Range<usize>> = self.selections().map(|s| s.start()..s.end()).collect();
        taken.sort_unstable_by_key(|r| r.start);
        let mut job = NextMatchJob::new(matcher, self.search.window, taken, primary);
        // 進行中のバックグラウンド処理があれば中止する
        self.abort_background();
        let step = job.run(
            &self.editor.doc.buffer,
            FIND_UI_BUDGET,
            &AtomicBool::new(false),
        );
        if step == NextMatchStep::Pending {
            self.start_next_match_bg(job);
            return;
        }
        self.on_next_match_step(step);
    }

    /// 次の一致検索の結果を反映する(UI スレッドでの完了、またはバックグラウンドからの通知)
    pub(crate) fn on_next_match_step(&mut self, step: NextMatchStep) {
        match step {
            NextMatchStep::Found(range) => {
                match self.editor.add_cursor_selection(range.start, range.end) {
                    CursorChange::TooMany => {
                        self.notify_cursor_limit();
                        self.macro_fail();
                    }
                    CursorChange::Placed | CursorChange::Removed => self.show_added_cursors(),
                }
            }
            NextMatchStep::NotFound => {
                self.show_status_notice(strings::no_more_matches().to_string());
                self.next_match_failed();
            }
            NextMatchStep::Pending | NextMatchStep::Canceled => self.repaint_status(),
        }
    }

    /// 次の一致を選択できなかった: 警告音を鳴らし、実行中のキーマクロを停止する
    fn next_match_failed(&mut self) {
        self.message_box.beep();
        self.macro_fail();
    }

    /// バックグラウンド検索開始時と本文・カーソル構成が同じか
    pub(crate) fn next_match_is_current(&self, generation: u64, cursors: &CursorSnapshot) -> bool {
        generation == self.generation
            && self.editor.box_sel().is_none()
            && self.editor.cursor_snapshot() == *cursors
    }

    /// バックグラウンド検索中に編集やカーソル移動があった場合は中止する
    pub(crate) fn drop_stale_next_match(&mut self) {
        let Some(BgJob {
            generation,
            kind: BgKind::NextMatch { cursors },
            ..
        }) = &self.bg
        else {
            return;
        };
        if self.next_match_is_current(*generation, cursors) {
            return;
        }
        self.abort_background();
        self.repaint_status();
        self.macro_fail();
    }

    /// 選択(矩形を含む)がかかる各論理行の行末にカーソルを置く
    pub(crate) fn cursors_at_line_ends(&mut self) {
        match self.editor.cursors_at_line_ends() {
            CursorChange::TooMany => {
                self.notify_cursor_limit();
                self.macro_fail();
            }
            CursorChange::Placed | CursorChange::Removed => self.show_added_cursors(),
        }
    }

    /// カーソル構成を更新した後: 主カーソルが見える位置までスクロールして再描画する
    fn show_added_cursors(&mut self) {
        self.close_completion();
        self.status_notice = None;
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/nextmatch/tests.rs"]
mod tests;
