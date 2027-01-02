//! C 系言語(C/C++・Java)の宣言解析で共有するパーサ基盤。
//!
//! 波括弧の外側(名前空間・クラス本体直下)にある宣言を `;`・`{`・`}` で区切ったヘッダトークン列にまとめ、
//! 言語ごとのルール(`Grammar`)に渡す。丸括弧・角括弧内は 1 トークンに畳み、解析対象外の本体は
//! 波括弧の深さだけを数えてスキップする。

use super::Sink;
use super::util::{ident_end, is_ident, is_space, slice, trimmed_len};

/// 宣言ヘッダに保持するトークン数の上限(超過時はヘッダを破棄して再収集)
const HEAD_MAX_TOKENS: usize = 512;
/// プリプロセッサ行の行継続マーク
const CONTINUE_MARK: u8 = b'\\';
/// プリプロセッサ行の開始文字
const PREPROCESSOR_MARK: u8 = b'#';
/// 演算子の名前に使う記号
const OPERATOR_SYMBOLS: &[u8] = b"+-*/%^&|~!=<>,[]";
const KW_OPERATOR: &str = "operator";
/// アノテーション型を表すキーワード
const KW_INTERFACE: &str = "interface";
/// `@interface` を 1 トークン化した文字列
pub(super) const ANNOTATION_INTERFACE: &str = "@interface";

/// 宣言ヘッダのトークン
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Tok {
    /// 識別子(と出現行番号)
    Id(String, usize),
    /// `::`
    Scope,
    /// `->`
    Arrow,
    /// 文字列・文字リテラル(中身は空白置換済み)
    Str,
    /// `( … )` を畳み込んだトークン
    Paren,
    /// `[ … ]` を畳み込んだトークン
    Bracket,
    /// アノテーション `@名前`
    Annot,
    /// その他の 1 文字記号
    Sym(u8),
}

/// `{` 到達時の言語側の方針
pub(super) enum Brace {
    /// 本体内の宣言を解析する(`}` で `close` が呼ばれる)
    Enter,
    /// 本体をスキップする
    Skip,
    /// enum 定数リストをスキップし、最初の `;` 以降から宣言を解析する(`}` で `close` が呼ばれる)
    Consts,
}

/// 言語ごとの文法ルール
pub(super) trait Grammar {
    /// `{` 到達時に呼ばれる。`head` は直前までの宣言ヘッダ
    fn open(&mut self, head: &[Tok], sink: &mut Sink) -> Brace;

    /// 解析対象本体の `}` 到達時に呼ばれる
    fn close(&mut self);

    /// `;` で宣言が終わった
    fn semi(&mut self, _head: &[Tok], _sink: &mut Sink) {}
}

/// 対象言語による挙動の差異
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Cpp,
    Java,
}

enum Mode {
    /// 宣言を読む
    Decl,
    /// スキップ中の本体の波括弧の深さ
    Skip(usize),
    /// enum 定数リスト内の波括弧の深さ
    Consts(usize),
}

/// 丸括弧・角括弧内のスキップ状態
struct Collapse {
    open: u8,
    close: u8,
    depth: usize,
    /// 括弧内の波括弧の深さ
    braces: usize,
}

pub(super) struct Engine {
    dialect: Dialect,
    mode: Mode,
    collapse: Option<Collapse>,
    head: Vec<Tok>,
    /// 現在の行がプリプロセッサ行か
    in_pp: bool,
    /// プリプロセッサ行が `\` で継続しているか
    ends_continued: bool,
    /// 前行のプリプロセッサ指令が次行へ継続するか
    pp_continues: bool,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b >= 0x80
}

impl Engine {
    pub(super) fn new(dialect: Dialect) -> Engine {
        Engine {
            dialect,
            mode: Mode::Decl,
            collapse: None,
            head: Vec::new(),
            in_pp: false,
            ends_continued: false,
            pp_continues: false,
        }
    }

    /// 1 行を渡し終えた
    pub(super) fn end_line(&mut self) {
        self.pp_continues = self.in_pp && self.ends_continued;
        self.in_pp = false;
        self.ends_continued = false;
    }

    fn push(&mut self, tok: Tok) {
        if self.head.len() >= HEAD_MAX_TOKENS {
            self.head.clear();
        }
        self.head.push(tok);
    }

    /// 行の一部を読む
    pub(super) fn piece<G: Grammar>(
        &mut self,
        grammar: &mut G,
        line: usize,
        head_piece: bool,
        raw: &str,
        m: &[u8],
        sink: &mut Sink,
    ) {
        if self.dialect == Dialect::Cpp {
            if head_piece {
                let first = m.iter().find(|&&b| !is_space(b));
                self.in_pp = self.pp_continues || first == Some(&PREPROCESSOR_MARK);
            }
            if self.in_pp {
                self.ends_continued = trimmed_len(m) > 0 && m[trimmed_len(m) - 1] == CONTINUE_MARK;
                return;
            }
        }
        let n = m.len();
        let mut i = 0;
        while i < n {
            match self.mode {
                Mode::Skip(depth) => {
                    let mut d = depth;
                    let mut done = false;
                    while i < n {
                        let b = m[i];
                        i += 1;
                        if b == b'{' {
                            d += 1;
                        } else if b == b'}' {
                            d -= 1;
                            if d == 0 {
                                done = true;
                                break;
                            }
                        }
                    }
                    if done {
                        self.mode = Mode::Decl;
                        self.head.clear();
                    } else {
                        self.mode = Mode::Skip(d);
                    }
                }
                Mode::Consts(depth) => {
                    let mut d = depth;
                    let mut done = false;
                    while i < n {
                        let b = m[i];
                        i += 1;
                        match b {
                            b'{' => d += 1,
                            b'}' if d == 0 => {
                                grammar.close();
                                done = true;
                                break;
                            }
                            b'}' => d -= 1,
                            b';' if d == 0 => {
                                done = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                    if done {
                        self.mode = Mode::Decl;
                        self.head.clear();
                    } else {
                        self.mode = Mode::Consts(d);
                    }
                }
                Mode::Decl => i = self.decl(grammar, line, raw, m, i, sink),
            }
        }
    }

    /// 宣言解析状態で `i` から 1 トークンを読み進め、次の位置を返す
    fn decl<G: Grammar>(
        &mut self,
        grammar: &mut G,
        line: usize,
        raw: &str,
        m: &[u8],
        i: usize,
        sink: &mut Sink,
    ) -> usize {
        let n = m.len();
        if let Some(c) = self.collapse.take() {
            return self.collapse_to_close(c, m, i);
        }
        let b = m[i];
        if is_space(b) {
            return i + 1;
        }
        if is_ident_start(b) {
            let e = ident_end(m, i);
            return self.ident(raw, m, line, i, e);
        }
        if b.is_ascii_digit() {
            let mut e = i;
            while e < n && (is_ident(m[e]) || m[e] == b'.') {
                e += 1;
            }
            return e;
        }
        match b {
            b'(' | b'[' => {
                let close = if b == b'(' { b')' } else { b']' };
                let c = Collapse {
                    open: b,
                    close,
                    depth: 1,
                    braces: 0,
                };
                self.collapse_to_close(c, m, i + 1)
            }
            b'{' => {
                match grammar.open(&self.head, sink) {
                    Brace::Enter => {}
                    Brace::Skip => self.mode = Mode::Skip(1),
                    Brace::Consts => self.mode = Mode::Consts(0),
                }
                self.head.clear();
                i + 1
            }
            b'}' => {
                grammar.close();
                self.head.clear();
                i + 1
            }
            b';' => {
                grammar.semi(&self.head, sink);
                self.head.clear();
                i + 1
            }
            b':' if m.get(i + 1) == Some(&b':') => {
                self.push(Tok::Scope);
                i + 2
            }
            b'-' if m.get(i + 1) == Some(&b'>') => {
                self.push(Tok::Arrow);
                i + 2
            }
            b'"' | b'\'' => {
                self.push(Tok::Str);
                i + 1
            }
            b'@' if self.dialect == Dialect::Java
                && m.get(i + 1).is_some_and(|&c| is_ident_start(c)) =>
            {
                self.annotation(raw, m, i + 1)
            }
            _ => {
                self.push(Tok::Sym(b));
                i + 1
            }
        }
    }

    /// 識別子を 1 つ読みヘッダに追加する。`e` は識別子の終端
    fn ident(&mut self, raw: &str, m: &[u8], line: usize, s: usize, e: usize) -> usize {
        let word = slice(raw, s, e);
        if self.dialect == Dialect::Cpp && word == KW_OPERATOR {
            let (name, end) = operator_name(raw, m, e);
            self.push(Tok::Id(name, line));
            return end;
        }
        self.push(Tok::Id(word.to_string(), line));
        e
    }

    /// `@` の直後からアノテーション 1 件(`a.b.C`)または `@interface` を読む
    fn annotation(&mut self, raw: &str, m: &[u8], s: usize) -> usize {
        let e = ident_end(m, s);
        if slice(raw, s, e) == KW_INTERFACE {
            self.push(Tok::Id(ANNOTATION_INTERFACE.to_string(), 0));
            return e;
        }
        let mut end = e;
        while m.get(end) == Some(&b'.') && m.get(end + 1).is_some_and(|&c| is_ident_start(c)) {
            end = ident_end(m, end + 1);
        }
        self.push(Tok::Annot);
        end
    }

    /// 丸括弧・角括弧内を `i` からスキップし、閉じたら 1 トークンに畳んで次の位置を返す。
    /// チャンク内で閉じなければ次チャンクへ持ち越す。宣言終端(`;` または未対応の `}`)で打ち切る
    fn collapse_to_close(&mut self, mut c: Collapse, m: &[u8], i: usize) -> usize {
        let mut j = i;
        while j < m.len() {
            let b = m[j];
            if b == c.open {
                c.depth += 1;
            } else if b == c.close {
                c.depth -= 1;
                if c.depth == 0 {
                    self.push(if c.close == b')' {
                        Tok::Paren
                    } else {
                        Tok::Bracket
                    });
                    return j + 1;
                }
            } else if b == b'{' {
                c.braces += 1;
            } else if b == b'}' {
                if c.braces == 0 {
                    break;
                }
                c.braces -= 1;
            } else if b == b';' && c.braces == 0 {
                break;
            }
            j += 1;
        }
        if j < m.len() {
            self.push(if c.close == b')' {
                Tok::Paren
            } else {
                Tok::Bracket
            });
            return j;
        }
        self.collapse = Some(c);
        j
    }
}

/// `operator` 直後の位置 `e` から演算子名(`operator==`・`operator()`・`operator new` 等)と終端位置を取得する
fn operator_name(raw: &str, m: &[u8], e: usize) -> (String, usize) {
    let s = super::util::skip_space(m, e);
    if m.get(s) == Some(&b'(') && m.get(s + 1) == Some(&b')') {
        return (format!("{KW_OPERATOR}()"), s + 2);
    }
    let mut end = s;
    while end < m.len() && OPERATOR_SYMBOLS.contains(&m[end]) {
        end += 1;
    }
    if end > s {
        return (format!("{KW_OPERATOR}{}", slice(raw, s, end)), end);
    }
    let end = ident_end(m, s);
    if end > s {
        return (format!("{KW_OPERATOR} {}", slice(raw, s, end)), end);
    }
    (KW_OPERATOR.to_string(), e)
}
