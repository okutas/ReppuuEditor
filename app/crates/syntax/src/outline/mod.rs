//! 言語ごとのアウトライン解析。厳密な構文解析ではなく、代表的な書式で見出し(関数・節など)を抽出する。
//!
//! 本文は行ごとに `OutlineScanner` へ渡す(`begin_line`、`piece` 1 回以上、`end_line`)。長い行はチャンクに分割して渡してよい。
//! コメントと文字列内は色分けスキャナ(`Highlighter`)で判定し、空白に置換した行で構造を解析する。
//! 名前や見出し文字列は元の行から取得する。結果は木の前順(親が先)で、各項目は行・深さ・表示文字列を持つ。

mod asm;
mod cobol;
mod cpp;
mod decl;
mod erlang;
mod html;
mod java;
mod perl;
mod plsql;
mod python;
mod rule;
#[cfg(test)]
#[path = "../../../../test/syntax/unit/outline/tests.rs"]
mod tests;
mod tex;
mod util;
mod vb;
mod wz;

use crate::highlight::Highlighter;
use crate::state::{Hue, LineState, Scan, Span};
use crate::table::TypeTable;
use crate::typedef::TypeDef;

pub use rule::{RuleRegex, RuleSet, builtin_rule_regex};

/// 項目の文字列長の上限(バイト)。巨大な行を丸ごと保持しないための上限であり、見出し長の決定は呼び出し側で行う
pub const ITEM_TEXT_MAX_BYTES: usize = 1024;

/// ツリーの項目 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// 論理行(0 から)
    pub line: usize,
    /// 深さ(一番上が 0。最初の項目は 0、各項目は直前の項目の深さ + 1 以下)
    pub depth: usize,
    /// 表示文字列(`ITEM_TEXT_MAX_BYTES` まで)
    pub text: String,
}

/// 解析の結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Items {
    /// ツリーの前順に並べた項目
    pub items: Vec<Item>,
    /// 上限を超えて収集しなかった項目数
    pub more: usize,
}

/// 解析方式の指定。`text`(既存の見出し方式)と未知の値はここでは扱わない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineMethod {
    Wz,
    Cpp,
    Java,
    Python,
    Cobol,
    Vb,
    Plsql,
    Perl,
    Asm,
    Html,
    Tex,
    Erlang,
    Rule,
}

impl OutlineMethod {
    /// タイプの `outline` 値から変換する。`text` と未知の値は None
    pub fn from_name(name: &str) -> Option<OutlineMethod> {
        Some(match name {
            "wz" => OutlineMethod::Wz,
            "cpp" => OutlineMethod::Cpp,
            "java" => OutlineMethod::Java,
            "python" => OutlineMethod::Python,
            "cobol" => OutlineMethod::Cobol,
            "vb" => OutlineMethod::Vb,
            "plsql" => OutlineMethod::Plsql,
            "perl" => OutlineMethod::Perl,
            "asm" => OutlineMethod::Asm,
            "html" => OutlineMethod::Html,
            "tex" => OutlineMethod::Tex,
            "erlang" => OutlineMethod::Erlang,
            "rule" => OutlineMethod::Rule,
            _ => return None,
        })
    }
}

/// 解析オプション
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanOptions {
    /// 収集項目数の上限(超過分は `Items::more` に加算)
    pub max_items: usize,
    /// C 言語モードで解析する(`cpp` 方式で関数のみを深さ 0 に並べる)
    pub c_only: bool,
}

/// 収集結果。深さは直前項目の深さ + 1 以内に正規化する
pub(crate) struct Sink {
    items: Vec<Item>,
    more: usize,
    max: usize,
}

impl Sink {
    fn new(max: usize) -> Sink {
        Sink {
            items: Vec::new(),
            more: 0,
            max,
        }
    }

    /// 項目を追加する(上限超過時は件数のみ加算)
    pub(crate) fn push(&mut self, line: usize, depth: usize, text: &str) {
        if self.items.len() >= self.max {
            self.more += 1;
            return;
        }
        let limit = self.items.last().map_or(0, |last| last.depth + 1);
        self.items.push(Item {
            line,
            depth: depth.min(limit),
            text: clip(text).to_string(),
        });
    }

    /// 収集できなかった項目数を `n` 件加算する
    pub(crate) fn add_more(&mut self, n: usize) {
        self.more += n;
    }

    fn into_items(self) -> Items {
        Items {
            items: self.items,
            more: self.more,
        }
    }
}

/// `ITEM_TEXT_MAX_BYTES` 以内に文字境界で切り詰める
fn clip(text: &str) -> &str {
    if text.len() <= ITEM_TEXT_MAX_BYTES {
        return text;
    }
    let mut end = ITEM_TEXT_MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 方式ごとの解析実装
pub(crate) trait Method {
    /// 行の一部(長い行はチャンク単位)。`head` は行先頭チャンクか。
    /// `masked` は `raw` のコメント・文字列内を空白置換したもの(同長。方式によっては `raw` と同一)
    fn piece(&mut self, line: usize, head: bool, raw: &str, masked: &[u8], sink: &mut Sink);

    /// 1 行を渡し終えた
    fn end_line(&mut self, _sink: &mut Sink) {}

    /// 本文の終わり
    fn finish(&mut self, _sink: &mut Sink) {}
}

/// コメントと文字列の中を空白に置き換える。行頭の状態は引き継ぐ
struct Masker {
    hl: Highlighter,
    scan: Scan,
    spans: Vec<Span>,
    buf: Vec<u8>,
}

impl Masker {
    /// コメントは色分け設定の有効・無効に関わらず定義どおり判定し、引用符文字列は設定に従う。
    /// `quotes` が false なら引用符を文字列扱いしない
    fn new(def: &TypeDef, table: &TypeTable, quotes: bool) -> Masker {
        let mut def = def.clone();
        def.colors.comment = true;
        def.colors.keywords = false;
        def.colors.regex = false;
        def.colors.number = false;
        def.colors.url = false;
        if !quotes {
            def.colors.single_quote = false;
            def.colors.double_quote = false;
        }
        Masker {
            hl: Highlighter::new(&def, table),
            scan: Scan::line_head(LineState::Normal),
            spans: Vec::new(),
            buf: Vec::new(),
        }
    }

    /// `text` のコメント・文字列内を空白置換したバイト列。文字列は開始引用符のみ残す
    fn mask(&mut self, text: &str, head: bool) -> &[u8] {
        let state = self.scan.state;
        let continuing = matches!(state, LineState::Str(_));
        self.scan = if head {
            Scan::line_head(state)
        } else {
            Scan::mid_line(state)
        };
        self.spans.clear();
        self.hl.highlight(&mut self.scan, text, &mut self.spans);
        self.buf.clear();
        self.buf.extend_from_slice(text.as_bytes());
        for span in &self.spans {
            let from = match span.hue {
                Hue::Comment => span.start,
                Hue::SingleQuote | Hue::DoubleQuote => {
                    // 前行から続く文字列は閉じ引用符まで全体を空白化する
                    span.start + usize::from(!(continuing && span.start == 0))
                }
                _ => continue,
            };
            if let Some(blank) = self.buf.get_mut(from..span.end) {
                blank.fill(b' ');
            }
        }
        &self.buf
    }

    fn end_line(&mut self) {
        self.scan.state = self.hl.line_end(self.scan.state);
    }
}

/// 本文を 1 行ずつ受け取って、項目を集める
pub struct OutlineScanner {
    method: Box<dyn Method>,
    masker: Option<Masker>,
    sink: Sink,
    line: usize,
    head: bool,
}

impl OutlineScanner {
    /// 指定方式のスキャナを生成する。`def` はコメント・文字列判定に使うタイプ定義。
    /// `OutlineMethod::Rule` は `for_rules` を使用すること(ここでは何も抽出しない)
    pub fn new(
        method: OutlineMethod,
        def: &TypeDef,
        table: &TypeTable,
        options: &ScanOptions,
    ) -> OutlineScanner {
        let max = options.max_items;
        // HTML はコメントのみスキップする(本文の `Don't` 等で以降がすべて文字列になるため)
        let masked = |quotes: bool| Some(Masker::new(def, table, quotes));
        let (method, masker): (Box<dyn Method>, Option<Masker>) = match method {
            OutlineMethod::Wz => (Box::new(wz::Wz::default()), None),
            OutlineMethod::Cpp => (
                Box::new(cpp::CppMethod::new(options.c_only, max)),
                masked(true),
            ),
            OutlineMethod::Java => (Box::new(java::JavaMethod::new()), masked(true)),
            OutlineMethod::Python => (Box::new(python::Python::default()), masked(true)),
            OutlineMethod::Cobol => (Box::new(cobol::Cobol::default()), masked(true)),
            OutlineMethod::Vb => (Box::new(vb::Vb::default()), masked(true)),
            OutlineMethod::Plsql => (Box::new(plsql::Plsql::default()), masked(true)),
            OutlineMethod::Perl => (Box::new(perl::Perl::default()), masked(true)),
            OutlineMethod::Asm => (Box::new(asm::Asm::default()), masked(true)),
            OutlineMethod::Html => (Box::new(html::Html::default()), masked(false)),
            OutlineMethod::Tex => (Box::new(tex::Tex::default()), masked(true)),
            // コメントと文字列の判定は方式内部で行う
            OutlineMethod::Erlang => (Box::new(erlang::Erlang::default()), None),
            OutlineMethod::Rule => (Box::new(rule::RuleMethod::new(RuleSet::default())), None),
        };
        OutlineScanner {
            method,
            masker,
            sink: Sink::new(max),
            line: 0,
            head: true,
        }
    }

    /// ルールファイル用のスキャナを生成する
    pub fn for_rules(rules: RuleSet, options: &ScanOptions) -> OutlineScanner {
        OutlineScanner {
            method: Box::new(rule::RuleMethod::new(rules)),
            masker: None,
            sink: Sink::new(options.max_items),
            line: 0,
            head: true,
        }
    }

    /// 論理行 `line`(0 始まり)の入力を開始する
    pub fn begin_line(&mut self, line: usize) {
        self.line = line;
        self.head = true;
    }

    /// 行内容(改行なし)の一部を渡す。長い行は文字境界で分割したチャンクを順に渡す
    pub fn piece(&mut self, text: &str) {
        let Self {
            method,
            masker,
            sink,
            line,
            head,
        } = self;
        let masked = match masker {
            Some(m) => m.mask(text, *head),
            None => text.as_bytes(),
        };
        method.piece(*line, *head, text, masked, sink);
        *head = false;
    }

    /// 現在の行の入力を終了する(空行も `begin_line` 後に呼ぶこと)
    pub fn end_line(&mut self) {
        if let Some(m) = &mut self.masker {
            m.end_line();
        }
        self.method.end_line(&mut self.sink);
    }

    /// 本文の入力を完了し、解析結果を返す
    pub fn finish(mut self) -> Items {
        self.method.finish(&mut self.sink);
        self.sink.into_items()
    }
}
