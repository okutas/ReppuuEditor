//! UTF-7 の符号化と復号。
//!
//! - 符号化: 英数字と `'(),-./:?`、空白・タブ・改行はそのまま出力し、`+` は `+-`、それ以外は
//!   UTF-16BE を Base64 化して `+` と `-` で囲む。退避文字は元の 1 バイトをそのまま出力する。
//!   チャンク分割に対応(`Utf7Writer`)
//! - 復号: `+-` は `+`、`+` から `-`(または非 Base64 文字)までは UTF-16BE の Base64 として扱う。
//!   0x80 以上のバイトは 1 バイトずつ退避文字にする。不正な `+` シーケンスは、
//!   選択文字列変換では ASCII のまま残し、ファイル読み込みでは 1 バイトずつ退避文字にする。
//!   チャンク分割に対応(`Utf7Reader`)

use crate::encode::Unmappable;
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high, escape_char, push_escaped};
use crate::runs::push_ascii;

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 の 1 文字の値。
fn digit_value(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some(u32::from(b - b'A')),
        b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn is_digit(b: u8) -> bool {
    digit_value(b).is_some()
}

/// そのまま書ける文字か。
fn is_direct(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '\'' | '(' | ')' | ',' | '-' | '.' | '/' | ':' | '?')
        || matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// エンコード中の状態(Base64 シーケンス内か、および未出力ビット)。
/// 終端の `-` の要否は次の 1 バイトまたは最終入力で決まるため、呼び出しをまたいで保持する。
pub(crate) struct Utf7Writer {
    in_run: bool,
    bits: u32,
    nbits: u32,
    /// シーケンスを常に `-` で閉じるか(false なら次が Base64 文字・`-`・最終入力の場合のみ閉じる)
    always_close: bool,
}

impl Utf7Writer {
    pub(crate) fn new(always_close: bool) -> Utf7Writer {
        Utf7Writer {
            in_run: false,
            bits: 0,
            nbits: 0,
            always_close,
        }
    }

    /// UTF-16 の 1 コードユニットを Base64 へ追加する(開始時は `+` を出力)。
    fn push_unit(&mut self, u: u16, out: &mut Vec<u8>) {
        if !self.in_run {
            out.push(b'+');
            self.in_run = true;
        }
        self.bits = (self.bits << 16) | u32::from(u);
        self.nbits += 16;
        while self.nbits >= 6 {
            self.nbits -= 6;
            out.push(DIGITS[((self.bits >> self.nbits) & 0x3F) as usize]);
        }
        self.bits &= (1 << self.nbits) - 1;
    }

    /// シーケンスを閉じる。`next` は後続の 1 バイト(最終入力なら `None`)。
    fn close(&mut self, next: Option<u8>, out: &mut Vec<u8>) {
        if !self.in_run {
            return;
        }
        if self.nbits > 0 {
            out.push(DIGITS[((self.bits << (6 - self.nbits)) & 0x3F) as usize]);
        }
        if self.always_close || next.is_none_or(|b| is_digit(b) || b == b'-') {
            out.push(b'-');
        }
        self.in_run = false;
        self.bits = 0;
        self.nbits = 0;
    }

    /// `input` を UTF-7 に符号化して `out` に追記する。最終チャンクでは `last` を true にする(シーケンスを閉じる)。
    /// 表現不可文字(補助私用領域 B のうち退避文字・ラウンドトリップしない SJIS 符号以外のもの)は `?` に置換し、
    /// 個数と先頭位置を返す。
    pub(crate) fn write(&mut self, input: &str, last: bool, out: &mut Vec<u8>) -> Unmappable {
        let mut rep = Unmappable::default();
        for (off, c) in input.char_indices() {
            let mut c = c;
            let mut raw: Option<u8> = None;
            if (c as u32) >= HIGH_PUA_FIRST {
                match classify_high(c) {
                    HighChar::Escaped(b) => raw = Some(b),
                    HighChar::Special { original, .. } => c = original,
                    HighChar::Other => {
                        self.close(Some(b'?'), out);
                        out.push(b'?');
                        rep.note(off, c);
                        continue;
                    }
                }
            }
            if let Some(b) = raw {
                self.close(Some(b), out);
                out.push(b);
            } else if c == '+' {
                self.close(Some(b'+'), out);
                out.extend_from_slice(b"+-");
            } else if is_direct(c) {
                self.close(Some(c as u8), out);
                out.push(c as u8);
            } else {
                let mut units = [0u16; 2];
                for &u in c.encode_utf16(&mut units).iter() {
                    self.push_unit(u, out);
                }
            }
        }
        if last {
            self.close(None, out);
        }
        rep
    }
}

/// `input` 全体を UTF-7 に符号化して `out` に追記する(終端の `-` は必要時のみ出力)。
/// 表現不可文字は `?` に置換し、個数と先頭位置を返す。
pub fn encode_utf7(input: &str, out: &mut Vec<u8>) -> Unmappable {
    Utf7Writer::new(false).write(input, true, out)
}

/// Base64 の並びを UTF-16BE として読んだ文字列。読めなければ `None`。
fn decode_run(digits: &[u8]) -> Option<String> {
    if digits.is_empty() {
        return None;
    }
    let mut units: Vec<u16> = Vec::with_capacity(digits.len() * 3 / 8 + 1);
    let mut bits: u32 = 0;
    let mut nbits = 0;
    for &d in digits {
        let v = digit_value(d)?;
        bits = (bits << 6) | v;
        nbits += 6;
        if nbits >= 16 {
            nbits -= 16;
            units.push((bits >> nbits) as u16);
            bits &= (1 << nbits) - 1;
        }
    }
    // 余りは 6 ビット未満で、すべて 0 のとき正しい
    if nbits >= 6 || bits != 0 {
        return None;
    }
    String::from_utf16(&units).ok()
}

/// デコード中の状態。`+` 以降の Base64 文字はシーケンス終了まで蓄積し、一括でデコードする
/// (不正なシーケンスを元バイトのまま保持するため)。
pub(crate) struct Utf7Reader {
    /// `+` の後ろに溜めた Base64 の文字(並びの中のときだけ意味がある)
    run: Vec<u8>,
    in_run: bool,
    /// 1 バイト以上を処理したか
    started: bool,
    /// 今の並びが、入力の先頭から始まったか
    run_at_start: bool,
    /// 先頭の並びが U+FEFF で始まるとき、それを BOM として外すか
    strip_bom: bool,
    had_bom: bool,
    /// 読めない `+` の並びを退避するか(false なら ASCII の文字のまま残す)
    escape_invalid: bool,
}

impl Utf7Reader {
    pub(crate) fn new(strip_bom: bool, escape_invalid: bool) -> Utf7Reader {
        Utf7Reader {
            run: Vec::new(),
            in_run: false,
            started: false,
            run_at_start: false,
            strip_bom,
            had_bom: false,
            escape_invalid,
        }
    }

    /// 先頭の BOM を外したか。
    pub(crate) fn had_bom(&self) -> bool {
        self.had_bom
    }

    /// 読めない並びの ASCII のバイトを、設定どおりに足す。
    fn push_raw(&self, bytes: &[u8], out: &mut String) {
        if self.escape_invalid {
            push_escaped(out, bytes);
        } else {
            push_ascii(out, bytes);
        }
    }

    /// 蓄積したシーケンスをデコードして追記する。`term` は終端バイト(入力末尾なら `None`)。
    /// 終端の `-` を消費した場合は true(読み飛ばす)。
    fn end_run(&mut self, term: Option<u8>, out: &mut String) -> bool {
        self.in_run = false;
        let used_dash = term == Some(b'-');
        if self.run.is_empty() {
            // `+-` は `+` の 1 文字。そうでない `+` 1 つは読めない並び
            if used_dash {
                out.push('+');
            } else {
                self.push_raw(b"+", out);
            }
            return used_dash;
        }
        if let Some(s) = decode_run(&self.run) {
            let mut text = s.as_str();
            if self.strip_bom
                && self.run_at_start
                && let Some(rest) = text.strip_prefix('\u{FEFF}')
            {
                text = rest;
                self.had_bom = true;
            }
            out.push_str(text);
        } else {
            let run = std::mem::take(&mut self.run);
            self.push_raw(b"+", out);
            self.push_raw(&run, out);
            if used_dash {
                self.push_raw(b"-", out);
            }
            self.run = run;
        }
        self.run.clear();
        used_dash
    }

    /// `input` を読んで `out` の後ろに足す。最後の入力では `last` を true にする。
    pub(crate) fn feed(&mut self, input: &[u8], last: bool, out: &mut String) {
        let mut i = 0;
        while i < input.len() {
            if self.in_run {
                let n = input[i..].iter().take_while(|&&b| is_digit(b)).count();
                self.run.extend_from_slice(&input[i..i + n]);
                i += n;
                if i >= input.len() {
                    break;
                }
                // 終端バイトが `-` 以外なら、次のループで通常のバイトとして処理する
                if self.end_run(Some(input[i]), out) {
                    i += 1;
                }
                continue;
            }
            let rest = &input[i..];
            let n = rest
                .iter()
                .position(|&b| b == b'+' || b >= 0x80)
                .unwrap_or(rest.len());
            if n > 0 {
                push_ascii(out, &rest[..n]);
                i += n;
                self.started = true;
            }
            if i >= input.len() {
                break;
            }
            let b = input[i];
            i += 1;
            if b == b'+' {
                self.run_at_start = !self.started;
                self.in_run = true;
                self.run.clear();
            } else {
                out.push(escape_char(b));
            }
            self.started = true;
        }
        if last && self.in_run {
            self.end_run(None, out);
        }
    }
}

/// 先頭の 4 バイトが BOM(`+/v8`・`+/v9`・`+/v+`・`+/v/`)か。
pub(crate) fn has_bom(d: &[u8]) -> bool {
    d.starts_with(b"+/v") && matches!(d.get(3), Some(b'8' | b'9' | b'+' | b'/'))
}

/// 0x80 以上のバイトを含まない `d` が UTF-7 として妥当か判定する。すべての `+` が `+-` または有効なシーケンスで、
/// `-` で閉じられ、かつ非 ASCII 文字へ復号されるシーケンスが 1 つ以上ある場合のみ true を返す
/// (`+-` のみ・ASCII 文字のみのシーケンス・未閉じシーケンスのみの場合は false)。
/// `maybe_cut` が true なら、末尾で途切れたシーケンスは判定対象外とする(読み込み境界での切断を考慮)。
pub(crate) fn looks_like_utf7(d: &[u8], maybe_cut: bool) -> bool {
    let mut runs = 0usize;
    let mut i = 0;
    while i < d.len() {
        if d[i] != b'+' {
            i += 1;
            continue;
        }
        if d.get(i + 1) == Some(&b'-') {
            i += 2;
            continue;
        }
        let start = i + 1;
        let end = start + d[start..].iter().take_while(|&&b| is_digit(b)).count();
        if end == d.len() && maybe_cut {
            break;
        }
        let Some(text) = decode_run(&d[start..end]) else {
            return false;
        };
        let closed = d.get(end) == Some(&b'-');
        runs += usize::from(closed && !text.is_ascii());
        i = end + usize::from(closed);
    }
    runs > 0
}

/// UTF-7 バイト列全体を一括でデコードして `out` に追記する。不正なシーケンスは ASCII のまま残す。
pub fn decode_utf7(input: &[u8], out: &mut String) {
    Utf7Reader::new(false, false).feed(input, true, out);
}

#[cfg(test)]
#[path = "../../../test/encoding/unit/utf7/tests.rs"]
mod tests;
