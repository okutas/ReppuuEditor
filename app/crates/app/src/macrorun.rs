//! キーマクロの実行。記録・保存・読み込みは `macrorec.rs`、手順・引数定義は `keymacro.rs`。
//!
//! 格納された手順を 1 つずつ、記録時と同じ経路(コマンドディスパッチ・文字入力・パネルボタン処理)で実行する。
//! バックグラウンド処理・読み込み・通知表示の完了待ちが発生する手順では一度イベント処理を抜け、
//! 完了通知箇所(`macro_resume`・`macro_load_finished`・`macro_exec_ended`)から再開する。
//! 中断契機は `macro_fail`(手順失敗)・`macro_cancel_by_user`(Esc)・`macro_stop_on_close`(ウィンドウ終了)。
//! 実行中、このウィンドウは Esc 以外の入力(キー・マウス・メニュー・ツールバー・ファンクションキーバー)を受け付けない。

use reppuu_config::{GrepSettings, Id, tr, trf};
use reppuu_platform::ExecDialogValues;
use reppuu_search::SearchOptions;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};

use crate::app::Win;
use crate::edit::Notice;
use crate::grep_panel::GrepValues;
use crate::keymacro::{self, ArgValue, LINES_ARG, Step, UNIT_WRAPPED, arg_bool, arg_int, arg_text};
use crate::keymap::{AppCommand, MacroOp};
use crate::macrorec::page_move_is_half;

/// 実行中の状態(手順スナップショットと進行位置)
pub(crate) struct MacroRun {
    /// 実行する手順(開始時点のコピー。実行中に格納先が書き換わってもこのコピーで実行する)
    steps: Vec<Step>,
    /// 次に行う手順の番号(0 から)。手順を始めたら増やすので、行っている手順の番号(1 から)でもある
    next: usize,
    /// 手順を実行中(この間に届いた通知は後続手順の判定に使わず、中止フラグだけ立てる)
    in_step: bool,
    /// 手順の最中に、できなかった印が付いた
    failed: bool,
    /// 手順を行っている間、画面を描かない(描くのは、待つ手順の前と、終わり・止めたとき)
    quiet: bool,
    /// ページ・半ページの移動の行数(`lines` を指定した手順の間だけ)
    page_rows: Option<usize>,
    /// 出力を編集中の文書に入れる外部コマンドが終わるのを待っている
    exec_wait: bool,
    /// 開き直しの手順のあと、読み込みが終わるのを待っている
    expect_load: bool,
    /// 開き直しの読み込みが終わった
    load_done: bool,
}

impl MacroRun {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps,
            next: 0,
            in_step: false,
            failed: false,
            quiet: false,
            page_rows: None,
            exec_wait: false,
            expect_load: false,
            load_done: false,
        }
    }
}

/// 開き直しのコマンドか
fn is_reopen(cmd: AppCommand) -> bool {
    matches!(
        cmd,
        AppCommand::Reopen(_) | AppCommand::ReopenSame | AppCommand::ReopenCodePage
    )
}

/// Esc の押下か
fn is_escape(event: &KeyEvent) -> bool {
    event.state == ElementState::Pressed
        && matches!(event.logical_key, Key::Named(NamedKey::Escape))
}

/// ページ・半ページの移動で、手順の行数 `lines`(0 より大きいとき)から、移動の計算に渡すページの行数を決める
/// (半ページは、行数が半分になるので、2 倍にして渡す)
fn page_rows_for(lines: i64, half: bool) -> Option<usize> {
    let lines = usize::try_from(lines).ok().filter(|n| *n > 0)?;
    Some(if half { lines.saturating_mul(2) } else { lines })
}

impl Win {
    /// キーマクロを実行している
    pub(crate) fn macro_running(&self) -> bool {
        self.macro_run.is_some()
    }

    /// 手順を行っている間は、画面を描かない
    pub(crate) fn macro_quiet(&self) -> bool {
        self.macro_run.as_ref().is_some_and(|run| run.quiet)
    }

    /// ページ・半ページの移動に使う行数の指定(あれば)
    pub(crate) fn macro_page_rows(&self) -> Option<usize> {
        self.macro_run.as_ref().and_then(|run| run.page_rows)
    }

    /// 実行エントリポイント(ツール(T) →「キーマクロ」→「実行」)。手順が空・記録中・実行中なら開始しない
    pub(crate) fn key_macro_run(&mut self) {
        if self.macro_run.is_some() || self.macro_recording || self.macro_recording_elsewhere() {
            return;
        }
        let steps = keymacro::steps();
        if steps.is_empty() {
            return;
        }
        self.macro_run = Some(MacroRun::new(steps));
        self.macro_status = Some(tr(Id::MacroRunning).to_string());
        self.status_notice = None;
        self.menu_synced = None;
        self.macro_pump();
    }

    /// 手順を続ける。待つものがあれば、その終わりまで待つ。待つ手順を始めたときは、待つ前に画面を描く
    fn macro_pump(&mut self) {
        loop {
            let Some(run) = self.macro_run.as_ref() else {
                return;
            };
            if run.in_step || self.macro_busy() {
                return;
            }
            // 開き直しの手順のあと、読み込みが始まらなかった(断った・開けなかった)
            if run.expect_load && !run.load_done {
                self.macro_stop_at_step();
                return;
            }
            if run.next >= run.steps.len() {
                self.macro_end(None);
                return;
            }
            let step = run.steps[run.next].clone();
            self.macro_run_step(&step);
            let Some(run) = self.macro_run.as_ref() else {
                return;
            };
            if run.failed {
                self.macro_stop_at_step();
                return;
            }
            if self.macro_busy() {
                // 待つ手順: 待つ間に見える状態を、いま描いておく
                self.paint_all();
                return;
            }
        }
    }

    /// 手順 1 つを行う。始めた手順の番号を 1 つ進め、行っている間は画面を描かない
    fn macro_run_step(&mut self, step: &Step) {
        // 開き直しで文書(と元に戻すの記録)が替わったら、編集のまとめは切れているので、結び直す
        if !self.editor.history_chain_active() {
            self.editor.begin_history_chain();
        }
        if let Some(run) = self.macro_run.as_mut() {
            run.next += 1;
            run.in_step = true;
            run.quiet = true;
            run.failed = false;
            run.expect_load = false;
            run.load_done = false;
        }
        self.macro_exec_step(step);
        if let Some(run) = self.macro_run.as_mut() {
            run.in_step = false;
            run.quiet = false;
            run.page_rows = None;
        }
    }

    /// 手順の種類ごとの実行
    fn macro_exec_step(&mut self, step: &Step) {
        match step {
            Step::Command(cmd) => self.macro_command(*cmd),
            Step::Text(text) => {
                if self.editor.editable() {
                    self.on_text(text);
                } else {
                    self.macro_fail();
                }
            }
            Step::Args { cmd, args } => self.macro_args(*cmd, args),
        }
    }

    /// コマンドを、キーやメニューと同じ関門を通して行う。受け付けられなければ、できなかったことにする
    fn macro_command(&mut self, cmd: AppCommand) {
        if !self.run_command_checked(cmd) {
            self.macro_fail();
            return;
        }
        // 開き直しは、通知表示の後(イベント処理を抜けてから)に読み込みを開始するため、その完了を待つ
        if is_reopen(cmd)
            && let Some(run) = self.macro_run.as_mut()
        {
            run.expect_load = true;
        }
    }

    /// 引数つきの手順
    fn macro_args(&mut self, cmd: AppCommand, args: &[(String, ArgValue)]) {
        match cmd {
            AppCommand::FindNext | AppCommand::FindPrev => {
                if !self.macro_set_search(cmd, args) {
                    return;
                }
                self.macro_command(cmd);
            }
            AppCommand::MacroStep(op) => self.macro_op(op, cmd, args),
            // ページ・半ページの移動: 行数が指定されていれば、その行数で動く(0 は、いまの画面の行数)
            _ => {
                if let Some(half) = page_move_is_half(cmd) {
                    let rows = page_rows_for(arg_int(cmd, args, LINES_ARG), half);
                    if let Some(run) = self.macro_run.as_mut() {
                        run.page_rows = rows;
                    }
                }
                self.macro_command(cmd);
            }
        }
    }

    /// 検索の条件(検索語・大小・単語・正規表現・メッセージ・先頭から再検索)を、手順の引数の値にする。
    /// 検索語が空なら、検索できないので、できなかったことにして false
    fn macro_set_search(&mut self, cmd: AppCommand, args: &[(String, ArgValue)]) -> bool {
        let query = arg_text(cmd, args, "query");
        if query.is_empty() {
            self.macro_fail();
            return false;
        }
        let s = &mut self.search;
        s.query = query;
        s.opts = SearchOptions {
            case_sensitive: arg_bool(cmd, args, "case"),
            whole_word: arg_bool(cmd, args, "word"),
            regex: arg_bool(cmd, args, "regex"),
        };
        s.show_message = arg_bool(cmd, args, "message");
        s.wrap = arg_bool(cmd, args, "wrap");
        true
    }

    /// 手順だけの行(パネル・ダイアログで行う操作)。パネルは開かず、パネルのボタンと同じ処理を、引数の値で行う
    fn macro_op(&mut self, op: MacroOp, cmd: AppCommand, args: &[(String, ArgValue)]) {
        match op {
            MacroOp::ReplaceOne | MacroOp::ReplaceAll => {
                if !self.macro_set_search(cmd, args) {
                    return;
                }
                self.replace.with = arg_text(cmd, args, "with");
                self.replace.paste_clipboard = arg_bool(cmd, args, "clipboard");
                if op == MacroOp::ReplaceOne {
                    self.do_replace_one();
                } else {
                    self.replace.target =
                        usize::try_from(arg_int(cmd, args, "target")).unwrap_or(0);
                    self.replace.iterative = arg_bool(cmd, args, "iterative");
                    self.replace_all(arg_bool(cmd, args, "in_selection"));
                }
            }
            MacroOp::MarkLines => {
                if self.macro_set_search(cmd, args) {
                    self.mark_matching_lines();
                }
            }
            MacroOp::Grep | MacroOp::GrepReplace => {
                self.macro_grep(op == MacroOp::GrepReplace, cmd, args);
            }
            MacroOp::JumpToLine => {
                let line = arg_int(cmd, args, "line").max(1);
                let wrapped = arg_text(cmd, args, "unit") == UNIT_WRAPPED;
                self.jump_to_line_text(&line.to_string(), wrapped);
            }
            MacroOp::RunCommand => self.macro_run_command(cmd, args),
        }
    }

    /// Grep・Grep 置換: パネルの値すべてを引数から作り、パネルの「検索」と同じ処理で始める(検索場所の確かめは省く)。
    /// 結果ウィンドウへ出力するだけなので、完了は待たない
    fn macro_grep(&mut self, replace: bool, cmd: AppCommand, args: &[(String, ArgValue)]) {
        let output = |name: &str| u8::try_from(arg_int(cmd, args, name)).unwrap_or(0);
        let grep = GrepSettings {
            subfolders: arg_bool(cmd, args, "subfolders"),
            default_folder: arg_bool(cmd, args, "default_folder"),
            exclude_regex: arg_bool(cmd, args, "exclude_regex"),
            output: output("output"),
            format: output("format"),
            first_only: arg_bool(cmd, args, "first_only"),
            per_folder: arg_bool(cmd, args, "per_folder"),
            base_folder: arg_bool(cmd, args, "base_folder"),
            encoding: arg_text(cmd, args, "encoding"),
            backup: arg_bool(cmd, args, "backup"),
            paste: arg_bool(cmd, args, "clipboard"),
        };
        let values = GrepValues {
            query: arg_text(cmd, args, "query"),
            dirs: arg_text(cmd, args, "folders"),
            files: arg_text(cmd, args, "files"),
            exclude_files: arg_text(cmd, args, "exclude_files"),
            exclude_dirs: arg_text(cmd, args, "exclude_folders"),
            with: replace.then(|| arg_text(cmd, args, "with")),
            opts: SearchOptions {
                case_sensitive: arg_bool(cmd, args, "case"),
                whole_word: arg_bool(cmd, args, "word"),
                regex: arg_bool(cmd, args, "regex"),
            },
            grep,
            this_file: arg_bool(cmd, args, "this_file"),
        };
        // 開始できないときは必ず通知が出る
        let pushed = self.notices_pushed();
        self.grep_start(&values, false);
        if self.notices_pushed() != pushed {
            self.macro_fail();
        }
    }

    /// 外部コマンドの実行: ダイアログの値を引数から作り、ダイアログの「実行」と同じ処理で始める。
    /// 出力を編集中の文書に入れるときだけ、入れ終わるまで待つ(ほかは、始めたら次へ進む)
    fn macro_run_command(&mut self, cmd: AppCommand, args: &[(String, ArgValue)]) {
        let index = |name: &str| usize::try_from(arg_int(cmd, args, name)).unwrap_or(0);
        let values = ExecDialogValues {
            command: arg_text(cmd, args, "command"),
            capture: arg_bool(cmd, args, "capture"),
            capture_charset: index("capture_charset"),
            to_editor: arg_bool(cmd, args, "to_editor"),
            stdin: arg_bool(cmd, args, "stdin"),
            stdin_charset: index("stdin_charset"),
            use_dir: arg_bool(cmd, args, "use_dir"),
            dir: arg_text(cmd, args, "dir"),
        };
        if values.command.trim().is_empty() {
            self.macro_fail();
            return;
        }
        // 外部コマンドは、プロセスで同時に 1 つだけ
        if crate::exec_ui::exec_active() {
            self.show_status_notice(tr(Id::ExecRunning).to_string());
            self.macro_fail();
            return;
        }
        if let Some(message) = crate::exec::check_values(&values, std::path::Path::is_dir) {
            self.notices.push(Notice::Message(message));
            self.macro_fail();
            return;
        }
        let waits = self.start_exec(&values);
        if let Some(run) = self.macro_run.as_mut() {
            run.exec_wait = waits && !run.failed;
        }
    }

    // ---- 待機と再開・中止 ----

    /// 完了待ちがあるか: バックグラウンド処理(検索・すべて置換・該当行マークなど)、読み込み、確認応答、
    /// 未表示の通知、外部コマンド出力の挿入
    fn macro_busy(&self) -> bool {
        self.bg.is_some()
            || self.editor.is_busy()
            || !self.loader_idle()
            || self.pending_bulk.is_some()
            || self.pending_big.is_some()
            || self.pending_table.is_some()
            || self.filter_job.is_some()
            || self.notices.is_pending()
            || self.macro_run.as_ref().is_some_and(|run| run.exec_wait)
    }

    /// 待っていたものが終わったかもしれない所から呼ぶ。実行していなければ何もしない
    pub(crate) fn macro_resume(&mut self) {
        self.macro_pump();
    }

    /// 開き直しの読み込みが終わった(`pump_loader`)。続けるのは、そのあとの `macro_resume`
    pub(crate) fn macro_load_finished(&mut self) {
        if let Some(run) = self.macro_run.as_mut() {
            run.load_done = true;
        }
    }

    /// 出力を編集中の文書に入れる外部コマンドが終わった(`ok`)・入れられなかった・起動できなかった
    pub(crate) fn macro_exec_ended(&mut self, ok: bool) {
        let Some(run) = self.macro_run.as_mut() else {
            return;
        };
        if !run.exec_wait {
            return;
        }
        run.exec_wait = false;
        if ok {
            self.macro_pump();
        } else {
            self.macro_fail();
        }
    }

    /// 手順ができなかった(見つからない・置換できない・読み込みに失敗した、など)。実行していなければ何もしない。
    /// 手順を行っている最中は印だけを付け(止めるのは手順のあと)、待っている間なら、すぐ止める
    pub(crate) fn macro_fail(&mut self) {
        let Some(run) = self.macro_run.as_mut() else {
            return;
        };
        if run.in_step {
            run.failed = true;
        } else {
            self.macro_stop_at_step();
        }
    }

    /// いま行っている(または待っている)手順の番号(1 から)で止める
    fn macro_stop_at_step(&mut self) {
        let n = self.macro_run.as_ref().map_or(1, |run| run.next.max(1));
        self.macro_end(Some(n));
    }

    /// 実行を終了する。`stopped_at` があれば、その番号の手順で中止したことをステータスバーに通知する。
    /// 元に戻すのまとめを閉じ、画面を描き直す
    fn macro_end(&mut self, stopped_at: Option<usize>) {
        if self.macro_run.take().is_none() {
            return;
        }
        self.macro_status = None;
        self.editor.end_history_chain();
        if let Some(n) = stopped_at {
            self.status_notice = Some(trf(Id::MacroStopped, &[&n.to_string()]));
        }
        self.menu_synced = None;
        self.paint_all();
    }

    /// Esc: 実行を中止し、バックグラウンド処理を通常の Esc と同じ順で停止する(Grep・外部コマンド・タグ検索・差分・絞り込み・検索/すべて置換・読み込み)
    pub(crate) fn macro_cancel_by_user(&mut self) {
        self.macro_stop_at_step();
        let _ = self.cancel_grep()
            || self.cancel_exec()
            || self.stop_tag_job()
            || self.stop_diff()
            || self.stop_filter_job()
            || self.request_cancel_background()
            || self.cancel_running();
    }

    /// ウィンドウクローズ時(クローズ開始時および後始末)に実行を中止する。バックグラウンド処理は通常のクローズ経路で後始末する
    pub(crate) fn macro_stop_on_close(&mut self) {
        if self.macro_run.is_some() {
            self.macro_stop_at_step();
        }
    }

    /// 実行中に届いたウィンドウイベントを抑止するか。Esc 以外のキー・文字入力(IME)・
    /// マウス操作・ホイール・ファイルドロップを抑止する。Esc は実行を中止させる(イベント自体は消費する)
    pub(crate) fn macro_blocks_event(&mut self, event: &winit::event::WindowEvent) -> bool {
        use winit::event::WindowEvent as W;
        if self.macro_run.is_none() {
            return false;
        }
        match event {
            W::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if !*is_synthetic && is_escape(event) {
                    self.macro_cancel_by_user();
                }
                true
            }
            W::Ime(_)
            | W::MouseWheel { .. }
            | W::CursorMoved { .. }
            | W::MouseInput { .. }
            | W::DroppedFile(_) => true,
            _ => false,
        }
    }
}
