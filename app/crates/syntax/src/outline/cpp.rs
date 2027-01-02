//! C/C++: 関数定義と `namespace`・`class`・`struct`・`union` 節を抽出する。
//!
//! C++ では節ツリーを構築する。ルートからの名前パスが同一の節は 1 つに統合し、子要素は初出順を維持する。
//! C(`c_only`)では関数のみを深さ 0 で文書順に並べる。

use std::collections::HashMap;

use super::decl::{Brace, Dialect, Engine, Grammar, Tok};
use super::{Method, Sink};

/// 関数名とみなさないキーワード
const NOT_FUNCTIONS: [&str; 17] = [
    "if",
    "for",
    "while",
    "switch",
    "return",
    "sizeof",
    "catch",
    "do",
    "else",
    "case",
    "new",
    "delete",
    "alignof",
    "decltype",
    "typeid",
    "static_assert",
    "defined",
];
/// 関数名とみなさないコンパイラ拡張キーワード
const NOT_FUNCTION_EXTENSIONS: [&str; 2] = ["__attribute__", "__declspec"];
/// 引数リスト後に許可する修飾子(直後に丸括弧が続いてよい)
const QUALIFIERS: [&str; 10] = [
    "const",
    "volatile",
    "noexcept",
    "override",
    "final",
    "throw",
    "try",
    "mutable",
    "constexpr",
    "requires",
];
/// 節として扱うキーワード
const KW_NAMESPACE: &str = "namespace";
const SECTION_KEYWORDS: [&str; 3] = ["class", "struct", "union"];
const KW_ENUM: &str = "enum";
const KW_EXTERN: &str = "extern";
const KW_TEMPLATE: &str = "template";
const KW_FINAL: &str = "final";
/// ツリーのルートノード番号
const ROOT: usize = 0;

/// ツリーの項目 1 件
enum Kid {
    /// 節(`nodes` のインデックス)
    Node(usize),
    /// 関数(行と名前)
    Func(usize, String),
}

struct Node {
    line: usize,
    name: String,
    kids: Vec<Kid>,
}

/// 収集した節と関数のツリー
struct Tree {
    nodes: Vec<Node>,
    /// (親インデックス, 名前) から節インデックスへのマップ
    index: HashMap<(usize, String), usize>,
    count: usize,
    max: usize,
    more: usize,
}

impl Tree {
    fn new(max: usize) -> Tree {
        Tree {
            nodes: vec![Node {
                line: 0,
                name: String::new(),
                kids: Vec::new(),
            }],
            index: HashMap::new(),
            count: 0,
            max,
            more: 0,
        }
    }

    /// `parent` 配下の名前 `name` の節を取得する。無ければ行 `line` で作成する(上限到達時は None)
    fn node(&mut self, parent: usize, name: &str, line: usize) -> Option<usize> {
        if let Some(&i) = self.index.get(&(parent, name.to_string())) {
            return Some(i);
        }
        if self.count >= self.max {
            self.more += 1;
            return None;
        }
        self.count += 1;
        let i = self.nodes.len();
        self.nodes.push(Node {
            line,
            name: name.to_string(),
            kids: Vec::new(),
        });
        self.nodes[parent].kids.push(Kid::Node(i));
        self.index.insert((parent, name.to_string()), i);
        Some(i)
    }

    fn func(&mut self, parent: usize, line: usize, name: String) {
        if self.count >= self.max {
            self.more += 1;
            return;
        }
        self.count += 1;
        self.nodes[parent].kids.push(Kid::Func(line, name));
    }

    /// ツリーの前順で項目を出力する
    fn flush(&self, sink: &mut Sink) {
        // (ノードインデックス, 次に走査する子の位置)
        let mut stack = vec![(ROOT, 0usize)];
        while let Some((node, next)) = stack.pop() {
            let Some(kid) = self.nodes[node].kids.get(next) else {
                continue;
            };
            stack.push((node, next + 1));
            let depth = stack.len() - 1;
            match kid {
                Kid::Node(i) => {
                    let n = &self.nodes[*i];
                    sink.push(n.line, depth, &n.name);
                    stack.push((*i, 0));
                }
                Kid::Func(line, name) => sink.push(*line, depth, name),
            }
        }
        sink.add_more(self.more);
    }
}

/// 関数定義と判定したヘッダの解析結果
struct Function {
    name: String,
    line: usize,
    /// 名前の前の修飾(`A::B::f` の `A`・`B`)
    scopes: Vec<String>,
}

struct Cpp {
    c_only: bool,
    tree: Tree,
    /// 波括弧のネストごとの現在の節(`None` は収集枠超過のため無視する節)。先頭はルート
    frames: Vec<Option<usize>>,
}

/// ヘッダ先頭の `template<…>` を除いた本体開始位置
fn body_start(head: &[Tok]) -> usize {
    let mut at = 0;
    while matches!(head.get(at), Some(Tok::Id(w, _)) if w == KW_TEMPLATE)
        && matches!(head.get(at + 1), Some(Tok::Sym(b'<')))
    {
        let mut depth = 0usize;
        let mut j = at + 1;
        while j < head.len() {
            match head[j] {
                Tok::Sym(b'<') => depth += 1,
                Tok::Sym(b'>') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        at = j + 1;
    }
    at.min(head.len())
}

fn is_word(tok: &Tok, word: &str) -> bool {
    matches!(tok, Tok::Id(w, _) if w == word)
}

/// 大文字・数字・`_` のみの識別子(マクロ判定用)
fn is_macro_name(name: &str) -> bool {
    name.len() >= 2
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// 引数の丸括弧以降のトークン列が関数定義の続きとして妥当か
fn qualifiers_ok(tail: &[Tok]) -> bool {
    let mut j = 0;
    while j < tail.len() {
        match &tail[j] {
            // 後置戻り値型やメンバ初期化子リスト以降は任意のトークンが続いてよい
            Tok::Arrow | Tok::Sym(b':') => return true,
            Tok::Id(w, _) if QUALIFIERS.contains(&w.as_str()) => {
                if matches!(tail.get(j + 1), Some(Tok::Paren)) {
                    j += 1;
                }
            }
            Tok::Id(w, _) if is_macro_name(w) => {}
            Tok::Sym(b'&') | Tok::Bracket => {}
            _ => return false,
        }
        j += 1;
    }
    true
}

/// 名前の直前のスコープ修飾(`A::`・`A<T>::`)を位置 `at` から左へ辿る
fn scopes_before(head: &[Tok], mut at: usize) -> Vec<String> {
    let mut scopes = Vec::new();
    while at >= 2 && matches!(head[at - 1], Tok::Scope) {
        let mut q = at - 2;
        // テンプレート引数 `<…>` を飛ばす
        if matches!(head[q], Tok::Sym(b'>')) {
            let mut depth = 0usize;
            loop {
                match head[q] {
                    Tok::Sym(b'>') => depth += 1,
                    Tok::Sym(b'<') => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                if q == 0 {
                    return reverse(scopes);
                }
                q -= 1;
            }
            if q == 0 {
                return reverse(scopes);
            }
            q -= 1;
        }
        match &head[q] {
            Tok::Id(name, _) => {
                scopes.push(name.clone());
                at = q;
            }
            _ => break,
        }
    }
    reverse(scopes)
}

fn reverse(mut v: Vec<String>) -> Vec<String> {
    v.reverse();
    v
}

/// ヘッダが関数定義であればその情報を返す
fn find_function(head: &[Tok]) -> Option<Function> {
    for p in 1..head.len() {
        if !matches!(head[p], Tok::Paren) {
            continue;
        }
        let Tok::Id(name, line) = &head[p - 1] else {
            continue;
        };
        if NOT_FUNCTIONS.contains(&name.as_str())
            || NOT_FUNCTION_EXTENSIONS.contains(&name.as_str())
        {
            continue;
        }
        if !qualifiers_ok(&head[p + 1..]) {
            continue;
        }
        // デストラクターの `~`
        let tilde = p >= 2 && matches!(head[p - 2], Tok::Sym(b'~'));
        let start = if tilde { p - 2 } else { p - 1 };
        return Some(Function {
            name: if tilde {
                format!("~{name}")
            } else {
                name.clone()
            },
            line: *line,
            scopes: scopes_before(head, start),
        });
    }
    None
}

/// 節の名前パス(`A::B` なら A, B と各行番号)。無名なら空
fn section_path(head: &[Tok], keyword_at: usize) -> Vec<(String, usize)> {
    // `:`(基底クラス指定)の手前まで。属性・マクロ呼び出し・`final`・テンプレート引数は除外する
    let mut kept: Vec<&Tok> = Vec::new();
    let mut j = keyword_at + 1;
    let mut angle = 0usize;
    while j < head.len() {
        match &head[j] {
            Tok::Sym(b':') | Tok::Arrow => break,
            Tok::Sym(b'<') => angle += 1,
            Tok::Sym(b'>') => angle = angle.saturating_sub(1),
            _ if angle > 0 => {}
            Tok::Paren | Tok::Bracket => {
                // 直前の識別子は属性・マクロ名
                if matches!(kept.last(), Some(Tok::Id(..))) {
                    kept.pop();
                }
            }
            Tok::Id(w, _) if w == KW_FINAL => {}
            tok => kept.push(tok),
        }
        j += 1;
    }
    let Some(Tok::Id(last, line)) = kept.last() else {
        return Vec::new();
    };
    let mut path = vec![(last.clone(), *line)];
    let mut k = kept.len() - 1;
    while k >= 2 && matches!(kept[k - 1], Tok::Scope) {
        match kept[k - 2] {
            Tok::Id(name, line) => path.push((name.clone(), *line)),
            _ => break,
        }
        k -= 2;
    }
    path.reverse();
    path
}

impl Cpp {
    fn current(&self) -> Option<usize> {
        self.frames.last().copied().flatten()
    }

    /// 節に入る: パス上の節を作成(既存なら再利用)してフレームを積む
    fn enter_path(&mut self, path: &[(String, usize)]) {
        let mut at = self.current();
        for (name, line) in path {
            at = at.and_then(|parent| self.tree.node(parent, name, *line));
        }
        self.frames.push(at);
    }

    /// 関数をツリーへ追加する
    fn add_function(&mut self, f: Function) {
        if self.c_only {
            self.tree.func(ROOT, f.line, f.name);
            return;
        }
        let mut at = self.current();
        for scope in &f.scopes {
            at = at.and_then(|parent| self.tree.node(parent, scope, f.line));
        }
        match at {
            Some(parent) => self.tree.func(parent, f.line, f.name),
            None => self.tree.more += 1,
        }
    }
}

impl Grammar for Cpp {
    fn open(&mut self, head: &[Tok], _sink: &mut Sink) -> Brace {
        let head = &head[body_start(head)..];
        if head.iter().any(|t| matches!(t, Tok::Sym(b'='))) {
            return Brace::Skip;
        }
        if let Some(f) = find_function(head) {
            self.add_function(f);
            return Brace::Skip;
        }
        if head.iter().any(|t| is_word(t, KW_ENUM)) {
            return Brace::Skip;
        }
        if let Some(k) = head.iter().position(|t| is_word(t, KW_NAMESPACE)) {
            // C モードでは名前空間本体をスキップせず、節も作成しない
            if self.c_only {
                self.frames.push(self.current());
            } else {
                let path = section_path(head, k);
                self.enter_path(&path);
            }
            return Brace::Enter;
        }
        let section = head
            .iter()
            .position(|t| SECTION_KEYWORDS.iter().any(|kw| is_word(t, kw)));
        if let Some(k) = section {
            if self.c_only {
                return Brace::Skip;
            }
            let path = section_path(head, k);
            if path.is_empty() {
                self.frames.push(self.current());
            } else {
                self.enter_path(&path);
            }
            return Brace::Enter;
        }
        // `extern "C" {` は外側のスコープと同じ扱い
        if head.len() == 2 && is_word(&head[0], KW_EXTERN) && matches!(head[1], Tok::Str) {
            self.frames.push(self.current());
            return Brace::Enter;
        }
        Brace::Skip
    }

    fn close(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }
}

pub(super) struct CppMethod {
    engine: Engine,
    grammar: Cpp,
}

impl CppMethod {
    /// `max` は収集項目数の上限
    pub(super) fn new(c_only: bool, max: usize) -> CppMethod {
        CppMethod {
            engine: Engine::new(Dialect::Cpp),
            grammar: Cpp {
                c_only,
                tree: Tree::new(max),
                frames: vec![Some(ROOT)],
            },
        }
    }
}

impl Method for CppMethod {
    fn piece(&mut self, line: usize, head: bool, raw: &str, masked: &[u8], sink: &mut Sink) {
        self.engine
            .piece(&mut self.grammar, line, head, raw, masked, sink);
    }

    fn end_line(&mut self, _sink: &mut Sink) {
        self.engine.end_line();
    }

    fn finish(&mut self, sink: &mut Sink) {
        self.grammar.tree.flush(sink);
    }
}
