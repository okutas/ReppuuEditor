//! Grep 起動引数(`-GREPMODE`・`-GKEY` ほか)の変換処理。UI を持たない純粋な関数のみを置く。
//!
//! 初回起動時の引数と 2 回目の起動から渡された依頼は、いずれも同じ `GrepLaunch` を同じ関数で `GrepArgs` に変換する
//! (解釈ロジックを 2 か所に書かない)。`-GOPT` が無い場合はフラグがすべて未指定として扱う
//! (`GrepArgs` の既定値とは異なり、サブフォルダーを検索せず、該当部分を出力し、バックアップを作らない)。

use reppuu_search::SearchOptions;
use reppuu_search::grep::{OutputFormat, OutputKind};

use crate::args::{GrepArgs, code_from_number};

/// `-GOPT` の文字: サブフォルダーも探す
const OPT_SUBFOLDERS: char = 'S';
/// 大文字と小文字を区別する
const OPT_CASE: char = 'L';
/// 正規表現
const OPT_REGEX: char = 'R';
/// 該当行を出す(無ければ該当部分だけ)
const OPT_LINE: char = 'P';
/// 単語単位で探す
const OPT_WORD: char = 'W';
/// 出力の形: ノーマル・ファイル毎・結果のみ
const OPT_FORMAT_NORMAL: char = '1';
const OPT_FORMAT_PER_FILE: char = '2';
const OPT_FORMAT_RESULT_ONLY: char = '3';
/// 文字コードを自動判別にする
const OPT_AUTO_CODE: char = 'K';
/// ファイル毎最初のみ
const OPT_FIRST_ONLY: char = 'F';
/// ベースフォルダー表示
const OPT_BASE_FOLDER: char = 'B';
/// フォルダー毎に表示
const OPT_PER_FOLDER: char = 'G';
/// 置換後の文字列をクリップボードから読む
const OPT_CLIPBOARD: char = 'C';
/// Grep 置換でバックアップを作る
const OPT_BACKUP: char = 'O';
/// 除外ファイルを正規表現で書く
const OPT_EXCLUDE_REGEX: char = 'E';
/// Grep の結果の頭と終わりの行を出さない
const OPT_NO_FRAME: char = 'H';
// `X`・`U` は、受けて無視する(`parse` の `_` の枝)

/// `-GOPT` の文字から決まる指定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrepFlags {
    pub subfolders: bool,
    pub case_sensitive: bool,
    pub regex: bool,
    /// 該当行を出す(偽なら該当部分)
    pub matched_line: bool,
    pub whole_word: bool,
    pub format: OutputFormat,
    /// 文字コードを自動判別にする(`-GCODE` より優先)
    pub auto_code: bool,
    pub first_only: bool,
    pub base_folder: bool,
    pub per_folder: bool,
    /// 置換後の文字列をクリップボードから読む
    pub clipboard: bool,
    pub backup: bool,
    pub exclude_regex: bool,
    /// 結果の頭と終わりの行を出さない
    pub no_frame: bool,
}

impl GrepFlags {
    /// 文字が 1 つも無いとき(`-GOPT` が無いとき)の値
    pub const NONE: GrepFlags = GrepFlags {
        subfolders: false,
        case_sensitive: false,
        regex: false,
        matched_line: false,
        whole_word: false,
        format: OutputFormat::Normal,
        auto_code: false,
        first_only: false,
        base_folder: false,
        per_folder: false,
        clipboard: false,
        backup: false,
        exclude_regex: false,
        no_frame: false,
    };

    /// `-GOPT` の文字の並びを読む。大文字小文字は問わず、知らない文字は無視する。
    /// 出力の形(1・2・3)は、複数あれば最後のもの
    pub fn parse(text: &str) -> Self {
        let mut f = Self::NONE;
        for c in text.chars() {
            match c.to_ascii_uppercase() {
                OPT_SUBFOLDERS => f.subfolders = true,
                OPT_CASE => f.case_sensitive = true,
                OPT_REGEX => f.regex = true,
                OPT_LINE => f.matched_line = true,
                OPT_WORD => f.whole_word = true,
                OPT_FORMAT_NORMAL => f.format = OutputFormat::Normal,
                OPT_FORMAT_PER_FILE => f.format = OutputFormat::PerFile,
                OPT_FORMAT_RESULT_ONLY => f.format = OutputFormat::ResultOnly,
                OPT_AUTO_CODE => f.auto_code = true,
                OPT_FIRST_ONLY => f.first_only = true,
                OPT_BASE_FOLDER => f.base_folder = true,
                OPT_PER_FOLDER => f.per_folder = true,
                OPT_CLIPBOARD => f.clipboard = true,
                OPT_BACKUP => f.backup = true,
                OPT_EXCLUDE_REGEX => f.exclude_regex = true,
                OPT_NO_FRAME => f.no_frame = true,
                _ => {}
            }
        }
        f
    }
}

/// `-GKEY`・`-GREPR`・`-GFILE`・`-GFOLDER`・`-GCODE`・`-GOPT` の、読んだままの値
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrepLaunch {
    /// 条件(`-GKEY`)。空ならファイル名検索
    pub key: Option<String>,
    /// 置換後(`-GREPR`)。あれば Grep 置換
    pub replace: Option<String>,
    /// 対象ファイル(`-GFILE`)
    pub files: Option<String>,
    /// 検索場所(`-GFOLDER`。`;` で複数)
    pub folder: Option<String>,
    /// 文字コードの数(`-GCODE`。`-CODE` と同じ数)
    pub code: Option<i64>,
    /// `-GOPT` の文字
    pub options: Option<String>,
}

/// 起動時の Grep 動作方針
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrepStartup {
    /// 何もしない
    None,
    /// Grep を開始する
    Start,
    /// Grep パネルを開く
    Panel,
}

impl GrepLaunch {
    /// 起動フラグ(`-GREPMODE`・`-GREPDLG`)と引数から Grep 動作方針を決める。
    /// パネル表示フラグがあれば `-GREPMODE` があっても実行は開始しない。
    /// 開始するのは `-GREPMODE` があり、条件と検索場所の両方が指定されている場合のみ
    pub fn startup(&self, mode: bool, dialog: bool) -> GrepStartup {
        if dialog {
            GrepStartup::Panel
        } else if mode && self.key.is_some() && self.folder.is_some() {
            GrepStartup::Start
        } else {
            GrepStartup::None
        }
    }

    /// `GrepArgs` に読み替える
    pub fn to_grep_args(&self) -> GrepArgs {
        let flags = GrepFlags::parse(self.options.as_deref().unwrap_or_default());
        let charset = if flags.auto_code {
            None
        } else {
            self.code.and_then(code_from_number)
        };
        GrepArgs {
            query: self.key.clone(),
            dirs: self.folder.clone().unwrap_or_default(),
            files: self.files.clone().unwrap_or_default(),
            exclude_regex: flags.exclude_regex,
            no_subfolders: !flags.subfolders,
            options: SearchOptions {
                case_sensitive: flags.case_sensitive,
                whole_word: flags.whole_word,
                regex: flags.regex,
            },
            kind: if flags.matched_line {
                OutputKind::MatchedLine
            } else {
                OutputKind::MatchedPart
            },
            format: flags.format,
            first_only: flags.first_only,
            per_folder: flags.per_folder,
            base_folder: flags.base_folder,
            charset,
            replace_with: self.replace.clone(),
            replace_from_clipboard: self.replace.is_some() && flags.clipboard,
            no_backup: !flags.backup,
            no_frame: flags.no_frame,
            ..GrepArgs::default()
        }
    }
}

/// 検索場所欄の文字列 `field` 内の相対パスを `base` 基準の絶対パスへ変換し、欄の形式に整形し直す
/// (各フォルダーを `"` で囲み `;` で結合)。解釈できない場合(閉じていない `"` や空)は元の文字列をそのまま返す
pub fn absolute_places(field: &str, base: &std::path::Path) -> String {
    match reppuu_search::grep::parse_places(field, Some(base)) {
        Ok(places) => places
            .iter()
            .map(|p| format!("\"{}\"", p.display()))
            .collect::<Vec<_>>()
            .join(";"),
        Err(_) => field.to_string(),
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/grepargs/tests.rs"]
mod tests;
