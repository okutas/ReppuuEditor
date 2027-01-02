//! 言語ファイル(組み込み UI 文言の上書きと言語追加)の一覧取得・読み込み・検証・ひな形生成。
//!
//! 配置先はベースフォルダー配下の `lang` フォルダー。`ja.toml`・`en.toml` は組み込みの日本語・英語の上書き用、
//! それ以外は追加言語として扱い、拡張子を除いたファイル名を言語 ID とする。形式は設定ファイルと同じ TOML で、
//! `[language]`(追加言語の `name`・`base`)と `[text]`(文言キーと文字列)を持つ。

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::files::decode;
use crate::items::{LANGUAGE_AUTO, LANGUAGE_CHOICES, LANGUAGE_EN, LANGUAGE_JA};
use crate::lang::{
    ID_COUNT, IDS, Id, Lang, all_names, builtin_text, file_text, language, placeholder_numbers,
    resolve_language, set_file_texts, set_language, tr,
};
use crate::settings::{Problem, ProblemKind, push_note};
use crate::toml::{Doc, EOL, Entry, LineKind, Scope, Value, render_string};

/// 言語ファイルの拡張子
const LANGUAGE_FILE_EXT: &str = "toml";
/// 言語ファイルサイズの上限(バイト)
const LANGUAGE_FILE_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// 追加言語数の上限(ファイル名昇順で上限を超えた分は無視する)
const ADDED_LANGUAGES_MAX: usize = 20;
/// 言語 ID(ファイル名)の文字数上限
const LANGUAGE_NAME_MAX_CHARS: usize = 32;
/// 表示名の文字数上限
const DISPLAY_NAME_MAX_CHARS: usize = 64;
/// 文言 1 件の文字数上限
const TEXT_MAX_CHARS: usize = 4000;

/// テーブル名とキー名
const TABLE_LANGUAGE: &str = "language";
const TABLE_TEXT: &str = "text";
const KEY_NAME: &str = "name";
const KEY_BASE: &str = "base";

/// ひな形の先頭コメント
const TEMPLATE_HEADER: [Id; 4] = [
    Id::LanguageFileHeader1,
    Id::LanguageFileHeader2,
    Id::LanguageFileHeader3,
    Id::LanguageFileHeader4,
];
/// ひな形で無効化(コメントアウト)する文言行の接頭辞
const COMMENT_MARK: &str = "# ";

/// 追加言語 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedLanguage {
    /// 言語 ID(拡張子を除いたファイル名。設定値に使用する)
    pub id: String,
    /// 表示名
    pub name: String,
    /// ファイルに未定義の文言のフォールバック言語
    pub base: Lang,
}

/// 言語ファイルのパース結果
struct ParsedLanguage {
    /// 表示名(組み込み上書きファイルや無効値の場合は None)
    name: Option<String>,
    /// ファイルに未定義の文言のフォールバック言語
    base: Lang,
    /// 検証済みの文言
    texts: Vec<(Id, String)>,
    problems: Vec<Problem>,
}

/// 使用する言語と読み込んだ言語ファイルの内容
#[derive(Clone, Debug, PartialEq)]
pub struct LanguageLoad {
    lang: Lang,
    /// 使用言語の ID
    id: String,
    /// 追加言語の表示名(組み込み言語の場合は None)
    name: Option<String>,
    texts: Vec<(Id, String)>,
    report: LanguageReport,
}

/// 言語ファイル読み込み時に起動時通知する内容
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LanguageReport {
    /// 使用言語ファイルで読めなかった箇所(ファイルパスと問題一覧)
    pub problems: Option<(PathBuf, Vec<Problem>)>,
    /// 設定で指定された言語ファイルが存在しない場合(設定値とパス)
    pub missing: Option<(String, PathBuf)>,
}

/// 現在使用中の言語 ID と、追加言語の場合の表示名
static IN_USE: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);

/// 追加言語 ID として妥当か(英数字・`-`・`_` の 1〜32 文字。`auto` は不可)
pub(crate) fn valid_language_name(name: &str) -> bool {
    (1..=LANGUAGE_NAME_MAX_CHARS).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !name.eq_ignore_ascii_case(LANGUAGE_AUTO)
}

/// 言語 ID `id` に対応するファイル名
pub fn language_file_name(id: &str) -> String {
    format!("{id}.{LANGUAGE_FILE_EXT}")
}

/// フォルダー `dir` 内の追加言語ファイルを列挙する(ID とパス。ファイル名昇順で上限まで)
fn added_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(LANGUAGE_FILE_EXT))
            {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_string();
            // 組み込み言語ファイルは上書き用であり、追加言語としては扱わない
            let added = valid_language_name(&id)
                && !LANGUAGE_CHOICES.iter().any(|c| c.eq_ignore_ascii_case(&id));
            (added && path.is_file()).then_some((id, path))
        })
        .collect();
    files.sort_by_cached_key(|(id, _)| id.to_ascii_lowercase());
    files.truncate(ADDED_LANGUAGES_MAX);
    files
}

/// フォルダー `dir` 内の追加言語一覧を返す(ファイル名昇順)。中身が読めない場合は ID を表示名にする
pub fn list_languages(dir: &Path) -> Vec<AddedLanguage> {
    added_files(dir)
        .into_iter()
        .map(|(id, path)| {
            let (name, base) = read_language_text(&path).map_or((None, Lang::En), |text| {
                let (name, base, _) = header_of(&Doc::parse(&text));
                (name, base)
            });
            AddedLanguage {
                name: name.unwrap_or_else(|| id.clone()),
                id,
                base,
            }
        })
        .collect()
}

/// 言語ファイルを文字列として読み込む。読めない場合やサイズ超過時は `Problem` を返す
fn read_language_text(path: &Path) -> Result<String, Problem> {
    let problem = |kind, detail: String| Problem {
        line: 0,
        kind,
        detail,
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(LANGUAGE_FILE_MAX_BYTES + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| problem(ProblemKind::ReadFailed, e.to_string()))?;
    if bytes.len() as u64 > LANGUAGE_FILE_MAX_BYTES {
        return Err(problem(ProblemKind::TooLarge, String::new()));
    }
    Ok(decode(&bytes))
}

/// `[language]` テーブルから表示名・`base` と重複キーの問題一覧を抽出する
fn header_of(doc: &Doc) -> (Option<String>, Lang, Vec<Problem>) {
    let mut name: Option<&Entry> = None;
    let mut base: Option<&Entry> = None;
    let mut duplicates = Vec::new();
    for (i, line) in doc.lines.iter().enumerate() {
        let (LineKind::Entry(entry), Scope::Table(table)) = (&line.kind, &line.scope) else {
            continue;
        };
        if table != TABLE_LANGUAGE {
            continue;
        }
        let slot = match entry.key.as_str() {
            KEY_NAME => &mut name,
            KEY_BASE => &mut base,
            _ => continue,
        };
        if slot.is_some() {
            duplicates.push(Problem {
                line: i + 1,
                kind: ProblemKind::DuplicateKey,
                detail: format!("{table}.{}", entry.key),
            });
        } else {
            *slot = Some(entry);
        }
    }
    let text_of = |entry: Option<&Entry>| match entry.and_then(|e| e.value.as_ref()) {
        Some(Value::Text(s)) => Some(s.clone()),
        _ => None,
    };
    let name = text_of(name)
        .filter(|n| !n.trim().is_empty() && n.chars().count() <= DISPLAY_NAME_MAX_CHARS);
    let base = match text_of(base) {
        Some(b) if b.eq_ignore_ascii_case(LANGUAGE_JA) => Lang::Ja,
        _ => Lang::En,
    };
    (name, base, duplicates)
}

/// 指定文言が妥当か検証する。`builtin` は組み込み文言
fn usable_text(text: &str, builtin: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= TEXT_MAX_CHARS
        && placeholder_numbers(text).all(|n| placeholder_numbers(builtin).any(|b| b == n))
        // 改行とタブは組み込み文言に含まれる場合のみ許可し、他の制御文字は不可
        && text
            .chars()
            .filter(|c| c.is_control())
            .all(|c| matches!(c, '\n' | '\t') && builtin.contains(c))
}

/// 言語ファイルをパースする。`overriding` は組み込み上書きファイルならその言語
/// (`[language]` は無視)、追加言語ファイルなら None
fn parse_language_file(text: &str, overriding: Option<Lang>) -> ParsedLanguage {
    let doc = Doc::parse(text);
    let (name, base, mut problems) = match overriding {
        Some(lang) => (None, lang, Vec::new()),
        None => header_of(&doc),
    };
    // 文言キー名から ID を二分探索するためのソート済みテーブル
    let mut names: Vec<(&str, Id)> = all_names()
        .iter()
        .copied()
        .zip(IDS.iter().copied())
        .collect();
    names.sort_unstable_by_key(|(name, _)| *name);
    let mut seen = vec![false; ID_COUNT];
    let mut texts = Vec::new();
    for (i, line) in doc.lines.iter().enumerate() {
        let mut problem = |kind, detail: String| {
            problems.push(Problem {
                line: i + 1,
                kind,
                detail,
            });
        };
        let entry = match (&line.kind, &line.scope) {
            (LineKind::Bad, _) => {
                problem(ProblemKind::Unreadable, line.text.trim().to_string());
                continue;
            }
            (LineKind::Entry(entry), Scope::Table(table)) if table == TABLE_TEXT => entry,
            _ => continue,
        };
        // 未知のキー名は読み飛ばす(バージョン差で文言が増減するため)
        let Ok(at) = names.binary_search_by_key(&entry.key.as_str(), |(name, _)| *name) else {
            continue;
        };
        let id = names[at].1;
        if std::mem::replace(&mut seen[id as usize], true) {
            problem(ProblemKind::DuplicateKey, entry.key.clone());
            continue;
        }
        match &entry.value {
            Some(Value::Text(value)) if usable_text(value, builtin_text(base, id)) => {
                texts.push((id, value.clone()));
            }
            _ => problem(ProblemKind::InvalidText, entry.key.clone()),
        }
    }
    problems.sort_by_key(|p| p.line);
    ParsedLanguage {
        name,
        base,
        texts,
        problems,
    }
}

/// ファイル `path` を読み込んでパースする。失敗時は文言なし・`overriding`(追加言語は英語)を返す
fn load_file(path: &Path, overriding: Option<Lang>) -> ParsedLanguage {
    match read_language_text(path) {
        Ok(text) => parse_language_file(&text, overriding),
        Err(problem) => ParsedLanguage {
            name: None,
            base: overriding.unwrap_or(Lang::En),
            texts: Vec::new(),
            problems: vec![problem],
        },
    }
}

/// 問題があればファイルパスと組にして返す
fn problems_of(path: PathBuf, problems: Vec<Problem>) -> Option<(PathBuf, Vec<Problem>)> {
    (!problems.is_empty()).then_some((path, problems))
}

/// 設定値 `ui.language`(`setting`)から使用言語を決定し、対応するファイルを読み込む。
/// `dir` は言語フォルダー(配置先が無ければ None でファイルは読まない)。
/// 指定された追加言語ファイルが存在しない場合は「OS に従う」と同じルールで決定する
pub fn load_language(dir: Option<&Path>, setting: &str, os_is_japanese: bool) -> LanguageLoad {
    let mut missing = None;
    let builtin = LANGUAGE_CHOICES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(setting));
    if let Some(dir) = dir
        && !builtin
        && valid_language_name(setting)
    {
        let found = added_files(dir)
            .into_iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(setting));
        match found {
            Some((id, path)) => {
                let parsed = load_file(&path, None);
                return LanguageLoad {
                    lang: parsed.base,
                    name: Some(parsed.name.unwrap_or_else(|| id.clone())),
                    id,
                    texts: parsed.texts,
                    report: LanguageReport {
                        problems: problems_of(path, parsed.problems),
                        missing: None,
                    },
                };
            }
            None => {
                missing = Some((setting.to_string(), dir.join(language_file_name(setting))));
            }
        }
    }
    let lang = resolve_language(setting, os_is_japanese);
    let id = builtin_id(lang);
    let (texts, problems) = dir
        .map(|dir| dir.join(language_file_name(id)))
        .filter(|path| path.is_file())
        .map_or_else(
            || (Vec::new(), None),
            |path| {
                let parsed = load_file(&path, Some(lang));
                (parsed.texts, problems_of(path, parsed.problems))
            },
        );
    LanguageLoad {
        lang,
        id: id.to_string(),
        name: None,
        texts,
        report: LanguageReport { problems, missing },
    }
}

impl LanguageLoad {
    /// 決定した言語と文言を適用する。戻り値は通知用のレポート(通知メッセージ自体はこの後で生成する)
    pub fn apply(self) -> LanguageReport {
        set_language(self.lang);
        set_file_texts(self.texts);
        *IN_USE.lock().unwrap_or_else(PoisonError::into_inner) = Some((self.id, self.name));
        self.report
    }
}

/// 組み込み言語の ID
fn builtin_id(lang: Lang) -> &'static str {
    match lang {
        Lang::Ja => LANGUAGE_JA,
        Lang::En => LANGUAGE_EN,
    }
}

/// 現在使用中の言語の `(ID, 表示名)` を返す
pub fn language_in_use() -> (String, String) {
    let in_use = IN_USE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let (id, name) = in_use.unwrap_or_else(|| (builtin_id(language()).to_string(), None));
    let name = name.unwrap_or_else(|| {
        let label = match language() {
            Lang::Ja => Id::SettingLanguageJa,
            Lang::En => Id::SettingLanguageEn,
        };
        tr(label).to_string()
    });
    (id, name)
}

/// 言語ファイルのひな形を生成する。現在使用中の言語の文言を定義順に出力する。`name` は表示名。
/// 言語ファイルで上書き中の行以外は、先頭に `# ` を付けてコメントアウトする
pub fn language_template(name: &str) -> String {
    let lang = language();
    let mut out = String::new();
    for id in TEMPLATE_HEADER {
        push_note(&mut out, lang, id);
    }
    out.push_str(EOL);
    let _ = write!(out, "[{TABLE_LANGUAGE}]{EOL}");
    let _ = write!(out, "{KEY_NAME} = {}{EOL}", render_string(name));
    let _ = write!(out, "{KEY_BASE} = {}{EOL}", render_string(builtin_id(lang)));
    out.push_str(EOL);
    let _ = write!(out, "[{TABLE_TEXT}]{EOL}");
    let mut group = None;
    for &id in IDS {
        let key = id.name();
        // キー名の先頭セグメントが変わる箇所に空行を入れる
        let prefix = key.split('.').next();
        if group.is_some_and(|g| g != prefix) {
            out.push_str(EOL);
        }
        group = Some(prefix);
        let (mark, value) = match file_text(id) {
            Some(text) => ("", text),
            None => (COMMENT_MARK, builtin_text(lang, id)),
        };
        let _ = write!(
            out,
            "{mark}{} = {}{EOL}",
            render_string(key),
            render_string(value)
        );
    }
    out
}

#[cfg(test)]
#[path = "../../../test/config/unit/langfile/tests.rs"]
mod tests;
