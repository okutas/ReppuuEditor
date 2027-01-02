//! Java: `class`・`interface`・`enum`・`record`・`@interface` を節にし、本体直下のメソッドとコンストラクタを並べる。
//! メソッド本体・初期化子ブロック内(無名クラス・ラムダを含む)は無視する

use super::decl::{ANNOTATION_INTERFACE, Brace, Dialect, Engine, Grammar, Tok};
use super::{Method, Sink};

/// 型宣言のキーワード
const TYPE_KEYWORDS: [&str; 3] = ["class", "interface", ANNOTATION_INTERFACE];
const KW_ENUM: &str = "enum";
const KW_RECORD: &str = "record";
/// メソッド名とみなさないキーワード
const NOT_METHODS: [&str; 9] = [
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "synchronized",
    "return",
    "new",
    "this",
];
const KW_SUPER: &str = "super";

struct Java {
    /// 開いている型のネスト深さ
    depth: usize,
}

/// アノテーション(と直後の引数リスト)を除いたヘッダ
fn without_annotations(head: &[Tok]) -> Vec<&Tok> {
    let mut out = Vec::with_capacity(head.len());
    let mut j = 0;
    while j < head.len() {
        if matches!(head[j], Tok::Annot) {
            if matches!(head.get(j + 1), Some(Tok::Paren)) {
                j += 1;
            }
        } else {
            out.push(&head[j]);
        }
        j += 1;
    }
    out
}

fn word_at<'a>(head: &[&'a Tok], i: usize) -> Option<(&'a str, usize)> {
    match head.get(i).copied() {
        Some(Tok::Id(w, line)) => Some((w.as_str(), *line)),
        _ => None,
    }
}

/// 型宣言なら (名前, 行番号, enum か)。`record 名前(`・`record 名前<` のみを record 宣言とみなす
fn type_declaration(head: &[&Tok]) -> Option<(String, usize, bool)> {
    for i in 0..head.len() {
        let Some((w, _)) = word_at(head, i) else {
            continue;
        };
        let is_enum = w == KW_ENUM;
        let is_record = w == KW_RECORD
            && word_at(head, i + 1).is_some()
            && matches!(head.get(i + 2), Some(Tok::Paren | Tok::Sym(b'<')));
        if is_enum || is_record || TYPE_KEYWORDS.contains(&w) {
            let (name, line) = word_at(head, i + 1)?;
            return Some((name.to_string(), line, is_enum));
        }
    }
    None
}

/// メソッド・コンストラクタ宣言なら (名前, 行番号)
fn method_declaration(head: &[&Tok]) -> Option<(String, usize)> {
    for p in 1..head.len() {
        if !matches!(head[p], Tok::Paren) {
            continue;
        }
        let Some((name, line)) = word_at(head, p - 1) else {
            continue;
        };
        if NOT_METHODS.contains(&name) || name == KW_SUPER {
            continue;
        }
        // `new 型(…)` や `.メソッド(…)` は呼び出し
        if p >= 2 && matches!(head[p - 2], Tok::Sym(b'.')) {
            continue;
        }
        return Some((name.to_string(), line));
    }
    None
}

impl Grammar for Java {
    fn open(&mut self, head: &[Tok], sink: &mut Sink) -> Brace {
        let head = without_annotations(head);
        // フィールド初期化子(`= new X() {`)の中は見ない
        if head.iter().any(|t| matches!(t, Tok::Sym(b'='))) {
            return Brace::Skip;
        }
        if let Some((name, line, is_enum)) = type_declaration(&head) {
            sink.push(line, self.depth, &name);
            self.depth += 1;
            return if is_enum { Brace::Consts } else { Brace::Enter };
        }
        if self.depth > 0
            && let Some((name, line)) = method_declaration(&head)
        {
            sink.push(line, self.depth, &name);
        }
        Brace::Skip
    }

    fn close(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn semi(&mut self, head: &[Tok], sink: &mut Sink) {
        // 本体のない宣言(interface・abstract・native)
        let head = without_annotations(head);
        if self.depth > 0
            && !head.iter().any(|t| matches!(t, Tok::Sym(b'=')))
            && let Some((name, line)) = method_declaration(&head)
        {
            sink.push(line, self.depth, &name);
        }
    }
}

pub(super) struct JavaMethod {
    engine: Engine,
    grammar: Java,
}

impl JavaMethod {
    pub(super) fn new() -> JavaMethod {
        JavaMethod {
            engine: Engine::new(Dialect::Java),
            grammar: Java { depth: 0 },
        }
    }
}

impl Method for JavaMethod {
    fn piece(&mut self, line: usize, head: bool, raw: &str, masked: &[u8], sink: &mut Sink) {
        self.engine
            .piece(&mut self.grammar, line, head, raw, masked, sink);
    }

    fn end_line(&mut self, _sink: &mut Sink) {
        self.engine.end_line();
    }
}
