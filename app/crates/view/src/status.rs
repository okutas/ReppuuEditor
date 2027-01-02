//! ステータスバーの欄の中身を決める純粋な関数: キャレットの位置の文字コード値、選択の行数・文字数・バイト数。

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_core::{EolKind, TextBuffer};
use reppuu_encoding::{CharCode, Encoder};

use crate::screen::eol_name;

/// 文字コード値の見せ方の設定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeValueOptions {
    /// SJIS・JIS・EUC の文書で、Unicode で見せるか
    pub unicode_sjis: bool,
    pub unicode_jis: bool,
    pub unicode_euc: bool,
    /// UTF-8 の文書で、コードポイントで見せるか(偽は UTF-8 のバイト列)
    pub utf8_codepoint: bool,
    /// 補助面の文字を、1 つのコードポイントで見せるか(偽は UTF-16 の 2 つの値)
    pub surrogate_codepoint: bool,
}

impl Default for CodeValueOptions {
    /// 設定の既定: UTF-8 とサロゲートペアはコードポイント、SJIS・JIS・EUC はバイト列
    fn default() -> Self {
        Self {
            unicode_sjis: false,
            unicode_jis: false,
            unicode_euc: false,
            utf8_codepoint: true,
            surrogate_codepoint: true,
        }
    }
}

/// ステータスバーの表示の設定
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusOptions {
    pub code: CodeValueOptions,
    /// 選択の大きさを、文字数ではなくバイト数で出す
    pub selection_bytes: bool,
    /// 桁を、表示の桁ではなく文字の数で出す
    pub column_by_char: bool,
}

/// キャレットの位置にあるもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretUnder {
    Char(char),
    /// 改行(その行の改行の種類)
    Eol(EolKind),
    /// 文書の終わり
    Eof,
}

/// 位置 `pos`(文字の境目)にあるもの
pub fn caret_under(buf: &TextBuffer, pos: usize) -> CaretUnder {
    if pos >= buf.len_bytes() {
        return CaretUnder::Eof;
    }
    // NEL・LS・PS は、本文の指定が `Unicode` のときだけ改行(`Ascii` ではただの文字)
    if let Some(kind) = buf.eol_kind_at(pos) {
        return CaretUnder::Eol(kind);
    }
    buf.slice(pos..buf.align_up(pos + 1))
        .chars()
        .next()
        .map_or(CaretUnder::Eof, CaretUnder::Char)
}

/// 行 `line` の先頭から位置 `pos` までの文字(`char`)の数。`pos` が行の外なら、行末まで
pub fn chars_in_line_before(buf: &TextBuffer, line: usize, pos: usize) -> usize {
    let start = buf.line_start(line);
    let end = buf.line_end(line).min(pos).max(start);
    buf.slice(start..end).chars().count()
}

/// 文字コード値の欄の文字。文字は `U+3042`(Unicode)か、文書の文字コードのバイト列の 16 進(`82A0`)
pub fn caret_code_text(under: CaretUnder, code: CharCode, opts: &CodeValueOptions) -> String {
    match under {
        CaretUnder::Eol(kind) => eol_name(kind).to_string(),
        CaretUnder::Eof => "EOF".to_string(),
        CaretUnder::Char(c) => char_code_text(c, code, *opts),
    }
}

fn char_code_text(c: char, code: CharCode, opts: CodeValueOptions) -> String {
    let unicode = match code {
        CharCode::Utf16Le | CharCode::Utf16Be => true,
        CharCode::Utf8 => opts.utf8_codepoint,
        CharCode::Sjis => opts.unicode_sjis,
        CharCode::Jis => opts.unicode_jis,
        CharCode::EucJp => opts.unicode_euc,
        // 新しい文字コードは、その文字コードでのバイト列を出す
        CharCode::Latin1 | CharCode::Cesu8 | CharCode::Utf7 | CharCode::CodePage(_) => false,
    };
    if unicode {
        return unicode_text(c, opts.surrogate_codepoint);
    }
    match code_bytes(c, code) {
        Some(bytes) => bytes.iter().map(|b| format!("{b:02X}")).collect(),
        // その文字コードで表せない文字(退避した文字など)は Unicode で見せる
        None => unicode_text(c, opts.surrogate_codepoint),
    }
}

/// `U+` に続く 16 進。補助面の文字は、`single` が偽なら UTF-16 の 2 つの値
fn unicode_text(c: char, single: bool) -> String {
    let cp = c as u32;
    if cp > 0xFFFF && !single {
        let mut units = [0u16; 2];
        let units = c.encode_utf16(&mut units);
        return units
            .iter()
            .map(|u| format!("U+{u:04X}"))
            .collect::<Vec<_>>()
            .join(" ");
    }
    format!("U+{cp:04X}")
}

/// 文書の文字コードで書いたときの 1 文字のバイト列。表せないときは None。
/// JIS は、ISO-2022-JP の切り替えの列(ESC で始まる 3 バイト)を除いた符号
fn code_bytes(c: char, code: CharCode) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4];
    let report = Encoder::new(code, false).encode(c.encode_utf8(&mut buf), true, &mut out);
    if report.count > 0 {
        return None;
    }
    if code != CharCode::Jis {
        return Some(out);
    }
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < out.len() {
        if out[i] == 0x1B {
            i += 3;
        } else {
            bytes.push(out[i]);
            i += 1;
        }
    }
    Some(bytes)
}

/// 選択 `start..end`(バイト位置)の行数。終わりが行頭にあり、選択が空でなければ 1 引く(最低 1)
pub fn selection_lines(buf: &TextBuffer, start: usize, end: usize) -> usize {
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let (first, last) = (buf.line_of(start), buf.line_of(end));
    let lines = last - first + 1;
    if start < end && lines > 1 && buf.line_start(last) == end {
        lines - 1
    } else {
        lines
    }
}

/// 選択の大きさの数え方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountUnit {
    /// Unicode の文字(`char`)の数
    Chars,
    /// 文書の文字コードで書いたときのバイト数(BOM は含めない)
    Bytes(CharCode),
}

/// 選択バイト長がこれ以下なら UI スレッドで同期的に数える。超える場合はバックグラウンドスレッドで数える
pub const SELECTION_SYNC_BYTES: usize = 1_048_576;

/// バックグラウンドスレッドでキャンセルフラグを確認する間隔(バイト)
const COUNT_STEP: usize = 64 * 1024;

/// 選択の大きさを、UI のスレッドで数えてよいか
pub fn count_is_sync(range: &Range<usize>) -> bool {
    range.end.saturating_sub(range.start) <= SELECTION_SYNC_BYTES
}

/// 範囲 `range`(バイト位置)の文字数・バイト数を数える。`cancel` が立ったら途中でやめて None。
/// UTF-8 の文書のバイト数は、位置の差(数えない)
pub fn count_selection(
    buf: &TextBuffer,
    range: Range<usize>,
    unit: CountUnit,
    cancel: &AtomicBool,
) -> Option<u64> {
    if matches!(unit, CountUnit::Bytes(CharCode::Utf8)) {
        return Some(range.end.saturating_sub(range.start) as u64);
    }
    let end = range.end.min(buf.len_bytes());
    let mut pos = range.start.min(end);
    let mut total = 0u64;
    let mut encoder = match unit {
        CountUnit::Bytes(code) => Some(Encoder::new(code, false)),
        CountUnit::Chars => None,
    };
    let mut out = Vec::new();
    while pos < end {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let next = buf.align_up((pos + COUNT_STEP).min(end)).min(end);
        let piece = buf.slice(pos..next);
        match encoder.as_mut() {
            None => total += piece.chars().count() as u64,
            Some(enc) => {
                out.clear();
                enc.encode(&piece, next >= end, &mut out);
                total += out.len() as u64;
            }
        }
        pos = next;
    }
    Some(total)
}

#[cfg(test)]
#[path = "../../../test/view/unit/status/tests.rs"]
mod tests;
