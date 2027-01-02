//! ブックマークコマンド(設定・解除、次へ・前へ、全解除、該当行マーク)と、開き直し時の引き継ぎ。
//! マークのデータ構造と編集に応じた追従は `core`、行番号欄での描画は `view`。
//! 本文を変更しないため、ビューモード中・読み込み中・すべて置換中でも利用できる。

use std::sync::atomic::{AtomicBool, AtomicUsize};

use reppuu_core::Bookmarks;
use reppuu_search::matching_lines;
use reppuu_view::strings;

use crate::app::Win;
use crate::bg::FIND_UI_BUDGET;
use crate::jump_history_ui::{LineStep, line_step};
use crate::search_ui::find_error_notice;

/// 行 `line` から見た次(`forward`)または前のブックマーク。`wrap` が真なら見つからないとき反対側へ折り返す
pub(crate) fn bookmark_target(
    marks: &Bookmarks,
    line: usize,
    forward: bool,
    wrap: bool,
) -> LineStep {
    let (found, edge) = if forward {
        (marks.next_after(line), marks.first())
    } else {
        (marks.prev_before(line), marks.last())
    };
    line_step(found, edge, wrap)
}

/// 引き継ぐブックマーク: 現在のマーク `current` と、未適用の引き継ぎ要求 `pending` の和集合
fn carry_union(current: &Bookmarks, pending: Option<Bookmarks>) -> Bookmarks {
    let mut marks = current.clone();
    if let Some(pending) = pending {
        marks.union(&pending);
    }
    marks
}

/// 読込完了した文書(行数 `lines`)に適用するマーク: `pending` の最終行以降を切り捨て、現在のマーク `current` と統合する
fn settle_carried(mut pending: Bookmarks, lines: usize, current: &Bookmarks) -> Bookmarks {
    pending.truncate_lines(lines);
    pending.union(current);
    pending
}

/// 一致行(昇順)をマークに追加する(既存マークは保持)。一致行数を返す
fn add_matching_lines(marks: &mut Bookmarks, lines: Vec<usize>) -> usize {
    let count = lines.len();
    marks.union(&Bookmarks::from_lines(lines));
    count
}

impl Win {
    /// キャレット行のブックマークを設定・解除する
    pub(crate) fn bookmark_toggle(&mut self) {
        let line = self.editor.doc.buffer.line_of(self.editor.caret());
        self.editor.bookmarks_mut().toggle(line);
        if let Some(geo) = self.geometry()
            && let Some(r) = self.lines_rect(&geo, line, Some(line))
        {
            self.paint(&[r]);
        }
        self.refresh_bookmark_list();
    }

    /// 次(`forward`)または前のブックマークの行頭へ移動する。選択は解除し、見える位置までスクロールする。
    /// 見つからない場合は検索の「先頭(末尾)から再検索する」設定に従って折り返す。
    /// 折り返さない・マークがない場合はステータスバーに通知して警告音を鳴らす
    pub(crate) fn bookmark_move(&mut self, forward: bool) {
        let line = self.editor.doc.buffer.line_of(self.editor.caret());
        let step = bookmark_target(self.editor.bookmarks(), line, forward, self.search.wrap);
        let (target, wrapped) = match step {
            LineStep::Found(t) => (t, false),
            LineStep::Wrapped(t) => (t, true),
            LineStep::NotFound => {
                self.status_notice = Some(strings::bookmark_not_found(forward).to_string());
                self.message_box.beep();
                self.repaint_status();
                return;
            }
        };
        self.move_to_line_head(target, wrapped, forward);
    }

    /// すべてのブックマークを解除する
    pub(crate) fn bookmark_clear(&mut self) {
        if self.editor.bookmarks().is_empty() {
            return;
        }
        self.editor.bookmarks_mut().clear();
        self.paint_all();
        self.refresh_bookmark_list();
    }

    /// 該当行マーク: 現在の検索語に一致する全行にブックマークを付ける(既存マークは保持)。
    /// 対象は文書全体。本文が `FIND_UI_BUDGET` 以下なら同期実行し、超える場合はバックグラウンドで走査する。
    /// 空の検索語や正規表現エラーは検索と同じ通知を出す。
    /// すべて置換・大量の矩形操作などのバックグラウンド処理中は開始しない。
    /// 読み込み中は、その時点までに読めた範囲を対象とする
    pub(crate) fn mark_matching_lines(&mut self) {
        if self.editor.is_busy() {
            return;
        }
        self.collapse_to_primary_cursor();
        self.remember_search_query();
        let library = self.regex_library_for(self.search.opts.regex);
        let matcher = match self
            .search
            .matcher_with(self.editor.doc.buffer.eol_mode(), library.as_ref())
        {
            Ok(m) => m,
            Err(e) => {
                self.notices.push(find_error_notice(e));
                self.macro_fail();
                return;
            }
        };
        if self.editor.doc.buffer.len_bytes() > FIND_UI_BUDGET {
            self.start_mark_lines_bg(matcher);
            return;
        }
        // 実行中のバックグラウンド検索があれば中止する
        self.abort_background();
        let lines = matching_lines(
            &self.editor.doc.buffer,
            &matcher,
            self.search.window,
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        );
        if let Some(lines) = lines {
            self.apply_marked_lines(lines);
        }
    }

    /// 一致行(昇順)にブックマークを付け、ステータスバーに通知する。0 件なら警告音を鳴らす
    pub(crate) fn apply_marked_lines(&mut self, lines: Vec<usize>) {
        let count = add_matching_lines(self.editor.bookmarks_mut(), lines);
        self.finish_marked_lines(count);
    }

    /// マーク付与後のステータスバー通知と再描画
    fn finish_marked_lines(&mut self, count: usize) {
        if count == 0 {
            self.status_notice = Some(strings::no_matching_lines().to_string());
            self.message_box.beep();
            self.repaint_status();
            return;
        }
        self.status_notice = Some(strings::bookmarked(count));
        self.paint_all();
        self.refresh_bookmark_list();
    }

    /// 開き直し時に引き継ぐマーク: 現在のマークと未適用の引き継ぎ要求の和集合
    pub(crate) fn bookmarks_to_carry(&mut self) -> Bookmarks {
        carry_union(self.editor.bookmarks(), self.carried_bookmarks.take())
    }

    /// 開き直し後に前のブックマークを引き継ぐ要求を保持する(読込完了時に適用)。
    /// 読み込みが開始されていない場合(ファイル不在など)は保持しない
    pub(crate) fn carry_bookmarks(&mut self, marks: Bookmarks) {
        if !marks.is_empty() && !self.loader_idle() {
            self.carried_bookmarks = Some(marks);
        }
    }

    /// 保持していたブックマークを現在の文書に適用する(最終行以降を切り捨て、既存マークと統合)。
    /// 適用したら true(再描画が必要)
    pub(crate) fn apply_carried_bookmarks(&mut self) -> bool {
        let Some(pending) = self.carried_bookmarks.take() else {
            return false;
        };
        let marks = settle_carried(
            pending,
            self.editor.doc.buffer.len_lines(),
            self.editor.bookmarks(),
        );
        let any = !marks.is_empty();
        self.editor.set_bookmarks(marks);
        any
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/bookmark_ui/tests.rs"]
mod tests;
