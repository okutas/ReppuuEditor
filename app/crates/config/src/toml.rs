//! TOML サブセットの独自読み書き。
//!
//! 対応構文: `[テーブル]`、`[[テーブル配列]]`、`キー = 値`、`#` コメント。
//! 対応する値: 文字列(基本・リテラル)・整数・小数・真偽値・文字列配列(1 行または複数行)。
//! ネストしたテーブルや日時は非対応(構文エラー行扱い)。
//!
//! ファイルは行配列(`Doc`)として保持する。各行は元の文字列を保持し、更新対象の値範囲だけを差し替えるため、
//! コメント・未知キー・順序・インデントが保存される。

use std::fmt::Write as _;
use std::ops::Range;

/// 改行コード(出力は常に CRLF)
pub(crate) const EOL: &str = "\r\n";
/// 先頭 BOM(読み込み時のみ許容)
const BOM: char = '\u{FEFF}';

/// TOML 値
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// 文字列配列
    List(Vec<String>),
}

/// `キー = 値` 行
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub key: String,
    /// 値のバイト範囲(前後の空白・コメントを含まない)
    pub value_span: Range<usize>,
    /// パースできた場合の値
    pub value: Option<Value>,
    /// 複数行配列の場合に後続する継続行数(継続行自体は `Comment` 行として保持)
    pub continues: usize,
}

/// 行種別
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LineKind {
    Blank,
    Comment,
    /// `[name]`
    Table(String),
    /// `[[name]]`
    TableArray(String),
    Entry(Entry),
    /// 構文エラー行
    Bad,
}

/// 行が属するスコープ
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Scope {
    /// テーブル前(ルート)
    None,
    Table(String),
    Array(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    /// 改行を除いた行文字列
    pub text: String,
    pub kind: LineKind,
    pub scope: Scope,
}

/// パース済みドキュメント全体
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Doc {
    pub lines: Vec<Line>,
}

fn is_blank_char(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_bare_key(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_key_char)
}

/// `[name]`・`[[name]]` の `rest`(開き括弧以降)をパースする
fn parse_header(rest: &str, close: &str, make: fn(String) -> LineKind) -> LineKind {
    let Some(end) = rest.find(close) else {
        return LineKind::Bad;
    };
    let name = rest[..end].trim_matches(is_blank_char);
    let after = rest[end + close.len()..].trim_start_matches(is_blank_char);
    if is_bare_key(name) && (after.is_empty() || after.starts_with('#')) {
        make(name.to_string())
    } else {
        LineKind::Bad
    }
}

/// 基本文字列の内容(引用符の内側)をアンエスケープする
fn unescape(inner: &str) -> Option<String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let decoded = match chars.next()? {
            'b' => '\u{8}',
            't' => '\t',
            'n' => '\n',
            'f' => '\u{C}',
            'r' => '\r',
            '"' => '"',
            '\\' => '\\',
            'u' => hex_char(&mut chars, 4)?,
            'U' => hex_char(&mut chars, 8)?,
            _ => return None,
        };
        out.push(decoded);
    }
    Some(out)
}

fn hex_char(chars: &mut std::str::Chars<'_>, digits: usize) -> Option<char> {
    let mut code = 0u32;
    for _ in 0..digits {
        code = code
            .checked_mul(16)?
            .checked_add(chars.next()?.to_digit(16)?)?;
    }
    char::from_u32(code)
}

/// `s`(引用符開始)先頭の文字列値をパースする。戻り値は `(文字列, 引用符を含む消費バイト長)`
fn parse_string(s: &str) -> Option<(String, usize)> {
    let quote = s.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let body = &s[1..];
    if quote == '\'' {
        let end = body.find('\'')?;
        return Some((body[..end].to_string(), end + 2));
    }
    // 基本文字列: 終端引用符を探す(`\` の次の文字はスキップ)
    let mut escaped = false;
    for (i, c) in body.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some((unescape(&body[..i])?, i + 2));
        }
    }
    None
}

/// `s`(`[` 開始)先頭の文字列配列 `["a", "b"]` をパースする。戻り値は `(配列, `]` までの消費バイト長)`
fn parse_list(s: &str) -> Option<(Vec<String>, usize)> {
    let mut items = Vec::new();
    let mut pos = 1;
    loop {
        pos += s[pos..].len() - s[pos..].trim_start_matches(is_blank_char).len();
        let rest = &s[pos..];
        if rest.starts_with(']') {
            return Some((items, pos + 1));
        }
        let (text, len) = parse_string(rest)?;
        items.push(text);
        pos += len;
        pos += s[pos..].len() - s[pos..].trim_start_matches(is_blank_char).len();
        match s[pos..].chars().next()? {
            ',' => pos += 1,
            ']' => {}
            _ => return None,
        }
    }
}

/// スカラー値(数値・真偽値。引用符・括弧で始まらない値)
fn parse_scalar(s: &str) -> Option<Value> {
    match s {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        _ => {}
    }
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    // 数字と `_`(桁間のみ)
    let valid_digits = |t: &str| {
        !t.is_empty()
            && !t.starts_with('_')
            && !t.ends_with('_')
            && !t.contains("__")
            && t.chars().all(|c| c.is_ascii_digit() || c == '_')
    };
    if valid_digits(digits) {
        return s.replace('_', "").parse::<i64>().ok().map(Value::Int);
    }
    // 小数: 整数部 [. 小数部] [e 指数]。`.` または指数部のどちらかが必須
    let (mantissa, exponent) = match digits.find(['e', 'E']) {
        Some(i) => (&digits[..i], Some(&digits[i + 1..])),
        None => (digits, None),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mantissa, None),
    };
    let exponent_ok =
        exponent.is_none_or(|e| valid_digits(e.strip_prefix(['+', '-']).unwrap_or(e)));
    if (frac_part.is_some() || exponent.is_some())
        && valid_digits(int_part)
        && frac_part.is_none_or(valid_digits)
        && exponent_ok
    {
        let value = s.replace('_', "").parse::<f64>().ok()?;
        return value.is_finite().then_some(Value::Float(value));
    }
    None
}

/// `v`(`=` 後の空白除去済み)から値を読み取る。戻り値は `(消費バイト長, パース結果)`
fn scan_value(v: &str) -> (usize, Option<Value>) {
    let first = v.chars().next();
    let (len, value) = match first {
        Some('"' | '\'') => match parse_string(v) {
            Some((s, len)) => (len, Some(Value::Text(s))),
            None => (v.len(), None),
        },
        Some('[') => match parse_list(v) {
            Some((items, len)) => (len, Some(Value::List(items))),
            None => (v.len(), None),
        },
        _ => {
            let len = v
                .find(|c: char| is_blank_char(c) || c == '#')
                .unwrap_or(v.len());
            (len, parse_scalar(&v[..len]))
        }
    };
    // 値の後ろは空白またはコメントのみ許容
    let after = v[len..].trim_start_matches(is_blank_char);
    if after.is_empty() || after.starts_with('#') {
        (len, value)
    } else {
        // 不正文字が続く場合はコメント手前までを値範囲とする(更新時にまとめて差し替えるため)
        let end = v.find('#').unwrap_or(v.len());
        (v[..end].trim_end_matches(is_blank_char).len(), None)
    }
}

/// 1 行(改行除去済み)の種別を判定する
fn parse_line(raw: &str) -> LineKind {
    let s = raw.trim_start_matches(is_blank_char);
    if s.trim_end_matches(is_blank_char).is_empty() {
        return LineKind::Blank;
    }
    if s.starts_with('#') {
        return LineKind::Comment;
    }
    if let Some(rest) = s.strip_prefix("[[") {
        return parse_header(rest, "]]", LineKind::TableArray);
    }
    if let Some(rest) = s.strip_prefix('[') {
        return parse_header(rest, "]", LineKind::Table);
    }
    // キーは引用符付き文字列、または英数字・`_`・`-` のベアキー
    let (key, key_len) = if s.starts_with(['"', '\'']) {
        match parse_string(s) {
            Some(parsed) => parsed,
            None => return LineKind::Bad,
        }
    } else {
        let len = s.find(|c: char| !is_key_char(c)).unwrap_or(s.len());
        if len == 0 {
            return LineKind::Bad;
        }
        (s[..len].to_string(), len)
    };
    let Some(after_eq) = s[key_len..]
        .trim_start_matches(is_blank_char)
        .strip_prefix('=')
    else {
        return LineKind::Bad;
    };
    let v = after_eq.trim_start_matches(is_blank_char);
    let start = raw.len() - v.len();
    let (len, value) = scan_value(v);
    LineKind::Entry(Entry {
        key,
        value_span: start..start + len,
        value,
        continues: 0,
    })
}

/// 行内の `#` 以降のコメントを除去する(引用符内の `#` は保持)
fn strip_comment(s: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' && q == '"' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '#' => return &s[..i],
                _ => {}
            },
        }
    }
    s
}

/// 複数行にまたがる文字列配列を後続行と結合しながらパースする。`first` は `[` 開始の最初の行の値部分、
/// `rest` はそれ以降の行イテレータ。戻り値は `(配列, 消費した継続行数)`。`]` が無ければ None
fn join_list<'a>(
    first: &str,
    mut rest: impl Iterator<Item = &'a str>,
    limit: usize,
) -> Option<(Vec<String>, usize)> {
    let mut joined = strip_comment(first).trim_end().to_string();
    let mut used = 0;
    while used < limit {
        let piece = rest.next()?;
        used += 1;
        let piece = piece.strip_suffix('\r').unwrap_or(piece);
        let body = strip_comment(piece);
        joined.push(' ');
        joined.push_str(body);
        // 閉じ `]` を含まない行ではパースを試みない(長い配列の繰り返し再解析を避けるため)
        if !body.contains(']') {
            continue;
        }
        if let Some((items, len)) = parse_list(&joined)
            && joined[len..].trim_matches(is_blank_char).is_empty()
        {
            return Some((items, used));
        }
    }
    None
}

/// 1 配列がまたげる最大行数
const LIST_LINES_MAX: usize = 100_000;

impl Doc {
    /// 文字列をパースする。先頭 BOM は除去し、改行は LF・CRLF の両方を許容する
    pub fn parse(text: &str) -> Doc {
        let text = text.strip_prefix(BOM).unwrap_or(text);
        let mut lines = Vec::new();
        let mut scope = Scope::None;
        let mut pieces = text.split('\n').peekable();
        while let Some(piece) = pieces.next() {
            // 末尾改行の直後の空断片は行として扱わない
            if piece.is_empty() && pieces.peek().is_none() {
                break;
            }
            let raw = piece.strip_suffix('\r').unwrap_or(piece);
            let mut kind = parse_line(raw);
            match &kind {
                LineKind::Table(name) => scope = Scope::Table(name.clone()),
                LineKind::TableArray(name) => scope = Scope::Array(name.clone()),
                _ => {}
            }
            // 未終端の配列(`[` 開始)は後続行を結合してパースする
            let mut extra: Vec<&str> = Vec::new();
            if let LineKind::Entry(entry) = &mut kind
                && entry.value.is_none()
                && raw[entry.value_span.start..].starts_with('[')
                && let Some((items, used)) = join_list(
                    &raw[entry.value_span.start..],
                    pieces.clone(),
                    LIST_LINES_MAX,
                )
            {
                entry.value = Some(Value::List(items));
                entry.continues = used;
                for _ in 0..used {
                    if let Some(p) = pieces.next() {
                        extra.push(p.strip_suffix('\r').unwrap_or(p));
                    }
                }
            }
            lines.push(Line {
                text: raw.to_string(),
                kind,
                scope: scope.clone(),
            });
            for p in extra {
                lines.push(Line {
                    text: p.to_string(),
                    kind: LineKind::Comment,
                    scope: scope.clone(),
                });
            }
        }
        Doc { lines }
    }

    /// ドキュメントを出力文字列化する(UTF-8・CRLF・BOM なし)
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.text);
            out.push_str(EOL);
        }
        out
    }

    /// テーブル `table` 内の `key` の最初の行インデックス
    pub fn find_entry(&self, table: &str, key: &str) -> Option<usize> {
        self.lines.iter().position(|l| {
            matches!(&l.kind, LineKind::Entry(e) if e.key == key)
                && matches!(&l.scope, Scope::Table(t) if t == table)
        })
    }

    /// 行 `index` の値部分のみを `rendered` に差し替える(キー・インデント・コメントを維持)
    pub fn replace_value(&mut self, index: usize, rendered: &str) {
        // 複数行配列は継続行ごと 1 行に置換する(継続行内のコメントは破棄される)
        if let LineKind::Entry(entry) = &self.lines[index].kind
            && entry.continues > 0
        {
            let (continues, start) = (entry.continues, entry.value_span.start);
            self.lines.drain(index + 1..index + 1 + continues);
            let line = &mut self.lines[index];
            line.text.truncate(start);
            line.text.push_str(rendered);
            line.kind = parse_line(&line.text);
            return;
        }
        let line = &mut self.lines[index];
        let LineKind::Entry(entry) = &line.kind else {
            return;
        };
        let span = entry.value_span.clone();
        // `key =` の直後で値が空の場合は空白を 1 つ補う
        let gap = if span.is_empty() && line.text[..span.start].ends_with('=') {
            " "
        } else {
            ""
        };
        line.text.replace_range(span, &format!("{gap}{rendered}"));
        line.kind = parse_line(&line.text);
    }

    /// テーブル `table` の末尾(最後の `キー = 値` 行の直後)に `key = rendered` を挿入する。
    /// キーが無ければ見出しの直後、テーブル自体が無ければファイル末尾に空行と見出しを置いて追加する
    pub fn insert_entry(&mut self, table: &str, key: &str, rendered: &str) {
        let in_table = |l: &Line| matches!(&l.scope, Scope::Table(t) if t == table);
        let at = self
            .lines
            .iter()
            .rposition(|l| in_table(l) && matches!(l.kind, LineKind::Entry(_)))
            .or_else(|| {
                self.lines
                    .iter()
                    .rposition(|l| matches!(&l.kind, LineKind::Table(t) if t == table))
            });
        let text = format!("{key} = {rendered}");
        let scope = Scope::Table(table.to_string());
        let entry = Line {
            kind: parse_line(&text),
            text,
            scope: scope.clone(),
        };
        if let Some(i) = at {
            self.lines.insert(i + 1, entry);
        } else {
            if self.lines.last().is_some_and(|l| l.kind != LineKind::Blank) {
                self.lines.push(Line {
                    text: String::new(),
                    kind: LineKind::Blank,
                    scope: self.lines.last().map_or(Scope::None, |l| l.scope.clone()),
                });
            }
            let header = format!("[{table}]");
            self.lines.push(Line {
                kind: parse_line(&header),
                text: header,
                scope,
            });
            self.lines.push(entry);
        }
    }
}

impl Doc {
    /// テーブル配列 `[[name]]` 各ブロックの行範囲(見出し行から次の見出しの手前まで)
    pub(crate) fn array_blocks(&self, name: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut start: Option<usize> = None;
        for (i, line) in self.lines.iter().enumerate() {
            let is_header = matches!(line.kind, LineKind::Table(_) | LineKind::TableArray(_));
            if is_header && let Some(s) = start.take() {
                out.push(s..i);
            }
            if matches!(&line.kind, LineKind::TableArray(n) if n == name) {
                start = Some(i);
            }
        }
        if let Some(s) = start {
            out.push(s..self.lines.len());
        }
        out
    }

    /// 範囲 `block` 内の `key` の最初の行インデックス
    pub(crate) fn block_find(&self, block: &Range<usize>, key: &str) -> Option<usize> {
        block
            .clone()
            .find(|&i| matches!(&self.lines[i].kind, LineKind::Entry(e) if e.key == key))
    }

    /// 範囲 `block` の末尾(最後のエントリ終端の直後)に `key = rendered` を挿入する。
    /// キーが無ければ見出しの直後
    pub(crate) fn block_insert(&mut self, block: &Range<usize>, key: &str, rendered: &str) {
        let last_entry_end = block.clone().rev().find_map(|i| match &self.lines[i].kind {
            LineKind::Entry(e) => Some(i + e.continues),
            _ => None,
        });
        let at = last_entry_end.unwrap_or(block.start);
        let text = format!("{key} = {rendered}");
        let entry = Line {
            kind: parse_line(&text),
            text,
            scope: self.lines[block.start].scope.clone(),
        };
        self.lines.insert(at + 1, entry);
    }

    /// 行 `index` のエントリ(複数行配列なら継続行ごと)を `text`(複数行可)に差し替える。
    /// キー直前のコメント行には触れない
    pub(crate) fn replace_entry(&mut self, index: usize, text: &str) {
        let continues = match &self.lines[index].kind {
            LineKind::Entry(e) => e.continues,
            _ => 0,
        };
        let scope = self.lines[index].scope.clone();
        let new = Self::lines_of(text, &scope);
        self.lines.splice(index..index + 1 + continues, new);
    }

    /// 範囲 `block` の末尾(最後のエントリ終端の直後)に `text` の行群を挿入する。
    /// キーが無ければ見出しの直後
    pub(crate) fn block_insert_text(&mut self, block: &Range<usize>, text: &str) {
        let last_entry_end = block.clone().rev().find_map(|i| match &self.lines[i].kind {
            LineKind::Entry(e) => Some(i + e.continues),
            _ => None,
        });
        let at = last_entry_end.unwrap_or(block.start) + 1;
        let scope = self.lines[block.start].scope.clone();
        let new = Self::lines_of(text, &scope);
        self.lines.splice(at..at, new);
    }

    /// 行 `index` のエントリを削除する(複数行配列なら継続行ごと)
    pub(crate) fn remove_entry(&mut self, index: usize) {
        let continues = match &self.lines[index].kind {
            LineKind::Entry(e) => e.continues,
            _ => 0,
        };
        self.lines.drain(index..index + 1 + continues);
    }

    /// `[[...]]` 1 ブロック(範囲 `block`)を削除する。直前に空行があれば 1 行あわせて削除する
    pub(crate) fn remove_block(&mut self, block: Range<usize>) {
        let start = if block.start > 0 && self.lines[block.start - 1].kind == LineKind::Blank {
            block.start - 1
        } else {
            block.start
        };
        self.lines.drain(start..block.end);
    }

    /// 重複しない 2 範囲の行を入れ替える(間の行はそのまま維持)
    pub(crate) fn swap_blocks(&mut self, a: Range<usize>, b: Range<usize>) {
        let (first, second) = if a.start < b.start { (a, b) } else { (b, a) };
        if first.end > second.start {
            return;
        }
        let mut out: Vec<Line> = Vec::with_capacity(self.lines.len());
        out.extend_from_slice(&self.lines[..first.start]);
        out.extend_from_slice(&self.lines[second.clone()]);
        out.extend_from_slice(&self.lines[first.end..second.start]);
        out.extend_from_slice(&self.lines[first.clone()]);
        out.extend_from_slice(&self.lines[second.end..]);
        self.lines = out;
    }

    /// ファイル末尾に空行と `text` の行群(見出しを含む)を追記する
    pub(crate) fn append_text(&mut self, text: &str) {
        if self.lines.last().is_some_and(|l| l.kind != LineKind::Blank) {
            self.lines.push(Line {
                text: String::new(),
                kind: LineKind::Blank,
                scope: self.lines.last().map_or(Scope::None, |l| l.scope.clone()),
            });
        }
        self.lines.extend(Doc::parse(text).lines);
    }

    /// `text` をパースした全行に `scope` を割り当てて返す(見出しを含まない断片の挿入用)
    fn lines_of(text: &str, scope: &Scope) -> Vec<Line> {
        let mut lines = Doc::parse(text).lines;
        for l in &mut lines {
            l.scope = scope.clone();
        }
        lines
    }
}

/// 文字列を引用符付き基本文字列としてエスケープ出力する
pub(crate) fn render_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 || u32::from(c) == 0x7F => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Value {
    /// 出力用文字列。小数は `.0` を付けて整数と区別する
    pub(crate) fn render(&self) -> String {
        match self {
            Value::Bool(b) => b.to_string(),
            Value::Int(n) => n.to_string(),
            Value::Float(f) => {
                let s = f.to_string();
                if s.contains(['.', 'e', 'E']) {
                    s
                } else {
                    format!("{s}.0")
                }
            }
            Value::Text(s) => render_string(s),
            Value::List(items) => {
                let parts: Vec<String> = items.iter().map(|s| render_string(s)).collect();
                format!("[{}]", parts.join(", "))
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../test/config/unit/toml/tests.rs"]
mod tests;
