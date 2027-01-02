//! コマンドアイコン定義(Segoe Fluent Icons。Segoe MDL2 Assets にも同じ符号がある。Microsoft Learn の一覧で確認)。
//! ツールバーボタンとメニュー項目が同じテーブルを参照する。

use crate::keymap::{AppCommand, TableOp};
use crate::launch::TerminalKind;
use crate::manual::ManualPage;

/// アイコン符号テーブル。既定ツールバーで使用するものと、その他(メニューや追加ボタンで使用するもの)
const ICONS: &[(AppCommand, char)] = &[
    (AppCommand::New, '\u{E8A5}'),                              // Document
    (AppCommand::Open, '\u{E8E5}'),                             // OpenFile
    (AppCommand::Save, '\u{E74E}'),                             // Save
    (AppCommand::SaveAs, '\u{E792}'),                           // SaveAs
    (AppCommand::Edit(reppuu_core::Command::Undo), '\u{E7A7}'), // Undo
    (AppCommand::Edit(reppuu_core::Command::Redo), '\u{E7A6}'), // Redo
    (AppCommand::JumpHistoryPrev, '\u{E72B}'),                  // Back
    (AppCommand::JumpHistoryNext, '\u{E72A}'),                  // Forward
    (AppCommand::FindPanel, '\u{E721}'),                        // Search
    (AppCommand::FindNext, '\u{E74B}'),                         // Down
    (AppCommand::FindPrev, '\u{E74A}'),                         // Up
    // 置換用アイコンが一覧に無いため、入れ替えアイコン(Switch)を使用
    (AppCommand::ReplacePanel, '\u{E8AB}'),
    (AppCommand::MarkToggle, '\u{E7E6}'), // Highlight
    // 虫眼鏡+フォルダーのアイコンが一覧に無いため、フォルダー(OpenFolderHorizontal)を使用
    (AppCommand::GrepPanel, '\u{E838}'),
    (AppCommand::Outline, '\u{E8FD}'),        // BulletedList
    (AppCommand::CommonSettings, '\u{E713}'), // Settings(Segoe MDL2 Assets では Setting)
    // 既定ツールバー外のコマンドアイコン
    (AppCommand::Cut, '\u{E8C6}'),   // Cut
    (AppCommand::Copy, '\u{E8C8}'),  // Copy
    (AppCommand::Paste, '\u{E77F}'), // Paste
    (
        AppCommand::Edit(reppuu_core::Command::SelectAll),
        '\u{E8B3}',
    ), // SelectAll
    (AppCommand::Edit(reppuu_core::Command::Delete), '\u{E74D}'), // Delete
    (AppCommand::NewWindow, '\u{E78B}'), // NewWindow
    (AppCommand::Close, '\u{E8BB}'), // ChromeClose
    (AppCommand::OpenFolder, '\u{E8B7}'), // Folder
    (
        AppCommand::OpenTerminal {
            kind: TerminalKind::Cmd,
            admin: false,
        },
        '\u{E756}',
    ), // CommandPrompt
    (AppCommand::InsertDateTime { time: false }, '\u{E787}'), // Calendar
    (AppCommand::InsertDateTime { time: true }, '\u{E823}'), // Recent
    (AppCommand::Table(TableOp::Filter), '\u{E71C}'), // Filter
    (AppCommand::ToggleViewMode, '\u{E890}'), // View
    (AppCommand::BookmarkToggle, '\u{E8A4}'), // Bookmarks
    (AppCommand::TagJump, '\u{E8EC}'), // Tag
    (AppCommand::Redraw, '\u{E72C}'), // Refresh
    (AppCommand::FontSize { larger: true }, '\u{E8E8}'), // FontIncrease
    (AppCommand::FontSize { larger: false }, '\u{E8E7}'), // FontDecrease
    (AppCommand::KeyMacroRecord, '\u{E7C8}'), // Record
    (AppCommand::KeyMacroRun, '\u{E768}'), // Play
    (AppCommand::FontSettings, '\u{E8D2}'), // Font
    (AppCommand::HistoryManage, '\u{E81C}'), // History
    (AppCommand::WindowList, '\u{E8A9}'), // ViewAll
    (AppCommand::ToggleTopmost, '\u{E718}'), // Pin
    (AppCommand::Manual(ManualPage::Contents), '\u{E82D}'), // Dictionary
    (AppCommand::ExtHelp, '\u{E897}'), // Help
    (AppCommand::About, '\u{E946}'), // Info
];

/// コマンド `cmd` に対応するアイコン文字。未定義のコマンドは None(アイコン非表示)
pub(crate) fn command_icon(cmd: AppCommand) -> Option<char> {
    ICONS.iter().find(|(c, _)| *c == cmd).map(|(_, ch)| *ch)
}

#[cfg(test)]
#[path = "../../../test/app/unit/icons/tests.rs"]
mod tests;
