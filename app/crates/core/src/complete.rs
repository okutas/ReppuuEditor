//! 単語補完候補の収集(純粋関数)。
//!
//! 単語の区切りは、単語の移動と同じ文字の種類(`nav::CharClass`)の並び。記号・空白・改行の並びは単語にしない。
//! 本文は先頭から 1 回だけ歩く(区切りの無い長い並びでも、手間は文書の長さに比例する)。

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::buffer::TextBuffer;
use crate::nav::{self, CharClass};

/// 候補の数の上限
pub const CANDIDATES_MAX: usize = 1000;
/// 候補にする語の長さの上限(文字数)。これを超える並びは候補にしない
pub const WORD_CHARS_MAX: usize = 256;

fn is_word_class(c: CharClass) -> bool {
    !matches!(c, CharClass::Symbol | CharClass::Space | CharClass::Eol)
}

/// カーソルの左の単語 (単語の頭の位置, 頭からキャレットまでの文字列)。単語が無ければ None
pub fn word_before(buf: &TextBuffer, caret: usize) -> Option<(usize, String)> {
    if caret == 0 || caret > buf.len_bytes() {
        return None;
    }
    let prev = nav::prev_boundary(buf, caret);
    let c = nav::grapheme_at(buf, prev).chars().next()?;
    // 長音(種類を持たない)は単語の一部
    if nav::char_class(c).is_some_and(|k| !is_word_class(k)) {
        return None;
    }
    let (start, _) = nav::word_range_at(buf, prev);
    (start < caret).then(|| (start, buf.slice(start..caret)))
}

/// 歩いている途中の、同じ種類の並び
#[derive(Default)]
struct Run {
    class: Option<CharClass>,
    /// 並びの文字(長さの上限まで)
    text: String,
    /// 並びの文字数(上限を超えても数える)
    chars: usize,
}

/// 補完候補を保持するコンテナ。`prefix` で始まりそれより長い語だけを、重複なく Unicode コードポイント順で `CANDIDATES_MAX` 件まで保持する
pub struct Candidates {
    prefix: Vec<char>,
    ignore_case: bool,
    words: BTreeSet<String>,
}

impl Candidates {
    pub fn new(prefix: &str, ignore_case: bool) -> Self {
        Self {
            prefix: prefix.chars().collect(),
            ignore_case,
            words: BTreeSet::new(),
        }
    }

    fn matches(&self, word: &str) -> bool {
        let mut chars = word.chars();
        for p in &self.prefix {
            match chars.next() {
                Some(c) if c == *p => {}
                Some(c) if self.ignore_case && c.to_lowercase().eq(p.to_lowercase()) => {}
                _ => return false,
            }
        }
        // 前置の語より長いものだけ
        chars.next().is_some()
    }

    /// 語 `word` が条件を満たせば候補に追加する
    pub fn add(&mut self, word: &str) {
        if !self.matches(word) || word.chars().take(WORD_CHARS_MAX + 1).count() > WORD_CHARS_MAX {
            return;
        }
        self.insert(word);
    }

    fn insert(&mut self, word: &str) {
        // 上限を超える場合は、コードポイント順で末尾の候補を破棄する
        if self.words.len() >= CANDIDATES_MAX
            && self.words.last().is_some_and(|last| word >= last.as_str())
        {
            return;
        }
        self.words.insert(word.to_string());
        if self.words.len() > CANDIDATES_MAX {
            self.words.pop_last();
        }
    }

    /// 並びが終了した: 単語であれば候補に追加する
    fn finish(&mut self, run: &mut Run) {
        if run.class.is_some_and(is_word_class) && run.chars > 0 && run.chars <= WORD_CHARS_MAX {
            let word = std::mem::take(&mut run.text);
            if self.matches(&word) {
                self.insert(&word);
            }
        }
        run.text.clear();
        run.chars = 0;
    }

    /// 文字列の続きを歩く
    fn feed(&mut self, text: &str, run: &mut Run) {
        for ch in text.chars() {
            let class = match (nav::char_class(ch), run.class) {
                // 長音は前の文字と同じ種類(単語の頭なら、カタカナ)。ふつうの文字は、その文字の種類
                (None, Some(k)) | (Some(k), _) => Some(k),
                (None, None) => Some(CharClass::Katakana),
            };
            if class != run.class {
                self.finish(run);
                run.class = class;
            }
            if run.class.is_some_and(is_word_class) {
                if run.chars < WORD_CHARS_MAX {
                    run.text.push(ch);
                }
                run.chars += 1;
            }
        }
    }

    /// 本文の全体から集める。`cancel` が立ったら途中でやめて false
    pub fn add_buffer(&mut self, buf: &TextBuffer, cancel: &AtomicBool) -> bool {
        let mut run = Run::default();
        for ci in 0..buf.chunk_count() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if let Some(chunk) = buf.chunk_str(ci) {
                self.feed(chunk, &mut run);
            }
        }
        self.finish(&mut run);
        true
    }

    /// 1 語ずつの一覧(単語ファイル・強調キーワード)から集める
    pub fn add_words<'a>(&mut self, words: impl IntoIterator<Item = &'a str>) {
        for w in words {
            self.add(w);
        }
    }

    /// コードポイント順の候補一覧
    pub fn into_vec(self) -> Vec<String> {
        self.words.into_iter().collect()
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/complete/tests.rs"]
mod tests;
