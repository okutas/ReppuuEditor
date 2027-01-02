//! ダイレクトタグジャンプ・キーワードを指定してタグジャンプ・タグファイルの作成の、ウィンドウ側処理。
//!
//! タグファイルの検索はバックグラウンドスレッドで行い(`tagfile::spawn_tag_search`)、結果は `UserEvent::Background` で受ける
//! (`pump_tags`)。開始時点のウィンドウ表示・本文の世代・キャレット位置が変わっていたら結果を破棄する。
//! ヒットが 1 件ならその場所を開き(パターン形式の行は開く前にバックグラウンドで解決)、2 件以上なら一覧ダイアログを出す。
//! 一覧ダイアログと作成ダイアログはモーダルなので、イベント処理を抜けてから出す(`Notice`)。
//! タグファイルの作成は、起動・終了処理をハブ(`hub/tagmakehub.rs`)が管理する(プロセス全体で同時に 1 つ)。
//! 非 UI ロジック(語・判定・行文字列・通知文)は `tagfile.rs`。

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use reppuu_config::{Id, TagSettings, push_word, tr};
use reppuu_core::Selection;
use reppuu_platform::{TagListHandlers, TagListQuery, TagListUpdate};
use reppuu_search::tags::{TagHit, TagPlace, TagSearchSummary};

use crate::app::{HubRequest, UserEvent, Win};
use crate::edit::Notice;
use crate::find::initial_query;
use crate::manual::{self, HelpDialog};
use crate::tagfile::{
    CancelOnDrop, SearchPlan, TagMsg, TagStart, cell_body_start, direct_query, hit_cells,
    hit_target, is_stale, keyword_settings, list_query, list_status, make_check, make_initial,
    make_plan, make_settings, no_hit_text, spawn_tag_locate, spawn_tag_search, tag_list_spec,
    tag_make_spec, tag_word,
};

/// プロセス内でタグファイル作成が実行中であることを示すフラグ(ウィンドウ横断で同時に 1 つ)
static TAG_MAKE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// プロセスでタグファイルの作成が動いているか(どのウィンドウのものでも)
pub(crate) fn tag_make_active() -> bool {
    TAG_MAKE_ACTIVE.load(Ordering::Acquire)
}

/// 作成実行中フラグを保持するガード。生存中は他の作成を開始できない
pub(crate) struct TagMakeMark(());

impl TagMakeMark {
    /// 印を立てる。ほかの作成が動いていれば None
    pub(crate) fn take() -> Option<TagMakeMark> {
        TAG_MAKE_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| TagMakeMark(()))
    }
}

impl Drop for TagMakeMark {
    fn drop(&mut self) {
        TAG_MAKE_ACTIVE.store(false, Ordering::Release);
    }
}

/// ダイレクトタグジャンプの始め方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DirectFlavor {
    /// 先を開いたあと、このウィンドウを閉じる(閉じてタグジャンプから移ったとき)
    pub close_origin: bool,
    /// タグジャンプから移った(ヒットが無いときなどの通知が「タグジャンプできません」になる)
    pub from_tag_jump: bool,
}

/// 一覧のダイアログを開く元
#[derive(Debug)]
pub(crate) enum TagListOpen {
    /// ダイレクトタグジャンプで、当たりが 2 つ以上あった(語・完全一致の当たり)
    Direct {
        word: String,
        hits: Vec<TagHit>,
        /// 当たりが数の上限を超えたので止めた
        exceeded: bool,
        close_origin: bool,
    },
    /// キーワードを指定してタグジャンプ
    Keyword,
}

/// 裏で動いているタグの処理の中身
enum TagJobKind {
    /// ダイレクトタグジャンプの探し(当たりを溜める)
    Search {
        word: String,
        close_origin: bool,
        from_tag_jump: bool,
        hits: Vec<TagHit>,
    },
    /// 開く前の、パターン形式の行番号解決
    Locate { hit: TagHit, close_origin: bool },
}

/// バックグラウンドで実行中のタグ処理(ウィンドウごとに同時 1 つ。新規開始時は前の処理を停止する)
pub(crate) struct TagJob {
    /// ドロップするとバックグラウンドスレッドに中止を通知する
    _cancel: CancelOnDrop,
    rx: Receiver<TagMsg>,
    /// 始めたときの、本文の世代とキャレットの位置
    start: TagStart,
    kind: TagJobKind,
}

/// 一覧のダイアログが呼び出し側として持つもの: 一覧に出した当たり(行の番号と同じ並び)と、動いている探し
struct ListSession {
    plan: SearchPlan,
    hits: RefCell<Vec<TagHit>>,
    worker: RefCell<Option<ListWorker>>,
    /// 次に結果を渡すとき、今の一覧を捨てさせる
    pending_clear: Cell<bool>,
}

struct ListWorker {
    _cancel: CancelOnDrop,
    rx: Receiver<TagMsg>,
}

impl ListSession {
    fn new(plan: SearchPlan, hits: Vec<TagHit>) -> ListSession {
        ListSession {
            plan,
            hits: RefCell::new(hits),
            worker: RefCell::new(None),
            pending_clear: Cell::new(false),
        }
    }

    /// 欄・チェックが変更された: 前の検索を止め、一覧を空にして新しい条件で再検索する(欄が空なら検索しない)
    fn restart(&self, query: &TagListQuery) {
        *self.worker.borrow_mut() = None;
        self.hits.borrow_mut().clear();
        self.pending_clear.set(true);
        if query.keyword.trim().is_empty() {
            return;
        }
        let plan = SearchPlan {
            query: list_query(query),
            ..self.plan.clone()
        };
        if let Some((cancel, rx)) = spawn_tag_search(plan, || {}) {
            *self.worker.borrow_mut() = Some(ListWorker {
                _cancel: cancel,
                rx,
            });
        }
    }

    /// 裏の探しの新しい結果を、ダイアログに渡す形にする(無ければ None)
    fn receive(&self) -> Option<TagListUpdate> {
        let mut update = TagListUpdate {
            clear: self.pending_clear.replace(false),
            ..TagListUpdate::default()
        };
        let mut changed = update.clear;
        let mut done: Option<TagSearchSummary> = None;
        let mut worker = self.worker.borrow_mut();
        if let Some(w) = worker.as_ref() {
            loop {
                match w.rx.try_recv() {
                    Ok(TagMsg::Hits(found)) => {
                        changed = true;
                        update.rows.extend(found.iter().map(hit_cells));
                        self.hits.borrow_mut().extend(found);
                    }
                    Ok(TagMsg::Done(summary)) => {
                        changed = true;
                        done = Some(summary);
                        break;
                    }
                    Ok(TagMsg::Located(_)) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        changed = true;
                        done = Some(TagSearchSummary::default());
                        break;
                    }
                }
            }
        }
        if !changed {
            return None;
        }
        let searching = worker.is_some() && done.is_none();
        if done.is_some() {
            *worker = None;
        }
        update.finished = !searching;
        update.status = if let Some(summary) = done {
            list_status(
                self.hits.borrow().len(),
                true,
                summary.exceeded,
                summary.tag_files_read,
            )
        } else if searching {
            list_status(0, false, false, 0)
        } else {
            // 欄が空で、探していない
            String::new()
        };
        Some(update)
    }
}

impl Win {
    // ---- 語・始めたときの状態 ----

    /// ダイレクトタグジャンプの語: 選択の 1 行目、無ければキャレットの位置の単語(前後の空白は除く)。
    /// 表のペインでは、セルの範囲の選択は使わず、今のセルの本文の始まり(囲む引用符の内側)の単語
    fn tag_picked_word(&self) -> Option<String> {
        let buf = &self.editor.doc.buffer;
        let selection = if self.table_active() {
            Selection::at(self.table_cell_body_pos())
        } else {
            self.editor.selection()
        };
        tag_word(&initial_query(buf, selection, "", true))
    }

    /// 表のペインの今のセルの本文の始まりの位置(フィールドの始まり。囲む引用符があれば、その内側)。
    /// セルの位置が引けなければ、キャレット
    fn table_cell_body_pos(&self) -> usize {
        let caret = self.editor.caret();
        let Some(view) = self.pane_table(self.focus_pane()) else {
            return caret;
        };
        let Some(start) = self.pos_of_cell(view.cur) else {
            return caret;
        };
        let buf = &self.editor.doc.buffer;
        let end = buf.align_down((start + 1).min(buf.len_bytes()));
        let first = buf.slice(start..end).bytes().next();
        let quote = self.with_record_index(|_, format| format.quote.byte());
        cell_body_start(start, first, quote)
    }

    /// 裏の処理を始めるときの、本文の世代とキャレットの位置
    fn tag_start(&self) -> TagStart {
        TagStart {
            generation: self.generation,
            caret: self.editor.caret(),
        }
    }

    /// バックグラウンドスレッドからこのウィンドウへ起動通知を送るコールバック
    fn tag_wake(&self) -> impl Fn() + Send + 'static {
        let (proxy, key) = (self.proxy.clone(), self.key);
        move || {
            let _ = proxy.send_event(UserEvent::Background(key));
        }
    }

    // ---- ダイレクトタグジャンプ ----

    /// ダイレクトタグジャンプ(移動(G)): 語を、文書のフォルダーから上のタグファイルで探して開く
    pub(crate) fn direct_tag_jump(&mut self) {
        self.start_direct_tag_jump(DirectFlavor {
            close_origin: false,
            from_tag_jump: false,
        });
    }

    /// ダイレクトタグジャンプを開始する。語が空・パスが無い場合は通知する。前の検索・行解決処理は停止する
    pub(crate) fn start_direct_tag_jump(&mut self, flavor: DirectFlavor) {
        let Some(dir) = self.doc_folder() else {
            self.tag_jump_failed(false);
            return;
        };
        let Some(word) = self.tag_picked_word() else {
            if flavor.from_tag_jump {
                self.tag_jump_failed(false);
            } else {
                self.show_status_notice(tr(Id::TagJumpNoWord).to_string());
                self.message_box.beep();
            }
            return;
        };
        self.stop_tag_job();
        let plan = SearchPlan {
            start_dir: dir,
            query: direct_query(&word),
            range: self.prefs.tagfile_search,
        };
        let Some((cancel, rx)) = spawn_tag_search(plan, self.tag_wake()) else {
            self.tag_jump_failed(false);
            return;
        };
        self.tag_job = Some(TagJob {
            _cancel: cancel,
            rx,
            start: self.tag_start(),
            kind: TagJobKind::Search {
                word,
                close_origin: flavor.close_origin,
                from_tag_jump: flavor.from_tag_jump,
                hits: Vec::new(),
            },
        });
        self.set_tag_status(Some(tr(Id::TagJumpSearching).to_string()));
    }

    /// ステータスバー左の、タグ検索中に表示する通知を替える
    fn set_tag_status(&mut self, text: Option<String>) {
        self.tag_status = text;
        self.repaint_status();
    }

    /// 実行中のタグ処理(検索・行解決)を停止する。停止したら true(Esc の動作)
    pub(crate) fn stop_tag_job(&mut self) -> bool {
        if self.tag_job.take().is_none() {
            return false;
        }
        self.set_tag_status(None);
        true
    }

    /// バックグラウンドスレッドからの通知: 結果が来ていれば反映する。古くなった結果(ウィンドウが非表示・本文変化・
    /// キャレット移動)は破棄して通知を消す
    pub(crate) fn pump_tags(&mut self) {
        loop {
            let Some(job) = &mut self.tag_job else {
                return;
            };
            let msg = match job.rx.try_recv() {
                Ok(TagMsg::Hits(found)) => {
                    if let TagJobKind::Search { hits, .. } = &mut job.kind {
                        hits.extend(found);
                    }
                    continue;
                }
                Ok(msg) => msg,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.tag_job = None;
                    self.set_tag_status(None);
                    return;
                }
            };
            if let Some(job) = self.tag_job.take() {
                self.finish_tag_job(job, msg);
            }
            return;
        }
    }

    /// 検索・行解決が完了した: 古ければ破棄し、そうでなければ次へ進める
    fn finish_tag_job(&mut self, job: TagJob, msg: TagMsg) {
        self.set_tag_status(None);
        let visible = self.main_ops.is_visible(self.owner());
        if is_stale(job.start, self.tag_start(), visible) {
            return;
        }
        match (job.kind, msg) {
            (
                TagJobKind::Search {
                    word,
                    close_origin,
                    from_tag_jump,
                    hits,
                },
                TagMsg::Done(summary),
            ) if !summary.canceled => {
                self.after_direct_search(&word, close_origin, from_tag_jump, hits, summary);
            }
            (TagJobKind::Locate { hit, close_origin }, TagMsg::Located(Some(line))) => {
                self.open_hit_at(&hit, line, close_origin);
            }
            _ => {}
        }
    }

    /// ダイレクトタグジャンプの検索完了: ヒットが無ければ通知し、1 件なら開き、2 件以上なら一覧ダイアログを出す
    fn after_direct_search(
        &mut self,
        word: &str,
        close_origin: bool,
        from_tag_jump: bool,
        mut hits: Vec<TagHit>,
        summary: TagSearchSummary,
    ) {
        match hits.len() {
            0 => {
                self.show_status_notice(no_hit_text(word, summary.tag_files_read, from_tag_jump));
                self.message_box.beep();
            }
            1 => self.begin_open_hit(hits.remove(0), close_origin),
            _ => self
                .notices
                .push(Notice::TagList(Box::new(TagListOpen::Direct {
                    word: word.to_string(),
                    hits,
                    exceeded: summary.exceeded,
                    close_origin,
                }))),
        }
    }

    /// 当たり `hit` の場所を開く。場所が数字ならすぐに、探す形なら、開く前に裏で行を求める
    pub(crate) fn begin_open_hit(&mut self, hit: TagHit, close_origin: bool) {
        if let TagPlace::Line(n) = hit.place {
            self.open_hit_at(&hit, n.max(1), close_origin);
            return;
        }
        self.stop_tag_job();
        let Some((cancel, rx)) = spawn_tag_locate(hit.clone(), self.tag_wake()) else {
            let line = hit.line.unwrap_or(1).max(1);
            self.open_hit_at(&hit, line, close_origin);
            return;
        };
        self.tag_job = Some(TagJob {
            _cancel: cancel,
            rx,
            start: self.tag_start(),
            kind: TagJobKind::Locate { hit, close_origin },
        });
        self.set_tag_status(Some(tr(Id::TagJumpLocating).to_string()));
    }

    /// 当たり `hit` のファイルの `line` 行(1 から)を開く。ファイルが無ければ開かずに失敗とする
    fn open_hit_at(&mut self, hit: &TagHit, line: usize, close_origin: bool) {
        if !hit.path.is_file() {
            self.tag_jump_failed(false);
            return;
        }
        self.request_tag_open(&hit_target(hit, line), close_origin);
    }

    // ---- 一覧のダイアログ ----

    /// タグジャンプ一覧ダイアログを出す(ダイレクトタグジャンプのヒット、またはキーワード指定タグジャンプ)。
    /// 欄・チェックが変わるたびにダイアログのコールバックで再検索する。ジャンプで選んだ行を開き、語を履歴に入れる
    pub(crate) fn tag_list_dialog(&mut self, open: TagListOpen) {
        let Some(base) = self.doc_folder() else {
            self.tag_jump_failed(false);
            return;
        };
        let history = self.merged_history().tags;
        let saved = history.settings.clone();
        let keyword_flavor = matches!(open, TagListOpen::Keyword);
        let (query, hits, status, search_on_open, close_origin, range) = match open {
            TagListOpen::Direct {
                word,
                hits,
                exceeded,
                close_origin,
            } => {
                let status = list_status(hits.len(), true, exceeded, 1);
                let query = TagListQuery {
                    keyword: word,
                    case_sensitive: true,
                    anywhere: false,
                };
                (
                    query,
                    hits,
                    status,
                    false,
                    close_origin,
                    self.prefs.tagfile_search,
                )
            }
            TagListOpen::Keyword => {
                let keyword = self.tag_picked_word().unwrap_or_default();
                let on = !keyword.is_empty();
                let last = saved.clone().unwrap_or_default();
                let query = TagListQuery {
                    keyword,
                    case_sensitive: last.keyword_case,
                    anywhere: last.keyword_anywhere,
                };
                let status = if on {
                    list_status(0, false, false, 0)
                } else {
                    String::new()
                };
                (
                    query,
                    Vec::new(),
                    status,
                    on,
                    false,
                    self.prefs.tagfile_search_keyword,
                )
            }
        };
        let spec = tag_list_spec(
            query,
            history.keywords,
            &base,
            &hits,
            status,
            search_on_open,
        );
        let session = ListSession::new(
            SearchPlan {
                start_dir: base,
                query: direct_query(""),
                range,
            },
            hits,
        );
        let handlers = TagListHandlers {
            restart: &|q| session.restart(q),
            receive: &|| session.receive(),
        };
        let answer = manual::with_dialog(HelpDialog::TagJumpList, || {
            self.dlg_tag_list
                .show_tag_list(self.owner(), &spec, &handlers)
        });
        match answer {
            Ok(closed) => {
                let hit = closed
                    .row
                    .and_then(|row| session.hits.borrow().get(row).cloned());
                self.remember_tag_list(&closed.query, saved, keyword_flavor, hit.is_some());
                if let Some(hit) = hit {
                    self.begin_open_hit(hit, close_origin);
                }
            }
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 一覧のダイアログを閉じたときに覚えるもの: ジャンプしたなら欄の語(履歴の先頭)、
    /// キーワードを指定して開いたときは 2 つのチェック(ダイレクトタグジャンプからのときは、覚えた値を変えない)
    fn remember_tag_list(
        &mut self,
        query: &TagListQuery,
        saved: Option<TagSettings>,
        keyword_flavor: bool,
        jumped: bool,
    ) {
        let mut h = self.history.borrow_mut();
        let mut changed = false;
        if jumped {
            changed |= push_word(&mut h.mine.tags.keywords, query.keyword.trim());
        }
        if keyword_flavor {
            let settings = keyword_settings(query, saved);
            if h.mine.tags.settings.as_ref() != Some(&settings) {
                h.mine.tags.settings = Some(settings);
                changed = true;
            }
        }
        if changed {
            h.dirty = true;
        }
    }

    // ---- タグファイルの作成 ----

    /// タグファイル作成ダイアログを出す(作成中なら出さずに通知する)。決めた値を保存し、
    /// 作成をハブへ要求する(プログラム探索・起動・終了処理はハブが担当)
    pub(crate) fn make_tag_dialog(&mut self) {
        if tag_make_active() {
            self.notices
                .push(Notice::Message(tr(Id::TagsMakeBusy).to_string()));
            return;
        }
        let saved = self.merged_history().tags.settings;
        let doc_folder = self.doc_folder();
        let spec = tag_make_spec(make_initial(doc_folder.as_deref(), saved.as_ref()));
        let answer = manual::with_dialog(HelpDialog::TagMake, || {
            self.dlg_tag_make
                .show_tag_make(self.owner(), &spec, &|values| {
                    make_check(values, Path::is_dir)
                })
        });
        match answer {
            Ok(Some(values)) => {
                {
                    let mut h = self.history.borrow_mut();
                    let settings = make_settings(&values, saved);
                    if h.mine.tags.settings.as_ref() != Some(&settings) {
                        h.mine.tags.settings = Some(settings);
                        h.dirty = true;
                    }
                }
                self.requests
                    .push(HubRequest::MakeTags(Box::new(make_plan(&values))));
            }
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// ハブから: タグファイル作成の開始/終了通知。作成中はステータスバーに表示する
    pub(crate) fn set_tag_make_running(&mut self, running: bool) {
        self.tag_make_status = running.then(|| tr(Id::TagJumpMaking).to_string());
        self.repaint_status();
    }

    /// ハブから: タグファイル作成完了通知をステータスバーに表示する
    pub(crate) fn tag_make_done_notice(&mut self, text: String) {
        self.show_status_notice(text);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/tagfile_ui/tests.rs"]
mod tests;
