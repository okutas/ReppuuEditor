//! 置換後文字列の解析と展開。
//!
//! 1 回だけ解析して再利用する。グループの文字列は読み替え前の本文（本文位置）から取得するため、
//! ラウンドトリップしない SJIS の符号を表す文字も本来の文字へ変換されずに保持される。
//!
//! 正規表現時に展開される記法:
//! `$0` `$&`（全体）、`$1`〜`$9`（1 桁のみ。`$10` は `$1` と `0`）、`${名前}` `${10}`、
//! `\1`〜`\9`、`\t`、`\n`（入力改行コード）、`\\`、`$$`。
//! 存在しないグループは空文字列になる。それ以外の `\` や `$` の列（`\x`、`\$`、`}` の無い `${`、`$` の後ろが記号 など）は
//! 展開せずそのまま残す（`\` の次の文字までを 1 組として扱うため、`\$1` は `\$1` のまま）。
//!
//! 正規表現でないときは何も展開しない（`\n` は `\` と `n` のまま）。
//! どちらの場合も、実改行（CRLF・LF・CR。`Unicode` モード時は NEL・LS・PS も）は、指定された入力改行コードへ統一する。

use reppuu_core::{EolKind, EolMode, TextBuffer, eol_len_at_with};

use crate::matcher::Matcher;
use crate::scan::{Match, copy_range};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Lit(String),
    Group(usize),
    Named(String),
    /// 入力改行コード
    Eol,
}

/// 解析済みの置換後文字列
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replacement {
    parts: Vec<Part>,
}

impl Replacement {
    pub fn parse(s: &str, regex: bool) -> Self {
        Self::parse_with(s, regex, EolMode::Ascii)
    }

    /// `parse` に改行判定モードの指定を追加した版（`Unicode` なら、置換後文字列中の NEL・LS・PS も入力改行コードへ変換する）
    pub fn parse_with(s: &str, regex: bool, mode: EolMode) -> Self {
        let b = s.as_bytes();
        let mut parts = Vec::new();
        let mut lit = String::new();
        let flush = |lit: &mut String, parts: &mut Vec<Part>| {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(lit)));
            }
        };
        let mut i = 0;
        while i < s.len() {
            let Some(c) = s[i..].chars().next() else {
                break;
            };
            // 実改行（CRLF・LF・CR、`Unicode` なら NEL・LS・PS も）は入力改行コードへ変換する
            let eol_len = eol_len_at_with(b, i, mode);
            if eol_len > 0 {
                flush(&mut lit, &mut parts);
                parts.push(Part::Eol);
                i += eol_len;
                continue;
            }
            match c {
                '$' if regex => {
                    match b.get(i + 1) {
                        Some(b'$') => {
                            lit.push('$');
                            i += 2;
                            continue;
                        }
                        Some(b'&') | Some(b'0') => {
                            flush(&mut lit, &mut parts);
                            parts.push(Part::Group(0));
                            i += 2;
                            continue;
                        }
                        Some(&d @ b'1'..=b'9') => {
                            flush(&mut lit, &mut parts);
                            parts.push(Part::Group((d - b'0') as usize));
                            i += 2;
                            continue;
                        }
                        Some(b'{') => {
                            if let Some(close) = s[i + 2..].find('}') {
                                let name = &s[i + 2..i + 2 + close];
                                if !name.is_empty() {
                                    flush(&mut lit, &mut parts);
                                    let part = match name.parse::<usize>() {
                                        Ok(n) if name.bytes().all(|x| x.is_ascii_digit()) => {
                                            Part::Group(n)
                                        }
                                        _ => Part::Named(name.to_string()),
                                    };
                                    parts.push(part);
                                    i += 3 + close;
                                    continue;
                                }
                            }
                        }
                        _ => {}
                    }
                    // 展開できない並びはそのままリテラルとして残す
                }
                '\\' if regex => {
                    match b.get(i + 1) {
                        Some(&d @ b'1'..=b'9') => {
                            flush(&mut lit, &mut parts);
                            parts.push(Part::Group((d - b'0') as usize));
                            i += 2;
                            continue;
                        }
                        Some(b't') => {
                            lit.push('\t');
                            i += 2;
                            continue;
                        }
                        Some(b'n') => {
                            flush(&mut lit, &mut parts);
                            parts.push(Part::Eol);
                            i += 2;
                            continue;
                        }
                        Some(b'\\') => {
                            lit.push('\\');
                            i += 2;
                            continue;
                        }
                        Some(_) => {
                            // 展開しない並びは、次の文字までを 1 組としてそのまま残す
                            if let Some(n) = s[i + 1..].chars().next() {
                                lit.push('\\');
                                lit.push(n);
                                i += 1 + n.len_utf8();
                                continue;
                            }
                        }
                        None => {}
                    }
                }
                _ => {}
            }
            lit.push(c);
            i += c.len_utf8();
        }
        flush(&mut lit, &mut parts);
        Self { parts }
    }

    /// キャプチャグループ（`$1` など）を参照するか。参照しないなら、照合時にグループ取得は不要
    pub fn uses_groups(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Group(n) if *n > 0) || matches!(p, Part::Named(_)))
    }

    /// 一致 `m` に対する置換後文字列を `out` の末尾に追加する。`eol` は入力改行コード。
    /// グループの文字列は `buf`（読み替え前の本文）から取得する
    pub fn expand(
        &self,
        matcher: &Matcher,
        m: &Match,
        buf: &TextBuffer,
        eol: EolKind,
        out: &mut String,
    ) {
        for part in &self.parts {
            match part {
                Part::Lit(s) => out.push_str(s),
                Part::Eol => out.push_str(eol.as_str()),
                Part::Group(i) => push_group(m, buf, *i, out),
                Part::Named(name) => {
                    if let Some(i) = matcher.group_index(name) {
                        push_group(m, buf, i, out);
                    }
                }
            }
        }
    }
}

/// グループ `i` の本文を追加する（存在しない・一致しなかったグループは空）
fn push_group(m: &Match, buf: &TextBuffer, i: usize, out: &mut String) {
    let r = if i == 0 {
        Some(&m.range)
    } else {
        m.groups.get(i).and_then(|g| g.as_ref())
    };
    if let Some(r) = r {
        copy_range(buf, r.start, r.end, out);
    }
}
