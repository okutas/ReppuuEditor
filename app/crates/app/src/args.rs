//! 起動引数

use std::ffi::OsString;
use std::path::PathBuf;

use reppuu_core::{CharCode, system_ansi_code_page, system_oem_code_page};
use reppuu_search::SearchOptions;
use reppuu_search::grep::{OutputFormat, OutputKind};

use crate::config;
use crate::grepargs::{GrepLaunch, GrepStartup};
use crate::startup::{ScrollOrigin, Startup};

/// `-` 1 つで始まるオプション名(小文字)。値が必要な名前は `=` か `:` が続き、不要な名前は何も続かない
const OPT_COL: &str = "x";
const OPT_LINE: &str = "y";
const OPT_VIEW_MODE: &str = "r";
const OPT_CODE: &str = "code";
const OPT_VIEW_COL: &str = "vx";
const OPT_VIEW_LINE: &str = "vy";
const OPT_TYPE: &str = "type";
const OPT_WIN_WIDTH: &str = "sx";
const OPT_WIN_HEIGHT: &str = "sy";
const OPT_WIN_X: &str = "wx";
const OPT_WIN_Y: &str = "wy";
const OPT_GROUP: &str = "group";
const OPT_GREP_MODE: &str = "grepmode";
const OPT_GREP_DIALOG: &str = "grepdlg";
const OPT_GREP_KEY: &str = "gkey";
const OPT_GREP_REPLACE: &str = "grepr";
const OPT_GREP_FILES: &str = "gfile";
const OPT_GREP_FOLDER: &str = "gfolder";
const OPT_GREP_CODE: &str = "gcode";
const OPT_GREP_OPTIONS: &str = "gopt";
const OPT_PROFILE: &str = "prof";
const OPT_PROFILE_MANAGER: &str = "profmgr";
const OPT_NO_WINDOW: &str = "nowin";
const OPT_DEBUG_MODE: &str = "debugmode";
/// レスポンスファイルの引数 `-@=<ファイル>` の名前
pub(crate) const OPT_RESPONSE: &str = "@";
/// `-` 1 つで始まるオプション名に使える、英字以外の文字(`-@` の `@`)
const OPT_NAME_EXTRA: char = '@';

/// Grep の指定(検索条件・検索場所・出力形式など)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepArgs {
    /// 検索条件。空の場合はファイル名検索
    pub query: Option<String>,
    /// 検索場所の文字列(`;` で複数指定。相対パスは作業フォルダー基準)
    pub dirs: String,
    /// 対象ファイルの文字列(未指定時は `*.*`)
    pub files: String,
    /// 除外ファイルの文字列
    pub exclude_files: String,
    /// 除外フォルダーの文字列
    pub exclude_dirs: String,
    /// 除外ファイルを正規表現で指定する
    pub exclude_regex: bool,
    /// サブフォルダーを検索しない
    pub no_subfolders: bool,
    /// 単語単位・大文字小文字の区別・正規表現
    pub options: SearchOptions,
    /// 該当行・該当部分・否該当行
    pub kind: OutputKind,
    /// ノーマル・ファイル毎・結果のみ
    pub format: OutputFormat,
    /// ファイルごとに最初の 1 件のみ検索
    pub first_only: bool,
    /// フォルダー毎に表示
    pub per_folder: bool,
    /// ベースフォルダー表示
    pub base_folder: bool,
    /// 文字コード指定(未指定時はファイルごとに自動判定)
    pub charset: Option<CharCode>,
    /// Grep 置換として実行する(検索条件が置換前文字列。空の置換後も指定可)
    pub replace_with: Option<String>,
    /// Grep 置換時にバックアップ(.bak)を作成しない
    pub no_backup: bool,
    /// 置換後文字列を Grep 開始時のクリップボードから読む(起動引数 `-GOPT` の `C`。`replace_with` より優先)
    pub replace_from_clipboard: bool,
    /// 結果のヘッダー行(条件など)とフッター行(件数など)を出力しない(起動引数 `-GOPT` の `H`)
    pub no_frame: bool,
}

impl Default for GrepArgs {
    fn default() -> Self {
        Self {
            query: None,
            dirs: String::new(),
            files: String::new(),
            exclude_files: String::new(),
            exclude_dirs: String::new(),
            exclude_regex: false,
            no_subfolders: false,
            options: SearchOptions::default(),
            kind: OutputKind::MatchedLine,
            format: OutputFormat::Normal,
            first_only: false,
            per_folder: false,
            base_folder: false,
            charset: None,
            replace_with: None,
            no_backup: false,
            replace_from_clipboard: false,
            no_frame: false,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    /// 開くファイル(`--` で始まらない最初の引数)
    pub path: Option<PathBuf>,
    /// 2 つ目以降のファイル(指定順。それぞれ新しいウィンドウで開く)
    pub more_paths: Vec<PathBuf>,
    /// `-CODE=<数>`(`:` も可、大文字小文字は不問): 自動判定せず指定の文字コードで開く。
    /// 99(自動判別)は指定なしに戻す。未知の値は無視する
    pub encoding: Option<CharCode>,
    /// `-X=桁`(`:` も可、大文字小文字は不問): 起動時のキャレット桁(1 始まり、行内の文字位置)。
    /// 1 以上の数値以外は無視する
    pub start_col: Option<usize>,
    /// `-Y=行`: 起動時のキャレット行(論理行、1 始まり)
    pub start_line: Option<usize>,
    /// `-R`: ビューモードで起動する
    pub view: bool,
    /// `-VX=桁`: 最初のファイル読込後に画面左端とする表示桁(半角 1 文字 = 1、1 始まり)
    pub view_col: Option<usize>,
    /// `-VY=行`: 最初のファイル読込後に画面上端とする論理行(1 始まり)
    pub view_line: Option<usize>,
    /// `-TYPE=<拡張子>` ほか、この起動で新規作成するウィンドウ・開く文書に適用する指定(タイプ・位置と大きさ・グループ)
    pub startup: Startup,
    /// `-GREPMODE`: Grep を開始するフラグ(条件と検索場所がそろったときのみ開始)
    pub grep_mode: bool,
    /// `-GREPDLG`: Grep パネルを開くフラグ
    pub grep_dialog: bool,
    /// `-GKEY`・`-GREPR`・`-GFILE`・`-GFOLDER`・`-GCODE`・`-GOPT` の値
    pub grep_launch: GrepLaunch,
    /// `-PROF=<名前>`: 起動するプロファイル(空文字は「(既定)」の指定。`=` のない `-PROF` は無視する。
    /// 名前の妥当性は起動時の規則で判定する)
    pub profile: Option<String>,
    /// `-PROFMGR`: 起動時にプロファイルマネージャを表示するフラグ
    pub profile_manager: bool,
    /// `-NOWIN`: ウィンドウを出さずに起動し、起動中は設定によらずタスクトレイ常駐にするフラグ
    /// (タスクトレイを利用できない起動では無視する。判定は起動のエントリポイントで行う)
    pub no_window: bool,
    /// `-DEBUGMODE`: 最初のウィンドウを空のアウトプットウィンドウにするフラグ(2 回目の起動では既存の烈風でアウトプットを前面に出す)
    pub debug_mode: bool,
}

/// `--` より前において、`-` 1 つで始まる引数(`-X=5`、`-r`、`-GREPMODE` など)から名前(小文字)と値を取り出す。
/// 名前は英字と `@`。後ろには `=` か `:` と値(最初の 1 つだけが区切りで、値中の `=`・`:` はそのまま)が続くか、
/// または何も続かない(値は None)。名前の直後が `=`・`:`・末尾のいずれでもない場合(`-X5` など)は未知の引数として None を返す
pub(crate) fn single_dash_option(s: &str) -> Option<(String, Option<&str>)> {
    let rest = s.strip_prefix('-').filter(|r| !r.starts_with('-'))?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphabetic() || c == OPT_NAME_EXTRA))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let (name, tail) = rest.split_at(end);
    let value = match tail {
        "" => None,
        t => Some(t.strip_prefix(['=', ':'])?),
    };
    Some((name.to_ascii_lowercase(), value))
}

/// 値が有効(`value` が Some)なときのみ `slot` を更新する(不正な値では前の値を維持して無視する)
fn keep_valid<T>(slot: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *slot = value;
    }
}

/// `-CODE=` の番号に対応する文字コード(0 SJIS、1 JIS、2 EUC、3 UTF-16、4 UTF-8、5 UTF-7、6 UTF-16BE、7 CESU-8、8 Latin1)
const CODE_NUMBERS: [(i64, CharCode); 9] = [
    (0, CharCode::Sjis),
    (1, CharCode::Jis),
    (2, CharCode::EucJp),
    (3, CharCode::Utf16Le),
    (4, CharCode::Utf8),
    (5, CharCode::Utf7),
    (6, CharCode::Utf16Be),
    (7, CharCode::Cesu8),
    (8, CharCode::Latin1),
];
/// `-CODE=` の値のうち、OS 既定の ANSI/OEM コードページおよび自動判別
const CODE_ANSI: i64 = 90;
const CODE_OEM: i64 = 91;
const CODE_AUTO: i64 = 99;

/// `-CODE=` の数値を読む。未知の番号・非数値・OS にないコードページは `None`。
/// 有効な値は `Some` で返し、中身は文字コード(自動判別 99 は指定なしを示す `None`)
fn parse_code_number(v: &str) -> Option<Option<CharCode>> {
    match v.trim().parse().ok()? {
        CODE_AUTO => Some(None),
        number => code_from_number(number).map(Some),
    }
}

/// `-CODE=`・`-GCODE=` の番号を文字コードに変換する。自動判別(99)・未知の番号・OS にないコードページは `None`
pub(crate) fn code_from_number(number: i64) -> Option<CharCode> {
    if let Some(&(_, code)) = CODE_NUMBERS.iter().find(|(n, _)| *n == number) {
        return Some(code);
    }
    let page = match number {
        CODE_ANSI => system_ansi_code_page().map(i64::from)?,
        CODE_OEM => system_oem_code_page().map(i64::from)?,
        CODE_AUTO => return None,
        n => n,
    };
    config::code_from_page_number(page)
}

/// 桁・行の値(1 以上の数)
fn parse_position(v: &str) -> Option<usize> {
    v.trim().parse().ok().filter(|&n| n >= 1)
}

/// ウィンドウの外側の幅・高さの値(画素。1 以上の数)
fn parse_pixels(v: &str) -> Option<u32> {
    v.trim().parse().ok().filter(|&n| n >= 1)
}

/// ウィンドウの外側の左上の位置の値(画素。負の数も可)
fn parse_coordinate(v: &str) -> Option<i32> {
    v.trim().parse().ok()
}

/// `-GROUP=` の値(0 以上の数)
fn parse_group_number(v: &str) -> Option<usize> {
    v.trim().parse().ok()
}

/// `-GCODE=` の値(数。`-CODE=` と同じ数)
fn parse_code_value(v: &str) -> Option<i64> {
    v.trim().parse().ok()
}

/// 拡張子として使用できない文字(ワイルドカード・パス区切り・拡張子欄の区切りなど)
const TYPE_EXT_FORBIDDEN: [char; 11] = ['*', '?', '/', '\\', ':', ';', '<', '>', '|', '"', ','];

/// `-TYPE=` の値(拡張子。先頭の `.` は除去)。空・禁止文字・空白・制御文字を含む場合は None
fn parse_type_ext(v: &str) -> Option<String> {
    let ext = v.trim().trim_start_matches('.');
    let usable = !ext.is_empty()
        && !ext
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || TYPE_EXT_FORBIDDEN.contains(&c));
    usable.then(|| ext.to_string())
}

impl Args {
    /// `args` はプログラム名を除いた引数
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut out = Self::default();
        // `--` より後ろは `-` で始まっていてもファイル名として扱う(指定順にすべて開く)
        let mut only_files = false;
        for arg in args {
            out.parse_arg(arg, &mut only_files);
        }
        out
    }

    /// 引数 1 つを解析する。`only_files` は `--` より後ろ(ファイル名のみ)に入ったかを示す
    fn parse_arg(&mut self, arg: OsString, only_files: &mut bool) {
        let s = arg.to_string_lossy().into_owned();
        if *only_files {
            self.add_path(PathBuf::from(arg));
            return;
        }
        if s == "--" {
            *only_files = true;
        } else if s.starts_with("--") {
            // 未知のオプションは無視する
        } else if s.starts_with('-') {
            // `-` 1 つで始まる引数(-X・-Y・-R・-CODE ほか)。未知のものは無視する
            self.apply_single_dash_option(&s);
        } else {
            self.add_path(PathBuf::from(arg));
        }
    }

    /// `-` 1 つで始まる引数を 1 つ解析する。未知の名前や不正な値はその引数だけ無視する
    /// (前の有効な値は残り、同じ引数を 2 回指定した場合は後者が有効になる)
    fn apply_single_dash_option(&mut self, s: &str) {
        let Some((name, value)) = single_dash_option(s) else {
            return;
        };
        match (name.as_str(), value) {
            (OPT_COL, Some(v)) => keep_valid(&mut self.start_col, parse_position(v)),
            (OPT_LINE, Some(v)) => keep_valid(&mut self.start_line, parse_position(v)),
            (OPT_VIEW_MODE, None) => self.view = true,
            (OPT_CODE, Some(v)) => {
                if let Some(code) = parse_code_number(v) {
                    self.encoding = code;
                }
            }
            (OPT_VIEW_COL, Some(v)) => keep_valid(&mut self.view_col, parse_position(v)),
            (OPT_VIEW_LINE, Some(v)) => keep_valid(&mut self.view_line, parse_position(v)),
            (OPT_TYPE, Some(v)) => keep_valid(&mut self.startup.type_ext, parse_type_ext(v)),
            (OPT_WIN_WIDTH, Some(v)) => {
                keep_valid(&mut self.startup.geometry.width, parse_pixels(v));
            }
            (OPT_WIN_HEIGHT, Some(v)) => {
                keep_valid(&mut self.startup.geometry.height, parse_pixels(v));
            }
            (OPT_WIN_X, Some(v)) => keep_valid(&mut self.startup.geometry.x, parse_coordinate(v)),
            (OPT_WIN_Y, Some(v)) => keep_valid(&mut self.startup.geometry.y, parse_coordinate(v)),
            (OPT_GROUP, Some(v)) => keep_valid(&mut self.startup.group, parse_group_number(v)),
            (OPT_GREP_MODE, None) => self.grep_mode = true,
            (OPT_GREP_DIALOG, None) => self.grep_dialog = true,
            (OPT_GREP_KEY, Some(v)) => self.grep_launch.key = Some(v.to_string()),
            (OPT_GREP_REPLACE, Some(v)) => self.grep_launch.replace = Some(v.to_string()),
            (OPT_GREP_FILES, Some(v)) => self.grep_launch.files = Some(v.to_string()),
            (OPT_GREP_FOLDER, Some(v)) => self.grep_launch.folder = Some(v.to_string()),
            (OPT_GREP_CODE, Some(v)) => keep_valid(&mut self.grep_launch.code, parse_code_value(v)),
            (OPT_GREP_OPTIONS, Some(v)) => self.grep_launch.options = Some(v.to_string()),
            (OPT_PROFILE, Some(v)) => self.profile = Some(v.to_string()),
            (OPT_PROFILE_MANAGER, None) => self.profile_manager = true,
            (OPT_NO_WINDOW, None) => self.no_window = true,
            (OPT_DEBUG_MODE, None) => self.debug_mode = true,
            _ => {}
        }
    }

    /// `-NOWIN` 指定時、最初のウィンドウに渡さないオプションを除外する(ウィンドウを出さないため、あとで最初に開くウィンドウへ
    /// 起動引数のファイル・Grep・位置と大きさ・スクロール位置・タイプを適用しない)。除外した項目があれば true。
    /// ビューモード(`-R`)も除外する(ファイル向けの指定であり、あとでトレイから開く空のウィンドウに適用しないため)。
    /// その他の指定(`-X`・`-Y`・`-CODE`・`-GROUP` など)は残す(ファイルがなければ影響しない)
    pub fn drop_window_options(&mut self) -> bool {
        let had = self.path.is_some()
            || self.view
            || !self.more_paths.is_empty()
            || self.grep_mode
            || self.grep_dialog
            || self.grep_launch != GrepLaunch::default()
            || !self.startup.geometry.is_empty()
            || self.startup.type_ext.is_some()
            || self.view_col.is_some()
            || self.view_line.is_some();
        self.path = None;
        self.more_paths.clear();
        self.view = false;
        self.grep_mode = false;
        self.grep_dialog = false;
        self.grep_launch = GrepLaunch::default();
        self.startup.geometry = Default::default();
        self.startup.type_ext = None;
        self.view_col = None;
        self.view_line = None;
        had
    }

    /// 起動時の Grep 指定(`-GREPMODE`・`-GREPDLG`)
    pub fn grep_startup(&self) -> GrepStartup {
        self.grep_launch.startup(self.grep_mode, self.grep_dialog)
    }

    /// 最初のファイル読込後に適用する画面左端の桁・上端の行(`-VX`・`-VY`。内部は 0 始まり)
    pub fn scroll_origin(&self) -> Option<ScrollOrigin> {
        ScrollOrigin::from_positions(self.view_col, self.view_line)
    }

    /// 開くファイルを追加する(最初の 1 つは `path`、2 つ目以降は `more_paths`)
    fn add_path(&mut self, path: PathBuf) {
        if self.path.is_none() {
            self.path = Some(path);
        } else {
            self.more_paths.push(path);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/args/tests.rs"]
mod tests;
