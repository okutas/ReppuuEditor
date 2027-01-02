//! 外部コマンドの実行とアウトプットウィンドウの、ウィンドウ側処理。
//!
//! ダイアログで入力値を確定し、`ExecPlan` リクエストとしてハブへ要求する(`HubRequest::Exec`)。
//! プロセス起動・読み取り・終了処理はハブ(`hub/exechub.rs`。プロセス全体で同時実行は 1 件のみ)が担う。
//! このウィンドウは、アウトプットウィンドウとしての文書管理(末尾追記・変更フラグを立てない・通常ウィンドウへの復帰)と、
//! 編集中の文書への出力挿入を担当する。
//! UI 非依存のロジック(展開・作業フォルダー・挿入範囲・文字コード・ヘッダ/フッタ行)は `exec.rs` を参照。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_config::{Id, tr, trf};
use reppuu_core::{Selection, normalize_eol_with};
use reppuu_view::format_uses;

use crate::app::{HubRequest, Win};
use crate::edit::Notice;
use crate::exec::{
    self, ExecCharset, ExecEnd, ExecPlan, ExecTarget, choose_work_dir, default_work_dir,
};
use crate::keymacro::ArgValue;
use crate::keymap::MacroOp;
use crate::manual::{self, HelpDialog};
use crate::titles::{CaretVars, expand_title};

/// プロセス内で外部コマンド実行中に立つフラグ(全ウィンドウで共有。同時実行は 1 件のみ)
static EXEC_ACTIVE: AtomicBool = AtomicBool::new(false);

/// プロセス内で外部コマンドが実行中か(どのウィンドウからの実行も含む)
pub(crate) fn exec_active() -> bool {
    EXEC_ACTIVE.load(Ordering::Acquire)
}

/// 外部コマンド実行中フラグの生存期間ガード。保持中は他の外部コマンドを開始できない
pub(crate) struct ExecMark(());

impl ExecMark {
    /// フラグを立てる。すでに他の外部コマンドが実行中なら None
    pub(crate) fn take() -> Option<ExecMark> {
        EXEC_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| ExecMark(()))
    }
}

impl Drop for ExecMark {
    fn drop(&mut self) {
        EXEC_ACTIVE.store(false, Ordering::Release);
    }
}

impl Win {
    // ---- ダイアログと依頼 ----

    /// 作業フォルダーの既定: 文書にパスがあればそのフォルダー、無ければ「開く」のダイアログが最初に出すフォルダー、
    /// それも無ければ今のプロセスのフォルダー
    pub(crate) fn exec_default_work_dir(&self) -> Option<PathBuf> {
        default_work_dir(
            self.doc_folder(),
            self.dialog_start_folder(),
            std::env::current_dir().ok(),
        )
    }

    /// 外部コマンド実行ダイアログ(ツール(T)・Ctrl+F5)。モーダルなのでイベント処理を抜けてから表示する
    /// (`Notice::ExecDialog`)。確定した値を記憶し、実行リクエストをハブへ送る
    pub(crate) fn exec_dialog(&mut self) {
        if self.editor.doc.is_loading() {
            return;
        }
        // 外部コマンドは、プロセスで同時に 1 つだけ(動いている間は、ダイアログも出さない)
        if exec_active() {
            self.show_status_notice(tr(Id::ExecRunning).to_string());
            return;
        }
        let exec = self.merged_history().exec;
        let folder = self.exec_default_work_dir();
        let spec = exec::dialog_spec(&exec, folder.clone(), folder);
        let answer = manual::with_dialog(HelpDialog::ExternalCommand, || {
            self.dlg_exec.show_exec(self.owner(), &spec, &|values| {
                exec::check_values(values, Path::is_dir)
            })
        });
        match answer {
            Ok(Some(values)) => {
                self.start_exec(&values);
            }
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// ダイアログの入力値から実行リクエストを作成してハブへ送る。
    /// 矩形選択のまま標準入力送信または編集中文書への挿入を指定した場合は、開始せず通知する。
    /// 出力を編集中の文書に挿入するリクエストなら true(完了まで結果を待機する)
    pub(crate) fn start_exec(&mut self, values: &reppuu_platform::ExecDialogValues) -> bool {
        let to_editor = values.capture && values.to_editor;
        if (values.stdin || to_editor) && self.editor.box_sel().is_some() {
            self.notices
                .push(Notice::Message(tr(Id::ExecBoxSelection).to_string()));
            self.macro_fail();
            return false;
        }
        // 外部コマンドは、主なカーソルだけに戻してから行う(ダイアログを出している間などに増えることがある)
        self.collapse_to_primary_cursor();
        // 展開する前のコマンドと、使った作業フォルダー(チェックが入のときだけ)、選びを覚える
        {
            let mut h = self.history.borrow_mut();
            if exec::remember(&mut h.mine.exec, values) {
                h.dirty = true;
            }
        }
        let sel = self.editor.selection();
        let selection = sel.start()..sel.end();
        let len = self.editor.doc.buffer.len_bytes();
        let stdin = values.stdin.then(|| {
            let range = exec::stdin_range(selection.clone(), len);
            let text = self.editor.doc.buffer.slice(range);
            exec::encode_stdin(&text, ExecCharset::from_index(values.stdin_charset))
        });
        // 編集中の文書に入れられない(ビューモードなど)ときは、アウトプットに出す
        let target = if to_editor && self.editor.editable() {
            ExecTarget::Editor {
                range: exec::insert_range(selection, len, values.stdin),
                generation: self.generation,
            }
        } else {
            ExecTarget::Output
        };
        let waits = matches!(target, ExecTarget::Editor { .. });
        let plan = ExecPlan {
            command: self.expand_command(values.command.trim()),
            work_dir: choose_work_dir(
                values.use_dir,
                &values.dir,
                self.exec_default_work_dir(),
                Path::is_dir,
            ),
            capture: values.capture,
            charset: ExecCharset::from_index(values.capture_charset),
            stdin,
            target,
        };
        self.requests.push(HubRequest::Exec(Box::new(plan)));
        // キーマクロには、ダイアログの値を引数にして記録する
        let int = |n: usize| ArgValue::Int(i64::try_from(n).unwrap_or(0));
        self.record_op(
            MacroOp::RunCommand,
            vec![
                ("command", ArgValue::Text(values.command.clone())),
                ("capture", ArgValue::Bool(values.capture)),
                ("capture_charset", int(values.capture_charset)),
                ("to_editor", ArgValue::Bool(values.to_editor)),
                ("stdin", ArgValue::Bool(values.stdin)),
                ("stdin_charset", int(values.stdin_charset)),
                ("use_dir", ArgValue::Bool(values.use_dir)),
                ("dir", ArgValue::Text(values.dir.clone())),
            ],
        );
        waits
    }

    /// コマンドの `$` を、このウィンドウのタイトルの書式と同じ値で展開する
    /// (無題・Grep の結果・アウトプットのウィンドウでは `$F` などが「(無題)」)
    pub(crate) fn expand_command(&self, command: &str) -> String {
        let caret = if format_uses(command).caret {
            self.title_caret()
        } else {
            CaretVars::default()
        };
        let info = self.info();
        self.with_title_env(|env| expand_title(command, &info, false, &caret, env))
    }

    /// Esc: 実行中の外部コマンドを中止する(開始ウィンドウとアウトプットウィンドウから要求。中止処理はハブが行う)。
    /// 実行中だった場合は true
    pub(crate) fn cancel_exec(&mut self) -> bool {
        if !self.exec_running {
            return false;
        }
        self.requests.push(HubRequest::ExecCancel);
        true
    }

    /// ハブからの通知: 外部コマンドの実行開始・終了を反映し、実行中はステータスバーに表示する
    pub(crate) fn set_exec_running(&mut self, running: bool) {
        self.exec_running = running;
        self.exec_status = running.then(|| tr(Id::ExecStatus).to_string());
        self.repaint_status();
    }

    // ---- アウトプットウィンドウ ----

    /// この空のウィンドウをアウトプットウィンドウにする(タイプは `output`、タイトルは「【アウトプット】」)。
    /// Grep 結果と異なり、終了しても通常の無題文書には戻らない。ファイルを開く・「閉じて新規作成」で通常ウィンドウに戻る
    pub(crate) fn become_output(&mut self) {
        let doc = self.new_doc_for(None, true);
        self.replace_document_as(doc, true);
        self.result_title = Some(tr(Id::OutputTitle).to_string());
        self.output_window = true;
        self.update_title();
        self.paint_all();
    }

    /// 出力の文字列を、文書の末尾に足す。元に戻すの記録に入れず、変更の印も付けない。
    /// 改行は、文書の入力改行コードにそろえる。キャレットが末尾にあるときだけ、末尾へ送る(見える所までスクロールする)
    pub(crate) fn append_output(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let doc = &self.editor.doc;
        let text = normalize_eol_with(text, doc.input_eol, doc.buffer.eol_mode());
        let sel = self.editor.selection();
        let follow = sel.is_empty() && sel.caret == doc.buffer.len_bytes();
        if let Some((before, out)) = self.exec(|e, _| e.append_untracked(&text)) {
            self.after_command(before, out, follow);
        } else {
            // 描画前(レイアウト未確定)でも本文へ追記する
            self.editor.append_untracked(&text);
            self.on_text_changed();
            self.sync_after_append(false, false);
        }
    }

    /// 頭の行・終わりの行を足す。末尾が行の途中なら(手で書いた文字などで)、改行を先に入れる
    fn append_output_lines(&mut self, text: &str) {
        let buf = &self.editor.doc.buffer;
        let at_line_start = buf.line_start(buf.len_lines() - 1) == buf.len_bytes();
        if at_line_start {
            self.append_output(text);
        } else {
            let eol = self.editor.doc.input_eol.as_str();
            self.append_output(&format!("{eol}{text}"));
        }
    }

    /// アウトプットのヘッダ行(作業フォルダー行と実行コマンド行)を追記する
    pub(crate) fn append_exec_header(&mut self, plan: &ExecPlan) {
        let eol = self.editor.doc.input_eol.as_str();
        let text = exec::header_text(plan.work_dir.as_deref(), &plan.command, eol);
        self.append_output_lines(&text);
    }

    /// アウトプットのフッタ行(終了コード・中止・打ち切り)を追記する。出力が行の途中で終わっていれば先に改行する
    pub(crate) fn append_exec_footer(&mut self, end: ExecEnd) {
        let eol = self.editor.doc.input_eol.as_str();
        let text = exec::footer_text(end, eol);
        self.append_output_lines(&text);
    }

    // ---- 編集中の文書に入れる ----

    /// 出力 `text` で、本文の `range` を置き換える(1 回の編集。元に戻すは 1 回)。改行は入力改行コードにそろえる。
    /// 置き換えたあとは、入れた文字列の終わりにキャレットを置く。入れられなければ false
    pub(crate) fn insert_exec_output(&mut self, range: Range<usize>, text: &str) -> bool {
        let doc = &self.editor.doc;
        let text = normalize_eol_with(text, doc.input_eol, doc.buffer.eol_mode());
        let after = range.start + text.len();
        match self.exec(|e, _| e.replace_range(range, &text, Selection::at(after))) {
            Some((before, out)) if out.edited => {
                self.after_command(before, out, true);
                true
            }
            _ => false,
        }
    }

    /// ハブからの通知: 出力をアウトプットウィンドウへ回した理由などをステータスバーに表示する
    /// (キーマクロが出力挿入を待機中の場合は、挿入失敗としてマクロを停止する)
    pub(crate) fn exec_notice(&mut self, text: &str) {
        self.show_status_notice(text.to_string());
        self.macro_exec_ended(false);
    }

    /// ハブからの通知: 起動失敗をステータスバーに表示する
    pub(crate) fn exec_failed(&mut self, reason: &str) {
        self.show_status_notice(trf(Id::ExecFailed, &[reason]));
        self.macro_exec_ended(false);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/exec_ui/tests.rs"]
mod tests;
