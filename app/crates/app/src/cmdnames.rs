//! コマンド名一覧テーブル: 全コマンドを引数まで確定した 1 行ずつに並べる。
//! 各行の識別名は `種別.名前`(例: `File.New`)で、設定ファイルやキーマクロファイルに記述されるため一度決めたら変更しない。
//! 表示名は、メニューにあるものはメニュー文言、ないものは行が保持する文言 ID から生成する。

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    CharCode, CharConv, Command, Conversion, EolKind, LineOp, MoveKind as M, RangeKind,
};
use reppuu_csv::{Delimiter, Quote};
use reppuu_view::{Move, Select, SplitMenu};

use crate::config::{WRAP_COLUMN_FROM_SETTINGS, WrapMode};
use crate::isearch::ISearchKind;
use crate::keymap::{
    AppCommand as C, CopyKind, MacroOp, TableKey, TableOp, WheelDir, chars, conv, line, mv, range,
};
use crate::keytable::{box_move, edit, indent};
use crate::launch::TerminalKind;
use crate::manual::ManualPage;
use crate::menu::{HEADING_SEPARATOR, command_full_name, tooltip_name};

use Category::{File, Go, Help, Table, Tools, View, Window};

/// 種別(表の並びもこの順)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category {
    File,
    Edit,
    Search,
    Go,
    View,
    Tools,
    Window,
    Help,
    /// 右クリックメニュー・タブメニュー・メニュー1〜23 を表示するコマンド
    Menu,
    /// 表ペインのセル移動・選択・編集
    Table,
}

impl Category {
    /// 識別名のプレフィックス(列挙子名と同一)
    pub(crate) const fn prefix(self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Edit => "Edit",
            Category::Search => "Search",
            Category::Go => "Go",
            Category::View => "View",
            Category::Tools => "Tools",
            Category::Window => "Window",
            Category::Help => "Help",
            Category::Menu => "Menu",
            Category::Table => "Table",
        }
    }
}

/// 表示名の出どころ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Label {
    /// メニュー項目文言(サブメニューは「見出し ▸ 項目」)
    FromMenu,
    /// 文言 ID 単体
    Own(Id),
    /// 見出しと項目の文言 ID(「見出し ▸ 項目」)
    Under(Id, Id),
    /// 番号埋め込み用文言 ID(`{0}` に番号)と番号
    Numbered(Id, u8),
}

/// テーブルの 1 行(引数まで確定した 1 コマンド)
#[derive(Clone, Copy, Debug)]
pub(crate) struct CommandRow {
    pub category: Category,
    /// 識別名の名前部分
    pub name: &'static str,
    pub command: C,
    pub label: Label,
    /// キーマクロに記録するか(`is_recorded`)
    pub record: bool,
}

impl CommandRow {
    /// キー割り当て・カスタムメニューの機能一覧に表示できるか(引数なしでは実行できない手順のみの行は除外)
    pub(crate) fn assignable(&self) -> bool {
        !matches!(self.command, C::MacroStep(_))
    }
}

/// コマンドがキーマクロに記録されるか。文書・キャレット・選択を変更するもの(編集・移動・選択・クリップボード・変換・挿入・
/// インデント・ブックマーク・検索マーク・タグジャンプ・移動履歴・折り返し方法・開き直す・再描画・フォント拡大縮小・
/// 文字カウント方法・検索)は記録し、ウィンドウ・ファイル・設定・画面開閉系(ダイアログ・パネル・メニュー・ウィンドウ/タブ操作・
/// 保存・設定トグル・スクロール・ホイール・補完・キーマクロの 4 操作)は記録しない
pub(crate) const fn is_recorded(cmd: C) -> bool {
    match cmd {
        // 列幅の自動調整は表示のみ。列の絞り込みはダイアログを開くのみ(ダイアログ内操作は記録しない)
        C::Table(TableOp::FitColumns | TableOp::FilterColumn) => false,
        C::Edit(_)
        | C::Copy
        | C::Cut
        | C::Paste
        | C::PasteBox
        | C::Cancel
        | C::Redraw
        | C::FindNext
        | C::FindPrev
        | C::MarkToggle
        | C::BookmarkToggle
        | C::BookmarkNext
        | C::BookmarkPrev
        | C::BookmarkClear
        | C::SearchStartReturn
        | C::JumpHistoryPrev
        | C::JumpHistoryNext
        | C::JumpHistoryAdd
        | C::TagJump
        | C::TagJumpBack
        | C::BracketMatch
        | C::DiffNext
        | C::DiffPrev
        | C::Wrap(_)
        | C::Reopen(_)
        | C::ReopenSame
        | C::SetInputEol(_)
        | C::CopyFileName
        | C::CopyFilePath
        | C::Cell(_)
        | C::RowCut
        | C::Line(_)
        | C::RangeEdit { .. }
        | C::InsertDateTime { .. }
        | C::InsertRecent { .. }
        | C::CopyAs(_)
        | C::SelectWord
        | C::SelectLine
        | C::SelectNextMatch
        | C::CursorsAtLineEnds
        | C::FontSize { .. }
        | C::ToggleSelectionBytes
        | C::CopyKeyBindings
        | C::MacroStep(_)
        | C::Table(_) => true,
        _ => false,
    }
}

/// 全行(定義順のまま)
pub(crate) fn rows() -> &'static [CommandRow] {
    ROWS
}

/// コマンドに対応する行
pub(crate) fn row_of_command(command: C) -> Option<&'static CommandRow> {
    ROWS.iter().find(|row| row.command == command)
}

/// 識別名(`File.New` など。大文字小文字を区別)に対応する行
pub(crate) fn row_of_id(id: &str) -> Option<&'static CommandRow> {
    let (head, name) = id.split_once('.')?;
    ROWS.iter()
        .find(|row| row.category.prefix() == head && row.name == name)
}

/// 行の識別名
pub(crate) fn row_id(row: &CommandRow) -> String {
    format!("{}.{}", row.category.prefix(), row.name)
}

/// 行の表示名(現在の UI 言語。アクセスキー括弧・`&`・末尾の「...」を除去)
pub(crate) fn row_label(row: &CommandRow) -> String {
    match row.label {
        Label::FromMenu => command_full_name(row.command).unwrap_or_else(|| row_id(row)),
        Label::Own(id) => tooltip_name(tr(id)),
        Label::Under(heading, item) => format!(
            "{}{HEADING_SEPARATOR}{}",
            tooltip_name(tr(heading)),
            tooltip_name(tr(item))
        ),
        Label::Numbered(id, number) => trf(id, &[&number.to_string()]),
    }
}

// ---- 定義用ヘルパー ----

/// メニューにあるコマンドの行
const fn menu(category: Category, name: &'static str, command: C) -> CommandRow {
    row(category, name, command, Label::FromMenu)
}

/// 行を生成する(記録フラグはコマンドから導出)
const fn row(category: Category, name: &'static str, command: C, label: Label) -> CommandRow {
    CommandRow {
        category,
        name,
        command,
        label,
        record: is_recorded(command),
    }
}

/// メニューにないコマンドの行(文言 ID 単体)
const fn own(category: Category, name: &'static str, command: C, text: Id) -> CommandRow {
    row(category, name, command, Label::Own(text))
}

/// メニューにないコマンドの行(見出しと項目の文言 ID)
const fn under(
    category: Category,
    name: &'static str,
    command: C,
    heading: Id,
    item: Id,
) -> CommandRow {
    row(category, name, command, Label::Under(heading, item))
}

/// メニュー 1〜23 を表示する行(種別はカスタムメニュー。表示名は「メニュー」+ 番号)
const fn user_menu_row(name: &'static str, number: u8) -> CommandRow {
    row(
        Category::Menu,
        name,
        C::UserMenu(number),
        Label::Numbered(Id::CmdNameUserMenu, number),
    )
}

/// ホイール操作の行(`page` が真なら 1 ノッチで 1 ページ移動)
const fn wheel_row(name: &'static str, dir: WheelDir, page: bool, text: Id) -> CommandRow {
    own(Go, name, C::Wheel { dir, page }, text)
}

/// 表ペインのセル操作
const fn cell(key: TableKey) -> C {
    C::Cell(key)
}

/// 表ペインで現在のセルを移動する(`extend` が真なら選択範囲を拡張)
const fn cell_move(target: Move, extend: bool) -> C {
    C::Cell(TableKey::Move { mv: target, extend })
}

/// 表ペインの「セルの選択を広げる」行
const fn extend_row(name: &'static str, target: Move, item: Id) -> CommandRow {
    under(
        Category::Table,
        name,
        cell_move(target, true),
        Id::CmdNameExtendCell,
        item,
    )
}

/// 表ペインの「セルの移動」行
const fn move_row(name: &'static str, target: Move, item: Id) -> CommandRow {
    under(
        Category::Table,
        name,
        cell_move(target, false),
        Id::CmdNameMoveCell,
        item,
    )
}

/// 全コマンド行。種別順に、メニュー項目(メニュー順)、続いてメニュー外の項目を並べる
const ROWS: &[CommandRow] = &[
    // ---- ファイル ----
    menu(File, "New", C::New),
    menu(File, "NewWindow", C::NewWindow),
    menu(File, "Open", C::Open),
    menu(File, "OpenHeaderSource", C::OpenHeaderSource),
    menu(File, "Save", C::Save),
    menu(File, "SaveAs", C::SaveAs),
    menu(File, "SaveAll", C::SaveAll),
    menu(File, "SaveAndClose", C::SaveAndClose),
    menu(File, "ReopenCurrent", C::ReopenSame),
    menu(File, "ReopenSjis", C::Reopen(CharCode::Sjis)),
    menu(File, "ReopenJis", C::Reopen(CharCode::Jis)),
    menu(File, "ReopenEuc", C::Reopen(CharCode::EucJp)),
    menu(File, "ReopenLatin1", C::Reopen(CharCode::Latin1)),
    menu(File, "ReopenUtf16", C::Reopen(CharCode::Utf16Le)),
    menu(File, "ReopenUtf16Be", C::Reopen(CharCode::Utf16Be)),
    menu(File, "ReopenUtf8", C::Reopen(CharCode::Utf8)),
    menu(File, "ReopenCesu8", C::Reopen(CharCode::Cesu8)),
    menu(File, "ReopenUtf7", C::Reopen(CharCode::Utf7)),
    menu(File, "ReopenCodePage", C::ReopenCodePage),
    menu(File, "SetEncoding", C::CharsetDialog),
    menu(File, "FileProperties", C::FileProperties),
    menu(File, "OpenInDefaultApp", C::Browse),
    menu(File, "OpenContainingFolder", C::OpenFolder),
    menu(
        File,
        "TerminalCmd",
        C::OpenTerminal {
            kind: TerminalKind::Cmd,
            admin: false,
        },
    ),
    menu(
        File,
        "TerminalPowerShell",
        C::OpenTerminal {
            kind: TerminalKind::PowerShell,
            admin: false,
        },
    ),
    menu(
        File,
        "TerminalCmdAdmin",
        C::OpenTerminal {
            kind: TerminalKind::Cmd,
            admin: true,
        },
    ),
    menu(
        File,
        "TerminalPowerShellAdmin",
        C::OpenTerminal {
            kind: TerminalKind::PowerShell,
            admin: true,
        },
    ),
    menu(File, "Close", C::Close),
    menu(File, "CloseAndNew", C::CloseToUntitled),
    menu(File, "CloseAndOpen", C::CloseAndOpen),
    menu(File, "CloseGroup", C::CloseGroup),
    menu(File, "Exit", C::ExitApp),
    own(File, "CloseAllAndQuit", C::QuitAll, Id::CmdNameQuitAll),
    own(File, "OpenList", C::OpenList, Id::CmdNameOpenList),
    // ---- 編集 ----
    menu(Category::Edit, "Undo", edit(Command::Undo)),
    menu(Category::Edit, "Redo", edit(Command::Redo)),
    menu(Category::Edit, "Cut", C::Cut),
    menu(Category::Edit, "Copy", C::Copy),
    menu(Category::Edit, "Paste", C::Paste),
    menu(Category::Edit, "PasteBox", C::PasteBox),
    menu(Category::Edit, "Delete", edit(Command::Delete)),
    menu(Category::Edit, "Backspace", edit(Command::Backspace)),
    menu(Category::Edit, "SelectAll", edit(Command::SelectAll)),
    menu(Category::Edit, "SelectWord", C::SelectWord),
    menu(Category::Edit, "SelectNextMatch", C::SelectNextMatch),
    menu(Category::Edit, "CursorsAtLineEnds", C::CursorsAtLineEnds),
    menu(Category::Edit, "CopyCrlf", C::CopyAs(CopyKind::Crlf)),
    menu(
        Category::Edit,
        "CopyWrapBreaks",
        C::CopyAs(CopyKind::WrapBreaks),
    ),
    menu(
        Category::Edit,
        "CopySelectedLines",
        C::CopyAs(CopyKind::SelectedLines),
    ),
    menu(Category::Edit, "CopyQuoted", C::CopyAs(CopyKind::Quoted)),
    menu(
        Category::Edit,
        "CopyNumbered",
        C::CopyAs(CopyKind::Numbered),
    ),
    menu(
        Category::Edit,
        "CopyHtml",
        C::CopyAs(CopyKind::Html { numbered: false }),
    ),
    menu(
        Category::Edit,
        "CopyHtmlNumbered",
        C::CopyAs(CopyKind::Html { numbered: true }),
    ),
    menu(Category::Edit, "CopyFileName", C::CopyFileName),
    menu(Category::Edit, "CopyFilePath", C::CopyFilePath),
    menu(
        Category::Edit,
        "CopyPathWithPosition",
        C::CopyAs(CopyKind::PathWithPos),
    ),
    menu(
        Category::Edit,
        "InsertDate",
        C::InsertDateTime { time: false },
    ),
    menu(
        Category::Edit,
        "InsertTime",
        C::InsertDateTime { time: true },
    ),
    menu(Category::Edit, "InsertControlCode", C::ControlCode),
    menu(
        Category::Edit,
        "InsertRecentFiles",
        C::InsertRecent { folders: false },
    ),
    menu(
        Category::Edit,
        "InsertRecentFolders",
        C::InsertRecent { folders: true },
    ),
    menu(Category::Edit, "DuplicateLine", line(LineOp::RowDuplicate)),
    menu(
        Category::Edit,
        "MoveLineUp",
        line(LineOp::LineMove { up: true }),
    ),
    menu(
        Category::Edit,
        "MoveLineDown",
        line(LineOp::LineMove { up: false }),
    ),
    menu(
        Category::Edit,
        "SortAscending",
        line(LineOp::Sort { descending: false }),
    ),
    menu(
        Category::Edit,
        "SortDescending",
        line(LineOp::Sort { descending: true }),
    ),
    menu(
        Category::Edit,
        "RemoveConsecutiveDuplicates",
        line(LineOp::RemoveDuplicates),
    ),
    menu(Category::Edit, "DeleteWord", range(RangeKind::Word, false)),
    menu(Category::Edit, "CutWord", range(RangeKind::Word, true)),
    menu(
        Category::Edit,
        "DeleteToWordStart",
        edit(Command::DeleteWordLeft),
    ),
    menu(
        Category::Edit,
        "DeleteToWordEnd",
        edit(Command::DeleteWordRight),
    ),
    menu(
        Category::Edit,
        "DeleteToLineStart",
        range(RangeKind::ToLineHead, false),
    ),
    menu(
        Category::Edit,
        "DeleteToLineEnd",
        range(RangeKind::ToLineEnd, false),
    ),
    menu(
        Category::Edit,
        "CutToLineStart",
        range(RangeKind::ToLineHead, true),
    ),
    menu(
        Category::Edit,
        "CutToLineEnd",
        range(RangeKind::ToLineEnd, true),
    ),
    menu(Category::Edit, "DeleteLine", line(LineOp::RowDelete)),
    menu(Category::Edit, "CutLine", C::RowCut),
    menu(Category::Edit, "IndentWithTab", edit(Command::Tab)),
    menu(Category::Edit, "OutdentWithTab", indent(false, true)),
    menu(Category::Edit, "IndentWithSpaces", indent(true, false)),
    menu(Category::Edit, "OutdentWithSpaces", indent(true, true)),
    menu(
        Category::Edit,
        "TrimLeadingWhitespace",
        line(LineOp::TrimBlank { head: true }),
    ),
    menu(
        Category::Edit,
        "TrimTrailingWhitespace",
        line(LineOp::TrimBlank { head: false }),
    ),
    menu(Category::Edit, "TabsToSpaces", line(LineOp::TabsToSpaces)),
    menu(Category::Edit, "SpacesToTabs", line(LineOp::SpacesToTabs)),
    menu(Category::Edit, "Reconvert", C::Reconvert),
    menu(Category::Edit, "Lowercase", chars(CharConv::Lower)),
    menu(Category::Edit, "Uppercase", chars(CharConv::Upper)),
    menu(Category::Edit, "FullToHalfWidth", chars(CharConv::ToHalf)),
    menu(
        Category::Edit,
        "ToFullKatakana",
        chars(CharConv::ToFullKatakana),
    ),
    menu(
        Category::Edit,
        "ToFullHiragana",
        chars(CharConv::ToFullHiragana),
    ),
    menu(
        Category::Edit,
        "AlnumToHalfWidth",
        chars(CharConv::FullAlnumToHalf),
    ),
    menu(
        Category::Edit,
        "AlnumToFullWidth",
        chars(CharConv::HalfAlnumToFull),
    ),
    menu(
        Category::Edit,
        "KatakanaToHalfWidth",
        chars(CharConv::FullKatakanaToHalf),
    ),
    menu(
        Category::Edit,
        "HalfKatakanaToFullKatakana",
        chars(CharConv::HalfKatakanaToFullKatakana),
    ),
    menu(
        Category::Edit,
        "HalfKatakanaToHiragana",
        chars(CharConv::HalfKatakanaToFullHiragana),
    ),
    menu(
        Category::Edit,
        "CodeAutoToSjis",
        conv(Conversion::AutoToSjis),
    ),
    menu(
        Category::Edit,
        "CodeMailToSjis",
        conv(Conversion::MailToSjis),
    ),
    menu(Category::Edit, "CodeEucToSjis", conv(Conversion::EucToSjis)),
    menu(
        Category::Edit,
        "CodeUtf16ToSjis",
        conv(Conversion::Utf16ToSjis),
    ),
    menu(
        Category::Edit,
        "CodeUtf16BeToSjis",
        conv(Conversion::Utf16BeToSjis),
    ),
    menu(
        Category::Edit,
        "CodeUtf8ToSjis",
        conv(Conversion::Utf8ToSjis),
    ),
    menu(
        Category::Edit,
        "CodeUtf7ToSjis",
        conv(Conversion::Utf7ToSjis),
    ),
    menu(Category::Edit, "CodeSjisToJis", conv(Conversion::SjisToJis)),
    menu(Category::Edit, "CodeSjisToEuc", conv(Conversion::SjisToEuc)),
    menu(
        Category::Edit,
        "CodeSjisToUtf8",
        conv(Conversion::SjisToUtf8),
    ),
    menu(
        Category::Edit,
        "CodeSjisToUtf7",
        conv(Conversion::SjisToUtf7),
    ),
    menu(
        Category::Edit,
        "DecodeBase64AndSave",
        C::DecodeSave { uu: false },
    ),
    menu(
        Category::Edit,
        "DecodeUuAndSave",
        C::DecodeSave { uu: true },
    ),
    menu(Category::Edit, "InsertRows", C::Table(TableOp::InsertRows)),
    menu(Category::Edit, "DeleteRows", C::Table(TableOp::DeleteRows)),
    menu(
        Category::Edit,
        "InsertColumns",
        C::Table(TableOp::InsertCols),
    ),
    menu(
        Category::Edit,
        "DeleteColumns",
        C::Table(TableOp::DeleteCols),
    ),
    menu(Category::Edit, "FitColumns", C::Table(TableOp::FitColumns)),
    menu(
        Category::Edit,
        "SortTableAscending",
        C::Table(TableOp::SortAscending),
    ),
    menu(
        Category::Edit,
        "SortTableDescending",
        C::Table(TableOp::SortDescending),
    ),
    menu(Category::Edit, "Filter", C::Table(TableOp::Filter)),
    menu(
        Category::Edit,
        "FilterColumn",
        C::Table(TableOp::FilterColumn),
    ),
    menu(
        Category::Edit,
        "FilterBySelectedValue",
        C::Table(TableOp::FilterByValue),
    ),
    menu(
        Category::Edit,
        "RemoveFilter",
        C::Table(TableOp::RemoveFilter),
    ),
    menu(
        Category::Edit,
        "ReapplyFilter",
        C::Table(TableOp::ReapplyFilter),
    ),
    menu(Category::Edit, "InsertMode", edit(Command::ToggleOverwrite)),
    menu(Category::Edit, "ViewMode", C::ToggleViewMode),
    menu(
        Category::Edit,
        "InputEolCrlf",
        C::SetInputEol(EolKind::Crlf),
    ),
    menu(Category::Edit, "InputEolLf", C::SetInputEol(EolKind::Lf)),
    menu(Category::Edit, "InputEolCr", C::SetInputEol(EolKind::Cr)),
    own(
        Category::Edit,
        "Newline",
        edit(Command::Newline),
        Id::CmdNameNewLine,
    ),
    own(
        Category::Edit,
        "CancelMode",
        C::Cancel,
        Id::CmdNameCancelMode,
    ),
    own(
        Category::Edit,
        "SelectLine",
        C::SelectLine,
        Id::CmdNameSelectLine,
    ),
    own(
        Category::Edit,
        "CopyFolderName",
        C::CopyAs(CopyKind::FolderName),
        Id::CmdNameCopyFolderName,
    ),
    // ---- 検索 ----
    menu(Category::Search, "Find", C::FindPanel),
    menu(Category::Search, "FindNext", C::FindNext),
    menu(Category::Search, "FindPrevious", C::FindPrev),
    menu(Category::Search, "Replace", C::ReplacePanel),
    menu(
        Category::Search,
        "ISearchNext",
        C::ISearch {
            backward: false,
            kind: ISearchKind::Plain,
        },
    ),
    menu(
        Category::Search,
        "ISearchPrevious",
        C::ISearch {
            backward: true,
            kind: ISearchKind::Plain,
        },
    ),
    menu(
        Category::Search,
        "ISearchRegexNext",
        C::ISearch {
            backward: false,
            kind: ISearchKind::Regex,
        },
    ),
    menu(
        Category::Search,
        "ISearchRegexPrevious",
        C::ISearch {
            backward: true,
            kind: ISearchKind::Regex,
        },
    ),
    menu(
        Category::Search,
        "ISearchMigemoNext",
        C::ISearch {
            backward: false,
            kind: ISearchKind::Migemo,
        },
    ),
    menu(
        Category::Search,
        "ISearchMigemoPrevious",
        C::ISearch {
            backward: true,
            kind: ISearchKind::Migemo,
        },
    ),
    menu(Category::Search, "ToggleSearchMarks", C::MarkToggle),
    menu(Category::Search, "BackToSearchStart", C::SearchStartReturn),
    menu(Category::Search, "Grep", C::GrepPanel),
    menu(Category::Search, "GrepReplace", C::GrepReplacePanel),
    own(
        Category::Search,
        "GoToSearchBox",
        C::FocusSearchBox,
        Id::CmdNameGoToSearchBox,
    ),
    own(
        Category::Search,
        "ReplaceOne",
        C::MacroStep(MacroOp::ReplaceOne),
        Id::CmdNameStepReplaceOne,
    ),
    own(
        Category::Search,
        "ReplaceAll",
        C::MacroStep(MacroOp::ReplaceAll),
        Id::CmdNameStepReplaceAll,
    ),
    own(
        Category::Search,
        "MarkMatchingLines",
        C::MacroStep(MacroOp::MarkLines),
        Id::CmdNameStepMarkLines,
    ),
    own(
        Category::Search,
        "GrepRun",
        C::MacroStep(MacroOp::Grep),
        Id::CmdNameStepGrep,
    ),
    own(
        Category::Search,
        "GrepReplaceRun",
        C::MacroStep(MacroOp::GrepReplace),
        Id::CmdNameStepGrepReplace,
    ),
    // ---- 移動 ----
    menu(Go, "JumpBack", C::JumpHistoryPrev),
    menu(Go, "JumpForward", C::JumpHistoryNext),
    menu(Go, "AddJumpPosition", C::JumpHistoryAdd),
    menu(Go, "GoToLine", C::JumpPanel),
    menu(Go, "MatchingBracket", C::BracketMatch),
    menu(Go, "TagJump", C::TagJump),
    menu(Go, "TagJumpBack", C::TagJumpBack),
    menu(Go, "DirectTagJump", C::DirectTagJump),
    menu(Go, "KeywordTagJump", C::KeywordTagJump),
    menu(Go, "MakeTagFile", C::MakeTagFile),
    menu(Go, "ToggleBookmark", C::BookmarkToggle),
    menu(Go, "NextBookmark", C::BookmarkNext),
    menu(Go, "PreviousBookmark", C::BookmarkPrev),
    menu(Go, "ClearBookmarks", C::BookmarkClear),
    menu(Go, "BookmarkList", C::BookmarkList),
    menu(Go, "NextChange", mv(M::ModifiedNext, false)),
    menu(Go, "PreviousChange", mv(M::ModifiedPrev, false)),
    menu(Go, "NextDifference", C::DiffNext),
    menu(Go, "PreviousDifference", C::DiffPrev),
    menu(Go, "NextOutlineItem", mv(M::FuncMarkNext, false)),
    menu(Go, "PreviousOutlineItem", mv(M::FuncMarkPrev, false)),
    menu(Go, "CursorUp2", mv(M::Up2, false)),
    menu(Go, "CursorDown2", mv(M::Down2, false)),
    menu(Go, "CursorWordLeft", mv(M::WordLeft, false)),
    menu(Go, "CursorWordRight", mv(M::WordRight, false)),
    menu(Go, "CursorPreviousParagraph", mv(M::ParaPrev, false)),
    menu(Go, "CursorNextParagraph", mv(M::ParaNext, false)),
    menu(Go, "CursorLineStart", mv(M::LineStart, false)),
    menu(Go, "CursorLineEnd", mv(M::LineEnd, false)),
    menu(Go, "CursorPageUp", mv(M::PageUp, false)),
    menu(Go, "CursorPageDown", mv(M::PageDown, false)),
    menu(Go, "CursorTopOfFile", mv(M::DocStart, false)),
    menu(Go, "CursorBottomOfFile", mv(M::DocEnd, false)),
    menu(Go, "CenterLine", C::CenterLine),
    menu(
        Go,
        "SelectMode",
        edit(Command::BeginSelect { boxed: false }),
    ),
    menu(Go, "SelectUp2", mv(M::Up2, true)),
    menu(Go, "SelectDown2", mv(M::Down2, true)),
    menu(Go, "SelectWordLeft", mv(M::WordLeft, true)),
    menu(Go, "SelectWordRight", mv(M::WordRight, true)),
    menu(Go, "SelectPreviousParagraph", mv(M::ParaPrev, true)),
    menu(Go, "SelectNextParagraph", mv(M::ParaNext, true)),
    menu(Go, "SelectLineStart", mv(M::LineStart, true)),
    menu(Go, "SelectLineEnd", mv(M::LineEnd, true)),
    menu(Go, "SelectPageUp", mv(M::PageUp, true)),
    menu(Go, "SelectPageDown", mv(M::PageDown, true)),
    menu(Go, "SelectTopOfFile", mv(M::DocStart, true)),
    menu(Go, "SelectBottomOfFile", mv(M::DocEnd, true)),
    menu(Go, "SelectNextChange", mv(M::ModifiedNext, true)),
    menu(Go, "SelectPreviousChange", mv(M::ModifiedPrev, true)),
    menu(Go, "BoxMode", edit(Command::BeginSelect { boxed: true })),
    menu(Go, "BoxUp2", box_move(M::Up2)),
    menu(Go, "BoxDown2", box_move(M::Down2)),
    menu(Go, "BoxWordLeft", box_move(M::WordLeft)),
    menu(Go, "BoxWordRight", box_move(M::WordRight)),
    menu(Go, "BoxLogicalLineStart", box_move(M::LogicalLineStart)),
    menu(Go, "BoxLineStart", box_move(M::LineStart)),
    menu(Go, "BoxLineEnd", box_move(M::LineEnd)),
    menu(Go, "BoxPageUp", box_move(M::PageUp)),
    menu(Go, "BoxPageDown", box_move(M::PageDown)),
    menu(Go, "BoxTopOfFile", box_move(M::DocStart)),
    menu(Go, "BoxBottomOfFile", box_move(M::DocEnd)),
    under(
        Go,
        "CursorLeft",
        mv(M::Left, false),
        Id::MenuCursorSub,
        Id::CmdNameLeft,
    ),
    under(
        Go,
        "CursorRight",
        mv(M::Right, false),
        Id::MenuCursorSub,
        Id::CmdNameRight,
    ),
    under(
        Go,
        "CursorUp",
        mv(M::Up, false),
        Id::MenuCursorSub,
        Id::CmdNameUp,
    ),
    under(
        Go,
        "CursorDown",
        mv(M::Down, false),
        Id::MenuCursorSub,
        Id::CmdNameDown,
    ),
    under(
        Go,
        "SelectLeft",
        mv(M::Left, true),
        Id::MenuSelectSub,
        Id::CmdNameLeft,
    ),
    under(
        Go,
        "SelectRight",
        mv(M::Right, true),
        Id::MenuSelectSub,
        Id::CmdNameRight,
    ),
    under(
        Go,
        "SelectUp",
        mv(M::Up, true),
        Id::MenuSelectSub,
        Id::CmdNameUp,
    ),
    under(
        Go,
        "SelectDown",
        mv(M::Down, true),
        Id::MenuSelectSub,
        Id::CmdNameDown,
    ),
    under(
        Go,
        "BoxLeft",
        box_move(M::Left),
        Id::MenuBoxSelectSub,
        Id::CmdNameLeft,
    ),
    under(
        Go,
        "BoxRight",
        box_move(M::Right),
        Id::MenuBoxSelectSub,
        Id::CmdNameRight,
    ),
    under(
        Go,
        "BoxUp",
        box_move(M::Up),
        Id::MenuBoxSelectSub,
        Id::CmdNameUp,
    ),
    under(
        Go,
        "BoxDown",
        box_move(M::Down),
        Id::MenuBoxSelectSub,
        Id::CmdNameDown,
    ),
    under(
        Go,
        "CursorHalfPageUp",
        mv(M::HalfPageUp, false),
        Id::MenuCursorSub,
        Id::CmdNameHalfPageUp,
    ),
    under(
        Go,
        "CursorHalfPageDown",
        mv(M::HalfPageDown, false),
        Id::MenuCursorSub,
        Id::CmdNameHalfPageDown,
    ),
    under(
        Go,
        "SelectHalfPageUp",
        mv(M::HalfPageUp, true),
        Id::MenuSelectSub,
        Id::CmdNameHalfPageUp,
    ),
    under(
        Go,
        "SelectHalfPageDown",
        mv(M::HalfPageDown, true),
        Id::MenuSelectSub,
        Id::CmdNameHalfPageDown,
    ),
    under(
        Go,
        "BoxHalfPageUp",
        box_move(M::HalfPageUp),
        Id::MenuBoxSelectSub,
        Id::CmdNameHalfPageUp,
    ),
    under(
        Go,
        "BoxHalfPageDown",
        box_move(M::HalfPageDown),
        Id::MenuBoxSelectSub,
        Id::CmdNameHalfPageDown,
    ),
    own(Go, "ScrollUp", C::ScrollLines(-1), Id::CmdNameScrollUp),
    own(Go, "ScrollDown", C::ScrollLines(1), Id::CmdNameScrollDown),
    own(Go, "AutoScroll", C::AutoScroll, Id::CmdNameAutoScroll),
    wheel_row("WheelUp", WheelDir::Up, false, Id::CmdNameWheelUp),
    wheel_row("WheelDown", WheelDir::Down, false, Id::CmdNameWheelDown),
    wheel_row("WheelLeft", WheelDir::Left, false, Id::CmdNameWheelLeft),
    wheel_row("WheelRight", WheelDir::Right, false, Id::CmdNameWheelRight),
    wheel_row("WheelPageUp", WheelDir::Up, true, Id::CmdNameWheelPageUp),
    wheel_row(
        "WheelPageDown",
        WheelDir::Down,
        true,
        Id::CmdNameWheelPageDown,
    ),
    wheel_row(
        "WheelPageLeft",
        WheelDir::Left,
        true,
        Id::CmdNameWheelPageLeft,
    ),
    wheel_row(
        "WheelPageRight",
        WheelDir::Right,
        true,
        Id::CmdNameWheelPageRight,
    ),
    own(
        Go,
        "CloseAndTagJump",
        C::CloseAndTagJump,
        Id::CmdNameCloseAndTagJump,
    ),
    own(
        Go,
        "JumpToLine",
        C::MacroStep(MacroOp::JumpToLine),
        Id::CmdNameStepJumpToLine,
    ),
    // ---- 表示 ----
    menu(View, "Toolbar", C::ToggleToolbar),
    menu(View, "TabBar", C::ToggleTabBar),
    menu(View, "StatusBar", C::ToggleStatusBar),
    menu(View, "CountSelectionInBytes", C::ToggleSelectionBytes),
    menu(View, "FunctionKeys", C::ToggleFunctionKeys),
    menu(View, "Minimap", C::ToggleMinimap),
    menu(View, "WrapNone", C::Wrap(WrapMode::None)),
    menu(
        View,
        "WrapColumn",
        C::Wrap(WrapMode::Column(WRAP_COLUMN_FROM_SETTINGS)),
    ),
    menu(View, "WrapWindow", C::Wrap(WrapMode::Window)),
    menu(View, "CycleWrapColumn", C::CycleWrapColumn),
    menu(View, "SplitTopBottom", C::Split(SplitMenu::Horz)),
    menu(View, "SplitLeftRight", C::Split(SplitMenu::Vert)),
    menu(View, "SplitFourWays", C::Split(SplitMenu::Both)),
    menu(View, "Outline", C::Outline),
    menu(View, "FileTree", C::FileTree),
    menu(View, "KeywordHelpAuto", C::ToggleKeywordHelpAuto),
    menu(View, "TableView", C::ToggleTable),
    menu(View, "FreezeHeaderRow", C::ToggleTableHeader),
    menu(View, "CsvDelimiterAuto", C::CsvDelimiter(None)),
    menu(
        View,
        "CsvDelimiterComma",
        C::CsvDelimiter(Some(Delimiter::Comma)),
    ),
    menu(
        View,
        "CsvDelimiterTab",
        C::CsvDelimiter(Some(Delimiter::Tab)),
    ),
    menu(
        View,
        "CsvDelimiterSemicolon",
        C::CsvDelimiter(Some(Delimiter::Semicolon)),
    ),
    menu(
        View,
        "CsvDelimiterBar",
        C::CsvDelimiter(Some(Delimiter::Bar)),
    ),
    menu(View, "CsvQuoteAuto", C::CsvQuote(None)),
    menu(View, "CsvQuoteDouble", C::CsvQuote(Some(Quote::Double))),
    menu(View, "CsvQuoteSingle", C::CsvQuote(Some(Quote::Single))),
    menu(View, "CsvQuoteNone", C::CsvQuote(Some(Quote::None))),
    menu(View, "Redraw", C::Redraw),
    own(
        View,
        "LargerFont",
        C::FontSize { larger: true },
        Id::CmdNameLargerFont,
    ),
    own(
        View,
        "SmallerFont",
        C::FontSize { larger: false },
        Id::CmdNameSmallerFont,
    ),
    own(
        View,
        "ToggleOutline",
        C::ToggleOutline,
        Id::CmdNameToggleOutline,
    ),
    // ---- ツール ----
    menu(Tools, "KeyMacroRecord", C::KeyMacroRecord),
    menu(Tools, "KeyMacroRun", C::KeyMacroRun),
    menu(Tools, "KeyMacroSave", C::KeyMacroSave),
    menu(Tools, "KeyMacroLoad", C::KeyMacroLoad),
    menu(Tools, "AutoComplete", C::Complete),
    menu(Tools, "CompareFiles", C::Compare),
    menu(Tools, "ShowDifferences", C::DiffDialog),
    menu(Tools, "ClearDifferences", C::DiffReset),
    menu(Tools, "ExternalCommand", C::ExecCommand),
    menu(Tools, "RunInSqlPlus", C::SqlPlusRun),
    menu(Tools, "SwitchToSqlPlus", C::SqlPlusActivate),
    menu(Tools, "CommonSettings", C::CommonSettings),
    menu(Tools, "FileTypeList", C::TypeList),
    menu(Tools, "FileTypeSettings", C::TypeSettings),
    menu(Tools, "FontSettings", C::FontSettings),
    menu(Tools, "ManageHistory", C::HistoryManage),
    menu(Tools, "ProfileManager", C::ProfileManager),
    menu(Tools, "CopyKeyBindings", C::CopyKeyBindings),
    own(
        Tools,
        "RunExternalCommand",
        C::MacroStep(MacroOp::RunCommand),
        Id::CmdNameStepRunCommand,
    ),
    // ---- ウィンドウ ----
    menu(Window, "NextWindow", C::NextWindow),
    menu(Window, "PreviousWindow", C::PrevWindow),
    menu(Window, "WindowList", C::WindowList),
    menu(Window, "ManageWindows", C::WindowManager),
    menu(Window, "Output", C::ShowOutput),
    menu(Window, "Cascade", C::Cascade),
    menu(Window, "TileStacked", C::TileStacked),
    menu(Window, "TileSideBySide", C::TileSideBySide),
    menu(Window, "MaximizeVertically", C::MaximizeVertically),
    menu(Window, "MaximizeHorizontally", C::MaximizeHorizontally),
    menu(Window, "MinimizeAll", C::MinimizeAll),
    menu(Window, "AlwaysOnTop", C::ToggleTopmost),
    menu(Window, "GroupWindows", C::ToggleGroup),
    menu(Window, "CloseTabsLeft", C::CloseLeft),
    menu(Window, "CloseTabsRight", C::CloseRight),
    menu(Window, "NextGroup", C::NextGroup),
    menu(Window, "PreviousGroup", C::PrevGroup),
    menu(Window, "MoveTabLeft", C::MoveTabLeft),
    menu(Window, "MoveTabRight", C::MoveTabRight),
    menu(Window, "MoveToNewGroup", C::SeparateTab),
    menu(Window, "MoveToPreviousGroup", C::JoinPrev),
    menu(Window, "MoveToNextGroup", C::JoinNext),
    menu(Window, "CloseAll", C::CloseAll),
    menu(Window, "CloseOthers", C::CloseOthers),
    // ---- ヘルプ ----
    menu(Help, "Contents", C::Manual(ManualPage::Contents)),
    menu(Help, "Search", C::Manual(ManualPage::Search)),
    menu(Help, "CommandList", C::Manual(ManualPage::CommandList)),
    menu(Help, "ExternalHelp", C::ExtHelp),
    menu(Help, "ExternalHtmlHelp", C::ExtHtmlHelp),
    menu(Help, "About", C::About),
    own(
        Help,
        "CopyKeywordHelp",
        C::CopyKeywordHelp,
        Id::MenuCopyKeywordHelp,
    ),
    own(
        Help,
        "OpenKeywordDictionary",
        C::OpenKeywordDict,
        Id::MenuOpenKeywordDict,
    ),
    // ---- カスタムメニュー ----
    own(
        Category::Menu,
        "ContextMenu",
        C::ContextMenu,
        Id::CmdNameContextMenu,
    ),
    own(Category::Menu, "TabMenu", C::TabMenu, Id::CmdNameTabMenu),
    user_menu_row("Menu1", 1),
    user_menu_row("Menu2", 2),
    user_menu_row("Menu3", 3),
    user_menu_row("Menu4", 4),
    user_menu_row("Menu5", 5),
    user_menu_row("Menu6", 6),
    user_menu_row("Menu7", 7),
    user_menu_row("Menu8", 8),
    user_menu_row("Menu9", 9),
    user_menu_row("Menu10", 10),
    user_menu_row("Menu11", 11),
    user_menu_row("Menu12", 12),
    user_menu_row("Menu13", 13),
    user_menu_row("Menu14", 14),
    user_menu_row("Menu15", 15),
    user_menu_row("Menu16", 16),
    user_menu_row("Menu17", 17),
    user_menu_row("Menu18", 18),
    user_menu_row("Menu19", 19),
    user_menu_row("Menu20", 20),
    user_menu_row("Menu21", 21),
    user_menu_row("Menu22", 22),
    user_menu_row("Menu23", 23),
    // ---- 表形式表示 ----
    under(
        Table,
        "InsertRowsOrColumns",
        C::Table(TableOp::Insert),
        Id::CmdNameTable,
        Id::CmdNameInsertRowsOrCols,
    ),
    under(
        Table,
        "DeleteRowsOrColumns",
        C::Table(TableOp::Delete),
        Id::CmdNameTable,
        Id::CmdNameDeleteRowsOrCols,
    ),
    move_row("CellLeft", Move::Step { dx: -1, dy: 0 }, Id::CmdNameLeft),
    move_row("CellRight", Move::Step { dx: 1, dy: 0 }, Id::CmdNameRight),
    move_row("CellUp", Move::Step { dx: 0, dy: -1 }, Id::CmdNameUp),
    move_row("CellDown", Move::Step { dx: 0, dy: 1 }, Id::CmdNameDown),
    move_row(
        "CellLeftEdge",
        Move::Edge { dx: -1, dy: 0 },
        Id::CmdNameLeftEdge,
    ),
    move_row(
        "CellRightEdge",
        Move::Edge { dx: 1, dy: 0 },
        Id::CmdNameRightEdge,
    ),
    move_row(
        "CellTopEdge",
        Move::Edge { dx: 0, dy: -1 },
        Id::CmdNameTopEdge,
    ),
    move_row(
        "CellBottomEdge",
        Move::Edge { dx: 0, dy: 1 },
        Id::CmdNameBottomEdge,
    ),
    move_row("CellRowStart", Move::LineHome, Id::CmdNameRowStart),
    move_row("CellTableStart", Move::DocHome, Id::CmdNameTableStart),
    move_row("CellTableEnd", Move::DocEnd, Id::CmdNameTableEnd),
    move_row(
        "CellPageUp",
        Move::PageRows { forward: false },
        Id::CmdNamePageUp,
    ),
    move_row(
        "CellPageDown",
        Move::PageRows { forward: true },
        Id::CmdNamePageDown,
    ),
    move_row(
        "CellPageLeft",
        Move::PageCols { forward: false },
        Id::CmdNamePageLeft,
    ),
    move_row(
        "CellPageRight",
        Move::PageCols { forward: true },
        Id::CmdNamePageRight,
    ),
    move_row(
        "CellNextEnter",
        Move::Enter { back: false },
        Id::CmdNameNextEnter,
    ),
    move_row(
        "CellPreviousEnter",
        Move::Enter { back: true },
        Id::CmdNamePrevEnter,
    ),
    move_row("CellNextTab", Move::Tab { back: false }, Id::CmdNameNextTab),
    move_row(
        "CellPreviousTab",
        Move::Tab { back: true },
        Id::CmdNamePrevTab,
    ),
    extend_row("ExtendLeft", Move::Step { dx: -1, dy: 0 }, Id::CmdNameLeft),
    extend_row("ExtendRight", Move::Step { dx: 1, dy: 0 }, Id::CmdNameRight),
    extend_row("ExtendUp", Move::Step { dx: 0, dy: -1 }, Id::CmdNameUp),
    extend_row("ExtendDown", Move::Step { dx: 0, dy: 1 }, Id::CmdNameDown),
    extend_row(
        "ExtendLeftEdge",
        Move::Edge { dx: -1, dy: 0 },
        Id::CmdNameLeftEdge,
    ),
    extend_row(
        "ExtendRightEdge",
        Move::Edge { dx: 1, dy: 0 },
        Id::CmdNameRightEdge,
    ),
    extend_row(
        "ExtendTopEdge",
        Move::Edge { dx: 0, dy: -1 },
        Id::CmdNameTopEdge,
    ),
    extend_row(
        "ExtendBottomEdge",
        Move::Edge { dx: 0, dy: 1 },
        Id::CmdNameBottomEdge,
    ),
    extend_row("ExtendRowStart", Move::LineHome, Id::CmdNameRowStart),
    extend_row("ExtendTableStart", Move::DocHome, Id::CmdNameTableStart),
    extend_row("ExtendTableEnd", Move::DocEnd, Id::CmdNameTableEnd),
    extend_row(
        "ExtendPageUp",
        Move::PageRows { forward: false },
        Id::CmdNamePageUp,
    ),
    extend_row(
        "ExtendPageDown",
        Move::PageRows { forward: true },
        Id::CmdNamePageDown,
    ),
    extend_row(
        "ExtendPageLeft",
        Move::PageCols { forward: false },
        Id::CmdNamePageLeft,
    ),
    extend_row(
        "ExtendPageRight",
        Move::PageCols { forward: true },
        Id::CmdNamePageRight,
    ),
    under(
        Table,
        "SelectColumn",
        cell(TableKey::Select(Select::Column)),
        Id::CmdNameTable,
        Id::CmdNameSelectColumn,
    ),
    under(
        Table,
        "SelectRow",
        cell(TableKey::Select(Select::Row)),
        Id::CmdNameTable,
        Id::CmdNameSelectRow,
    ),
    under(
        Table,
        "SelectAll",
        cell(TableKey::Select(Select::All)),
        Id::CmdNameTable,
        Id::CmdNameSelectTable,
    ),
    under(
        Table,
        "ClearSelection",
        cell(TableKey::Select(Select::Clear)),
        Id::CmdNameTable,
        Id::CmdNameClearSelection,
    ),
    under(
        Table,
        "EditCell",
        cell(TableKey::Edit),
        Id::CmdNameTable,
        Id::CmdNameEditCell,
    ),
    under(
        Table,
        "ClearAndType",
        cell(TableKey::Erase),
        Id::CmdNameTable,
        Id::CmdNameClearAndType,
    ),
    under(
        Table,
        "ClearCells",
        cell(TableKey::ClearCells),
        Id::CmdNameTable,
        Id::CmdNameClearCells,
    ),
];

#[cfg(test)]
#[path = "../../../test/app/unit/cmdnames/tests.rs"]
mod tests;
