//! ストリーミング(チャンク単位)のエンコードと、表現不可文字の検査。
//!
//! 入力は UTF-8 文字列(内部の本文)。退避文字は元の 1 バイトに、外字は F040〜F9FC に、
//! ラウンドトリップしない SJIS 符号は SJIS なら元の符号に(他の文字コードなら本来の文字に)戻して出力する。
//! 選択中の文字コードで表現できない文字は `?`(0x3F)に置換し、個数と最初の位置を返す。

use std::sync::Arc;

use crate::cesu8;
use crate::code::CharCode;
use crate::codepage::{self, CpEntry};
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high};
use crate::latin1;
use crate::runs::{SpecialChar, ascii_run_len, encode_runs};
use crate::tables::{self, EncTable, gaiji_to_sjis};
use crate::utf7::Utf7Writer;

/// 表せない文字の個数と最初の位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unmappable {
    pub count: u64,
    /// 最初の 1 つの入力文字列内バイト位置とその文字。
    pub first: Option<(usize, char)>,
}

impl Unmappable {
    pub(crate) fn note(&mut self, offset: usize, c: char) {
        if self.first.is_none() {
            self.first = Some((offset, c));
        }
        self.count += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JisOut {
    Ascii,
    Kana,
    Kanji,
}

pub struct Encoder {
    code: CharCode,
    bom_pending: bool,
    jis: JisOut,
    sjis: Option<&'static EncTable>,
    euc: Option<&'static EncTable>,
    /// UTF-7 エンコーダーの状態。
    utf7: Option<Utf7Writer>,
    /// コードページ変換エントリ。
    cp: Option<Arc<CpEntry>>,
    /// 一括変換コードページ用に蓄積した UTF-16。
    held: Vec<u16>,
}

impl Encoder {
    /// `write_bom` が true で、文字コードが BOM を付けられるなら、最初に BOM を書く。
    pub fn new(code: CharCode, write_bom: bool) -> Encoder {
        Encoder {
            code,
            bom_pending: write_bom && code.bom_allowed(),
            jis: JisOut::Ascii,
            sjis: (code == CharCode::Sjis).then(tables::sjis_enc),
            euc: matches!(code, CharCode::EucJp | CharCode::Jis).then(tables::euc_enc),
            utf7: (code == CharCode::Utf7).then(|| Utf7Writer::new(true)),
            cp: match code {
                CharCode::CodePage(n) => Some(codepage::resolve(n)),
                _ => None,
            },
            held: Vec::new(),
        }
    }

    pub fn code(&self) -> CharCode {
        self.code
    }

    /// `input` をエンコードして `out` に追記する。最終チャンクでは `last` を true にする
    /// (JIS は ASCII 状態へ戻す)。表現不可文字の統計情報を返す。
    pub fn encode(&mut self, input: &str, last: bool, out: &mut Vec<u8>) -> Unmappable {
        if self.bom_pending {
            out.extend_from_slice(self.code.bom_bytes());
            self.bom_pending = false;
        }
        let mut rep = Unmappable::default();
        match self.code {
            CharCode::Utf8 => encode_utf8(input, out, &mut rep),
            CharCode::Utf16Le => encode_utf16(input, out, &mut rep, false),
            CharCode::Utf16Be => encode_utf16(input, out, &mut rep, true),
            CharCode::Sjis => {
                if let Some(t) = self.sjis {
                    encode_sjis(t, input, out, &mut rep);
                }
            }
            CharCode::EucJp => {
                if let Some(t) = self.euc {
                    encode_euc(t, input, out, &mut rep);
                }
            }
            CharCode::Jis => {
                if let Some(t) = self.euc {
                    encode_jis(t, &mut self.jis, input, out, &mut rep);
                }
            }
            CharCode::Latin1 => latin1::encode(input, out, &mut rep),
            CharCode::Cesu8 => cesu8::encode(input, out, &mut rep),
            CharCode::Utf7 => {
                if let Some(w) = self.utf7.as_mut() {
                    rep = w.write(input, last, out);
                }
            }
            CharCode::CodePage(number) => match self.cp.as_deref() {
                Some(CpEntry::Table(t)) => codepage::encode_table(t, input, out, &mut rep),
                Some(CpEntry::Whole { api, .. }) => {
                    codepage::hold_whole_encode(input, &mut self.held);
                    if last {
                        rep = codepage::finish_whole_encode(
                            api.as_ref(),
                            number,
                            &mut self.held,
                            out,
                        );
                    }
                }
                _ => codepage::encode_missing(input, out, &mut rep),
            },
        }
        if last && self.code == CharCode::Jis {
            jis_switch(&mut self.jis, JisOut::Ascii, out);
        }
        rep
    }
}

/// U+100000 以上の文字を分類する。
/// 退避文字およびラウンドトリップしない SJIS 符号は表現可能、それ以外はどの文字コードでも表現不可。
fn high_char(c: char) -> HighChar {
    classify_high(c)
}

fn encode_utf8(input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    let bytes = input.as_bytes();
    let mut copied = 0;
    let mut search = 0;
    // U+100000 以上の文字は F4 で始まる。なければそのままコピーする
    while let Some(rel) = memchr::memchr(0xF4, &bytes[search..]) {
        let at = search + rel;
        let Some(c) = input[at..].chars().next() else {
            break;
        };
        if (c as u32) < HIGH_PUA_FIRST {
            search = at + 1;
            continue;
        }
        out.extend_from_slice(&bytes[copied..at]);
        match high_char(c) {
            HighChar::Escaped(b) => out.push(b),
            HighChar::Special { original, .. } => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(original.encode_utf8(&mut buf).as_bytes());
            }
            HighChar::Other => {
                out.push(b'?');
                rep.note(at, c);
            }
        }
        copied = at + 4;
        search = copied;
    }
    out.extend_from_slice(&bytes[copied..]);
}

fn encode_utf16(input: &str, out: &mut Vec<u8>, rep: &mut Unmappable, big: bool) {
    let push = |out: &mut Vec<u8>, u: u16| {
        if big {
            out.extend_from_slice(&u.to_be_bytes());
        } else {
            out.extend_from_slice(&u.to_le_bytes());
        }
    };
    out.reserve(input.len() * 2);
    for (off, c) in input.char_indices() {
        let mut c = c;
        if c as u32 >= HIGH_PUA_FIRST {
            match high_char(c) {
                HighChar::Escaped(b) => {
                    out.push(b);
                    continue;
                }
                HighChar::Special { original, .. } => c = original,
                HighChar::Other => {
                    rep.note(off, c);
                    push(out, u16::from(b'?'));
                    continue;
                }
            }
        }
        let mut u = [0u16; 2];
        for &unit in c.encode_utf16(&mut u).iter() {
            push(out, unit);
        }
    }
}

/// テーブル値(0 は表現不可)を出力する。出力できたら true。
#[inline]
fn push_table_value(out: &mut Vec<u8>, e: u16) -> bool {
    if e == 0 {
        false
    } else if e < 0x100 {
        out.push(e as u8);
        true
    } else {
        out.extend_from_slice(&e.to_be_bytes());
        true
    }
}

fn encode_sjis(t: &EncTable, input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    encode_runs(
        input,
        true,
        b'?',
        SpecialChar::SjisCode,
        out,
        rep,
        |c, out| {
            let v = c as u32;
            if let Some(g) = gaiji_to_sjis(v) {
                out.extend_from_slice(&g);
                return true;
            }
            push_table_value(out, t.get(v))
        },
    );
}

fn encode_euc(t: &EncTable, input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    encode_runs(
        input,
        true,
        b'?',
        SpecialChar::Original,
        out,
        rep,
        |c, out| {
            let v = c as u32;
            if (0xFF61..=0xFF9F).contains(&v) {
                out.push(0x8E);
                out.push(0xA1 + (v - 0xFF61) as u8);
                return true;
            }
            push_table_value(out, t.get(v))
        },
    );
}

fn jis_switch(state: &mut JisOut, to: JisOut, out: &mut Vec<u8>) {
    if *state == to {
        return;
    }
    out.extend_from_slice(match to {
        JisOut::Ascii => b"\x1b(B",
        JisOut::Kana => b"\x1b(I",
        JisOut::Kanji => b"\x1b$B",
    });
    *state = to;
}

fn encode_jis(
    t: &EncTable,
    state: &mut JisOut,
    input: &str,
    out: &mut Vec<u8>,
    rep: &mut Unmappable,
) {
    for (off, c) in input.char_indices() {
        let mut c = c;
        if c as u32 >= HIGH_PUA_FIRST {
            match high_char(c) {
                HighChar::Escaped(b) => {
                    // 退避バイトは現在の状態のままそのまま出力する
                    out.push(b);
                    continue;
                }
                HighChar::Special { original, .. } => c = original,
                HighChar::Other => {
                    jis_switch(state, JisOut::Ascii, out);
                    out.push(b'?');
                    rep.note(off, c);
                    continue;
                }
            }
        }
        let v = c as u32;
        if v < 0x80 {
            jis_switch(state, JisOut::Ascii, out);
            out.push(v as u8);
            continue;
        }
        if (0xFF61..=0xFF9F).contains(&v) {
            jis_switch(state, JisOut::Kana, out);
            out.push(0x21 + (v - 0xFF61) as u8);
            continue;
        }
        let e = t.get(v);
        if e >= 0xA1A1 {
            let [hi, lo] = e.to_be_bytes();
            if (0xA1..=0xFE).contains(&hi) && (0xA1..=0xFE).contains(&lo) {
                jis_switch(state, JisOut::Kanji, out);
                out.push(hi & 0x7F);
                out.push(lo & 0x7F);
                continue;
            }
        } else if e != 0 && e < 0x80 {
            jis_switch(state, JisOut::Ascii, out);
            out.push(e as u8);
            continue;
        }
        jis_switch(state, JisOut::Ascii, out);
        out.push(b'?');
        rep.note(off, c);
    }
}

/// `c` が `code` で表現可能か(退避文字・外字・ラウンドトリップしない SJIS 符号を含む)。
pub fn can_encode(code: CharCode, c: char) -> bool {
    if let CharCode::CodePage(number) = code {
        return codepage::can_encode(&codepage::resolve(number), c);
    }
    let v = c as u32;
    if v < 0x80 {
        return true;
    }
    if code == CharCode::Latin1 {
        return latin1::can_encode(c);
    }
    if v >= HIGH_PUA_FIRST {
        return !matches!(classify_high(c), HighChar::Other);
    }
    match code {
        CharCode::Utf8
        | CharCode::Utf16Le
        | CharCode::Utf16Be
        | CharCode::Cesu8
        | CharCode::Utf7 => true,
        CharCode::Latin1 | CharCode::CodePage(_) => false,
        CharCode::Sjis => gaiji_to_sjis(v).is_some() || tables::sjis_enc().get(v) != 0,
        CharCode::EucJp => (0xFF61..=0xFF9F).contains(&v) || tables::euc_enc().get(v) != 0,
        CharCode::Jis => {
            if (0xFF61..=0xFF9F).contains(&v) {
                return true;
            }
            let e = tables::euc_enc().get(v);
            if e >= 0xA1A1 {
                let [hi, lo] = e.to_be_bytes();
                (0xA1..=0xFE).contains(&hi) && (0xA1..=0xFE).contains(&lo)
            } else {
                e != 0 && e < 0x80
            }
        }
    }
}

/// `text` 内で `code` で表現できない文字の個数と先頭位置(`text` 内のバイトオフセット)を調べる。
/// UTF-8・UTF-16・CESU-8・UTF-7 では U+100000 以上の文字のみ検査する。
/// 1 文字が 3 バイト以上のコードページでは検査が無効で常に 0 を返す。
pub fn scan_unmappable(code: CharCode, text: &str) -> Unmappable {
    if let CharCode::CodePage(number) = code {
        return codepage::scan_unmappable(&codepage::resolve(number), text);
    }
    let mut rep = Unmappable::default();
    let bytes = text.as_bytes();
    match code {
        CharCode::Utf8
        | CharCode::Utf16Le
        | CharCode::Utf16Be
        | CharCode::Cesu8
        | CharCode::Utf7 => {
            let mut pos = 0;
            while let Some(rel) = memchr::memchr(0xF4, &bytes[pos..]) {
                let at = pos + rel;
                if let Some(c) = text[at..].chars().next()
                    && c as u32 >= HIGH_PUA_FIRST
                    && !can_encode(code, c)
                {
                    rep.note(at, c);
                }
                pos = at + 1;
            }
        }
        _ => {
            let mut i = 0;
            while i < bytes.len() {
                i += ascii_run_len(&bytes[i..]);
                if i >= bytes.len() {
                    break;
                }
                let Some(c) = text[i..].chars().next() else {
                    break;
                };
                if !can_encode(code, c) {
                    rep.note(i, c);
                }
                i += c.len_utf8();
            }
        }
    }
    rep
}
