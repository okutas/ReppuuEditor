//! Grep パネル(検索・置換パネルと同じバー形式のコンポーネント)。
//!
//! 項目・並び・文言は Grep ダイアログに合わせた。条件・単語単位・大小・正規表現は「現在の検索」(ウィンドウ間共有)、
//! 検索場所・対象ファイル・除外欄は履歴の先頭から、チェック・ラジオ・文字コードは記憶した選択(`GrepSettings`)から始める。
//! 「検索(F)」押下時は、入力内容をリクエスト(`GrepRequest`)へ変換し、検索場所の妥当性をバックグラウンドスレッドで
//! 検証してからパネルを閉じ、ハブへ Grep を依頼する(UI スレッドではフォルダーにアクセスしない)。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use reppuu_config::{GrepHistory, GrepSettings, Id, Lang, format_template, push_word, text, tr};
use reppuu_core::CharCode;
use reppuu_platform::{DialogSpec, PopupItem};
use reppuu_search::SearchOptions;
use reppuu_search::grep::{OnlyFile, OutputFormat, OutputKind, first_invalid_place, parse_places};
use reppuu_ui::{ControlId, FieldGroup, Panel, PanelEvent, PanelLayout, PanelRow, RowButton};
use reppuu_view::strings;

use crate::app::{HubRequest, UserEvent, Win};
use crate::args::GrepArgs;
use crate::dialogs::{CharsetList, CharsetPick};
use crate::edit::Notice;
use crate::find::initial_query;
use crate::grep_ui::{GrepRequest, grep_active, request_from_args_with};
use crate::search_ui::{PanelKind, QUERY_COLS};
use crate::word_history::{HISTORY_ARROW, replace_word_to_remember};

pub(crate) const G_QUERY: ControlId = ControlId(51);
const G_QUERY_HISTORY: ControlId = ControlId(52);
pub(crate) const G_WORD: ControlId = ControlId(53);
pub(crate) const G_CASE: ControlId = ControlId(54);
pub(crate) const G_REGEX: ControlId = ControlId(55);
const G_FIND: ControlId = ControlId(56);
const G_CLOSE: ControlId = ControlId(57);
pub(crate) const G_DIRS: ControlId = ControlId(58);
const G_DIRS_HISTORY: ControlId = ControlId(59);
const G_BROWSE: ControlId = ControlId(60);
const G_UP: ControlId = ControlId(61);
const G_CURRENT: ControlId = ControlId(62);
const G_SUBFOLDERS: ControlId = ControlId(63);
const G_DEFAULT_FOLDER: ControlId = ControlId(64);
pub(crate) const G_FILES: ControlId = ControlId(65);
const G_FILES_HISTORY: ControlId = ControlId(66);
pub(crate) const G_EXCLUDE_FILES: ControlId = ControlId(67);
const G_EXCLUDE_FILES_HISTORY: ControlId = ControlId(68);
const G_EXCLUDE_REGEX: ControlId = ControlId(69);
pub(crate) const G_EXCLUDE_DIRS: ControlId = ControlId(70);
const G_EXCLUDE_DIRS_HISTORY: ControlId = ControlId(71);
const G_OUTPUT_HEAD: ControlId = ControlId(72);
const G_OUTPUT: ControlId = ControlId(73);
const G_FORMAT_HEAD: ControlId = ControlId(74);
const G_FORMAT: ControlId = ControlId(75);
const G_FIRST_ONLY: ControlId = ControlId(76);
const G_PER_FOLDER: ControlId = ControlId(77);
const G_BASE_FOLDER: ControlId = ControlId(78);
const G_ENCODING: ControlId = ControlId(79);
pub(crate) const G_REPLACE_WITH: ControlId = ControlId(80);
const G_REPLACE_WITH_HISTORY: ControlId = ControlId(81);
const G_PASTE: ControlId = ControlId(82);
const G_BACKUP: ControlId = ControlId(83);
const G_REPLACE: ControlId = ControlId(84);
const G_THIS_FILE: ControlId = ControlId(85);

/// 「このファイルだけを検索」が有効なときに無効化(グレーアウト)するコントロール(値は保持):
/// 検索場所と周辺ボタン・サブフォルダー検索・カレントフォルダー初期値・対象ファイル・除外ファイル・その正規表現・
/// 除外フォルダー(各履歴ボタンを含む)
const THIS_FILE_GRAYED: [ControlId; 14] = [
    G_DIRS,
    G_DIRS_HISTORY,
    G_BROWSE,
    G_UP,
    G_CURRENT,
    G_SUBFOLDERS,
    G_DEFAULT_FOLDER,
    G_FILES,
    G_FILES_HISTORY,
    G_EXCLUDE_FILES,
    G_EXCLUDE_FILES_HISTORY,
    G_EXCLUDE_REGEX,
    G_EXCLUDE_DIRS,
    G_EXCLUDE_DIRS_HISTORY,
];

/// 「このファイルだけを検索」を使えるか: パネルを持つウィンドウの文書にパスがあるときだけ
/// (無題・Grep の結果・比較の結果などは使えない)
fn this_file_usable(has_path: bool) -> bool {
    has_path
}

/// 「このファイルだけを検索」で探すか(チェックが入で、使えるとき)
fn this_file_effective(checked: bool, usable: bool) -> bool {
    checked && usable
}

/// 「このファイルだけを検索」が入のときの、始め方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThisFileStart {
    /// 検索を開始する。`notify_unsaved` が真の場合、未保存の変更は対象外になることをステータスバーに 1 回通知する
    Go { notify_unsaved: bool },
    /// 開始しない(未保存の変更がある状態での Grep 置換)。保存を促す
    SaveFirst,
}

/// 文書に未保存の変更があるか `modified`、Grep 置換か `replace` から開始方法を決定する。
/// Grep は検索を実行する(ディスク上のファイルが対象のため、未保存の変更は対象外になることを通知する)。
/// Grep 置換はファイルを書き換えると開いている文書と食い違うため開始しない
fn this_file_start(modified: bool, replace: bool) -> ThisFileStart {
    match (modified, replace) {
        (true, true) => ThisFileStart::SaveFirst,
        (true, false) => ThisFileStart::Go {
            notify_unsaved: true,
        },
        (false, _) => ThisFileStart::Go {
            notify_unsaved: false,
        },
    }
}

/// 「このファイルだけを検索」のときの、検索場所欄と対象ファイル欄の文字: ファイルがあるフォルダーと、
/// ファイルの名前(区切りの文字を含んでも 1 つの名前になるよう、引用符で囲む)
fn this_file_fields(path: &Path) -> (String, String) {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    (place_text(folder), format!("{QUOTE}{name}{QUOTE}"))
}

/// 検索場所の入力欄の幅(半角の桁数)
const FOLDER_COLS: u32 = QUERY_COLS;
/// 対象ファイル・除外ファイル・除外フォルダーの入力欄の幅(半角の桁数)
const FILTER_COLS: u32 = 20;
/// 欄の行の右のボタンの 1 行の数
const GREP_BUTTONS_PER_ROW: usize = 2;
/// 文字コードセットのボタンの幅(ボタンの列いくつ分か)
const ENCODING_BUTTON_SPAN: usize = 2;
/// 対象ファイルの欄が空のときの初期値
const DEFAULT_FILES: &str = "*.*";
/// 検索場所の欄で、`;` を含むフォルダーを囲む引用符
const QUOTE: char = '"';

/// Grep・Grep 置換のパネルの値すべて(パネルのボタンと、キーマクロの手順の引数で共通)
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GrepValues {
    /// 条件(空ならファイル名検索)・検索場所・対象ファイル・除外ファイル・除外フォルダーの欄
    pub query: String,
    pub dirs: String,
    pub files: String,
    pub exclude_files: String,
    pub exclude_dirs: String,
    /// Grep 置換の置換後の欄の文字。Grep 置換のときだけ Some
    pub with: Option<String>,
    /// 大小の区別・単語単位・正規表現(今の検索の条件)
    pub opts: SearchOptions,
    /// チェック・ラジオ・文字コードの選択(除外の正規表現・サブフォルダー・結果出力・出力形式・最初のマッチだけ・
    /// フォルダーごと・基準のフォルダー・文字コード・バックアップ・クリップボードの内容で置換)
    pub grep: GrepSettings,
    /// 「このファイルだけを検索」
    pub this_file: bool,
}

/// 「検索」を押したときの欄の文字(検索場所が正しければ、履歴の先頭に入れる)
struct PanelInputs {
    query: String,
    dirs: String,
    files: String,
    exclude_files: String,
    exclude_dirs: String,
    /// Grep 置換: 置換後の欄の文字
    with: Option<String>,
}

/// 置換後の文字列を取れなかった理由
#[derive(Debug, PartialEq, Eq)]
enum ReplaceTextError {
    /// クリップボードに文字が無い
    ClipboardEmpty,
    /// クリップボードを読めなかった(OS の原因の文)
    ClipboardFailed(String),
}

/// 置換後の文字列: 「クリップボードの内容で置換」でなければ欄の文字 `typed`。そうなら、`clipboard` が返す
/// クリップボードの文字(無い・空なら `ClipboardEmpty`)
fn replacement_text(
    paste: bool,
    typed: &str,
    clipboard: impl FnOnce() -> Result<Option<String>, String>,
) -> Result<String, ReplaceTextError> {
    if !paste {
        return Ok(typed.to_string());
    }
    match clipboard() {
        Ok(Some(t)) if !t.is_empty() => Ok(t),
        Ok(_) => Err(ReplaceTextError::ClipboardEmpty),
        Err(e) => Err(ReplaceTextError::ClipboardFailed(e)),
    }
}

/// 検索場所をバックグラウンド検証している間の保持データ
pub(crate) struct GrepCheck {
    /// 検証結果(最初に無効と判定された検索場所。すべて妥当なら None)
    rx: Receiver<Option<PathBuf>>,
    request: Box<GrepRequest>,
    inputs: PanelInputs,
    /// 開始時にキーマクロへ記録する値
    values: GrepValues,
}

/// 結果出力のラジオの番号から
fn output_kind(n: u8) -> OutputKind {
    match n {
        1 => OutputKind::MatchedPart,
        2 => OutputKind::UnmatchedLine,
        _ => OutputKind::MatchedLine,
    }
}

/// 結果出力形式のラジオの番号から
fn output_format(n: u8) -> OutputFormat {
    match n {
        1 => OutputFormat::PerFile,
        2 => OutputFormat::ResultOnly,
        _ => OutputFormat::Normal,
    }
}

/// 結果出力のラジオの番号(`output_kind` の逆)
fn output_kind_number(kind: OutputKind) -> u8 {
    match kind {
        OutputKind::MatchedLine => 0,
        OutputKind::MatchedPart => 1,
        OutputKind::UnmatchedLine => 2,
    }
}

/// 結果出力形式のラジオの番号(`output_format` の逆)
fn output_format_number(format: OutputFormat) -> u8 {
    match format {
        OutputFormat::Normal => 0,
        OutputFormat::PerFile => 1,
        OutputFormat::ResultOnly => 2,
    }
}

/// 検索場所のバックグラウンド検証結果の扱い
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckOutcome {
    /// Grep を開始する
    Start,
    /// 無効な検索場所がある: 通知してパネルを開いたままにする
    InvalidPlace,
    /// 別の Grep が実行中: 通知してパネルを開いたままにする
    Busy,
}

/// 確かめた結果 `bad`(正しくない最初の検索場所)と、ほかの Grep が動いているか `busy` から、扱いを決める
fn check_outcome(bad: Option<&Path>, busy: bool) -> CheckOutcome {
    if busy {
        CheckOutcome::Busy
    } else if bad.is_some() {
        CheckOutcome::InvalidPlace
    } else {
        CheckOutcome::Start
    }
}

/// 検索場所の妥当性(存在し、フォルダーであること)をバックグラウンドの短命スレッドで検証する。
/// 結果(最初に無効と判定された検索場所。すべて妥当なら None)は返却する受信チャネルへ届き、送信後に `done` を呼ぶ。
/// スレッド生成に失敗した場合は None
fn spawn_place_check(
    places: Vec<PathBuf>,
    done: impl FnOnce() + Send + 'static,
) -> Option<Receiver<Option<PathBuf>>> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("grep-check".to_string())
        .spawn(move || {
            let bad = first_invalid_place(&places).map(Path::to_path_buf);
            let _ = tx.send(bad);
            done();
        })
        .ok()?;
    Some(rx)
}

/// 「上階層へ」で欄に入れる文字: `first`(最初のフォルダー)の親。親が無ければ None
fn up_text(first: Option<PathBuf>) -> Option<String> {
    first?.parent().map(place_text)
}

/// 文字コードのボタンの文字(「文字コードセット(A): 自動選択」)。`name` は覚えた文字コードの名前(空は自動選択)
fn encoding_label(lang: Lang, name: &str) -> String {
    let shown = match CharCode::from_name(name) {
        // コードページは、長い OS の名前ではなく `CP1251` の形で出す
        Some(code) => code.recorded_dialog_name().into_owned(),
        None => text(lang, Id::PanelGrepEncodingAuto).to_string(),
    };
    format_template(text(lang, Id::PanelGrepEncoding), &[&shown])
}

/// 検索場所の欄に入れる文字(`;` を含むときは引用符で囲む)
fn place_text(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.contains(';') {
        format!("{QUOTE}{s}{QUOTE}")
    } else {
        s.into_owned()
    }
}

impl Win {
    /// Grep か Grep 置換のパネルが開いているか
    pub(crate) fn in_grep_panel(&self) -> bool {
        self.panel.is_some() && matches!(self.panel_kind, PanelKind::Grep | PanelKind::GrepReplace)
    }

    /// 開いているパネルの、実行のボタン(検索 / 置換)
    fn grep_action_button(&self) -> ControlId {
        if self.panel_kind == PanelKind::GrepReplace {
            G_REPLACE
        } else {
            G_FIND
        }
    }

    /// 今の文書のフォルダー(無題・パスの無い文書は None)
    pub(crate) fn doc_folder(&self) -> Option<PathBuf> {
        self.editor
            .doc
            .path
            .as_deref()
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }

    /// 文字コードのボタンの文字
    fn grep_encoding_label(&self) -> String {
        encoding_label(reppuu_config::language(), &self.search.grep.encoding)
    }

    /// Grep のパネルの項目。値は「今の検索の条件」`opts` と覚えた選択 `g` から入れる(欄の文字は `open_grep_panel` が入れる)。
    /// 文言は言語 `lang` の表から引く
    /// `replace` なら Grep 置換のパネル(置換前・置換後・クリップボード・バックアップを足し、否該当行を除く)
    fn build_grep_panel(lang: Lang, opts: SearchOptions, g: &GrepSettings, replace: bool) -> Panel {
        let tr = |id: Id| text(lang, id);
        let mut p = Panel::new();
        let (query_label, action, action_label) = if replace {
            (Id::PanelReplaceFind, G_REPLACE, Id::PanelReplace)
        } else {
            (Id::PanelFindQuery, G_FIND, Id::PanelGrepFind)
        };
        // 積む順が Tab の順(見た目の順)
        p.add_field(G_QUERY, tr(query_label), QUERY_COLS, true, false)
            .add_button(G_QUERY_HISTORY, HISTORY_ARROW, false)
            .add_button(action, tr(action_label), true)
            .add_button(G_CLOSE, tr(Id::PanelClose), false);
        if replace {
            p.add_field(
                G_REPLACE_WITH,
                tr(Id::PanelGrepReplaceWith),
                QUERY_COLS,
                true,
                false,
            )
            .add_button(G_REPLACE_WITH_HISTORY, HISTORY_ARROW, false);
            p.enable_history(G_REPLACE_WITH);
        }
        // 結果出力: Grep 置換には否該当行が無い
        let mut outputs = vec![tr(Id::PanelGrepOutLine), tr(Id::PanelGrepOutPart)];
        if !replace {
            outputs.push(tr(Id::PanelGrepOutUnmatched));
        }
        // 覚えた選択が否該当行(Grep 置換には無い)なら、該当行にする
        let output = Some(usize::from(g.output)).filter(|n| *n < outputs.len());
        let output = output.unwrap_or(0);
        p.add_field(G_DIRS, tr(Id::PanelGrepFolder), FOLDER_COLS, true, false)
            .add_button(G_DIRS_HISTORY, HISTORY_ARROW, false)
            .add_button(G_BROWSE, tr(Id::PanelGrepBrowse), false)
            .add_button(G_UP, tr(Id::PanelGrepUp), false)
            .add_button(G_CURRENT, tr(Id::PanelGrepCurrent), false)
            .add_field(G_FILES, tr(Id::PanelGrepFilters), FILTER_COLS, true, false)
            .add_button(G_FILES_HISTORY, HISTORY_ARROW, false)
            .add_field(
                G_EXCLUDE_FILES,
                tr(Id::PanelGrepExcludeFiles),
                FILTER_COLS,
                true,
                false,
            )
            .add_button(G_EXCLUDE_FILES_HISTORY, HISTORY_ARROW, false)
            .add_check(
                G_EXCLUDE_REGEX,
                tr(Id::PanelGrepExcludeRegex),
                g.exclude_regex,
            )
            .add_field(
                G_EXCLUDE_DIRS,
                tr(Id::PanelGrepExcludeFolders),
                FILTER_COLS,
                true,
                false,
            )
            .add_button(G_EXCLUDE_DIRS_HISTORY, HISTORY_ARROW, false)
            .add_button(G_ENCODING, &encoding_label(lang, &g.encoding), false)
            .add_check(G_WORD, tr(Id::PanelWord), opts.whole_word)
            .add_check(G_CASE, tr(Id::PanelCase), opts.case_sensitive)
            .add_check(G_REGEX, tr(Id::PanelRegex), opts.regex)
            .add_check(G_THIS_FILE, tr(Id::PanelGrepThisFile), false)
            .add_check(G_SUBFOLDERS, tr(Id::PanelGrepSubfolders), g.subfolders)
            .add_check(
                G_DEFAULT_FOLDER,
                tr(Id::PanelGrepDefaultFolder),
                g.default_folder,
            )
            .add_check(G_FIRST_ONLY, tr(Id::PanelGrepFirstOnly), g.first_only)
            .add_check(G_PER_FOLDER, tr(Id::PanelGrepPerFolder), g.per_folder)
            .add_check(G_BASE_FOLDER, tr(Id::PanelGrepBaseFolder), g.base_folder);
        if replace {
            p.add_check(G_PASTE, tr(Id::PanelGrepPaste), g.paste)
                .add_check(G_BACKUP, tr(Id::PanelGrepBackup), g.backup);
        }
        p.add_label(G_OUTPUT_HEAD, tr(Id::PanelGrepOutputHead))
            .add_radio(G_OUTPUT, &outputs, output)
            .add_label(G_FORMAT_HEAD, tr(Id::PanelGrepFormatHead))
            .add_radio(
                G_FORMAT,
                &[
                    tr(Id::PanelGrepFormatNormal),
                    tr(Id::PanelGrepFormatEachFile),
                    tr(Id::PanelGrepFormatResultOnly),
                ],
                usize::from(g.format),
            );
        p.set_layout(Self::grep_layout(replace));
        // 正規表現のときは単語単位を使えない
        p.set_enabled(G_WORD, !opts.regex);
        for id in [G_QUERY, G_DIRS, G_FILES, G_EXCLUDE_FILES, G_EXCLUDE_DIRS] {
            p.enable_history(id);
        }
        p
    }

    /// Grep のパネルの並び。`replace` なら Grep 置換(置換後の欄の行とチェックの組を足す)
    fn grep_layout(replace: bool) -> PanelLayout {
        let action = if replace { G_REPLACE } else { G_FIND };
        let mut layout = PanelLayout::new(GREP_BUTTONS_PER_ROW).row(PanelRow::field(
            G_QUERY,
            &[G_QUERY_HISTORY],
            &[action, G_CLOSE],
        ));
        if replace {
            layout = layout.row(PanelRow::field(
                G_REPLACE_WITH,
                &[G_REPLACE_WITH_HISTORY],
                &[],
            ));
        }
        layout = layout
            .row(PanelRow::field(
                G_DIRS,
                &[G_DIRS_HISTORY, G_BROWSE],
                &[G_UP, G_CURRENT],
            ))
            .row(PanelRow::field_pair(
                FieldGroup::new(G_FILES, &[G_FILES_HISTORY]),
                FieldGroup::new(G_EXCLUDE_FILES, &[G_EXCLUDE_FILES_HISTORY, G_EXCLUDE_REGEX]),
            ))
            .row(PanelRow::field_with(
                G_EXCLUDE_DIRS,
                &[G_EXCLUDE_DIRS_HISTORY],
                vec![RowButton::wide(G_ENCODING, ENCODING_BUTTON_SPAN)],
            ))
            .row(PanelRow::Separator)
            .row(PanelRow::checks(&[G_WORD, G_CASE, G_REGEX]))
            .row(PanelRow::checks(&[
                G_THIS_FILE,
                G_SUBFOLDERS,
                G_DEFAULT_FOLDER,
            ]))
            .row(PanelRow::checks(&[
                G_FIRST_ONLY,
                G_PER_FOLDER,
                G_BASE_FOLDER,
            ]));
        if replace {
            layout = layout.row(PanelRow::checks(&[G_PASTE, G_BACKUP]));
        }
        layout
            .row(PanelRow::radio(Some(G_OUTPUT_HEAD), G_OUTPUT))
            .row(PanelRow::radio(Some(G_FORMAT_HEAD), G_FORMAT))
    }

    /// 開いたときの、検索場所・対象ファイル・除外ファイル・除外フォルダーの欄の文字。
    /// 検索場所: 「カレントフォルダーが初期値」がオンなら今の文書のフォルダー(無題なら履歴の先頭)、
    /// オフなら履歴の先頭(無ければ今の文書のフォルダー、それも無ければ空)。
    /// ほかの欄は履歴の先頭(対象ファイルは、無ければ `*.*`)
    fn grep_initial_fields(
        g: &GrepSettings,
        grep: &GrepHistory,
        doc_folder: Option<&Path>,
    ) -> [String; 4] {
        let first = |list: &[String]| list.first().cloned();
        let doc = doc_folder.map(|p| p.to_string_lossy().into_owned());
        let history = first(&grep.folders);
        let dirs = if g.default_folder {
            doc.or(history)
        } else {
            history.or(doc)
        };
        [
            dirs.unwrap_or_default(),
            first(&grep.files).unwrap_or_else(|| DEFAULT_FILES.to_string()),
            first(&grep.exclude_files).unwrap_or_default(),
            first(&grep.exclude_folders).unwrap_or_default(),
        ]
    }

    /// Ctrl+G: Grep パネルを開く(既に開いていればフォーカスを移し、条件初期値を再設定する)。
    /// 他パネルが開いている場合は切り替える(条件は引き継ぐ)。ビューモードでも開ける
    pub(crate) fn open_grep_panel(&mut self) {
        self.open_grep_family_panel(false);
    }

    /// Grep 置換のパネルを開く(メニューから。開き方は Grep のパネルと同じ)
    pub(crate) fn open_grep_replace_panel(&mut self) {
        self.open_grep_family_panel(true);
    }

    /// Grep(`replace` が偽)・Grep 置換のパネルを開く
    fn open_grep_family_panel(&mut self, replace: bool) {
        let kind = if replace {
            PanelKind::GrepReplace
        } else {
            PanelKind::Grep
        };
        let switching = self.panel.is_some() && self.panel_kind != kind;
        let carried = if switching {
            self.panel_query_text()
        } else {
            None
        };
        let query = carried.unwrap_or_else(|| {
            initial_query(
                &self.editor.doc.buffer,
                self.editor.selection(),
                &self.search.query,
                self.prefs.search_default_from_cursor,
            )
        });
        let fresh = self.panel.is_none() || switching;
        let fields = fresh.then(|| {
            Self::grep_initial_fields(
                &self.search.grep,
                &self.merged_history().grep,
                self.doc_folder().as_deref(),
            )
        });
        if fresh {
            self.panel = Some(Self::build_grep_panel(
                reppuu_config::language(),
                self.search.opts,
                &self.search.grep,
                replace,
            ));
            self.panel_kind = kind;
            self.sync_panel_eol_mode();
        }
        let with = self.replace.with.clone();
        if let Some(p) = &mut self.panel {
            if let Some([dirs, files, exclude_files, exclude_dirs]) = fields {
                p.set_text(G_DIRS, &dirs, false);
                p.set_text(G_FILES, &files, false);
                p.set_text(G_EXCLUDE_FILES, &exclude_files, false);
                p.set_text(G_EXCLUDE_DIRS, &exclude_dirs, false);
                if replace {
                    p.set_text(G_REPLACE_WITH, &with, false);
                }
            }
            // 条件の欄は全体を選んだ状態で開く(すぐに打ち直せるように)
            p.set_text(G_QUERY, &query, true);
            p.focus_control(G_QUERY, true);
        }
        // 「このファイルだけを検索」は、開くたびに切(パネルを新しく作ったときの値)。使えるかは今の文書で決める
        self.refresh_this_file();
        self.panel_focus = true;
        self.drop_search_box_focus();
        self.layout_panel();
        self.sync_ime_allowed();
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 「このファイルだけを検索」を、今の文書で使えるかに合わせ、チェックの値(使えなければ切)に合わせて、
    /// 灰色にする部品を決める
    fn refresh_this_file(&mut self) {
        let usable = this_file_usable(self.editor.doc.path.is_some());
        let Some(p) = &mut self.panel else { return };
        if !usable {
            p.set_checked(G_THIS_FILE, false);
        }
        p.set_enabled(G_THIS_FILE, usable);
        let on = p.checked(G_THIS_FILE) == Some(true);
        self.apply_this_file(on);
    }

    /// 「このファイルだけを検索」が `on` のとき、検索場所などの部品を灰色にする(切のときは戻す。値は残す)
    fn apply_this_file(&mut self, on: bool) {
        if let Some(p) = &mut self.panel {
            for id in THIS_FILE_GRAYED {
                p.set_enabled(id, !on);
            }
        }
    }

    /// 「このファイルだけを検索」で探すときの対象(今の文書のファイルと文字コード)。入でない・使えないときは None
    fn this_file_target(&self, checked: bool) -> Option<OnlyFile> {
        let path = self.editor.doc.path.clone();
        this_file_effective(checked, this_file_usable(path.is_some())).then_some(())?;
        Some(OnlyFile {
            path: path?,
            code: self.editor.doc.code,
        })
    }

    /// 起動引数 `-GREPDLG`: Grep のパネル(置換後があれば Grep 置換のパネル)を開き、引数の値をパネルの初めの値にする。
    /// 使うのはパネルにある項目(条件・検索場所・対象ファイル・置換後・文字コード・オプションの選択)で、無い値は
    /// ふだんの初めの値のまま。Grep は始めない(利用者が始める)
    pub(crate) fn open_grep_panel_with(&mut self, args: &GrepArgs) {
        let replace = args.replace_with.is_some();
        self.search.opts = args.options;
        let g = &mut self.search.grep;
        g.subfolders = !args.no_subfolders;
        g.exclude_regex = args.exclude_regex;
        g.output = output_kind_number(args.kind);
        g.format = output_format_number(args.format);
        g.first_only = args.first_only;
        g.per_folder = args.per_folder;
        g.base_folder = args.base_folder;
        g.encoding = args
            .charset
            .map(|c| c.status_name().to_string())
            .unwrap_or_default();
        g.paste = args.replace_from_clipboard;
        g.backup = !args.no_backup;
        self.open_grep_family_panel(replace);
        if let Some(p) = &mut self.panel {
            if let Some(query) = &args.query {
                p.set_text(G_QUERY, query, true);
            }
            if !args.dirs.is_empty() {
                p.set_text(G_DIRS, &args.dirs, false);
            }
            if !args.files.is_empty() {
                p.set_text(G_FILES, &args.files, false);
            }
            if let Some(with) = &args.replace_with {
                p.set_text(G_REPLACE_WITH, with, false);
            }
        }
        self.paint_all();
    }

    pub(crate) fn grep_panel_event(&mut self, ev: &PanelEvent) {
        match *ev {
            PanelEvent::Check(id, v) => {
                match id {
                    G_WORD => self.search.opts.whole_word = v,
                    G_CASE => self.search.opts.case_sensitive = v,
                    G_REGEX => {
                        self.search.opts.regex = v;
                        if let Some(p) = &mut self.panel {
                            p.set_enabled(G_WORD, !v);
                        }
                    }
                    G_THIS_FILE => {
                        self.apply_this_file(v);
                        return;
                    }
                    G_SUBFOLDERS => self.search.grep.subfolders = v,
                    G_DEFAULT_FOLDER => self.search.grep.default_folder = v,
                    G_EXCLUDE_REGEX => self.search.grep.exclude_regex = v,
                    G_FIRST_ONLY => self.search.grep.first_only = v,
                    G_PER_FOLDER => self.search.grep.per_folder = v,
                    G_BASE_FOLDER => self.search.grep.base_folder = v,
                    G_PASTE => self.search.grep.paste = v,
                    G_BACKUP => self.search.grep.backup = v,
                    _ => return,
                }
                self.note_grep_settings();
            }
            PanelEvent::Radio(id, i) => {
                let n = u8::try_from(i).unwrap_or(0);
                match id {
                    G_OUTPUT => self.search.grep.output = n,
                    G_FORMAT => self.search.grep.format = n,
                    _ => return,
                }
                self.note_grep_settings();
            }
            PanelEvent::Button(id) => match id {
                G_FIND | G_REPLACE => self.grep_from_panel(),
                G_CLOSE => self.close_search_panel(),
                G_QUERY_HISTORY => self.notices.push(Notice::WordHistory(G_QUERY)),
                G_REPLACE_WITH_HISTORY => self.notices.push(Notice::WordHistory(G_REPLACE_WITH)),
                G_DIRS_HISTORY => self.notices.push(Notice::WordHistory(G_DIRS)),
                G_FILES_HISTORY => self.notices.push(Notice::WordHistory(G_FILES)),
                G_EXCLUDE_FILES_HISTORY => self.notices.push(Notice::WordHistory(G_EXCLUDE_FILES)),
                G_EXCLUDE_DIRS_HISTORY => self.notices.push(Notice::WordHistory(G_EXCLUDE_DIRS)),
                G_BROWSE => self.notices.push(Notice::GrepFolderDialog),
                G_UP => self.grep_folder_up(),
                G_CURRENT => self.grep_folder_current(),
                G_ENCODING => self.notices.push(Notice::GrepEncodingMenu),
                _ => {}
            },
            PanelEvent::History(id, step) => self.field_history_event(id, step),
            _ => {}
        }
    }

    /// パネルの選択状態が変わった場合、履歴(次回起動用に保持)へ記録する。他ウィンドウへはハブが配信する
    fn note_grep_settings(&mut self) {
        let s = self.search.grep.clone();
        let mut h = self.history.borrow_mut();
        if h.mine.grep.settings.as_ref() != Some(&s) {
            h.mine.grep.settings = Some(s);
            h.dirty = true;
        }
    }

    // ---- 検索場所の欄のボタン ----

    /// 検索場所の欄の文字を置き換えて、その欄にフォーカスを置く
    fn put_grep_folder(&mut self, text: &str) {
        // ダイアログを出している間にパネルが閉じた・替わったときは、何もしない
        if !self.in_grep_panel() || self.panel.is_none() {
            return;
        }
        if let Some(p) = &mut self.panel {
            p.set_text(G_DIRS, text, true);
            p.focus_control(G_DIRS, true);
        }
        self.set_panel_focus(true);
        self.reset_blink();
        self.sync_ime_allowed();
        self.update_ime_area();
        if let Some(r) = self.panel_rect() {
            self.paint(&[r]);
        }
    }

    /// 検索場所の欄の最初のフォルダー(相対パスは今の文書のフォルダーから。読めなければ None)
    fn first_grep_folder(&self) -> Option<PathBuf> {
        let text = self.panel.as_ref()?.text(G_DIRS)?;
        parse_places(&text, self.doc_folder().as_deref())
            .ok()?
            .into_iter()
            .next()
    }

    /// 「上階層へ」: 検索場所の欄を、最初のフォルダーの 1 つ上のフォルダー 1 つにする
    fn grep_folder_up(&mut self) {
        if let Some(parent) = up_text(self.first_grep_folder()) {
            self.put_grep_folder(&parent);
        }
    }

    /// 「現フォルダー」: 検索場所の欄を、今の文書のフォルダーにする(無題なら何もしない)
    fn grep_folder_current(&mut self) {
        if let Some(folder) = self.doc_folder() {
            self.put_grep_folder(&place_text(&folder));
        }
    }

    /// 「...」: フォルダーを選ぶダイアログ。最初のフォルダーは検索場所の欄の最初のフォルダー(無ければ今の文書のフォルダー)。
    /// 選んだら、検索場所の欄をそのフォルダーにする(メッセージの処理を抜けてから呼ぶ)
    pub(crate) fn grep_folder_dialog(&mut self) {
        let spec = DialogSpec {
            title: tr(Id::GrepPickFolder).to_string(),
            folder: self.first_grep_folder().or_else(|| self.doc_folder()),
            ..DialogSpec::default()
        };
        match self.file_dialog.pick_folder(self.owner(), &spec) {
            Ok(Some(path)) => self.put_grep_folder(&place_text(&path)),
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    // ---- 文字コードのボタン ----

    /// 文字コードボタンのメニューを表示する(自動選択と、「文字コードの指定」ダイアログと同じ並びの文字コード。
    /// 現在値がコードページの場合は該当行に印を付け、末尾に「コードページ...」を置く)。
    /// 選択時はボタンラベルを更新する(メッセージ処理を抜けてから呼ぶ)。
    /// 「コードページ...」はダイアログ表示通知(`Notice::GrepCodePage`)を積んで後続で出す
    pub(crate) fn grep_encoding_menu(&mut self) {
        let Some(rect) = self
            .panel
            .as_ref()
            .and_then(|p| p.control_rect(G_ENCODING, 0))
        else {
            return;
        };
        let current = CharCode::from_name(&self.search.grep.encoding);
        let list = CharsetList::new(true, current);
        let selected = list.index_of(current);
        let items: Vec<PopupItem> = list
            .names()
            .into_iter()
            .enumerate()
            .map(|(i, name)| PopupItem::new(name, i == selected))
            .collect();
        match self
            .popup_menu
            .show(self.owner(), &items, rect.x, rect.bottom())
        {
            Ok(Some(i)) => match list.pick(i) {
                Some(CharsetPick::Auto) => self.apply_grep_encoding(String::new()),
                Some(CharsetPick::Code(code)) => {
                    self.apply_grep_encoding(code.status_name().to_string());
                }
                Some(CharsetPick::CodePageDialog) => self.notices.push(Notice::GrepCodePage),
                None => {}
            },
            Ok(None) => {}
            Err(e) => self
                .notices
                .push(Notice::Error(strings::menu_failed(&e.to_string()))),
        }
    }

    /// 「コードページ...」: コードページを選ぶダイアログを出し、選んだら、文字コードのボタンをそのコードページ
    /// (`CP1251` の形)にする。取り消したときは何も変えない(`Notice` の流れで出す)
    pub(crate) fn grep_code_page_dialog(&mut self) {
        let current = CharCode::from_name(&self.search.grep.encoding);
        if let Some(code) = self.pick_code_page(current) {
            self.apply_grep_encoding(code.status_name().to_string());
        }
    }

    /// Grep の文字コードを `name`(覚える名前。空は自動選択)にして、ボタンの文字を替える
    fn apply_grep_encoding(&mut self, name: String) {
        self.search.grep.encoding = name;
        self.note_grep_settings();
        let label = self.grep_encoding_label();
        if let Some(p) = &mut self.panel {
            p.set_label(G_ENCODING, &label);
        }
        self.layout_panel();
        self.paint_all();
    }

    // ---- 検索 ----

    /// 「検索」: 入力内容からリクエストを生成する。誤りがあれば通知してパネルを開いたままにする。
    /// 問題なければ検索場所をバックグラウンドスレッドで検証し、結果到着後に Grep を開始する
    /// (検証中は実行ボタンを無効化して二重押下を防ぐ)
    fn grep_from_panel(&mut self) {
        if self.grep_check.is_some() {
            return;
        }
        let Some(p) = &self.panel else { return };
        let replace = self.panel_kind == PanelKind::GrepReplace;
        let text = |id| p.text(id).unwrap_or_default();
        let values = GrepValues {
            query: text(G_QUERY),
            dirs: text(G_DIRS),
            files: text(G_FILES),
            exclude_files: text(G_EXCLUDE_FILES),
            exclude_dirs: text(G_EXCLUDE_DIRS),
            with: replace.then(|| text(G_REPLACE_WITH)),
            opts: self.search.opts,
            grep: self.search.grep.clone(),
            this_file: p.checked(G_THIS_FILE) == Some(true),
        };
        self.grep_start(&values, true);
    }

    /// パネルの値すべて(`values`)で Grep・Grep 置換(`with` があるとき)を始める。パネルを使わない呼び出し
    /// (キーマクロの実行。`check` が偽)でも、パネルのボタンと同じ処理を通る。`check` なら、検索場所を裏で確かめてから始める
    pub(crate) fn grep_start(&mut self, values: &GrepValues, check: bool) {
        if self.grep_check.is_some() {
            return;
        }
        // 他の Grep が実行中の場合は、他のエラーと同様に通知してパネルを開いたままにする
        if grep_active() {
            self.notices
                .push(Notice::Message(tr(Id::GrepRunning).to_string()));
            return;
        }
        // 「このファイルだけを検索」: 保存していない変更があるとき、Grep 置換は始めずに保存を促す
        let only = self.this_file_target(values.this_file);
        let is_replace = values.with.is_some();
        if only.is_some()
            && this_file_start(self.editor.doc.modified, is_replace) == ThisFileStart::SaveFirst
        {
            self.notices
                .push(Notice::Message(tr(Id::GrepReplaceSaveFirst).to_string()));
            return;
        }
        let inputs = PanelInputs {
            query: values.query.clone(),
            dirs: values.dirs.clone(),
            files: values.files.clone(),
            exclude_files: values.exclude_files.clone(),
            exclude_dirs: values.exclude_dirs.clone(),
            with: values.with.clone(),
        };
        let replace = is_replace;
        let g = &values.grep;
        // Grep 置換: 置換前が空なら始めない。置換後は、欄の文字かクリップボードの文字
        let mut with = None;
        if replace {
            if inputs.query.is_empty() {
                self.notices
                    .push(Notice::Message(tr(Id::GrepReplaceEmpty).to_string()));
                return;
            }
            let typed = inputs.with.clone().unwrap_or_default();
            let owner = self.owner();
            let got = replacement_text(g.paste, &typed, || {
                self.clipboard.get_text(owner).map_err(|e| e.to_string())
            });
            match got {
                Ok(t) => with = Some(t),
                Err(ReplaceTextError::ClipboardEmpty) => {
                    self.notices.push(Notice::Message(
                        tr(Id::GrepReplaceClipboardEmpty).to_string(),
                    ));
                    return;
                }
                Err(ReplaceTextError::ClipboardFailed(e)) => {
                    self.notices
                        .push(Notice::Error(strings::clipboard_read_failed(&e)));
                    return;
                }
            }
        }
        let mut args = GrepArgs {
            query: Some(inputs.query.clone()),
            dirs: inputs.dirs.clone(),
            files: inputs.files.clone(),
            exclude_files: inputs.exclude_files.clone(),
            exclude_dirs: inputs.exclude_dirs.clone(),
            exclude_regex: g.exclude_regex,
            no_subfolders: !g.subfolders,
            options: values.opts,
            kind: output_kind(g.output),
            format: output_format(g.format),
            first_only: g.first_only,
            per_folder: g.per_folder,
            base_folder: g.base_folder,
            charset: CharCode::from_name(&g.encoding),
            replace_with: with,
            no_backup: !g.backup,
            replace_from_clipboard: false,
            no_frame: false,
        };
        let paste = g.paste;
        // このファイルだけを検索: 検索場所をファイルのあるフォルダー、対象ファイルをそのファイルの名前にして、
        // 除外とサブフォルダーは使わない(灰色の欄の値は、履歴にも「今の値」にも変えない)
        if let Some(only) = &only {
            let (dirs, files) = this_file_fields(&only.path);
            args.dirs = dirs;
            args.files = files;
            args.exclude_files.clear();
            args.exclude_dirs.clear();
            args.exclude_regex = false;
            args.no_subfolders = true;
        }
        // 条件は「今の検索」の語にもなる(ほかのパネルやウィンドウと共通)
        self.search.query.clone_from(&inputs.query);
        let library = self.regex_library_for(args.options.regex);
        let mut request = match request_from_args_with(
            &args,
            self.doc_folder().as_deref(),
            self.prefs.eol_mode(),
            library.as_ref(),
        ) {
            Ok(request) => Box::new(request),
            Err(e) => {
                self.notices.push(e.into_notice());
                return;
            }
        };
        if let Some(r) = &mut request.replace {
            r.from_clipboard = paste;
        }
        request.only_file = only;
        // パネルを使わない呼び出し(キーマクロの実行)は、確かめずに始める(正しくない場所は、結果の末尾に出る)
        if !check {
            self.begin_grep(request, &inputs, values);
            return;
        }
        let (proxy, key) = (self.proxy.clone(), self.key);
        let Some(rx) = spawn_place_check(request.places.clone(), move || {
            let _ = proxy.send_event(UserEvent::GrepCheck(key));
        }) else {
            // 確かめるスレッドを作れなければ、確かめずに始める
            self.begin_grep(request, &inputs, values);
            return;
        };
        let action = self.grep_action_button();
        if let Some(p) = &mut self.panel {
            p.set_enabled(action, false);
        }
        self.grep_check = Some(GrepCheck {
            rx,
            request,
            inputs,
            values: values.clone(),
        });
        if let Some(r) = self.panel_rect() {
            self.paint(&[r]);
        }
    }

    /// バックグラウンド検証の結果を受信する。妥当ならパネルを閉じて Grep を依頼する。無効なら通知して開いたままにする
    pub(crate) fn pump_grep_check(&mut self) {
        let Some(check) = &self.grep_check else {
            return;
        };
        let bad = match check.rx.try_recv() {
            Ok(bad) => bad,
            Err(TryRecvError::Empty) => return,
            // 確かめるスレッドが結果を出さずに終わった: 確かめなかったものとして進める
            Err(TryRecvError::Disconnected) => None,
        };
        let Some(check) = self.grep_check.take() else {
            return;
        };
        // 確かめている間にパネルが閉じた・替わったら、結果は使わない
        if !self.in_grep_panel() {
            return;
        }
        let action = self.grep_action_button();
        if let Some(p) = &mut self.panel {
            p.set_enabled(action, true);
        }
        // 確かめている間に別のウィンドウで Grep が始まっていれば、始めない
        match check_outcome(bad.as_deref(), grep_active()) {
            CheckOutcome::Start => {
                self.begin_grep(check.request, &check.inputs, &check.values);
            }
            outcome => {
                let id = if outcome == CheckOutcome::Busy {
                    Id::GrepRunning
                } else {
                    Id::GrepErrPlaceInvalid
                };
                self.notices.push(Notice::Message(tr(id).to_string()));
                if let Some(r) = self.panel_rect() {
                    self.paint(&[r]);
                }
            }
        }
    }

    /// 検索場所の検証完了: 入力内容を履歴先頭に追加し、パネルを閉じてハブへ Grep を依頼する。
    /// キーマクロにはパネルの全値を引数として記録する
    fn begin_grep(&mut self, request: Box<GrepRequest>, inputs: &PanelInputs, values: &GrepValues) {
        self.record_grep(values);
        self.remember_find_word(&inputs.query);
        {
            let mut h = self.history.borrow_mut();
            let mut changed = false;
            changed |= push_word(&mut h.mine.grep.folders, &inputs.dirs);
            changed |= push_word(&mut h.mine.grep.files, &inputs.files);
            changed |= push_word(&mut h.mine.grep.exclude_files, &inputs.exclude_files);
            changed |= push_word(&mut h.mine.grep.exclude_folders, &inputs.exclude_dirs);
            if changed {
                h.dirty = true;
            }
        }
        // Grep 置換: 置換後の欄の文字は「今の置換後」になり、置換後の履歴に入る(クリップボードのときは入れない)
        if let Some(with) = &inputs.with {
            self.replace.with.clone_from(with);
            let paste = self.search.grep.paste;
            if let Some(word) = replace_word_to_remember(paste, with) {
                let word = word.to_string();
                self.remember_replace_word(&word);
            }
        }
        // 「このファイルだけを検索」で文書に未保存の変更がある場合(Grep)、対象外になることを通知する
        let unsaved = request.only_file.is_some()
            && this_file_start(self.editor.doc.modified, request.replace.is_some())
                == ThisFileStart::Go {
                    notify_unsaved: true,
                };
        self.requests.push(HubRequest::Grep(request));
        self.close_search_panel();
        if unsaved {
            self.show_status_notice(tr(Id::GrepThisFileUnsaved).to_string());
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/grep_panel/tests.rs"]
mod tests;
