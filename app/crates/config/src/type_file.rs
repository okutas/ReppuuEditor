//! タイプ 1 件分のファイル(エクスポート・インポート用)の生成と読み込み。ウィンドウは作らない。
//!
//! 形式は `types.toml` と同一で、`[[type]]` 1 件と使用中のキーワードセットの `[[keywords]]` を含む。
//! インポート時は既存 `types.toml` にタイプとセットを追記するか、指定タイプの `[[type]]` ブロックを置換する。
//! 他のブロックとコメントには触れない。

use reppuu_syntax::{
    DEFAULT_ID, KEYWORD_SET_NAME_MAX, KEYWORD_SETS_MAX, KeywordSet, Overlay, TYPES_MAX, TypeDef,
    TypeTable,
};

use crate::lang::{Id, language};
use crate::settings::{ProblemKind, Settings, push_note};
use crate::toml::{Doc, EOL, LineKind, Value};
use crate::types::{
    find_type_block, keyword_block_text, materialize_type_order, parse_types, read_type_block,
    resolve_type, type_block_text,
};

/// 行コメント桁指定キー(3 つ)
const COLUMN_KEYS: [&str; 3] = [
    "line_comment_column",
    "line_comment2_column",
    "line_comment3_column",
];
/// 無効なキーワードセット項目の問題詳細接頭辞
const SET_PROBLEM_PREFIX: &str = "keywords.";

/// 読み込んだタイプ 1 件分のファイル内容
#[derive(Clone, Debug, PartialEq)]
pub struct TypeFile {
    /// ファイルの指定値を、`id` が組み込みならその既定に、非組み込みなら空のタイプ定義に重ねたもの
    pub def: TypeDef,
    /// ファイル内で内容を持つキーワードセット
    pub sets: Vec<KeywordSet>,
    /// 無効でスキップした値の数
    pub skipped: usize,
}

/// タイプファイル読み込み失敗の理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeFileError {
    /// 有効な `[[type]]` が存在しない
    NoType,
    /// `[[type]]` が 2 件以上存在する
    ManyTypes,
}

/// インポート先
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportTarget {
    /// 新規タイプとして追加する
    New,
    /// 指定 `id` のタイプを上書きする
    Overwrite(String),
}

/// インポートによる書き換え結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeImport {
    /// 更新後の `types.toml` 内容
    pub text: String,
    /// インポートされたタイプの `id`
    pub id: String,
    /// 内容が空または上限超過のため参照を外したセット名
    pub dropped_sets: Vec<String>,
    /// 無効でスキップした値の数
    pub skipped: usize,
}

/// 新規タイプを追加できるか(無効化中の組み込みタイプも上限数に含める)
pub fn can_add_type(table: &TypeTable) -> bool {
    let added = table.types().iter().filter(|t| !t.builtin).count();
    TypeTable::builtin().types().len() + added < TYPES_MAX
}

/// `[[type]]` 1 ブロック分の出力文字列。行コメント桁が 0 の場合も明示的に出力する(インポート先の組み込み桁が残らないようにするため)
fn full_type_block(def: &TypeDef, settings: &Settings) -> String {
    let block = type_block_text(def, &resolve_type(def, settings));
    let mut doc = Doc::parse(&block);
    let Some(range) = doc.array_blocks("type").into_iter().next() else {
        return block;
    };
    let mut end = range.end;
    for (n, key) in COLUMN_KEYS.into_iter().enumerate() {
        if def.line_comments[n].column == 0 {
            doc.block_insert(&(range.start..end), key, &Value::Int(0).render());
            end += 1;
        }
    }
    doc.to_text()
}

/// テーブルの `index` 番目のタイプをエクスポートするファイル内容を返す。範囲外なら None
pub fn type_export_text(table: &TypeTable, settings: &Settings, index: usize) -> Option<String> {
    let def = table.get(index)?;
    let mut out = String::new();
    push_note(&mut out, language(), Id::NoteTypeExportHeader);
    out.push_str(EOL);
    out.push_str(&full_type_block(def, settings));
    for set in def.keywords.iter().filter_map(|name| table.set(name)) {
        out.push_str(EOL);
        out.push_str(&keyword_block_text(set, language()));
    }
    Some(out)
}

/// タイプファイルをパースする
pub fn read_type_file(text: &str) -> Result<TypeFile, TypeFileError> {
    let doc = Doc::parse(text);
    let blocks = doc.array_blocks("type");
    let block = match blocks.as_slice() {
        [] => return Err(TypeFileError::NoType),
        [block] => block,
        _ => return Err(TypeFileError::ManyTypes),
    };
    let (patch, type_skipped) = read_type_block(&doc, block);
    let patch = patch.ok_or(TypeFileError::NoType)?;
    let id = patch.id.clone();
    let table = TypeTable::build(&Overlay {
        types: vec![patch],
        ..Overlay::default()
    });
    let def = table
        .index_of_id(&id)
        .and_then(|i| table.get(i))
        .cloned()
        .ok_or(TypeFileError::NoType)?;
    let loaded = parse_types(text);
    let set_problems = loaded
        .problems
        .iter()
        .filter(|p| {
            matches!(
                p.kind,
                ProblemKind::InvalidValue | ProblemKind::DuplicateKey
            ) && p.detail.starts_with(SET_PROBLEM_PREFIX)
        })
        .count();
    let unreadable = doc.lines.iter().filter(|l| l.kind == LineKind::Bad).count();
    Ok(TypeFile {
        def,
        sets: loaded.overlay.sets,
        skipped: type_skipped + set_problems + unreadable,
    })
}

/// `doc` 内のテーブル配列 `name` の各ブロックから、キー `key` の文字列値を取り出す
fn block_texts<'a>(doc: &'a Doc, name: &str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    doc.array_blocks(name).into_iter().filter_map(move |block| {
        let i = doc.block_find(&block, key)?;
        match &doc.lines[i].kind {
            LineKind::Entry(e) => match &e.value {
                Some(Value::Text(s)) => Some(s.trim().to_string()),
                _ => None,
            },
            _ => None,
        }
    })
}

/// 使用済み `id`: テーブル内のもの・`types.toml` 記述分(無効含む)・組み込みのもの
fn used_ids(doc: &Doc, table: &TypeTable) -> Vec<String> {
    let builtin = TypeTable::builtin();
    table
        .types()
        .iter()
        .chain(builtin.types())
        .map(|t| t.id.clone())
        .chain(block_texts(doc, "type", "id"))
        .collect()
}

/// 使用済みセット名: テーブル内のもの・`types.toml` 記述分(無効や改名元含む)・組み込みのもの
fn used_set_names(doc: &Doc, table: &TypeTable) -> Vec<String> {
    let builtin = TypeTable::builtin();
    table
        .sets()
        .iter()
        .chain(builtin.sets())
        .map(|s| s.name.clone())
        .chain(block_texts(doc, "keywords", "name"))
        .chain(block_texts(doc, "keywords", "builtin"))
        .collect()
}

/// 未使用の `id` を採番する。`base` が使用済みなら `base2`, `base3`, …
fn unused_id(base: &str, used: &[String]) -> String {
    let mut id = base.to_string();
    let mut n = 2;
    while used.contains(&id) {
        id = format!("{base}{n}");
        n += 1;
    }
    id
}

/// 未使用のセット名を採番する。`base` が使用済みなら `base(2)`, `base(3)`, …。
/// 最大長を超える場合は `base` の末尾を切り詰める
fn unused_set_name(base: &str, used: &[String]) -> String {
    let cut = |len: usize| base.chars().take(len).collect::<String>();
    let mut name = cut(KEYWORD_SET_NAME_MAX);
    let mut n = 2;
    while used.contains(&name) {
        let suffix = format!("({n})");
        name = format!("{}{suffix}", cut(KEYWORD_SET_NAME_MAX - suffix.len()));
        n += 1;
    }
    name
}

/// 語リストと大小区別フラグを、読み込み時と同じ規則で正規化して比較する
fn same_words(a: &KeywordSet, b: &KeywordSet) -> bool {
    let normalized = |s: &KeywordSet| KeywordSet::from_text("", s.ignore_case, &s.words.join(" "));
    normalized(a) == normalized(b)
}

/// インポート対象タイプが使うセットの割り当て計画
struct SetPlan {
    /// タイプの `keywords` に出力するセット名
    names: Vec<String>,
    /// 新規追加するセット
    added: Vec<KeywordSet>,
    dropped: Vec<String>,
}

/// インポート対象タイプが使うセットを既存セットに調整する(既存セットは変更しない)
fn plan_sets(file: &TypeFile, doc: &Doc, table: &TypeTable) -> SetPlan {
    let mut used = used_set_names(doc, table);
    let mut plan = SetPlan {
        names: Vec::new(),
        added: Vec::new(),
        dropped: Vec::new(),
    };
    let mut wanted: Vec<&String> = Vec::new();
    for name in &file.def.keywords {
        if !wanted.contains(&name) {
            wanted.push(name);
        }
    }
    for name in wanted {
        let written = file.sets.iter().find(|s| &s.name == name);
        let current = table.set(name);
        let chosen = match (written, current) {
            (None, Some(_)) => Some(name.clone()),
            (None, None) => None,
            (Some(w), Some(c)) if same_words(w, c) => Some(name.clone()),
            (Some(w), _) if table.sets().len() + plan.added.len() < KEYWORD_SETS_MAX => {
                // ファイル内の他セット名と衝突させない
                let mut avoid = used.clone();
                avoid.extend(
                    file.sets
                        .iter()
                        .filter(|s| &s.name != name)
                        .map(|s| s.name.clone()),
                );
                let new_name = unused_set_name(name, &avoid);
                used.push(new_name.clone());
                plan.added.push(KeywordSet {
                    name: new_name.clone(),
                    ..w.clone()
                });
                Some(new_name)
            }
            (Some(_), _) => None,
        };
        match chosen {
            Some(name) => plan.names.push(name),
            None => plan.dropped.push(name.clone()),
        }
    }
    plan
}

/// `[[type]]` の見出しから最終エントリ末尾までを `block` で置換する(後続のコメント・空行は保持)
fn replace_type_block(doc: &mut Doc, range: std::ops::Range<usize>, block: &str) {
    let end = range
        .clone()
        .rev()
        .find_map(|i| match &doc.lines[i].kind {
            LineKind::Entry(e) => Some(i + e.continues + 1),
            _ => None,
        })
        .unwrap_or(range.start + 1);
    let new = Doc::parse(block).lines;
    doc.lines.splice(range.start..end, new);
}

/// 読み込んだ `file` を `types.toml` の `text`(テーブル `table`)の `target` へインポートする。
/// 対象が無い・追加不可・結果に該当タイプが現れない場合は None
pub fn import_type(
    file: &TypeFile,
    text: &str,
    table: &TypeTable,
    settings: &Settings,
    target: &ImportTarget,
) -> Option<TypeImport> {
    let current_doc = Doc::parse(text);
    let mut def = file.def.clone();
    let current = match target {
        ImportTarget::New => {
            if !can_add_type(table) {
                return None;
            }
            def.id = unused_id(&file.def.id, &used_ids(&current_doc, table));
            if def.extensions.trim().is_empty() {
                def.extensions.clone_from(&def.id);
            }
            None
        }
        ImportTarget::Overwrite(id) => {
            let current = table.index_of_id(id).and_then(|i| table.get(i))?;
            def.id.clone_from(id);
            if id == DEFAULT_ID {
                // 「基本」タイプの表示名と拡張子は変更しない
                def.name.clone_from(&current.name);
                def.name_en.clone_from(&current.name_en);
                def.extensions.clone_from(&current.extensions);
            } else if def.extensions.trim().is_empty() {
                def.extensions.clone_from(&current.extensions);
            }
            Some(current)
        }
    };
    // 組み込みタイプを上書きする際、ファイルに英語名が無ければ空文字を明示して組み込み名が残らないようにする
    if current.is_some_and(|c| c.builtin) && def.name_en.is_none() {
        def.name_en = Some(String::new());
    }
    let plan = plan_sets(file, &current_doc, table);
    def.keywords = plan.names;
    let block = full_type_block(&def, settings);
    let mut doc = match target {
        ImportTarget::New => {
            let mut doc = Doc::parse(&materialize_type_order(text, table));
            doc.append_text(&block);
            doc
        }
        ImportTarget::Overwrite(id) => {
            let mut doc = current_doc;
            // 未記述の組み込みタイプは、判定順が変わらないよう順序を明示化してから置換する
            if id != DEFAULT_ID && find_type_block(&doc, id).is_none() {
                doc = Doc::parse(&materialize_type_order(text, table));
            }
            match find_type_block(&doc, id) {
                Some(range) => replace_type_block(&mut doc, range, &block),
                None => doc.append_text(&block),
            }
            doc
        }
    };
    for set in &plan.added {
        doc.append_text(&keyword_block_text(set, language()));
    }
    let text = doc.to_text();
    parse_types(&text).table().index_of_id(&def.id)?;
    Some(TypeImport {
        text,
        id: def.id,
        dropped_sets: plan.dropped,
        skipped: file.skipped,
    })
}

#[cfg(test)]
#[path = "../../../test/config/unit/type_file/tests.rs"]
mod tests;
