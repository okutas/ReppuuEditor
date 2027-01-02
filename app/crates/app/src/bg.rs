//! バックグラウンド検索とすべて置換。読み込み・保存と同じく、スレッド + 中止フラグ(`AtomicBool`) +
//! `UserEvent` で UI スレッドを起こす。同時実行は 1 つのみで、新しく開始する際は前の検索を中止する。
//!
//! 古くなった結果は破棄する: 検索と該当行マークの走査は、本文が変更されたら中止する(位置の補正はしない)。
//! すべて置換は実行中は編集不可(`Editor::set_busy`)のため結果は古くならないが、文書を切り替えるとき
//! (新規・開く・閉じる)は結果を適用せずに中止する。

use std::ops::{ControlFlow, Range};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use reppuu_core::{BigDone, BigOp, BulkBuilder, BulkEdit, CursorSnapshot, EolKind, TextBuffer};
use reppuu_search::{
    Direction, FindJob, Matcher, Replacement, Step, WindowConfig, for_each_iterative,
    for_each_match, matching_lines,
};
use reppuu_view::strings;

use crate::app::{UserEvent, Win};
use crate::bracket::{BracketJob, BracketStep};
use crate::nextmatch::{NextMatchJob, NextMatchStep};
use crate::tablejob::{TableAfter, TableDone, TableJob, run_table_job};

/// 次を検索で、UI スレッド上で先に調べる量(バイト)。見つからなければバックグラウンドへ回す
pub(crate) const FIND_UI_BUDGET: usize = 4 * 1024 * 1024;
/// バックグラウンドスレッドが 1 回に調べる量(バイト。中止フラグの確認間隔)
const FIND_BG_BUDGET: usize = 16 * 1024 * 1024;
/// 「置換中 N 件」を更新する間隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// 置換対象(4 種)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceTarget {
    /// 一致箇所を置換後文字列に置き換える
    Selection,
    /// 一致箇所の前に置換後文字列を挿入する
    InsertBefore,
    /// 一致箇所の後に挿入する
    InsertAfter,
    /// 一致を含む行を改行ごと削除する
    DeleteLine,
}

impl ReplaceTarget {
    /// ラジオボタンの番号(選択文字・選択始点挿入・選択終点追加・行削除)から変換
    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::InsertBefore,
            2 => Self::InsertAfter,
            3 => Self::DeleteLine,
            _ => Self::Selection,
        }
    }
}

/// 位置 `pos` を含む行の改行を含む範囲(最終行で改行がなければ内容のみ)
pub(crate) fn line_range(buf: &TextBuffer, pos: usize) -> Range<usize> {
    let line = buf.line_of(pos);
    let start = buf.line_start(line);
    let end = if line + 1 < buf.len_lines() {
        buf.line_start(line + 1)
    } else {
        buf.len_bytes()
    };
    start..end
}

/// 一致 `m` を、置換対象に従って「置換前の本文での範囲 → 挿入文字列」に変換する。
/// 行削除では同じ行を二重に削除しない(`line_floor` は削除済み行の終端)。置換対象外の一致は None
pub(crate) fn piece_for<'a>(
    target: ReplaceTarget,
    buf: &TextBuffer,
    m: &Range<usize>,
    expanded: &'a str,
    line_floor: &mut usize,
) -> Option<(Range<usize>, &'a str)> {
    Some(match target {
        ReplaceTarget::Selection => (m.clone(), expanded),
        ReplaceTarget::InsertBefore => (m.start..m.start, expanded),
        ReplaceTarget::InsertAfter => (m.end..m.end, expanded),
        ReplaceTarget::DeleteLine => {
            if m.start < *line_floor {
                return None;
            }
            let r = line_range(buf, m.start);
            if r.is_empty() {
                return None;
            }
            *line_floor = r.end;
            (r, "")
        }
    })
}

/// すべて置換を「置換の繰返し」で実行するか: パネルのチェックがオン、正規表現、かつ置換対象が選択文字のとき
/// (挿入・追加は一致文字を残し、行削除は行ごと消すため、再検索しても結果が変わらない)
pub(crate) fn iterative_applies(checked: bool, regex: bool, target: ReplaceTarget) -> bool {
    checked && regex && target == ReplaceTarget::Selection
}

/// すべて置換のパラメータ(バックグラウンドスレッドへ渡す)
pub(crate) struct ReplaceParams {
    pub matcher: Arc<Matcher>,
    pub replacement: Replacement,
    pub eol: EolKind,
    /// 置換する範囲(選択範囲、またはファイル全体)
    pub range: Range<usize>,
    pub target: ReplaceTarget,
    /// 超長い行の探索ウィンドウと重なり幅
    pub window: WindowConfig,
    /// 置換後の本文で再検索して置換する(`iterative_applies` が真のとき)
    pub iterative: bool,
}

/// すべて置換の結果
pub(crate) struct ReplaceDone {
    /// 置換件数
    pub count: usize,
    /// 置換後の本文(0 件なら None)
    pub new_buffer: Option<TextBuffer>,
    /// Undo 用記録
    pub bulk: Option<BulkEdit>,
    /// 最後に置換した箇所の直後(置換後の本文上の位置)
    pub after: usize,
    pub error: Option<String>,
}

/// Undo 記録が上限を超えるため確認待ちになっているすべて置換の結果
pub(crate) struct PendingBulk {
    pub new_buffer: TextBuffer,
    pub after: usize,
    pub count: usize,
    pub auto_close: bool,
}

/// すべて置換: `buf`(スナップショット)の対象範囲の一致を順に求め、置換列・Undo 記録・置換後本文を生成する。
/// `cancel` が立ったら、それまでに見つけた分で作成して返す
pub(crate) fn run_replace(
    buf: &TextBuffer,
    p: &ReplaceParams,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> ReplaceDone {
    let mut builder = BulkBuilder::new();
    let (mut count, mut prev_end, mut line_floor) = (0usize, 0usize, 0usize);
    let (mut shift, mut after) = (0isize, 0usize);
    let mut expanded = String::new();
    let want_groups = p.replacement.uses_groups();
    // 置換箇所(置換前の本文での範囲 → 挿入文字列)を 1 件積む
    let mut add = |range: Range<usize>, ins: &str| {
        // 重ならず位置順であること(行削除や前後への挿入で直前の置換と重なる一致はスキップ)
        if range.start < prev_end {
            return;
        }
        builder.push(range.clone(), &buf.slice(range.clone()), ins);
        prev_end = range.end;
        shift += ins.len() as isize - range.len() as isize;
        after = range.end.saturating_add_signed(shift);
        count += 1;
        progress.store(count, Ordering::Relaxed);
    };
    // 中止された場合も、それまでに見つけた分で後続処理を行う
    if p.iterative {
        // 置換後の本文で再検索する(置換対象は選択文字のみ)
        let _ = for_each_iterative(
            buf,
            &p.matcher,
            p.range.clone(),
            p.window,
            &p.replacement,
            p.eol,
            cancel,
            |range, ins| {
                add(range, ins);
                ControlFlow::Continue(())
            },
        );
    } else {
        let _ = for_each_match(
            buf,
            &p.matcher,
            p.range.clone(),
            p.window,
            want_groups,
            cancel,
            |m| {
                expanded.clear();
                p.replacement
                    .expand(&p.matcher, m, buf, p.eol, &mut expanded);
                if let Some((range, ins)) =
                    piece_for(p.target, buf, &m.range, &expanded, &mut line_floor)
                {
                    add(range, ins);
                }
                ControlFlow::Continue(())
            },
        );
    }
    let bulk = builder.finish();
    if count == 0 {
        return ReplaceDone {
            count,
            new_buffer: None,
            bulk: None,
            after: 0,
            error: None,
        };
    }
    let Some(bulk) = bulk else {
        return ReplaceDone {
            count,
            new_buffer: None,
            bulk: None,
            after,
            error: Some(reppuu_view::strings::replace_too_large().to_string()),
        };
    };
    let new_buffer = buf.replaced(bulk.forward_pieces());
    ReplaceDone {
        count,
        new_buffer: Some(new_buffer),
        bulk: Some(bulk),
        after,
        error: None,
    }
}

/// 検索の目的(結果到着時の後続処理が変わる)
pub(crate) enum FindPurpose {
    /// 通常の次/前検索。パネルのボタン起点なら `from_panel`
    Normal { from_panel: bool },
    /// 置換(1 件ずつ)の 1 回目の検索。一致を置換して 2 回目を開始する
    ReplaceFirst {
        matcher: Arc<Matcher>,
        repl: Replacement,
    },
    /// 置換(1 件ずつ)の 2 回目の検索。見つかれば選択し、なければ「最後まで置換しました。」
    ReplaceNext,
    /// インクリメンタルサーチ。`serial` は探索世代(古い結果を破棄する目印)
    ISearch { serial: u64 },
}

pub(crate) enum BgKind {
    Find {
        dir: Direction,
        purpose: FindPurpose,
    },
    Replace,
    /// 行数の多い矩形・字下げ操作(`big.rs`)。結果到着時の後続処理のため操作種別を保持する
    Big(BigOp),
    /// 該当行マークの一致行走査(`bookmark_ui.rs`)。途中結果は使用しない
    MarkLines,
    /// 対括弧検索の続き(`bracket.rs`)。`land` は発見した括弧位置からキャレット配置位置までのオフセット
    Bracket {
        land: usize,
    },
    /// 同じ文字を次も選択の探索の続き(`nextmatch.rs`)。`cursors` は開始時のカーソル一覧
    NextMatch {
        cursors: CursorSnapshot,
    },
    /// 表の列操作と、大きい範囲の値削除・貼り付け(`tablejob.rs`)。結果到着時の後続処理(再選択と列幅)を保持する
    Table(TableAfter),
    /// 単語補完の候補収集(`complete_ui.rs`)。`start` はカーソル左の単語先頭、`caret` は開始時のキャレット位置
    Words {
        start: usize,
        caret: usize,
    },
}

pub(crate) enum BgResult {
    Find(Step),
    Bracket(BracketStep),
    NextMatch(NextMatchStep),
    Replace(Box<ReplaceDone>),
    Big(Box<BigDone>),
    Table(Box<TableDone>),
    /// 一致した行(昇順)。中止時は None
    MarkLines(Option<Vec<usize>>),
    /// 単語補完の候補(コード順)。中止時は None
    Words(Option<Vec<String>>),
}

/// バックグラウンドジョブがインクリメンタルサーチかどうか
pub(crate) fn is_isearch_job(job: Option<&BgJob>) -> bool {
    matches!(
        job,
        Some(BgJob {
            kind: BgKind::Find {
                purpose: FindPurpose::ISearch { .. },
                ..
            },
            ..
        })
    )
}

/// バックグラウンドで実行中のジョブ
pub(crate) struct BgJob {
    /// 開始時の本文世代(検索結果が古くなっていないかの確認用)
    pub generation: u64,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<AtomicUsize>,
    pub kind: BgKind,
    pub rx: Receiver<BgResult>,
    /// 中止要求済み(すべて置換はそこまでの結果が返ってくる)
    pub canceling: bool,
}

impl Win {
    /// 本文が変更された。世代を進め、バックグラウンド検索・該当行マーク走査を中止する(位置は補正しない)
    pub(crate) fn on_text_changed(&mut self) {
        self.generation += 1;
        // タグ検索・差分計算は、本文が変更されたら結果を使用しない
        self.stop_tag_job();
        self.cancel_diff_for_edit();
        if matches!(
            self.bg,
            Some(BgJob {
                kind: BgKind::Find { .. }
                    | BgKind::MarkLines
                    | BgKind::Bracket { .. }
                    | BgKind::NextMatch { .. },
                ..
            })
        ) {
            self.abort_background();
        }
    }

    /// バックグラウンドジョブを結果を適用せずに中止する(文書切り替え時・本文変更時)
    pub(crate) fn abort_background(&mut self) {
        if let Some(job) = self.bg.take() {
            job.cancel.store(true, Ordering::Release);
            if matches!(
                job.kind,
                BgKind::Replace | BgKind::Big(_) | BgKind::Table(_)
            ) {
                self.editor.set_busy(false);
            }
        }
        // 確認待ちの大量操作・表書き換えの結果も破棄する
        let big = self.pending_big.take().is_some();
        let table = self.pending_table.take().is_some();
        if big || table {
            self.editor.set_busy(false);
        }
        self.bg_status = None;
        self.bg_tick = None;
    }

    /// 実行中のバックグラウンドジョブがインクリメンタルサーチなら、結果を適用せずに中止する。
    /// 他のジョブ(該当行マーク・すべて置換など)は止めない
    pub(crate) fn abort_isearch_background(&mut self) {
        if is_isearch_job(self.bg.as_ref()) {
            self.abort_background();
        }
    }

    /// Esc: バックグラウンドジョブを中止する。対象があれば true。
    /// 検索・該当行マークは結果を破棄する(何も表示しない)。すべて置換はそれまでに見つけた分の結果を受け取って適用する
    pub(crate) fn request_cancel_background(&mut self) -> bool {
        let Some(job) = &mut self.bg else {
            return false;
        };
        job.cancel.store(true, Ordering::Release);
        match job.kind {
            BgKind::Find { .. }
            | BgKind::MarkLines
            | BgKind::Bracket { .. }
            | BgKind::NextMatch { .. }
            | BgKind::Words { .. } => {
                self.bg = None;
                self.bg_status = None;
                self.bg_tick = None;
                self.repaint_status();
            }
            BgKind::Replace => job.canceling = true,
            // 大量の矩形・字下げと表書き換えは途中結果を利用できない(1 回の編集として適用する)ため破棄する
            BgKind::Big(_) | BgKind::Table(_) => {
                self.bg = None;
                self.bg_status = None;
                self.bg_tick = None;
                self.editor.set_busy(false);
                self.repaint_status();
            }
        }
        true
    }

    pub(crate) fn spawn_bg(
        &mut self,
        name: &str,
        work: impl FnOnce() -> BgResult + Send + 'static,
    ) -> Receiver<BgResult> {
        let (tx, rx) = channel();
        let (proxy, key) = (self.proxy.clone(), self.key);
        let _ = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let result = work();
                let _ = tx.send(result);
                let _ = proxy.send_event(UserEvent::Background(key));
            });
        rx
    }

    /// 次を検索の続きをバックグラウンドで実行する(UI スレッドで完了しなかったとき)。ステータスバーに「検索中」を表示する
    pub(crate) fn start_find_bg(&mut self, mut job: FindJob, dir: Direction, purpose: FindPurpose) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let rx = self.spawn_bg("find", move || {
            loop {
                match job.run(&snapshot, FIND_BG_BUDGET, &flag) {
                    Step::Pending => continue,
                    step => break BgResult::Find(step),
                }
            }
        });
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress: Arc::new(AtomicUsize::new(0)),
            kind: BgKind::Find { dir, purpose },
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::searching().to_string());
        self.repaint_status();
    }

    /// 対括弧検索の続きをバックグラウンドで実行する(UI スレッドで完了しなかったとき)。ステータスバーに「対括弧を探しています...」を表示する
    pub(crate) fn start_bracket_bg(&mut self, mut job: BracketJob) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let land = job.land();
        let rx = self.spawn_bg("bracket", move || {
            BgResult::Bracket(job.run(&snapshot, usize::MAX, &flag))
        });
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress: Arc::new(AtomicUsize::new(0)),
            kind: BgKind::Bracket { land },
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::bracket_searching().to_string());
        self.repaint_status();
    }

    /// 同じ文字を次も選択の探索の続きをバックグラウンドで実行する(UI スレッドで完了しなかったとき)。
    /// ステータスバーには次を検索と同じ通知を表示する
    pub(crate) fn start_next_match_bg(&mut self, mut job: NextMatchJob) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let rx = self.spawn_bg("next-match", move || {
            loop {
                match job.run(&snapshot, FIND_BG_BUDGET, &flag) {
                    NextMatchStep::Pending => continue,
                    step => break BgResult::NextMatch(step),
                }
            }
        });
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress: Arc::new(AtomicUsize::new(0)),
            kind: BgKind::NextMatch {
                cursors: self.editor.cursor_snapshot(),
            },
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::searching().to_string());
        self.repaint_status();
    }

    /// 該当行マークの一致行走査をバックグラウンドで開始する(本文を変更しないため編集は可能)。
    /// ステータスバーに「該当行マーク中 N 行」を表示する
    pub(crate) fn start_mark_lines_bg(&mut self, matcher: Arc<Matcher>) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let window = self.search.window;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (cancel.clone(), progress.clone());
        let rx = self.spawn_bg("mark-lines", move || {
            BgResult::MarkLines(matching_lines(&snapshot, &matcher, window, &flag, &count))
        });
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress,
            kind: BgKind::MarkLines,
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::bookmarking(0));
        self.bg_tick = Some(Instant::now() + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// すべて置換をバックグラウンドで開始する。実行中は編集不可。ステータスバーに「置換中 N 件」を表示する
    pub(crate) fn start_replace_bg(&mut self, params: ReplaceParams) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (cancel.clone(), progress.clone());
        let rx = self.spawn_bg("replace", move || {
            BgResult::Replace(Box::new(run_replace(&snapshot, &params, &flag, &count)))
        });
        self.editor.set_busy(true);
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress,
            kind: BgKind::Replace,
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::replacing(0));
        self.bg_tick = Some(Instant::now() + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// 表の書き換えをバックグラウンドで開始する。実行中は編集不可。ステータスバーに「表を書き換え中 N 行」を表示する
    pub(crate) fn start_table_bg(&mut self, job: TableJob, after: TableAfter) {
        self.abort_background();
        let snapshot = self.editor.doc.buffer.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (cancel.clone(), progress.clone());
        let rx = self.spawn_bg("table", move || {
            BgResult::Table(Box::new(run_table_job(&snapshot, &job, &flag, &count)))
        });
        self.editor.set_busy(true);
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress,
            kind: BgKind::Table(after),
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::table_editing(0));
        self.bg_tick = Some(Instant::now() + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// バックグラウンドで表の書き換えを実行中か
    pub(crate) fn table_job_running(&self) -> bool {
        matches!(
            self.bg,
            Some(BgJob {
                kind: BgKind::Table(_),
                ..
            })
        )
    }

    /// バックグラウンドスレッドからの通知: 結果が届いていれば反映する(古い結果は破棄する)
    /// (結果反映後、待機中のキーマクロを再開する)
    pub(crate) fn pump_background(&mut self) {
        self.pump_background_result();
        self.pump_tags();
        self.macro_resume();
    }

    /// `pump_background` のうち、結果を受け取って反映する処理
    fn pump_background_result(&mut self) {
        // 選択文字数をバックグラウンドで集計中なら、その結果も受け取る(同じ通知で起床される)
        self.pump_selection_count();
        let Some(job) = &self.bg else { return };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.abort_background();
                self.repaint_status();
                self.macro_fail();
                return;
            }
        };
        let Some(job) = self.bg.take() else { return };
        self.bg_status = None;
        self.bg_tick = None;
        // 結果を適用できない場合(文書切り替え・中止)は、待機中のキーマクロを停止する
        match (job.kind, result) {
            (BgKind::Find { dir, purpose }, BgResult::Find(step)) => {
                if job.generation == self.generation {
                    self.on_find_step(step, dir, purpose);
                } else {
                    self.repaint_status();
                    self.macro_fail();
                }
            }
            (BgKind::Bracket { land }, BgResult::Bracket(step)) => {
                if job.generation == self.generation {
                    self.on_bracket_step(step, land);
                } else {
                    self.repaint_status();
                    self.macro_fail();
                }
            }
            (BgKind::NextMatch { cursors }, BgResult::NextMatch(step)) => {
                if self.next_match_is_current(job.generation, &cursors) {
                    self.on_next_match_step(step);
                } else {
                    self.repaint_status();
                    self.macro_fail();
                }
            }
            (BgKind::Replace, BgResult::Replace(done)) => {
                self.finish_replace_all(*done, job.canceling);
            }
            (BgKind::Big(op), BgResult::Big(done)) => self.finish_big(op, *done),
            (BgKind::Table(after), BgResult::Table(done)) => self.finish_table(*done, after),
            (BgKind::MarkLines, BgResult::MarkLines(Some(lines)))
                if job.generation == self.generation =>
            {
                self.apply_marked_lines(lines);
            }
            // 候補到着時、本文もキャレットも変化していなければポップアップを表示する(変化していたら取りやめる)
            (BgKind::Words { start, caret }, BgResult::Words(Some(words))) => {
                self.repaint_status();
                if job.generation == self.generation && self.editor.caret() == caret {
                    self.show_completion(words, start, caret);
                }
            }
            _ => {
                self.repaint_status();
                self.macro_fail();
            }
        }
    }

    /// 「置換中 N 件」「該当行マーク中 N 行」「表を書き換え中 N 行」を更新する
    pub(crate) fn bg_progress_tick(&mut self, now: Instant) {
        let Some(due) = self.bg_tick else { return };
        if now < due {
            return;
        }
        let Some(job) = &self.bg else {
            self.bg_tick = None;
            return;
        };
        let n = job.progress.load(Ordering::Relaxed);
        let text = match job.kind {
            BgKind::Replace => strings::replacing(n),
            BgKind::MarkLines => strings::bookmarking(n),
            BgKind::Table(_) => strings::table_editing(n),
            _ => {
                self.bg_tick = None;
                return;
            }
        };
        self.bg_status = Some(text);
        self.bg_tick = Some(now + PROGRESS_INTERVAL);
        self.repaint_status();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/bg/tests.rs"]
mod tests;
