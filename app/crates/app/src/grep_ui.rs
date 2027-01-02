//! Grep 結果ウィンドウ側の処理。
//!
//! 実行本体(フォルダー走査・検索・結果集約の 3 スレッド構成)は `reppuu_search::grep::run` がバックグラウンドで行い、
//! ここでは結果文書を「読み込み中」と同等に開始して、裏から届く通知を 8ms 予算ずつ取り込み文書末尾へ追記する。
//! 実行中の Grep はこのウィンドウ専用フィールド(`Win::grep`)で管理し、通常検索などのバックグラウンド処理(`bg`)とは分ける。
//! UI スレッドではファイルを開いたり走査したりしない(検索場所の妥当性確認も走査スレッド側で行う)。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use reppuu_config::{Id, tr, trf};
use reppuu_core::{Applied, CharCode, EolMode, LoadEvent, LoadState, OpenMode, is_eol_char_with};
use reppuu_platform::{FileStore, RegexLibrary};
use reppuu_search::grep::{
    FileFilter, FilterError, GrepHandle, GrepMsg, GrepSpec, Layout, OnlyFile, OpenState,
    OutputFormat, OutputKind, PlacesError, ReplaceSpec, TagMarks, group_digits, parse_places,
};
use reppuu_search::{Matcher, PatternError, Replacement, SearchOptions};

use crate::app::{HubRequest, PUMP_BUDGET, UserEvent, Win};
use crate::args::GrepArgs;
use crate::edit::Notice;
use crate::openfile::{FileIdentity, same_identity};
use crate::recent::RestoreTarget;
use crate::tagjump_ui::ResultMarks;

/// ステータスバーの進み具合を更新する間隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// 題に入れる条件の長さの上限(文字)
const TITLE_QUERY_MAX_CHARS: usize = 30;
/// 切った印
const ELLIPSIS: &str = "…";

/// Grep の条件一式(ユーザー指定値。バックグラウンド実行用の指定に変換する前のもの)
pub(crate) struct GrepRequest {
    /// 条件。空ならファイル名検索
    pub query: String,
    /// 照合器(条件が空のときは None)
    pub matcher: Option<Arc<Matcher>>,
    pub options: SearchOptions,
    pub filter: FileFilter,
    /// 検索場所(書いた順。絶対パス)
    pub places: Vec<PathBuf>,
    pub subfolders: bool,
    pub kind: OutputKind,
    pub first_only: bool,
    /// 文字コードの指定。None は自動判定
    pub charset: Option<CharCode>,
    pub format: OutputFormat,
    pub per_folder: bool,
    pub base_folder: bool,
    /// Grep 置換のとき(`query` が置換前)
    pub replace: Option<ReplaceRequest>,
    /// 置換後を、始めるときのクリップボードの文字にする(起動引数 `-GOPT` の `C`。`replace` の `with` より優先)
    pub replace_clipboard_at_start: bool,
    /// 結果の頭の行(条件など)と終わりの行(件数など)を書かない
    pub no_frame: bool,
    /// 対象を 1 つのファイルにする(「このファイルだけを検索」。検索場所は歩かない)
    pub only_file: Option<OnlyFile>,
}

/// Grep 置換の指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplaceRequest {
    /// 置換後の文字列(クリップボードの内容で置換のときは、その内容)
    pub with: String,
    /// 置換後をクリップボードから取った
    pub from_clipboard: bool,
    /// 書き戻す前に「元の名前.bak」へバックアップする
    pub backup: bool,
    /// 開始時点で開いているファイルと変更有無(ハブが設定する)
    pub open_files: Vec<(PathBuf, bool)>,
}

/// プロセス全体で Grep 実行中に立つフラグ(ウィンドウをまたいで参照。同時実行は 1 つのみ)
static GREP_ACTIVE: AtomicBool = AtomicBool::new(false);

/// プロセス内で Grep が実行中か(どのウィンドウのものでも)。パネルで「検索」を受けた際、パネルを閉じる前に確認する
pub(crate) fn grep_active() -> bool {
    GREP_ACTIVE.load(Ordering::Acquire)
}

/// 実行中 Grep のフラグを保持するガード。生存中は他の Grep を開始できない
pub(crate) struct ActiveMark(());

impl ActiveMark {
    /// 印を立てる。ほかの Grep が動いていれば None
    pub(crate) fn take() -> Option<ActiveMark> {
        GREP_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| ActiveMark(()))
    }
}

impl Drop for ActiveMark {
    fn drop(&mut self) {
        GREP_ACTIVE.store(false, Ordering::Release);
    }
}

/// 動いている Grep(結果のウィンドウが持つ)
pub(crate) struct GrepRun {
    /// 捨てると(終わった・ウィンドウを閉じた)印が下りる
    _mark: ActiveMark,
    handle: GrepHandle,
    /// ステータスバーの進み具合を次に更新する時刻
    next_progress: Instant,
}

impl GrepRun {
    /// ステータスバーの進み具合を次に更新する時刻
    pub(crate) fn next_progress(&self) -> Instant {
        self.next_progress
    }
}

/// Grep リクエストを構築できなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RequestError {
    /// そのまま通知するメッセージ(検索場所・対象ファイル等の誤り)
    Message(String),
    /// 条件の正規表現エラー(詳細は英語のまま)。検索パネルと同じ通知にする
    Regex(String),
}

impl RequestError {
    /// 通知文(メッセージボックス本文)
    pub(crate) fn text(&self) -> String {
        match self {
            RequestError::Message(m) => m.clone(),
            RequestError::Regex(detail) => format!("{}\n{detail}", tr(Id::RegexError)),
        }
    }

    /// 画面に出す通知
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            RequestError::Message(m) => Notice::Message(m),
            RequestError::Regex(_) => Notice::RegexError(self.text()),
        }
    }
}

/// 起動引数・パネルの指定から、Grep の依頼を作る(ファイルには触れない)。
/// 相対パスの検索場所は `base`(起動引数は作業フォルダー、パネルは今の文書のフォルダー)から解く。
/// 照合器は、改行として見る範囲(`eol_mode`)と、正規表現ライブラリの指定で作る
/// (正規表現が入のときだけ、ライブラリで照合器を作る)
pub(crate) fn request_from_args_with(
    args: &GrepArgs,
    base: Option<&Path>,
    eol_mode: EolMode,
    library: Option<&Arc<dyn RegexLibrary>>,
) -> Result<GrepRequest, RequestError> {
    let query = args.query.clone().unwrap_or_default();
    let message = |id: Id| RequestError::Message(tr(id).to_string());
    // Grep 置換には、ファイル名検索(置換前が空)も、否該当行も無い
    if args.replace_with.is_some() && query.is_empty() {
        return Err(message(Id::GrepReplaceEmpty));
    }
    let places = parse_places(&args.dirs, base).map_err(|e| match e {
        PlacesError::Empty => message(Id::GrepErrPlaceEmpty),
        PlacesError::UnclosedQuote => message(Id::GrepErrQuote),
        PlacesError::NeedsBase => message(Id::GrepErrPlaceInvalid),
    })?;
    let filter = FileFilter::parse(
        &args.files,
        &args.exclude_files,
        &args.exclude_dirs,
        args.exclude_regex,
    )
    .map_err(|e| match e {
        FilterError::UnclosedQuote => message(Id::GrepErrQuote),
        FilterError::FolderSeparator => message(Id::GrepErrFolderInPattern),
        FilterError::ExcludeRegex => message(Id::GrepErrExcludeRegex),
    })?;
    let matcher = if query.is_empty() {
        None
    } else {
        Some(Arc::new(
            Matcher::new_with_library(&query, args.options, eol_mode, library).map_err(
                |e| match e {
                    PatternError::Empty => message(Id::FindEmpty),
                    PatternError::Syntax(detail) => RequestError::Regex(detail),
                },
            )?,
        ))
    };
    Ok(GrepRequest {
        query,
        matcher,
        options: args.options,
        filter,
        places,
        subfolders: !args.no_subfolders,
        kind: if args.replace_with.is_some() && args.kind == OutputKind::UnmatchedLine {
            OutputKind::MatchedLine
        } else {
            args.kind
        },
        first_only: args.first_only,
        charset: args.charset,
        format: args.format,
        per_folder: args.per_folder,
        base_folder: args.base_folder,
        replace: args.replace_with.as_ref().map(|with| ReplaceRequest {
            with: with.clone(),
            from_clipboard: false,
            backup: !args.no_backup,
            open_files: Vec::new(),
        }),
        replace_clipboard_at_start: args.replace_from_clipboard && args.replace_with.is_some(),
        no_frame: args.no_frame,
        only_file: None,
    })
}

/// 開いているファイル一覧(パスと変更有無)のスナップショットから、「指定パスのファイルは開いているか・変更があるか」を
/// 答える関数を生成する。同一性判定はファイルを開く処理と同じ(ファイル ID → `canonicalize` → 文字列)。
/// 問い合わせはバックグラウンドスレッドから呼ばれるため、識別情報も初回問い合わせ時に裏で算出する
pub(crate) fn open_state_of(store: Arc<dyn FileStore>, open: Vec<(PathBuf, bool)>) -> OpenState {
    let known: OnceLock<Vec<(FileIdentity, bool)>> = OnceLock::new();
    Arc::new(move |path: &Path| {
        if open.is_empty() {
            return None;
        }
        let known = known.get_or_init(|| {
            open.iter()
                .map(|(p, modified)| (FileIdentity::of(&*store, p), *modified))
                .collect()
        });
        let me = FileIdentity::of(&*store, path);
        known
            .iter()
            .find(|(identity, _)| same_identity(identity, &me))
            .map(|(_, modified)| *modified)
    })
}

/// 結果のウィンドウの題に使う名前(「【Grep】条件」。条件は 30 文字まで。空なら「【Grep】」だけ。
/// Grep 置換は「【Grep置換】置換前」)。条件の改行として見る範囲は `mode`
fn result_name_with(query: &str, replace: bool, mode: EolMode) -> String {
    if query.is_empty() {
        return tr(Id::GrepTitleFileSearch).to_string();
    }
    let one_line: String = query
        .chars()
        .map(|c| if is_eol_char_with(c, mode) { ' ' } else { c })
        .collect();
    let shown = match one_line.char_indices().nth(TITLE_QUERY_MAX_CHARS) {
        Some((i, _)) => format!("{}{ELLIPSIS}", &one_line[..i]),
        None => one_line,
    };
    let id = if replace {
        Id::GrepReplaceTitle
    } else {
        Id::GrepTitle
    };
    trf(id, &[&shown])
}

/// ステータスバーに出す進み具合の文
fn progress_text(files: usize, hits: usize) -> String {
    trf(
        Id::GrepProgress,
        &[&group_digits(files), &group_digits(hits)],
    )
}

impl Win {
    /// Grep が動いているか
    pub(crate) fn grep_running(&self) -> bool {
        self.grep.is_some()
    }

    /// 結果のウィンドウとして、Grep を始める。文書は新規作成と同じ文字コード・BOM・改行コードの空の文書を、
    /// 「読み込み中」と同じ状態(編集・保存はできない)で始め、裏から届く結果を末尾に足していく
    pub(crate) fn start_grep(&mut self, mut req: GrepRequest) {
        // 置換後をクリップボードから読む指定(起動引数)は、始めるこのときに読む。読めない・文字が無いときは始めない
        if req.replace_clipboard_at_start && !self.read_clipboard_replacement(&mut req) {
            return;
        }
        // 他の Grep が動いている場合は開始しない(パネルとハブで事前確認済みのため、ここは念のため)
        let Some(mark) = ActiveMark::take() else {
            self.push_error(tr(Id::GrepRunning).to_string());
            return;
        };
        let mut doc = self.new_doc_for(None, true);
        doc.load = LoadState::Loading {
            file_len: 0,
            read_bytes: 0,
        };
        self.replace_document_as(doc, true);
        let doc = &self.editor.doc;
        // 調べるファイルの読み方と結果の文書の数え方は、同じ値(結果の文書の本文の指定)にする
        let eol_mode = doc.buffer.eol_mode();
        let layout = Layout {
            format: req.format,
            per_folder: req.per_folder,
            base_folder: req.base_folder,
            places: req.places.clone(),
            eol: doc.input_eol.as_str(),
        };
        let spec = GrepSpec {
            query: req.query.clone(),
            matcher: req.matcher.clone(),
            options: req.options,
            filter: req.filter.clone(),
            subfolders: req.subfolders,
            kind: req.kind,
            first_only: req.first_only,
            charset: req.charset,
            layout,
            lang: reppuu_config::language(),
            window: self.search.window,
            segments: self.segment_config(),
            doc_code: doc.code,
            doc_bom: doc.bom,
            replace: req.replace.as_ref().map(|r| ReplaceSpec {
                replacement: Replacement::parse_with(&r.with, req.options.regex, eol_mode),
                to_text: r.with.clone(),
                from_clipboard: r.from_clipboard,
                backup: r.backup,
                store: self.file_store.clone(),
                open_state: open_state_of(self.file_store.clone(), r.open_files.clone()),
            }),
            eol_mode,
            no_frame: req.no_frame,
            only_file: req.only_file.clone(),
        };
        let (proxy, flag, key) = (self.proxy.clone(), self.grep_wake_pending.clone(), self.key);
        let handle = GrepHandle::start(spec, move || {
            // 通知が溜まっていなければ UI スレッドを起こす
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = proxy.send_event(UserEvent::Grep(key));
            }
        });
        self.grep = Some(GrepRun {
            _mark: mark,
            handle,
            next_progress: Instant::now() + PROGRESS_INTERVAL,
        });
        self.result_title = Some(result_name_with(
            &req.query,
            req.replace.is_some(),
            eol_mode,
        ));
        // 書き足すときに、タグジャンプのために `■`・`◎` の行を覚える
        self.result_marks = Some(ResultMarks {
            marks: TagMarks::default(),
            generation: self.generation,
        });
        self.grep_status = Some(progress_text(0, 0));
        self.update_title();
        self.paint_all();
    }

    /// 現在のクリップボード文字列を Grep 置換の置換後文字列にする(空文字列は空の置換後として扱う)。
    /// 読み取れない・文字が無い場合は開始しない旨をステータスバーに通知して false
    fn read_clipboard_replacement(&mut self, req: &mut GrepRequest) -> bool {
        if let Ok(Some(text)) = self.clipboard.get_text(self.owner()) {
            if let Some(r) = &mut req.replace {
                r.with = text;
                r.from_clipboard = true;
            }
            true
        } else {
            self.show_status_notice(tr(Id::GrepReplaceClipboardNotStarted).to_string());
            false
        }
    }

    /// Grep 置換: 開き直しの答え(開き直さなかったファイル)を、裏へ返す
    pub(crate) fn grep_reopen_reply(&mut self, not_reopened: Vec<PathBuf>) {
        if let Some(run) = &self.grep {
            run.handle.reply_reopen(not_reopened);
        }
    }

    /// Grep 置換で書き換えられたファイルを同じ文字コードで再読み込みする(キャレットは同じ行・桁へ戻す)。
    /// 未保存の入力(本文・文字コード指定変更・表セル入力欄)がある場合や保存中の場合は何もしないで false
    pub(crate) fn reopen_after_replace(&mut self) -> bool {
        if self.has_unsaved_input() || self.saver.is_some() {
            return false;
        }
        let Some(path) = self.editor.doc.path.clone() else {
            return false;
        };
        let (line, col) = self.caret_char_pos();
        let target = RestoreTarget {
            line,
            col,
            top_line: None,
        };
        // 読み直す前のブックマークは引き継ぐ
        let marks = self.bookmarks_to_carry();
        let code = self.editor.doc.code;
        self.open(&path, OpenMode::Code(code), Some(target), None);
        self.carry_bookmarks(marks);
        true
    }

    /// Esc: 動いている Grep を中止する(結果はそこまでの分を残し、末尾に中断を書く)。動いていれば true
    pub(crate) fn cancel_grep(&mut self) -> bool {
        match &self.grep {
            Some(run) => {
                run.handle.cancel();
                true
            }
            None => false,
        }
    }

    /// バックグラウンド Grep からの通知を文書末尾に追記する(時間予算まで。残りは次の通知で処理)。
    /// Undo 履歴や変更フラグは触らない
    pub(crate) fn pump_grep(&mut self) {
        self.grep_wake_pending.store(false, Ordering::Release);
        let started = Instant::now();
        let old_lines = self.editor.doc.buffer.len_lines();
        let old_loading = self.editor.doc.is_loading();
        let (mut finished, mut got_any, mut more, mut ended) = (false, false, false, false);
        while let Some(run) = &self.grep {
            if started.elapsed() > PUMP_BUDGET {
                more = true;
                break;
            }
            match run.handle.events.try_recv() {
                Ok(GrepMsg::Load(ev)) => {
                    got_any = true;
                    // 塊は行頭から始まる(前の塊は行末で終わる)ので、最初の行番号は今の行数から分かる
                    if let (LoadEvent::Chunk { chunk, .. }, Some(m)) = (&ev, &mut self.result_marks)
                    {
                        let first_line = self.editor.doc.buffer.len_lines() - 1;
                        m.marks.scan_chunk_with(
                            first_line,
                            chunk.as_str(),
                            self.editor.doc.buffer.eol_mode(),
                        );
                    }
                    if matches!(self.editor.doc.apply(ev), Applied::Finished) {
                        finished = true;
                    }
                }
                Ok(GrepMsg::Reopen(paths)) => {
                    // 書き換えた開いているファイルの再読み込みをハブに依頼する(応答は `grep_reopen_reply`)
                    self.requests.push(HubRequest::GrepReopen { paths });
                    break;
                }
                Ok(GrepMsg::Finished(_)) => {
                    ended = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
        if more && !self.grep_wake_pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::Grep(self.key));
        }
        if got_any {
            if finished {
                self.outline_after_load();
            }
            let old_digits = self.digits;
            let changed = self.sync_after_append(old_loading, finished);
            // 少しずつ出さない設定のときは、描き直しを終わり(`finish_grep`)まで見送る
            if self.prefs.grep_realtime
                && let Some(geo) = self.geometry()
            {
                if changed {
                    // 行番号欄の幅が変わって本文が右にずれる。折り返さない場合は画面内容のシフトで済ませる。
                    // シフトできない場合は全再描画となるが、開始直後の数百 ms は OS の再描画(最大化・表示)が続くため、
                    // 即座には描かず前の描画から間隔が空いたタイミングで 1 回にまとめる(完了時は即座に描く)
                    self.queue_appended(&geo, old_lines);
                    self.repaint_for_new_digits(old_digits, !finished);
                } else {
                    self.paint_appended(&geo, old_lines, finished, false);
                }
            }
        }
        if ended {
            self.finish_grep();
        }
    }

    /// Grep が終わった(中止・打ち切りを含む)。普通の無題の文書になる。進み具合を消す
    fn finish_grep(&mut self) {
        // 後始末が終わるまで実行中フラグを保持する
        let Some(_run) = self.grep.take() else {
            return;
        };
        self.keep_deferring_paint();
        self.grep_status = None;
        // 終了通知が来なかった場合(バックグラウンドスレッドの異常終了)も、編集可能な文書に戻す
        if self.editor.doc.is_loading() {
            self.editor.doc.load = LoadState::Idle;
            self.update_title();
        }
        // 少しずつ出さない設定のときは、見送っていた結果の描き直しを、終わりにまとめて行う
        if !self.prefs.grep_realtime {
            self.paint_all();
        }
        self.repaint_status();
    }

    /// 100ms ごとに、ステータスバーの左の進み具合(「Grep 中: N 個のファイル、M 件」)を更新する
    pub(crate) fn grep_progress_tick(&mut self, now: Instant) {
        let Some(run) = &mut self.grep else {
            return;
        };
        if now < run.next_progress {
            return;
        }
        run.next_progress = now + PROGRESS_INTERVAL;
        let files = run.handle.progress.files();
        let text = progress_text(files, run.handle.progress.hits());
        if self.grep_status.as_deref() != Some(text.as_str()) {
            self.grep_status = Some(text);
            self.repaint_status();
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/grep_ui/tests.rs"]
mod tests;
