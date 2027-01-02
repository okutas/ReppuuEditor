//! キーマクロの記録・保存・読み込みに関するウィンドウ操作。
//! 手順・引数定義・ファイル形式・格納先は `keymacro.rs`。

use std::path::PathBuf;

use reppuu_config::{self as cfg, Id, Key, tr, trf};
use reppuu_core::{Command, MoveKind as M};
use reppuu_platform::{DialogSpec, FileFilter};
use reppuu_search::Direction;

use crate::app::Win;
use crate::cmdnames::row_of_command;
use crate::edit::Notice;
use crate::grep_panel::GrepValues;
use crate::keymacro::{self, ArgValue, LINES_ARG, Step};
use crate::keymap::{AppCommand, MacroOp};

/// 記録を書くファイルの名前
const RECORDED_FILE: &str = "recorded.rkm";
/// キーマクロのファイルの拡張子とパターン
const MACRO_EXT: &str = "rkm";
const MACRO_PATTERN: &str = "*.rkm";

/// ページ・半ページの移動なら、半ページか(ページなら偽)。ページ・半ページの移動でなければ None
pub(crate) fn page_move_is_half(cmd: AppCommand) -> Option<bool> {
    let kind = match cmd {
        AppCommand::Edit(Command::Move { kind, .. } | Command::BoxMove(kind)) => kind,
        _ => return None,
    };
    match kind {
        M::PageUp | M::PageDown => Some(false),
        M::HalfPageUp | M::HalfPageDown => Some(true),
        _ => None,
    }
}

impl Win {
    /// マクロフォルダー(設定 `macro.folder`。相対パスは設定のフォルダーから)。決まらなければ None
    fn macro_folder(&self) -> Option<PathBuf> {
        let text = self.settings_values.text(Key::MacroFolder).trim();
        if text.is_empty() {
            return None;
        }
        let path = PathBuf::from(text);
        if path.is_absolute() {
            Some(path)
        } else {
            self.config_loc.as_ref().map(|loc| loc.dir().join(path))
        }
    }

    /// ほかのウィンドウが記録している
    pub(crate) fn macro_recording_elsewhere(&self) -> bool {
        keymacro::recording_by().is_some_and(|key| key != self.key)
    }

    /// 記録の開始・終了(ツール(T) の「キーマクロ」)。ほかのウィンドウが記録している間は始められない
    pub(crate) fn toggle_key_macro_record(&mut self) {
        if self.macro_recording {
            self.finish_macro_recording();
        } else if !self.macro_recording_elsewhere() {
            keymacro::begin_recording(self.key);
            self.macro_recording = true;
            self.after_macro_recording_changed();
        }
    }

    /// 記録を終了し、格納した手順をマクロフォルダーの `recorded.rkm` に書き出す。失敗時はステータスバーに通知し、内容は保持する。
    /// 未記録なら何もしない(記録中ウィンドウのクローズ時にも呼ぶ)
    pub(crate) fn finish_macro_recording(&mut self) {
        if !self.macro_recording {
            return;
        }
        let notice = self.end_macro_recording();
        self.after_macro_recording_changed();
        if let Some(text) = notice {
            self.show_status_notice(text);
        }
    }

    /// 記録を終了して内容を書き出す(UI は操作しない。クローズ処理でも使用)。失敗時は通知メッセージを返す
    pub(crate) fn end_macro_recording(&mut self) -> Option<String> {
        if !self.macro_recording {
            return None;
        }
        keymacro::end_recording();
        self.macro_recording = false;
        let Some(folder) = self.macro_folder() else {
            return Some(tr(Id::MacroNoFolder).to_string());
        };
        let path = folder.join(RECORDED_FILE);
        let text = keymacro::steps_text(&keymacro::steps());
        cfg::write_atomic(&*self.file_store, &path, text.as_bytes())
            .err()
            .map(|e| {
                trf(
                    Id::MacroWriteFailed,
                    &[&path.display().to_string(), &e.to_string()],
                )
            })
    }

    /// 記録を始めた・終えたあとの表示: 題とタブ、ステータスバーの欄、メニューの文言
    fn after_macro_recording_changed(&mut self) {
        self.update_title();
        self.tabs_changed();
        self.menu_synced = None;
        self.repaint_status();
    }

    /// 手順を記録する(記録しているウィンドウだけ)
    fn record_step(&mut self, step: Step) {
        if self.macro_recording {
            keymacro::push_step(step);
        }
    }

    /// 引数つきの手順を記録する
    pub(crate) fn record_args(&mut self, cmd: AppCommand, args: Vec<(&str, ArgValue)>) {
        if !self.macro_recording {
            return;
        }
        let args = args
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        self.record_step(Step::Args { cmd, args });
    }

    /// 文字の入力を記録する(続く文字の入力は 1 つの手順にまとめる)
    pub(crate) fn record_text(&mut self, text: &str) {
        if self.macro_recording && !text.is_empty() {
            keymacro::push_text(text);
        }
    }

    /// 今の検索の条件(検索・置換・該当行のマークの手順の引数)
    pub(crate) fn search_args(&self) -> Vec<(&'static str, ArgValue)> {
        vec![
            ("query", ArgValue::Text(self.search.query.clone())),
            ("case", ArgValue::Bool(self.search.opts.case_sensitive)),
            ("word", ArgValue::Bool(self.search.opts.whole_word)),
            ("regex", ArgValue::Bool(self.search.opts.regex)),
            ("message", ArgValue::Bool(self.search.show_message)),
            ("wrap", ArgValue::Bool(self.search.wrap)),
        ]
    }

    /// 今の検索の条件で、次を検索・前を検索したことを記録する
    pub(crate) fn record_find(&mut self, dir: Direction) {
        let cmd = match dir {
            Direction::Forward => AppCommand::FindNext,
            Direction::Backward => AppCommand::FindPrev,
        };
        let args = self.search_args();
        self.record_args(cmd, args);
    }

    /// 手順だけの行(パネル・ダイアログで実行した操作)を、引数つきで記録する
    pub(crate) fn record_op(&mut self, op: MacroOp, args: Vec<(&str, ArgValue)>) {
        self.record_args(AppCommand::MacroStep(op), args);
    }

    /// Grep・Grep 置換(`values.with` があるとき)を、パネルの値すべてを引数にして記録する
    pub(crate) fn record_grep(&mut self, values: &GrepValues) {
        if !self.macro_recording {
            return;
        }
        let g = &values.grep;
        let num = |n: u8| ArgValue::Int(i64::from(n));
        let mut args = vec![
            ("query", ArgValue::Text(values.query.clone())),
            ("case", ArgValue::Bool(values.opts.case_sensitive)),
            ("word", ArgValue::Bool(values.opts.whole_word)),
            ("regex", ArgValue::Bool(values.opts.regex)),
            ("folders", ArgValue::Text(values.dirs.clone())),
            ("files", ArgValue::Text(values.files.clone())),
            (
                "exclude_files",
                ArgValue::Text(values.exclude_files.clone()),
            ),
            (
                "exclude_folders",
                ArgValue::Text(values.exclude_dirs.clone()),
            ),
            ("exclude_regex", ArgValue::Bool(g.exclude_regex)),
            ("subfolders", ArgValue::Bool(g.subfolders)),
            ("default_folder", ArgValue::Bool(g.default_folder)),
            ("output", num(g.output)),
            ("format", num(g.format)),
            ("first_only", ArgValue::Bool(g.first_only)),
            ("per_folder", ArgValue::Bool(g.per_folder)),
            ("base_folder", ArgValue::Bool(g.base_folder)),
            ("encoding", ArgValue::Text(g.encoding.clone())),
            ("this_file", ArgValue::Bool(values.this_file)),
        ];
        let op = match &values.with {
            Some(with) => {
                args.push(("with", ArgValue::Text(with.clone())));
                args.push(("clipboard", ArgValue::Bool(g.paste)));
                args.push(("backup", ArgValue::Bool(g.backup)));
                MacroOp::GrepReplace
            }
            None => MacroOp::Grep,
        };
        self.record_op(op, args);
    }

    /// `run_command` の外側の 1 回で関門を通ったコマンドを記録する(記録の列が ○ のものだけ)
    pub(crate) fn record_command(&mut self, cmd: AppCommand) {
        if !self.macro_recording || !row_of_command(cmd).is_some_and(|row| row.record) {
            return;
        }
        match cmd {
            // 検索語が無いときは検索パネルを開くだけなので、記録しない
            AppCommand::FindNext | AppCommand::FindPrev if self.search.query.is_empty() => {}
            AppCommand::FindNext => self.record_find(Direction::Forward),
            AppCommand::FindPrev => self.record_find(Direction::Backward),
            _ => match page_move_is_half(cmd) {
                // ページ・半ページの移動は、記録したときの画面の行数(半ページはその半分)を `lines` にする
                Some(half) => {
                    let rows = self.geometry().map_or(1, |g| g.full_rows()).max(1);
                    let lines = if half { (rows / 2).max(1) } else { rows };
                    self.record_args(
                        cmd,
                        vec![(
                            LINES_ARG,
                            ArgValue::Int(i64::try_from(lines).unwrap_or(i64::MAX)),
                        )],
                    );
                }
                None => self.record_step(Step::Command(cmd)),
            },
        }
    }

    /// 保存ダイアログを表示し、格納中の手順を選択したファイルへ書き出す(ツール(T) →「キーマクロ」→「保存」)
    pub(crate) fn key_macro_save(&mut self) {
        let spec = self.macro_dialog_spec(tr(Id::MacroSaveTitle));
        let path = match self.file_dialog.save_file_with(self.owner(), &spec) {
            Ok(Some(o)) => o.path,
            Ok(None) => return,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                return;
            }
        };
        let text = keymacro::steps_text(&keymacro::steps());
        if let Err(e) = cfg::write_atomic(&*self.file_store, &path, text.as_bytes()) {
            self.notices.push(Notice::Error(trf(
                Id::MacroWriteFailed,
                &[&path.display().to_string(), &e.to_string()],
            )));
        }
    }

    /// 読み込みダイアログを表示し、選択ファイルの内容で格納先を置き換える(実行はしない)。
    /// 解釈できない行があればその行番号を通知し、既存の内容は変更しない
    pub(crate) fn key_macro_load(&mut self) {
        let spec = self.macro_dialog_spec(tr(Id::MacroLoadTitle));
        let path = match self.file_dialog.open_files_with(self.owner(), &spec) {
            Ok(Some(o)) => match o.paths.into_iter().next() {
                Some(path) => path,
                None => return,
            },
            Ok(None) => return,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                return;
            }
        };
        let shown = path.display().to_string();
        let text = match cfg::read_text(&path) {
            Ok(Some(text)) => text,
            Ok(None) => {
                self.notices
                    .push(Notice::Error(trf(Id::FileMissingNotice, &[&shown])));
                return;
            }
            Err(e) => {
                self.notices.push(Notice::Error(trf(
                    Id::MacroReadFailed,
                    &[&shown, &e.to_string()],
                )));
                return;
            }
        };
        match keymacro::parse_steps(&text) {
            Ok(steps) => keymacro::set_steps(steps),
            Err(line) => self.notices.push(Notice::Message(trf(
                Id::MacroLineUnreadable,
                &[&line.to_string()],
            ))),
        }
    }

    /// 保存・読み込み用ファイルダイアログの指定(種類は「キーマクロ (*.rkm)」。初期フォルダーはマクロフォルダー。
    /// フォルダーが存在しなければ作成せず OS の既定に任せる)
    fn macro_dialog_spec(&self, title: &str) -> DialogSpec {
        DialogSpec {
            title: title.to_string(),
            filters: vec![FileFilter {
                name: tr(Id::MacroFileType).to_string(),
                pattern: MACRO_PATTERN.to_string(),
            }],
            folder: self.macro_folder().filter(|folder| folder.is_dir()),
            default_ext: Some(MACRO_EXT.to_string()),
            ..DialogSpec::default()
        }
    }
}
