//! ウィンドウのタイトル・タブの題・ファイル名の簡易表示の app 側の組み立て。
//! 書式の展開そのもの(`reppuu_view` の `expand_format`)に、ウィンドウの情報(`WinInfo`)・設定・日時を渡す。
//! ウィンドウのタイトルとタブの文字は、同じ関数を通る(タブはキャレットの情報を持たず、いつもアクティブ)。

use std::cell::OnceCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use reppuu_config::{Id, Lang, Location, NameRule, expand_meta, language, tr};
use reppuu_core::{EolMode, first_line_with, word_range_at};
use reppuu_platform::{DateTimeFormat, DateTimeText, MetaEnv};
use reppuu_view::{
    CountUnit, FormatVars, count_selection, display_name, expand_format, format_uses, strings,
};

use crate::app::Win;
use crate::config::Prefs;
use crate::tabs::TabCtx;
use crate::winlist::WinInfo;

/// 無題の文書の通し番号(プロセスの中で、無題の文書に番号を付けた順に 1 から。閉じても詰めず、再使用しない)
static NEXT_UNTITLED: AtomicU32 = AtomicU32::new(1);

/// 新しい無題の番号
pub(crate) fn next_untitled_no() -> u32 {
    NEXT_UNTITLED.fetch_add(1, Ordering::Relaxed)
}

/// ファイル名の簡易表示(置換と、長いパスの省略)の設定
#[derive(Clone, Debug)]
pub(crate) struct NameStyle {
    rules: Vec<NameRule>,
    /// 省略する幅(半角の桁数)。省略しないなら None
    ellipsis: Option<usize>,
    /// メタ文字列 `%REPPUUDATA%` の値(設定ファイルのあるフォルダー。設定を使わないときは None)
    data_dir: Option<String>,
}

impl NameStyle {
    /// 設定から作る
    pub(crate) fn new(prefs: &Prefs, loc: Option<&Location>) -> Self {
        Self {
            rules: prefs.name_replace.clone(),
            ellipsis: prefs.path_ellipsis,
            data_dir: loc.map(|l| l.dir().display().to_string()),
        }
    }

    /// 簡易表示の文字列
    pub(crate) fn display(&self, path: &str) -> String {
        let env: OnceCell<Box<dyn MetaEnv>> = OnceCell::new();
        // `%` を含む置換前だけ、OS の値を引く
        let expand = |s: &str| {
            if s.contains('%') {
                let env =
                    env.get_or_init(|| reppuu_platform_win::create_meta_env(self.data_dir.clone()));
                expand_meta(s, env.as_ref())
            } else {
                s.to_string()
            }
        };
        display_name(path, &self.rules, self.ellipsis, &expand)
    }
}

/// 題の展開に使う、設定と OS の値
pub(crate) struct TitleEnv<'a> {
    pub names: &'a NameStyle,
    pub date_time: &'a dyn DateTimeText,
    pub date_format: &'a DateTimeFormat,
    pub time_format: &'a DateTimeFormat,
    /// 設定ファイルのパス(設定を使わないときは空)
    pub settings_path: &'a str,
    /// 今のプロファイルの名前(「(既定)」のときと、設定を使わないときは空)
    pub profile: &'a str,
}

/// キャレットの位置・選択に依る値(ウィンドウのタイトルだけが持つ)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaretVars {
    /// 選択の最初の 1 行。選択が無ければキャレットの位置の単語
    pub text: Option<String>,
    /// 論理桁(行の先頭からキャレットまでのバイト数 + 1)
    pub x: Option<u32>,
    /// 論理行(1 から)
    pub y: Option<u32>,
}

/// パスのフォルダー(無ければ空)
fn dir_of(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("")
}

/// 書式 `format` を、ウィンドウの情報 `info` で展開する。`inactive` は非アクティブ(条件 `I`)。
/// 展開した結果が空のときの扱いは、呼び出し側
pub(crate) fn expand_title(
    format: &str,
    info: &WinInfo,
    inactive: bool,
    caret: &CaretVars,
    env: &TitleEnv,
) -> String {
    let uses = format_uses(format);
    let path = info.path.as_deref();
    // Grep の結果・アウトプットのウィンドウ(名前を付けて保存したあとは、ファイルのあるウィンドウとして扱う)。
    // 条件 `w` は、Grep の結果なら 1、アウトプットなら 2。名前(`$h`)は、どちらも結果の題
    let grep_title = info.result_title.as_deref().filter(|_| path.is_none());
    let path_display = path.map(|p| env.names.display(p));
    let dir_display = path.map(|p| env.names.display(dir_of(p)));
    let (date, time) = if uses.time {
        (
            env.date_time.date_text(env.date_format).unwrap_or_default(),
            env.date_time.time_text(env.time_format).unwrap_or_default(),
        )
    } else {
        (String::new(), String::new())
    };
    let stamp = |on: bool, time: bool| {
        let at = info.stamp.filter(|_| on)?;
        if time {
            env.date_time.time_text_at(env.time_format, at).ok()
        } else {
            env.date_time.date_text_at(env.date_format, at).ok()
        }
    };
    let stamp_date = stamp(format.contains("$D"), false);
    let stamp_time = stamp(format.contains("$T"), true);
    let exe_path = if format.contains("$S") {
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mode_mark = format!(
        "{}{}",
        if info.view_mode {
            strings::view_mode_suffix()
        } else if info.read_only {
            strings::read_only_suffix()
        } else {
            ""
        },
        if info.macro_recording {
            tr(Id::TitleMacroRecording)
        } else {
            ""
        }
    );
    let vars = FormatVars {
        inactive,
        view_mode: info.view_mode,
        read_only: info.read_only,
        modified: info.modified,
        grep_window: grep_title.is_some() && !info.output_window,
        output_window: grep_title.is_some() && info.output_window,
        macro_recording: info.macro_recording,
        path,
        path_display: path_display.as_deref(),
        dir_display: dir_display.as_deref(),
        grep_title,
        untitled_no: info.untitled_no,
        type_name: &info.type_name,
        caret_text: caret.text.as_deref(),
        caret_x: caret.x,
        caret_y: caret.y,
        date: &date,
        time: &time,
        stamp_date: stamp_date.as_deref(),
        stamp_time: stamp_time.as_deref(),
        app_name: strings::app_name(),
        version: env!("CARGO_PKG_VERSION"),
        exe_path: &exe_path,
        settings_path: env.settings_path,
        macro_path: "",
        profile: env.profile,
        mode_mark: &mode_mark,
        recovered_mark: if info.recovered {
            strings::recovered_suffix()
        } else {
            ""
        },
        untitled: strings::untitled(),
        not_saved: strings::title_not_saved(),
    };
    expand_format(format, &vars)
}

/// ウィンドウのタイトル。展開した結果が空なら、アプリ名
pub(crate) fn window_title_text(
    format: &str,
    info: &WinInfo,
    inactive: bool,
    caret: &CaretVars,
    env: &TitleEnv,
) -> String {
    let text = expand_title(format, info, inactive, caret, env);
    if text.trim().is_empty() {
        strings::app_name().to_string()
    } else {
        text
    }
}

/// タブの文字(アクティブ扱い・キャレットの値は空)。展開した結果が空なら「(無題)」
pub(crate) fn tab_title_text(format: &str, info: &WinInfo, env: &TitleEnv) -> String {
    let text = expand_title(format, info, false, &CaretVars::default(), env);
    if text.trim().is_empty() {
        strings::untitled().to_string()
    } else {
        text
    }
}

impl Win {
    /// ファイル名の簡易表示の設定(今の設定から)
    pub(crate) fn name_style(&self) -> NameStyle {
        NameStyle::new(&self.prefs, self.config_loc.as_ref())
    }

    /// 今のタイプの名前(画面の言語に合わせる)
    pub(crate) fn type_display_name(&self) -> String {
        let english = language() == Lang::En;
        self.prefs.types.types()[self.type_index()]
            .display_name(english)
            .to_string()
    }

    /// 無題の通し番号(パスも Grep の結果の名前も無い文書に、初めて必要になったとき付ける)
    pub(crate) fn untitled_number(&self) -> u32 {
        let untitled = self.editor.doc.path.is_none() && self.result_title.is_none();
        if untitled && self.untitled_no.get() == 0 {
            self.untitled_no.set(next_untitled_no());
        }
        self.untitled_no.get()
    }

    /// 題の展開に使う設定と OS の値を作って `f` に渡す
    pub(crate) fn with_title_env<R>(&self, f: impl FnOnce(&TitleEnv) -> R) -> R {
        let names = self.name_style();
        let settings_path = self
            .config_loc
            .as_ref()
            .map(|l| l.settings_path().display().to_string())
            .unwrap_or_default();
        f(&TitleEnv {
            names: &names,
            date_time: self.date_time.as_ref(),
            date_format: &self.prefs.date_format,
            time_format: &self.prefs.time_format,
            settings_path: &settings_path,
            profile: self
                .config_loc
                .as_ref()
                .and_then(|l| l.profile())
                .unwrap_or_default(),
        })
    }

    /// タブの文字・パス名の一覧を作る材料を作って `f` に渡す
    pub(crate) fn with_tab_ctx<R>(&self, f: impl FnOnce(&TabCtx) -> R) -> R {
        self.with_title_env(|env| {
            f(&TabCtx {
                format: &self.prefs.tab_title,
                env,
            })
        })
    }

    /// 今のウィンドウの題の書式(アクティブか非アクティブか)
    fn title_format(&self) -> &str {
        if self.focused {
            &self.prefs.title_active
        } else {
            &self.prefs.title_inactive
        }
    }

    /// キャレットの位置・選択に依る値(書式が使うときだけ作る)
    pub(crate) fn title_caret(&self) -> CaretVars {
        let buf = &self.editor.doc.buffer;
        let sel = self.editor.selection();
        let line = buf.line_of(sel.caret);
        // 論理桁: 行の先頭からキャレットまでを文書の文字コードで書いたバイト数 + 1(1 行 4096 バイトまで)
        let start = buf.line_start(line);
        let end = buf.align_down(sel.caret.min(start + COLUMN_BYTES_MAX));
        let bytes = count_selection(
            buf,
            start..end.max(start),
            CountUnit::Bytes(self.editor.doc.code),
            &AtomicBool::new(false),
        )
        .unwrap_or(0);
        let text = if sel.is_empty() {
            let (a, b) = word_range_at(buf, sel.caret);
            buf.slice(a..b.min(a + FIRST_LINE_BYTES_MAX))
        } else {
            let to = buf.line_end(buf.line_of(sel.start()));
            buf.slice(sel.start()..to.min(sel.end()))
        };
        CaretVars {
            text: Some(first_line(&text, FIRST_LINE_BYTES_MAX, buf.eol_mode())),
            x: Some(u32::try_from(bytes).unwrap_or(u32::MAX).saturating_add(1)),
            y: Some(u32::try_from(line).unwrap_or(u32::MAX).saturating_add(1)),
        }
    }

    /// ウィンドウの題(今の書式で展開したもの)
    pub(crate) fn title_string(&self) -> String {
        let format = self.title_format();
        let caret = if format_uses(format).caret {
            self.title_caret()
        } else {
            CaretVars::default()
        };
        let info = self.info();
        self.with_title_env(|env| window_title_text(format, &info, !self.focused, &caret, env))
    }

    /// 題の書式がキャレット・選択を参照するとき、選択や本文が変わっていれば題を再構築する(イベント処理後に呼ぶ)
    pub(crate) fn sync_title_caret(&mut self) {
        if !format_uses(self.title_format()).caret {
            self.title_caret_key = None;
            return;
        }
        let key = (self.editor.selection(), self.generation);
        if self.title_caret_key != Some(key) {
            self.title_caret_key = Some(key);
            self.update_title();
        }
    }
}

/// 題の書式の `$x` で数える、行の先頭からのバイト数の上限
const COLUMN_BYTES_MAX: usize = 4096;
/// 題の書式の `$C` の長さの上限(バイト。UTF-8)
const FIRST_LINE_BYTES_MAX: usize = 259;

/// `text` の最初の 1 行(改行を除く。改行は `mode`(今の文書の指定)で見る)。
/// `max` バイトを超える分は、文字の途中で切らずに捨てる
fn first_line(text: &str, max: usize, mode: EolMode) -> String {
    let line = first_line_with(text, mode);
    let mut end = line.len().min(max);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].to_string()
}

#[cfg(test)]
#[path = "../../../test/app/unit/titles/tests.rs"]
pub(crate) mod tests;
