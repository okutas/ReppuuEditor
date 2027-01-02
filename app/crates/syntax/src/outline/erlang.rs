//! Erlang: 行の 1 桁目から始まる関数節を「名前/アリティ(引数数)」のフラット一覧にする。
//! コメントと文字列の判定は内部で行う(引数数のカウントにのみ必要なため)

use super::{Method, Sink};

/// 節の解析完了までに見る最大行数(節の開始行を含む)
const LINES_MAX: usize = 100;
/// 引用符で囲んだアトムと文字列の引用符
const QUOTE_ATOM: u8 = b'\'';
const QUOTE_STRING: u8 = b'"';
const ESCAPE: u8 = b'\\';
const COMMENT: u8 = b'%';
const CHAR_MARK: u8 = b'$';
const COMMA: u8 = b',';
const BINARY_OPEN: u8 = b'<';
const BINARY_CLOSE: u8 = b'>';
/// 引数リストの丸括弧と、ネスト深さに数えるその他の括弧
const PAREN_OPEN: u8 = b'(';
const PAREN_CLOSE: u8 = b')';
const OPENERS: &[u8] = b"([{";
const CLOSERS: &[u8] = b"]}";

/// 字句解析の状態
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lex {
    /// 通常コード
    Code,
    /// 引用符内(引用符文字を保持)
    Quoted(u8),
    /// 引用符内の `\` 直後の 1 文字
    QuotedEscape(u8),
    /// `$` の直後の文字(`\` ならさらに次の 1 文字もスキップ)
    CharMark,
    /// スキップする 1 文字
    SkipOne,
    /// コメント(行末まで)
    Comment,
}

/// 引数数をカウント中の関数節
struct Pending {
    line: usize,
    name: String,
    lex: Lex,
    /// 括弧の深さ(外側の `(` 内が 1)
    depth: usize,
    /// 深さ 1 の `,` の数
    commas: usize,
    /// 括弧内に空白・コメント以外のトークンがあったか
    content: bool,
    /// 処理済み行数
    lines_done: usize,
}

impl Pending {
    /// `bytes` の `from` 以降を走査し、対応する `)` に到達したら引数数を返す
    fn feed(&mut self, bytes: &[u8], from: usize) -> Option<usize> {
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            i += 1;
            match self.lex {
                Lex::Comment => return None,
                Lex::Quoted(q) => {
                    if b == ESCAPE {
                        self.lex = Lex::QuotedEscape(q);
                    } else if b == q {
                        self.lex = Lex::Code;
                    }
                }
                Lex::QuotedEscape(q) => self.lex = Lex::Quoted(q),
                Lex::CharMark => {
                    self.lex = if b == ESCAPE { Lex::SkipOne } else { Lex::Code };
                }
                Lex::SkipOne => self.lex = Lex::Code,
                Lex::Code => {
                    if b == PAREN_CLOSE && self.depth == 1 {
                        return Some(if self.content { self.commas + 1 } else { 0 });
                    }
                    if b == COMMENT {
                        self.lex = Lex::Comment;
                        return None;
                    }
                    if b.is_ascii_whitespace() {
                        continue;
                    }
                    self.content = true;
                    if b == QUOTE_ATOM || b == QUOTE_STRING {
                        self.lex = Lex::Quoted(b);
                    } else if b == CHAR_MARK {
                        self.lex = Lex::CharMark;
                    } else if b == COMMA && self.depth == 1 {
                        self.commas += 1;
                    } else if b == BINARY_OPEN && bytes.get(i) == Some(&BINARY_OPEN) {
                        self.depth += 1;
                        i += 1;
                    } else if b == BINARY_CLOSE && bytes.get(i) == Some(&BINARY_CLOSE) {
                        i += 1;
                        self.close();
                    } else if OPENERS.contains(&b) {
                        self.depth += 1;
                    } else if b == PAREN_CLOSE || CLOSERS.contains(&b) {
                        self.close();
                    }
                }
            }
        }
        None
    }

    /// 閉じ括弧 1 個分だけ深さを減らす(外側の `(` より浅くはしない)
    fn close(&mut self) {
        if self.depth > 1 {
            self.depth -= 1;
        }
    }
}

#[derive(Default)]
pub(super) struct Erlang {
    pending: Option<Pending>,
    /// 直前に出力した項目の名前と引数数
    last: Option<(String, usize)>,
}

/// 行頭アトムの終端位置(次のインデックス)。アトムでなければ None
fn atom_end(b: &[u8]) -> Option<usize> {
    match b.first()? {
        &QUOTE_ATOM => {
            let mut i = 1;
            while i < b.len() {
                match b[i] {
                    ESCAPE => i += 2,
                    QUOTE_ATOM => return Some(i + 1),
                    _ => i += 1,
                }
            }
            None
        }
        c if c.is_ascii_lowercase() => {
            let n = b
                .iter()
                .take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'@')
                .count();
            Some(n)
        }
        _ => None,
    }
}

impl Erlang {
    /// 引数数が確定した節を、直前の項目と異なる場合のみ出力する
    fn emit(&mut self, line: usize, name: String, arity: usize, sink: &mut Sink) {
        let key = (name, arity);
        if self.last.as_ref() == Some(&key) {
            return;
        }
        sink.push(line, 0, &format!("{}/{}", key.0, key.1));
        self.last = Some(key);
    }
}

impl Method for Erlang {
    fn piece(&mut self, line: usize, head: bool, raw: &str, _masked: &[u8], sink: &mut Sink) {
        let bytes = raw.as_bytes();
        // カウント途中の節がある間は、次行の先頭を新規節とみなさず継続走査する
        if let Some(p) = &mut self.pending {
            if let Some(arity) = p.feed(bytes, 0) {
                let (start, name) = (p.line, std::mem::take(&mut p.name));
                self.pending = None;
                self.emit(start, name, arity, sink);
            }
            return;
        }
        if !head {
            return;
        }
        let Some(end) = atom_end(bytes) else {
            return;
        };
        if bytes.get(end) != Some(&PAREN_OPEN) {
            return;
        }
        let mut pending = Pending {
            line,
            name: raw[..end].to_string(),
            lex: Lex::Code,
            depth: 1,
            commas: 0,
            content: false,
            lines_done: 0,
        };
        match pending.feed(bytes, end + 1) {
            Some(arity) => self.emit(line, pending.name, arity, sink),
            None => self.pending = Some(pending),
        }
    }

    fn end_line(&mut self, _sink: &mut Sink) {
        if let Some(p) = &mut self.pending {
            // 文字列とコメントは行末で閉じる
            p.lex = Lex::Code;
            p.lines_done += 1;
            if p.lines_done >= LINES_MAX {
                self.pending = None;
            }
        }
    }
}
