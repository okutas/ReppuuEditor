//! HTML(大小区別なし): `<h1>`〜`<h6>` のテキストを、見出し番号の階層で見出し化する。
//! 見出しは複数行にまたがってよい。開始タグ以降に読むのは `READ_MAX_BYTES` まで

use super::util::LevelPath;
use super::{Method, Sink};

/// 開始タグ以降に読み込むバイト数の上限
const READ_MAX_BYTES: usize = 2048;
/// 文字参照の `&` から `;` までの長さの上限
const ENTITY_MAX_CHARS: usize = 10;
/// 名前付き文字参照
const NAMED_ENTITIES: [(&str, char); 6] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("nbsp", ' '),
    ("apos", '\''),
];

enum State {
    /// 見出しの外
    Text,
    /// 開始タグ内(`>` 待ち)
    Open {
        level: usize,
        line: usize,
        read: usize,
    },
    /// 見出し本文内(閉じタグ待ち)
    Content {
        level: usize,
        line: usize,
        buf: Vec<u8>,
    },
}

pub(super) struct Html {
    state: State,
    path: LevelPath,
}

impl Default for Html {
    fn default() -> Self {
        Html {
            state: State::Text,
            path: LevelPath::default(),
        }
    }
}

/// `<h1`〜`<h6` の開始タグならそのレベル番号
fn open_level(m: &[u8], at: usize) -> Option<usize> {
    let tag = m.get(at..at + 3)?;
    if tag[0] != b'<' || !tag[1].eq_ignore_ascii_case(&b'h') || !(b'1'..=b'6').contains(&tag[2]) {
        return None;
    }
    // `<hr>` のような別タグでないことを確認する
    if m.get(at + 3).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    Some(usize::from(tag[2] - b'0'))
}

/// `at` が `</h数字>`(`>` 前に空白可)の開始なら、その終端の次の位置
fn close_end(m: &[u8], at: usize, level: usize) -> Option<usize> {
    let tag = m.get(at..at + 4)?;
    if tag[0] != b'<'
        || tag[1] != b'/'
        || !tag[2].eq_ignore_ascii_case(&b'h')
        || usize::from(tag[3].wrapping_sub(b'0')) != level
    {
        return None;
    }
    let mut i = at + 4;
    while m.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    (m.get(i) == Some(&b'>')).then_some(i + 1)
}

/// 文字参照を文字にデコードする(`&` の次から `;` の手前までの `name`)
fn entity_char(name: &str) -> Option<char> {
    if let Some(digits) = name.strip_prefix('#') {
        let code = match digits.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => digits.parse().ok()?,
        };
        return char::from_u32(code);
    }
    NAMED_ENTITIES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, c)| c)
}

/// 見出し中身からタグ除去・文字参照デコード・連続空白の単一スペース化とトリムを行った文字列
fn plain_text(content: &[u8]) -> String {
    let text = String::from_utf8_lossy(content);
    let mut stripped = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => stripped.push(c),
            _ => {}
        }
    }
    let mut out = String::with_capacity(stripped.len());
    let mut rest = stripped.as_str();
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let decoded = after
            .char_indices()
            .take(ENTITY_MAX_CHARS + 1)
            .find(|&(_, c)| c == ';')
            .and_then(|(end, _)| entity_char(&after[..end]).map(|c| (c, end)));
        if let Some((c, end)) = decoded {
            out.push(c);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Html {
    fn finish_heading(&mut self, level: usize, line: usize, buf: &[u8], sink: &mut Sink) {
        let text = plain_text(buf);
        if !text.is_empty() {
            let depth = self.path.place(level);
            sink.push(line, depth, &text);
        }
    }
}

impl Method for Html {
    fn piece(&mut self, line: usize, _head: bool, _raw: &str, m: &[u8], sink: &mut Sink) {
        let mut i = 0;
        while i < m.len() {
            match &mut self.state {
                State::Text => match m[i..].iter().position(|&b| b == b'<') {
                    Some(p) => {
                        let at = i + p;
                        match open_level(m, at) {
                            Some(level) => {
                                self.state = State::Open {
                                    level,
                                    line,
                                    read: 0,
                                };
                                i = at + 3;
                            }
                            None => i = at + 1,
                        }
                    }
                    None => return,
                },
                State::Open { level, line, read } => {
                    if let Some(p) = m[i..].iter().position(|&b| b == b'>') {
                        self.state = State::Content {
                            level: *level,
                            line: *line,
                            buf: Vec::new(),
                        };
                        i += p + 1;
                    } else {
                        *read += m.len() - i;
                        if *read > READ_MAX_BYTES {
                            self.state = State::Text;
                        }
                        return;
                    }
                }
                State::Content { level, line, buf } => {
                    let level = *level;
                    // 閉じタグを探す(見つからなければこのチャンクの残りをバッファに蓄積)
                    let mut at = i;
                    let found = loop {
                        match m[at..].iter().position(|&b| b == b'<') {
                            Some(p) => {
                                if let Some(end) = close_end(m, at + p, level) {
                                    break Some((at + p, end));
                                }
                                at += p + 1;
                            }
                            None => break None,
                        }
                    };
                    if let Some((tag_at, end)) = found {
                        buf.extend_from_slice(&m[i..tag_at]);
                        let heading_line = *line;
                        let content = std::mem::take(buf);
                        self.state = State::Text;
                        if content.len() <= READ_MAX_BYTES {
                            self.finish_heading(level, heading_line, &content, sink);
                        }
                        i = end;
                    } else {
                        buf.extend_from_slice(&m[i..]);
                        if buf.len() > READ_MAX_BYTES {
                            self.state = State::Text;
                        }
                        return;
                    }
                }
            }
        }
    }

    fn end_line(&mut self, _sink: &mut Sink) {
        // 複数行見出しの改行は空白として扱う
        if let State::Content { buf, .. } = &mut self.state {
            buf.push(b' ');
        }
    }
}
