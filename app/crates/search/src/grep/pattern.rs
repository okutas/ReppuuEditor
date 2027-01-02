//! 対象ファイル・除外ファイル・除外フォルダ欄の解析と、ファイル名照合。
//!
//! - 対象ファイル欄: ワイルドカードを `,` `;` 空白で区切って指定する。先頭が `!` なら除外ファイル、`#` なら除外フォルダ
//! - 除外ファイル・除外フォルダ欄: `;` で区切って指定する（除外ファイルを正規表現にする場合は `,` と空白も区切りになる）
//! - `"` で囲むと、区切り文字を含む名前を 1 項目として扱える
//! - 照合は名前のみに対して大文字小文字を区別せずに行う。除外は対象より優先する

use std::path::Path;

use fancy_regex::Regex;

use super::fields::{UnclosedQuote, split_fields};

/// 対象ファイル欄が空のときに使用するパターン
pub const DEFAULT_TARGET: &str = "*.*";

/// 対象ファイル欄で除外ファイルを示す接頭辞
const EXCLUDE_FILE_MARK: char = '!';
/// 対象ファイル欄で除外フォルダを示す接頭辞
const EXCLUDE_DIR_MARK: char = '#';
/// 項目区切り（すべての欄で使用可能）
const FIELD_SEPARATOR: char = ';';
/// 見出しなどで項目を連結する際の区切り
const DISPLAY_SEPARATOR: &str = " ";

/// フィルタ欄の構文エラー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterError {
    /// 引用符が閉じていない
    UnclosedQuote,
    /// パターンにフォルダ区切り文字が含まれている
    FolderSeparator,
    /// 除外ファイルの正規表現が不正
    ExcludeRegex,
}

impl From<UnclosedQuote> for FilterError {
    fn from(_: UnclosedQuote) -> Self {
        FilterError::UnclosedQuote
    }
}

/// 対象ファイル欄（および正規表現モードの除外ファイル欄）の区切り文字: `,` `;` 空白
fn is_list_separator(c: char) -> bool {
    c == ',' || c == FIELD_SEPARATOR || c.is_whitespace()
}

/// 大小無視比較のための文字正規化
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// ワイルドカード（`*` は 0 文字以上、`?` は 1 文字）パターン 1 件
#[derive(Clone, Debug)]
struct Wildcard {
    /// 入力された元の文字列
    source: String,
    /// 大小を正規化した文字配列
    folded: Vec<char>,
    /// すべての名前に一致するか（`*.*`。拡張子の無い名前にも一致する）
    match_all: bool,
}

impl Wildcard {
    fn new(source: &str) -> Wildcard {
        let folded: Vec<char> = source.chars().map(fold).collect();
        let match_all = source == DEFAULT_TARGET;
        Wildcard {
            source: source.to_string(),
            folded,
            match_all,
        }
    }

    /// 大小を正規化した名前に一致するか
    fn matches(&self, name: &[char]) -> bool {
        self.match_all || wildcard_match(&self.folded, name)
    }
}

/// `pattern` が `text` 全体に一致するか（どちらも正規化済みの文字配列）
fn wildcard_match(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    // 直近の `*` の次のパターン位置と、その `*` が一致させた分の次のテキスト位置
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p + 1, t));
            p += 1;
        } else if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            // 直近の `*` にもう 1 文字消費させてやり直す
            p = sp;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// パターンにフォルダ区切り文字が含まれるか
fn has_folder_separator(pattern: &str) -> bool {
    pattern.contains(['\\', '/'])
}

/// 対象ファイル・除外ファイル・除外フォルダのフィルタ条件。構築後は不変（スレッド間で共有可能）
#[derive(Clone, Debug)]
pub struct FileFilter {
    includes: Vec<Wildcard>,
    exclude_files: Vec<Wildcard>,
    /// 除外ファイルの正規表現（フルパスに対して照合）
    exclude_regexes: Vec<Regex>,
    /// 正規表現の元文字列（見出し表示用）
    exclude_regex_sources: Vec<String>,
    exclude_dirs: Vec<Wildcard>,
}

impl FileFilter {
    /// 3 つの入力欄から構築する。
    /// `exclude_regex` が真のとき、除外ファイル欄の各項目を正規表現として解釈する
    /// （対象ファイル欄の `!` 項目は常にワイルドカード）
    pub fn parse(
        target: &str,
        exclude_files: &str,
        exclude_dirs: &str,
        exclude_regex: bool,
    ) -> Result<FileFilter, FilterError> {
        let mut f = FileFilter {
            includes: Vec::new(),
            exclude_files: Vec::new(),
            exclude_regexes: Vec::new(),
            exclude_regex_sources: Vec::new(),
            exclude_dirs: Vec::new(),
        };
        for field in split_fields(target, is_list_separator)? {
            if let Some(rest) = field.strip_prefix(EXCLUDE_FILE_MARK) {
                push_wildcard(&mut f.exclude_files, rest)?;
            } else if let Some(rest) = field.strip_prefix(EXCLUDE_DIR_MARK) {
                push_wildcard(&mut f.exclude_dirs, rest)?;
            } else {
                push_wildcard(&mut f.includes, &field)?;
            }
        }
        if f.includes.is_empty() {
            f.includes.push(Wildcard::new(DEFAULT_TARGET));
        }
        if exclude_regex {
            for field in split_fields(exclude_files, is_list_separator)? {
                // 部分一致・大文字小文字区別なし
                let re = Regex::new(&format!("(?i)(?:{field})"))
                    .map_err(|_| FilterError::ExcludeRegex)?;
                f.exclude_regexes.push(re);
                f.exclude_regex_sources.push(field);
            }
        } else {
            for field in split_fields(exclude_files, |c| c == FIELD_SEPARATOR)? {
                push_wildcard(&mut f.exclude_files, &field)?;
            }
        }
        for field in split_fields(exclude_dirs, |c| c == FIELD_SEPARATOR)? {
            push_wildcard(&mut f.exclude_dirs, &field)?;
        }
        Ok(f)
    }

    /// ファイル（名前 `name`、フルパス `full_path`）を検索対象に含めるか
    pub fn accepts_file(&self, name: &str, full_path: &Path) -> bool {
        let folded: Vec<char> = name.chars().map(fold).collect();
        if !self.includes.iter().any(|w| w.matches(&folded)) {
            return false;
        }
        if self.exclude_files.iter().any(|w| w.matches(&folded)) {
            return false;
        }
        if !self.exclude_regexes.is_empty() {
            let path = full_path.to_string_lossy();
            // 実行時エラー（バックトラック上限超過など）は一致なしとして扱う
            if self
                .exclude_regexes
                .iter()
                .any(|re| re.is_match(&path).unwrap_or(false))
            {
                return false;
            }
        }
        true
    }

    /// フォルダ（名前 `name`）を走査から除外するか
    pub fn excludes_dir(&self, name: &str) -> bool {
        if self.exclude_dirs.is_empty() {
            return false;
        }
        let folded: Vec<char> = name.chars().map(fold).collect();
        self.exclude_dirs.iter().any(|w| w.matches(&folded))
    }

    /// 対象ファイルパターンをそのまま並べた文字列（見出し用）
    pub fn target_text(&self) -> String {
        join_sources(&self.includes)
    }

    /// 除外ファイルパターンを並べた文字列（見出し用。無ければ空）
    pub fn exclude_files_text(&self) -> String {
        let mut parts: Vec<&str> = self
            .exclude_files
            .iter()
            .map(|w| w.source.as_str())
            .collect();
        parts.extend(self.exclude_regex_sources.iter().map(String::as_str));
        parts.join(DISPLAY_SEPARATOR)
    }

    /// 除外フォルダパターンを並べた文字列（見出し用。無ければ空）
    pub fn exclude_dirs_text(&self) -> String {
        join_sources(&self.exclude_dirs)
    }
}

/// 空でなければフォルダ区切りを検証し、ワイルドカードとして追加する
fn push_wildcard(list: &mut Vec<Wildcard>, pattern: &str) -> Result<(), FilterError> {
    // `; ` の後ろの空白など、項目の前後の空白は名前に含めない
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Ok(());
    }
    if has_folder_separator(pattern) {
        return Err(FilterError::FolderSeparator);
    }
    list.push(Wildcard::new(pattern));
    Ok(())
}

fn join_sources(list: &[Wildcard]) -> String {
    let parts: Vec<&str> = list.iter().map(|w| w.source.as_str()).collect();
    parts.join(DISPLAY_SEPARATOR)
}
