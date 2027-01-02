//! COBOL(固定形式、大小を区別しない): `DIVISION`・`SECTION`・段落(A 領域の名前と `.`)

use super::util::{eq_ci, is_space, slice, trimmed_len};
use super::{Method, Sink};

/// 標識桁(0 始まり)。1〜6 桁は一連番号、7 桁目が標識
const INDICATOR_COL: usize = 6;
/// 本文の始まり(8 桁目)と終わり(72 桁目の次)の桁
const BODY_START_COL: usize = 7;
const BODY_END_COL: usize = 72;
/// A 領域(8〜11 桁)の幅
const AREA_A_WIDTH: usize = 4;
/// スキップ対象の標識(注釈行・改ページ)
const COMMENT_INDICATORS: [char; 2] = ['*', '/'];
const KW_DIVISION: &str = "DIVISION";
const KW_SECTION: &str = "SECTION";
const KW_USING: &str = "USING";
const KW_PROCEDURE: &str = "PROCEDURE";

#[derive(Default)]
pub(super) struct Cobol {
    /// PROCEDURE DIVISION の中か
    in_procedure: bool,
    /// PROCEDURE DIVISION の中で SECTION を見たか
    has_section: bool,
}

/// 識別子に使用できるバイト(段落名は `-` を含む)
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

/// 1 文字の桁幅(Shift_JIS バイト数相当。ASCII・半角カナは 1、その他は 2)
fn column_width(c: char) -> usize {
    if c.is_ascii() || ('\u{FF61}'..='\u{FF9F}').contains(&c) {
        1
    } else {
        2
    }
}

/// 行の桁構造: 標識文字、本文(8〜72 桁)のバイト範囲、本文先頭文字が A 領域にあるか
struct Columns {
    indicator: Option<char>,
    body: (usize, usize),
    in_area_a: bool,
}

fn columns_of(raw: &str) -> Columns {
    let mut cols = Columns {
        indicator: None,
        body: (raw.len(), raw.len()),
        in_area_a: false,
    };
    let mut col = 0;
    let mut started = false;
    let mut first_seen = false;
    for (at, c) in raw.char_indices() {
        let width = column_width(c);
        if col == INDICATOR_COL {
            cols.indicator = Some(c);
        }
        if col >= BODY_START_COL && !started {
            started = true;
            cols.body.0 = at;
        }
        // 72 桁目までに収まらない文字から先は見ない
        if col + width > BODY_END_COL {
            cols.body.1 = at.max(cols.body.0);
            return cols;
        }
        if started && !first_seen && !c.is_ascii_whitespace() {
            first_seen = true;
            cols.in_area_a = col < BODY_START_COL + AREA_A_WIDTH;
        }
        col += width;
    }
    cols
}

impl Method for Cobol {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let cols = columns_of(raw);
        if cols
            .indicator
            .is_some_and(|c| COMMENT_INDICATORS.contains(&c))
        {
            return;
        }
        let (body_start, body_end) = cols.body;
        let in_area_a = cols.in_area_a;
        let body = &m[body_start..body_end];
        let len = trimmed_len(body);
        // どの見出しも末尾は `.`
        if len == 0 || body[len - 1] != b'.' {
            return;
        }
        let body = &body[..len - 1];
        // 単語に分割(行頭からのバイト範囲)
        let mut words: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < body.len() {
            if is_space(body[i]) {
                i += 1;
                continue;
            }
            let s = i;
            while i < body.len() && !is_space(body[i]) {
                i += 1;
            }
            words.push((body_start + s, body_start + i));
        }
        let word = |k: usize| words.get(k).map(|&(s, e)| &m[s..e]);
        let text = |k: usize| words.get(k).map_or("", |&(s, e)| slice(raw, s, e));
        let Some(first) = word(0) else {
            return;
        };
        let is = |k: usize, kw: &str| word(k).is_some_and(|w| eq_ci(w, kw));
        if is(1, KW_DIVISION) && (words.len() == 2 || (words.len() > 2 && is(2, KW_USING))) {
            self.in_procedure = eq_ci(first, KW_PROCEDURE);
            self.has_section = false;
            sink.push(line, 0, &format!("{} {}", text(0), text(1)));
        } else if in_area_a
            && is(1, KW_SECTION)
            && (words.len() == 2 || (words.len() == 3 && word(2).is_some_and(is_number)))
        {
            self.has_section |= self.in_procedure;
            sink.push(line, 1, &format!("{} {}", text(0), text(1)));
        } else if self.in_procedure
            && in_area_a
            && words.len() == 1
            && first.iter().all(|&b| is_word_byte(b))
        {
            sink.push(line, if self.has_section { 2 } else { 1 }, text(0));
        }
    }
}

fn is_number(w: &[u8]) -> bool {
    w.iter().all(u8::is_ascii_digit)
}
