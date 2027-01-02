//! キーマクロファイルの読み書き。1 行 = 1 手順で、識別名に続けて空白区切りの文字列 1 つ(文字入力)と
//! `名前=値` の引数を並べる。値は TOML の文字列・整数・真偽値(`toml` の読み書きを利用)。
//! `#` で始まる行と空行は無視する。コマンド名テーブルや引数仕様は持たない(呼び出し側が定義する)。

use std::fmt::Write as _;

use crate::lang::{Id, Lang, language};
use crate::settings;
use crate::toml::{Doc, EOL, LineKind, Value, render_string};

/// パース済み 1 行
#[derive(Clone, Debug, PartialEq)]
pub struct MacroLine {
    /// 識別名
    pub name: String,
    /// 識別名の直後の文字列(文字入力手順の文字列)
    pub text: Option<String>,
    /// 引数(記述順。値は `Value::Text`・`Value::Int`・`Value::Bool` のいずれか)
    pub args: Vec<(String, Value)>,
}

/// 引数名に使用できる文字か
fn key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// 識別名に使用できる文字か
fn name_char(c: char) -> bool {
    key_char(c) || c == '.'
}

/// 値の文字列(TOML 構文)をパースする。文字列・整数・真偽値のみ許可
fn parse_value(text: &str) -> Option<Value> {
    let doc = Doc::parse(&format!("v = {text}"));
    let LineKind::Entry(entry) = &doc.lines.first()?.kind else {
        return None;
    };
    entry
        .value
        .clone()
        .filter(|v| matches!(v, Value::Text(_) | Value::Int(_) | Value::Bool(_)))
}

/// `s`(引用符開始)先頭の引用符付き文字列の長さ(両端の引用符を含む)。未終端なら None
fn quoted_len(s: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some(i + 1);
        }
    }
    None
}

/// キーマクロ 1 行をパースする。構文エラーなら None(空行・`#` 行は呼び出し側が先に除外する)
pub fn parse_macro_line(line: &str) -> Option<MacroLine> {
    let s = line.trim();
    let name_end = s.find(char::is_whitespace).unwrap_or(s.len());
    let name = &s[..name_end];
    if name.is_empty() || !name.chars().all(name_char) {
        return None;
    }
    let mut out = MacroLine {
        name: name.to_string(),
        text: None,
        args: Vec::new(),
    };
    let mut rest = &s[name_end..];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Some(out);
        }
        if rest.starts_with('"') {
            // 文字入力用の文字列は 1 つのみ、引数より前に置く
            let len = quoted_len(rest)?;
            let Value::Text(text) = parse_value(&rest[..len])? else {
                return None;
            };
            if out.text.is_some() || !out.args.is_empty() {
                return None;
            }
            out.text = Some(text);
            rest = &rest[len..];
        } else {
            let eq = rest.find('=')?;
            let key = &rest[..eq];
            if key.is_empty() || !key.chars().all(key_char) {
                return None;
            }
            let after = &rest[eq + 1..];
            let len = if after.starts_with('"') {
                quoted_len(after)?
            } else {
                after.find(char::is_whitespace).unwrap_or(after.len())
            };
            let value = parse_value(&after[..len])?;
            out.args.push((key.to_string(), value));
            rest = &after[len..];
        }
        // 値の後ろは空白か行末でなければならない
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            return None;
        }
    }
}

/// キーマクロファイルをパースする。BOM・LF 改行も許容する。1 始まりの行番号付きで返す。
/// 構文エラー行があればその行番号を Err で返し、全体の読み込みを中断する
pub fn parse_macro_file(text: &str) -> Result<Vec<(usize, MacroLine)>, usize> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut out = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        out.push((i + 1, parse_macro_line(line).ok_or(i + 1)?));
    }
    Ok(out)
}

/// 引数値の文字列表現
fn render_value(value: &Value) -> String {
    match value {
        Value::Text(s) => render_string(s),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.render(),
    }
}

/// 手順 1 行の文字列表現: 識別名、文字列(あれば)、`名前=値` の引数
pub fn render_macro_line(name: &str, text: Option<&str>, args: &[(String, Value)]) -> String {
    let mut out = name.to_string();
    if let Some(text) = text {
        let _ = write!(out, " {}", render_string(text));
    }
    for (key, value) in args {
        let _ = write!(out, " {key}={}", render_value(value));
    }
    out
}

/// キーマクロファイルの出力文字列を生成する(説明言語は現在の UI 言語)。形式は `macro_file_text_in` 参照
pub fn macro_file_text(lines: &[String]) -> String {
    macro_file_text_in(language(), lines)
}

/// キーマクロファイルの出力文字列を生成する。先頭に説明 1 行、続けて手順行。改行は CRLF
pub fn macro_file_text_in(lang: Lang, lines: &[String]) -> String {
    let mut out = String::new();
    settings::push_note(&mut out, lang, Id::NoteMacroHeader);
    for line in lines {
        out.push_str(line);
        out.push_str(EOL);
    }
    out
}
