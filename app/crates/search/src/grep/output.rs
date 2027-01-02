//! 結果文書用の文字列生成（見出し・結果行・フォルダ行・末尾）。
//!
//! 結果行は 1 件 1 行で、行・桁は 1 始まり（桁は行頭からの文字数）。
//! ファイルごとに `FileWriter` で書き込み、並べ替え後の順に `Assembler` で文書に追加する
//! （フォルダ行は出力順が確定しないと決まらないため `Assembler` が挿入する）。

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use reppuu_config::{Id, Lang, format_template, text};
use reppuu_core::CharCode;

use super::list::PathList;
use super::pattern::FileFilter;
use crate::matcher::SearchOptions;

/// 結果行の内容の最大長（文字）
pub const CONTENT_MAX_CHARS: usize = 2000;
/// 内容を切り詰める際、一致の手前に残す長さ（文字）
pub const CONTENT_LEAD_CHARS: usize = 100;
/// 結果行数の上限
pub const RESULT_LINES_MAX: usize = 1_000_000;

/// 内容を切り詰めた側に付ける省略記号
const ELLIPSIS: &str = "…";
/// ファイル別出力形式で、ファイル見出し行の先頭に付ける記号
pub(super) const FILE_MARK: char = '■';
/// ファイル別出力形式で、結果行の先頭に付ける記号
pub(super) const ITEM_MARK: char = '・';
/// フォルダ行の先頭に付ける記号
pub const FOLDER_MARK: char = '◎';
/// パスを囲む引用符
pub const QUOTE: char = '"';

/// 結果出力形式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    /// `パス(行,桁)  [文字コード]: 中身`
    Normal,
    /// ファイルごとに見出し行を出し、その下に `・(行,桁): 中身`
    PerFile,
    /// 中身だけ
    ResultOnly,
}

/// 結果出力対象（何を出力するか）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// 一致を含む行
    MatchedLine,
    /// 一致した部分
    MatchedPart,
    /// 一致を含まない行
    UnmatchedLine,
}

/// 結果行のフォーマット設定。ファイルごとのライターと、文書へ連結する側の双方が参照する
#[derive(Clone, Debug)]
pub struct Layout {
    pub format: OutputFormat,
    /// フォルダが替わるたびにフォルダ行を出し、パスをファイル名のみにする
    pub per_folder: bool,
    /// 検索場所ごとに先頭へフォルダ行を出し、パスをそこからの相対パスにする（`per_folder` が優先）
    pub base_folder: bool,
    /// 検索場所一覧（`FoundFile::place` のインデックスで参照）
    pub places: Vec<PathBuf>,
    /// 文書の改行
    pub eol: &'static str,
}

/// フォルダ行を挿入する単位
#[derive(Clone, Debug, PartialEq, Eq)]
enum FolderKey {
    Dir(PathBuf),
    Place(usize),
}

/// 1 ファイル分の結果。文書へ追加するときは `Assembler::push` に渡す
#[derive(Clone, Debug, Default)]
pub struct FileOutput {
    text: String,
    hits: usize,
    /// `text` の先頭にある、結果行以外の行数（ファイル見出し行）
    head_lines: usize,
    folder: Option<FolderKey>,
}

impl FileOutput {
    /// 結果行数
    pub fn hits(&self) -> usize {
        self.hits
    }

    pub fn is_empty(&self) -> bool {
        self.hits == 0
    }
}

impl Layout {
    /// 検索場所 `place` 配下のファイル `file` 用のライターを作成する。`charset` は文字コード名
    pub fn file_writer(&self, file: &Path, place: usize, charset: &str) -> FileWriter<'_> {
        FileWriter {
            layout: self,
            shown: self.shown_path(file, place),
            charset: charset.to_string(),
            out: FileOutput {
                folder: self.folder_key(file, place),
                ..FileOutput::default()
            },
            head_written: false,
            total_hits: 0,
        }
    }

    /// ファイル名検索の 1 行（絶対パスのみ。フォルダ行は付かない）
    pub fn file_name_output(&self, file: &Path) -> FileOutput {
        let mut text = file.to_string_lossy().into_owned();
        text.push_str(self.eol);
        FileOutput {
            text,
            hits: 1,
            head_lines: 0,
            folder: None,
        }
    }

    /// 結果行に出力するパス
    fn shown_path(&self, file: &Path, place: usize) -> String {
        if self.format == OutputFormat::ResultOnly {
            return String::new();
        }
        let shown = if self.per_folder {
            file.file_name().map(Path::new)
        } else if self.base_folder {
            self.places
                .get(place)
                .and_then(|root| file.strip_prefix(root).ok())
        } else {
            None
        };
        shown.unwrap_or(file).to_string_lossy().into_owned()
    }

    fn folder_key(&self, file: &Path, place: usize) -> Option<FolderKey> {
        if self.format == OutputFormat::ResultOnly {
            None
        } else if self.per_folder {
            Some(FolderKey::Dir(
                file.parent().map(Path::to_path_buf).unwrap_or_default(),
            ))
        } else if self.base_folder {
            Some(FolderKey::Place(place))
        } else {
            None
        }
    }

    /// フォルダ行に出力するパス
    fn folder_path(&self, key: &FolderKey) -> String {
        match key {
            FolderKey::Dir(dir) => dir.to_string_lossy().into_owned(),
            FolderKey::Place(i) => self
                .places
                .get(*i)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

/// 1 ファイル分の結果行を出力するライター
pub struct FileWriter<'a> {
    layout: &'a Layout,
    /// 結果行に出力するパス
    shown: String,
    charset: String,
    /// まだ取り出していない分
    out: FileOutput,
    /// ファイル別出力形式でファイル見出し行を出力済みか（取り出し済み分を含む）
    head_written: bool,
    /// これまでに追加した結果行数（取り出し済み分を含む）
    total_hits: usize,
}

impl FileWriter<'_> {
    /// 結果行を 1 件追加する。`line`・`col` は 1 始まり。
    /// `window` は、該当行・否該当行では行全体（改行を除く）、該当部分では一致文字列。行の一部（ウィンドウ）のみでもよく、
    /// 切り詰め側フラグ（`cut_left`・`cut_right`）は `clip_content_in` と同じ扱い。
    /// `anchor` は、長すぎて切り詰める際に残す先頭文字位置（0 始まり。該当行は最初の一致位置、それ以外は 0）
    pub fn add_hit_in(
        &mut self,
        line: usize,
        col: usize,
        window: &str,
        anchor: usize,
        cut_left: bool,
        cut_right: bool,
    ) {
        let content = clip_content_in(window, anchor, cut_left, cut_right);
        let eol = self.layout.eol;
        let out = &mut self.out;
        match self.layout.format {
            OutputFormat::Normal => {
                let _ = write!(
                    out.text,
                    "{}({line},{col})  [{}]: {content}{eol}",
                    self.shown, self.charset
                );
            }
            OutputFormat::PerFile => {
                if !self.head_written {
                    let _ = write!(
                        out.text,
                        "{FILE_MARK}{QUOTE}{}{QUOTE}  [{}]{eol}",
                        self.shown, self.charset
                    );
                    out.head_lines = 1;
                    self.head_written = true;
                }
                let _ = write!(out.text, "{ITEM_MARK}({line},{col}): {content}{eol}");
            }
            OutputFormat::ResultOnly => {
                let _ = write!(out.text, "{content}{eol}");
            }
        }
        out.hits += 1;
        self.total_hits += 1;
    }

    /// これまでに追加した結果行数（`take_part` で取り出した分も含む）
    pub fn hits(&self) -> usize {
        self.total_hits
    }

    /// まだ取り出していない結果文字列のバイト長
    pub fn pending_bytes(&self) -> usize {
        self.out.text.len()
    }

    /// ここまでに追加した分を取り出す（大きなファイルの結果を全量保持せずに分割して渡すため）。
    /// 取り出した分は、`finish` の戻り値より前に並べる。ファイル別出力形式の見出し行は最初の分のみに含まれる
    pub fn take_part(&mut self) -> FileOutput {
        let next = FileOutput {
            folder: self.out.folder.clone(),
            ..FileOutput::default()
        };
        std::mem::replace(&mut self.out, next)
    }

    pub fn finish(self) -> FileOutput {
        self.out
    }
}

/// 結果文書へ、ファイル単位の結果を出力順に連結する。フォルダ行の挿入と結果行数上限の管理を担当する
pub struct Assembler<'a> {
    layout: &'a Layout,
    last_folder: Option<FolderKey>,
    hits: usize,
    truncated: bool,
}

impl<'a> Assembler<'a> {
    pub fn new(layout: &'a Layout) -> Self {
        Assembler {
            layout,
            last_folder: None,
            hits: 0,
            truncated: false,
        }
    }

    /// `file` の結果を `out` の末尾に追加する。上限を超えたら収まる分だけ追加して打ち切り、false を返す
    /// （打ち切り後は何も追加しない）
    pub fn push(&mut self, out: &mut String, mut file: FileOutput) -> bool {
        if self.truncated {
            return false;
        }
        if file.hits == 0 {
            return true;
        }
        let room = RESULT_LINES_MAX - self.hits;
        if file.hits > room {
            self.truncated = true;
            if room == 0 {
                return false;
            }
            keep_lines(&mut file.text, file.head_lines + room, self.layout.eol);
            file.hits = room;
        }
        if let Some(key) = &file.folder
            && self.last_folder.as_ref() != Some(key)
        {
            let _ = write!(
                out,
                "{FOLDER_MARK}{QUOTE}{}{QUOTE}{}",
                self.layout.folder_path(key),
                self.layout.eol
            );
            self.last_folder = file.folder.clone();
        }
        out.push_str(&file.text);
        self.hits += file.hits;
        !self.truncated
    }

    /// 追加した結果行数
    pub fn hits(&self) -> usize {
        self.hits
    }

    /// 上限を超えて打ち切ったか
    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

/// `text` の先頭 `lines` 行だけを残す（改行は `eol`）
fn keep_lines(text: &mut String, lines: usize, eol: &str) {
    if lines == 0 {
        text.clear();
        return;
    }
    if let Some((i, _)) = text.match_indices(eol).nth(lines - 1) {
        text.truncate(i + eol.len());
    }
}

/// 結果行の内容が長すぎる場合に切り詰める。
/// 2,000 文字を超える場合は、`anchor`（0 始まりの文字位置）の 100 文字前から 2,000 文字を残し、
/// 切り詰めた側に「…」を付ける
pub fn clip_content(line: &str, anchor: usize) -> Cow<'_, str> {
    clip_content_in(line, anchor, false, false)
}

/// `clip_content` の、行の一部（ウィンドウ）だけを渡す版。超長大行の全体を取り出さずに済むよう、
/// 呼び出し側が一致の前後のみを切り出して渡す。`anchor` はウィンドウ内の文字位置、
/// `cut_left`・`cut_right` はウィンドウが行の左・右を切り落としているか（切り落としていれば、その側に「…」を付ける）
pub fn clip_content_in(
    window: &str,
    anchor: usize,
    cut_left: bool,
    cut_right: bool,
) -> Cow<'_, str> {
    // バイト数が上限以下なら、文字数も上限以下
    if !cut_left && !cut_right && window.len() <= CONTENT_MAX_CHARS {
        return Cow::Borrowed(window);
    }
    let total = window.chars().count();
    if !cut_left && !cut_right && total <= CONTENT_MAX_CHARS {
        return Cow::Borrowed(window);
    }
    let start = if total > CONTENT_MAX_CHARS || cut_left {
        anchor
            .saturating_sub(CONTENT_LEAD_CHARS)
            .min(total.saturating_sub(1))
    } else {
        0
    };
    let from = window
        .char_indices()
        .nth(start)
        .map_or(window.len(), |(i, _)| i);
    let to = window[from..]
        .char_indices()
        .nth(CONTENT_MAX_CHARS)
        .map_or(window.len(), |(i, _)| from + i);
    let mut s = String::with_capacity(to - from + 2 * ELLIPSIS.len());
    if from > 0 || cut_left {
        s.push_str(ELLIPSIS);
    }
    s.push_str(&window[from..to]);
    if to < window.len() || cut_right {
        s.push_str(ELLIPSIS);
    }
    Cow::Owned(s)
}

/// 数値を 3 桁ごとに `,` で区切る（1234567 → "1,234,567"）
pub fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// 結果行に書く文字コード名（ステータスバーと同じ。BOM 付なら末尾に付く）
pub fn charset_label(code: CharCode, bom: bool, lang: Lang) -> String {
    let suffix = if bom && code.bom_allowed() {
        text(lang, Id::BomSuffix)
    } else {
        ""
    };
    format!("{}{suffix}", code.status_name())
}

/// 行 `text` 内のバイト位置 `byte` の桁位置（1 始まり。行頭からの文字数）
pub fn char_col(text: &str, byte: usize) -> usize {
    text[..byte].chars().count() + 1
}

/// 文字列テーブルからテンプレートを引き、`args` を差し込んで整形する
fn tr(lang: Lang, id: Id, args: &[&str]) -> String {
    format_template(text(lang, id), args)
}

/// 置換後の指定（見出し用）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceTo<'a> {
    Text(&'a str),
    Clipboard,
}

/// 見出しに出力する条件
#[derive(Clone, Copy, Debug)]
pub struct Heading<'a> {
    /// 検索条件。空ならファイル名検索
    pub query: &'a str,
    pub filter: &'a FileFilter,
    pub places: &'a [PathBuf],
    pub subfolders: bool,
    pub options: SearchOptions,
    /// 文字コード指定。`None` は自動判別
    pub charset: Option<CharCode>,
    pub kind: OutputKind,
    pub first_only: bool,
    /// Grep 置換時の置換後指定
    pub replace_to: Option<ReplaceTo<'a>>,
}

/// 見出し（末尾に空行を 1 行付ける）。該当する項目行のみ出力する。
/// ファイル名検索では、本文検索条件の行（単語単位・大小区別・文字コード・結果出力など）は出力しない
pub fn heading(h: &Heading<'_>, lang: Lang, eol: &str) -> String {
    let mut s = String::new();
    let mut line = |text: &str| {
        s.push_str(text);
        s.push_str(eol);
    };
    let file_search = h.query.is_empty();
    if file_search {
        line(&tr(lang, Id::GrepHeadFileSearch, &[]));
    } else {
        line(&tr(lang, Id::GrepHeadQuery, &[h.query]));
    }
    match h.replace_to {
        Some(ReplaceTo::Text(to)) => line(&tr(lang, Id::GrepHeadReplaceTo, &[to])),
        Some(ReplaceTo::Clipboard) => line(&tr(lang, Id::GrepHeadReplaceClipboard, &[])),
        None => {}
    }
    line(&tr(lang, Id::GrepHeadTarget, &[&h.filter.target_text()]));
    let exclude_files = h.filter.exclude_files_text();
    if !exclude_files.is_empty() {
        line(&tr(lang, Id::GrepHeadExcludeFiles, &[&exclude_files]));
    }
    let exclude_dirs = h.filter.exclude_dirs_text();
    if !exclude_dirs.is_empty() {
        line(&tr(lang, Id::GrepHeadExcludeFolders, &[&exclude_dirs]));
    }
    for place in h.places {
        let mut folder = tr(lang, Id::GrepHeadFolder, &[&place.to_string_lossy()]);
        if h.subfolders {
            folder.push_str(text(lang, Id::GrepHeadSubfolders));
        }
        line(&folder);
    }
    if !file_search {
        let o = h.options;
        if o.whole_word && !o.regex {
            line(text(lang, Id::GrepHeadWord));
        }
        line(text(
            lang,
            if o.case_sensitive {
                Id::GrepHeadCaseOn
            } else {
                Id::GrepHeadCaseOff
            },
        ));
        if o.regex {
            line(text(lang, Id::GrepHeadRegex));
        }
        match h.charset {
            None => line(text(lang, Id::GrepHeadEncodingAuto)),
            Some(code) => line(&tr(lang, Id::GrepHeadEncoding, &[&code.status_name()])),
        }
        line(text(
            lang,
            match h.kind {
                OutputKind::MatchedLine => Id::GrepHeadOutLine,
                OutputKind::MatchedPart => Id::GrepHeadOutPart,
                OutputKind::UnmatchedLine => Id::GrepHeadOutUnmatched,
            },
        ));
        if h.first_only {
            line(text(lang, Id::GrepHeadFirstOnly));
        }
    }
    s.push_str(eol);
    s
}

/// Grep 置換でスキップしたファイルの理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// バックアップを作れなかった
    BackupFailed,
    /// 置換後の文字が元の文字コードでエンコードできない
    Unencodable,
    /// バックアップファイル（.bak）
    BakFile,
    /// 開いていて未保存の変更がある
    OpenModified,
    /// 読み込み後に外部プログラムが書き換えた
    ChangedOutside,
    /// 置換したが、開き直さなかった
    NotReopened,
    /// 書き込めなかった
    WriteFailed,
}

/// Grep 置換の結果サマリ
#[derive(Clone, Debug, Default)]
pub struct ReplaceReport {
    /// 置換箇所数
    pub replaced: usize,
    /// 書き換えたファイル数
    pub files_written: usize,
    /// スキップしたファイル（理由ごと、出力順）
    pub skipped: Vec<(SkipReason, PathList)>,
}

/// 末尾に出力する情報
#[derive(Clone, Copy, Debug)]
pub struct Trailer<'a> {
    /// 出力した結果行数
    pub hits: usize,
    pub elapsed_ms: u64,
    /// 中止された
    pub canceled: bool,
    /// 結果行数の上限を超えて打ち切った
    pub truncated: bool,
    /// 内容を調べたファイル数（0 なら出力しない。ファイル名検索では 0）
    pub files_checked: usize,
    /// 非テキストファイルのためスキップしたファイル数
    pub files_non_text: usize,
    /// 開けなかったファイル・フォルダ
    pub unreadable: &'a PathList,
    /// Grep 置換時の結果サマリ
    pub replace: Option<&'a ReplaceReport>,
}

/// 末尾（先頭に空行を 1 行付ける）。該当する項目のみ出力する
pub fn trailer(t: &Trailer<'_>, lang: Lang, eol: &str) -> String {
    let mut s = String::new();
    let mut line = |text: &str| {
        s.push_str(text);
        s.push_str(eol);
    };
    line("");
    if t.canceled {
        line(text(lang, Id::GrepSuspended));
    }
    if t.truncated {
        line(&tr(
            lang,
            Id::GrepTruncated,
            &[&group_digits(RESULT_LINES_MAX)],
        ));
    }
    match t.replace {
        Some(r) => line(&tr(lang, Id::GrepReplaced, &[&r.replaced.to_string()])),
        None => line(&tr(lang, Id::GrepFound, &[&t.hits.to_string()])),
    }
    line(&tr(lang, Id::GrepTime, &[&t.elapsed_ms.to_string()]));
    if t.files_checked > 0 {
        line(&tr(
            lang,
            Id::GrepFilesChecked,
            &[&t.files_checked.to_string()],
        ));
    }
    if let Some(r) = t.replace {
        line(&tr(
            lang,
            Id::GrepFilesWritten,
            &[&r.files_written.to_string()],
        ));
    }
    if t.files_non_text > 0 {
        line(&tr(
            lang,
            Id::GrepFilesNonText,
            &[&t.files_non_text.to_string()],
        ));
    }
    if !t.unreadable.is_empty() {
        let heading = tr(
            lang,
            Id::GrepFilesUnreadable,
            &[&t.unreadable.total().to_string()],
        );
        line(&heading);
        path_lines(&mut line, lang, t.unreadable, ToString::to_string);
    }
    for (reason, list) in t.replace.map(|r| r.skipped.as_slice()).unwrap_or_default() {
        if list.is_empty() {
            continue;
        }
        let total = list.total().to_string();
        match reason {
            SkipReason::BackupFailed => line(&tr(lang, Id::GrepSkipBackup, &[&total])),
            SkipReason::Unencodable => line(&tr(lang, Id::GrepSkipUnencodable, &[&total])),
            SkipReason::OpenModified => line(&tr(lang, Id::GrepSkipOpenModified, &[&total])),
            SkipReason::ChangedOutside => line(&tr(lang, Id::GrepSkipChanged, &[&total])),
            SkipReason::NotReopened => line(&tr(lang, Id::GrepSkipNotReopened, &[&total])),
            // バックアップファイルは件数のみ。書き込み失敗ファイルは 1 件ずつ理由付きで出力する
            SkipReason::BakFile => {
                line(&tr(lang, Id::GrepSkipBakFile, &[&total]));
                continue;
            }
            SkipReason::WriteFailed => {}
        }
        if *reason == SkipReason::WriteFailed {
            path_lines(&mut line, lang, list, |p| {
                tr(lang, Id::GrepWriteFailed, &[p])
            });
        } else {
            path_lines(&mut line, lang, list, ToString::to_string);
        }
    }
    s
}

/// パスを 1 行ずつ出力し、省略分があれば「ほかに N 個」で通知する。`show` は 1 行の整形関数
fn path_lines(
    line: &mut impl FnMut(&str),
    lang: Lang,
    list: &PathList,
    show: impl Fn(&str) -> String,
) {
    for path in list.paths() {
        line(&show(&path.to_string_lossy()));
    }
    if list.omitted() > 0 {
        line(&tr(lang, Id::GrepMore, &[&list.omitted().to_string()]));
    }
}

#[cfg(test)]
#[path = "../../../../test/search/unit/grep/output/tests.rs"]
mod tests;
