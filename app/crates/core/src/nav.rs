//! 書記素と単語の単位での位置の移動。
//! 位置は本文先頭からのバイト位置。CRLF は1つの書記素として扱うので、CR と LF の間に位置が来ない(CR だけの改行も1つの書記素)。

use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

use crate::buffer::TextBuffer;
use crate::eol::{self, EolMode};
use crate::textops::is_blank;

/// 初回読み込み幅(バイト)。書記素・単語が収まらない場合は拡張して再読み込みする
const WINDOW: usize = 128;

/// 文字の種類(単語の移動・削除で、種類が変わるところで止まる)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharClass {
    /// 英数字と `_`
    Word,
    Kanji,
    Hiragana,
    Katakana,
    /// 全角英数
    FullWidthAlnum,
    Symbol,
    /// 空白(タブ、全角空白を含む)
    Space,
    /// 改行(LF、CRLF、CR)
    Eol,
}

const LONG_VOWEL: char = '\u{30FC}';
const HALFWIDTH_LONG_VOWEL: char = '\u{FF70}';

/// 書記素の先頭の文字から種類を決める。長音「ー」は `None`(前の文字と同じ種類にする)
fn class_of(g: &str, mode: EolMode) -> Option<CharClass> {
    let c = g.chars().next()?;
    // NEL・LS・PS は、指定が `Unicode` のとき改行(下の空白の判定より先に決まる)
    if eol::is_eol_with(g, mode) {
        return Some(CharClass::Eol);
    }
    if c == LONG_VOWEL || c == HALFWIDTH_LONG_VOWEL {
        return None;
    }
    Some(match c {
        c if is_blank(c) => CharClass::Space,
        c if c.is_whitespace() && c != '\r' && c != '\n' => CharClass::Space,
        '_' => CharClass::Word,
        c if c.is_ascii_alphanumeric() => CharClass::Word,
        '\u{FF10}'..='\u{FF19}' | '\u{FF21}'..='\u{FF3A}' | '\u{FF41}'..='\u{FF5A}' => {
            CharClass::FullWidthAlnum
        }
        '\u{3041}'..='\u{309F}' => CharClass::Hiragana,
        '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' => {
            CharClass::Katakana
        }
        '\u{3005}'
        | '\u{3006}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{2FFFF}' => CharClass::Kanji,
        // 英数字以外のラテン文字・ギリシャ文字・キリル文字なども、英数字と同じ種類
        c if c.is_alphanumeric() && (c as u32) < 0x3000 => CharClass::Word,
        _ => CharClass::Symbol,
    })
}

/// 1文字の種類(単語単位の検索で使う)。長音「ー」は `None`(前の文字と同じ種類にする)
pub fn char_class(c: char) -> Option<CharClass> {
    let mut b = [0u8; 4];
    class_of(c.encode_utf8(&mut b), EolMode::Ascii)
}

/// `char_class` の、改行の範囲の指定つき(`Unicode` なら NEL・LS・PS は `CharClass::Eol`)
pub fn char_class_with(c: char, mode: EolMode) -> Option<CharClass> {
    let mut b = [0u8; 4];
    class_of(c.encode_utf8(&mut b), mode)
}

/// `pos` から `len` バイト先(文字の境目に合わせる)までの文字列
fn forward_window(buf: &TextBuffer, pos: usize, len: usize) -> String {
    let end = buf.align_up((pos + len).min(buf.len_bytes()));
    buf.slice(pos..end)
}

/// `pos` の `len` バイト手前の、切り出しの先頭にしてよい位置。文字の途中と CRLF の途中を避ける
fn window_start(buf: &TextBuffer, pos: usize, len: usize) -> usize {
    let start = buf.align_down(pos.saturating_sub(len));
    if start > 0 && buf.byte_at(start) == Some(b'\n') && buf.byte_at(start - 1) == Some(b'\r') {
        start - 1
    } else {
        start
    }
}

/// `pos` から `len` バイト手前(文字の境目に合わせる)から `pos` までの文字列と、その先頭の位置
fn backward_window(buf: &TextBuffer, pos: usize, len: usize) -> (String, usize) {
    let start = window_start(buf, pos, len);
    (buf.slice(start..pos), start)
}

/// `pos` の次の書記素の終わり。本文の終わりなら `pos` のまま
pub fn next_boundary(buf: &TextBuffer, pos: usize) -> usize {
    let len = buf.len_bytes();
    if pos >= len {
        return len;
    }
    let mut win = WINDOW;
    loop {
        let s = forward_window(buf, pos, win);
        let at_end = pos + s.len() >= len;
        if let Some(g) = s.graphemes(true).next()
            && (g.len() < s.len() || at_end)
        {
            return pos + g.len();
        }
        win *= 4;
    }
}

/// `pos` の前の書記素の先頭。本文の先頭なら 0。
/// 国旗(地域指示記号の2つ組)のように、並びの頭から数えないと区切りが決まらないものがあるので、
/// 切り出した範囲だけで決めず、`GraphemeCursor` に必要な前の文字列を渡す
pub fn prev_boundary(buf: &TextBuffer, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let mut cursor = GraphemeCursor::new(pos, buf.len_bytes(), true);
    let mut win = WINDOW;
    let mut start = window_start(buf, pos, win);
    let mut chunk = buf.slice(start..pos);
    loop {
        match cursor.prev_boundary(&chunk, start) {
            Ok(Some(b)) => return b,
            Ok(None) => return 0,
            // 切り出し先頭より前が必要: 範囲を拡張して再読み込みする
            Err(GraphemeIncomplete::PrevChunk) if start > 0 => {
                win *= 4;
                start = window_start(buf, pos, win);
                chunk = buf.slice(start..pos);
            }
            // 判定に前の文字列(n の手前)が要る
            Err(GraphemeIncomplete::PreContext(n)) => {
                let from = window_start(buf, n, win);
                cursor.provide_context(&buf.slice(from..n), from);
            }
            // 想定外: 1文字だけ前へ
            Err(_) => return buf.align_down(pos - 1),
        }
    }
}

/// 次の書記素(`pos` から)。本文の終わりなら空
pub fn grapheme_at(buf: &TextBuffer, pos: usize) -> String {
    buf.slice(pos..next_boundary(buf, pos))
}

/// 文字列の先頭から、同じ種類が続く範囲の終わり(バイト)。`first` は続きの種類(長音の扱い)
fn run_end(s: &str, mut cls: Option<CharClass>, mode: EolMode) -> (usize, Option<CharClass>) {
    let mut end = 0;
    for g in s.graphemes(true) {
        let c = class_of(g, mode);
        match (cls, c) {
            // 長音は前の文字と同じ種類(最初の文字なら、カタカナ)
            (Some(_), None) => {}
            (None, None) => cls = Some(CharClass::Katakana),
            (None, Some(c)) => cls = Some(c),
            (Some(a), Some(b)) if a == b => {}
            _ => break,
        }
        // 改行は、1つだけで終わる
        let stop = cls == Some(CharClass::Eol);
        end += g.len();
        if stop {
            break;
        }
    }
    (end, cls)
}

/// 同じ種類の範囲の終わり(右へ)。文字の種類が変わるところで止まる。改行は1つ越える
fn run_right(buf: &TextBuffer, pos: usize) -> usize {
    let len = buf.len_bytes();
    let mut win = 256;
    loop {
        let s = forward_window(buf, pos, win);
        let (end, _) = run_end(&s, None, buf.eol_mode());
        // ウィンドウ末尾まで同じ種類が続いていたら範囲を拡張して再読み込みする
        if end < s.len() || pos + s.len() >= len {
            return pos + end;
        }
        win *= 4;
    }
}

/// 同じ種類の範囲の先頭(左へ)。直前の文字と同じ種類が続く範囲の先頭
fn run_left(buf: &TextBuffer, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let mut win = 256;
    loop {
        let (s, start) = backward_window(buf, pos, win);
        // 後ろから書記素を見て、種類が変わるところを探す
        let gs: Vec<(usize, &str)> = s.grapheme_indices(true).collect();
        let mut cls: Option<CharClass> = None;
        // いま見た中で、種類を持つ最も前の書記素の先頭(長音は前の文字の側に入るので、種類が変わるのはここ)
        let mut run_start = 0;
        let mut result = None;
        for &(off, g) in gs.iter().rev() {
            // 長音は前の文字の種類に従う。ここでは飛ばす
            let Some(c) = class_of(g, buf.eol_mode()) else {
                continue;
            };
            match cls {
                None => {
                    cls = Some(c);
                    run_start = off;
                    if c == CharClass::Eol {
                        result = Some(start + off);
                        break;
                    }
                }
                Some(prev) if prev == c => run_start = off,
                Some(_) => {
                    result = Some(start + run_start);
                    break;
                }
            }
        }
        if let Some(r) = result {
            return r;
        }
        if start == 0 {
            return 0;
        }
        win *= 4;
    }
}

fn is_space(g: &str, mode: EolMode) -> bool {
    class_of(g, mode) == Some(CharClass::Space)
}

/// Ctrl+→ の移動先。単語の終わりまで進み、続く空白を飛ばす(改行は越えない)。
/// 行末(改行の手前)からは、改行を1つ越えて次の行の行頭へ
pub fn word_right(buf: &TextBuffer, pos: usize) -> usize {
    let end = run_right(buf, pos);
    let mode = buf.eol_mode();
    let from_eol = eol::is_eol_with(&grapheme_at(buf, pos), mode);
    if !from_eol && end > pos && is_space(&grapheme_at(buf, end), mode) {
        run_right(buf, end)
    } else {
        end
    }
}

/// Ctrl+← の移動先。直前の空白を飛ばして、直前の単語の頭へ。
/// 空白を飛ばした先が行頭なら、そこで止まる。行頭からは、前の行の行末へ
pub fn word_left(buf: &TextBuffer, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let prev = prev_boundary(buf, pos);
    let g = grapheme_at(buf, prev);
    let mode = buf.eol_mode();
    if eol::is_eol_with(&g, mode) {
        return prev;
    }
    let p = if is_space(&g, mode) {
        run_left(buf, pos)
    } else {
        pos
    };
    if p == 0 {
        return 0;
    }
    if p != pos {
        let before = prev_boundary(buf, p);
        if eol::is_eol_with(&grapheme_at(buf, before), mode) {
            return p;
        }
    }
    run_left(buf, p)
}

/// 単語の両端に止まる設定での Ctrl+→ の移動先。同じ種類の並びの終わりで止まる(続く空白は飛ばさない)ので、
/// 単語の終わりと次の単語の頭の両方に止まる。行末(改行の手前)からは、改行を1つ越える
pub fn word_right_both(buf: &TextBuffer, pos: usize) -> usize {
    run_right(buf, pos)
}

/// 単語の両端に止まる設定での Ctrl+← の移動先。同じ種類の並びの頭で止まるので、
/// 単語の頭と前の単語の終わりの両方に止まる。行頭からは、前の行の行末へ
pub fn word_left_both(buf: &TextBuffer, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let prev = prev_boundary(buf, pos);
    if eol::is_eol_with(&grapheme_at(buf, prev), buf.eol_mode()) {
        return prev;
    }
    run_left(buf, pos)
}

/// 位置 `pos` にある書記素と同じ種類の範囲 (先頭, 終わり)。ダブルクリックでの単語の選択に使う。
/// 行末(改行の手前)なら、直前の書記素の種類で決める
pub fn word_range_at(buf: &TextBuffer, pos: usize) -> (usize, usize) {
    let len = buf.len_bytes();
    let pos = pos.min(len);
    let g = grapheme_at(buf, pos);
    let mode = buf.eol_mode();
    let on_eol = g.is_empty() || eol::is_eol_with(&g, mode);
    let probe = if on_eol { prev_boundary(buf, pos) } else { pos };
    let prev_is_eol = eol::is_eol_with(&grapheme_at(buf, probe), mode);
    if on_eol && (pos == 0 || prev_is_eol) {
        return (pos, pos);
    }
    let end = run_right(buf, probe);
    let start = run_left(buf, end);
    (start, end)
}

#[cfg(test)]
#[path = "../../../test/core/unit/nav/tests.rs"]
mod tests;
