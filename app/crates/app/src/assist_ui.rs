//! SQL*Plus での実行・切り替え、同名ヘッダー/ソースのオープン、外部ヘルプ・外部 HTML ヘルプ・付属ヘルプのウィンドウ側処理。
//! 仕様(書き込む文字列・確認方法・探索順・ヘルプファイルとパス・検索語)は画面を持たない関数
//! (`sqlplus.rs`・`headersrc.rs`・`exthelp.rs`・`manual.rs`)に置く。OS 呼び出しは `reppuu_platform` の窓口
//! (`SqlPlus`・`HelpViewer`)と `FileStore`(関連付け・ブラウザーで開く)に委譲する。
//! 確認・通知は `Notice` 経由で表示する(イベント処理中からは直接出さない)。

use std::path::{Path, PathBuf};
use std::time::Instant;

use reppuu_config::{Id, language, tr, trf};
use reppuu_core::{OpenMode, word_range_at};
use reppuu_platform::{MessageButtons, MessageKind, MessageResult};
use reppuu_view::strings;

use crate::app::Win;
use crate::edit::Notice;
use crate::exthelp::{HelpKind, HelpPlan, lookup_word, plan_help, show_html_help};
use crate::headersrc::{SourceKind, find_counterpart};
use crate::launch::{LaunchTarget, launch_failure_text};
use crate::manual::{self, ManualPage};
use crate::save::{Action, OpenRequest};
use crate::sqlplus::{self, RunPlan, run_plan};

impl Win {
    // ---- SQL*Plus ----

    /// SQL*Plus で実行する。無題なら通知し、変更があれば保存を確認して(はい: 保存後、いいえ: 保存済み内容を実行)、
    /// 相手のコンソールに `@"{フルパス}"` と Enter を送信しウィンドウを前面に出す。`asked` が真なら保存確認は完了済み
    pub(crate) fn sqlplus_run(&mut self, asked: bool) {
        // 保存中なら完了を待ってから実行する(後続操作が既に決まっている場合は上書きしない)
        if let Some(job) = &mut self.saver {
            if job.then.is_none() {
                job.then = Some(Action::SqlPlusRun);
            }
            return;
        }
        let path = self.doc_path().map(Path::to_path_buf);
        let modified = self.editor.doc.modified && !asked;
        match run_plan(path.is_some(), modified) {
            RunPlan::Untitled => self
                .notices
                .push(Notice::Message(tr(Id::SqlPlusUntitled).to_string())),
            RunPlan::AskSave => {
                let name = path
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let answer = self.message_box.show(
                    self.owner(),
                    MessageKind::Question,
                    MessageButtons::YesNoCancel,
                    strings::confirm_title(),
                    &trf(Id::SqlPlusAskSave, &[&name]),
                );
                match answer {
                    Ok(MessageResult::Yes) => self.save_then(Action::SqlPlusRun),
                    Ok(MessageResult::No) => {
                        if let Some(path) = path {
                            self.sqlplus_send(&path);
                        }
                    }
                    _ => {}
                }
            }
            RunPlan::Run => {
                if let Some(path) = path {
                    self.sqlplus_send(&path);
                }
            }
        }
    }

    /// 相手を探し、`path` を実行する文字列を書き込んでウィンドウを前面に出す。相手がいない・書き込めない場合は通知する
    fn sqlplus_send(&mut self, path: &Path) {
        if let Some(id) = sqlplus::send(&*self.sqlplus, path) {
            self.notices.push(Notice::Message(tr(id).to_string()));
        }
    }

    /// SQL*Plus に切り替える: 相手のウィンドウを前面に出す。相手がいない・前面に出せない場合は通知する
    pub(crate) fn sqlplus_activate(&mut self) {
        if let Some(id) = sqlplus::activate(&*self.sqlplus) {
            self.notices.push(Notice::Message(tr(id).to_string()));
        }
    }

    // ---- 同名のヘッダー・ソース ----

    /// 同じフォルダーの同名ヘッダー・ソースを開く(「開く(O)」と同じ経路)。見つからなければステータスバーに通知する。
    /// 拡張子がソース・ヘッダーのいずれでもなければ何もしない
    pub(crate) fn open_header_source(&mut self) {
        let Some(path) = self.doc_path().map(Path::to_path_buf) else {
            return;
        };
        match find_counterpart(&path, Path::is_file) {
            Some(Ok(found)) => {
                self.request_open(vec![OpenRequest::new(found, OpenMode::Auto)], true);
            }
            Some(Err(SourceKind::Header)) => {
                self.show_status_notice(tr(Id::HeaderNotFound).to_string());
            }
            Some(Err(SourceKind::Source)) => {
                self.show_status_notice(tr(Id::SourceNotFound).to_string());
            }
            None => {}
        }
    }

    // ---- 外部ヘルプ・外部 HTML ヘルプ ----

    /// 検索語: 選択中なら選択の 1 行目、なければキャレット位置の単語
    fn help_word(&self) -> Option<String> {
        let sel = self.editor.selection();
        let buf = &self.editor.doc.buffer;
        let selection = buf.slice(sel.start()..sel.end());
        let (start, end) = word_range_at(buf, sel.caret);
        lookup_word(&selection, &buf.slice(start..end))
    }

    /// 外部ヘルプ・外部 HTML ヘルプを開く。使用ファイルはタイプ別設定が空でなければタイプ別、空なら共通設定。
    /// 未設定なら今すぐ設定するか確認する(はい: タイプ別設定の『支援』を開く)。
    /// HTML ヘルプは語(なければ目次)で開き、それ以外は OS の関連付けで開く
    pub(crate) fn ext_help(&mut self, kind: HelpKind) {
        let settings_dir: Option<PathBuf> =
            self.config_loc.as_ref().map(|loc| loc.dir().to_path_buf());
        let plan = plan_help(
            kind,
            &self.tview().help,
            &self.prefs.help,
            settings_dir.as_deref(),
        );
        match plan {
            HelpPlan::NotSet => self.ask_set_help(kind),
            HelpPlan::ParentRef => self
                .notices
                .push(Notice::Message(tr(Id::HelpParentRef).to_string())),
            HelpPlan::Html { file, single } => {
                let word = self.help_word();
                let shown = show_html_help(
                    &*self.help_viewer,
                    self.owner(),
                    &file,
                    word.as_deref(),
                    single,
                );
                if !shown {
                    self.notices
                        .push(Notice::Message(tr(Id::HtmlHelpUnavailable).to_string()));
                }
            }
            HelpPlan::Associate { file } => {
                if let Err(failure) = self.file_store.open_with_default(&file) {
                    let text = launch_failure_text(language(), &failure, LaunchTarget::DefaultApp);
                    self.show_status_notice(text);
                }
            }
        }
    }

    /// 「外部ヘルプが設定されていません。今すぐ設定しますか?」。はいならタイプ別設定の『支援』を開く
    fn ask_set_help(&mut self, kind: HelpKind) {
        let message = match kind {
            HelpKind::External => Id::ExtHelpNotSet,
            HelpKind::Html => Id::ExtHtmlHelpNotSet,
        };
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNo,
            strings::confirm_title(),
            tr(message),
        );
        if matches!(answer, Ok(MessageResult::Yes)) {
            crate::filetype::set_first_type_page_support();
            self.notices.push(Notice::TypeSettings(None));
        }
    }

    // ---- 付属のヘルプ ----

    /// 付属ヘルプのページをブラウザーで開く。ファイルがない・開けない場合は通知する
    pub(crate) fn open_manual(&mut self, page: ManualPage) {
        if !manual::accept_request(page.file_name(), Instant::now()) {
            return;
        }
        let result = manual::open_page(
            &*self.file_store,
            manual::help_dir().as_deref(),
            language(),
            page.file_name(),
            &Path::is_file,
        );
        if let Err(message) = result {
            self.notices.push(Notice::Message(message));
        }
    }
}
