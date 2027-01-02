//! Base64 と uuencode の復号(文字列からバイト列へ)。

/// 復号できなかった理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmorError {
    /// 使えない文字がある。
    BadChar,
    /// 長さが不正(Base64 の 4 文字ブロックが欠損、uuencode の行長不一致)。
    BadLength,
    /// uuencode の `begin` 行がない。
    NoBegin,
    /// uuencode の `end` 行がない。
    NoEnd,
}

fn base64_value(c: char) -> Option<u32> {
    match c {
        'A'..='Z' => Some(c as u32 - 'A' as u32),
        'a'..='z' => Some(c as u32 - 'a' as u32 + 26),
        '0'..='9' => Some(c as u32 - '0' as u32 + 52),
        '+' => Some(62),
        '/' => Some(63),
        _ => None,
    }
}

/// Base64 文字列を復号する。空白・タブ・改行は無視し、末尾の `=` は省略可。
pub fn decode_base64(text: &str) -> Result<Vec<u8>, ArmorError> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut bits: u32 = 0;
    let mut nbits = 0;
    let mut digits = 0usize;
    let mut pad = 0usize;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            continue;
        }
        if c == '=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            // `=` のあとに文字が続く
            return Err(ArmorError::BadChar);
        }
        let v = base64_value(c).ok_or(ArmorError::BadChar)?;
        bits = (bits << 6) | v;
        nbits += 6;
        digits += 1;
        if nbits >= 8 {
            nbits -= 8;
            out.push((bits >> nbits) as u8);
            bits &= (1 << nbits) - 1;
        }
    }
    // 末尾のブロックは 2 文字(1 バイト)または 3 文字(2 バイト)。1 文字のみは不正
    let rest = digits % 4;
    if rest == 1 || pad > 2 || (pad > 0 && !(digits + pad).is_multiple_of(4)) {
        return Err(ArmorError::BadLength);
    }
    Ok(out)
}

/// uuencode の復号結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uudecoded {
    /// `begin` 行に含まれるファイル名。
    pub name: String,
    pub bytes: Vec<u8>,
}

fn uu_value(c: char) -> Option<u8> {
    let v = c as u32;
    // 空白(0x20)から `_`(0x5F)まで。`` ` ``(0x60)は 0 の別の書き方
    if (0x20..=0x60).contains(&v) {
        Some(((v - 0x20) & 0x3F) as u8)
    } else {
        None
    }
}

/// uuencode 文字列を復号する。`begin` 行から `end` 行までを読み、長さ 0 の行でデータを終了する。
/// 行末の空白が削られていても復号可能。
pub fn decode_uu(text: &str) -> Result<Uudecoded, ArmorError> {
    let mut lines = text.lines();
    let name = loop {
        let line = lines.next().ok_or(ArmorError::NoBegin)?;
        if let Some(rest) = line.strip_prefix("begin ") {
            // `begin <モード> <名前>`
            let rest = rest.trim_start();
            let name = rest.split_once([' ', '\t']).map_or("", |(_, n)| n.trim());
            break name.to_string();
        }
    };
    let mut bytes = Vec::new();
    let mut data_done = false;
    let mut ended = false;
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line == "end" {
            ended = true;
            break;
        }
        if data_done {
            // データ終了マーク以降は、`end` の前に空行のみ許容する
            if line.trim().is_empty() {
                continue;
            }
            return Err(ArmorError::BadChar);
        }
        if line.is_empty() {
            continue;
        }
        let mut chars = line.chars();
        let first = chars.next().ok_or(ArmorError::BadChar)?;
        let len = uu_value(first).ok_or(ArmorError::BadChar)? as usize;
        if len == 0 {
            data_done = true;
            continue;
        }
        let body: Vec<u8> = chars
            .map(|c| uu_value(c).ok_or(ArmorError::BadChar))
            .collect::<Result<_, _>>()?;
        // 3 バイトあたり 4 文字。削られた行末の空白は 0 で補完する
        let groups = len.div_ceil(3);
        if body.len() > groups * 4 {
            return Err(ArmorError::BadLength);
        }
        let mut padded = body;
        padded.resize(groups * 4, 0);
        let mut line_bytes = Vec::with_capacity(groups * 3);
        for g in padded.as_chunks::<4>().0 {
            line_bytes.push((g[0] << 2) | (g[1] >> 4));
            line_bytes.push((g[1] << 4) | (g[2] >> 2));
            line_bytes.push((g[2] << 6) | g[3]);
        }
        line_bytes.truncate(len);
        bytes.extend_from_slice(&line_bytes);
    }
    if !ended {
        return Err(ArmorError::NoEnd);
    }
    Ok(Uudecoded { name, bytes })
}

#[cfg(test)]
#[path = "../../../test/encoding/unit/armor/tests.rs"]
mod tests;
