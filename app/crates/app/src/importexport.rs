//! 設定インポート・エクスポート共通ルール: ファイルダイアログの初期フォルダー、
//! 選択先フォルダーの記憶(履歴に保持)、使用中設定ファイルへの上書き拒否。
//! どのダイアログからもここを経由して挙動を統一する。

use std::path::{Path, PathBuf};

use reppuu_config::{Id, Location, read_text, same_path, tr, trf, write_atomic};
use reppuu_platform::{FileStore, ImportExportFiles, SettingsFileTexts};

use crate::shared::SharedHistory;

/// 設定のファイル(`.toml`)の、ファイルの種類のパターンと既定の拡張子
pub(crate) const TOML_PATTERN: &str = "*.toml";
const TOML_EXT: &str = "toml";

/// `.toml` のインポート・エクスポートの、ファイルのダイアログの指定
pub(crate) fn toml_file_texts(
    import_title: Id,
    export_title: Id,
    file_type: Id,
    export_file_name: &str,
) -> SettingsFileTexts {
    SettingsFileTexts {
        import_title: tr(import_title).to_string(),
        export_title: tr(export_title).to_string(),
        file_type_name: tr(file_type).to_string(),
        all_files_name: tr(Id::FilterAllFiles).to_string(),
        export_file_name: export_file_name.to_string(),
        pattern: TOML_PATTERN.to_string(),
        default_ext: TOML_EXT.to_string(),
    }
}

/// ファイルダイアログを最初に開くフォルダー。記憶済みフォルダー `remembered` が有効ならそれを、
/// 未記憶(空含む)・削除済みの場合は設定フォルダー `settings_dir` を返す。
/// 配置先が無い(`settings_dir` が None)場合は None(OS 既定に任せる)
pub(crate) fn start_folder(
    remembered: Option<&str>,
    settings_dir: Option<&Path>,
) -> Option<PathBuf> {
    let settings_dir = settings_dir?;
    Some(
        remembered
            .filter(|f| !f.is_empty())
            .map(Path::new)
            .filter(|f| f.is_dir())
            .unwrap_or(settings_dir)
            .to_path_buf(),
    )
}

/// `path` が、使っている設定のファイルか(大文字小文字は区別しない)。中身の一部だけのファイルで上書きすると、
/// ほかの設定が消える
pub(crate) fn is_own_file(path: &Path, loc: Option<&Location>) -> bool {
    let Some(loc) = loc else {
        return false;
    };
    let path = path.to_string_lossy();
    [
        loc.settings_path(),
        loc.types_path(),
        loc.keys_path(),
        loc.menus_path(),
        loc.main_menu_path(),
        loc.toolbar_path(),
        loc.history_path(),
        loc.profiles_path(),
    ]
    .iter()
    .any(|own| same_path(&own.to_string_lossy(), &path))
}

/// 通知文に表示するファイル名(ファイル名を持たないパスはパス全体)
pub(crate) fn file_name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// 読み込むファイルのバイト列。読み込み失敗時はエラーメッセージ
pub(crate) fn read_import_bytes(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| read_failed(path, &e))
}

/// 読み込むファイル(UTF-8 の TOML)の文字列。読み込み失敗時はエラーメッセージ
pub(crate) fn read_import_text(path: &Path) -> Result<String, String> {
    match read_text(path) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(trf(Id::FileMissingNotice, &[&path.display().to_string()])),
        Err(e) => Err(read_failed(path, &e)),
    }
}

fn read_failed(path: &Path, e: &std::io::Error) -> String {
    trf(
        Id::ImportExportReadFailed,
        &[&path.display().to_string(), &e.to_string()],
    )
}

/// `text` を書き出す(アトミック保存手順)。失敗時は通知文を返す
pub(crate) fn write_export(store: &dyn FileStore, path: &Path, text: &str) -> Option<String> {
    write_atomic(store, path, text.as_bytes()).err().map(|e| {
        trf(
            Id::ImportExportWriteFailed,
            &[&path.display().to_string(), &e.to_string()],
        )
    })
}

/// ファイルに読み込み対象セクション `sections` が無いときの通知メッセージ
pub(crate) fn no_section_message(path: &Path, sections: &str) -> String {
    trf(Id::ImportExportNoSection, &[&file_name_of(path), sections])
}

/// 無効だった項目数の通知メッセージ。0 件の場合は None
pub(crate) fn skipped_message(skipped: usize) -> Option<String> {
    (skipped > 0).then(|| trf(Id::ImportExportSkipped, &[&skipped.to_string()]))
}

/// ファイルダイアログのルール実装(`ImportExportFiles`)。記憶済みフォルダーは履歴に保持し、
/// 履歴ファイルへ他の記録とともに書き出す
pub(crate) struct ImportExport<'a> {
    history: &'a SharedHistory,
    loc: Option<&'a Location>,
}

impl<'a> ImportExport<'a> {
    pub(crate) fn new(history: &'a SharedHistory, loc: Option<&'a Location>) -> Self {
        Self { history, loc }
    }

    /// 記憶済みフォルダーをクリアして設定フォルダーを初期値に戻す。戻り値は通知メッセージ
    pub(crate) fn reset_folder(&self) -> String {
        self.history.borrow_mut().set_import_folder(String::new());
        tr(Id::SettingsFolderMenuResetDone).to_string()
    }
}

impl ImportExportFiles for ImportExport<'_> {
    fn start_folder(&self) -> Option<PathBuf> {
        // 借りはこの行で終わる(このあと、ファイルのダイアログを出す)
        let remembered = self.history.borrow().import_folder().map(str::to_string);
        start_folder(remembered.as_deref(), self.loc.map(Location::dir))
    }

    fn chosen(&self, path: &Path) {
        // 置き場所が無いときは、覚えない(最初のフォルダーは OS に任せる)
        if self.loc.is_none() {
            return;
        }
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.history
                .borrow_mut()
                .set_import_folder(folder.to_string_lossy().into_owned());
        }
    }

    fn export_refusal(&self, path: &Path) -> Option<String> {
        is_own_file(path, self.loc).then(|| trf(Id::ImportExportOwnFile, &[&file_name_of(path)]))
    }

    fn has_folder(&self) -> bool {
        self.history
            .borrow()
            .import_folder()
            .is_some_and(|f| !f.is_empty())
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/importexport/tests.rs"]
mod tests;
