//! 区切り文字と囲み文字の判定。判定に使うのは本文の先頭の一部だけ(UI スレッドで読んでもブロックしないサイズ)。

use std::collections::BTreeMap;

use memchr::memchr;
use reppuu_core::TextBuffer;

use crate::format::{Delimiter, Format, Quote};
use crate::reader::records;

/// 判定に使う行数
pub const SAMPLE_LINES: usize = 1000;
/// 判定に使うバイト数の上限
pub const SAMPLE_BYTES: usize = 64 * 1024;

/// 判定に使う本文の先頭の範囲
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub text: String,
    /// 本文がこの範囲より後ろにも続くか(続く場合、末尾で切れた最後のレコードは集計しない)
    pub truncated: bool,
}

/// 本文の先頭 `SAMPLE_LINES` 行(`SAMPLE_BYTES` を超えるときはそこまで)を取り出す
pub fn sample(buf: &TextBuffer) -> Sample {
    let len = buf.len_bytes();
    let by_lines = if buf.len_lines() > SAMPLE_LINES {
        buf.line_start(SAMPLE_LINES)
    } else {
        len
    };
    let end = buf.align_down(by_lines.min(SAMPLE_BYTES));
    Sample {
        text: buf.slice(0..end),
        truncated: end < len,
    }
}

/// 区切り文字の候補順。拡張子(ドットなし)が tsv・tab ならタブ優先、それ以外はカンマ優先
pub fn candidate_order(extension: Option<&str>) -> [Delimiter; 4] {
    let tab_first =
        extension.is_some_and(|e| e.eq_ignore_ascii_case("tsv") || e.eq_ignore_ascii_case("tab"));
    if tab_first {
        [
            Delimiter::Tab,
            Delimiter::Comma,
            Delimiter::Semicolon,
            Delimiter::Bar,
        ]
    } else {
        Delimiter::ALL
    }
}

fn is_eol(c: u8) -> bool {
    c == b'\n' || c == b'\r'
}

fn is_candidate(c: u8) -> bool {
    Delimiter::ALL.iter().any(|d| d.byte() == c)
}

/// `b[i]` が囲み文字の開始位置になり得るか(行頭か、候補区切り文字の直後)
fn opens_at(b: &[u8], i: usize) -> bool {
    i == 0 || is_eol(b[i - 1]) || is_candidate(b[i - 1])
}

/// `'` で囲まれた形式(閉じ `'` の直後が候補区切り文字・改行・本文末尾)が `at` から始まるか
fn single_quoted_form(b: &[u8], at: usize) -> bool {
    let mut from = at + 1;
    loop {
        let Some(k) = memchr(b'\'', &b[from..]) else {
            return false;
        };
        let hit = from + k;
        match b.get(hit + 1) {
            Some(b'\'') => from = hit + 2,
            None => return true,
            Some(&c) => return is_eol(c) || is_candidate(c),
        }
    }
}

/// 囲み文字の判定。区切り文字の判定より先に行う
pub fn detect_quote(sample: &str) -> Quote {
    let b = sample.as_bytes();
    let mut singles = 0;
    let mut i = 0;
    while i < b.len() {
        if opens_at(b, i) {
            if b[i] == b'"' {
                return Quote::Double;
            }
            if b[i] == b'\'' && single_quoted_form(b, i) {
                singles += 1;
            }
        }
        i += 1;
    }
    if singles >= 2 {
        Quote::Single
    } else {
        Quote::Double
    }
}

/// 候補 `delimiter` で解析したときの最頻フィールド数 `m`(同数の場合は大きい方)、
/// フィールド数 `m` のレコード数、および集計した総レコード数を返す
fn field_stats(s: &Sample, format: Format) -> (usize, usize, usize) {
    let ends_with_eol = s.text.as_bytes().last().is_some_and(|&c| is_eol(c));
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    let mut total = 0;
    for r in records(&s.text, format) {
        // サンプル末尾で切れた最後のレコードは集計しない
        if s.truncated && r.next >= s.text.len() && !ends_with_eol {
            break;
        }
        total += 1;
        *counts.entry(r.fields.len()).or_insert(0) += 1;
    }
    // 昇順に走査するため、同数なら大きい値で上書きされて残る
    let (m, at_m) = counts.into_iter().fold(
        (0, 0),
        |best, (n, c)| if c >= best.1 { (n, c) } else { best },
    );
    (m, at_m, total)
}

/// 区切り文字の判定。`quote` は判定済みの囲み文字、`order` は候補の優先順(同率なら先頭側を採用)。
/// 各候補でレコードごとのフィールド数を集計し、最頻値 `m` が 2 以上の候補のうち、
/// 該当レコードの割合が最も高いものを選ぶ。全候補で `m` が 1 なら候補の先頭を返す
pub fn detect_delimiter(s: &Sample, quote: Quote, order: [Delimiter; 4]) -> Delimiter {
    // 割合の比較は浮動小数点を避け、(個数, 総数) のたすき掛けで行う
    let mut best: Option<(Delimiter, usize, usize)> = None;
    for d in order {
        let (m, at_max, total) = field_stats(
            s,
            Format {
                delimiter: d,
                quote,
            },
        );
        if m < 2 || total == 0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((_, bn, bt)) => at_max * bt > bn * total,
        };
        if better {
            best = Some((d, at_max, total));
        }
    }
    best.map_or(order[0], |(d, _, _)| d)
}

/// 囲み文字と区切り文字をまとめて判定する
pub fn detect(s: &Sample, extension: Option<&str>) -> Format {
    let quote = detect_quote(&s.text);
    let delimiter = detect_delimiter(s, quote, candidate_order(extension));
    Format { delimiter, quote }
}
