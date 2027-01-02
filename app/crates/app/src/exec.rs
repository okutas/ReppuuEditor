//! 外部コマンド実行における UI 非依存のロジック。
//!
//! 作業フォルダーの決定、`cmd.exe` に渡す引数行、標準入力の内容と文字コード、出力バイト列のデコード規則
//! (チャンク境界で分断された文字・BOM・CR の繰り越し)、64MB の打ち切り、アウトプットのヘッダ・フッタ行、
//! 編集中文書への挿入範囲、ダイアログ既定値と履歴管理を扱う。
//! OS 呼び出しは `reppuu_platform` の `ProcessRunner` に委譲する。
//! UI スレッドとの連携(ウィンドウ・ハブの動作)は `exec_ui.rs` を参照。

use std::fmt::Write as _;
use std::io::{ErrorKind, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_config::{ExecHistory, ExecSettings, Id, push_word, tr, trf};
use reppuu_core::{CharCode, Decoder, Encoder};
use reppuu_platform::{
    EXEC_CHARSET_COUNT, ExecDialogSpec, ExecDialogValues, FileFilter, ProcessControl, ProcessSpec,
};
use reppuu_search::grep::{FOLDER_MARK, QUOTE};

/// 起動するプログラム(コマンドの行は、これの `/S /C` に渡す)
pub(crate) const CMD_PROGRAM: &str = "cmd.exe";
/// `cmd.exe` に渡すスイッチ(`/S` は、行の最初と最後の引用符だけを外す。`/C` は、実行して終わる)
const CMD_SWITCHES: &str = "/S /C";
/// 1 回の実行で受け取る出力の上限(バイト)
pub(crate) const OUTPUT_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
/// 出力を 1 回に読むバイト数
const READ_BLOCK_BYTES: usize = 64 * 1024;
/// アウトプットの 2 行目(実行したコマンド)の頭
const COMMAND_PREFIX: &str = "> ";
/// 終了コードを取れなかったときに、終わりの行に出す文字
const UNKNOWN_EXIT_CODE: &str = "?";
/// 実行ファイルを選ぶダイアログの種類の書き方(`;` で区切って並べる)と、すべてのファイル
const EXE_PATTERN: &str = "*.exe;*.com;*.bat;*.cmd";
const ALL_PATTERN: &str = "*.*";

/// ダイアログで選べる文字コード(並びは、ダイアログの選択の番号と同じ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExecCharset {
    /// SJIS(Windows のコードページ 932)
    Sjis,
    /// UTF-16(リトルエンディアン)
    Utf16,
    Utf8,
}

impl ExecCharset {
    /// ダイアログの並び
    pub(crate) const ALL: [ExecCharset; EXEC_CHARSET_COUNT] =
        [ExecCharset::Sjis, ExecCharset::Utf16, ExecCharset::Utf8];

    /// 変換に使う文字コード
    pub(crate) fn code(self) -> CharCode {
        match self {
            ExecCharset::Sjis => CharCode::Sjis,
            ExecCharset::Utf16 => CharCode::Utf16Le,
            ExecCharset::Utf8 => CharCode::Utf8,
        }
    }

    /// 名前(ステータスバーの名前。履歴に書く)
    pub(crate) fn name(self) -> String {
        self.code().status_name().into_owned()
    }

    /// 名前から。知らない名前は SJIS
    pub(crate) fn from_name(name: &str) -> ExecCharset {
        Self::ALL
            .into_iter()
            .find(|c| c.name() == name)
            .unwrap_or(ExecCharset::Sjis)
    }

    /// ダイアログの選択の番号から。範囲の外は SJIS
    pub(crate) fn from_index(index: usize) -> ExecCharset {
        Self::ALL.get(index).copied().unwrap_or(ExecCharset::Sjis)
    }

    /// ダイアログの選択の番号
    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// 出力を入れる先
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExecTarget {
    /// アウトプットウィンドウの末尾
    Output,
    /// 編集中の文書。終わるまで待って、`range` を出力で置き換える(`generation` は始めたときの本文の世代)
    Editor {
        range: Range<usize>,
        generation: u64,
    },
}

/// 実行リクエスト(ダイアログの値と開始ウィンドウの状態から確定したもの)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExecPlan {
    /// `$` を展開したあとのコマンド
    pub command: String,
    pub work_dir: Option<PathBuf>,
    /// 出力を受け取るか
    pub capture: bool,
    /// 出力を受け取る文字コード
    pub charset: ExecCharset,
    /// 標準入力に送るバイト列(送らなければ None)
    pub stdin: Option<Vec<u8>>,
    /// 出力を入れる先(出力を受け取らないときは使わない)
    pub target: ExecTarget,
}

/// `cmd.exe` に渡す引数の全体: `/S /C "コマンド"`
pub(crate) fn cmd_arguments(command: &str) -> String {
    format!("{CMD_SWITCHES} \"{command}\"")
}

/// 実行リクエストからプロセス起動指定を作成する
pub(crate) fn process_spec(plan: &ExecPlan) -> ProcessSpec {
    ProcessSpec {
        program: CMD_PROGRAM.to_string(),
        arguments: cmd_arguments(&plan.command),
        work_dir: plan.work_dir.clone(),
        capture: plan.capture,
        stdin: plan.stdin.clone(),
    }
}

/// 作業フォルダーの既定(「作業フォルダー」のチェックが切のとき): 文書にパスがあればそのフォルダー、
/// 無ければ「開く」のダイアログが最初に出すフォルダー、それも無ければ今のプロセスのフォルダー
pub(crate) fn default_work_dir(
    doc_folder: Option<PathBuf>,
    dialog_start: Option<PathBuf>,
    process_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    doc_folder.or(dialog_start).or(process_dir)
}

/// 作業フォルダー: チェックが入のときは欄のフォルダー(前後の空白は除く。フォルダーでなければ None)、
/// 切のときは `default`。欄は、特殊文字を展開しない
pub(crate) fn choose_work_dir(
    use_dir: bool,
    typed: &str,
    default: Option<PathBuf>,
    is_dir: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if !use_dir {
        return default;
    }
    let typed = typed.trim();
    (!typed.is_empty() && is_dir(Path::new(typed))).then(|| PathBuf::from(typed))
}

/// ダイアログで「実行」を押したときの検査。エラーメッセージがあればダイアログを閉じずに表示する
/// (作業フォルダーが入で、欄のフォルダーが無いとき)
pub(crate) fn check_values(
    values: &ExecDialogValues,
    is_dir: impl Fn(&Path) -> bool,
) -> Option<String> {
    (values.use_dir && choose_work_dir(true, &values.dir, None, is_dir).is_none())
        .then(|| tr(Id::ExecDirNotFound).to_string())
}

/// 標準入力に送る範囲: 選択があればその範囲、無ければ文書の全体(`len` は本文のバイト数)
pub(crate) fn stdin_range(selection: Range<usize>, len: usize) -> Range<usize> {
    if selection.is_empty() {
        0..len
    } else {
        selection
    }
}

/// 出力を編集中の文書に入れるときの、置き換える範囲(入れる場合の 4 つのうち、矩形選択を除く 3 つ):
/// 選択していれば選択、選択が無くて標準入力に送らなければキャレットの位置(長さ 0)、選択が無くて標準入力に送れば文書の全体
pub(crate) fn insert_range(selection: Range<usize>, len: usize, sends_stdin: bool) -> Range<usize> {
    if selection.is_empty() && sends_stdin {
        0..len
    } else {
        selection
    }
}

/// 標準入力に送る文字列を、`charset` のバイト列にする(表せない文字は `?`。BOM は付けない)
pub(crate) fn encode_stdin(text: &str, charset: ExecCharset) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    Encoder::new(charset.code(), false).encode(text, true, &mut out);
    out
}

/// 出力バイト列を文字列へデコードするデコーダ。
/// ブロック境界で分断された文字(SJIS の 2 バイト・UTF-8 多バイト・UTF-16 の 2 バイトやサロゲートペア)は
/// 次ブロックと連結して復号し、先頭 BOM は除去する。CR で終わるブロックは後続の LF と改行を割らないよう繰り越す
pub(crate) struct OutputDecoder {
    decoder: Decoder,
    /// 前ブロック末尾の CR を繰り越しているか
    held_cr: bool,
}

impl OutputDecoder {
    pub(crate) fn new(charset: ExecCharset) -> Self {
        Self {
            decoder: Decoder::new(charset.code()),
            held_cr: false,
        }
    }

    /// 続きのバイト列を文字にする
    pub(crate) fn push(&mut self, bytes: &[u8]) -> String {
        let mut text = String::new();
        self.decoder.decode(bytes, false, &mut text);
        self.join_cr(text, false)
    }

    /// 読み終わり。持ち越している分(途中で終わった文字・CR)を出す
    pub(crate) fn finish(&mut self) -> String {
        let mut text = String::new();
        self.decoder.decode(&[], true, &mut text);
        self.join_cr(text, true)
    }

    fn join_cr(&mut self, text: String, last: bool) -> String {
        let mut out = if std::mem::take(&mut self.held_cr) {
            format!("\r{text}")
        } else {
            text
        };
        if !last && out.ends_with('\r') {
            out.pop();
            self.held_cr = true;
        }
        out
    }
}

/// 読んだ `chunk_len` バイトのうち、上限 `limit` までに収まるバイト数と、超えたか。`total` はここまでに受け取ったバイト数
pub(crate) fn clip_to_limit(total: u64, chunk_len: usize, limit: u64) -> (usize, bool) {
    let room = limit.saturating_sub(total);
    if (chunk_len as u64) <= room {
        (chunk_len, false)
    } else {
        (room as usize, true)
    }
}

/// 実行の終わり方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExecEnd {
    /// 終わった(終了コード。取れなければ None)
    Exit(Option<i32>),
    /// 中止した
    Canceled,
    /// 出力が上限を超えたので、打ち切った
    CutOff,
}

/// 読み取りスレッドから UI スレッドへの通知
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExecMsg {
    /// デコード済みの出力文字列
    Text(String),
    /// 終了(最後の通知)
    Finished(ExecEnd),
}

/// 出力を、終わりまで(または中止・上限まで)読んで、文字に直して `send` に渡す。最後に `Finished` を渡す。
/// `canceled` が立ったら、読み残しを捨てて終える。上限を超えたら、プロセスを止めて、そこまでを渡す
pub(crate) fn read_output(
    output: &mut dyn Read,
    control: &dyn ProcessControl,
    charset: ExecCharset,
    canceled: &AtomicBool,
    limit: u64,
    send: &mut dyn FnMut(ExecMsg),
) {
    let mut decoder = OutputDecoder::new(charset);
    let mut buf = vec![0u8; READ_BLOCK_BYTES];
    let mut total = 0u64;
    let mut cut = false;
    while !canceled.load(Ordering::Acquire) {
        let n = match output.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // パイプが壊れた(終了済みプロセスの読み取り側など)場合はそこで打ち切る
            Err(_) => break,
        };
        let (usable, exceeded) = clip_to_limit(total, n, limit);
        total += usable as u64;
        let text = decoder.push(&buf[..usable]);
        if !text.is_empty() {
            send(ExecMsg::Text(text));
        }
        if exceeded {
            cut = true;
            control.kill();
            break;
        }
    }
    let canceled_now = canceled.load(Ordering::Acquire);
    // 中止したときは、止めたあとの読み残しの途中の文字を出さない
    if !canceled_now {
        let tail = decoder.finish();
        if !tail.is_empty() {
            send(ExecMsg::Text(tail));
        }
    }
    let code = control.wait();
    let end = if canceled_now {
        ExecEnd::Canceled
    } else if cut {
        ExecEnd::CutOff
    } else {
        ExecEnd::Exit(code)
    };
    send(ExecMsg::Finished(end));
}

/// アウトプットのヘッダ行: `◎"作業フォルダー"` と `> 展開したコマンド`(どちらも `eol` 終端)。
/// 作業フォルダー行は、出力内の相対パスをタグジャンプが解決するためのもの
pub(crate) fn header_text(work_dir: Option<&Path>, command: &str, eol: &str) -> String {
    let mut out = String::new();
    if let Some(dir) = work_dir {
        let _ = write!(out, "{FOLDER_MARK}{QUOTE}{}{QUOTE}{eol}", dir.display());
    }
    let _ = write!(out, "{COMMAND_PREFIX}{command}{eol}");
    out
}

/// アウトプットのフッタ行(`eol` 終端): 終了コード・中止・打ち切り
pub(crate) fn footer_text(end: ExecEnd, eol: &str) -> String {
    let line = match end {
        ExecEnd::Exit(code) => {
            let code = code.map_or_else(|| UNKNOWN_EXIT_CODE.to_string(), |c| c.to_string());
            trf(Id::ExecEndExit, &[&code])
        }
        ExecEnd::Canceled => tr(Id::ExecEndCanceled).to_string(),
        ExecEnd::CutOff => tr(Id::ExecEndCutOff).to_string(),
    };
    format!("{line}{eol}")
}

/// 履歴・選択から、ダイアログの最初の値を作る。コマンドと作業フォルダーの欄は、履歴の 1 つ目
pub(crate) fn dialog_values(exec: &ExecHistory) -> ExecDialogValues {
    let s = exec.settings.clone().unwrap_or_default();
    ExecDialogValues {
        command: exec.commands.first().cloned().unwrap_or_default(),
        capture: s.capture,
        capture_charset: ExecCharset::from_name(&s.capture_encoding).index(),
        to_editor: s.to_editor,
        stdin: s.stdin,
        stdin_charset: ExecCharset::from_name(&s.stdin_encoding).index(),
        use_dir: s.use_dir,
        dir: exec.dirs.first().cloned().unwrap_or_default(),
    }
}

/// ダイアログの値から、覚える選択を作る
pub(crate) fn settings_of(values: &ExecDialogValues) -> ExecSettings {
    ExecSettings {
        capture: values.capture,
        capture_encoding: ExecCharset::from_index(values.capture_charset).name(),
        to_editor: values.to_editor,
        stdin: values.stdin,
        stdin_encoding: ExecCharset::from_index(values.stdin_charset).name(),
        use_dir: values.use_dir,
    }
}

/// 実行したときに覚える: 展開する前のコマンド、作業フォルダー(チェックが入のときだけ)を履歴の先頭に、選択を履歴の選択に。
/// 履歴が変わったら true
pub(crate) fn remember(exec: &mut ExecHistory, values: &ExecDialogValues) -> bool {
    let mut changed = push_word(&mut exec.commands, values.command.trim());
    if values.use_dir {
        changed |= push_word(&mut exec.dirs, values.dir.trim());
    }
    let settings = settings_of(values);
    if exec.settings.as_ref() != Some(&settings) {
        exec.settings = Some(settings);
        changed = true;
    }
    changed
}

/// ダイアログの指定(文言と履歴と、最初の値)。`browse_exe_folder`・`browse_dir_folder` は、「...」で選ぶダイアログの最初のフォルダー
pub(crate) fn dialog_spec(
    exec: &ExecHistory,
    browse_exe_folder: Option<PathBuf>,
    browse_dir_folder: Option<PathBuf>,
) -> ExecDialogSpec {
    let filter = |label: &str, pattern: &str| FileFilter {
        name: format!("{label} ({pattern})"),
        pattern: pattern.to_string(),
    };
    ExecDialogSpec {
        title: tr(Id::ExecDlgTitle).to_string(),
        command_label: tr(Id::ExecDlgCommand).to_string(),
        note: tr(Id::ExecDlgNote).to_string(),
        capture_label: tr(Id::ExecDlgCapture).to_string(),
        to_output_label: tr(Id::ExecDlgToOutput).to_string(),
        to_editor_label: tr(Id::ExecDlgToEditor).to_string(),
        stdin_label: tr(Id::ExecDlgStdin).to_string(),
        dir_label: tr(Id::ExecDlgDir).to_string(),
        charsets: ExecCharset::ALL.map(ExecCharset::name),
        commands: exec.commands.clone(),
        dirs: exec.dirs.clone(),
        ok_text: tr(Id::ExecDlgRun).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        browse_exe_title: tr(Id::ExecDlgBrowseExeTitle).to_string(),
        browse_exe_filters: vec![
            filter(tr(Id::ExecDlgExeFilter), EXE_PATTERN),
            filter(reppuu_view::strings::filter_all(), ALL_PATTERN),
        ],
        browse_exe_folder,
        browse_dir_title: tr(Id::ExecDlgBrowseDirTitle).to_string(),
        browse_dir_folder,
        values: dialog_values(exec),
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/exec/tests.rs"]
mod tests;
