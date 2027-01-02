//! OS ダイアログ内でのインポート・エクスポート用ファイル選択ヘルパー。
//! 規則(初期フォルダー・選択先の記憶・書き出し不可先)は `reppuu_platform` に集約している。

use std::path::PathBuf;

use reppuu_platform::{ImportExportFiles, NativeWindow, SettingsFileTexts};
use windows::Win32::Foundation::HWND;

use crate::dialog::WinFileDialog;

/// 読み込むファイルを選ぶ。選ばなかったら None
pub(crate) fn choose_import_file(
    owner: HWND,
    texts: &SettingsFileTexts,
    files: &dyn ImportExportFiles,
) -> Option<PathBuf> {
    reppuu_platform::choose_import_file(
        &WinFileDialog,
        NativeWindow(owner.0 as isize),
        texts,
        files,
    )
}

/// エクスポート先を選択する。キャンセル時は None。書き出し不可の場合はエラーメッセージ
pub(crate) fn choose_export_file(
    owner: HWND,
    texts: &SettingsFileTexts,
    files: &dyn ImportExportFiles,
) -> Option<Result<PathBuf, String>> {
    reppuu_platform::choose_export_file(
        &WinFileDialog,
        NativeWindow(owner.0 as isize),
        texts,
        files,
    )
}
