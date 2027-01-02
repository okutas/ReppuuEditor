//! 設定(`settings.toml`)の値、読み込み、書き換え。

use std::fmt::Write as _;

use reppuu_platform::{ColorItem, Palette, Theme};

use crate::items::{
    ITEMS, Item, Key, NAME_REPLACE_MAX, TYPE_LEVEL_KEYS, find_item, item_of, tables,
};
use crate::lang::{Id, Lang, builtin_text, language, text as table_text, tr};
use crate::toml::{Doc, EOL, Entry, LineKind, Scope, Value, render_string};

/// ファイル名簡易表示の置換ルール用テーブル配列名
const TABLE_NAME_REPLACE: &str = "name_replace";

/// ファイル名簡易表示の置換ルール 1 件(`from` を `to` に置換)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameRule {
    pub from: String,
    pub to: String,
}

/// 置換ルール配列を正規化する(置換前が空のものを除外し、上限件数で切り詰める)
fn clean_rules(rules: &[NameRule]) -> Vec<NameRule> {
    rules
        .iter()
        .filter(|r| !r.from.is_empty())
        .take(NAME_REPLACE_MAX)
        .cloned()
        .collect()
}

/// ファイル内の `[[name_replace]]` 配列
fn name_rules(doc: &Doc) -> Vec<NameRule> {
    let text_of = |block: &std::ops::Range<usize>, key: &str| {
        doc.block_find(block, key)
            .and_then(|i| match &doc.lines[i].kind {
                LineKind::Entry(e) => match &e.value {
                    Some(Value::Text(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            })
    };
    let rules: Vec<NameRule> = doc
        .array_blocks(TABLE_NAME_REPLACE)
        .iter()
        .map(|b| NameRule {
            from: text_of(b, "from").unwrap_or_default(),
            to: text_of(b, "to").unwrap_or_default(),
        })
        .collect();
    clean_rules(&rules)
}

/// 設定ファイル `text` 内の `[[name_replace]]` 配列を `rules` に差し替える。
/// 既存と同じなら変更しない。差分があれば既存の `[[name_replace]]` を全削除し、
/// ファイル末尾に新しい配列を追記する(他行は変更しない)。追記する説明言語は現在の UI 言語
pub fn edit_name_replace(text: &str, rules: &[NameRule]) -> String {
    edit_name_replace_in(text, rules, language())
}

/// `edit_name_replace` の本体(追記する説明言語を `lang` で指定)
pub(crate) fn edit_name_replace_in(text: &str, rules: &[NameRule], lang: Lang) -> String {
    let mut doc = Doc::parse(text);
    let wanted = clean_rules(rules);
    if name_rules(&doc) == wanted {
        return doc.to_text();
    }
    // 末尾から削除する。前のブロック範囲には次の見出し前の空行が含まれるため、削除後の行数でクランプする
    for block in doc.array_blocks(TABLE_NAME_REPLACE).into_iter().rev() {
        let end = block.end.min(doc.lines.len());
        doc.remove_block(block.start..end);
    }
    // 見出し前の説明コメントは、いずれの言語のものもファイルに存在しない場合のみ先頭見出しの前に追加する
    let mut help = if wanted.is_empty() || has_name_replace_help(&doc.to_text()) {
        String::new()
    } else {
        format!("{}\n", name_replace_help(lang))
    };
    for rule in &wanted {
        doc.append_text(&format!(
            "{}[[{TABLE_NAME_REPLACE}]]\nfrom = {}\nto = {}",
            std::mem::take(&mut help),
            render_string(&rule.from),
            render_string(&rule.to)
        ));
    }
    doc.to_text()
}

/// 説明文字列を持つ全言語
const NOTE_LANGS: [Lang; 2] = [Lang::Ja, Lang::En];

/// 説明コメント 1 行(先頭 `# ` と行末改行を付与して追記する)
pub(crate) fn push_note(out: &mut String, lang: Lang, id: Id) {
    let _ = write!(out, "# {}{EOL}", table_text(lang, id));
}

/// `[[name_replace]]` 見出し前に追記する説明コメント行(先頭 `# ` 付き)
fn name_replace_help(lang: Lang) -> String {
    format!("# {}", table_text(lang, Id::NoteNameReplaceHelp))
}

/// `text` 内に `[[name_replace]]` の説明行があるか(組み込み日英または現在の言語)
fn has_name_replace_help(text: &str) -> bool {
    NOTE_LANGS
        .iter()
        .map(|&lang| builtin_text(lang, Id::NoteNameReplaceHelp))
        .chain([tr(Id::NoteNameReplaceHelp)])
        .any(|help| text.contains(&format!("# {help}")))
}

/// 設定ファイル先頭の説明文字列 ID(新規作成時)
const FILE_HEADER: [Id; 2] = [Id::NoteSettingsHeader1, Id::NoteSettingsHeader2];

/// ライト・ダークテーマの色上書きテーブル名
const COLOR_TABLE_LIGHT: &str = "color_light";
const COLOR_TABLE_DARK: &str = "color_dark";

/// 色上書きテーブルの説明文字列 ID(新規作成時)
const COLOR_HELP: [Id; 4] = [
    Id::NoteColorHelp1,
    Id::NoteColorHelp2,
    Id::NoteColorHelp3,
    Id::NoteColorHelp4,
];

/// 全設定項目の値
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `ITEMS` と同一順序
    values: Vec<Value>,
    /// 上書き適用済みライトパレット
    light: Palette,
    /// 上書き適用済みダークパレット
    dark: Palette,
    /// ファイル名簡易表示の置換ルール(上から順に適用)
    name_replace: Vec<NameRule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            values: ITEMS.iter().map(Item::default_value).collect(),
            light: Palette::LIGHT,
            dark: Palette::DARK,
            name_replace: Vec::new(),
        }
    }
}

impl Settings {
    /// ファイル名簡易表示の置換ルール一覧
    pub fn name_replace(&self) -> &[NameRule] {
        &self.name_replace
    }

    /// 置換ルール一覧を更新する(置換前が空のものを除外し、上限件数で切り詰める)
    pub fn set_name_replace(&mut self, rules: &[NameRule]) {
        self.name_replace = clean_rules(rules);
    }

    /// テーマのカラーパレット(設定ファイルの上書き適用済み)
    pub fn palette(&self, theme: Theme) -> &Palette {
        match theme {
            Theme::Light => &self.light,
            Theme::Dark => &self.dark,
        }
    }

    /// テーマのカラーパレット項目 `name` を `item` に変更する。未知の名前なら何もせず false
    pub fn set_color(&mut self, theme: Theme, name: &str, item: ColorItem) -> bool {
        let palette = match theme {
            Theme::Light => &mut self.light,
            Theme::Dark => &mut self.dark,
        };
        match palette.item_mut(name) {
            Some(slot) => {
                *slot = item;
                true
            }
            None => false,
        }
    }

    pub fn get(&self, key: Key) -> &Value {
        &self.values[key as usize]
    }

    pub fn bool(&self, key: Key) -> bool {
        matches!(self.get(key), Value::Bool(true))
    }

    pub fn int(&self, key: Key) -> i64 {
        match self.get(key) {
            Value::Int(n) => *n,
            _ => 0,
        }
    }

    pub fn float(&self, key: Key) -> f64 {
        match self.get(key) {
            Value::Float(f) => *f,
            Value::Int(n) => *n as f64,
            _ => 0.0,
        }
    }

    /// 文字列および選択肢の値
    pub fn text(&self, key: Key) -> &str {
        match self.get(key) {
            Value::Text(s) => s,
            _ => "",
        }
    }

    /// 文字列配列の値
    pub fn list(&self, key: Key) -> &[String] {
        match self.get(key) {
            Value::List(items) => items,
            _ => &[],
        }
    }

    /// 値を更新する。不正値(型・範囲・選択肢外)なら何もせず false
    pub fn set(&mut self, key: Key, value: &Value) -> bool {
        match item_of(key).validate(value) {
            Some(v) => {
                self.values[key as usize] = v;
                true
            }
            None => false,
        }
    }
}

/// パース・検証エラーの種別
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// 構文エラーで行を解釈できない
    Unreadable,
    /// 既知キーだが値が不正(型・範囲・選択肢外)。既定値を維持する
    InvalidValue,
    /// 未知キー(破棄せず保持する)
    UnknownKey,
    /// 同一キーが重複出現。先頭を採用する
    DuplicateKey,
    /// ファイル読み込み失敗(ファイル未存在とは区別)
    ReadFailed,
    /// 言語ファイルの不正な文言(組み込み文言へフォールバック)
    InvalidText,
    /// 言語ファイルのサイズ超過(読み込みスキップ)
    TooLarge,
}

/// 発生した問題 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// 1 始まりの行番号(ファイル読み込み失敗時は 0)
    pub line: usize,
    pub kind: ProblemKind,
    /// `テーブル.キー`(構文エラー時は行テキスト、読み込み失敗時は OS エラー文字列)
    pub detail: String,
}

/// 設定読み込み結果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub settings: Settings,
    pub problems: Vec<Problem>,
}

/// 設定ファイル文字列をパースする。問題のある項目は既定値を維持し、`problems` に記録する
pub fn parse(text: &str) -> Loaded {
    let doc = Doc::parse(text);
    let mut settings = Settings::default();
    let mut problems = Vec::new();
    let mut seen = vec![false; ITEMS.len()];
    for (i, line) in doc.lines.iter().enumerate() {
        let number = i + 1;
        let mut problem = |kind, detail: String| {
            problems.push(Problem {
                line: number,
                kind,
                detail,
            });
        };
        match (&line.kind, &line.scope) {
            (LineKind::Bad, _) => problem(ProblemKind::Unreadable, line.text.trim().to_string()),
            (LineKind::Entry(entry), Scope::Table(table))
                if table == COLOR_TABLE_LIGHT || table == COLOR_TABLE_DARK =>
            {
                let palette = if table == COLOR_TABLE_LIGHT {
                    &mut settings.light
                } else {
                    &mut settings.dark
                };
                if let Some(kind) = apply_color_entry(palette, entry) {
                    problem(kind, format!("{table}.{}", entry.key));
                }
            }
            (LineKind::Entry(entry), Scope::Table(table)) => {
                let name = format!("{table}.{}", entry.key);
                let Some(item) = find_item(table, &entry.key) else {
                    problem(ProblemKind::UnknownKey, name);
                    continue;
                };
                let index = item.key as usize;
                if seen[index] {
                    problem(ProblemKind::DuplicateKey, name);
                    continue;
                }
                seen[index] = true;
                match entry.value.as_ref().and_then(|v| item.validate(v)) {
                    Some(v) => settings.values[index] = v,
                    None => problem(ProblemKind::InvalidValue, name),
                }
            }
            // 置換ルール配列内の 2 キー(値は配列としてまとめて読み込む)
            (LineKind::Entry(entry), Scope::Array(table))
                if table == TABLE_NAME_REPLACE && matches!(entry.key.as_str(), "from" | "to") => {}
            // テーブル外、またはテーブル配列内のキー
            (LineKind::Entry(entry), scope) => {
                let name = match scope {
                    Scope::Array(table) => format!("{table}.{}", entry.key),
                    _ => entry.key.clone(),
                };
                problem(ProblemKind::UnknownKey, name);
            }
            _ => {}
        }
    }
    settings.name_replace = name_rules(&doc);
    Loaded { settings, problems }
}

/// 色テーブルの 1 行を `palette` に適用する。無効(未知の名前・不正な値)なら問題種別を返す
fn apply_color_entry(palette: &mut Palette, entry: &Entry) -> Option<ProblemKind> {
    let Some(item) = palette.item_mut(&entry.key) else {
        return Some(ProblemKind::UnknownKey);
    };
    let ok = match &entry.value {
        Some(Value::Text(spec)) => item.apply_spec(spec),
        _ => false,
    };
    (!ok).then_some(ProblemKind::InvalidValue)
}

/// 色テーブルのみを抽出した読み込み結果
#[derive(Clone, Debug, PartialEq)]
pub struct ColorFile {
    /// 見出しが存在したテーマのパレット(既定値にファイル内容を適用したもの)。見出しが無ければ None
    pub light: Option<Palette>,
    pub dark: Option<Palette>,
    /// 色テーブル内で無効だった行(未知の名前・不正な値・構文エラー)の件数
    pub skipped: usize,
}

/// 色テーブル(`[color_light]`・`[color_dark]`)をパースする。他テーブル・キーは無視するため設定ファイルもそのまま渡せる
pub fn parse_color_file(text: &str) -> ColorFile {
    let doc = Doc::parse(text);
    let mut file = ColorFile {
        light: None,
        dark: None,
        skipped: 0,
    };
    for line in &doc.lines {
        let table = match (&line.kind, &line.scope) {
            (LineKind::Table(name), _) => {
                if name == COLOR_TABLE_LIGHT {
                    file.light.get_or_insert(Palette::LIGHT);
                } else if name == COLOR_TABLE_DARK {
                    file.dark.get_or_insert(Palette::DARK);
                }
                continue;
            }
            (_, Scope::Table(name)) if name == COLOR_TABLE_LIGHT => &mut file.light,
            (_, Scope::Table(name)) if name == COLOR_TABLE_DARK => &mut file.dark,
            _ => continue,
        };
        let Some(palette) = table else {
            continue;
        };
        let unusable = match &line.kind {
            LineKind::Entry(entry) => apply_color_entry(palette, entry).is_some(),
            LineKind::Bad => true,
            _ => false,
        };
        file.skipped += usize::from(unusable);
    }
    file
}

/// 色テーブル専用ファイルの出力文字列を生成する。両テーマの見出しを出力し、既定と異なる項目のみ記述する
pub fn color_file_text(light: &[(&str, ColorItem)], dark: &[(&str, ColorItem)]) -> String {
    let headers = format!("[{COLOR_TABLE_LIGHT}]{EOL}{EOL}[{COLOR_TABLE_DARK}]{EOL}");
    let text = edit_color_text(&headers, Theme::Light, light);
    edit_color_text(&text, Theme::Dark, dark)
}

/// 値更新時のエラー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidChange(pub Key);

/// 設定ファイル `text` 内の `changes` で指定した項目のみを更新する。
/// 既存項目は値部分のみ差し替え(コメント・未知キー・順序・インデントを維持)、
/// 未存在項目は該当テーブル末尾(テーブルも無ければファイル末尾)に追記する。
/// 結果が同値の行には触れない。出力は UTF-8(BOM なし)・CRLF
pub fn edit_text(text: &str, changes: &[(Key, Value)]) -> Result<String, InvalidChange> {
    let mut doc = Doc::parse(text);
    for (key, value) in changes {
        let item = item_of(*key);
        let value = item.validate(value).ok_or(InvalidChange(*key))?;
        match doc.find_entry(item.table, item.name) {
            Some(i) => {
                let same = matches!(
                    &doc.lines[i].kind,
                    LineKind::Entry(e) if e.value.as_ref().and_then(|v| item.validate(v)).as_ref() == Some(&value)
                );
                if !same {
                    doc.replace_value(i, &value.render());
                }
            }
            None => doc.insert_entry(item.table, item.name, &value.render()),
        }
    }
    Ok(doc.to_text())
}

/// 設定ファイル `text` のテーマ `theme` の色テーブルについて `changes`(色項目名と新値)のみを更新する。
/// 既定色との差分のみ出力し、既定色に戻った項目は行を削除する(テーブル見出しは維持)。
/// 未知の名前は出力しない。他行(コメント・未知キー)には触れない。出力は UTF-8(BOM なし)・CRLF
pub fn edit_color_text(text: &str, theme: Theme, changes: &[(&str, ColorItem)]) -> String {
    let (table, base) = match theme {
        Theme::Light => (COLOR_TABLE_LIGHT, &Palette::LIGHT),
        Theme::Dark => (COLOR_TABLE_DARK, &Palette::DARK),
    };
    let mut doc = Doc::parse(text);
    for (name, item) in changes {
        let Some(default) = base.item(name) else {
            continue;
        };
        let spec = item.spec_from(default);
        match (doc.find_entry(table, name), spec.is_empty()) {
            (Some(i), true) => doc.remove_entry(i),
            (Some(i), false) => {
                let rendered = Value::Text(spec).render();
                let same = matches!(&doc.lines[i].kind, LineKind::Entry(e)
                    if e.value.as_ref().is_some_and(|v| v.render() == rendered));
                if !same {
                    doc.replace_value(i, &rendered);
                }
            }
            (None, true) => {}
            (None, false) => doc.insert_entry(table, name, &Value::Text(spec).render()),
        }
    }
    doc.to_text()
}

/// 設定ファイル新規作成時の内容を返す。全項目を既定値と短い説明コメント付きで出力する(説明言語は現在の UI 言語)
pub fn new_file_text() -> String {
    new_file_text_in(language())
}

/// `new_file_text` の本体(説明言語を `lang` で指定)
pub(crate) fn new_file_text_in(lang: Lang) -> String {
    let mut out = String::new();
    for id in FILE_HEADER {
        push_note(&mut out, lang, id);
    }
    for table in tables() {
        let shown = |i: &&Item| i.table == table && !TYPE_LEVEL_KEYS.contains(&i.key);
        // タイプ別設定へ移行した項目のみのテーブル(`[edit]`・`[wrap]`)は出力しない
        if !ITEMS.iter().any(|i| shown(&i)) {
            continue;
        }
        out.push_str(EOL);
        let _ = write!(out, "[{table}]{EOL}");
        for item in ITEMS.iter().filter(shown) {
            push_note(&mut out, lang, item.comment);
            let _ = write!(
                out,
                "# {}{}{EOL}",
                table_text(lang, Id::NoteValue),
                item.value_hint(lang)
            );
            let _ = write!(
                out,
                "{} = {}{EOL}",
                item.name,
                item.default_value().render()
            );
        }
    }
    for table in [COLOR_TABLE_LIGHT, COLOR_TABLE_DARK] {
        out.push_str(EOL);
        if table == COLOR_TABLE_LIGHT {
            for id in COLOR_HELP {
                push_note(&mut out, lang, id);
            }
        }
        let _ = write!(out, "[{table}]{EOL}");
    }
    out
}

#[cfg(test)]
#[path = "../../../test/config/unit/settings/tests.rs"]
mod tests;
