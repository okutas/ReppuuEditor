//! タグジャンプ行の解析。キャレットのある行から、開くファイルと行・桁を抽出する。
//!
//! 対応形式:
//! - 結果行 `パス(行,桁)  [文字コード]: 中身`、他エディタの出力形式（`パス(行,桁):` `パス (行)` `パス 行 桁` `パス 行` `パス`）
//! - ファイル別出力形式の `・(行,桁): 中身`（上へ遡って最も近い `■"パス"` 行のファイル）と、`■"パス"` 行
//! - `#include "名前"`・`#include <名前>`（現在の文書と同じフォルダ）
//! - 相対パス（上へ遡って最も近い `◎"フォルダ"` 行を基準にする。無ければ現在の文書のフォルダ）
//!
//! 行・桁の候補（`(数字,数字)` `(数字)` `空白 数字 空白 数字` `空白 数字`）は行頭側から順に探索し、
//! 候補の手前をパスとして実在する最初の候補を採用する。どの候補でも存在しなければ、行全体をファイル名として試す。
//! ファイル存在確認は関数で、先行行の参照は `TagContext` で受け取る（どちらも差し替え可能）。

use std::path::{Path, PathBuf};

use reppuu_core::{CharCode, EolMode, is_eol_with};

use super::output::{FILE_MARK, FOLDER_MARK, ITEM_MARK, QUOTE};

/// 解析対象行の最大長（文字）
pub const TAG_LINE_MAX_CHARS: usize = 4000;
/// 試行する行・桁候補数の上限（候補ごとにファイル存在確認を行うため）
const CANDIDATES_MAX: usize = 64;
/// インクルード行の先頭キーワード
const INCLUDE_WORD: &str = "#include";
/// 長いパスのプレフィックス（除去して扱う）
const VERBATIM_PREFIX: &str = r"\\?\";
/// 長いパスのプレフィックスのネットワーク版（`\\` に変換する）
const VERBATIM_UNC_PREFIX: &str = r"\\?\UNC\";

/// 解析したジャンプ先
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagTarget {
    /// 存在確認済みのファイルパス
    pub path: PathBuf,
    /// 行（1 始まり）。無ければファイル先頭
    pub line: Option<usize>,
    /// 桁（1 始まり。行頭からの文字数）
    pub col: Option<usize>,
    /// 行に記載されていた文字コード
    pub charset: Option<CharCode>,
}

/// 現在行より上の見出し行を参照するインターフェース
pub trait TagContext {
    /// 上へ遡って最も近い `■` で始まる行（無ければ `None`）
    fn file_header(&mut self) -> Option<String>;
    /// 上へ遡って最も近い `◎` で始まる行（無ければ `None`）
    fn folder_header(&mut self) -> Option<String>;
}

/// 1 行ずつ上へ辿って見出し行を探す `TagContext`。`prev_line(k)` は現在行から k 行上の行（k は 1 始まり。先頭より上は `None`）
pub struct ScanUp<F> {
    prev_line: F,
}

impl<F: FnMut(usize) -> Option<String>> ScanUp<F> {
    pub fn new(prev_line: F) -> Self {
        ScanUp { prev_line }
    }

    fn find(&mut self, mark: char) -> Option<String> {
        let mut k = 1;
        while let Some(line) = (self.prev_line)(k) {
            if line.starts_with(mark) {
                return Some(line);
            }
            k += 1;
        }
        None
    }
}

impl<F: FnMut(usize) -> Option<String>> TagContext for ScanUp<F> {
    fn file_header(&mut self) -> Option<String> {
        self.find(FILE_MARK)
    }

    fn folder_header(&mut self) -> Option<String> {
        self.find(FOLDER_MARK)
    }
}

/// 行・桁の候補
struct Candidate {
    /// パスの終了位置（行内のバイト位置）
    path_end: usize,
    /// 候補の直後（行内のバイト位置）
    after: usize,
    line: usize,
    col: Option<usize>,
}

/// 相対パスを解決し、ファイル存在確認を行うリゾルバ
struct Resolver<'a, C: ?Sized> {
    doc_dir: Option<&'a Path>,
    ctx: &'a mut C,
    exists: &'a dyn Fn(&Path) -> bool,
    /// 相対パスの基準フォルダ（`◎` 行があればそのフォルダ、無ければ現在の文書のフォルダ）。1 度だけ解決する
    base: Option<Option<PathBuf>>,
}

impl<C: TagContext + ?Sized> Resolver<'_, C> {
    fn base(&mut self) -> Option<PathBuf> {
        if self.base.is_none() {
            let from_header = self
                .ctx
                .folder_header()
                .and_then(|l| parse_header(&l, FOLDER_MARK))
                .map(|(p, _)| PathBuf::from(clean_path(&p)));
            let base = from_header.or_else(|| self.doc_dir.map(Path::to_path_buf));
            self.base = Some(base);
        }
        self.base.clone().flatten()
    }

    /// 行に記載されたパスを、実在するフルパスに解決する（無ければ `None`）
    fn resolve(&mut self, raw: &str) -> Option<PathBuf> {
        let cleaned = clean_path(raw);
        if cleaned.is_empty() {
            return None;
        }
        let path = Path::new(&cleaned);
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.base()?.join(path)
        };
        (self.exists)(&full).then_some(full)
    }
}

/// `line`（キャレットのある行）を解析し、ジャンプ先を返す。解析できない・ファイルが存在しない場合は `None`。
/// `doc_dir` は現在の文書のフォルダ（無題なら `None`）、`exists` はファイル存在確認関数
pub fn parse_tag_line<C: TagContext + ?Sized>(
    line: &str,
    doc_dir: Option<&Path>,
    ctx: &mut C,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<TagTarget> {
    parse_tag_line_with(line, doc_dir, ctx, exists, EolMode::Ascii)
}

/// `parse_tag_line` に改行判定モードの指定を追加した版（行末改行を除去する際、`Unicode` なら NEL・LS・PS も除去する）
pub fn parse_tag_line_with<C: TagContext + ?Sized>(
    line: &str,
    doc_dir: Option<&Path>,
    ctx: &mut C,
    exists: &dyn Fn(&Path) -> bool,
    mode: EolMode,
) -> Option<TagTarget> {
    let trimmed = line.trim_end_matches(|c: char| is_eol_with(c.encode_utf8(&mut [0; 4]), mode));
    let line = truncate_chars(trimmed, TAG_LINE_MAX_CHARS);
    let head = line.trim_start();
    let mut r = Resolver {
        doc_dir,
        ctx,
        exists,
        base: None,
    };
    if head.starts_with(ITEM_MARK) {
        return parse_item_line(head, &mut r);
    }
    if head.starts_with(FILE_MARK) {
        let (path, charset) = parse_header(head, FILE_MARK)?;
        return Some(TagTarget {
            path: r.resolve(&path)?,
            line: None,
            col: None,
            charset,
        });
    }
    if head.starts_with(INCLUDE_WORD) {
        return parse_include_line(head, &mut r);
    }
    for c in find_candidates(line) {
        if let Some(path) = r.resolve(&line[..c.path_end]) {
            return Some(TagTarget {
                path,
                line: Some(c.line.max(1)),
                col: c.col.map(|n| n.max(1)),
                charset: parse_charset(&line[c.after..]),
            });
        }
    }
    // 行・桁の無い形式: 行全体をファイル名として試す
    let whole = line
        .trim_matches(|c: char| c.is_whitespace() || c == QUOTE)
        .trim_end_matches(':');
    Some(TagTarget {
        path: r.resolve(whole)?,
        line: None,
        col: None,
        charset: None,
    })
}

/// ファイル別出力形式の結果行 `・(行,桁): 中身`
fn parse_item_line<C: TagContext + ?Sized>(
    head: &str,
    r: &mut Resolver<'_, C>,
) -> Option<TagTarget> {
    let rest = head.strip_prefix(ITEM_MARK)?;
    let blanks = rest.len() - rest.trim_start_matches(is_blank).len();
    let c = paren_at(rest.as_bytes(), blanks, rest)?;
    let header = r.ctx.file_header()?;
    let (path, charset) = parse_header(&header, FILE_MARK)?;
    Some(TagTarget {
        path: r.resolve(&path)?,
        line: Some(c.line.max(1)),
        col: c.col.map(|n| n.max(1)),
        charset,
    })
}

/// `#include "名前"`・`#include <名前>`。現在の文書のフォルダ基準で探す
fn parse_include_line<C: TagContext + ?Sized>(
    head: &str,
    r: &mut Resolver<'_, C>,
) -> Option<TagTarget> {
    let rest = head.strip_prefix(INCLUDE_WORD)?.trim_start();
    let close = match rest.chars().next()? {
        '"' => '"',
        '<' => '>',
        _ => return None,
    };
    let inner = &rest[1..];
    let name = &inner[..inner.find(close)?];
    let cleaned = clean_path(name);
    let path = Path::new(&cleaned);
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        r.doc_dir?.join(path)
    };
    (r.exists)(&full).then_some(TagTarget {
        path: full,
        line: None,
        col: None,
        charset: None,
    })
}

/// `■"パス"  [文字コード]`・`◎"フォルダ"` 行を解析し、パスと記載文字コードを返す
fn parse_header(line: &str, mark: char) -> Option<(String, Option<CharCode>)> {
    let rest = line.trim_start().strip_prefix(mark)?.trim_start();
    let rest = rest.strip_prefix(QUOTE)?;
    let end = rest.find(QUOTE)?;
    Some((rest[..end].to_string(), parse_charset(&rest[end + 1..])))
}

/// 文字列の先頭（空白の後）にある `[文字コード]` を解析する。「UTF-8 BOM付」のように後ろに語が続いていてもよい
fn parse_charset(after: &str) -> Option<CharCode> {
    let inner = after.trim_start().strip_prefix('[')?;
    let name = inner[..inner.find(']')?].split_whitespace().next()?;
    CharCode::from_name(name)
}

/// 前後の空白と引用符を除き、長いパスのプレフィックスを外す
fn clean_path(raw: &str) -> String {
    let t = raw.trim_matches(|c: char| c.is_whitespace() || c == QUOTE);
    if let Some(rest) = t.strip_prefix(VERBATIM_UNC_PREFIX) {
        format!(r"\\{rest}")
    } else if let Some(rest) = t.strip_prefix(VERBATIM_PREFIX) {
        rest.to_string()
    } else {
        t.to_string()
    }
}

/// 先頭の `max` 文字まで
fn truncate_chars(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn is_blank_byte(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// 行・桁の候補を行頭側から順に収集する
fn find_candidates(line: &str) -> Vec<Candidate> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    for i in 0..b.len() {
        if out.len() >= CANDIDATES_MAX {
            break;
        }
        let found = match b[i] {
            b'(' => paren_at(b, i, line),
            // 空白列は先頭位置からのみ判定する
            c if is_blank_byte(c) && (i == 0 || !is_blank_byte(b[i - 1])) => blank_at(b, i, line),
            _ => None,
        };
        out.extend(found);
    }
    out
}

/// `b[i]` が `(` の位置から、`(数字,数字)` または `(数字)` を解析する
fn paren_at(b: &[u8], i: usize, line: &str) -> Option<Candidate> {
    if b.get(i) != Some(&b'(') {
        return None;
    }
    let (first, j) = number_at(b, i + 1, line)?;
    match b.get(j)? {
        b')' => Some(Candidate {
            path_end: i,
            after: j + 1,
            line: first,
            col: None,
        }),
        b',' => {
            let (second, k) = number_at(b, j + 1, line)?;
            (b.get(k) == Some(&b')')).then_some(Candidate {
                path_end: i,
                after: k + 1,
                line: first,
                col: Some(second),
            })
        }
        _ => None,
    }
}

/// 空白列の先頭 `b[i]` から、`空白 数字 空白 数字` または `空白 数字` を解析する。
/// 数字の後ろは行末・空白・`:` のいずれか（`file 2nd.txt` の `2` は拾わない）
fn blank_at(b: &[u8], i: usize, line: &str) -> Option<Candidate> {
    let j = skip_blanks(b, i);
    let (first, k) = number_at(b, j, line)?;
    if !ends_number(b, k) {
        return None;
    }
    let m = skip_blanks(b, k);
    if m > k
        && let Some((second, n)) = number_at(b, m, line)
        && ends_number(b, n)
    {
        return Some(Candidate {
            path_end: i,
            after: n,
            line: first,
            col: Some(second),
        });
    }
    Some(Candidate {
        path_end: i,
        after: k,
        line: first,
        col: None,
    })
}

/// 数字列の直後の文字として許容するもの
fn ends_number(b: &[u8], at: usize) -> bool {
    match b.get(at) {
        None => true,
        Some(&c) => is_blank_byte(c) || c == b':',
    }
}

fn skip_blanks(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|&c| is_blank_byte(c)) {
        i += 1;
    }
    i
}

/// `b[i]` から始まる 1 桁以上の数字列を読み、数値と次の位置を返す。オーバーフロー時は `None`
fn number_at(b: &[u8], i: usize, line: &str) -> Option<(usize, usize)> {
    let mut j = i;
    while b.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    if j == i {
        return None;
    }
    Some((line[i..j].parse().ok()?, j))
}
