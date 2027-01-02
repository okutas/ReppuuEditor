//! 共通設定の強調キーワードページ: コンポーネントへ渡す上限・文言、初期表示時のセット一覧、
//! および編集結果を `types.toml` テキストへ反映する純粋関数。

use std::path::Path;

use reppuu_config::{self as cfg, Id, tr};
use reppuu_platform::{
    ExchangeButtons, FileStore, ImportReply, KeywordLimits, KeywordTexts, PartExchange, SetEdit,
    SettingsFileTexts, SettingsValue,
};
use reppuu_syntax::{
    KEYWORD_SET_NAME_MAX, KEYWORD_SETS_MAX, TypeTable, WORD_LEN_MAX, WORDS_PER_SET_MAX,
};

use crate::importexport::{read_import_bytes, write_export};
use crate::keyhelp;

/// 名前を替える途中で、いったん付ける名前(入れ替えのときに、名前が重ならないようにする)
const TEMP_NAME: &str = "~rename";

/// 語・セットの上限
pub(crate) fn limits() -> KeywordLimits {
    KeywordLimits {
        word_len_max: WORD_LEN_MAX,
        words_per_set_max: WORDS_PER_SET_MAX,
        sets_max: KEYWORD_SETS_MAX,
        name_len_max: KEYWORD_SET_NAME_MAX,
    }
}

/// 部品の文言
pub(crate) fn texts() -> KeywordTexts {
    let s = |id: Id| tr(id).to_string();
    KeywordTexts {
        set_label: s(Id::KwSetLabel),
        change_button: s(Id::KwChange),
        add_set_button: s(Id::KwAddSet),
        remove_set_button: s(Id::KwRemoveSet),
        add_word_button: s(Id::KwAddWord),
        edit_word_button: s(Id::KwEditWord),
        delete_word_button: s(Id::KwDeleteWord),
        tidy_button: s(Id::KwTidy),
        case_label: s(Id::KwCase),
        count_format: s(Id::KwCount),
        remove_set_confirm: s(Id::KwRemoveSetConfirm),
        tidy_result: s(Id::KwTidyResult),
        add_set_title: s(Id::KwAddSetTitle),
        rename_set_title: s(Id::KwRenameSetTitle),
        set_name_prompt: s(Id::KwSetNamePrompt),
        add_word_title: s(Id::KwAddWordTitle),
        edit_word_title: s(Id::KwEditWordTitle),
        word_prompt: s(Id::KwWordPrompt),
        ok_text: s(Id::DialogOk),
        cancel_text: s(Id::DialogCancel),
        empty_word: s(Id::KwEmptyWord),
        space_in_word: s(Id::KwSpaceInWord),
        word_too_long: s(Id::KwWordTooLong),
        duplicate_word: s(Id::KwDuplicateWord),
        words_full: s(Id::KwWordsFull),
        empty_name: s(Id::KwEmptyName),
        name_too_long: s(Id::KwNameTooLong),
        duplicate_name: s(Id::KwDuplicateName),
        sets_full: s(Id::KwSetsFull),
    }
}

/// タイプの表にあるセットを編集中の姿で並べたもの(表の並びのまま)
pub(crate) fn sets_of(table: &TypeTable) -> Vec<SetEdit> {
    table
        .sets()
        .iter()
        .enumerate()
        .map(|(i, s)| SetEdit {
            original: Some(s.name.clone()),
            name: s.name.clone(),
            builtin: table.set_origin(i).is_some(),
            ignore_case: s.ignore_case,
            words: s.words.clone(),
        })
        .collect()
}

/// コンポーネントに渡すセット一覧と、初期選択インデックス
#[derive(Clone, Debug, Default)]
pub(crate) struct KeywordSource {
    pub(crate) sets: Vec<SetEdit>,
    pub(crate) selected: usize,
}

impl KeywordSource {
    /// `first` の名前のセットを選ぶ(無ければ先頭)
    pub(crate) fn new(table: &TypeTable, first: Option<&str>) -> Self {
        let sets = sets_of(table);
        let selected = first
            .and_then(|name| sets.iter().position(|s| s.name == name))
            .unwrap_or(0);
        Self { sets, selected }
    }
}

/// 編集後のセット `sets` を `types.toml` のテキスト `text` に反映する。`table` はオープン時の表。
/// 削除 → 名前変更 → 語・大文字小文字設定の変更(または追加) の順で適用する。
/// 組み込みセットの削除・リネームは `[[keywords]]` の `enabled = false` / `builtin` で表現し、
/// 既存の `[[type]]` の `keywords` 参照も更新する。変更がなければ `text` をそのまま返す
pub(crate) fn edit_sets_text(text: &str, table: &TypeTable, sets: &[SetEdit]) -> String {
    let initial = table.sets();
    let mut finals: Vec<SetEdit> = sets.to_vec();
    // 削除した名前と同じ名前で新規追加された場合は、その既存セットの編集として扱う
    for s in &mut finals {
        let claimed = sets
            .iter()
            .any(|o| o.original.as_deref() == Some(s.name.as_str()));
        if s.original.is_none() && !claimed && initial.iter().any(|i| i.name == s.name) {
            s.original = Some(s.name.clone());
        }
    }
    let origin_of = |name: &str| -> Option<String> {
        let at = initial.iter().position(|s| s.name == name)?;
        table.set_origin(at).map(str::to_string)
    };
    let mut out = text.to_string();
    // 消したセット
    for (i, init) in initial.iter().enumerate() {
        if !finals
            .iter()
            .any(|s| s.original.as_deref() == Some(init.name.as_str()))
        {
            out = cfg::delete_keyword_set(&out, &init.name, table.set_origin(i));
        }
    }
    // 名前を変更したセット(入れ替え時の衝突を防ぐため、一度仮名へ変更してから最終名にする)
    let renames: Vec<(String, String, Option<String>)> = finals
        .iter()
        .filter_map(|s| {
            let old = s.original.as_deref()?;
            (old != s.name).then(|| (old.to_string(), s.name.clone(), origin_of(old)))
        })
        .collect();
    for (n, (old, _, origin)) in renames.iter().enumerate() {
        out = cfg::rename_keyword_set(&out, old, &format!("{TEMP_NAME}{n}"), origin.as_deref());
    }
    for (n, (_, new, origin)) in renames.iter().enumerate() {
        out = cfg::rename_keyword_set(&out, &format!("{TEMP_NAME}{n}"), new, origin.as_deref());
    }
    // 語・大小の区別を替えた(足した)セット
    for s in &finals {
        let before = s
            .original
            .as_deref()
            .and_then(|o| initial.iter().find(|i| i.name == o));
        let changed = before.is_none_or(|b| b.ignore_case != s.ignore_case || b.words != s.words);
        if changed {
            out = cfg::edit_keyword_set(&out, &s.name, s.ignore_case, &s.words);
        }
    }
    out
}

/// 読み込みで読み飛ばす行の頭(コメント)
const WORD_COMMENT_MARK: &str = "//";
/// 書き出すファイルの拡張子と、ファイルの種類のパターン
const WORD_FILE_EXT: &str = "kwd";
const WORD_FILE_PATTERN: &str = "*.kwd;*.txt";

/// セットの語を、1 行に 1 語で書き出すときの中身
pub(crate) fn words_file_text(set: &SetEdit) -> String {
    set.words.iter().map(|w| format!("{w}\r\n")).collect()
}

/// 1 行 1 語の `text` をセット `set` に追加する。前後の空白を除き、空行と `//` 行はスキップする。
/// 文字数上限を超える語は先頭から上限文字数で切り詰め、空白を含む語・重複語・件数上限超過の語は無視する。
/// 戻り値は (追加数, スキップ数)
pub(crate) fn add_words(set: &mut SetEdit, text: &str, limits: &KeywordLimits) -> (usize, usize) {
    let (mut added, mut skipped) = (0, 0);
    for line in text.split(['\r', '\n']) {
        let line = line.trim();
        if line.is_empty() || line.starts_with(WORD_COMMENT_MARK) {
            continue;
        }
        let word: String = if line.contains(char::is_whitespace) {
            line.to_string()
        } else {
            line.chars().take(limits.word_len_max).collect()
        };
        // 空白・重なり・上限は、語を足すときの検査で断られる
        match set.add_word(&word, limits) {
            Ok(_) => added += 1,
            Err(_) => skipped += 1,
        }
    }
    (added, skipped)
}

/// 強調キーワードページのインポート・エクスポート処理。値は選択中のセット 1 件のみを格納する
pub(crate) struct KeywordExchange<'a> {
    pub(crate) store: &'a dyn FileStore,
}

/// 部品の値から、選んでいるセット
fn selected_set(value: &SettingsValue) -> Option<&SetEdit> {
    match value {
        SettingsValue::KeywordSets(sets) => sets.first(),
        _ => None,
    }
}

impl PartExchange for KeywordExchange<'_> {
    fn import(&self, _field: usize, current: &SettingsValue, path: &Path) -> ImportReply {
        let Some(set) = selected_set(current) else {
            return ImportReply::default();
        };
        let bytes = match read_import_bytes(path) {
            Ok(bytes) => bytes,
            Err(message) => {
                return ImportReply {
                    value: None,
                    message: Some(message),
                };
            }
        };
        let mut set = set.clone();
        let (added, skipped) = add_words(&mut set, &keyhelp::decode_dict_bytes(&bytes), &limits());
        ImportReply {
            value: Some(SettingsValue::KeywordSets(vec![set])),
            message: Some(
                tr(Id::KwImportResult)
                    .replace("{added}", &added.to_string())
                    .replace("{skipped}", &skipped.to_string()),
            ),
        }
    }

    fn export(&self, _field: usize, current: &SettingsValue, path: &Path) -> Option<String> {
        let set = selected_set(current)?;
        write_export(self.store, path, &words_file_text(set))
    }

    fn export_file_name(&self, _field: usize, current: &SettingsValue) -> Option<String> {
        let set = selected_set(current)?;
        Some(format!(
            "{}.{WORD_FILE_EXT}",
            cfg::safe_file_name(&set.name)
        ))
    }
}

/// 強調キーワードのインポート・エクスポートの、ボタンとファイルのダイアログの指定
pub(crate) fn exchange_buttons() -> ExchangeButtons {
    ExchangeButtons {
        import_button: tr(Id::KwImport).to_string(),
        export_button: tr(Id::KwExport).to_string(),
        file: SettingsFileTexts {
            import_title: tr(Id::KwImportTitle).to_string(),
            export_title: tr(Id::KwExportTitle).to_string(),
            file_type_name: tr(Id::KwFileType).to_string(),
            all_files_name: tr(Id::FilterAllFiles).to_string(),
            // 既定のファイル名は、セットの名前から決める
            export_file_name: String::new(),
            pattern: WORD_FILE_PATTERN.to_string(),
            default_ext: WORD_FILE_EXT.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/keywords/tests.rs"]
mod tests;
