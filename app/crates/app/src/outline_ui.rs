//! アウトライン解析専用のバックグラウンドスレッド。検索・置換のバックグラウンド処理(`bg.rs`)とは別に持ち、検索と同時に動作できる。
//! 本文のコピー(`TextBuffer` の `clone`。チャンク共有のため軽量)をバックグラウンドで走査し(方式は `outline_scan.rs` で
//! 文書タイプに応じて選択)、完了したら `UserEvent::Outline` で UI スレッドを起こして結果を `Win` に反映する。
//!
//! 読み込み中に要求されたら、完了後に開始する。文書が切り替わったら中止して破棄する。
//! 解析中に再度要求されたら、前の解析を中止してやり直す。解析後の編集では再解析しない(明示的な要求時のみ)。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use reppuu_core::Outline;

use crate::app::{UserEvent, Win};
use crate::outline_scan::{Analysis, OutlineSpec, SpecInput, analyze, choose_spec};

/// アウトライン解析の状態
#[derive(Debug, Default)]
pub(crate) enum OutlineStatus {
    /// 未解析(結果なし)
    #[default]
    None,
    /// 読み込み中に要求された。完了後に開始する
    WaitingForLoad,
    /// バックグラウンドで解析中
    Analyzing,
    /// 解析完了
    Ready(OutlineResult),
    /// ツリー化できなかった(ルールファイル不在・読み込み不可)。ウィンドウに表示する文言
    Notice(String),
}

/// 解析結果
#[derive(Debug)]
pub(crate) struct OutlineResult {
    pub outline: Outline,
    /// ウィンドウタイトル
    pub title: String,
}

/// バックグラウンドスレッドからの完了データ
struct OutlineDone {
    /// 中止時は None
    analysis: Option<Analysis>,
}

/// 実行中の解析ジョブ
pub(crate) struct OutlineJob {
    cancel: Arc<AtomicBool>,
    rx: Receiver<OutlineDone>,
}

impl Win {
    /// アウトライン解析を要求された(F11)。読み込み中なら完了後に開始する。
    /// 解析中なら前の解析を中止してやり直す
    pub(crate) fn start_outline_analysis(&mut self) {
        self.stop_outline_job();
        if self.editor.doc.is_loading() {
            self.outline = OutlineStatus::WaitingForLoad;
            return;
        }
        self.spawn_outline();
    }

    /// 文書パスの拡張子が `c`(大小文字を区別しない)か
    pub(crate) fn outline_doc_is_c(&self) -> bool {
        self.editor
            .doc
            .path
            .as_deref()
            .and_then(Path::extension)
            .is_some_and(|e| e.eq_ignore_ascii_case("c"))
    }

    /// 現在の文書タイプに応じて解析方式を決める
    pub(crate) fn outline_spec(&self) -> OutlineSpec {
        choose_spec(&SpecInput {
            def: self.prefs.types.get(self.type_index()),
            types: &self.prefs.types,
            marks: &self.prefs.outline_marks,
            numbered: self.prefs.outline_numbered,
            is_c: self.outline_doc_is_c(),
            config_dir: self.config_loc.as_ref().map(reppuu_config::Location::dir),
            title: self.outline_method_title(),
        })
    }

    /// 現在の本文のスナップショットでバックグラウンド解析を開始する
    fn spawn_outline(&mut self) {
        let snapshot = self.editor.doc.buffer.clone();
        let mut spec = self.outline_spec();
        // ルールファイルの場合のみ正規表現ライブラリを渡す(読み込みは UI スレッドで行う)
        if let OutlineSpec::Rule { library, .. } = &mut spec {
            *library = self.regex_library_for(true);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, rx) = channel();
        let (proxy, key) = (self.proxy.clone(), self.key);
        let spawned = std::thread::Builder::new()
            .name("outline".to_string())
            .spawn(move || {
                let analysis = analyze(&snapshot, spec, &flag);
                let _ = tx.send(OutlineDone { analysis });
                let _ = proxy.send_event(UserEvent::Outline(key));
            });
        if spawned.is_err() {
            self.outline = OutlineStatus::None;
            return;
        }
        self.outline_job = Some(OutlineJob { cancel, rx });
        self.outline = OutlineStatus::Analyzing;
    }

    /// 実行中の解析があれば中止して破棄する(結果は適用しない)
    fn stop_outline_job(&mut self) {
        if let Some(job) = self.outline_job.take() {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 文書が切り替わった: 解析を中止し、結果および待機中の要求を破棄する
    pub(crate) fn cancel_outline(&mut self) {
        self.stop_outline_job();
        self.outline = OutlineStatus::None;
    }

    /// 読み込み完了: 待機していた解析を開始する
    pub(crate) fn outline_after_load(&mut self) {
        if matches!(self.outline, OutlineStatus::WaitingForLoad) {
            self.spawn_outline();
        }
    }

    /// バックグラウンド解析からの通知処理: 結果が来ていれば反映する
    /// (以前に中止した解析の通知は、現在の解析結果が来るまで無視される)
    pub(crate) fn pump_outline(&mut self) {
        let Some(job) = &self.outline_job else {
            return;
        };
        let done = match job.rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.outline_job = None;
                self.outline = OutlineStatus::None;
                return;
            }
        };
        self.outline_job = None;
        let (outline, title) = match done.analysis {
            None => {
                self.outline = OutlineStatus::None;
                return;
            }
            Some(Analysis::Tree { outline, title }) => (outline, title),
            Some(Analysis::Notice(message)) => {
                self.outline = OutlineStatus::Notice(message);
                self.refresh_outline_window();
                return;
            }
        };
        // 見出し行を関数リストマークとして登録する(再解析時に置き換える)
        self.editor
            .set_func_marks(reppuu_core::Bookmarks::from_lines(
                outline.headings.iter().map(|h| h.line).collect(),
            ));
        self.outline = OutlineStatus::Ready(OutlineResult { outline, title });
        // ウィンドウがツリー表示中で待機していれば更新する
        self.refresh_outline_window();
    }
}
