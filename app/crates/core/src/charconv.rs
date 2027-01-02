//! 文字の種類の変換(大文字小文字・全角半角・カタカナひらがな)。純粋な関数で、文字列から文字列を作る。
//!
//! 変える文字は決まった範囲の文字だけで、それ以外(外字 U+E000〜、退避した文字 U+10FF00〜 を含む)は
//! そのまま返す。全角と半角の対応は Unicode の文字の並び(全角形 U+FF01〜、半角カタカナ U+FF61〜)から作る。

/// 変換の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharConv {
    /// ラテン文字(全角・半角)・ギリシャ文字・キリル文字を小文字に。
    Lower,
    /// 同じ範囲を大文字に。
    Upper,
    /// 全角英数・全角記号・全角空白を半角に、カタカナ・ひらがな・かな記号を半角カタカナ・半角のかな記号に。
    ToHalf,
    /// 半角カタカナ・半角のかな記号を全角カタカナに、ひらがなをカタカナに。
    ToFullKatakana,
    /// 半角カタカナ・半角のかな記号を全角ひらがなに、カタカナをひらがなに。
    ToFullHiragana,
    /// 全角英数字・全角英数記号を半角に。
    FullAlnumToHalf,
    /// 半角英数字・半角英数記号を全角に(`\` は `￥`、`~` は `￣`)。
    HalfAlnumToFull,
    /// 全角カタカナとかな記号を半角に。
    FullKatakanaToHalf,
    /// 半角カタカナを全角カタカナに。
    HalfKatakanaToFullKatakana,
    /// 半角カタカナを全角ひらがなに。
    HalfKatakanaToFullHiragana,
}

/// 半角カタカナの並び(U+FF61〜U+FF9F)に対応する全角の文字。
const FULL_OF_HALF: [char; 63] = [
    '。', '「', '」', '、', '・', 'ヲ', 'ァ', 'ィ', 'ゥ', 'ェ', 'ォ', 'ャ', 'ュ', 'ョ', 'ッ', 'ー',
    'ア', 'イ', 'ウ', 'エ', 'オ', 'カ', 'キ', 'ク', 'ケ', 'コ', 'サ', 'シ', 'ス', 'セ', 'ソ', 'タ',
    'チ', 'ツ', 'テ', 'ト', 'ナ', 'ニ', 'ヌ', 'ネ', 'ノ', 'ハ', 'ヒ', 'フ', 'ヘ', 'ホ', 'マ', 'ミ',
    'ム', 'メ', 'モ', 'ヤ', 'ユ', 'ヨ', 'ラ', 'リ', 'ル', 'レ', 'ロ', 'ワ', 'ン', '゛', '゜',
];

const HALF_FIRST: u32 = 0xFF61;
const HALF_LAST: u32 = 0xFF9F;
const HALF_VOICED: char = '\u{FF9E}';
const HALF_SEMI: char = '\u{FF9F}';
/// 濁点がつく全角カタカナの清音(カ行・サ行・タ行・ハ行)。
const VOICEABLE: &str = "カキクケコサシスセソタチツテトハヒフヘホ";
const HA_ROW: &str = "ハヒフヘホ";

fn is_half_kana(c: char) -> bool {
    (HALF_FIRST..=HALF_LAST).contains(&(c as u32))
}

/// 半角のかな(U+FF61〜U+FF9F)の全角カタカナ(濁点・半濁点は単独の ゛ ゜)。
fn full_of_half(c: char) -> Option<char> {
    is_half_kana(c).then(|| FULL_OF_HALF[(c as u32 - HALF_FIRST) as usize])
}

/// 全角カタカナ・かな記号の半角。濁音・半濁音は無い。
fn half_of_full(c: char) -> Option<char> {
    let v = c as u32;
    if !(0x3001..=0x30FC).contains(&v) {
        return None;
    }
    FULL_OF_HALF
        .iter()
        .position(|&f| f == c)
        .and_then(|i| char::from_u32(HALF_FIRST + i as u32))
}

fn shifted(c: char, by: u32) -> char {
    char::from_u32(c as u32 + by).unwrap_or(c)
}

/// 濁音・半濁音の全角カタカナを、清音と半角の濁点・半濁点に分ける。
fn split_voiced(c: char) -> Option<(char, char)> {
    if c == 'ヴ' {
        return Some(('ウ', HALF_VOICED));
    }
    let v = c as u32;
    let one = char::from_u32(v.checked_sub(1)?)?;
    if VOICEABLE.contains(one) {
        return Some((one, HALF_VOICED));
    }
    let two = char::from_u32(v.checked_sub(2)?)?;
    if HA_ROW.contains(two) {
        return Some((two, HALF_SEMI));
    }
    None
}

/// 全角カタカナ 1 文字に濁点・半濁点をつけた 1 文字。無ければ None。
fn join_mark(base: char, mark: char) -> Option<char> {
    if mark == HALF_VOICED {
        if VOICEABLE.contains(base) {
            return Some(shifted(base, 1));
        }
        return match base {
            'ウ' => Some('ヴ'),
            'ワ' => Some('ヷ'),
            'ヲ' => Some('ヺ'),
            _ => None,
        };
    }
    if mark == HALF_SEMI && HA_ROW.contains(base) {
        return Some(shifted(base, 2));
    }
    None
}

fn hira_to_kata(c: char) -> char {
    match c as u32 {
        0x3041..=0x3096 | 0x309D | 0x309E => shifted(c, 0x60),
        _ => c,
    }
}

fn kata_to_hira(c: char) -> char {
    match c as u32 {
        0x30A1..=0x30F6 | 0x30FD | 0x30FE => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

fn is_full_kata(c: char) -> bool {
    (0x30A1..=0x30FA).contains(&(c as u32))
}

/// 全角英数・記号(全角形 U+FF01〜U+FF5E、`￥`、`￣`、引用符)の半角。
fn half_of_full_ascii(c: char) -> Option<char> {
    match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFF01 + 0x21),
        0xFFE5 => Some('\\'),
        0xFFE3 => Some('~'),
        0x201D => Some('"'),
        0x2019 => Some('\''),
        _ => None,
    }
}

/// 半角英数・記号(0x21〜0x7E)の全角。
fn full_of_half_ascii(c: char) -> Option<char> {
    match c {
        '\\' => Some('\u{FFE5}'),
        '~' => Some('\u{FFE3}'),
        '!'..='}' => char::from_u32(c as u32 - 0x21 + 0xFF01),
        _ => None,
    }
}

/// 大文字小文字を変える対象か(ラテン文字・ギリシャ文字・キリル文字)。
fn is_cased_target(c: char) -> bool {
    matches!(c as u32,
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x370..=0x3FF | 0x400..=0x4FF | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A)
}

/// 1 文字が 1 文字になる大文字小文字の変換(長さの変わるものは変えない)。
fn change_case(c: char, upper: bool) -> char {
    if !is_cased_target(c) {
        return c;
    }
    let (first, second) = if upper {
        let mut it = c.to_uppercase();
        (it.next(), it.next())
    } else {
        let mut it = c.to_lowercase();
        (it.next(), it.next())
    };
    match (first, second) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// 半角カナ 1 文字 `c` に続く濁点・半濁点を読み取り、全角カタカナへ合成する。
/// 合成した場合、後続の濁点・半濁点を 1 つ消費する。
fn full_from_half(c: char, rest: &mut std::iter::Peekable<std::str::Chars>) -> Option<char> {
    let full = full_of_half(c)?;
    if c == HALF_VOICED || c == HALF_SEMI {
        return Some(full);
    }
    if let Some(&mark) = rest.peek()
        && let Some(joined) = join_mark(full, mark)
    {
        rest.next();
        return Some(joined);
    }
    Some(full)
}

fn push_half_of_full(c: char, out: &mut String) -> bool {
    if let Some(h) = half_of_full(c) {
        out.push(h);
        return true;
    }
    if let Some((base, mark)) = split_voiced(c)
        && let Some(h) = half_of_full(base)
    {
        out.push(h);
        out.push(mark);
        return true;
    }
    false
}

/// `text` を変換する。
pub fn convert_chars(conv: CharConv, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    // 直前の元文字が半角化した全角カタカナか(長音変換の判定用)
    let mut prev_kata = false;
    while let Some(c) = it.next() {
        let was_kata = prev_kata;
        prev_kata = false;
        match conv {
            CharConv::Lower => out.push(change_case(c, false)),
            CharConv::Upper => out.push(change_case(c, true)),
            CharConv::ToHalf => {
                if let Some(h) = half_of_full_ascii(c) {
                    out.push(h);
                } else if c == '\u{3000}' {
                    out.push(' ');
                } else if !push_half_of_full(hira_to_kata(c), &mut out) {
                    out.push(c);
                }
            }
            CharConv::ToFullKatakana | CharConv::HalfKatakanaToFullKatakana => {
                match full_from_half(c, &mut it) {
                    Some(f) => out.push(f),
                    None if conv == CharConv::ToFullKatakana => out.push(hira_to_kata(c)),
                    None => out.push(c),
                }
            }
            CharConv::ToFullHiragana | CharConv::HalfKatakanaToFullHiragana => {
                match full_from_half(c, &mut it) {
                    Some(f) => out.push(kata_to_hira(f)),
                    None if conv == CharConv::ToFullHiragana => out.push(kata_to_hira(c)),
                    None => out.push(c),
                }
            }
            CharConv::FullAlnumToHalf => out.push(half_of_full_ascii(c).unwrap_or(c)),
            CharConv::HalfAlnumToFull => out.push(full_of_half_ascii(c).unwrap_or(c)),
            CharConv::FullKatakanaToHalf => {
                // 単独の ゛ ゜ は変えない。長音は前の文字が全角カタカナ(か、半角にした長音)のときだけ変える
                let convert = match c {
                    '\u{309B}' | '\u{309C}' => false,
                    'ー' => was_kata,
                    _ => true,
                };
                if convert && push_half_of_full(c, &mut out) {
                    prev_kata = is_full_kata(c) || c == 'ー';
                } else {
                    out.push(c);
                    prev_kata = is_full_kata(c);
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../test/core/unit/charconv/tests.rs"]
mod tests;
