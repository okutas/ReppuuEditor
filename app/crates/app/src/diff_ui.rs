//! DIFF 差分表示: 差分計算(バックグラウンドスレッド。検索・置換等のジョブとは別枠)、結果のマークへの反映、
//! 次の差分へ・前の差分へ・全解除。
//!
//! 差分計算は `Win` ごとに 1 つ保持し、新規開始時は前の処理を中止する。進捗は専用欄(`diff_status`)に持つ。
//! 本文編集時(`on_text_changed`)は結果を破棄して通知し、文書差し替え時や Esc では黙って中止する
//! (中止時は既存マークを維持)。マークの保持と編集時の挙動は `core`、描画は `view` が担当する。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use reppuu_config::{DiffSettings, Id, tr, trf};
use reppuu_core::{
    DiffMarks, DiffOptions, DiffResult, EolMode, OpenMode, TextBuffer, TextRead, char_col_at,
    compare_from, diff_buffers, read_text_file_eol,
};
use reppuu_platform::{CompareDialogSpec, CompareDialogValues, DiffDialogSpec, DiffDialogValues};
use reppuu_view::strings;

use crate::app::{HubRequest, UserEvent, Win, WinKey};
use crate::edit::Notice;
use crate::jump_history_ui::{LineStep, line_step};
use crate::manual::{self, HelpDialog};
use crate::recent::RestoreTarget;
use crate::winlist::WinInfo;

/// 進捗表示を更新する間隔(開始からこの時間を過ぎたら表示する)
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// 比較対象の本文
pub(crate) enum DiffSource {
    /// 開いている文書の現時点の本文コピー
    Buffer(TextBuffer),
    /// ディスク上のファイル(絶対パス。バックグラウンドスレッドで読み込む)
    File(PathBuf),
}

/// 相手を決められなかった理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffFailure {
    /// 相手のウィンドウが無い
    NoTarget,
    /// 相手が読み込み中
    Loading,
}

/// 裏の処理が返すもの
pub(crate) enum DiffDone {
    Finished(DiffResult),
    /// ファイル内容比較の結果: 最初に違う所(編集中の本文での位置, 相手の本文での位置)。違いが無ければ None
    Compared(Option<(usize, usize)>),
    Canceled,
    /// 相手のファイルを読めない
    NotFound {
        path: PathBuf,
        reason: String,
    },
    /// 相手のファイルが文字でない
    Binary,
}

/// 実行中の差分計算・内容比較ジョブ
pub(crate) struct DiffJob {
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    rx: Receiver<DiffDone>,
    /// 開始時の本文世代(編集されたら結果を破棄する)
    generation: u64,
    kind: DiffJobKind,
}

/// 実行中のジョブの種類
enum DiffJobKind {
    /// DIFF 差分表示
    Diff(DiffSettings),
    /// ファイル内容比較。相手ウィンドウ、スナップショット取得時の相手本文世代、左右表示フラグ
    Compare {
        target: WinKey,
        other_generation: u64,
        side_by_side: bool,
    },
}

/// ファイル内容比較の比較対象としてハブが取得したスナップショット
pub(crate) struct CompareOther {
    /// 相手文書の本文コピー
    pub buffer: TextBuffer,
    /// 相手のキャレット位置(バイト)
    pub caret: usize,
    /// スナップショット取得時の相手本文世代
    pub generation: u64,
}

/// 行 `line` から見て、次(`forward`)か前の差分の塊の頭。`wrap` なら、見つからないとき端へ回る
pub(crate) fn diff_target(marks: &DiffMarks, line: usize, forward: bool, wrap: bool) -> LineStep {
    let (found, edge) = if forward {
        (
            marks.head_after(line),
            marks.as_slice().first().map(|r| r.first),
        )
    } else {
        (marks.head_before(line), marks.head_before(usize::MAX))
    };
    line_step(found, edge, wrap)
}

/// 本文 `buf` のバイト位置 `pos` を、キャレットの移動先の行・桁(行は 0 から、桁は行頭からの文字の数)にする
pub(crate) fn caret_target(buf: &TextBuffer, pos: usize) -> RestoreTarget {
    let line = buf.line_of(pos);
    RestoreTarget {
        line,
        col: char_col_at(buf, line, pos),
        top_line: None,
    }
}

/// ダイアログの一覧の 1 行「番号 名前」(番号は 1 から。名前はウィンドウ一覧と同じ書き方で、`&` は付けない)
fn candidate_line(number: usize, info: &WinInfo) -> String {
    format!("{number} {}{}", info.modified_mark(), info.full_name())
}

/// 入力欄の文字をパスにする。相対のパスは `base` から見る(`base` が無ければそのまま)
fn resolve_path(text: &str, base: Option<PathBuf>) -> PathBuf {
    let path = PathBuf::from(text);
    match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => path,
    }
}

impl Win {
    /// 両ダイアログ上部の読み取り専用欄に表示する編集中のファイルフルパス(無題は「(無題)」)
    fn edit_path_text(&self) -> String {
        self.doc_path().map_or_else(
            || strings::untitled().to_string(),
            |p| p.display().to_string(),
        )
    }

    /// ファイル内容比較ダイアログを表示し、選択ウィンドウとの比較をハブへ要求する。「左右に表示」の状態は記憶する
    pub(crate) fn compare_dialog(&mut self) {
        if self.editor.doc.is_loading() {
            return;
        }
        let candidates = self.diff_candidates();
        if candidates.is_empty() {
            self.diff_failed(DiffFailure::NoTarget);
            return;
        }
        let spec = CompareDialogSpec {
            title: tr(Id::CompareDlgTitle).to_string(),
            edit_path: self.edit_path_text(),
            label: tr(Id::CompareDlgLabel).to_string(),
            side_by_side_label: tr(Id::CompareDlgSide).to_string(),
            items: candidates.iter().map(|(_, line)| line.clone()).collect(),
            ok_text: tr(Id::DialogOk).to_string(),
            cancel_text: tr(Id::DialogCancel).to_string(),
            values: CompareDialogValues {
                selected: 0,
                side_by_side: self.search.diff.side_by_side,
            },
        };
        let answer = manual::with_dialog(HelpDialog::Compare, || {
            self.dlg_compare.show_compare(self.owner(), &spec)
        });
        let values = match answer {
            Ok(Some(values)) => values,
            Ok(None) => return,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                return;
            }
        };
        self.search.diff.side_by_side = values.side_by_side;
        self.note_diff_settings();
        match candidates.get(values.selected) {
            Some((target, _)) => self.requests.push(HubRequest::Compare {
                target: *target,
                side_by_side: values.side_by_side,
            }),
            None => self.diff_failed(DiffFailure::NoTarget),
        }
    }

    /// ダイアログの「他の編集中のファイル」に並べる、自分以外のウィンドウ(ウィンドウ一覧と同じ順)と、一覧の 1 行
    /// 「番号 名前」(番号は 1 から。名前はウィンドウ一覧と同じ書き方で、`&` は付けない)
    fn diff_candidates(&self) -> Vec<(WinKey, String)> {
        self.windows
            .iter()
            .filter(|info| info.key != self.key)
            .enumerate()
            .map(|(i, info)| (info.key, candidate_line(i + 1, info)))
            .collect()
    }

    /// 相対パスは編集中のファイルのフォルダ基準で解決する(無題ならカレントディレクトリ)
    fn diff_file_path(&self, text: &str) -> PathBuf {
        let base = self.doc_folder().or_else(|| std::env::current_dir().ok());
        resolve_path(text, base)
    }

    /// DIFF 差分表示ダイアログを表示し、選択対象と比較する。選択内容は記憶する。
    /// 相手が見つからないときは通知し、入力値のまま再表示する(`retry`)
    pub(crate) fn diff_dialog(&mut self, retry: Option<DiffDialogValues>) {
        if self.editor.doc.is_loading() {
            return;
        }
        let candidates = self.diff_candidates();
        let saved = self.search.diff.clone();
        let values = retry.unwrap_or_else(|| DiffDialogValues {
            use_file: saved.use_file,
            file: saved.file.clone(),
            selected: 0,
            options: [
                saved.ignore_case,
                saved.ignore_space,
                saved.ignore_space_change,
                saved.ignore_blank_lines,
                saved.tab_space,
            ],
            edit_is_old: saved.edit_is_old,
            show_message: self.search.show_message,
            wrap: self.search.wrap,
            notify_none: saved.notify_none,
        });
        let spec = DiffDialogSpec {
            title: tr(Id::DiffDlgTitle).to_string(),
            edit_label: tr(Id::DiffDlgEditFile).to_string(),
            edit_path: self.edit_path_text(),
            compare_group: tr(Id::DiffDlgGroup).to_string(),
            file_radio: tr(Id::DiffDlgExternal).to_string(),
            browse: tr(Id::DiffDlgBrowse).to_string(),
            open_radio: tr(Id::DiffDlgOpen).to_string(),
            items: candidates.iter().map(|(_, line)| line.clone()).collect(),
            option_labels: [
                tr(Id::DiffDlgCase).to_string(),
                tr(Id::DiffDlgSpace).to_string(),
                tr(Id::DiffDlgSpaceChange).to_string(),
                tr(Id::DiffDlgBlankLines).to_string(),
                tr(Id::DiffDlgTab).to_string(),
            ],
            side_group: tr(Id::DiffDlgSide).to_string(),
            new_file: tr(Id::DiffDlgNew).to_string(),
            old_file: tr(Id::DiffDlgOld).to_string(),
            jump_group: tr(Id::DiffDlgJump).to_string(),
            show_message: tr(Id::DiffDlgShowMessage).to_string(),
            wrap: tr(Id::DiffDlgWrap).to_string(),
            notify_none: tr(Id::DiffDlgNotifyNone).to_string(),
            ok_text: tr(Id::DialogOk).to_string(),
            cancel_text: tr(Id::DialogCancel).to_string(),
            browse_title: tr(Id::DiffDlgBrowseTitle).to_string(),
            browse_filter: strings::filter_all().to_string(),
            browse_folder: self.doc_folder(),
            values,
        };
        let answer = manual::with_dialog(HelpDialog::Diff, || {
            self.dlg_diff.show_diff(self.owner(), &spec)
        });
        let values = match answer {
            Ok(Some(values)) => values,
            Ok(None) => return,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                return;
            }
        };
        // 選んだ値は覚える(「見つからないときにメッセージを表示」「先頭(末尾)から再検索する」は検索の項目そのもの)
        let settings = DiffSettings {
            ignore_case: values.options[0],
            ignore_space: values.options[1],
            ignore_space_change: values.options[2],
            ignore_blank_lines: values.options[3],
            tab_space: values.options[4],
            edit_is_old: values.edit_is_old,
            notify_none: values.notify_none,
            use_file: values.use_file,
            file: values.file.clone(),
            side_by_side: saved.side_by_side,
        };
        self.search.diff = settings.clone();
        self.search.show_message = values.show_message;
        self.search.wrap = values.wrap;
        self.note_diff_settings();
        // 相手: 外部ファイル、または一覧で選んだウィンドウ
        if values.use_file {
            let text = values.file.trim();
            let path = self.diff_file_path(text);
            if text.is_empty() || !path.is_file() {
                self.push_notice(Notice::Message(tr(Id::DiffNotFound).to_string()));
                self.push_notice(Notice::DiffDialog(Some(values)));
                return;
            }
            self.start_diff(DiffSource::File(path), settings);
        } else if let Some((target, _)) = candidates.get(values.selected) {
            self.requests.push(HubRequest::Diff {
                target: *target,
                settings: Box::new(settings),
            });
        } else {
            self.push_notice(Notice::Message(tr(Id::DiffNotFound).to_string()));
            self.push_notice(Notice::DiffDialog(Some(values)));
        }
    }

    /// ダイアログ選択の変更を履歴(次回起動用)に記録する。他ウィンドウへの配信はハブが行う
    fn note_diff_settings(&mut self) {
        let s = self.search.diff.clone();
        let mut h = self.history.borrow_mut();
        if h.mine.diff.as_ref() != Some(&s) {
            h.mine.diff = Some(s);
            h.dirty = true;
        }
    }

    /// 比較対象を決定できなかったことを通知する
    pub(crate) fn diff_failed(&mut self, why: DiffFailure) {
        let text = match why {
            DiffFailure::NoTarget => tr(Id::DiffNotFound),
            DiffFailure::Loading => tr(Id::DiffLoading),
        };
        self.push_notice(Notice::Message(text.to_string()));
    }

    /// 差分計算を開始する(既存処理は中止)。編集中の本文は現時点のコピー、比較対象は `source`
    pub(crate) fn start_diff(&mut self, source: DiffSource, settings: DiffSettings) {
        self.cancel_diff();
        if self.editor.doc.is_loading() {
            self.diff_failed(DiffFailure::Loading);
            return;
        }
        let edit = self.editor.doc.buffer.clone();
        let opts = DiffOptions {
            ignore_case: settings.ignore_case,
            ignore_space: settings.ignore_space,
            ignore_space_change: settings.ignore_space_change,
            ignore_blank_lines: settings.ignore_blank_lines,
            // 今のタイプのタブ幅で広げる(桁そろえは使わない数え方)
            tab_metric: settings
                .tab_space
                .then(|| {
                    self.gfx
                        .as_ref()
                        .map(|g| Arc::new(g.columns.plain().clone()))
                })
                .flatten()
                .map(|c| c as Arc<dyn reppuu_core::ColumnMetric + Send + Sync>),
            ..DiffOptions::default()
        };
        // 相手のファイルは、設定の値で読む
        let eol_mode = self.prefs.eol_mode();
        self.spawn_diff_job(DiffJobKind::Diff(settings), move |cancel, progress| {
            run_diff(&edit, source, &opts, eol_mode, cancel, progress)
        });
    }

    /// ファイル内容比較を開始する(既存処理は中止)。編集中の本文コピー・キャレット位置と、ハブが取得した相手のスナップショットを比較する
    pub(crate) fn start_compare(
        &mut self,
        target: WinKey,
        other: CompareOther,
        side_by_side: bool,
    ) {
        self.cancel_diff();
        if self.editor.doc.is_loading() {
            self.diff_failed(DiffFailure::Loading);
            return;
        }
        let edit = self.editor.doc.buffer.clone();
        let caret = self.editor.caret();
        let kind = DiffJobKind::Compare {
            target,
            other_generation: other.generation,
            side_by_side,
        };
        self.spawn_diff_job(kind, move |cancel, progress| {
            match compare_from(&edit, caret, &other.buffer, other.caret, cancel, progress) {
                Ok(found) => DiffDone::Compared(found),
                Err(_) => DiffDone::Canceled,
            }
        });
    }

    /// バックグラウンドスレッドで `work` を実行し、進行中ジョブとして登録する(進捗は 100ms ごとに更新)
    fn spawn_diff_job(
        &mut self,
        kind: DiffJobKind,
        work: impl FnOnce(&AtomicBool, &AtomicUsize) -> DiffDone + Send + 'static,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (cancel.clone(), progress.clone());
        let (tx, rx) = channel();
        let (proxy, key) = (self.proxy.clone(), self.key);
        let spawned = std::thread::Builder::new()
            .name("diff".to_string())
            .spawn(move || {
                let done = work(&flag, &count);
                let _ = tx.send(done);
                let _ = proxy.send_event(UserEvent::Diff(key));
            });
        if spawned.is_err() {
            return;
        }
        self.diff_job = Some(DiffJob {
            cancel,
            progress,
            rx,
            generation: self.generation,
            kind,
        });
        self.diff_tick = Some(Instant::now() + PROGRESS_INTERVAL);
    }

    /// ハブから比較結果を受け取った際のキャレット移動: バイト位置 `pos` の行・桁へ移動する。
    /// 選択は解除し、移動履歴に記録し、表示範囲までスクロールする
    pub(crate) fn compare_move_caret(&mut self, pos: usize) {
        let target = caret_target(&self.editor.doc.buffer, pos);
        self.move_caret_for_open(target);
    }

    /// ステータスバーに通知を表示する(ハブから呼ばれる)
    pub(crate) fn diff_status_notice(&mut self, text: &str) {
        self.show_status_notice(text.to_string());
    }

    /// ファイル内容比較の「違いが見つかった・見つからなかった」のメッセージ
    pub(crate) fn compare_message(&mut self, found: bool) {
        let text = if found {
            tr(Id::CompareFound)
        } else {
            tr(Id::CompareNone)
        };
        self.push_notice(Notice::Message(text.to_string()));
    }

    /// 本文の世代(書き換えのたびに進む)
    pub(crate) fn text_generation(&self) -> u64 {
        self.generation
    }

    /// 実行中のジョブを、結果を反映せずに中止する(進捗文言も消去)。中止したら true
    fn drop_diff_job(&mut self) -> bool {
        self.diff_tick = None;
        let had_status = self.diff_status.take().is_some();
        if had_status {
            self.repaint_status();
        }
        match self.diff_job.take() {
            Some(job) => {
                job.cancel.store(true, Ordering::Release);
                true
            }
            None => false,
        }
    }

    /// 黙って止める(文書を替えるとき・新しく比べるとき・全解除)
    pub(crate) fn cancel_diff(&mut self) {
        self.drop_diff_job();
    }

    /// Esc: 止める。動いていれば true(印は前のまま)
    pub(crate) fn stop_diff(&mut self) -> bool {
        self.drop_diff_job()
    }

    /// 本文編集時: 実行中であれば結果を破棄して通知する(見つけた行が編集でずれるため)
    pub(crate) fn cancel_diff_for_edit(&mut self) {
        if self.drop_diff_job() {
            self.show_status_notice(tr(Id::DiffCanceledByEdit).to_string());
        }
    }

    /// 100ms ごとに、「比較中 N 行」の文を更新する
    pub(crate) fn diff_progress_tick(&mut self, now: Instant) {
        let Some(due) = self.diff_tick else { return };
        if now < due {
            return;
        }
        let Some(job) = &self.diff_job else {
            self.diff_tick = None;
            return;
        };
        let n = job.progress.load(Ordering::Relaxed);
        self.diff_status = Some(trf(Id::DiffProgress, &[&n.to_string()]));
        self.diff_tick = Some(now + PROGRESS_INTERVAL);
        self.repaint_status();
    }

    /// バックグラウンド処理からの通知を受け、結果があれば反映する
    pub(crate) fn pump_diff(&mut self) {
        let Some(job) = &self.diff_job else {
            return;
        };
        let done = match job.rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.drop_diff_job();
                return;
            }
        };
        let Some(job) = self.diff_job.take() else {
            return;
        };
        self.drop_diff_job();
        match done {
            DiffDone::Finished(result) if job.generation == self.generation => {
                if let DiffJobKind::Diff(settings) = &job.kind {
                    self.apply_diff_result(&result, settings);
                }
            }
            // 比較結果はハブが両ウィンドウへ反映する(相手の本文世代が変わっていればハブ側で破棄する)
            DiffDone::Compared(found) if job.generation == self.generation => {
                if let DiffJobKind::Compare {
                    target,
                    other_generation,
                    side_by_side,
                } = job.kind
                {
                    self.requests.push(HubRequest::CompareDone {
                        target,
                        found,
                        other_generation,
                        side_by_side,
                    });
                }
            }
            DiffDone::Finished(_) | DiffDone::Compared(_) | DiffDone::Canceled => {}
            DiffDone::NotFound { path, reason } => {
                let text = trf(
                    Id::DiffFileNotFound,
                    &[&path.display().to_string(), &reason],
                );
                self.push_notice(Notice::Message(text));
            }
            DiffDone::Binary => self.push_notice(Notice::Message(tr(Id::DiffBinary).to_string())),
        }
    }

    /// 算出した差分をマークとして反映する。差分なし・打ち切り発生時の通知も行う
    pub(crate) fn apply_diff_result(&mut self, result: &DiffResult, settings: &DiffSettings) {
        let marks = DiffMarks::from_result(result, !settings.edit_is_old);
        let was_shown = self.editor.diff_shown();
        self.editor.set_diff_marks(marks);
        self.after_diff_marks(was_shown);
        if self.editor.diff_marks().is_empty() {
            let text = tr(Id::DiffNone).to_string();
            if settings.notify_none {
                self.push_notice(Notice::Message(text));
            } else {
                self.show_status_notice(text);
            }
        } else if result.truncated > 0 {
            self.show_status_notice(tr(Id::DiffTruncated).to_string());
        }
    }
}

impl Win {
    /// マーク変更後の再描画。マーク欄の表示有無が変わると本文左端が動くため、分割変更時と同じ経路でレイアウトを整える
    fn after_diff_marks(&mut self, was_shown: bool) {
        if was_shown == self.editor.diff_shown() {
            self.paint_all();
        } else {
            self.after_split_changed();
        }
    }

    /// 差分表示の全解除: 印と印の欄を消す。比べている途中なら止める
    pub(crate) fn diff_reset(&mut self) {
        self.cancel_diff();
        let was_shown = self.editor.diff_shown();
        self.editor.clear_diff_marks();
        self.after_diff_marks(was_shown);
    }

    /// 次(`forward`)または前の差分ブロック先頭の行頭へ移動する。挙動はブックマーク移動と同じで、
    /// 選択解除・移動履歴記録・可視範囲へのスクロールを行う。見つからない場合は検索設定の
    /// 「見つからないときにメッセージを表示」に従いメッセージボックスまたはステータスバー通知と警告音で通知し、
    /// 「先頭(末尾)から再検索する」が有効なら折り返して探索する
    pub(crate) fn diff_move(&mut self, forward: bool) {
        let line = self.editor.doc.buffer.line_of(self.editor.caret());
        let step = diff_target(self.editor.diff_marks(), line, forward, self.search.wrap);
        let (target, wrapped) = match step {
            LineStep::Found(t) => (t, false),
            LineStep::Wrapped(t) => (t, true),
            LineStep::NotFound => {
                let text = if forward {
                    tr(Id::DiffNextNotFound)
                } else {
                    tr(Id::DiffPrevNotFound)
                }
                .to_string();
                if self.search.show_message {
                    self.push_notice(Notice::Message(text));
                } else {
                    self.status_notice = Some(text);
                    self.message_box.beep();
                    self.repaint_status();
                }
                return;
            }
        };
        self.move_to_line_head(target, wrapped, forward);
    }
}

/// 差分を求める(裏のスレッドで行う)。相手がファイルなら、先に読む
fn run_diff(
    edit: &TextBuffer,
    source: DiffSource,
    opts: &DiffOptions,
    eol_mode: EolMode,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> DiffDone {
    let other = match source {
        DiffSource::Buffer(buffer) => buffer,
        DiffSource::File(path) => match read_text_file_eol(&path, OpenMode::Auto, eol_mode, cancel)
        {
            TextRead::Body { buffer, .. } => buffer,
            TextRead::NonText => return DiffDone::Binary,
            TextRead::Unreadable(reason) => return DiffDone::NotFound { path, reason },
            TextRead::Canceled => return DiffDone::Canceled,
        },
    };
    match diff_buffers(edit, &other, opts, cancel, progress) {
        Ok(result) => DiffDone::Finished(result),
        Err(_) => DiffDone::Canceled,
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/diff_ui/tests.rs"]
mod tests;
