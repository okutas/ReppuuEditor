//! 検索の状態管理と結果判定ロジック。ウィンドウを生成せずに検証できる部分を分離している。
//!
//! 「検索の開始」(`SearchState::begin_with`)と「結果を受けて反映を決める」(`SearchState::finish`)を
//! 別の関数に分けている。間の実行（UI スレッドで時間予算分だけ検索し、続きをバックグラウンドスレッドで処理する）は
//! 呼び出し側が行う。

use std::ops::Range;
use std::sync::Arc;

use reppuu_config::{DiffSettings, GrepSettings};
use reppuu_core::{EolMode, Selection, TextBuffer, first_line_with, word_range_at};
use reppuu_platform::RegexLibrary;
use reppuu_search::{
    Direction, FindJob, FindRequest, Matcher, PatternError, SearchOptions, Step, WindowConfig,
};
use reppuu_view::strings;

/// 検索語の初期値に使う文字列の最大のバイト数(巨大な選択を丸ごと入力欄に入れない)
const INITIAL_QUERY_MAX_BYTES: usize = 4096;

/// 今の検索(アプリを閉じるまで覚える)
pub struct SearchState {
    pub query: String,
    pub opts: SearchOptions,
    /// 見つからないときにメッセージを表示
    pub show_message: bool,
    /// 検索パネルを自動的に閉じる
    pub auto_close: bool,
    /// 先頭(末尾)から再検索する
    pub wrap: bool,
    /// Grep パネルの選択状態(チェック・ラジオ・文字コード。ウィンドウ間で共有し、次回起動時にも保持する)
    pub grep: GrepSettings,
    /// ファイル比較ダイアログの選択状態(ウィンドウ間で共有し、次回起動時にも保持する)
    pub diff: DiffSettings,
    /// 超長い行の検索ウィンドウ幅とオーバーラップ(検索・置換・検索マークに適用)
    pub window: WindowConfig,
    /// コンパイル済みの照合器と、そのもとになった検索語・条件・正規表現ライブラリ
    cache: Option<MatcherCache>,
    /// 直前の一致(長さ 0 の一致で止まり続けないため)
    last_match: Option<Range<usize>>,
}

/// コンパイル済み照合器と、その作成元条件(検索語・オプション・改行モード・正規表現ライブラリ)
struct MatcherCache {
    query: String,
    opts: SearchOptions,
    mode: EolMode,
    library: Option<LibraryKey>,
    matcher: Arc<Matcher>,
}

/// 正規表現ライブラリの識別キー(`Arc` のポインター。読み込んだ DLL は解放しないため、同じ値が別 DLL に再利用されることはない)
type LibraryKey = usize;

/// 正規表現ライブラリの識別キー。ライブラリが無い(内蔵エンジンを使う)場合は None
fn library_key(library: Option<&Arc<dyn RegexLibrary>>) -> Option<LibraryKey> {
    library.map(|l| Arc::as_ptr(l).cast::<()>() as LibraryKey)
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            opts: SearchOptions::default(),
            show_message: true,
            auto_close: true,
            wrap: false,
            grep: GrepSettings::default(),
            diff: DiffSettings::default(),
            window: WindowConfig::default(),
            cache: None,
            last_match: None,
        }
    }
}

/// 検索を始められなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindError {
    /// 検索語が空
    EmptyQuery,
    /// 正規表現の書き方が正しくない(原因は英語のまま)
    Pattern(String),
}

/// 検索の結果を、画面にどう反映するか
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// 選ぶ範囲(キャレットは先頭)
    pub select: Option<Range<usize>>,
    /// ステータスバー左側の通知メッセージ
    pub status: Option<String>,
    /// メッセージボックスの本文(見つからないとき、設定に応じて表示)
    pub message: Option<String>,
    /// 警告音を鳴らす(見つからず、メッセージを出さない設定のとき)
    pub beep: bool,
}

impl SearchState {
    /// 現在の検索語・条件に対応する照合器を返す。条件が変わっていなければ再利用する(F3 のたびにコンパイルしない)。
    /// 改行扱い(`mode`)と正規表現ライブラリ指定(正規表現有効時のみ使用)もキャッシュ条件に含み、変われば再構築する
    pub fn matcher_with(
        &mut self,
        mode: EolMode,
        library: Option<&Arc<dyn RegexLibrary>>,
    ) -> Result<Arc<Matcher>, FindError> {
        let key = library_key(library);
        if let Some(c) = &self.cache
            && c.query == self.query
            && c.opts == self.opts
            && c.mode == mode
            && c.library == key
        {
            return Ok(c.matcher.clone());
        }
        match Matcher::new_with_library(&self.query, self.opts, mode, library) {
            Ok(m) => {
                let m = Arc::new(m);
                self.cache = Some(MatcherCache {
                    query: self.query.clone(),
                    opts: self.opts,
                    mode,
                    library: key,
                    matcher: m.clone(),
                });
                Ok(m)
            }
            Err(PatternError::Empty) => Err(FindError::EmptyQuery),
            Err(PatternError::Syntax(e)) => Err(FindError::Pattern(e)),
        }
    }

    /// 検索リクエストを組み立てる。下検索の開始位置は選択の末尾、上検索は選択の先頭(選択が無ければキャレット)
    pub fn request(&self, sel: Selection, dir: Direction) -> FindRequest {
        let from = match dir {
            Direction::Forward => sel.end(),
            Direction::Backward => sel.start(),
        };
        // 直前の一致が長さ 0 で、その位置にいるなら、同じ所で止まり続けないよう飛ばす
        let skip_empty_at_from = self
            .last_match
            .as_ref()
            .is_some_and(|m| m.start == m.end && m.start == from);
        FindRequest {
            from,
            dir,
            wrap: self.wrap,
            skip_empty_at_from,
        }
    }

    /// 検索を開始する。照合器(改行モードと正規表現ライブラリ指定による)とリクエストから、
    /// 進捗を持つ検索ジョブを生成する
    pub fn begin_with(
        &mut self,
        sel: Selection,
        dir: Direction,
        mode: EolMode,
        library: Option<&Arc<dyn RegexLibrary>>,
    ) -> Result<FindJob, FindError> {
        let matcher = self.matcher_with(mode, library)?;
        let req = self.request(sel, dir);
        Ok(FindJob::new(matcher, req, self.window))
    }

    /// 検索の結果を受けて、反映する内容を決める(直前の一致も覚える)
    pub fn finish(&mut self, step: Step, dir: Direction) -> Report {
        let forward = dir == Direction::Forward;
        match step {
            Step::Found { range, wrapped } => {
                self.last_match = Some(range.clone());
                Report {
                    select: Some(range),
                    status: wrapped.then(|| strings::wrapped(forward).to_string()),
                    ..Report::default()
                }
            }
            Step::NotFound => Report {
                status: Some(
                    if forward {
                        strings::not_found_forward()
                    } else {
                        strings::not_found_backward()
                    }
                    .to_string(),
                ),
                message: self
                    .show_message
                    .then(|| strings::not_found_message(forward, &self.query)),
                beep: !self.show_message,
                ..Report::default()
            },
            // 続きはバックグラウンド検索の結果で反映する。中止時は何もしない
            Step::Pending | Step::Canceled => Report::default(),
        }
    }

    /// 置換後の直前一致位置を更新する。長さ 0 の一致を置換した場合はその位置(`Some`)を記憶し、
    /// 次回検索で同位置の空一致をスキップする。それ以外はリセットする
    pub fn note_replaced(&mut self, empty_at: Option<usize>) {
        self.last_match = empty_at.map(|p| p..p);
    }

    /// Ctrl+F3 で選択から検索マークを付けるときの検索語・条件にする
    /// (選択の最初の 1 行。正規表現と単語単位は外し、大小の区別はそのまま)
    pub fn set_mark_query(&mut self, query: String) {
        self.query = query;
        self.opts.regex = false;
        self.opts.whole_word = false;
    }
}

/// 選択の最初の 1 行(選択が無ければ空)。改行は本文の指定(`buf.eol_mode()`)で見る
pub fn selection_first_line(buf: &TextBuffer, sel: Selection) -> String {
    if sel.is_empty() {
        return String::new();
    }
    let end = buf.align_down(sel.end().min(sel.start() + INITIAL_QUERY_MAX_BYTES));
    first_line_with(&buf.slice(sel.start()..end), buf.eol_mode()).to_string()
}

/// 検索パネルを開く際の検索語初期値: 選択の最初の 1 行、無ければキャレット位置の単語、
/// それも取れなければ前回の検索語を返す。空白・改行だけの範囲は単語とみなさない。
/// `from_cursor` が偽(設定)の場合は選択や単語を見ず、前回の検索語を返す
pub fn initial_query(buf: &TextBuffer, sel: Selection, last: &str, from_cursor: bool) -> String {
    if !from_cursor {
        return last.to_string();
    }
    let line = selection_first_line(buf, sel);
    if !line.is_empty() {
        return line;
    }
    if sel.is_empty() {
        let (a, b) = word_range_at(buf, sel.caret);
        let b = buf.align_down(b.min(a + INITIAL_QUERY_MAX_BYTES));
        let word = buf.slice(a..b);
        if !word.trim().is_empty() {
            return first_line_with(&word, buf.eol_mode()).to_string();
        }
    }
    last.to_string()
}

#[cfg(test)]
#[path = "../../../test/app/unit/find/tests.rs"]
mod tests;
