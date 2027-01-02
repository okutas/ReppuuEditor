//! インポート・エクスポート用インターフェース: ファイルダイアログの共通ルールと、
//! 値を各コンポーネントが保持する設定項目(一覧編集・色テーブル・強調キーワード)の入出力。
//! ダイアログを表示する側(platform)は、このルールに従って初期フォルダーを決定し、選択結果を通知する。

use std::path::{Path, PathBuf};

use crate::services::{DialogSpec, FileDialog, FileFilter, SettingsValue};
use crate::settings_keys::SettingsFileTexts;
use crate::types::NativeWindow;

/// すべてのファイルのパターン
pub const ALL_FILES_PATTERN: &str = "*.*";

/// ファイルの種類(対象の種類・すべてのファイル)
fn filters(texts: &SettingsFileTexts) -> Vec<FileFilter> {
    vec![
        FileFilter {
            name: texts.file_type_name.clone(),
            pattern: texts.pattern.clone(),
        },
        FileFilter {
            name: texts.all_files_name.clone(),
            pattern: ALL_FILES_PATTERN.to_string(),
        },
    ]
}

/// 読み込むファイルを選ぶ。選ばなかったら None
pub fn choose_import_file(
    dialog: &dyn FileDialog,
    owner: NativeWindow,
    texts: &SettingsFileTexts,
    files: &dyn ImportExportFiles,
) -> Option<PathBuf> {
    let spec = DialogSpec {
        title: texts.import_title.clone(),
        filters: filters(texts),
        folder: files.start_folder(),
        ..DialogSpec::default()
    };
    let path = dialog.open_file(owner, &spec).ok().flatten()?;
    files.chosen(&path);
    Some(path)
}

/// 書き出し先を選ぶ。未選択なら None。書き出せない先ならエラーメッセージ。
/// どの書き出しもここを通すので、書き出せない先はこの 1 か所で断る
pub fn choose_export_file(
    dialog: &dyn FileDialog,
    owner: NativeWindow,
    texts: &SettingsFileTexts,
    files: &dyn ImportExportFiles,
) -> Option<Result<PathBuf, String>> {
    let spec = DialogSpec {
        title: texts.export_title.clone(),
        filters: filters(texts),
        folder: files.start_folder(),
        file_name: Some(texts.export_file_name.clone()),
        default_ext: Some(texts.default_ext.clone()),
        ..DialogSpec::default()
    };
    let path = dialog.save_file(owner, &spec).ok().flatten()?;
    files.chosen(&path);
    Some(match files.export_refusal(&path) {
        Some(message) => Err(message),
        None => Ok(path),
    })
}

/// ファイルダイアログの共通ルール。記憶状態は所有者が保持するためメソッドは `&self`
pub trait ImportExportFiles {
    /// ファイルダイアログの初期フォルダー。None は OS 任せ
    fn start_folder(&self) -> Option<PathBuf>;
    /// ファイルダイアログで `path` が選択されたことを記録する(そのフォルダーを記憶)
    fn chosen(&self, path: &Path);
    /// `path` へ書き出せない場合のエラーメッセージ。書き出せるなら None
    fn export_refusal(&self, path: &Path) -> Option<String>;
    /// 記憶しているフォルダーがあるか
    fn has_folder(&self) -> bool;
}

/// コンポーネントのインポート・エクスポートボタン文言とファイルダイアログ指定
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExchangeButtons {
    pub import_button: String,
    pub export_button: String,
    pub file: SettingsFileTexts,
}

/// コンポーネントのインポート結果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReply {
    /// 更新後の値。None は変更なし
    pub value: Option<SettingsValue>,
    /// 通知メッセージ(変更しない場合は拒否理由)
    pub message: Option<String>,
}

/// 値をコンポーネント側が保持する設定項目のインポート・エクスポート。`field` はコンポーネントの通し番号、`current` は現在値
/// (一覧編集は行配列、色テーブルは編集中のテーブル、強調キーワードは選択中の 1 セットのみ)
pub trait PartExchange {
    /// ファイル `path` を読み込み、更新後の値を返す
    fn import(&self, field: usize, current: &SettingsValue, path: &Path) -> ImportReply;
    /// 現在値を `path` へ書き出す。Some は通知メッセージ
    fn export(&self, field: usize, current: &SettingsValue, path: &Path) -> Option<String>;
    /// 値によってエクスポートの既定ファイル名が変わる場合にその名前を返す。None は指定どおり
    fn export_file_name(&self, _field: usize, _current: &SettingsValue) -> Option<String> {
        None
    }
    /// 新規ファイル書き出しボタン用: 保存ダイアログの初期フォルダー(なければ作成)と既定ファイル名を返す。
    /// 準備できない場合はエラーメッセージ。None は何もしない
    fn save_target(&self, _field: usize) -> Option<Result<(PathBuf, String), String>> {
        None
    }
    /// 保存ダイアログで選択された `path` へ書き出す。`Ok` は成功メッセージ、`Err` は失敗メッセージ
    fn save_new(&self, _field: usize, _path: &Path) -> Result<String, String> {
        Ok(String::new())
    }
}

/// 固定フォルダーでファイルダイアログを開き、選択先を記憶しないルール
pub struct FixedFolder(pub PathBuf);

impl ImportExportFiles for FixedFolder {
    fn start_folder(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }

    fn chosen(&self, _path: &Path) {}

    fn export_refusal(&self, _path: &Path) -> Option<String> {
        None
    }

    fn has_folder(&self) -> bool {
        false
    }
}
