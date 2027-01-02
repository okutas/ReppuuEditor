//! チャンク: 本文を分けて持つ単位

use crate::eol::{self, EolMode, Tally};

/// 読み込むときに詰めるチャンクの大きさ(バイト)。実測で調整する
pub const CHUNK_TARGET: usize = 64 * 1024;
/// チャンクの最大(バイト)。編集で超えたら分ける
pub const CHUNK_MAX: usize = 64 * 1024;
/// 編集で分けるときの1つあたりの大きさ。続けて入力する余裕を残すため、最大より小さくする
pub const CHUNK_SPLIT: usize = 32 * 1024;
/// これより小さいチャンクは、隣とまとめられるならまとめる
pub const CHUNK_MIN: usize = 16 * 1024;

/// UTF-8 の文字列。1文字の途中と CRLF の途中では分けない
/// (CR で終わるチャンクの次が LF で始まることはない。だから改行の数はチャンクの中だけで数えられる)。
/// NEL・LS・PS は1文字なので、文字の途中で分けなければ途中で切れない
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chunk {
    pub(crate) text: String,
    /// text に含まれる改行の数(種類ごと)
    pub(crate) eols: Tally,
    /// 改行の数え方。作成時の指定であり、再カウント時も同じ指定を使う
    pub(crate) mode: EolMode,
}

impl Chunk {
    /// CR・LF だけを改行として数えるチャンクを作る
    pub fn new(text: String) -> Self {
        Self::new_with(text, EolMode::Ascii)
    }

    /// 指定の数え方で改行を数えるチャンクを作る
    pub fn new_with(text: String, mode: EolMode) -> Self {
        let eols = eol::tally_with(text.as_bytes(), mode);
        Self { text, eols, mode }
    }

    /// 改行の数え方
    pub fn eol_mode(&self) -> EolMode {
        self.mode
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// 改行の数(CRLF は1つ)
    pub fn eol_count(&self) -> usize {
        self.eols.total()
    }

    /// CRLF・LF・CR(と、指定があれば NEL・LS・PS)それぞれの数
    pub fn eols(&self) -> Tally {
        self.eols
    }

    /// 文字列変更後に、チャンクの指定で改行数を再カウントする
    pub(crate) fn recount(&mut self) {
        self.eols = eol::tally_with(self.text.as_bytes(), self.mode);
    }
}

/// `at` 以下で、分けてよい最大の位置(文字の途中と CRLF の途中を避ける)
pub(crate) fn safe_split_at(s: &str, at: usize) -> usize {
    let mut at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    let b = s.as_bytes();
    if at > 0 && at < b.len() && b[at - 1] == b'\r' && b[at] == b'\n' {
        at -= 1;
    }
    at
}

/// 文字列を `target` バイト以下のチャンクに分割する(境界は safe_split_at)
pub(crate) fn split_text(s: &str, target: usize) -> Vec<Chunk> {
    split_text_with(s, target, EolMode::Ascii)
}

/// 指定付き `split_text`。生成チャンクは指定の数え方で改行数をカウントする
pub(crate) fn split_text_with(s: &str, target: usize, mode: EolMode) -> Vec<Chunk> {
    let mut out = Vec::with_capacity(s.len() / target + 1);
    let mut rest = s;
    while rest.len() > target {
        let mut at = safe_split_at(rest, target);
        if at == 0 {
            // 1文字が target より大きいことはない。CR の直後が LF で at が 0 になる場合だけ、LF の後ろで分ける
            at = rest.len().min(target + 1);
            while !rest.is_char_boundary(at) {
                at += 1;
            }
        }
        out.push(Chunk::new_with(rest[..at].to_string(), mode));
        rest = &rest[at..];
    }
    if !rest.is_empty() {
        out.push(Chunk::new_with(rest.to_string(), mode));
    }
    out
}

#[cfg(test)]
#[path = "../../../test/core/unit/chunk/tests.rs"]
mod tests;
