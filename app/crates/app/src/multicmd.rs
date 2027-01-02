//! マルチカーソル時のコマンド分類。どのコマンドをどう扱うかはここだけで決める。
//! コマンドが増えたときに分類漏れが起きないよう、バリアントを網羅的に列挙する。

use reppuu_core::{Command, moves_every_cursor};

use crate::keymap::{AppCommand, CopyKind, MacroOp};

/// マルチカーソル時のコマンドの扱い
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorUse {
    /// すべてのカーソルに対して実行する
    Every,
    /// カーソル構成を変えずに実行する(本文のキャレット・選択を使わないもの、または主カーソルのみを使うもの)
    Keep,
    /// 主カーソルのみに統合してから実行する
    Single,
}

/// コマンド `cmd` の扱い
pub(crate) fn cursor_use(cmd: AppCommand) -> CursorUse {
    use AppCommand as C;
    use CursorUse::{Every, Keep, Single};
    match cmd {
        C::Edit(c) => edit_use(c),
        C::Copy
        | C::Cut
        | C::Paste
        | C::RangeEdit { .. }
        | C::InsertDateTime { .. }
        | C::InsertRecent { .. }
        | C::ControlCode
        | C::SelectWord
        | C::SelectLine
        | C::SelectNextMatch
        | C::CursorsAtLineEnds => Every,
        C::CopyAs(kind) => copy_use(kind),
        C::MacroStep(op) => macro_use(op),
        C::PasteBox
        | C::FindPanel
        | C::FindNext
        | C::FindPrev
        | C::MarkToggle
        | C::BookmarkNext
        | C::BookmarkPrev
        | C::ISearch { .. }
        | C::SearchStartReturn
        | C::JumpHistoryPrev
        | C::JumpHistoryNext
        | C::JumpHistoryAdd
        | C::ReplacePanel
        | C::JumpPanel
        | C::GrepPanel
        | C::GrepReplacePanel
        | C::TagJump
        | C::TagJumpBack
        | C::DirectTagJump
        | C::KeywordTagJump
        | C::CloseAndTagJump
        | C::BracketMatch
        | C::Compare
        | C::DiffDialog
        | C::DiffNext
        | C::DiffPrev
        | C::ExecCommand
        | C::ExtHelp
        | C::ExtHtmlHelp
        | C::RowCut
        | C::Line(_)
        | C::DecodeSave { .. }
        | C::Reconvert => Single,
        // 単語補完はマルチカーソル時に候補を出さない(単一カーソルにも戻さない)
        C::Complete
        | C::ScrollLines(_)
        | C::Cancel
        | C::New
        | C::Open
        | C::Save
        | C::SaveAs
        | C::SaveAll
        | C::SaveAndClose
        | C::FileProperties
        | C::Browse
        | C::OpenTerminal { .. }
        | C::Redraw
        | C::BookmarkToggle
        | C::BookmarkClear
        | C::BookmarkList
        | C::Outline
        | C::MakeTagFile
        | C::DiffReset
        | C::ShowOutput
        | C::FileTree
        | C::SqlPlusRun
        | C::SqlPlusActivate
        | C::OpenHeaderSource
        | C::ToggleKeywordHelpAuto
        | C::CopyKeywordHelp
        | C::OpenKeywordDict
        | C::Wrap(_)
        | C::CsvDelimiter(_)
        | C::CsvQuote(_)
        | C::Reopen(_)
        | C::ReopenSame
        | C::ReopenCodePage
        | C::Close
        | C::CloseToUntitled
        | C::CloseAndOpen
        | C::CharsetDialog
        | C::SetInputEol(_)
        | C::ToggleViewMode
        | C::TypeList
        | C::TypeSettings
        | C::CommonSettings
        | C::HistoryManage
        | C::ProfileManager
        | C::FontSettings
        | C::ToggleToolbar
        | C::ToggleStatusBar
        | C::ToggleTabBar
        | C::ToggleFunctionKeys
        | C::ToggleMinimap
        | C::About
        | C::Manual(_)
        | C::CloseAll
        | C::QuitAll
        | C::ExitApp
        | C::CloseOthers
        | C::NextWindow
        | C::PrevWindow
        | C::WindowList
        | C::WindowManager
        | C::Cascade
        | C::TileStacked
        | C::TileSideBySide
        | C::ToggleTopmost
        | C::MaximizeVertically
        | C::MaximizeHorizontally
        | C::MinimizeAll
        | C::NewWindow
        | C::CloseGroup
        | C::ToggleGroup
        | C::CloseLeft
        | C::CloseRight
        | C::NextGroup
        | C::PrevGroup
        | C::MoveTabRight
        | C::MoveTabLeft
        | C::SeparateTab
        | C::JoinNext
        | C::JoinPrev
        | C::CopyFileName
        | C::CopyFilePath
        | C::OpenFolder
        | C::Split(_)
        | C::ToggleTable
        | C::ToggleTableHeader
        | C::Table(_)
        | C::Cell(_)
        | C::CenterLine
        | C::AutoScroll
        | C::Wheel { .. }
        | C::FontSize { .. }
        | C::CycleWrapColumn
        | C::ToggleSelectionBytes
        | C::ToggleOutline
        | C::FocusSearchBox
        | C::OpenList
        | C::CopyKeyBindings
        | C::ContextMenu
        | C::TabMenu
        | C::UserMenu(_)
        | C::KeyMacroRecord
        | C::KeyMacroRun
        | C::KeyMacroSave
        | C::KeyMacroLoad => Keep,
    }
}

/// 編集コマンドの扱い
fn edit_use(c: Command) -> CursorUse {
    match c {
        Command::Move { kind, .. } => {
            if moves_every_cursor(kind) {
                CursorUse::Every
            } else {
                CursorUse::Single
            }
        }
        Command::Backspace
        | Command::Delete
        | Command::DeleteWordLeft
        | Command::DeleteWordRight
        | Command::Newline
        | Command::Tab
        | Command::Undo
        | Command::Redo => CursorUse::Every,
        Command::ToggleOverwrite => CursorUse::Keep,
        Command::SelectAll
        | Command::BeginSelect { .. }
        | Command::BoxMove(_)
        | Command::Indent { .. } => CursorUse::Single,
    }
}

/// コピー種別の扱い。通常コピー以外は本文またはキャレット全体を使うため単一カーソルに戻す
fn copy_use(kind: CopyKind) -> CursorUse {
    match kind {
        CopyKind::Crlf
        | CopyKind::WrapBreaks
        | CopyKind::SelectedLines
        | CopyKind::Quoted
        | CopyKind::Numbered
        | CopyKind::Html { .. }
        | CopyKind::PathWithPos => CursorUse::Single,
        CopyKind::FolderName => CursorUse::Keep,
    }
}

/// キーマクロ専用操作の扱い。Grep は現在のキャレット・選択を使わない
fn macro_use(op: MacroOp) -> CursorUse {
    match op {
        MacroOp::ReplaceOne
        | MacroOp::ReplaceAll
        | MacroOp::MarkLines
        | MacroOp::JumpToLine
        | MacroOp::RunCommand => CursorUse::Single,
        MacroOp::Grep | MacroOp::GrepReplace => CursorUse::Keep,
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/multicmd/tests.rs"]
mod tests;
