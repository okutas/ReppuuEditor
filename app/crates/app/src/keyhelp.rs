//! キーワードヘルプのロジック(UI 非依存): 辞書の読み込み・検索、表示行の組み立て、右クリックメニューへの項目追加、
//! タイプ別設定ページの一覧操作。バックグラウンド読み込み・共有・検索タイミングは `keyhelp_ui.rs` が担う。
//!
//! 辞書の書式は 1 行 1 項目の `単語[,単語...] /// 訳語`(区切りは行内で最初の ` /// `)。先頭が `;` の行はコメント、
//! 訳語中の `\n` は改行、`\x5C` は `\` に展開する(左から 1 回だけ走査)。1 行目は辞書の説明(項目としても解析する)。

use std::collections::HashMap;
use std::path::Path;

use reppuu_config::{Id, plain_label, tr};
use reppuu_core::Decoder;
use reppuu_platform::PopupItem;
use reppuu_syntax::{Field, KEYWORD_DICTS_MAX, KEYWORD_HELP_MENU_BOTTOM, KEYWORD_HELP_MENU_NONE};
use reppuu_ui::{HelpLine, HelpLineKind};

use crate::keymap::AppCommand;

/// 項目の語と訳語の区切り(前後の空白を含む 5 文字)
const SEPARATOR: &str = " /// ";
/// 語の区切り
const WORD_SEPARATOR: char = ',';
/// コメント行の先頭文字
const COMMENT_MARK: char = ';';
/// 1 行(改行を除く)の長さの上限(UTF-8 バイト数)。超過した行は破棄する
pub(crate) const LINE_MAX_BYTES: usize = 10_240;
/// 前方一致で返す語数の上限
pub(crate) const PREFIX_MAX: usize = 10;
/// 訳語内の改行・`\` のエスケープ表記
const ESCAPE_NEWLINE: &str = "\\n";
const ESCAPE_BACKSLASH: &str = "\\x5C";

/// 辞書の項目 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DictEntry {
    /// 語(書いた順。引くときは ASCII の英字の大文字・小文字を区別しない)
    pub words: Vec<String>,
    /// 訳語(`\n`・`\x5C` を展開した後の文字列。改行を含むことがある)
    pub translation: String,
    /// 辞書ファイル内の行番号(1 始まり)
    pub line: usize,
}

/// 読んだ辞書
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Dict {
    /// 1 行目の説明(先頭の `;` と空白を除いた文字列)
    pub description: String,
    pub entries: Vec<DictEntry>,
    /// 語(ASCII 英字を小文字化したキー)から最初に現れる項目のインデックスへの索引
    index: HashMap<String, usize>,
}

/// 辞書ファイルのバイト列を、ファイルオープン時の自動判別と同じ規則でデコードする
pub(crate) fn decode_dict_bytes(bytes: &[u8]) -> String {
    let mut decoder = Decoder::new(reppuu_core::detect(bytes).code);
    let mut out = String::new();
    decoder.decode(bytes, true, &mut out);
    out
}

/// 文字列を行に分割する(CRLF・LF・CR をいずれも区切りとし、末尾の区切り後に空行を作らない)
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// 訳語の `\n` を改行に、`\x5C` を `\` に展開する(左から 1 回だけ走査し、展開後の `\` を後続文字と再結合しない。
/// 小文字の `\x5c` は変換しない)
pub(crate) fn unescape_translation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(after) = tail.strip_prefix(ESCAPE_NEWLINE) {
            out.push('\n');
            rest = after;
        } else if let Some(after) = tail.strip_prefix(ESCAPE_BACKSLASH) {
            out.push('\\');
            rest = after;
        } else {
            out.push('\\');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// 1 行を項目として解析する。コメント・区切りなし・語が空・長さ上限超過の行は None
fn parse_entry(line: &str, number: usize) -> Option<DictEntry> {
    if line.len() > LINE_MAX_BYTES || line.starts_with(COMMENT_MARK) {
        return None;
    }
    let (head, tail) = line.split_once(SEPARATOR)?;
    let words: Vec<String> = head
        .split(WORD_SEPARATOR)
        .map(|w| w.trim_matches([' ', '\t']).to_string())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }
    Some(DictEntry {
        words,
        translation: unescape_translation(tail),
        line: number,
    })
}

/// 辞書テキスト 1 行目の説明: 先頭の `;` と空白を除いた文字列(行がなければ空)
pub(crate) fn description_of(text: &str) -> String {
    split_lines(text)
        .first()
        .map(|l| {
            l.trim_start_matches(|c: char| c == COMMENT_MARK || c.is_whitespace())
                .trim_end()
                .to_string()
        })
        .unwrap_or_default()
}

impl Dict {
    /// 辞書テキストを解析する
    pub(crate) fn parse(text: &str) -> Dict {
        let lines = split_lines(text);
        let description = description_of(text);
        let entries: Vec<DictEntry> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| parse_entry(l, i + 1))
            .collect();
        let mut index = HashMap::new();
        for (n, entry) in entries.iter().enumerate() {
            for word in &entry.words {
                index.entry(word.to_ascii_lowercase()).or_insert(n);
            }
        }
        Dict {
            description,
            entries,
            index,
        }
    }

    /// 語 `word` に一致する項目(ASCII の英字の大文字・小文字は区別しない。同じ語が複数あれば前の行)
    pub(crate) fn exact(&self, word: &str) -> Option<&DictEntry> {
        self.index
            .get(&word.to_ascii_lowercase())
            .map(|&n| &self.entries[n])
    }

    /// 前方が `prefix` に一致する語を持つ項目を辞書の順に最大 `max` 件返す(語はその項目内で最初に一致したもの)
    pub(crate) fn prefix(&self, prefix: &str, max: usize) -> Vec<(&str, &DictEntry)> {
        let want = prefix.to_ascii_lowercase();
        let mut out = Vec::new();
        for entry in &self.entries {
            if out.len() >= max {
                break;
            }
            let found = entry.words.iter().find(|w| {
                w.len() >= want.len()
                    && w.as_bytes()[..want.len()].eq_ignore_ascii_case(want.as_bytes())
            });
            if let Some(word) = found {
                out.push((word.as_str(), entry));
            }
        }
        out
    }
}

/// 検索方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LookupKind {
    /// 語に一致するもの(1 つ)
    Exact,
    /// 前方一致(辞書の順に最大 `PREFIX_MAX` 件)
    Prefix,
}

/// 当たった 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DictHit {
    /// 辞書のインデックス(検索対象スライス内の位置)
    pub dict: usize,
    /// 当たった語(辞書に書いてある綴り)
    pub word: String,
    pub translation: String,
    /// 辞書ファイル内の行番号(1 始まり)
    pub line: usize,
}

/// 辞書一覧 `dicts`(先頭ほど優先)から `query` を検索する。`all` が真なら全辞書の一致結果を辞書順で返し、
/// 偽なら最初に一致した辞書のみ返す。前方一致は全体で最大 `PREFIX_MAX` 件
pub(crate) fn lookup(dicts: &[&Dict], query: &str, kind: LookupKind, all: bool) -> Vec<DictHit> {
    let mut out: Vec<DictHit> = Vec::new();
    for (n, dict) in dicts.iter().enumerate() {
        let before = out.len();
        match kind {
            LookupKind::Exact => {
                if let Some(entry) = dict.exact(query) {
                    // 当たった語は、辞書に書いてある綴り
                    let word = entry
                        .words
                        .iter()
                        .find(|w| w.eq_ignore_ascii_case(query))
                        .map_or_else(|| query.to_string(), Clone::clone);
                    out.push(DictHit {
                        dict: n,
                        word,
                        translation: entry.translation.clone(),
                        line: entry.line,
                    });
                }
            }
            LookupKind::Prefix => {
                let room = PREFIX_MAX.saturating_sub(out.len());
                for (word, entry) in dict.prefix(query, room) {
                    out.push(DictHit {
                        dict: n,
                        word: word.to_string(),
                        translation: entry.translation.clone(),
                        line: entry.line,
                    });
                }
            }
        }
        if !all && out.len() > before {
            break;
        }
    }
    out
}

/// 表示枠に出力する行を構築する。`names` は `dicts` と同じ順の辞書ファイル名。`with_names` が真なら
/// 一致した辞書ごとにファイル名行を付け、`show_word` が真なら訳語の上に一致語行(太字)を出す。
/// 訳語は改行ごとに別行へ分割する
pub(crate) fn help_lines(
    hits: &[DictHit],
    names: &[String],
    show_word: bool,
    with_names: bool,
) -> Vec<HelpLine> {
    let mut out = Vec::new();
    let mut last_dict = None;
    for hit in hits {
        if with_names && last_dict != Some(hit.dict) {
            last_dict = Some(hit.dict);
            out.push(HelpLine {
                kind: HelpLineKind::DictName,
                text: names.get(hit.dict).cloned().unwrap_or_default(),
            });
        }
        if show_word {
            out.push(HelpLine {
                kind: HelpLineKind::Word,
                text: hit.word.clone(),
            });
        }
        for text in hit.translation.split('\n') {
            out.push(HelpLine {
                kind: HelpLineKind::Plain,
                text: text.to_string(),
            });
        }
    }
    out
}

/// 「説明をコピー」でクリップボードにコピーする文字列: 表示中の訳語(辞書名行・一致語行は除く)を
/// 項目間で改行区切りに連結したもの
pub(crate) fn copy_text(hits: &[DictHit]) -> String {
    hits.iter()
        .map(|h| h.translation.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- 右クリックのメニュー ----

/// 説明表示中に右クリックメニューへ項目を追加する位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuPlace {
    /// 追加しない
    None,
    /// 既存項目の先頭
    Top,
    /// 既存項目の末尾
    Bottom,
}

impl MenuPlace {
    /// 設定の値(`none`・`top`・`bottom`。知らない値は先頭)から
    pub(crate) fn from_setting(value: &str) -> MenuPlace {
        match value {
            KEYWORD_HELP_MENU_NONE => MenuPlace::None,
            KEYWORD_HELP_MENU_BOTTOM => MenuPlace::Bottom,
            _ => MenuPlace::Top,
        }
    }
}

/// 右クリックメニューに「説明をコピー」「辞書を開く」を区切り線付きで追加する。
/// `items` と `commands` は同じインデックスで対応する(区切り線のコマンドは None)。追加しない設定ならそのまま返す
pub(crate) fn add_menu_items(
    place: MenuPlace,
    items: Vec<PopupItem>,
    commands: Vec<Option<AppCommand>>,
) -> (Vec<PopupItem>, Vec<Option<AppCommand>>) {
    let added_items = [
        PopupItem::new(tr(Id::MenuCopyKeywordHelp).to_string(), false),
        PopupItem::new(tr(Id::MenuOpenKeywordDict).to_string(), false),
    ];
    let added_commands = [
        Some(AppCommand::CopyKeywordHelp),
        Some(AppCommand::OpenKeywordDict),
    ];
    match place {
        MenuPlace::None => (items, commands),
        MenuPlace::Top => {
            let mut out_items: Vec<PopupItem> = added_items.into_iter().collect();
            let mut out_commands: Vec<Option<AppCommand>> = added_commands.into_iter().collect();
            out_items.push(PopupItem::separator());
            out_commands.push(None);
            out_items.extend(items);
            out_commands.extend(commands);
            (out_items, out_commands)
        }
        MenuPlace::Bottom => {
            let (mut out_items, mut out_commands) = (items, commands);
            out_items.push(PopupItem::separator());
            out_commands.push(None);
            out_items.extend(added_items);
            out_commands.extend(added_commands);
            (out_items, out_commands)
        }
    }
}

// ---- タイプごとの設定 ----

/// タイプのキーワードヘルプの設定
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeywordHelpView {
    /// 「キーワードヘルプを使う」
    pub enabled: bool,
    /// 辞書のファイル(設定に書いたまま。上ほど先に引く)
    pub dicts: Vec<String>,
    /// 一致後も後続の辞書を検索する
    pub all: bool,
    /// 当たった語も出す
    pub show_word: bool,
    /// 選択した文字を前方一致で引く
    pub prefix: bool,
    pub menu: MenuPlace,
}

impl KeywordHelpView {
    pub(crate) fn from_values(v: &reppuu_config::TypeValues, dicts: &[String]) -> Self {
        Self {
            enabled: v.bool(Field::KeywordHelp),
            dicts: dicts.to_vec(),
            all: v.bool(Field::KeywordHelpAll),
            show_word: v.bool(Field::KeywordHelpShowWord),
            prefix: v.bool(Field::KeywordHelpPrefix),
            menu: MenuPlace::from_setting(v.text(Field::KeywordHelpMenu)),
        }
    }
}

// ---- タイプ別設定のページの辞書の一覧 ----

/// 一覧の 1 行(パス・説明)の並びの番号
pub(crate) const COL_PATH: usize = 0;
pub(crate) const COL_DESCRIPTION: usize = 1;

/// 一覧に行を追加できない理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowError {
    /// 辞書が 20 個に達している
    Full,
    /// 同じパスの辞書がある
    Duplicate,
}

/// 辞書のパスを比べるための形(前後の空白を除き、英字の大文字と小文字を区別しない)
fn path_key(path: &str) -> String {
    path.trim().to_lowercase()
}

/// 一覧(パス・説明の行)にパス `path` の行を追加できるか判定する。`replacing` は更新対象の行番号で、
/// 重複検査の対象から除外する
pub(crate) fn check_new_row(
    rows: &[Vec<String>],
    path: &str,
    replacing: Option<usize>,
) -> Result<(), RowError> {
    let key = path_key(path);
    let others = rows
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != replacing);
    if replacing.is_none() && rows.len() >= KEYWORD_DICTS_MAX {
        return Err(RowError::Full);
    }
    if others
        .clone()
        .any(|(_, r)| r.get(COL_PATH).is_some_and(|p| path_key(p) == key))
    {
        return Err(RowError::Duplicate);
    }
    Ok(())
}

/// エラー通知メッセージ
pub(crate) fn row_error_text(error: RowError) -> &'static str {
    match error {
        RowError::Full => tr(Id::KeywordDictLimit),
        RowError::Duplicate => tr(Id::KeywordDictDuplicate),
    }
}

/// 一覧の行 `row`(入力欄の値)を検証し、追加不可なら通知メッセージを返す。パスが空の行は追加できない。
/// `replacing` は更新対象の行番号
pub(crate) fn check_row(
    rows: &[Vec<String>],
    row: &[String],
    replacing: Option<usize>,
) -> Option<String> {
    let path = row.get(COL_PATH).map_or("", |p| p.trim());
    if path.is_empty() {
        return Some(tr(Id::KeywordDictEmpty).to_string());
    }
    check_new_row(rows, path, replacing)
        .err()
        .map(|e| row_error_text(e).to_string())
}

/// ページ一覧の行(パス・説明)から設定保存用の辞書パス配列を作る(説明は含めず、空のパスは除外する)
pub(crate) fn paths_of_rows(rows: &[Vec<String>]) -> Vec<String> {
    rows.iter()
        .filter_map(|r| r.get(COL_PATH))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// 辞書のファイル名(一覧・表示枠の辞書名行に表示する名前)。ファイル名が取得できなければパスをそのまま返す
pub(crate) fn dict_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// ラベルからアクセスキー記号などを除いた名前(ダイアログのタイトル)
pub(crate) fn browse_title() -> String {
    plain_label(tr(Id::KeywordDictBrowseTitle))
}

#[cfg(test)]
#[path = "../../../test/app/unit/keyhelp/tests.rs"]
mod tests;
