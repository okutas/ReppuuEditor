//! 色分けルール: タイプ定義を照合しやすい形に事前コンパイルしたもの。
//! タイプ変更時や設定ファイル再読み込み時に再構築する。照合処理は `scan.rs`。

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use fancy_regex::Regex;
use reppuu_core::{EolMode, UNICODE_EOL_LEADS};

use crate::SETS_PER_TYPE_MAX;
use crate::regexkw::parse_regex_keyword;
use crate::state::Hue;
use crate::table::TypeTable;
use crate::typedef::{Field, HEREDOC_PHP, HEREDOC_SHELL, Setting, StringEscape, TypeDef};
use crate::words::KeywordSet;

/// 語の先頭に付けられる記号
const WORD_SYMBOLS: &[u8] = b"#$@\\";
/// 大小区別なしで検索するときに小文字化して調べる単語長の最大値(バイト)。これより長い単語は表に存在しない
const FOLD_BUF: usize = 128;

/// 単語構成文字(ASCII 英数字と `_`)か
pub(crate) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 単語構成文字の間に `-` を含む語(`END-IF` など。`-` は先頭・末尾には付かず、ほかは単語構成文字のみ)か
pub(crate) fn is_dashed_word(w: &[u8]) -> bool {
    w.contains(&b'-')
        && w.first().is_some_and(|&b| is_word(b))
        && w.last().is_some_and(|&b| is_word(b))
        && w.iter().all(|&b| is_word(b) || b == b'-')
}

/// 行コメントの始まり
#[derive(Debug)]
pub(crate) struct LineMarker {
    pub start: Vec<u8>,
    /// 1 から数えた桁。0 は桁を問わない
    pub column: u32,
}

/// ブロックコメントの始まりと終わり
#[derive(Debug)]
pub(crate) struct BlockMarker {
    pub start: Vec<u8>,
    pub end: Vec<u8>,
}

/// 単語構成文字だけでは切り出せない語(日本語や記号を含む語)。前後境界を問わずに一致させる
#[derive(Debug)]
pub(crate) struct FreeWord {
    pub bytes: Vec<u8>,
    pub set: u8,
    /// 半角英字の大小を区別しない(`bytes` は小文字)
    pub fold: bool,
}

/// キーワードの表
#[derive(Debug, Default)]
pub(crate) struct WordTable {
    exact: HashMap<Box<[u8]>, u8>,
    /// 大小区別なしのセットの語(小文字化済み)
    folded: HashMap<Box<[u8]>, u8>,
    /// 先頭が記号(`#` など)の語があるか
    pub symbol: bool,
    /// 先頭バイト別の `FreeWord` リスト(長い順、同長ならセット番号の小さい順)。未使用時は空
    free: Vec<Vec<FreeWord>>,
    any: bool,
}

impl WordTable {
    fn add(&mut self, set: u8, ignore_case: bool, word: &str) {
        let bytes = word.as_bytes();
        if bytes.is_empty() {
            return;
        }
        let body = if WORD_SYMBOLS.contains(&bytes[0]) {
            &bytes[1..]
        } else {
            bytes
        };
        self.any = true;
        // `-` を含む語はそのタイプでは `-` が単語構成文字なので、通常の語として格納する
        if !body.is_empty() && (body.iter().all(|&b| is_word(b)) || is_dashed_word(body)) {
            if body.len() != bytes.len() {
                self.symbol = true;
            }
            let (map, key) = if ignore_case {
                (&mut self.folded, bytes.to_ascii_lowercase())
            } else {
                (&mut self.exact, bytes.to_vec())
            };
            map.entry(key.into_boxed_slice())
                .and_modify(|s| *s = (*s).min(set))
                .or_insert(set);
            return;
        }
        if self.free.is_empty() {
            self.free = (0..256).map(|_| Vec::new()).collect();
        }
        let stored = if ignore_case {
            bytes.to_ascii_lowercase()
        } else {
            bytes.to_vec()
        };
        let first = stored[0];
        let mut firsts = vec![first];
        if ignore_case && first.is_ascii_lowercase() {
            firsts.push(first.to_ascii_uppercase());
        }
        for f in firsts {
            self.free[f as usize].push(FreeWord {
                bytes: stored.clone(),
                set,
                fold: ignore_case,
            });
        }
    }

    fn finish(&mut self) {
        for list in &mut self.free {
            list.sort_by(|a, b| b.bytes.len().cmp(&a.bytes.len()).then(a.set.cmp(&b.set)));
        }
    }

    /// 語が 1 つも無いか
    pub fn is_empty(&self) -> bool {
        !self.any
    }

    /// 単語 `word` が属するキーワードセット番号(最小番号が優先)
    pub fn lookup(&self, word: &[u8]) -> Option<u8> {
        let mut found = self.exact.get(word).copied();
        if !self.folded.is_empty() && word.len() <= FOLD_BUF {
            let mut buf = [0u8; FOLD_BUF];
            let lower = &mut buf[..word.len()];
            lower.copy_from_slice(word);
            lower.make_ascii_lowercase();
            if let Some(&s) = self.folded.get(&*lower) {
                found = Some(found.map_or(s, |f| f.min(s)));
            }
        }
        found
    }

    /// 位置 `i` から一致する `FreeWord` のうち最長の (長さ, セット番号)
    pub fn free_match(&self, t: &[u8], i: usize) -> Option<(usize, u8)> {
        let list = self.free.get(t[i] as usize)?;
        let rest = &t[i..];
        list.iter().find_map(|w| {
            let hit = rest.len() >= w.bytes.len()
                && if w.fold {
                    rest[..w.bytes.len()].eq_ignore_ascii_case(&w.bytes)
                } else {
                    rest[..w.bytes.len()] == w.bytes[..]
                };
            hit.then_some((w.bytes.len(), w.set))
        })
    }

    pub fn has_free(&self) -> bool {
        !self.free.is_empty()
    }
}

/// 正規表現キーワード 1 つ
#[derive(Debug)]
pub(crate) struct RegexRule {
    pub re: Regex,
    pub hue: Hue,
}

/// ヒアドキュメントの書式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeredocStyle {
    /// `<<<ID`・`<<<"ID"`・`<<<'ID'`
    Php,
    /// `<<ID`・`<<-ID`・`<<~ID`・`<<'ID'`・`<<"ID"`(シェル・Perl)
    Shell,
}

/// タイプ 1 つ分の色分けルール
#[derive(Debug)]
pub struct Highlighter {
    pub(crate) line_comments: Vec<LineMarker>,
    pub(crate) blocks: [Option<BlockMarker>; 2],
    pub(crate) escape: StringEscape,
    pub(crate) single_line: bool,
    pub(crate) to_eol: bool,
    pub(crate) comment_on: bool,
    pub(crate) single_on: bool,
    pub(crate) double_on: bool,
    pub(crate) number_on: bool,
    pub(crate) url_on: bool,
    pub(crate) words: WordTable,
    /// `-` を単語構成文字として扱うか(使用セットに `END-IF` のようなハイフン付き語がある場合)。
    /// 途中の `-` は、直後に単語構成文字が続くときのみ単語の一部になる
    pub(crate) dash: bool,
    pub(crate) regexes: Vec<RegexRule>,
    /// 通常状態で走査を停止して判定するバイト(コメント・引用符の開始文字と改行)
    pub(crate) interest: [bool; 256],
    /// 桁指定コメントがあるか(行頭判定に桁を使う `#if 0` やヒアドキュメントが有効なときも true)
    pub(crate) needs_col: bool,
    /// `#if 0` の範囲を色分けするか
    pub(crate) if0_on: bool,
    /// ヒアドキュメントを色分けする際の書式(無効時は None)
    pub(crate) heredoc: Option<HeredocStyle>,
    /// 行末とみなす改行コードの範囲(`Unicode` なら NEL・LS・PS も含む)
    pub(crate) eol_mode: EolMode,
}

impl Highlighter {
    /// タイプ定義とキーワードセット表から構築する。
    /// 不正な正規表現キーワード(書式・色項目名・パターン)は無視する
    pub fn new(def: &TypeDef, table: &TypeTable) -> Highlighter {
        Self::new_with(def, table, EolMode::Ascii)
    }

    /// 改行コード範囲を指定して構築する。`Unicode` なら NEL・LS・PS(UTF-8 先頭バイト C2・E2)も行末として扱う
    pub fn new_with(def: &TypeDef, table: &TypeTable, eol_mode: EolMode) -> Highlighter {
        let colors = def.colors;
        let mut interest = [false; 256];
        interest[b'\n' as usize] = true;
        interest[b'\r' as usize] = true;
        if eol_mode == EolMode::Unicode {
            // 先頭バイトで走査を止め、後続バイトを確認する
            for &lead in &UNICODE_EOL_LEADS {
                interest[lead as usize] = true;
            }
        }
        let mut mark = |b: u8| {
            interest[b as usize] = true;
            interest[b.to_ascii_lowercase() as usize] = true;
            interest[b.to_ascii_uppercase() as usize] = true;
        };
        let mut line_comments = Vec::new();
        let mut blocks: [Option<BlockMarker>; 2] = [None, None];
        if colors.comment {
            for lc in &def.line_comments {
                if let Some(&first) = lc.start.as_bytes().first() {
                    mark(first);
                    line_comments.push(LineMarker {
                        start: lc.start.as_bytes().to_vec(),
                        column: lc.column,
                    });
                }
            }
            for (slot, bc) in blocks.iter_mut().zip(&def.block_comments) {
                if let Some(bc) = bc
                    && let (Some(&first), false) = (bc.start.as_bytes().first(), bc.end.is_empty())
                {
                    mark(first);
                    *slot = Some(BlockMarker {
                        start: bc.start.as_bytes().to_vec(),
                        end: bc.end.as_bytes().to_vec(),
                    });
                }
            }
        }
        if colors.single_quote {
            mark(b'\'');
        }
        if colors.double_quote {
            mark(b'"');
        }
        let if0_on = colors.if0;
        // ヒアドキュメントは色分けが有効かつ書式が `none` 以外のときのみ有効
        let heredoc = if colors.heredoc {
            match def.field(Field::Heredoc) {
                Some(Setting::Text(s)) if s == HEREDOC_PHP => Some(HeredocStyle::Php),
                Some(Setting::Text(s)) if s == HEREDOC_SHELL => Some(HeredocStyle::Shell),
                _ => None,
            }
        } else {
            None
        };
        if heredoc.is_some() {
            mark(b'<');
        }
        let needs_col = line_comments.iter().any(|l| l.column != 0) || if0_on || heredoc.is_some();

        let mut words = WordTable::default();
        let mut dash = false;
        if colors.keywords {
            for (k, name) in def.keywords.iter().take(SETS_PER_TYPE_MAX).enumerate() {
                if let Some(set) = table.set(name) {
                    add_set(&mut words, k as u8, set);
                    dash |= set.words.iter().any(|w| is_dashed_word(w.as_bytes()));
                }
            }
            words.finish();
        }

        let mut regexes = Vec::new();
        if colors.regex {
            for text in &def.regex_keywords {
                if let Some(rule) = compile_rule(text) {
                    regexes.push(rule);
                }
            }
        }

        Highlighter {
            line_comments,
            blocks,
            escape: def.string_escape,
            single_line: def.string_single_line,
            to_eol: def.string_to_eol,
            comment_on: colors.comment,
            single_on: colors.single_quote,
            double_on: colors.double_quote,
            number_on: colors.number,
            url_on: colors.url,
            words,
            dash,
            regexes,
            interest,
            needs_col,
            if0_on,
            heredoc,
            eol_mode,
        }
    }

    /// 何も色分けしないか(呼び出し不要で省略できる)
    pub fn is_inert(&self) -> bool {
        self.line_comments.is_empty()
            && self.blocks.iter().all(Option::is_none)
            && !self.single_on
            && !self.double_on
            && !self.number_on
            && !self.url_on
            && self.words.is_empty()
            && self.regexes.is_empty()
            && !self.if0_on
            && self.heredoc.is_none()
    }

    /// 行頭状態が前行から引き継がれる可能性があるか(ブロックコメント・複数行文字列・`#if 0`・
    /// ヒアドキュメントの有無)。なければ全行頭が `Normal` なので先頭から走査する必要はない
    pub fn spans_lines(&self) -> bool {
        let quotes = self.single_on || self.double_on;
        self.blocks.iter().any(Option::is_some)
            || self.if0_on
            || self.heredoc.is_some()
            || (quotes
                && (!self.single_line
                    || matches!(
                        self.escape,
                        StringEscape::C | StringEscape::Csharp | StringEscape::Python
                    )))
    }
}

fn add_set(words: &mut WordTable, index: u8, set: &KeywordSet) {
    for w in &set.words {
        words.add(index, set.ignore_case, w);
    }
}

/// 正規表現キーワードの定義からコンパイルする。色項目は色分け対象項目のみ許可する
fn compile_rule(text: &str) -> Option<RegexRule> {
    let kw = parse_regex_keyword(text)?;
    let hue = Hue::from_name(&kw.color)?;
    let source = if kw.ignore_case {
        format!("(?i){}", kw.pattern)
    } else {
        kw.pattern
    };
    let re = Regex::new(&source).ok()?;
    Some(RegexRule { re, hue })
}

/// タイプごとの `Highlighter` キャッシュ。必要時に遅延生成し、再構築は `TypeTable` の差し替えで行う
pub struct Highlighters {
    table: Arc<TypeTable>,
    slots: Vec<OnceLock<Arc<Highlighter>>>,
    /// 組み立てる `Highlighter` が行の終わりとして見る改行の範囲
    eol_mode: EolMode,
}

impl Highlighters {
    pub fn new(table: Arc<TypeTable>) -> Highlighters {
        Self::new_with(table, EolMode::Ascii)
    }

    /// 改行コード範囲を指定して作成する(生成するすべての `Highlighter` に同じ設定を渡す)
    pub fn new_with(table: Arc<TypeTable>, eol_mode: EolMode) -> Highlighters {
        let slots = (0..table.types().len()).map(|_| OnceLock::new()).collect();
        Highlighters {
            table,
            slots,
            eol_mode,
        }
    }

    /// タイプ `index` の色分けルールを返す。範囲外なら None
    pub fn get(&self, index: usize) -> Option<Arc<Highlighter>> {
        let slot = self.slots.get(index)?;
        let def = self.table.get(index)?;
        Some(
            slot.get_or_init(|| Arc::new(Highlighter::new_with(def, &self.table, self.eol_mode)))
                .clone(),
        )
    }
}

impl std::fmt::Debug for Highlighters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Highlighters")
            .field("types", &self.slots.len())
            .finish()
    }
}

impl PartialEq for Highlighters {
    fn eq(&self, other: &Self) -> bool {
        self.table == other.table && self.eol_mode == other.eol_mode
    }
}
