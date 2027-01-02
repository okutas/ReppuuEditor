//! ストリーミング(チャンク単位)のデコード。
//!
//! 入力を分割して渡せる(64KB 境界で文字の途中が切れてもよい)。
//! 途切れたバイト列は内部バッファに持ち越す。変換不能なバイトは 1 バイトずつ退避文字
//! (U+10FF00 + バイト値)にする。出力は UTF-8 の `String`。

use std::sync::Arc;

use crate::cesu8;
use crate::code::CharCode;
use crate::codepage::{self, CpEntry};
use crate::escape::{HIGH_PUA_FIRST, push_escaped};
use crate::latin1;
use crate::runs::decode_runs;
use crate::tables::{self, EucDec, SjisDec, is_sjis_lead, is_sjis_trail};
use crate::utf7::Utf7Reader;

/// JIS(ISO-2022-JP)の今の文字集合。
#[derive(Clone, Copy, PartialEq, Eq)]
enum JisState {
    Ascii,
    Kana,
    Kanji,
}

/// 持ち越せるバイト数の上限(JIS のエスケープシーケンスの長さより大きく)。
const CARRY_MAX: usize = 8;

pub struct Decoder {
    code: CharCode,
    carry: [u8; CARRY_MAX],
    ncarry: usize,
    /// 先頭の BOM を調べている途中か。
    bom_check: bool,
    head: [u8; 3],
    nhead: usize,
    had_bom: bool,
    jis: JisState,
    sjis: Option<&'static SjisDec>,
    euc: Option<&'static EucDec>,
    /// UTF-7 デコーダーの状態。
    utf7: Option<Utf7Reader>,
    /// コードページ変換エントリ。
    cp: Option<Arc<CpEntry>>,
    /// 一括変換コードページ用に蓄積したバイト列。
    held: Vec<u8>,
    /// 最終チャンクで内部状態をフラッシュする必要がある文字コードか(入力が空でも最終呼び出しを行う)。
    closes_at_end: bool,
}

impl Decoder {
    pub fn new(code: CharCode) -> Decoder {
        let cp = match code {
            CharCode::CodePage(n) => Some(codepage::resolve(n)),
            _ => None,
        };
        let closes_at_end =
            code == CharCode::Utf7 || matches!(cp.as_deref(), Some(CpEntry::Whole { .. }));
        Decoder {
            code,
            carry: [0; CARRY_MAX],
            ncarry: 0,
            // UTF-7 の BOM は 5 バイトで複数表記があるため、デコード後の先頭文字で判定する
            bom_check: code.bom_allowed() && code != CharCode::Utf7,
            head: [0; 3],
            nhead: 0,
            had_bom: false,
            jis: JisState::Ascii,
            sjis: (code == CharCode::Sjis).then(tables::sjis_dec),
            euc: matches!(code, CharCode::EucJp | CharCode::Jis).then(tables::euc_dec),
            utf7: (code == CharCode::Utf7).then(|| Utf7Reader::new(true, true)),
            cp,
            held: Vec::new(),
            closes_at_end,
        }
    }

    pub fn code(&self) -> CharCode {
        self.code
    }

    /// 先頭 BOM を検出して除去したか。最初の `decode` 後に確定する(入力が 3 バイト未満の間は false)。
    pub fn had_bom(&self) -> bool {
        self.had_bom || self.utf7.as_ref().is_some_and(Utf7Reader::had_bom)
    }

    /// `input` をデコードして `out` に追記する。最終チャンクでは `last` を true にする
    /// (持ち越し中のバイトは退避して出力)。
    pub fn decode(&mut self, input: &[u8], last: bool, out: &mut String) {
        let mut input = input;
        if self.bom_check {
            let bom = self.code.bom_bytes();
            while self.nhead < bom.len() && !input.is_empty() {
                self.head[self.nhead] = input[0];
                self.nhead += 1;
                input = &input[1..];
                // 食い違ったら、BOM ではない
                if self.head[self.nhead - 1] != bom[self.nhead - 1] {
                    break;
                }
            }
            if self.nhead == bom.len() && self.head[..self.nhead] == *bom {
                self.had_bom = true;
                self.bom_check = false;
                self.nhead = 0;
            } else if self.nhead < bom.len()
                && input.is_empty()
                && !last
                && self.head[..self.nhead] == bom[..self.nhead]
            {
                return; // BOM かもしれないので、続きを待つ
            } else {
                // BOM ではないため、判定用に読み込んだ分を本文として先にデコードする
                self.bom_check = false;
                let n = self.nhead;
                self.nhead = 0;
                let held = self.head;
                self.decode_body(&held[..n], false, out);
            }
        }
        self.decode_body(input, last, out);
    }

    fn decode_body(&mut self, input: &[u8], last: bool, out: &mut String) {
        let mut input = input;
        if self.ncarry > 0 {
            let take = input.len().min(CARRY_MAX);
            let mut tmp = [0u8; CARRY_MAX * 2];
            tmp[..self.ncarry].copy_from_slice(&self.carry[..self.ncarry]);
            tmp[self.ncarry..self.ncarry + take].copy_from_slice(&input[..take]);
            let tmp_len = self.ncarry + take;
            let whole = take == input.len();
            let used = self.core(&tmp[..tmp_len], last && whole, out);
            if used >= self.ncarry {
                input = &input[used - self.ncarry..];
                self.ncarry = 0;
            } else if whole {
                // 文字が未完成(入力長不足)
                let rest = tmp_len - used;
                self.carry[..rest].copy_from_slice(&tmp[used..tmp_len]);
                self.ncarry = rest;
                return;
            } else {
                // 通常到達しない分岐(8 バイト追加すれば持ち越し分は必ず完成する)。
                // 万一到達しても入力を失わないよう、持ち越し分を退避した上で入力を先頭から処理する
                push_escaped(out, &tmp[used..self.ncarry]);
                self.ncarry = 0;
            }
        }
        if input.is_empty() {
            // 保持中の状態(UTF-7 シーケンス・蓄積バイト)を最終チャンクでフラッシュする
            if last && self.closes_at_end {
                self.core(input, true, out);
            }
            return;
        }
        let used = self.core(input, last, out);
        if used < input.len() {
            let rest = &input[used..];
            let n = rest.len().min(CARRY_MAX);
            self.carry[..n].copy_from_slice(&rest[..n]);
            self.ncarry = n;
        }
    }

    /// 入力先頭から完成文字までをデコードし、消費バイト数を返す。
    /// `last` が false なら末尾の未完成バイトは持ち越す。
    fn core(&mut self, input: &[u8], last: bool, out: &mut String) -> usize {
        match self.code {
            CharCode::Utf8 => decode_utf8(input, last, out),
            CharCode::Utf16Le => decode_utf16(input, last, out, false),
            CharCode::Utf16Be => decode_utf16(input, last, out, true),
            CharCode::Sjis => match self.sjis {
                Some(t) => decode_sjis(t, input, last, out),
                None => 0,
            },
            CharCode::EucJp => match self.euc {
                Some(t) => decode_euc(t, input, last, out),
                None => 0,
            },
            CharCode::Jis => match self.euc {
                Some(t) => decode_jis(t, &mut self.jis, input, last, out),
                None => 0,
            },
            CharCode::Latin1 => latin1::decode(input, out),
            CharCode::Cesu8 => cesu8::decode(input, last, out),
            CharCode::Utf7 => {
                if let Some(reader) = self.utf7.as_mut() {
                    reader.feed(input, last, out);
                }
                input.len()
            }
            CharCode::CodePage(number) => match self.cp.as_deref() {
                Some(CpEntry::Table(t)) => codepage::decode_table(t, input, last, out),
                Some(CpEntry::Whole { api, .. }) => {
                    self.held.extend_from_slice(input);
                    if last {
                        codepage::finish_whole_decode(api.as_ref(), number, &mut self.held, out);
                    }
                    input.len()
                }
                _ => codepage::decode_missing(input, out),
            },
        }
    }
}

fn push_utf8_valid(s: &str, out: &mut String) {
    // U+100000 以上の文字(F4 で始まる)は退避領域と衝突しないよう元バイト列を退避する
    let bytes = s.as_bytes();
    let mut pos = 0;
    while let Some(rel) = memchr::memchr(0xF4, &bytes[pos..]) {
        let at = pos + rel;
        // F4 は4バイト文字の先頭。s は正しい UTF-8 なので境目にある
        let ch = s[at..].chars().next();
        match ch {
            Some(c) if c as u32 >= HIGH_PUA_FIRST => {
                out.push_str(&s[pos..at]);
                push_escaped(out, &bytes[at..at + 4]);
                pos = at + 4;
            }
            _ => {
                out.push_str(&s[pos..=at]);
                pos = at + 1;
            }
        }
    }
    out.push_str(&s[pos..]);
}

fn decode_utf8(input: &[u8], last: bool, out: &mut String) -> usize {
    let mut pos = 0;
    loop {
        match std::str::from_utf8(&input[pos..]) {
            Ok(s) => {
                push_utf8_valid(s, out);
                return input.len();
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if valid > 0 {
                    // valid_up_to までは正しい UTF-8
                    if let Ok(s) = std::str::from_utf8(&input[pos..pos + valid]) {
                        push_utf8_valid(s, out);
                    }
                    pos += valid;
                }
                if let Some(n) = e.error_len() {
                    push_escaped(out, &input[pos..pos + n]);
                    pos += n;
                } else {
                    if last {
                        push_escaped(out, &input[pos..]);
                        return input.len();
                    }
                    return pos;
                }
            }
        }
    }
}

fn decode_utf16(input: &[u8], last: bool, out: &mut String, big: bool) -> usize {
    let unit = |i: usize| -> u16 {
        if big {
            u16::from_be_bytes([input[i], input[i + 1]])
        } else {
            u16::from_le_bytes([input[i], input[i + 1]])
        }
    };
    let len = input.len();
    let mut i = 0;
    while i + 2 <= len {
        let u = unit(i);
        if (0xD800..0xDC00).contains(&u) {
            // 上位サロゲート。対の下位が要る
            if i + 4 <= len {
                let u2 = unit(i + 2);
                if (0xDC00..0xE000).contains(&u2) {
                    let v = 0x1_0000 + ((u32::from(u) & 0x3FF) << 10) + (u32::from(u2) & 0x3FF);
                    if v >= HIGH_PUA_FIRST {
                        push_escaped(out, &input[i..i + 4]);
                    } else if let Some(c) = char::from_u32(v) {
                        out.push(c);
                    }
                    i += 4;
                    continue;
                }
                push_escaped(out, &input[i..i + 2]);
                i += 2;
            } else if last {
                push_escaped(out, &input[i..i + 2]);
                i += 2;
            } else {
                return i;
            }
        } else if (0xDC00..0xE000).contains(&u) {
            push_escaped(out, &input[i..i + 2]);
            i += 2;
        } else {
            if let Some(c) = char::from_u32(u32::from(u)) {
                out.push(c);
            }
            i += 2;
        }
    }
    if i < len {
        if last {
            push_escaped(out, &input[i..]);
            return len;
        }
        return i;
    }
    len
}

fn decode_sjis(t: &SjisDec, input: &[u8], last: bool, out: &mut String) -> usize {
    decode_runs(input, true, out, |input, i, out| {
        let b = input[i];
        if (0xA1..=0xDF).contains(&b) {
            // 半角カナ
            if let Some(c) = char::from_u32(0xFF61 + u32::from(b - 0xA1)) {
                out.push(c);
            }
            1
        } else if is_sjis_lead(b) {
            if i + 1 >= input.len() {
                if last {
                    push_escaped(out, &input[i..=i]);
                    return 1;
                }
                return 0;
            }
            let tb = input[i + 1];
            if is_sjis_trail(tb) {
                match t.decode(b, tb) {
                    Some(c) => out.push(c),
                    None => push_escaped(out, &input[i..i + 2]),
                }
                2
            } else {
                push_escaped(out, &input[i..=i]);
                1
            }
        } else {
            // 80、A0、FD〜FF
            push_escaped(out, &input[i..=i]);
            1
        }
    })
}

fn decode_euc(t: &EucDec, input: &[u8], last: bool, out: &mut String) -> usize {
    decode_runs(input, true, out, |input, i, out| {
        let b = input[i];
        match b {
            0x8E => {
                if i + 1 >= input.len() {
                    if last {
                        push_escaped(out, &input[i..=i]);
                        return 1;
                    }
                    return 0;
                }
                let tb = input[i + 1];
                if (0xA1..=0xDF).contains(&tb) {
                    if let Some(c) = char::from_u32(0xFF61 + u32::from(tb - 0xA1)) {
                        out.push(c);
                    }
                    2
                } else {
                    push_escaped(out, &input[i..=i]);
                    1
                }
            }
            0x8F => {
                // JIS X 0212(補助漢字)。書けないので3バイトとも退避する
                let after = &input[i + 1..];
                let ok_prefix = after.iter().take(2).all(|x| (0xA1..=0xFE).contains(x));
                if after.len() < 2 {
                    if ok_prefix && !last {
                        return 0;
                    }
                    push_escaped(out, &input[i..=i]);
                    1
                } else if ok_prefix {
                    push_escaped(out, &input[i..i + 3]);
                    3
                } else {
                    push_escaped(out, &input[i..=i]);
                    1
                }
            }
            0xA1..=0xFE => {
                if i + 1 >= input.len() {
                    if last {
                        push_escaped(out, &input[i..=i]);
                        return 1;
                    }
                    return 0;
                }
                let tb = input[i + 1];
                if (0xA1..=0xFE).contains(&tb) {
                    match t.decode(b, tb) {
                        Some(c) => out.push(c),
                        None => push_escaped(out, &input[i..i + 2]),
                    }
                    2
                } else {
                    push_escaped(out, &input[i..=i]);
                    1
                }
            }
            _ => {
                push_escaped(out, &input[i..=i]);
                1
            }
        }
    })
}

fn decode_jis(
    t: &EucDec,
    state: &mut JisState,
    input: &[u8],
    last: bool,
    out: &mut String,
) -> usize {
    let len = input.len();
    let mut i = 0;
    while i < len {
        let b = input[i];
        if b == 0x1B {
            // エスケープシーケンス(ESC ( B / J / I、ESC $ B / @)
            if len - i < 3 {
                if last {
                    push_escaped(out, &input[i..=i]);
                    i += 1;
                    continue;
                }
                return i;
            }
            let (b1, b2) = (input[i + 1], input[i + 2]);
            let next = match (b1, b2) {
                (b'(', b'B') | (b'(', b'J') => Some(JisState::Ascii),
                (b'(', b'I') => Some(JisState::Kana),
                (b'$', b'B') | (b'$', b'@') => Some(JisState::Kanji),
                _ => None,
            };
            if let Some(s) = next {
                *state = s;
                i += 3;
            } else {
                push_escaped(out, &input[i..=i]);
                i += 1;
            }
            continue;
        }
        if b >= 0x80 || b == 0x0E || b == 0x0F {
            // 8 ビットバイトおよび SO/SI は退避する
            push_escaped(out, &input[i..=i]);
            i += 1;
            continue;
        }
        match *state {
            JisState::Ascii => {
                out.push(b as char);
                i += 1;
            }
            JisState::Kana => {
                if (0x21..=0x5F).contains(&b) {
                    if let Some(c) = char::from_u32(0xFF61 + u32::from(b - 0x21)) {
                        out.push(c);
                    }
                } else {
                    out.push(b as char);
                }
                i += 1;
            }
            JisState::Kanji => {
                if (0x21..=0x7E).contains(&b) {
                    if i + 1 >= len {
                        if last {
                            push_escaped(out, &input[i..=i]);
                            i += 1;
                            continue;
                        }
                        return i;
                    }
                    let tb = input[i + 1];
                    if (0x21..=0x7E).contains(&tb) {
                        match t.decode(b | 0x80, tb | 0x80) {
                            Some(c) => out.push(c),
                            None => push_escaped(out, &input[i..i + 2]),
                        }
                        i += 2;
                    } else {
                        push_escaped(out, &input[i..=i]);
                        i += 1;
                    }
                } else {
                    out.push(b as char);
                    i += 1;
                }
            }
        }
    }
    len
}
