//! タイプ別設定一覧のインポート・エクスポート: 一覧ダイアログをオーナーウィンドウにして、ファイルと読み込み先を
//! 選ぶダイアログを出して書き込む。ファイル内容の生成と適用は `reppuu_config`(GUI 非依存の関数)。
//! 作業中の一覧(`ListWork`)は、ダイアログ表示中は借用しない。

use std::cell::RefCell;
use std::path::Path;

use reppuu_config::{
    self as cfg, Id, ImportTarget, Location, Settings, TypeFile, TypeFileError, TypeImport, tr, trf,
};
use reppuu_platform::{
    ChoiceDialog, ChoiceDialogSpec, FileDialog, FileStore, ImportExportFiles, ListUpdate,
    NativeWindow, choose_export_file, choose_import_file,
};
use reppuu_syntax::DEFAULT_ID;

use crate::importexport::{
    file_name_of, no_section_message, read_import_text, skipped_message, toml_file_texts,
    write_export,
};
use crate::typelist::{ListWork, Select};

/// エクスポートの既定のファイル名(`<id>` の前と後ろ)
const EXPORT_FILE_PREFIX: &str = "reppuu-type-";
const EXPORT_FILE_SUFFIX: &str = ".toml";
/// 読み込めるファイルに期待する見出し(通知に出す)
const TYPE_SECTION: &str = "[[type]]";

/// インポート・エクスポートに使用するインターフェースと、一覧の現在の状態
pub(crate) struct TypeFiles<'a> {
    pub(crate) work: &'a RefCell<ListWork>,
    pub(crate) file_dialog: &'a dyn FileDialog,
    pub(crate) choice_dialog: &'a dyn ChoiceDialog,
    pub(crate) files: &'a dyn ImportExportFiles,
    pub(crate) store: &'a dyn FileStore,
    /// 書き直せるときの置き場所(置き場所が無い・`types.toml` が読めないときは None)
    pub(crate) loc: Option<&'a Location>,
    pub(crate) settings: &'a Settings,
    pub(crate) english: bool,
}

impl TypeFiles<'_> {
    /// 選択行 `row` のまま、通知文 `message` を出す一覧
    fn unchanged(&self, row: usize, message: Option<String>) -> ListUpdate {
        self.work
            .borrow()
            .update(&Select::Row(row), self.english, self.loc.is_some(), message)
    }

    /// 選んでいる行のタイプを書き出す
    pub(crate) fn export(&self, owner: NativeWindow, row: usize) -> ListUpdate {
        let message = self.export_message(owner, row);
        self.unchanged(row, message)
    }

    fn export_message(&self, owner: NativeWindow, row: usize) -> Option<String> {
        let id = self.work.borrow().table.get(row)?.id.clone();
        let texts = toml_file_texts(
            Id::TypeListImportTitle,
            Id::TypeListExportTitle,
            Id::TypeListFileType,
            &format!("{EXPORT_FILE_PREFIX}{id}{EXPORT_FILE_SUFFIX}"),
        );
        let path = match choose_export_file(self.file_dialog, owner, &texts, self.files)? {
            Ok(path) => path,
            Err(refusal) => return Some(refusal),
        };
        let text = cfg::type_export_text(&self.work.borrow().table, self.settings, row)?;
        write_export(self.store, &path, &text)
    }

    /// ファイルを読んで、選んだ読み込み先に書く。書けたら、読み込んだタイプを選ぶ
    pub(crate) fn import(&self, owner: NativeWindow, row: usize) -> ListUpdate {
        let imported = match self.choose_import(owner, row) {
            Ok(Some(imported)) => imported,
            Ok(None) => return self.unchanged(row, None),
            Err(message) => return self.unchanged(row, Some(message)),
        };
        let Some(loc) = self.loc else {
            return self.unchanged(row, None);
        };
        let written = self
            .work
            .borrow_mut()
            .write(self.store, loc, imported.text.clone());
        match written {
            Ok(()) => self.work.borrow().update(
                &Select::Id(imported.id.clone()),
                self.english,
                true,
                import_notice(&imported),
            ),
            Err(failed) => self.unchanged(row, Some(failed)),
        }
    }

    /// ファイルと読み込み先を選び、書き直した内容を作る。キャンセル時は None、読み込み不可時は通知文
    fn choose_import(&self, owner: NativeWindow, row: usize) -> Result<Option<TypeImport>, String> {
        let texts = toml_file_texts(
            Id::TypeListImportTitle,
            Id::TypeListExportTitle,
            Id::TypeListFileType,
            "",
        );
        let Some(path) = choose_import_file(self.file_dialog, owner, &texts, self.files) else {
            return Ok(None);
        };
        let file = read_file(&path)?;
        let (spec, targets) = self.target_spec(&file, row);
        let Some(chosen) = self
            .choice_dialog
            .show_choice(owner, &spec)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let Some(target) = targets.get(chosen.choice) else {
            return Ok(None);
        };
        let work = self.work.borrow();
        Ok(cfg::import_type(
            &file,
            &work.text,
            &work.table,
            self.settings,
            target,
        ))
    }

    /// 読み込み先を選ぶダイアログの指定と、その選択肢の読み込み先。足せないときは、上書きだけ
    fn target_spec(&self, file: &TypeFile, row: usize) -> (ChoiceDialogSpec, Vec<ImportTarget>) {
        let work = self.work.borrow();
        let mut options = Vec::new();
        let mut targets = Vec::new();
        if cfg::can_add_type(&work.table) {
            options.push(tr(Id::TypeListImportAsNew).to_string());
            targets.push(ImportTarget::New);
        }
        let current = work.table.get(row);
        let (id, name) = current.map_or((DEFAULT_ID, ""), |t| {
            (t.id.as_str(), t.display_name(self.english))
        });
        options.push(trf(Id::TypeListImportOverwrite, &[name]));
        targets.push(ImportTarget::Overwrite(id.to_string()));
        let spec = ChoiceDialogSpec {
            title: tr(Id::TypeListImportTitle).to_string(),
            choice_label: trf(
                Id::TypeListImportTarget,
                &[file.def.display_name(self.english)],
            ),
            options,
            selected: 0,
            // チェックは出さない
            check_label: String::new(),
            checked: false,
            rules: Vec::new(),
            ok_text: tr(Id::DialogOk).to_string(),
            cancel_text: tr(Id::DialogCancel).to_string(),
        };
        (spec, targets)
    }
}

/// ファイル `path` を読む。読めない・タイプが 1 つでない場合は通知文
fn read_file(path: &Path) -> Result<TypeFile, String> {
    let text = read_import_text(path)?;
    cfg::read_type_file(&text).map_err(|e| match e {
        TypeFileError::NoType => no_section_message(path, TYPE_SECTION),
        TypeFileError::ManyTypes => trf(Id::TypeListImportMany, &[&file_name_of(path)]),
    })
}

/// インポート後の通知(除外したセット・使えなかった項目)。2 つあれば改行でつなぐ。どちらも無ければ None
pub(crate) fn import_notice(imported: &TypeImport) -> Option<String> {
    let dropped = (!imported.dropped_sets.is_empty()).then(|| {
        trf(
            Id::TypeListImportSetsDropped,
            &[&imported.dropped_sets.join(", ")],
        )
    });
    let lines: Vec<String> = dropped
        .into_iter()
        .chain(skipped_message(imported.skipped))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
#[path = "../../../test/app/unit/typefile_ui/tests.rs"]
mod tests;
