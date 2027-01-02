//! SJIS・EUC-JP の変換テーブル。`encoding_rs` から初回使用時に 1 度だけ生成する。
//!
//! 1 文字ずつ `encoding_rs` を呼ぶと 100MB 規模では遅いため、2 バイト文字のデコードテーブルと
//! BMP 文字からのエンコードテーブルをフラットな配列で保持する。ラウンドトリップしない符号はここで検出する。
//!
//! テーブルは必要になったものだけ遅延生成する(UTF-8 ファイルでは何も生成しない)。
//!
//! | テーブル | 大きさ | 生成タイミング |
//! |---|---|---|
//! | SJIS デコード(`SjisDec::dec`) | 23,436 × 2 = 46,872 バイト | SJIS を読むとき、ラウンドトリップしない符号の文字を調べるとき |
//! | SJIS ラウンドトリップ不可符号の本来の文字(`orig`) | 約 400 × 4 バイト | 上と同じ |
//! | SJIS エンコード(`EncTable`) | 65,536 × 2 = 131,072 バイト | SJIS で保存・検査するとき |
//! | EUC デコード(`EucDec::dec`) | 94 × 94 × 2 = 17,672 バイト | EUC・JIS を読むとき |
//! | EUC エンコード(`EncTable`) | 131,072 バイト | EUC・JIS で保存・検査するとき |
//!
//! 自動判定ではテーブルを生成しない(`encoding_rs` のデコーダーで直接検査する)。

use std::sync::OnceLock;

use encoding_rs::{DecoderResult, EUC_JP, EncoderResult, Encoding, SHIFT_JIS};

/// 補助私用領域 B の先頭。SJIS でラウンドトリップしない符号は U+100000 + 符号に置く。
pub(crate) const SPECIAL_BASE: u32 = 0x10_0000;

/// SJIS の外字 F040〜F9FC に対応する私用領域(U+E000〜U+E757)。
pub(crate) const GAIJI_FIRST: u32 = 0xE000;
pub(crate) const GAIJI_LAST: u32 = 0xE757;

const SJIS_LEAD_FIRST: u8 = 0x81;
const SJIS_LEAD_LAST: u8 = 0xFC;
const SJIS_TRAIL_COUNT: usize = 0xBD; // 0x40..=0xFC

/// `SjisDec::dec` でラウンドトリップしない符号(U+100000 + 符号)を表すセンチネル。
const DEC_SPECIAL: u16 = 0xFFFF;

/// SJIS の先頭バイトか(81〜9F、E0〜FC)。
#[inline]
pub(crate) fn is_sjis_lead(b: u8) -> bool {
    (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b)
}

/// SJIS の2バイト目か(40〜FC、7F を除く)。
#[inline]
pub(crate) fn is_sjis_trail(b: u8) -> bool {
    (0x40..=0xFC).contains(&b) && b != 0x7F
}

/// SJIS の2バイトの組の通し番号(0 〜 23,435)。先頭は 81〜FC、2バイト目は 40〜FC。
#[inline]
pub(crate) fn sjis_index(lead: u8, trail: u8) -> usize {
    (lead - SJIS_LEAD_FIRST) as usize * SJIS_TRAIL_COUNT + (trail - 0x40) as usize
}

pub(crate) const SJIS_PAIR_COUNT: usize =
    (SJIS_LEAD_LAST - SJIS_LEAD_FIRST + 1) as usize * SJIS_TRAIL_COUNT;

/// EUC の2バイトの組の通し番号(0 〜 8,835)。
#[inline]
pub(crate) fn euc_index(lead: u8, trail: u8) -> usize {
    (lead - 0xA1) as usize * 94 + (trail - 0xA1) as usize
}

pub(crate) const EUC_PAIR_COUNT: usize = 94 * 94;

/// BMP 文字から 1〜2 バイト符号へのエンコードテーブル。0 は表現不可。
///
/// エンコード後に再デコードして元の文字へ戻る(ラウンドトリップ可能な)もののみ登録する
/// (U+00A5→5C のように別文字になるものは除外)。
pub(crate) struct EncTable {
    map: Vec<u16>,
}

impl EncTable {
    /// 符号(1 バイトは 0x00xx、2 バイトは 0xhhll)を返す。未登録なら 0。
    #[inline]
    pub(crate) fn get(&self, c: u32) -> u16 {
        self.map.get(c as usize).copied().unwrap_or(0)
    }
}

fn decode_pair(enc: &'static Encoding, bytes: &[u8]) -> Option<char> {
    let mut dec = enc.new_decoder_without_bom_handling();
    let mut buf = [0u16; 4];
    let (res, _read, written) = dec.decode_to_utf16_without_replacement(bytes, &mut buf, true);
    if res != DecoderResult::InputEmpty {
        return None;
    }
    let mut it = char::decode_utf16(buf[..written].iter().copied());
    let c = it.next()?.ok()?;
    if it.next().is_some() || c == '\u{FFFD}' {
        return None;
    }
    Some(c)
}

fn encode_char(enc: &'static Encoding, c: char) -> Option<([u8; 4], usize)> {
    let mut e = enc.new_encoder();
    let mut u = [0u16; 2];
    let src = c.encode_utf16(&mut u);
    let mut out = [0u8; 4];
    let (res, _read, written) = e.encode_from_utf16_without_replacement(src, &mut out, true);
    if res == EncoderResult::InputEmpty {
        Some((out, written))
    } else {
        None
    }
}

/// `enc` の BMP 文字エンコードテーブルを生成する。ラウンドトリップ可能なもののみ採用する。
/// 1 バイト符号は半角カナ(A1〜DF)のみとなる(5C・7E は ¥・‾ ではなく \・~ に戻るため除外)。
fn build_enc_table(enc: &'static Encoding) -> EncTable {
    let mut map = vec![0u16; 0x1_0000];
    let mut e = enc.new_encoder();
    let mut out = [0u8; 4];
    let mut u = [0u16; 1];
    for cp in 0x80u32..=0xFFFF {
        let Some(c) = char::from_u32(cp) else {
            continue; // サロゲート
        };
        u[0] = cp as u16;
        let (res, _read, written) = e.encode_from_utf16_without_replacement(&u, &mut out, true);
        if res != EncoderResult::InputEmpty || !(1..=2).contains(&written) {
            continue;
        }
        if decode_pair(enc, &out[..written]) != Some(c) {
            continue; // 読み直すと別の文字になる
        }
        map[cp as usize] = if written == 1 {
            u16::from(out[0])
        } else {
            u16::from_be_bytes([out[0], out[1]])
        };
    }
    EncTable { map }
}

/// SJIS の2バイトの組の読み方。
enum SjisPair {
    /// 未定義の符号。
    None,
    /// 普通に往復する文字(外字 U+E000〜U+E757 を含む)。
    Plain(char),
    /// ラウンドトリップしない符号。値は本来の文字。
    Special(char),
}

fn sjis_pair(lead: u8, trail: u8) -> SjisPair {
    if (0xF0..=0xF9).contains(&lead) {
        // 外字(F040〜F9FC)。1行188字
        let n = u32::from(lead - 0xF0) * 188
            + if trail < 0x7F {
                u32::from(trail - 0x40)
            } else {
                u32::from(trail - 0x41)
            };
        return match char::from_u32(GAIJI_FIRST + n) {
            Some(c) => SjisPair::Plain(c),
            None => SjisPair::None,
        };
    }
    let Some(c) = decode_pair(SHIFT_JIS, &[lead, trail]) else {
        return SjisPair::None;
    };
    match encode_char(SHIFT_JIS, c) {
        Some((b, 2)) if b[0] == lead && b[1] == trail => SjisPair::Plain(c),
        _ => SjisPair::Special(c),
    }
}

/// EUC-JP の 2 バイト符号をデコードする。ラウンドトリップしない組は None(退避する)。
fn euc_pair(lead: u8, trail: u8) -> Option<char> {
    let c = decode_pair(EUC_JP, &[lead, trail])?;
    match encode_char(EUC_JP, c) {
        Some((b, 2)) if b[0] == lead && b[1] == trail => Some(c),
        _ => None,
    }
}

pub(crate) struct SjisDec {
    /// 2バイト文字 → 文字(0 は無効、`DEC_SPECIAL` は U+100000 + 符号)。BMP の文字だけなので u16。
    dec: Vec<u16>,
    /// ラウンドトリップしない符号と本来の文字(符号昇順、二分探索用)。
    orig: Vec<(u16, u16)>,
}

pub(crate) struct EucDec {
    /// 2 バイト文字(A1A1〜FEFE)→ 文字(0 は無効。ラウンドトリップしない組も含む)。
    dec: Vec<u16>,
}

fn build_sjis_dec() -> SjisDec {
    let mut dec = vec![0u16; SJIS_PAIR_COUNT];
    let mut orig = Vec::new();
    for lead in SJIS_LEAD_FIRST..=SJIS_LEAD_LAST {
        if !is_sjis_lead(lead) {
            continue;
        }
        for trail in 0x40u8..=0xFC {
            if !is_sjis_trail(trail) {
                continue;
            }
            let idx = sjis_index(lead, trail);
            match sjis_pair(lead, trail) {
                SjisPair::None => {}
                SjisPair::Plain(c) => {
                    if let Ok(v) = u16::try_from(c as u32) {
                        dec[idx] = v;
                    }
                }
                SjisPair::Special(c) => {
                    if let Ok(v) = u16::try_from(c as u32) {
                        dec[idx] = DEC_SPECIAL;
                        orig.push((u16::from_be_bytes([lead, trail]), v));
                    }
                }
            }
        }
    }
    SjisDec { dec, orig }
}

fn build_euc_dec() -> EucDec {
    let mut dec = vec![0u16; EUC_PAIR_COUNT];
    for lead in 0xA1u8..=0xFE {
        for trail in 0xA1u8..=0xFE {
            if let Some(c) = euc_pair(lead, trail)
                && let Ok(v) = u16::try_from(c as u32)
            {
                dec[euc_index(lead, trail)] = v;
            }
        }
    }
    EucDec { dec }
}

fn sjis_dec_cell() -> &'static OnceLock<SjisDec> {
    static T: OnceLock<SjisDec> = OnceLock::new();
    &T
}

pub(crate) fn sjis_dec() -> &'static SjisDec {
    sjis_dec_cell().get_or_init(build_sjis_dec)
}

fn euc_dec_cell() -> &'static OnceLock<EucDec> {
    static T: OnceLock<EucDec> = OnceLock::new();
    &T
}

pub(crate) fn euc_dec() -> &'static EucDec {
    euc_dec_cell().get_or_init(build_euc_dec)
}

fn sjis_enc_cell() -> &'static OnceLock<EncTable> {
    static T: OnceLock<EncTable> = OnceLock::new();
    &T
}

pub(crate) fn sjis_enc() -> &'static EncTable {
    sjis_enc_cell().get_or_init(|| build_enc_table(SHIFT_JIS))
}

fn euc_enc_cell() -> &'static OnceLock<EncTable> {
    static T: OnceLock<EncTable> = OnceLock::new();
    &T
}

pub(crate) fn euc_enc() -> &'static EncTable {
    euc_enc_cell().get_or_init(|| build_enc_table(EUC_JP))
}

impl SjisDec {
    /// 2 バイト文字をデコードする。未定義なら None、ラウンドトリップしない符号は U+100000 + 符号を返す。
    #[inline]
    pub(crate) fn decode(&self, lead: u8, trail: u8) -> Option<char> {
        match self.dec[sjis_index(lead, trail)] {
            0 => None,
            DEC_SPECIAL => {
                char::from_u32(SPECIAL_BASE + u32::from(u16::from_be_bytes([lead, trail])))
            }
            v => char::from_u32(u32::from(v)),
        }
    }

    /// ラウンドトリップしない SJIS 符号文字(U+100000 + 符号)から符号と本来の文字を返す。
    pub(crate) fn special(&self, c: char) -> Option<(u16, char)> {
        let v = c as u32;
        if !(SPECIAL_BASE + 0x8000..SPECIAL_BASE + 0x1_0000).contains(&v) {
            return None;
        }
        let code = (v - SPECIAL_BASE) as u16;
        let [lead, trail] = code.to_be_bytes();
        if !is_sjis_lead(lead) || !is_sjis_trail(trail) {
            return None;
        }
        if self.dec[sjis_index(lead, trail)] != DEC_SPECIAL {
            return None;
        }
        let i = self.orig.binary_search_by_key(&code, |&(k, _)| k).ok()?;
        Some((code, char::from_u32(u32::from(self.orig[i].1))?))
    }
}

impl EucDec {
    #[inline]
    pub(crate) fn decode(&self, lead: u8, trail: u8) -> Option<char> {
        match self.dec[euc_index(lead, trail)] {
            0 => None,
            v => char::from_u32(u32::from(v)),
        }
    }
}

/// U+E000〜U+E757 を SJIS の外字 F040〜F9FC に戻す。
pub(crate) fn gaiji_to_sjis(c: u32) -> Option<[u8; 2]> {
    if !(GAIJI_FIRST..=GAIJI_LAST).contains(&c) {
        return None;
    }
    let n = c - GAIJI_FIRST;
    let lead = 0xF0 + (n / 188) as u8;
    let r = (n % 188) as u8;
    let trail = if r < 0x3F { 0x40 + r } else { 0x41 + r };
    Some([lead, trail])
}

#[cfg(test)]
#[path = "../../../test/encoding/unit/tables/tests.rs"]
mod tests;
