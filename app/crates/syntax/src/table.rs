//! タイプ定義テーブル(組み込みタイプに `types.toml` の内容を重ねたもの)

use crate::builtin::{builtin_sets, builtin_types};
use crate::name_match::{extension_matches, has_output_token};
use crate::typedef::{BlockComment, ColorSwitches, LineComment, Setting, StringEscape, TypeDef};
use crate::words::KeywordSet;
use crate::{DEFAULT_ID, FIELD_COUNT, KEYWORD_SETS_MAX, TYPES_MAX};

/// `types.toml` の `[[type]]` 1 件。指定された項目のみ Some
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypePatch {
    pub id: String,
    pub name: Option<String>,
    pub name_en: Option<String>,
    pub extensions: Option<String>,
    /// 行コメントの始まりと桁
    pub line_comment: [Option<String>; 3],
    pub line_comment_column: [Option<u32>; 3],
    /// ブロックコメント。`Some(None)` は無効化(削除)を表す
    pub block_comment: [Option<Option<BlockComment>>; 2],
    pub string_escape: Option<StringEscape>,
    pub string_single_line: Option<bool>,
    pub string_to_eol: Option<bool>,
    pub keywords: Option<Vec<String>>,
    pub regex_keywords: Option<Vec<String>>,
    pub file_tree_load_folder_files: Option<bool>,
    pub file_tree_default_file: Option<String>,
    pub file_tree_items: Option<Vec<String>>,
    pub keyword_help_dicts: Option<Vec<String>>,
    pub color_comment: Option<bool>,
    pub color_single_quote: Option<bool>,
    pub color_double_quote: Option<bool>,
    pub color_number: Option<bool>,
    pub color_url: Option<bool>,
    pub color_keywords: Option<bool>,
    pub color_regex: Option<bool>,
    pub color_if0: Option<bool>,
    pub color_heredoc: Option<bool>,
    pub outline: Option<String>,
    pub outline_rule_file: Option<String>,
    /// `Field` に対応する設定値の配列
    pub fields: Vec<Option<Setting>>,
}

/// `types.toml` から読み込んだ差分設定
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    /// 定義順。無効(`enabled = false`)のものは含めない
    pub types: Vec<TypePatch>,
    /// 無効化された組み込みタイプの識別名
    pub disabled: Vec<String>,
    pub sets: Vec<KeywordSet>,
    /// 削除指定された組み込みセット名
    pub removed_sets: Vec<String>,
    /// 名前を変更した組み込みセット(元の名前, 新しい名前)
    pub renamed_sets: Vec<(String, String)>,
}

impl TypePatch {
    pub fn new(id: &str) -> TypePatch {
        TypePatch {
            id: id.to_string(),
            fields: vec![None; FIELD_COUNT],
            ..TypePatch::default()
        }
    }

    /// `def` に指定された項目のみ上書き適用する
    fn apply(&self, def: &mut TypeDef) {
        if let Some(v) = &self.name {
            def.name.clone_from(v);
        }
        if let Some(v) = &self.name_en {
            def.name_en = Some(v.clone());
        }
        if let Some(v) = &self.extensions {
            def.extensions.clone_from(v);
        }
        for i in 0..3 {
            if let Some(v) = &self.line_comment[i] {
                def.line_comments[i] = LineComment {
                    start: v.clone(),
                    column: def.line_comments[i].column,
                };
            }
            if let Some(c) = self.line_comment_column[i] {
                def.line_comments[i].column = c;
            }
        }
        for i in 0..2 {
            if let Some(v) = &self.block_comment[i] {
                def.block_comments[i].clone_from(v);
            }
        }
        if let Some(v) = self.string_escape {
            def.string_escape = v;
        }
        if let Some(v) = self.string_single_line {
            def.string_single_line = v;
        }
        if let Some(v) = self.string_to_eol {
            def.string_to_eol = v;
        }
        if let Some(v) = &self.keywords {
            def.keywords.clone_from(v);
        }
        if let Some(v) = &self.regex_keywords {
            def.regex_keywords.clone_from(v);
        }
        if let Some(v) = self.file_tree_load_folder_files {
            def.file_tree_load_folder_files = v;
        }
        if let Some(v) = &self.file_tree_default_file {
            def.file_tree_default_file.clone_from(v);
        }
        if let Some(v) = &self.file_tree_items {
            def.file_tree_items.clone_from(v);
        }
        if let Some(v) = &self.keyword_help_dicts {
            def.keyword_help_dicts.clone_from(v);
        }
        let c: &mut ColorSwitches = &mut def.colors;
        for (slot, value) in [
            (&mut c.comment, self.color_comment),
            (&mut c.single_quote, self.color_single_quote),
            (&mut c.double_quote, self.color_double_quote),
            (&mut c.number, self.color_number),
            (&mut c.url, self.color_url),
            (&mut c.keywords, self.color_keywords),
            (&mut c.regex, self.color_regex),
            (&mut c.if0, self.color_if0),
            (&mut c.heredoc, self.color_heredoc),
        ] {
            if let Some(v) = value {
                *slot = v;
            }
        }
        if let Some(v) = &self.outline {
            def.outline.clone_from(v);
        }
        if let Some(v) = &self.outline_rule_file {
            def.outline_rule_file = Some(v.clone());
        }
        for (i, v) in self.fields.iter().enumerate().take(FIELD_COUNT) {
            if v.is_some() {
                def.fields[i].clone_from(v);
            }
        }
    }
}

/// タイプ定義テーブル。`types()` は先頭が「基本」で、以降は判定順
#[derive(Clone, Debug, PartialEq)]
pub struct TypeTable {
    types: Vec<TypeDef>,
    sets: Vec<KeywordSet>,
    /// `sets` と対応する組み込みセットの元の名前(リネーム後も元の名前を保持。ユーザー追加セットは None)
    set_origins: Vec<Option<String>>,
}

impl Default for TypeTable {
    fn default() -> Self {
        Self::builtin()
    }
}

impl TypeTable {
    /// 組み込み定義のみのテーブル
    pub fn builtin() -> TypeTable {
        Self::build(&Overlay::default())
    }

    /// 組み込み定義に `overlay` を適用する。判定順は、設定ファイルに記述されたタイプ(記述順)→
    /// 残りの組み込みタイプ(既定順)→「基本」
    pub fn build(overlay: &Overlay) -> TypeTable {
        let mut builtin = builtin_types();
        // セットと組み込みセットの元の名前(追加セットは None)
        let mut sets: Vec<(KeywordSet, Option<String>)> = builtin_sets()
            .into_iter()
            .map(|s| {
                let origin = s.name.clone();
                (s, Some(origin))
            })
            .collect();
        // 名前変更は元の名前に対して一括適用する(2 つの名前を入れ替えても衝突しない)
        for (s, origin) in &mut sets {
            let renamed = overlay
                .renamed_sets
                .iter()
                .find(|(from, _)| Some(from) == origin.as_ref());
            if let Some((_, to)) = renamed {
                s.name.clone_from(to);
            }
        }
        sets.retain(|(_, origin)| {
            origin
                .as_ref()
                .is_none_or(|o| !overlay.removed_sets.contains(o))
        });
        for set in &overlay.sets {
            if let Some(i) = sets.iter().position(|(s, _)| s.name == set.name) {
                sets[i].0 = set.clone();
            } else if sets.len() < KEYWORD_SETS_MAX {
                sets.push((set.clone(), None));
            }
        }
        let (sets, set_origins): (Vec<KeywordSet>, Vec<Option<String>>) = sets.into_iter().unzip();
        // リネーム・削除された組み込みセットへの参照を補正する。組み込みタイプの参照は元の名前なので常に変換する。
        // ユーザーが記述した `keywords`(`written`)は現存名ならそのまま維持し、無ければ元の名前とみなして変換する
        // (名前入れ替え時に新しい名前を元の名前と誤認しないため)
        let fix_refs = |def: &mut TypeDef, written: bool| {
            let mut out: Vec<String> = Vec::new();
            for name in &def.keywords {
                let kept = written && sets.iter().any(|s| &s.name == name);
                let mapped = if kept {
                    name
                } else {
                    overlay
                        .renamed_sets
                        .iter()
                        .find(|(from, _)| from == name)
                        .map_or(name, |(_, to)| to)
                };
                if (kept || !overlay.removed_sets.contains(mapped)) && !out.contains(mapped) {
                    out.push(mapped.clone());
                }
            }
            def.keywords = out;
        };
        builtin.retain(|t| t.id == DEFAULT_ID || !overlay.disabled.contains(&t.id));
        let mut ordered: Vec<TypeDef> = Vec::new();
        for patch in &overlay.types {
            if patch.id == DEFAULT_ID || ordered.iter().any(|t| t.id == patch.id) {
                continue;
            }
            let mut def = match builtin.iter().find(|t| t.id == patch.id) {
                Some(t) => t.clone(),
                None => TypeDef::blank(&patch.id, &patch.id),
            };
            patch.apply(&mut def);
            ordered.push(def);
        }
        let mut default = builtin
            .iter()
            .find(|t| t.id == DEFAULT_ID)
            .cloned()
            .unwrap_or_else(|| TypeDef::blank(DEFAULT_ID, DEFAULT_ID));
        if let Some(patch) = overlay.types.iter().find(|p| p.id == DEFAULT_ID) {
            patch.apply(&mut default);
        }
        for t in builtin {
            if t.id != DEFAULT_ID && !ordered.iter().any(|o| o.id == t.id) {
                ordered.push(t);
            }
        }
        ordered.truncate(TYPES_MAX.saturating_sub(1));
        // 先頭は「基本」、以降が拡張子判定の順序
        ordered.insert(0, default);
        for def in &mut ordered {
            let written = overlay
                .types
                .iter()
                .any(|p| p.id == def.id && p.keywords.is_some());
            fix_refs(def, written);
        }
        TypeTable {
            types: ordered,
            sets,
            set_origins,
        }
    }

    /// タイプ一覧(先頭が「基本」、以降は判定順)
    pub fn types(&self) -> &[TypeDef] {
        &self.types
    }

    pub fn sets(&self) -> &[KeywordSet] {
        &self.sets
    }

    /// セット `index` が組み込みなら元の名前を返す(リネーム後も元の名前)。追加セットは None
    pub fn set_origin(&self, index: usize) -> Option<&str> {
        self.set_origins.get(index).and_then(|o| o.as_deref())
    }

    pub fn set(&self, name: &str) -> Option<&KeywordSet> {
        self.sets.iter().find(|s| s.name == name)
    }

    pub fn get(&self, index: usize) -> Option<&TypeDef> {
        self.types.get(index)
    }

    pub fn index_of_id(&self, id: &str) -> Option<usize> {
        self.types.iter().position(|t| t.id == id)
    }

    /// 「基本」のインデックス(常に先頭)
    pub fn default_index(&self) -> usize {
        0
    }

    /// ファイル名(パスの末尾要素)に一致するタイプのインデックス。「基本」以外を順に照合し、不一致なら「基本」
    pub fn index_for_name(&self, file_name: &str) -> usize {
        self.types
            .iter()
            .skip(1)
            .position(|t| extension_matches(&t.extensions, file_name))
            .map_or(0, |i| i + 1)
    }

    /// Grep 結果ウィンドウ用タイプのインデックス(拡張子欄に `output` を持つタイプ。無ければ「基本」)
    pub fn index_for_output(&self) -> usize {
        self.types
            .iter()
            .skip(1)
            .position(|t| has_output_token(&t.extensions))
            .map_or(0, |i| i + 1)
    }
}

#[cfg(test)]
#[path = "../../../test/syntax/unit/table/tests.rs"]
mod tests;
