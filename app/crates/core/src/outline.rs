//! アウトライン解析(テキストの見出し): 見出しの見分け方、階層の決め方、本文の走査。OS に依存しない純粋な処理。
//!
//! 見分け方: 行の頭の空白(半角空白・全角空白・タブ)を飛ばした最初の文字から見る。記号(設定の文字のどれか)、
//! 番号(`1.` `1.2` `１．２．３`)、丸数字・ローマ数字、漢数字(`一、`)、括弧付きの番号(`(1)`、全角括弧で囲んだ漢数字)、
//! 「第」+ 数 + 1 文字(`第1章`)のどれかに当たる行が見出し。見出しの「形」(`Shape`)で階層を決める。
//!
//! 走査: 行ごとに文字列を割り当てずチャンク文字列を借用し、行頭のみを検査する。見出し行だけ文字列を切り出す。
//! チャンク境界で分断される行は、続きの先頭部分だけを作業用バッファにコピーして判定する。

use std::sync::atomic::{AtomicBool, Ordering};

use crate::buffer::TextBuffer;
use crate::eol::find_eol_with;

/// 集める見出しの数の上限(超えた分は数だけ数える)
pub const OUTLINE_MAX_HEADINGS: usize = 100_000;
/// 見出しの文字の長さの上限(`char` の数)。超えたら切って `ELLIPSIS` を付ける
pub const HEADING_TEXT_MAX_CHARS: usize = 100;
const ELLIPSIS: &str = "...";
/// チャンク境界で分断される行で、後続チャンクからコピーする長さの目安(バイト)。見出し判定と表示文字抽出に十分なサイズ
const PREFIX_MAX_BYTES: usize = 2048;

/// 行頭の空白(飛ばす文字)
const INDENT_CHARS: [char; 3] = [' ', '　', '\t'];
/// 番号の区切り(`1.2`)
const NUMBER_SEPARATORS: [char; 2] = ['.', '．'];
/// 番号のあとに続く区切り(`.` `．` `、` `)` と全角の右丸括弧、空白)
const NUMBER_TERMINATORS: [char; 8] = ['.', '．', '、', ')', '）', ' ', '　', '\t'];
/// 漢数字のあとに続く区切り(`、` `．` `.` 空白)
const KANSUJI_TERMINATORS: [char; 6] = ['、', '．', '.', ' ', '　', '\t'];
/// 漢数字
const KANSUJI: &str = "一二三四五六七八九十";
/// 「第」+ 数のあとに続けて見出しにする字(章・節・条など)
const DAI_UNITS: &str = "部編章節款項条号回話巻幕場段期";

/// 括弧付きの番号の中身の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParenKind {
    /// 半角・全角の数字
    Digits,
    /// 漢数字
    Kansuji,
}

/// 見出しの形。階層は、同じ形かどうかで決める
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// 記号(その文字。`■` と `□` は別の形)
    Mark(char),
    /// 番号。`wide`: 最初の数字が全角、`parts`: 区切りの数(`1` は 1、`1.2` は 2)
    Number { wide: bool, parts: usize },
    /// 丸数字(①〜⑳)
    Circled,
    /// ローマ数字(Ⅰ〜Ⅹ)
    Roman,
    /// 漢数字(`一、` `十二.`)
    Kansuji,
    /// 括弧付きの番号。`wide`: 全角の括弧
    Paren { wide: bool, kind: ParenKind },
    /// `第` + 数 + 1 文字(その最後の 1 文字。`第1章` と `第1節` は別の形)
    Dai(char),
}

fn is_half_digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn is_wide_digit(c: char) -> bool {
    ('０'..='９').contains(&c)
}

fn is_digit(c: char) -> bool {
    is_half_digit(c) || is_wide_digit(c)
}

fn is_kansuji(c: char) -> bool {
    KANSUJI.contains(c)
}

fn is_circled(c: char) -> bool {
    ('①'..='⑳').contains(&c)
}

fn is_roman(c: char) -> bool {
    ('Ⅰ'..='Ⅹ').contains(&c)
}

/// 番号: 数字の並びを `.` `．` で区切ったものに、区切り(`NUMBER_TERMINATORS`)が続く。
/// 「1.5倍」のように区切りが続かないものは None(区切りの数は、数字が続く `.` で数える)
fn parse_number(s: &str) -> Option<Shape> {
    let mut it = s.chars().peekable();
    let wide = is_wide_digit(*it.peek()?);
    if !is_digit(*it.peek()?) {
        return None;
    }
    let mut parts = 0;
    loop {
        while it.peek().is_some_and(|&c| is_digit(c)) {
            it.next();
        }
        parts += 1;
        let &next = it.peek()?;
        if NUMBER_SEPARATORS.contains(&next) {
            it.next();
            // 数字が続けば、次の部分。続かなければ、この `.` が区切り
            if it.peek().is_some_and(|&c| is_digit(c)) {
                continue;
            }
            return Some(Shape::Number { wide, parts });
        }
        return NUMBER_TERMINATORS
            .contains(&next)
            .then_some(Shape::Number { wide, parts });
    }
}

/// 漢数字の並びに区切りが続く(`一、` `十二.`)
fn parse_kansuji(s: &str) -> Option<Shape> {
    let rest = s.trim_start_matches(is_kansuji);
    (rest.len() < s.len()
        && rest
            .chars()
            .next()
            .is_some_and(|c| KANSUJI_TERMINATORS.contains(&c)))
    .then_some(Shape::Kansuji)
}

/// 括弧付きの番号: `(` か全角の左丸括弧、数字の並びか漢数字の並び、`)` か全角の右丸括弧
fn parse_paren(s: &str) -> Option<Shape> {
    let mut it = s.chars();
    let open = it.next()?;
    if open != '(' && open != '（' {
        return None;
    }
    let rest = it.as_str();
    let first = rest.chars().next()?;
    let (kind, body) = if is_digit(first) {
        (ParenKind::Digits, rest.trim_start_matches(is_digit))
    } else if is_kansuji(first) {
        (ParenKind::Kansuji, rest.trim_start_matches(is_kansuji))
    } else {
        return None;
    };
    matches!(body.chars().next(), Some(')' | '）')).then_some(Shape::Paren {
        wide: open == '（',
        kind,
    })
}

/// `第` + 数字(半角・全角)か漢数字の並び + 1 文字
fn parse_dai(s: &str) -> Option<Shape> {
    let rest = s.strip_prefix('第')?;
    let body = rest.trim_start_matches(|c| is_digit(c) || is_kansuji(c));
    if body.len() == rest.len() {
        return None;
    }
    // 「第三者に」「第一印象」のような普通の文を拾わないよう、最後の 1 文字は見出しに使う字に限る
    body.chars()
        .next()
        .filter(|c| DAI_UNITS.contains(*c))
        .map(Shape::Dai)
}

/// 見出しの形を返す。`line` は行の頭の空白を除いたもの(改行を含まない)。見出しでなければ None。
/// `marks` は記号として見る文字の並び、`numbered` は番号・丸数字・ローマ数字・漢数字・括弧付きの番号・「第」を拾うか
pub fn heading_shape(line: &str, marks: &str, numbered: bool) -> Option<Shape> {
    let c = line.chars().next()?;
    if marks.contains(c) {
        return Some(Shape::Mark(c));
    }
    if !numbered {
        return None;
    }
    if is_circled(c) {
        return Some(Shape::Circled);
    }
    if is_roman(c) {
        return Some(Shape::Roman);
    }
    if is_digit(c) {
        return parse_number(line);
    }
    if is_kansuji(c) {
        return parse_kansuji(line);
    }
    match c {
        '(' | '（' => parse_paren(line),
        '第' => parse_dai(line),
        _ => None,
    }
}

/// 見出しの文字: 行の頭の空白を除いたもの。タブは空白 1 つにし、`HEADING_TEXT_MAX_CHARS` 文字を超えたら切って「...」を付ける。
/// `line` は行の頭の空白を除いたもの
pub fn heading_text(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    for c in chars.by_ref().take(HEADING_TEXT_MAX_CHARS) {
        out.push(if c == '\t' { ' ' } else { c });
    }
    if chars.next().is_some() {
        out.push_str(ELLIPSIS);
    }
    out
}

/// 階層を決める: 親から子への道(形の並び)を持つ。新しい見出しの形が道の中にあれば、その深さの兄弟にして、
/// それより深い道を捨てる。無ければ、今の見出しの子にする。最初の見出しは一番上
#[derive(Clone, Debug, Default)]
pub struct Hierarchy {
    path: Vec<Shape>,
}

impl Hierarchy {
    /// 形 `shape` の見出しの深さ(一番上が 0)を返し、道を進める
    pub fn place(&mut self, shape: Shape) -> usize {
        if let Some(i) = self.path.iter().position(|s| *s == shape) {
            self.path.truncate(i + 1);
            i
        } else {
            self.path.push(shape);
            self.path.len() - 1
        }
    }
}

/// 見出し 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// 論理行(0 から)
    pub line: usize,
    /// 深さ(一番上が 0)
    pub depth: usize,
    /// 見出しの文字(`heading_text`)
    pub text: String,
}

/// 解析の結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    /// 文書の順の見出し(`OUTLINE_MAX_HEADINGS` 個まで)
    pub headings: Vec<Heading>,
    /// 上限を超えて集めなかった見出しの数
    pub more: usize,
}

impl Outline {
    /// 行 `line` の内容 `content`(行の頭の空白を含む。改行を含まない)が見出しなら集める
    fn visit(
        &mut self,
        hier: &mut Hierarchy,
        line: usize,
        content: &str,
        marks: &str,
        numbered: bool,
    ) {
        let t = content.trim_start_matches(INDENT_CHARS);
        let Some(shape) = heading_shape(t, marks, numbered) else {
            return;
        };
        if self.headings.len() >= OUTLINE_MAX_HEADINGS {
            self.more += 1;
            return;
        }
        let depth = hier.place(shape);
        self.headings.push(Heading {
            line,
            depth,
            text: heading_text(t),
        });
    }
}

/// チャンク `ci` の `off` から始まる行(チャンク末尾まで改行が無い行)の先頭部分を返す。
/// 次チャンクに続く場合は作業用文字列 `scratch` に `PREFIX_MAX_BYTES` 程度までコピーして返す。
/// このチャンク内で十分足りる場合はコピーせず借用する
fn line_head<'a>(buf: &'a TextBuffer, ci: usize, off: usize, scratch: &'a mut String) -> &'a str {
    let text = buf.chunk_str(ci).unwrap_or("");
    if text.len() - off >= PREFIX_MAX_BYTES {
        return &text[off..];
    }
    scratch.clear();
    scratch.push_str(&text[off..]);
    let mut next = ci + 1;
    while scratch.len() < PREFIX_MAX_BYTES
        && let Some(t) = buf.chunk_str(next)
    {
        match find_eol_with(t.as_bytes(), buf.eol_mode()) {
            Some((p, _)) => {
                scratch.push_str(&t[..p]);
                break;
            }
            None => scratch.push_str(t),
        }
        next += 1;
    }
    scratch.as_str()
}

/// 本文 `buf` の見出しを集める。`marks`・`numbered` は `heading_shape` と同じ。
/// チャンクごとに中断フラグ `cancel` を確認し、中断されたら `None` を返す
pub fn collect_outline(
    buf: &TextBuffer,
    marks: &str,
    numbered: bool,
    cancel: &AtomicBool,
) -> Option<Outline> {
    let mut out = Outline::default();
    let mut hier = Hierarchy::default();
    let mut scratch = String::new();
    let mode = buf.eol_mode();
    // 論理行の番号。行の途中でチャンクが終わったら、次のチャンクの最初の行は続き(始まりは前のチャンクで見た)
    let mut line = 0usize;
    let mut continuing = false;
    for ci in 0..buf.chunk_count() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Some(text) = buf.chunk_str(ci) else {
            break;
        };
        let bytes = text.as_bytes();
        let mut off = 0;
        if continuing {
            match find_eol_with(bytes, mode) {
                Some((p, n)) => {
                    off = p + n;
                    line += 1;
                    continuing = false;
                }
                // このチャンクの全体が、まだ続く行の途中
                None => continue,
            }
        }
        while off < bytes.len() {
            if let Some((p, n)) = find_eol_with(&bytes[off..], mode) {
                out.visit(&mut hier, line, &text[off..off + p], marks, numbered);
                off += p + n;
                line += 1;
            } else {
                // 最後の行(続きが次のチャンクにあるかもしれない)
                let head = line_head(buf, ci, off, &mut scratch);
                out.visit(&mut hier, line, head, marks, numbered);
                continuing = true;
                break;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "../../../test/core/unit/outline/tests.rs"]
mod tests;
