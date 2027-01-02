//! タイプ別設定のダイアログの、色の表・正規表現キーワード・キーワードヘルプのインポート・エクスポート。
//! ファイル内容の生成・解析(GUI 非依存)と、コンポーネントから呼ばれる実装。

use std::path::Path;

use reppuu_config::{Id, color_file_text, list_file_text, parse_color_file, parse_list_file, tr};
use reppuu_platform::{
    ColorItem, ColorsEdit, ExchangeButtons, FileStore, ImportReply, PartExchange, SettingsValue,
};
use reppuu_syntax::REGEX_PER_TYPE_MAX;

use crate::filetype::{Item, dialog_items, regex_entry, regex_row, regex_row_ok};
use crate::importexport::{
    no_section_message, read_import_text, skipped_message, toml_file_texts, write_export,
};
use crate::keyhelp;

/// エクスポートの既定のファイル名
const COLOR_FILE_NAME: &str = "reppuu-colors.toml";
const REGEX_FILE_NAME: &str = "reppuu-regex.toml";
const DICT_FILE_NAME: &str = "reppuu-keyword-help.toml";
/// 色の表のファイルに期待する見出し(通知に出す)
const COLOR_SECTIONS: &str = "[color_light], [color_dark]";
/// 正規表現キーワードのファイルの表とキー
const REGEX_TABLE: &str = "regex_keywords";
const REGEX_KEY: &str = "items";
/// キーワードヘルプのファイルの表とキー
const DICT_TABLE: &str = "keyword_help";
const DICT_KEY: &str = "dicts";

/// 色の表の、テーマの表を、(色の項目の名前, 項目)の並びにする
fn color_entries<'a>(edit: &'a ColorsEdit, table: &[ColorItem]) -> Vec<(&'a str, ColorItem)> {
    edit.rows
        .iter()
        .zip(table)
        .map(|(row, item)| (row.name.as_str(), *item))
        .collect()
}

/// 編集中の色の表を書き出すときの中身(ライト・ダークの両方)
pub(crate) fn colors_file_text(edit: &ColorsEdit) -> String {
    color_file_text(
        &color_entries(edit, &edit.light),
        &color_entries(edit, &edit.dark),
    )
}

/// 色の表のファイル `text` を、編集中の表に当てる。見出しのあるテーマの表だけを「既定 + 中身」にする。
/// 戻りは使えなかった項目の数。どちらの見出しも無いときは None(何も替えない)
pub(crate) fn apply_colors_file(edit: &mut ColorsEdit, text: &str) -> Option<usize> {
    let file = parse_color_file(text);
    if file.light.is_none() && file.dark.is_none() {
        return None;
    }
    for (palette, table) in [(&file.light, &mut edit.light), (&file.dark, &mut edit.dark)] {
        let Some(palette) = palette else {
            continue;
        };
        for (row, item) in edit.rows.iter().zip(table.iter_mut()) {
            if let Some(new) = palette.item(&row.name) {
                *item = *new;
            }
        }
    }
    Some(file.skipped)
}

/// 正規表現キーワードの一覧を書き出すときの中身
pub(crate) fn regex_file_text(rows: &[Vec<String>]) -> String {
    let entries: Vec<String> = rows.iter().filter_map(|r| regex_entry(r)).collect();
    list_file_text(REGEX_TABLE, REGEX_KEY, &entries)
}

/// 正規表現キーワードのファイルの一覧の行と、使わなかった項目の数。見出し・一覧が無いときは None
pub(crate) fn regex_file_rows(text: &str) -> Option<(Vec<Vec<String>>, usize)> {
    let entries = parse_list_file(text, REGEX_TABLE, REGEX_KEY)?;
    let mut rows = Vec::new();
    let mut skipped = 0;
    for entry in &entries {
        match regex_row(entry).filter(|r| regex_row_ok(r)) {
            Some(row) if rows.len() < REGEX_PER_TYPE_MAX => rows.push(row),
            _ => skipped += 1,
        }
    }
    Some((rows, skipped))
}

/// キーワードヘルプの辞書の一覧を書き出すときの中身
pub(crate) fn dicts_file_text(rows: &[Vec<String>]) -> String {
    list_file_text(DICT_TABLE, DICT_KEY, &keyhelp::paths_of_rows(rows))
}

/// キーワードヘルプのファイルの一覧の行(パス・説明)と、使わなかった項目の数。見出し・一覧が無いときは None。
/// 説明は `describe` がパスから作る
pub(crate) fn dicts_file_rows(
    text: &str,
    describe: &dyn Fn(&str) -> String,
) -> Option<(Vec<Vec<String>>, usize)> {
    let paths = parse_list_file(text, DICT_TABLE, DICT_KEY)?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut skipped = 0;
    for path in paths.iter().map(|p| p.trim()) {
        if path.is_empty() || keyhelp::check_new_row(&rows, path, None).is_err() {
            skipped += 1;
            continue;
        }
        rows.push(vec![path.to_string(), describe(path)]);
    }
    Some((rows, skipped))
}

/// タイプ別設定ダイアログのインポート・エクスポート。各項目は通し番号で識別する
pub(crate) struct TypeExchange<'a> {
    pub(crate) store: &'a dyn FileStore,
    /// 辞書のパスの説明(ページを開いたときと同じ読み方)
    pub(crate) describe: &'a dyn Fn(&str) -> String,
}

impl TypeExchange<'_> {
    /// ファイルから読んだ `text` を現在値へ適用する。見出しが無ければエラー通知文を返す
    fn apply(
        &self,
        field: usize,
        current: &SettingsValue,
        path: &Path,
        text: &str,
    ) -> Result<(SettingsValue, usize), String> {
        match (dialog_items().get(field), current) {
            (Some(Item::Colors), SettingsValue::Colors(edit)) => {
                let mut edit = edit.clone();
                match apply_colors_file(&mut edit, text) {
                    Some(skipped) => Ok((SettingsValue::Colors(edit), skipped)),
                    None => Err(no_section_message(path, COLOR_SECTIONS)),
                }
            }
            (Some(Item::RegexList), _) => regex_file_rows(text)
                .map(|(rows, skipped)| (SettingsValue::List(rows), skipped))
                .ok_or_else(|| no_section_message(path, &format!("[{REGEX_TABLE}]"))),
            (Some(Item::KeywordDicts), _) => dicts_file_rows(text, self.describe)
                .map(|(rows, skipped)| (SettingsValue::List(rows), skipped))
                .ok_or_else(|| no_section_message(path, &format!("[{DICT_TABLE}]"))),
            _ => Err(no_section_message(path, "")),
        }
    }
}

impl PartExchange for TypeExchange<'_> {
    fn import(&self, field: usize, current: &SettingsValue, path: &Path) -> ImportReply {
        let result =
            read_import_text(path).and_then(|text| self.apply(field, current, path, &text));
        match result {
            Ok((value, skipped)) => ImportReply {
                value: Some(value),
                message: skipped_message(skipped),
            },
            Err(message) => ImportReply {
                value: None,
                message: Some(message),
            },
        }
    }

    fn export(&self, field: usize, current: &SettingsValue, path: &Path) -> Option<String> {
        let text = match (dialog_items().get(field), current) {
            (Some(Item::Colors), SettingsValue::Colors(edit)) => colors_file_text(edit),
            (Some(Item::RegexList), SettingsValue::List(rows)) => regex_file_text(rows),
            (Some(Item::KeywordDicts), SettingsValue::List(rows)) => dicts_file_text(rows),
            _ => return None,
        };
        write_export(self.store, path, &text)
    }
}

/// `.toml` のインポート・エクスポートの、ボタンとファイルのダイアログの指定
fn toml_buttons(
    (import_button, export_button): (Id, Id),
    (import_title, export_title, file_type): (Id, Id, Id),
    export_file_name: &str,
) -> ExchangeButtons {
    ExchangeButtons {
        import_button: tr(import_button).to_string(),
        export_button: tr(export_button).to_string(),
        file: toml_file_texts(import_title, export_title, file_type, export_file_name),
    }
}

/// 色の表のボタン
pub(crate) fn colors_buttons() -> ExchangeButtons {
    toml_buttons(
        (Id::TypeColorImport, Id::TypeColorExport),
        (
            Id::TypeColorImportTitle,
            Id::TypeColorExportTitle,
            Id::TypeColorFileType,
        ),
        COLOR_FILE_NAME,
    )
}

/// 正規表現キーワードの一覧のボタン
pub(crate) fn regex_buttons() -> ExchangeButtons {
    toml_buttons(
        (Id::EditListImport, Id::EditListExport),
        (
            Id::TypeRegexImportTitle,
            Id::TypeRegexExportTitle,
            Id::TypeRegexFileType,
        ),
        REGEX_FILE_NAME,
    )
}

/// キーワードヘルプの辞書の一覧のボタン
pub(crate) fn dicts_buttons() -> ExchangeButtons {
    toml_buttons(
        (Id::EditListImport, Id::EditListExport),
        (
            Id::TypeKeywordHelpImportTitle,
            Id::TypeKeywordHelpExportTitle,
            Id::TypeKeywordHelpFileType,
        ),
        DICT_FILE_NAME,
    )
}

#[cfg(test)]
#[path = "../../../test/app/unit/typeexchange/tests.rs"]
mod tests;
