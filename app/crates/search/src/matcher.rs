//! 検索語と条件から構築する照合器。
//!
//! すべて `fancy-regex` の `Regex` 1 つにコンパイルする。正規表現でない場合は検索語をエスケープして組み立てる。
//! 大文字小文字を区別しない場合は先頭に `(?i)` を付ける。単語単位検索では、空白で区切った語の OR にして、
//! 一致の前後が単語境界になっているもののみを採用する。
//! 正規表現が有効なときのみ、正規表現ライブラリ（外部 DLL）があればそちらを使用する（`new_with_library`）。

use std::ops::Range;
use std::sync::Arc;

use fancy_regex::Regex;
use reppuu_core::{CharClass, EolMode, char_class, tally_with};
use reppuu_encoding::base_char;
use reppuu_platform::{RegexLibrary, SEARCH_COLORS};

use crate::library::LibraryRegex;

/// 正規表現ライブラリに渡すオプション: 大小無視 / 大小区別
const LIBRARY_OPTION_IGNORE_CASE: &str = "i";
const LIBRARY_OPTION_CASE_SENSITIVE: &str = "";

/// 検索の条件
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// 英大文字と小文字を区別する
    pub case_sensitive: bool,
    /// 単語単位で探す(正規表現のときは無視する)
    pub whole_word: bool,
    /// 正規表現
    pub regex: bool,
}

/// 照合器を作れなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    /// 検索語が空（単語単位検索で空白のみの場合も含む）
    Empty,
    /// 正規表現の構文エラー。中身は `fancy-regex` が返すエラーメッセージ（英語のまま）
    Syntax(String),
}

impl std::fmt::Display for PatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatternError::Empty => f.write_str("empty pattern"),
            PatternError::Syntax(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for PatternError {}

/// 照合に使う正規表現(内蔵か、正規表現ライブラリで作ったもの)
#[derive(Debug)]
enum Engine {
    Builtin(Regex),
    Library(LibraryRegex),
}

/// コンパイル済みの照合器。構築後は不変（バックグラウンドスレッドと共有してよい）
#[derive(Debug)]
pub struct Matcher {
    /// `None` は何にも一致しない（検索語に改行が含まれている場合）
    re: Option<Engine>,
    opts: SearchOptions,
    /// 単語単位検索が有効か（正規表現でない場合のみ）
    whole_word: bool,
    /// 単語単位検索で語が 2 つ以上あるときの語リスト（指定順、重複も維持。読み替え後、
    /// 大小を区別しない場合は小文字に統一したもの）。一致箇所の色番号の決定に使用する。そうでなければ空
    mark_words: Vec<String>,
}

impl Matcher {
    pub fn new(pattern: &str, opts: SearchOptions) -> Result<Matcher, PatternError> {
        Self::new_with(pattern, opts, EolMode::Ascii)
    }

    /// `new` に改行判定モードの指定を追加した版。`Unicode` のとき、正規表現でない検索語に NEL・LS・PS が含まれていたら、
    /// 行単位の検索では一致しない（CR・LF を含む場合と同じ）
    pub fn new_with(
        pattern: &str,
        opts: SearchOptions,
        eol_mode: EolMode,
    ) -> Result<Matcher, PatternError> {
        Self::new_with_library(pattern, opts, eol_mode, None)
    }

    /// `new_with` に正規表現ライブラリの指定を追加した版。正規表現が有効かつ `library` が `Some` のときのみライブラリを使用する
    /// （非正規表現・単語単位検索は常に内蔵エンジン）。エラーメッセージはライブラリが返した文言
    pub fn new_with_library(
        pattern: &str,
        opts: SearchOptions,
        eol_mode: EolMode,
        library: Option<&Arc<dyn RegexLibrary>>,
    ) -> Result<Matcher, PatternError> {
        if pattern.is_empty() {
            return Err(PatternError::Empty);
        }
        // ラウンドトリップしない SJIS の符号を表す文字は、本来の文字に読み替えてからコンパイルする
        let pattern: String = pattern.chars().map(base_char).collect();
        let whole_word = opts.whole_word && !opts.regex;
        let mut mark_words = Vec::new();
        let body = if opts.regex {
            pattern
        } else if whole_word {
            // 空白(半角・全角・タブ)で区切った語の OR
            let words: Vec<&str> = pattern
                .split([' ', '\t', '\u{3000}'])
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                return Err(PatternError::Empty);
            }
            if words.len() >= 2 {
                mark_words = words
                    .iter()
                    .map(|w| fold_word(w, opts.case_sensitive))
                    .collect();
            }
            let escaped: Vec<_> = words
                .iter()
                .map(|w| fancy_regex::escape(w).into_owned())
                .collect();
            format!("(?:{})", escaped.join("|"))
        } else {
            fancy_regex::escape(&pattern).into_owned()
        };
        let mut matcher = Matcher {
            re: None,
            opts,
            whole_word,
            mark_words,
        };
        // 行単位の検索なので、改行を含む検索語は一致しない
        if !opts.regex && (body.contains(['\r', '\n']) || has_unicode_eol(&body, eol_mode)) {
            return Ok(matcher);
        }
        let engine = if let Some(lib) = library.filter(|_| opts.regex) {
            let options = if opts.case_sensitive {
                LIBRARY_OPTION_CASE_SENSITIVE
            } else {
                LIBRARY_OPTION_IGNORE_CASE
            };
            Engine::Library(LibraryRegex::new(lib, &body, options).map_err(PatternError::Syntax)?)
        } else {
            let src = if opts.case_sensitive {
                body
            } else {
                format!("(?i){body}")
            };
            Engine::Builtin(Regex::new(&src).map_err(|e| PatternError::Syntax(e.to_string()))?)
        };
        matcher.re = Some(engine);
        Ok(matcher)
    }

    pub fn options(&self) -> SearchOptions {
        self.opts
    }

    /// 正規表現でない検索か（チャンク内の複数行をまとめて照合してよい）
    pub fn is_literal(&self) -> bool {
        !self.opts.regex
    }

    /// 一致箇所を語ごとに別の色で塗り分けるか（非正規表現の単語単位検索で、語が 2 つ以上のとき）
    pub fn has_mark_colors(&self) -> bool {
        !self.mark_words.is_empty()
    }

    /// 一致文字列 `matched` の強調色の番号（0 始まり。0 は 1 つ目の色）。
    /// 一致文字列を各語と比較し、i 番目（0 始まり）の語なら `i` を色数で割った余りにする
    /// （同じ語が複数ある場合は先頭の語の番号。大小を区別しない場合は区別せずに比較し、
    /// ラウンドトリップしない SJIS の符号を表す文字は本来の文字に読み替えて比較する）。
    /// 語が 1 つ・正規表現・非単語単位の場合、またはどの語とも一致しない場合は 0
    pub fn mark_color(&self, matched: &str) -> usize {
        if self.mark_words.is_empty() {
            return 0;
        }
        let key = fold_word(
            &matched.chars().map(base_char).collect::<String>(),
            self.opts.case_sensitive,
        );
        self.mark_words
            .iter()
            .position(|w| *w == key)
            .map_or(0, |i| i % SEARCH_COLORS)
    }

    /// グループの数(全体の `0` を含む)
    pub fn group_count(&self) -> usize {
        match &self.re {
            None => 1,
            Some(Engine::Builtin(r)) => r.captures_len(),
            Some(Engine::Library(l)) => l.group_count(),
        }
    }

    /// 名前付きグループの番号（正規表現ライブラリでは名前で引けないため、常に `None`）
    pub fn group_index(&self, name: &str) -> Option<usize> {
        match self.re.as_ref()? {
            Engine::Builtin(r) => r.capture_names().position(|n| n == Some(name)),
            Engine::Library(_) => None,
        }
    }

    /// `text` の `from` 以降で始まる最初の一致（`text` 全体を対象に照合するため、`^` や後読みが正しい位置を参照する）。
    /// `groups` を渡すと、一致したグループの範囲（`text` 内の位置）を格納する。
    /// 実行時エラー（バックトラック上限超過など）は一致なしとして扱う
    pub(crate) fn search(
        &self,
        text: &str,
        from: usize,
        mut groups: Option<&mut Vec<Option<Range<usize>>>>,
    ) -> Option<Range<usize>> {
        let engine = self.re.as_ref()?;
        let mut pos = from;
        loop {
            if pos > text.len() {
                return None;
            }
            // 一致範囲とキャプチャグループの範囲（グループが要求された場合のみ。ライブラリは常にグループも返す）
            let (start, end, parts) = match engine {
                Engine::Builtin(re) if groups.is_some() => {
                    let caps = re.captures_from_pos(text, pos).ok()??;
                    let m0 = caps.get(0)?;
                    (m0.start(), m0.end(), Parts::Builtin(caps))
                }
                Engine::Builtin(re) => {
                    let m = re.find_from_pos(text, pos).ok()??;
                    (m.start(), m.end(), Parts::None)
                }
                Engine::Library(lib) => {
                    let parts = lib.captures_from(text, pos)?;
                    let whole = parts.first()?.clone()?;
                    (whole.start, whole.end, Parts::Library(parts))
                }
            };
            if !self.whole_word || (is_word_break(text, start) && is_word_break(text, end)) {
                if let Some(g) = groups.as_deref_mut() {
                    match parts {
                        Parts::None => {}
                        Parts::Builtin(caps) => {
                            g.clear();
                            g.extend((0..caps.len()).map(|i| caps.get(i).map(|m| m.range())));
                        }
                        Parts::Library(parts) => *g = parts,
                    }
                }
                return Some(start..end);
            }
            // 単語境界でない一致は破棄し、その先頭の次の文字から再検索する
            let c = text[start..].chars().next()?;
            pos = start + c.len_utf8();
        }
    }
}

/// 一致したキャプチャグループの範囲（取得したもののみ）
enum Parts<'t> {
    None,
    Builtin(fancy_regex::Captures<'t>),
    Library(Vec<Option<Range<usize>>>),
}

/// 比較用に語を正規化する。大小を区別しない場合は小文字化する
fn fold_word(w: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        w.to_string()
    } else {
        w.chars().flat_map(char::to_lowercase).collect()
    }
}

/// `s` に改行扱いとなる NEL・LS・PS（`Unicode` モード時）が含まれているか
fn has_unicode_eol(s: &str, mode: EolMode) -> bool {
    tally_with(s.as_bytes(), mode).has_unicode()
}

/// `text` の `t` が単語境界か。行頭・行末、または前後の文字種が切り替わる位置を境界とする。
/// 長音は前の文字種に従う（長音の手前は境界ではない）
fn is_word_break(text: &str, t: usize) -> bool {
    if t == 0 || t >= text.len() {
        return true;
    }
    let Some(next) = text[t..].chars().next() else {
        return true;
    };
    let Some(cn) = char_class(next) else {
        return false;
    };
    class_before(text, t) != cn
}

/// `t` の直前の文字種（長音はさらに前の文字種。先頭まで長音ならカタカナ）
fn class_before(text: &str, t: usize) -> CharClass {
    for c in text[..t].chars().rev() {
        if let Some(k) = char_class(c) {
            return k;
        }
    }
    CharClass::Katakana
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Matcher>();
};

#[cfg(test)]
#[path = "../../../test/search/unit/matcher/tests.rs"]
mod tests;
