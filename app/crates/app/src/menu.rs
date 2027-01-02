//! メニューバーとコンテキストメニュー(右クリックメニュー)の定義。
//!
//! 既定の並びを 1 か所のテーブル(`FILE`・`EDIT`・`SEARCH`・`GO`・`VIEW`・`TOOLS`・`WINDOW`・`HELP`・`CONTEXT`)にまとめる。
//! 実際のメニューバーは、ユーザーが編集可能な現在のメインメニュー構成(`mainmenu`)から構築する。
//! 表示名などの文言は常にこのテーブルから参照する。
//! 文言・アクセスキーは言語テーブル(`reppuu_config::Id`、日本語・英語)の ID で保持し、
//! メニュー構築時に現在の言語で解決する。選択項目はキー操作と同じ `AppCommand` を発行する。
//! 項目の右端に表示するショートカットはキー割り当てテーブル(`keytable`)から求める(`keytable::shortcut_label`)。
//!
//! 無効化(グレーアウト)とチェック/ラジオ印は、OS 非依存の純粋関数(`command_state`)で現在の状態(`MenuFacts`)から算出する。
//! 実際の画面表示は platform(`MenuHost`・`PopupMenu`)が担う。
//!
//! 未実装機能の項目は出さない。後から機能を追加する際は、同種の項目がある階層・サブメニューへ追加する。
//! ファイル(F) の「最近使ったファイル」「最近使ったフォルダー」は実行時に内容が変わる動的サブメニュー(`Node::Recent`)。
//! 表示文字列は `recent.rs` が生成し、platform-win が開くたびに展開する。

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    CharCode, CharConv, Command, Conversion, EolKind, LineOp, MoveKind, RangeKind, SelLock,
};
use reppuu_csv::{Delimiter, Quote};
use reppuu_platform::{
    DynamicSlot, MenuEntry, MenuId, MenuItem, MenuItemState, MenuMark, MenuState, PopupItem,
};
use reppuu_view::SplitMenu;

use crate::config::{self, WrapMode};
use crate::csvstate::CsvMenuFacts;
use crate::custommenu::{self, MENU_CONTEXT, MENU_TAB, MENU_TABLE_CONTEXT};
use crate::iconfiles;
use crate::isearch::ISearchKind;
use crate::keymap::{AppCommand, CopyKind, TableOp, forbidden_in_view_mode};
use crate::keytable::shortcut_label;
use crate::launch::TerminalKind;
use crate::mainmenu::{self, ItemRule};
use crate::manual::ManualPage;
use crate::recent::{SLOT_RECENT_FILES, SLOT_RECENT_FOLDERS};
use crate::tableui::{Intercept, intercept_of};
use crate::winlist::SLOT_WINDOWS;

/// メニューの表の 1 行
#[derive(Clone, Copy)]
enum Node {
    /// 項目: 文言の ID(文言の中の `&` がアクセスキー)と、呼ぶコマンド
    Item(Id, AppCommand),
    /// 区切りの線
    Separator,
    /// サブメニュー
    Submenu(Id, &'static [Node]),
    /// 内容が実行時に変わる動的サブメニュー(最近使ったファイル・フォルダー。表示時に platform-win が再構築する)
    Recent(Id, DynamicSlot),
}

use AppCommand as C;
use Node::{Item, Recent, Separator, Submenu};

/// 編集の項目(メニューバーと右クリックのメニューで同じものを使う)
const UNDO: Node = Item(Id::MenuUndo, C::Edit(Command::Undo));
const REDO: Node = Item(Id::MenuRedo, C::Edit(Command::Redo));
const CUT: Node = Item(Id::MenuCut, C::Cut);
const COPY: Node = Item(Id::MenuCopy, C::Copy);
const PASTE: Node = Item(Id::MenuPaste, C::Paste);
const DELETE: Node = Item(Id::MenuDelete, C::Edit(Command::Delete));
const SELECT_ALL: Node = Item(Id::MenuSelectAll, C::Edit(Command::SelectAll));
const PASTE_BOX: Node = Item(Id::MenuPasteBox, C::PasteBox);
/// 表の右クリックのメニューの「値を消す」(編集(E)の「削除」と同じコマンド)
const CLEAR_CONTENTS: Node = Item(Id::MenuClearContents, C::Edit(Command::Delete));

/// 表の行と列の項目(編集(E) サブメニューと表の右クリックメニューで共有)
const TABLE_INSERT_ROWS: Node = Item(Id::MenuTableInsertRows, C::Table(TableOp::InsertRows));
const TABLE_DELETE_ROWS: Node = Item(Id::MenuTableDeleteRows, C::Table(TableOp::DeleteRows));
const TABLE_INSERT_COLS: Node = Item(Id::MenuTableInsertCols, C::Table(TableOp::InsertCols));
const TABLE_DELETE_COLS: Node = Item(Id::MenuTableDeleteCols, C::Table(TableOp::DeleteCols));
const TABLE_FIT: Node = Item(Id::MenuTableFit, C::Table(TableOp::FitColumns));
/// 表の並べ替えの項目(編集(E) サブメニューと表の右クリックメニューで同文言)
const TABLE_SORT_ASC: Node = Item(Id::MenuTableSortAsc, C::Table(TableOp::SortAscending));
const TABLE_SORT_DESC: Node = Item(Id::MenuTableSortDesc, C::Table(TableOp::SortDescending));
/// 表の絞り込みの項目(編集(E) サブメニューと表の右クリックメニューで同文言)
const TABLE_FILTER_BY_VALUE: Node =
    Item(Id::MenuTableFilterByValue, C::Table(TableOp::FilterByValue));
/// 編集(E)の「列の絞り込み」と「絞り込みを解除」(右クリックメニューは別の文言)
const TABLE_FILTER_COLUMN: Node = Item(Id::MenuTableFilterColumn, C::Table(TableOp::FilterColumn));
const TABLE_FILTER_CLEAR: Node = Item(Id::MenuTableFilterClear, C::Table(TableOp::RemoveFilter));
/// 表の右クリックメニューの昇順(アクセスキーが、ほかの項目と重ならない文言)
const TABLE_CONTEXT_SORT_ASC: Node = Item(
    Id::MenuContextTableSortAsc,
    C::Table(TableOp::SortAscending),
);

/// ファイル(F) の「開き直す」サブメニュー
const REOPEN: &[Node] = &[
    Item(Id::MenuReopenSame, C::ReopenSame),
    Separator,
    Item(Id::MenuReopenSjis, C::Reopen(CharCode::Sjis)),
    Item(Id::MenuReopenJis, C::Reopen(CharCode::Jis)),
    Item(Id::MenuReopenEuc, C::Reopen(CharCode::EucJp)),
    Item(Id::MenuReopenLatin1, C::Reopen(CharCode::Latin1)),
    Item(Id::MenuReopenUtf16, C::Reopen(CharCode::Utf16Le)),
    Item(Id::MenuReopenUtf16Be, C::Reopen(CharCode::Utf16Be)),
    Item(Id::MenuReopenUtf8, C::Reopen(CharCode::Utf8)),
    Item(Id::MenuReopenCesu8, C::Reopen(CharCode::Cesu8)),
    Item(Id::MenuReopenUtf7, C::Reopen(CharCode::Utf7)),
    Item(Id::MenuReopenCodePage, C::ReopenCodePage),
];

/// ファイル(F) の「ターミナルで開く」サブメニュー
const TERMINAL: &[Node] = &[
    Item(
        Id::MenuTerminalCmd,
        C::OpenTerminal {
            kind: TerminalKind::Cmd,
            admin: false,
        },
    ),
    Item(
        Id::MenuTerminalPs,
        C::OpenTerminal {
            kind: TerminalKind::PowerShell,
            admin: false,
        },
    ),
    Separator,
    Item(
        Id::MenuTerminalCmdAdmin,
        C::OpenTerminal {
            kind: TerminalKind::Cmd,
            admin: true,
        },
    ),
    Item(
        Id::MenuTerminalPsAdmin,
        C::OpenTerminal {
            kind: TerminalKind::PowerShell,
            admin: true,
        },
    ),
];

const FILE: &[Node] = &[
    Item(Id::MenuNew, C::New),
    Item(Id::MenuNewWindow, C::NewWindow),
    Item(Id::MenuOpen, C::Open),
    Recent(Id::MenuRecentFiles, SLOT_RECENT_FILES),
    Recent(Id::MenuRecentFolders, SLOT_RECENT_FOLDERS),
    Item(Id::MenuOpenHeaderSource, C::OpenHeaderSource),
    Separator,
    Item(Id::MenuSave, C::Save),
    Item(Id::MenuSaveAs, C::SaveAs),
    Item(Id::MenuSaveAll, C::SaveAll),
    Item(Id::MenuSaveAndClose, C::SaveAndClose),
    Separator,
    Submenu(Id::MenuReopenSub, REOPEN),
    Item(Id::MenuCharset, C::CharsetDialog),
    Separator,
    Item(Id::MenuFileProperties, C::FileProperties),
    Item(Id::MenuBrowse, C::Browse),
    Item(Id::MenuOpenFolder, C::OpenFolder),
    Submenu(Id::MenuTerminalSub, TERMINAL),
    Separator,
    Item(Id::MenuClose, C::Close),
    Item(Id::MenuCloseUntitled, C::CloseToUntitled),
    Item(Id::MenuCloseOpen, C::CloseAndOpen),
    Item(Id::MenuCloseGroup, C::CloseGroup),
    Separator,
    Item(Id::MenuQuitAll, C::ExitApp),
];

/// 行の操作・整形・変換の項目
const fn line_item(label: Id, op: LineOp) -> Node {
    Item(label, C::Line(op))
}

const fn range_item(label: Id, kind: RangeKind, cut: bool) -> Node {
    Item(label, C::RangeEdit { kind, cut })
}

/// 編集(E) の「挿入」サブメニュー
const INSERT: &[Node] = &[
    Item(Id::MenuInsertDate, C::InsertDateTime { time: false }),
    Item(Id::MenuInsertTime, C::InsertDateTime { time: true }),
    Item(Id::MenuInsertCtrlCode, C::ControlCode),
    Separator,
    Item(
        Id::MenuInsertRecentFiles,
        C::InsertRecent { folders: false },
    ),
    Item(
        Id::MenuInsertRecentFolders,
        C::InsertRecent { folders: true },
    ),
];

/// 編集(E) の「コピーの形式」サブメニュー
const COPY_AS: &[Node] = &[
    Item(Id::MenuCopyCrlf, C::CopyAs(CopyKind::Crlf)),
    Item(Id::MenuCopyWrapBreaks, C::CopyAs(CopyKind::WrapBreaks)),
    Separator,
    Item(Id::MenuCopyLines, C::CopyAs(CopyKind::SelectedLines)),
    Item(Id::MenuCopyQuoted, C::CopyAs(CopyKind::Quoted)),
    Item(Id::MenuCopyNumbered, C::CopyAs(CopyKind::Numbered)),
    Item(
        Id::MenuCopyHtml,
        C::CopyAs(CopyKind::Html { numbered: false }),
    ),
    Item(
        Id::MenuCopyHtmlNumbered,
        C::CopyAs(CopyKind::Html { numbered: true }),
    ),
    Separator,
    Item(Id::MenuCopyThisName, C::CopyFileName),
    Item(Id::MenuCopyThisPath, C::CopyFilePath),
    Item(Id::MenuCopyThisPathPos, C::CopyAs(CopyKind::PathWithPos)),
];

/// 編集(E) の「行」サブメニュー
const LINE: &[Node] = &[
    line_item(Id::MenuRowDuplicate, LineOp::RowDuplicate),
    line_item(Id::MenuLineUp, LineOp::LineMove { up: true }),
    line_item(Id::MenuLineDown, LineOp::LineMove { up: false }),
    Separator,
    line_item(Id::MenuSortAsc, LineOp::Sort { descending: false }),
    line_item(Id::MenuSortDesc, LineOp::Sort { descending: true }),
    line_item(Id::MenuUniq, LineOp::RemoveDuplicates),
];

/// 編集(E) の「削除と切り取り」サブメニュー
const DELETE_CUT: &[Node] = &[
    range_item(Id::MenuWordDelete, RangeKind::Word, false),
    range_item(Id::MenuWordCut, RangeKind::Word, true),
    Item(Id::MenuDeleteWordLeft, C::Edit(Command::DeleteWordLeft)),
    Item(Id::MenuDeleteWordRight, C::Edit(Command::DeleteWordRight)),
    Separator,
    range_item(Id::MenuHeadDelete, RangeKind::ToLineHead, false),
    range_item(Id::MenuEndDelete, RangeKind::ToLineEnd, false),
    range_item(Id::MenuHeadCut, RangeKind::ToLineHead, true),
    range_item(Id::MenuEndCut, RangeKind::ToLineEnd, true),
    Separator,
    line_item(Id::MenuRowDelete, LineOp::RowDelete),
    Item(Id::MenuRowCut, C::RowCut),
];

/// 編集(E) の「インデントと空白」サブメニュー
const INDENT: &[Node] = &[
    Item(Id::MenuIndentTab, C::Edit(Command::Tab)),
    Item(
        Id::MenuUnindentTab,
        C::Edit(Command::Indent {
            space: false,
            reverse: true,
        }),
    ),
    Item(
        Id::MenuIndentSpace,
        C::Edit(Command::Indent {
            space: true,
            reverse: false,
        }),
    ),
    Item(
        Id::MenuUnindentSpace,
        C::Edit(Command::Indent {
            space: true,
            reverse: true,
        }),
    ),
    Separator,
    line_item(Id::MenuTrimLeft, LineOp::TrimBlank { head: true }),
    line_item(Id::MenuTrimRight, LineOp::TrimBlank { head: false }),
    Separator,
    line_item(Id::MenuConvTabsToSpaces, LineOp::TabsToSpaces),
    line_item(Id::MenuConvSpacesToTabs, LineOp::SpacesToTabs),
];

/// 移動の項目(`extend` なら選びながら動く)
const fn move_item(label: Id, kind: MoveKind, extend: bool) -> Node {
    Item(label, C::Edit(Command::Move { kind, extend }))
}

/// (矩形選択)の移動の項目
const fn box_item(label: Id, kind: MoveKind) -> Node {
    Item(label, C::Edit(Command::BoxMove(kind)))
}

/// 移動(G) の「カーソルの移動」サブメニュー
const CURSOR: &[Node] = &[
    move_item(Id::MenuMoveUp2, MoveKind::Up2, false),
    move_item(Id::MenuMoveDown2, MoveKind::Down2, false),
    move_item(Id::MenuMoveWordLeft, MoveKind::WordLeft, false),
    move_item(Id::MenuMoveWordRight, MoveKind::WordRight, false),
    move_item(Id::MenuParaPrev, MoveKind::ParaPrev, false),
    move_item(Id::MenuParaNext, MoveKind::ParaNext, false),
    move_item(Id::MenuMoveLineHead, MoveKind::LineStart, false),
    move_item(Id::MenuMoveLineEnd, MoveKind::LineEnd, false),
    Separator,
    move_item(Id::MenuPageUp, MoveKind::PageUp, false),
    move_item(Id::MenuPageDown, MoveKind::PageDown, false),
    move_item(Id::MenuDocStart, MoveKind::DocStart, false),
    move_item(Id::MenuDocEnd, MoveKind::DocEnd, false),
    Separator,
    Item(Id::MenuCenterLine, C::CenterLine),
];

/// 移動(G) の「選択しながら移動」サブメニュー
const SELECT: &[Node] = &[
    Item(
        Id::MenuBeginSelect,
        C::Edit(Command::BeginSelect { boxed: false }),
    ),
    Separator,
    move_item(Id::MenuMoveUp2, MoveKind::Up2, true),
    move_item(Id::MenuMoveDown2, MoveKind::Down2, true),
    move_item(Id::MenuMoveWordLeft, MoveKind::WordLeft, true),
    move_item(Id::MenuMoveWordRight, MoveKind::WordRight, true),
    move_item(Id::MenuParaPrev, MoveKind::ParaPrev, true),
    move_item(Id::MenuParaNext, MoveKind::ParaNext, true),
    move_item(Id::MenuMoveLineHead, MoveKind::LineStart, true),
    move_item(Id::MenuMoveLineEnd, MoveKind::LineEnd, true),
    Separator,
    move_item(Id::MenuPageUp, MoveKind::PageUp, true),
    move_item(Id::MenuPageDown, MoveKind::PageDown, true),
    move_item(Id::MenuDocStart, MoveKind::DocStart, true),
    move_item(Id::MenuDocEnd, MoveKind::DocEnd, true),
    Separator,
    move_item(Id::MenuSelModifiedNext, MoveKind::ModifiedNext, true),
    move_item(Id::MenuSelModifiedPrev, MoveKind::ModifiedPrev, true),
];

/// 移動(G) の「矩形で選択しながら移動」サブメニュー
const BOX_SELECT: &[Node] = &[
    Item(
        Id::MenuBeginBox,
        C::Edit(Command::BeginSelect { boxed: true }),
    ),
    Separator,
    box_item(Id::MenuMoveUp2, MoveKind::Up2),
    box_item(Id::MenuMoveDown2, MoveKind::Down2),
    box_item(Id::MenuMoveWordLeft, MoveKind::WordLeft),
    box_item(Id::MenuMoveWordRight, MoveKind::WordRight),
    box_item(Id::MenuBoxLogicalHead, MoveKind::LogicalLineStart),
    box_item(Id::MenuMoveLineHead, MoveKind::LineStart),
    box_item(Id::MenuMoveLineEnd, MoveKind::LineEnd),
    Separator,
    box_item(Id::MenuPageUp, MoveKind::PageUp),
    box_item(Id::MenuPageDown, MoveKind::PageDown),
    box_item(Id::MenuDocStart, MoveKind::DocStart),
    box_item(Id::MenuDocEnd, MoveKind::DocEnd),
];

/// 編集(E) の「変換」内の「文字コード変換」サブメニュー(3 段目)
const CODE_CONVERT: &[Node] = &[
    line_item(
        Id::MenuCodeAuto,
        LineOp::CodeConvert(Conversion::AutoToSjis),
    ),
    line_item(
        Id::MenuCodeMail,
        LineOp::CodeConvert(Conversion::MailToSjis),
    ),
    line_item(Id::MenuCodeEuc, LineOp::CodeConvert(Conversion::EucToSjis)),
    line_item(
        Id::MenuCodeUtf16,
        LineOp::CodeConvert(Conversion::Utf16ToSjis),
    ),
    line_item(
        Id::MenuCodeUtf16Be,
        LineOp::CodeConvert(Conversion::Utf16BeToSjis),
    ),
    line_item(
        Id::MenuCodeUtf8,
        LineOp::CodeConvert(Conversion::Utf8ToSjis),
    ),
    line_item(
        Id::MenuCodeUtf7,
        LineOp::CodeConvert(Conversion::Utf7ToSjis),
    ),
    Separator,
    line_item(
        Id::MenuCodeToJis,
        LineOp::CodeConvert(Conversion::SjisToJis),
    ),
    line_item(
        Id::MenuCodeToEuc,
        LineOp::CodeConvert(Conversion::SjisToEuc),
    ),
    line_item(
        Id::MenuCodeToUtf8,
        LineOp::CodeConvert(Conversion::SjisToUtf8),
    ),
    line_item(
        Id::MenuCodeToUtf7,
        LineOp::CodeConvert(Conversion::SjisToUtf7),
    ),
    Separator,
    Item(Id::MenuCodeBase64, C::DecodeSave { uu: false }),
    Item(Id::MenuCodeUu, C::DecodeSave { uu: true }),
];

/// 編集(E) の「変換」サブメニュー
const CONVERT: &[Node] = &[
    Item(Id::MenuReconvert, C::Reconvert),
    Separator,
    line_item(Id::MenuConvLower, LineOp::Chars(CharConv::Lower)),
    line_item(Id::MenuConvUpper, LineOp::Chars(CharConv::Upper)),
    Separator,
    line_item(Id::MenuConvToHalf, LineOp::Chars(CharConv::ToHalf)),
    line_item(Id::MenuConvToKata, LineOp::Chars(CharConv::ToFullKatakana)),
    line_item(Id::MenuConvToHira, LineOp::Chars(CharConv::ToFullHiragana)),
    line_item(
        Id::MenuConvZenAlnum,
        LineOp::Chars(CharConv::FullAlnumToHalf),
    ),
    line_item(
        Id::MenuConvHanAlnum,
        LineOp::Chars(CharConv::HalfAlnumToFull),
    ),
    line_item(
        Id::MenuConvZenKata,
        LineOp::Chars(CharConv::FullKatakanaToHalf),
    ),
    line_item(
        Id::MenuConvHanKataToKata,
        LineOp::Chars(CharConv::HalfKatakanaToFullKatakana),
    ),
    line_item(
        Id::MenuConvHanKataToHira,
        LineOp::Chars(CharConv::HalfKatakanaToFullHiragana),
    ),
    Separator,
    Submenu(Id::MenuCodeSub, CODE_CONVERT),
];

/// 編集(E) の「表の行と列」サブメニュー(表ペインでのみ有効。テキストペインでは無効)
const TABLE_ROWS: &[Node] = &[
    TABLE_INSERT_ROWS,
    TABLE_DELETE_ROWS,
    TABLE_INSERT_COLS,
    TABLE_DELETE_COLS,
    Separator,
    TABLE_FIT,
];

/// 編集(E) の「表の並べ替えと絞り込み」サブメニュー(表ペインでのみ有効。テキストペインでは無効)
const TABLE_SORT_FILTER: &[Node] = &[
    TABLE_SORT_ASC,
    TABLE_SORT_DESC,
    Separator,
    Item(Id::MenuTableFilter, C::Table(TableOp::Filter)),
    TABLE_FILTER_COLUMN,
    TABLE_FILTER_BY_VALUE,
    TABLE_FILTER_CLEAR,
    Item(Id::MenuTableFilterReapply, C::Table(TableOp::ReapplyFilter)),
];

/// 編集(E) の「入力の改行コード」サブメニュー
const EOL: &[Node] = &[
    Item(Id::MenuEolCrlf, C::SetInputEol(EolKind::Crlf)),
    Item(Id::MenuEolLf, C::SetInputEol(EolKind::Lf)),
    Item(Id::MenuEolCr, C::SetInputEol(EolKind::Cr)),
];

const EDIT: &[Node] = &[
    UNDO,
    REDO,
    Separator,
    CUT,
    COPY,
    PASTE,
    PASTE_BOX,
    DELETE,
    Item(Id::MenuBackspace, C::Edit(Command::Backspace)),
    Separator,
    SELECT_ALL,
    Item(Id::MenuSelectWord, C::SelectWord),
    Item(Id::MenuSelectNextMatch, C::SelectNextMatch),
    Item(Id::MenuCursorsAtLineEnds, C::CursorsAtLineEnds),
    Separator,
    Submenu(Id::MenuCopyAsSub, COPY_AS),
    Submenu(Id::MenuInsertSub, INSERT),
    Separator,
    Submenu(Id::MenuLineSub, LINE),
    Submenu(Id::MenuDeleteCutSub, DELETE_CUT),
    Submenu(Id::MenuIndentSub, INDENT),
    Submenu(Id::MenuConvertSub, CONVERT),
    Submenu(Id::MenuTableSub, TABLE_ROWS),
    Submenu(Id::MenuTableSortFilterSub, TABLE_SORT_FILTER),
    Separator,
    Item(Id::MenuToggleOverwrite, C::Edit(Command::ToggleOverwrite)),
    Item(Id::MenuViewMode, C::ToggleViewMode),
    Submenu(Id::MenuEolSub, EOL),
];

/// 検索(S) の「インクリメンタルサーチ」サブメニュー
const ISEARCH: &[Node] = &[
    Item(
        Id::MenuISearchNext,
        C::ISearch {
            backward: false,
            kind: ISearchKind::Plain,
        },
    ),
    Item(
        Id::MenuISearchPrev,
        C::ISearch {
            backward: true,
            kind: ISearchKind::Plain,
        },
    ),
    Item(
        Id::MenuISearchRegexNext,
        C::ISearch {
            backward: false,
            kind: ISearchKind::Regex,
        },
    ),
    Item(
        Id::MenuISearchRegexPrev,
        C::ISearch {
            backward: true,
            kind: ISearchKind::Regex,
        },
    ),
    Item(
        Id::MenuISearchMigemoNext,
        C::ISearch {
            backward: false,
            kind: ISearchKind::Migemo,
        },
    ),
    Item(
        Id::MenuISearchMigemoPrev,
        C::ISearch {
            backward: true,
            kind: ISearchKind::Migemo,
        },
    ),
];

const SEARCH: &[Node] = &[
    Item(Id::MenuFind, C::FindPanel),
    Item(Id::MenuFindNext, C::FindNext),
    Item(Id::MenuFindPrev, C::FindPrev),
    Item(Id::MenuReplace, C::ReplacePanel),
    Separator,
    Submenu(Id::MenuISearchSub, ISEARCH),
    Item(Id::MenuMarkToggle, C::MarkToggle),
    Item(Id::MenuSearchStart, C::SearchStartReturn),
    Separator,
    Item(Id::MenuGrep, C::GrepPanel),
    Item(Id::MenuGrepReplace, C::GrepReplacePanel),
];

/// 移動(G) の「ブックマーク」サブメニュー
const BOOKMARK: &[Node] = &[
    Item(Id::MenuBookmarkToggle, C::BookmarkToggle),
    Item(Id::MenuBookmarkNext, C::BookmarkNext),
    Item(Id::MenuBookmarkPrev, C::BookmarkPrev),
    Item(Id::MenuBookmarkClear, C::BookmarkClear),
    Separator,
    Item(Id::MenuBookmarkList, C::BookmarkList),
];

const GO: &[Node] = &[
    Item(Id::MenuJumpHistoryPrev, C::JumpHistoryPrev),
    Item(Id::MenuJumpHistoryNext, C::JumpHistoryNext),
    Item(Id::MenuJumpHistoryAdd, C::JumpHistoryAdd),
    Separator,
    Item(Id::MenuJump, C::JumpPanel),
    Item(Id::MenuSearchStart, C::SearchStartReturn),
    Item(Id::MenuBracket, C::BracketMatch),
    Separator,
    Item(Id::MenuTagJump, C::TagJump),
    Item(Id::MenuTagJumpBack, C::TagJumpBack),
    Item(Id::MenuGoDirectTagJump, C::DirectTagJump),
    Item(Id::MenuGoKeywordTagJump, C::KeywordTagJump),
    Item(Id::MenuGoMakeTagFile, C::MakeTagFile),
    Separator,
    Submenu(Id::MenuBookmarkSub, BOOKMARK),
    Separator,
    move_item(Id::MenuModifiedNext, MoveKind::ModifiedNext, false),
    move_item(Id::MenuModifiedPrev, MoveKind::ModifiedPrev, false),
    Item(Id::MenuDiffNext, C::DiffNext),
    Item(Id::MenuDiffPrev, C::DiffPrev),
    move_item(Id::MenuFuncMarkNext, MoveKind::FuncMarkNext, false),
    move_item(Id::MenuFuncMarkPrev, MoveKind::FuncMarkPrev, false),
    Separator,
    Submenu(Id::MenuCursorSub, CURSOR),
    Submenu(Id::MenuSelectSub, SELECT),
    Submenu(Id::MenuBoxSelectSub, BOX_SELECT),
];

/// 表示(V) の「折り返し」サブメニュー
const WRAP: &[Node] = &[
    Item(Id::MenuWrapNone, C::Wrap(WrapMode::None)),
    Item(
        Id::MenuWrapColumn,
        C::Wrap(WrapMode::Column(config::WRAP_COLUMN_FROM_SETTINGS)),
    ),
    Item(Id::MenuWrapWindow, C::Wrap(WrapMode::Window)),
    Separator,
    Item(Id::MenuCycleWrapColumn, C::CycleWrapColumn),
];

/// 表示(V) の「分割」サブメニュー
const SPLIT: &[Node] = &[
    Item(Id::MenuSplitV, C::Split(SplitMenu::Horz)),
    Item(Id::MenuSplitH, C::Split(SplitMenu::Vert)),
    Item(Id::MenuSplitVh, C::Split(SplitMenu::Both)),
];

/// 表示(V) の「CSV の区切り文字」サブメニュー
const CSV_DELIMITER: &[Node] = &[
    Item(Id::MenuCsvAuto, C::CsvDelimiter(None)),
    Item(Id::MenuCsvComma, C::CsvDelimiter(Some(Delimiter::Comma))),
    Item(Id::MenuCsvTab, C::CsvDelimiter(Some(Delimiter::Tab))),
    Item(
        Id::MenuCsvSemicolon,
        C::CsvDelimiter(Some(Delimiter::Semicolon)),
    ),
    Item(Id::MenuCsvBar, C::CsvDelimiter(Some(Delimiter::Bar))),
];

/// 表示(V) の「CSV の囲み文字」サブメニュー
const CSV_QUOTE: &[Node] = &[
    Item(Id::MenuCsvAuto, C::CsvQuote(None)),
    Item(Id::MenuCsvDouble, C::CsvQuote(Some(Quote::Double))),
    Item(Id::MenuCsvSingle, C::CsvQuote(Some(Quote::Single))),
    Item(Id::MenuCsvNone, C::CsvQuote(Some(Quote::None))),
];

const VIEW: &[Node] = &[
    Item(Id::MenuShowToolbar, C::ToggleToolbar),
    Item(Id::MenuShowTabBar, C::ToggleTabBar),
    Item(Id::MenuShowStatusBar, C::ToggleStatusBar),
    Item(Id::MenuCountSelectionBytes, C::ToggleSelectionBytes),
    Item(Id::MenuShowFunctionKeys, C::ToggleFunctionKeys),
    Item(Id::MenuShowMinimap, C::ToggleMinimap),
    Separator,
    Submenu(Id::MenuWrapSub, WRAP),
    Submenu(Id::MenuSplitSub, SPLIT),
    Separator,
    Item(Id::MenuOutline, C::Outline),
    Item(Id::MenuFileTree, C::FileTree),
    Item(Id::MenuKeywordHelpAuto, C::ToggleKeywordHelpAuto),
    Separator,
    Item(Id::MenuTableView, C::ToggleTable),
    Item(Id::MenuTableHeader, C::ToggleTableHeader),
    Submenu(Id::MenuCsvDelimiterSub, CSV_DELIMITER),
    Submenu(Id::MenuCsvQuoteSub, CSV_QUOTE),
    Separator,
    Item(Id::MenuRedraw, C::Redraw),
];

/// ツール(T) の「キーマクロ」サブメニュー
const KEY_MACRO: &[Node] = &[
    Item(Id::MenuKeyMacroRecord, C::KeyMacroRecord),
    Item(Id::MenuKeyMacroRun, C::KeyMacroRun),
    Item(Id::MenuKeyMacroSave, C::KeyMacroSave),
    Item(Id::MenuKeyMacroLoad, C::KeyMacroLoad),
];

const TOOLS: &[Node] = &[
    Submenu(Id::MenuKeyMacroSub, KEY_MACRO),
    Item(Id::MenuComplete, C::Complete),
    Separator,
    Item(Id::MenuCompare, C::Compare),
    Item(Id::MenuDiff, C::DiffDialog),
    Item(Id::MenuDiffReset, C::DiffReset),
    Separator,
    Item(Id::MenuExecCommand, C::ExecCommand),
    Item(Id::MenuSqlPlusRun, C::SqlPlusRun),
    Item(Id::MenuSqlPlusActivate, C::SqlPlusActivate),
    Separator,
    Item(Id::MenuCommonSettings, C::CommonSettings),
    Item(Id::MenuTypeList, C::TypeList),
    Item(Id::MenuTypeSettings, C::TypeSettings),
    Item(Id::MenuFontSettings, C::FontSettings),
    Item(Id::MenuHistoryManage, C::HistoryManage),
    Item(Id::MenuProfileManager, C::ProfileManager),
    Item(Id::MenuCopyKeyBindings, C::CopyKeyBindings),
];

/// ウィンドウ(W) の「タブ」サブメニュー
const TAB_OPS: &[Node] = &[
    Item(Id::MenuGroupWindows, C::ToggleGroup),
    Item(Id::MenuCloseGroup, C::CloseGroup),
    Item(Id::MenuCloseLeft, C::CloseLeft),
    Item(Id::MenuCloseRight, C::CloseRight),
    Separator,
    Item(Id::MenuNextGroup, C::NextGroup),
    Item(Id::MenuPrevGroup, C::PrevGroup),
    Separator,
    Item(Id::MenuMoveTabLeft, C::MoveTabLeft),
    Item(Id::MenuMoveTabRight, C::MoveTabRight),
    Item(Id::MenuNewTabGroup, C::SeparateTab),
    Item(Id::MenuJoinPrev, C::JoinPrev),
    Item(Id::MenuJoinNext, C::JoinNext),
];

/// タブの右クリックのメニュー
const TAB_MENU: &[Node] = &[
    Item(Id::MenuClose, C::Close),
    Item(Id::MenuCloseOtherTabs, C::CloseOthers),
    Item(Id::MenuCloseLeft, C::CloseLeft),
    Item(Id::MenuCloseRight, C::CloseRight),
    Separator,
    Item(Id::MenuCopyFileName, C::CopyFileName),
    Item(Id::MenuCopyFilePath, C::CopyFilePath),
    Item(Id::MenuOpenFolder, C::OpenFolder),
    Separator,
    Item(Id::MenuMoveTabLeft, C::MoveTabLeft),
    Item(Id::MenuMoveTabRight, C::MoveTabRight),
    Item(Id::MenuNewTabGroup, C::SeparateTab),
    Item(Id::MenuJoinPrev, C::JoinPrev),
    Item(Id::MenuJoinNext, C::JoinNext),
    Separator,
    Item(Id::MenuCloseGroup, C::CloseGroup),
];

const WINDOW: &[Node] = &[
    Item(Id::MenuNextWindow, C::NextWindow),
    Item(Id::MenuPrevWindow, C::PrevWindow),
    Item(Id::MenuWindowList, C::WindowList),
    Item(Id::MenuWindowManager, C::WindowManager),
    Item(Id::MenuOutput, C::ShowOutput),
    Separator,
    Item(Id::MenuCascade, C::Cascade),
    Item(Id::MenuTileStacked, C::TileStacked),
    Item(Id::MenuTileSideBySide, C::TileSideBySide),
    Item(Id::MenuMaximizeV, C::MaximizeVertically),
    Item(Id::MenuMaximizeH, C::MaximizeHorizontally),
    Item(Id::MenuMinimizeAll, C::MinimizeAll),
    Separator,
    Item(Id::MenuTopmost, C::ToggleTopmost),
    Submenu(Id::MenuTabOpsSub, TAB_OPS),
    Separator,
    Item(Id::MenuClose, C::Close),
    Item(Id::MenuCloseAll, C::CloseAll),
    Item(Id::MenuCloseOthers, C::CloseOthers),
    Separator,
    // 開いているウィンドウの一覧(開くときに platform-win が作り直す)
    Recent(Id::MenuWindowListSub, SLOT_WINDOWS),
];

const HELP: &[Node] = &[
    Item(Id::MenuHelpContents, C::Manual(ManualPage::Contents)),
    Item(Id::MenuHelpSearch, C::Manual(ManualPage::Search)),
    Item(Id::MenuHelpCommandList, C::Manual(ManualPage::CommandList)),
    Separator,
    Item(Id::MenuExtHelp, C::ExtHelp),
    Item(Id::MenuExtHtmlHelp, C::ExtHtmlHelp),
    Separator,
    Item(Id::MenuAbout, C::About),
];

/// メニューバーの並び
const BAR: &[(Id, &[Node])] = &[
    (Id::MenuTopFile, FILE),
    (Id::MenuTopEdit, EDIT),
    (Id::MenuTopSearch, SEARCH),
    (Id::MenuTopGo, GO),
    (Id::MenuTopView, VIEW),
    (Id::MenuTopTools, TOOLS),
    (Id::MenuTopWindow, WINDOW),
    (Id::MenuTopHelp, HELP),
];

/// 本文の右クリックのメニューの既定の並び(編集(E) と同じ並びに、コピーの形式・ファイル名のコピー・タグジャンプを続ける)
const CONTEXT: &[Node] = &[
    UNDO,
    REDO,
    Separator,
    CUT,
    COPY,
    PASTE,
    PASTE_BOX,
    DELETE,
    Separator,
    SELECT_ALL,
    Separator,
    // アクセスキーがほかの項目と重なるもの(コピーの 2 つと、キーワードヘルプの 2 項目と重なるタグジャンプの 2 つ)は、
    // 右クリックのメニューだけの文言にする
    Item(Id::MenuContextCopyCrlf, C::CopyAs(CopyKind::Crlf)),
    Item(Id::MenuCopyWrapBreaks, C::CopyAs(CopyKind::WrapBreaks)),
    Item(Id::MenuCopyLines, C::CopyAs(CopyKind::SelectedLines)),
    Item(Id::MenuCopyQuoted, C::CopyAs(CopyKind::Quoted)),
    Item(Id::MenuCopyNumbered, C::CopyAs(CopyKind::Numbered)),
    Separator,
    Item(Id::MenuCopyThisName, C::CopyFileName),
    Item(Id::MenuContextCopyPath, C::CopyFilePath),
    Item(Id::MenuCopyThisPathPos, C::CopyAs(CopyKind::PathWithPos)),
    Separator,
    Item(Id::MenuContextTagJump, C::TagJump),
    Item(Id::MenuContextTagJumpBack, C::TagJumpBack),
];

/// 表のペインの右クリックのメニュー
const TABLE_CONTEXT: &[Node] = &[
    UNDO,
    REDO,
    Separator,
    CUT,
    COPY,
    PASTE,
    CLEAR_CONTENTS,
    Separator,
    TABLE_INSERT_ROWS,
    TABLE_DELETE_ROWS,
    TABLE_INSERT_COLS,
    TABLE_DELETE_COLS,
    Separator,
    TABLE_FIT,
    Separator,
    TABLE_CONTEXT_SORT_ASC,
    TABLE_SORT_DESC,
    Separator,
    TABLE_FILTER_BY_VALUE,
    Item(
        Id::MenuContextTableFilterColumn,
        C::Table(TableOp::FilterColumn),
    ),
    Item(
        Id::MenuContextTableFilterClear,
        C::Table(TableOp::RemoveFilter),
    ),
    Separator,
    SELECT_ALL,
];

/// コマンド `cmd` の、メニューの項目の文言(今の言語。アクセスキーの `&` を含む。メニューに無ければ None)。
/// ツールチップの名前を、メニューの表から引くのに使う(UI の言語を替えても、表が 1 か所で済むように)
pub(crate) fn command_label(cmd: AppCommand) -> Option<&'static str> {
    fn find(nodes: &'static [Node], cmd: AppCommand) -> Option<&'static str> {
        nodes.iter().find_map(|node| match node {
            Item(label, c) if *c == cmd => Some(tr(*label)),
            Submenu(_, nodes) => find(nodes, cmd),
            _ => None,
        })
    }
    BAR.iter().find_map(|(_, nodes)| find(nodes, cmd))
}

/// 項目の文言から、ツールチップの名前を作る: アクセスキーの「(&S)」と「&」、末尾の「...」を除く
pub(crate) fn tooltip_name(label: &str) -> String {
    reppuu_config::plain_label(label)
}

/// サブメニューの見出しと項目名を連結する区切り文字
pub(crate) const HEADING_SEPARATOR: &str = " ▸ ";

/// コマンド `cmd` のツールチップ完全名(`command_label` と同じ探索手順)。サブメニュー内の項目は
/// 見出しと項目名を「 ▸ 」で連結し(2 段なら両方)、メニューバー直下の項目は項目名のみ返す。
/// メニューにないコマンドは None
pub(crate) fn command_full_name(cmd: AppCommand) -> Option<String> {
    fn find(
        nodes: &'static [Node],
        cmd: AppCommand,
        headings: &mut Vec<&'static str>,
    ) -> Option<&'static str> {
        for node in nodes {
            match node {
                Item(label, c) if *c == cmd => return Some(tr(*label)),
                Submenu(heading, inner) => {
                    headings.push(tr(*heading));
                    if let Some(label) = find(inner, cmd, headings) {
                        return Some(label);
                    }
                    headings.pop();
                }
                _ => {}
            }
        }
        None
    }
    BAR.iter().find_map(|(_, nodes)| {
        let mut headings = Vec::new();
        let label = find(nodes, cmd, &mut headings)?;
        let names: Vec<String> = headings
            .into_iter()
            .chain([label])
            .map(tooltip_name)
            .collect();
        Some(names.join(HEADING_SEPARATOR))
    })
}

/// 作ったメニューバー
pub(crate) struct MenuBar {
    /// OS に渡す構造
    pub entries: Vec<MenuEntry>,
    /// 項目の番号(1 から)に対応するコマンド(`commands[番号 - 1]`)
    pub commands: Vec<AppCommand>,
    /// 状態で差し替える文言を、項目ごとの決まりで付け直す項目
    pub rules: Vec<ItemRule>,
}

/// 文言 `label`(「(&X)」の形のアクセスキーを持つ)を、設定「アクセスキーを必ず( )付で表示」の状態 `parentheses` に合わせる。
/// 真なら、そのまま。偽なら「(&X)」を外し、残りの文言の中にその文字(大文字小文字は問わない)があれば、
/// 最初の文字の前に `&` を置く。無ければ「(&X)」のまま。アクセスキーの無い文言は、そのまま
pub(crate) fn access_key_label(label: &str, parentheses: bool) -> String {
    if parentheses {
        return label.to_string();
    }
    let Some(open) = label.find("(&") else {
        return label.to_string();
    };
    let mut chars = label[open + 2..].chars();
    let (Some(key), Some(')')) = (chars.next(), chars.next()) else {
        return label.to_string();
    };
    let rest = format!("{}{}", &label[..open], chars.as_str());
    let same = |c: char| c.to_lowercase().eq(key.to_lowercase());
    match rest.char_indices().find(|(_, c)| same(*c)) {
        Some((at, _)) => format!("{}&{}", &rest[..at], &rest[at..]),
        None => label.to_string(),
    }
}

/// 現在のメインメニュー構成からメニューバーを構築する。項目 ID は出現順に 1 から採番する。
/// アクセスキー表示形式は `access_key_label`(`parentheses`)、アイコン付与は `icons` に従う
pub(crate) fn build_bar_with(parentheses: bool, icons: bool) -> MenuBar {
    mainmenu::current().bar(&custommenu::current(), parentheses, icons)
}

/// メニューバーの 1 項目。番号 `id`・文言 `label` に、コマンドのショートカット表記と
/// アイコン(`icons` が真でアイコン定義があるコマンドのみ)を付ける
pub(crate) fn bar_item(id: MenuId, label: String, cmd: AppCommand, icons: bool) -> MenuEntry {
    MenuEntry::Item(MenuItem {
        id,
        label,
        shortcut: shortcut_label(cmd),
        icon: icons.then(|| iconfiles::menu_icon(cmd)).flatten(),
    })
}

/// 既定のメインメニューの 1 つの要素
pub(crate) enum DefaultNode {
    /// 下の階層を開く項目(文言の ID。中身が実行時に変わるものは、その識別)
    Heading(Id, Option<DynamicSlot>),
    Command(AppCommand),
    Separator,
}

/// 既定のメインメニューを、上から順に (階層の深さ, 要素) で並べたもの(メニューバーの段が深さ 0)
pub(crate) fn default_outline() -> Vec<(usize, DefaultNode)> {
    fn walk(nodes: &[Node], depth: usize, out: &mut Vec<(usize, DefaultNode)>) {
        for node in nodes {
            match node {
                Item(_, cmd) => out.push((depth, DefaultNode::Command(*cmd))),
                Separator => out.push((depth, DefaultNode::Separator)),
                Submenu(label, inner) => {
                    out.push((depth, DefaultNode::Heading(*label, None)));
                    walk(inner, depth + 1, out);
                }
                Recent(label, slot) => {
                    out.push((depth, DefaultNode::Heading(*label, Some(*slot))));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (label, nodes) in BAR {
        out.push((0, DefaultNode::Heading(*label, None)));
        walk(nodes, 1, &mut out);
    }
    out
}

/// 区切りの線が、先頭・末尾に来たり、続けて並んだりしないよう整える(出さない項目があっても崩れないように)
pub(crate) fn tidy_separators(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = Vec::with_capacity(entries.len());
    for e in entries {
        if e == MenuEntry::Separator && matches!(out.last(), None | Some(MenuEntry::Separator)) {
            continue;
        }
        out.push(e);
    }
    while out.last() == Some(&MenuEntry::Separator) {
        out.pop();
    }
    out
}

/// 同じ種類で、桁の数だけ違う折り返しの方法は同じものとして数える(指定桁は、設定の桁か今の桁かを区別しない)
fn same_wrap(a: WrapMode, b: WrapMode) -> bool {
    matches!(
        (a, b),
        (WrapMode::None, WrapMode::None)
            | (WrapMode::Column(_), WrapMode::Column(_))
            | (WrapMode::Window, WrapMode::Window)
    )
}

/// メニュー項目の有効/無効とチェック/ラジオ印を決めるための現在の状態。変化したときだけメニューへ再反映する
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuFacts {
    pub can_undo: bool,
    pub can_redo: bool,
    /// 選択がある(矩形は、幅があるとき)
    pub has_selection: bool,
    /// 選択が無いときのコピー・切り取りで、キャレットの行を写す設定(切り取り・コピーを灰色にしない)
    pub copy_no_selection: bool,
    /// 読み込み中
    pub loading: bool,
    /// すべて置換などの最中(本文を書き換える操作を受け付けない)
    pub busy: bool,
    /// 保存中
    pub saving: bool,
    /// 文書にパスがある(開き直せる)
    pub has_path: bool,
    pub view_mode: bool,
    /// 上書き禁止で、設定が「編集禁止にする」(ビューモードと同じく、本文を書き換えるものを受け付けない。タイトルとチェックの印は別)
    pub edit_locked: bool,
    pub wrap: WrapMode,
    pub input_eol: EolKind,
    /// 文書の文字コード(開き直しの項目に印を付ける)
    pub code: CharCode,
    pub overwrite: bool,
    /// 選択のロック(範囲選択開始・矩形範囲選択開始の項目に印を付ける)
    pub lock: Option<SelLock>,
    /// 入力がパネルへ行く(Alt+文字は、メニューでなくパネルのアクセスキーに使う)
    pub panel_focus: bool,
    /// ツールバー・ステータスバーの表示(設定の値。チェックの印に使う)
    pub toolbar: bool,
    pub status_bar: bool,
    /// ファンクションキーバーの表示状態(設定値。チェック印に使用)
    pub function_keys: bool,
    /// ミニマップの表示(設定の値。チェックの印に使う)
    pub minimap: bool,
    /// タブバーの表示(設定の値。チェックの印に使う)
    pub tab_bar: bool,
    /// ブックマークが 1 つ以上ある
    pub has_bookmarks: bool,
    /// 移動履歴の「前へ」「次へ」で行ける(ツールバーの灰色に使う。メニューの項目は灰色にしない)
    pub can_jump_prev: bool,
    pub can_jump_next: bool,
    /// 開いているウィンドウの数(1 つのときは、ほかのウィンドウへ移る・閉じる項目を灰色にする)
    pub windows: usize,
    /// このウィンドウは「常に手前に表示」の状態(チェックの印に使う)
    pub topmost: bool,
    /// グループ化のとき
    pub grouping: bool,
    /// グループ化の設定(チェックの印に使う)
    pub tab_group: bool,
    /// グループの数
    pub groups: usize,
    /// 自分のグループのタブの数
    pub tabs_in_group: usize,
    /// タブバーの中で、今のタブより左・右にあるタブの数(タブバーを出していないときは 0)
    pub tabs_left: usize,
    pub tabs_right: usize,
    /// 横の分割バー(上下に分ける)・縦の分割バー(左右に分ける)がある(項目の文言と、ウィンドウを移る項目の灰色に使う)
    pub split_horz: bool,
    pub split_vert: bool,
    /// CSV の読み方(区切り文字・囲み文字のラジオの印と、自動判定の文言)
    pub csv: CsvMenuFacts,
    /// 今のペインが表形式表示か(「表形式で表示」の印)
    pub table: bool,
    /// 見出し行を固定している(「見出し行を固定」の印)
    pub table_header: bool,
    /// 表の絞り込みが入(チェックの印と、絞り込みを再適用の灰色に使う)
    pub table_filter_on: bool,
    /// 表の絞り込みに、条件のある列がある(絞り込みを解除の灰色に使う)
    pub table_filter_active: bool,
    /// 上書き保存を省ける(設定が「無変更なら保存しない」で、パスのある文書に本文の変更も文字コードの変更も無い)
    pub save_skippable: bool,
    /// メニューのアクセスキーを必ず「(&X)」の形で出す設定(文言の直しに使う)
    pub access_parentheses: bool,
    /// 文書のパスの拡張子が、ソースかヘッダー(同名のヘッダー・ソースを開く項目を使える)
    pub header_source: bool,
    /// キーワードヘルプを自動で表示する設定(チェックの印に使う)
    pub keyword_help_auto: bool,
    /// 選択の数をバイト数で数える(このウィンドウで効いている値。チェックの印に使う)
    pub selection_bytes: bool,
    /// このウィンドウがキーマクロを記録している(「記録終了」の文言・実行と読み込みを灰色にする)
    pub macro_recording: bool,
    /// ほかのウィンドウがキーマクロを記録している(記録開始・実行・読み込みを灰色にする)
    pub macro_recording_elsewhere: bool,
    /// このウィンドウがキーマクロを実行している(記録開始・実行・読み込みを灰色にする)
    pub macro_running: bool,
}

/// コマンド `cmd` のメニュー項目の有効/無効とチェック/ラジオ印
pub(crate) fn command_state(cmd: AppCommand, f: &MenuFacts) -> MenuItemState {
    MenuItemState {
        enabled: command_enabled(cmd, f),
        mark: command_mark(cmd, f),
    }
}

fn command_enabled(cmd: AppCommand, f: &MenuFacts) -> bool {
    // ビューモード(と、上書き禁止で編集禁止)では、本文を書き換えるもの(と、置換・挿入／上書きの切り替え)を受け付けない
    if (f.view_mode || f.edit_locked) && forbidden_in_view_mode(cmd) {
        return false;
    }
    // 読み込み中・すべて置換の最中は、本文を書き換える操作を受け付けない
    let editable = !f.loading && !f.busy;
    // 表のペインでは、表で使わない操作(矩形・字下げ・上書きモード・ブックマークなど)を受け付けない
    if f.table && intercept_of(cmd) == Intercept::Block {
        return false;
    }
    match cmd {
        C::Edit(Command::Undo) => editable && f.can_undo,
        C::Edit(Command::Redo) => editable && f.can_redo,
        // 表のペインには、いつも今のセルがある(切り取り・コピー・値を消すは範囲のセルに効く)
        C::Edit(Command::Delete) => editable && (f.table || f.has_selection),
        // 選択が無くても、設定がオンならキャレットの行を写す
        C::Cut => editable && (f.table || f.has_selection || f.copy_no_selection),
        C::Copy => f.table || f.has_selection || f.copy_no_selection,
        // 本文を書き換える操作(選択が無いとき何もしない項目も、灰色にはしない)
        C::RowCut
        | C::Line(_)
        | C::RangeEdit { .. }
        | C::InsertDateTime { .. }
        | C::InsertRecent { .. }
        | C::Reconvert
        | C::ControlCode
        | C::Paste
        | C::PasteBox
        | C::Edit(
            Command::DeleteWordLeft
            | Command::DeleteWordRight
            | Command::Backspace
            | Command::Tab
            | Command::Indent { .. },
        ) => editable,
        // 行・列の操作は表のペインでだけ。列幅の自動調整は書き換えない
        // 絞り込みは本文を書き換えないので、ビューモードでも使える。読み込み中は本文がそろっていない
        C::Table(TableOp::Filter | TableOp::FilterColumn | TableOp::FilterByValue) => {
            f.table && !f.loading
        }
        C::Table(TableOp::RemoveFilter) => f.table && !f.loading && f.table_filter_active,
        C::Table(TableOp::ReapplyFilter) => f.table && !f.loading && f.table_filter_on,
        C::Table(op) => f.table && (editable || !op.edits()),
        C::Save => !f.loading && !f.saving && !f.save_skippable,
        // 保存して閉じるは、「無変更なら保存しない」の文書でも、閉じるために選べる
        C::SaveAs | C::SaveAndClose | C::CharsetDialog => !f.loading && !f.saving,
        C::Reopen(_) | C::ReopenSame | C::ReopenCodePage => f.has_path && !f.saving,
        // 読み込み中は、本文が足りないので比べられない。外部コマンドは、標準入力に送る本文が足りない。
        // 入力改行コードも、読み込み中は決まっていない(ステータスバーの右クリックと同じ)
        // SQL*Plus の実行は、無題でも選べて通知を出す。読み込み中は、ディスクのファイルが本文と食い違うので使えない
        C::DiffDialog | C::ExecCommand | C::SetInputEol(_) | C::SqlPlusRun => !f.loading,
        // 拡張子がソース・ヘッダーのどれかのときだけ
        C::OpenHeaderSource => f.header_source,
        // キーマクロ: 記録中は、ほかのウィンドウの記録開始と、すべてのウィンドウの実行・読み込みを受け付けない。
        // 実行中は、このウィンドウの記録開始・実行・読み込みを受け付けない
        C::KeyMacroRecord => !f.macro_recording_elsewhere && !f.macro_running,
        C::KeyMacroRun | C::KeyMacroLoad => {
            !f.macro_recording && !f.macro_recording_elsewhere && !f.macro_running
        }
        // ほかのウィンドウが無いときと、読み込み中は、比べられない
        C::Compare => !f.loading && f.windows > 1,
        // インクリメンタルサーチは、すべて置換などの間は始めない
        C::ISearch { .. } => !f.busy,
        // 同じ文字の探しも、すべて置換などの間は始めない
        C::SelectNextMatch => !f.busy,
        // 印が無いと、移る先も外す印も無い
        C::BookmarkNext | C::BookmarkPrev | C::BookmarkClear => f.has_bookmarks,
        // ほかのウィンドウ(グループ化のときは、ほかのタブ)が無いときは、閉じるものも移る先も無い
        C::CloseOthers => {
            if f.grouping {
                f.tabs_in_group > 1
            } else {
                f.windows > 1
            }
        }
        // 次(前)のウィンドウへは、ペインが 2 つ以上あれば、ペインを回れるので使える
        C::NextWindow | C::PrevWindow => {
            f.split_horz
                || f.split_vert
                || if f.grouping {
                    f.tabs_in_group > 1
                } else {
                    f.windows > 1
                }
        }
        // タブの操作
        C::ToggleGroup => f.tab_bar,
        C::CloseGroup => f.grouping,
        C::CloseLeft | C::MoveTabLeft => f.tab_bar && f.tabs_left > 0,
        C::CloseRight | C::MoveTabRight => f.tab_bar && f.tabs_right > 0,
        C::NextGroup | C::PrevGroup | C::JoinNext | C::JoinPrev => f.grouping && f.groups >= 2,
        C::SeparateTab => f.grouping && f.tabs_in_group >= 2,
        // ファイルの無い文書(無題・Grep の結果)では、写すものも開く場所も無い
        C::CopyFileName
        | C::CopyFilePath
        | C::OpenFolder
        | C::Browse
        | C::OpenTerminal { .. }
        | C::DirectTagJump
        | C::KeywordTagJump
        | C::CopyAs(CopyKind::PathWithPos | CopyKind::FolderName) => f.has_path,
        _ => true,
    }
}

fn command_mark(cmd: AppCommand, f: &MenuFacts) -> MenuMark {
    match cmd {
        C::Wrap(mode) if same_wrap(mode, f.wrap) => MenuMark::Radio,
        C::SetInputEol(kind) if kind == f.input_eol => MenuMark::Radio,
        // CSV の区切り文字・囲み文字: 指定が無い(判定で決まる)ときは「自動判定」が今の値
        C::CsvDelimiter(sel) if sel == f.csv.delimiter => MenuMark::Radio,
        C::CsvQuote(sel) if sel == f.csv.quote => MenuMark::Radio,
        // 今の文書の文字コードと同じ項目にチェック。
        // 今の文字コードで開き直す項目(`ReopenSame`)には付けない
        C::Reopen(code) if code == f.code => MenuMark::Check,
        // 今の文書がコードページのときは、「コードページ...」に印を付ける
        C::ReopenCodePage if matches!(f.code, CharCode::CodePage(_)) => MenuMark::Check,
        C::ToggleViewMode if f.view_mode => MenuMark::Check,
        C::ToggleToolbar if f.toolbar => MenuMark::Check,
        C::ToggleStatusBar if f.status_bar => MenuMark::Check,
        C::ToggleSelectionBytes if f.selection_bytes => MenuMark::Check,
        C::ToggleFunctionKeys if f.function_keys => MenuMark::Check,
        C::ToggleMinimap if f.minimap => MenuMark::Check,
        C::ToggleKeywordHelpAuto if f.keyword_help_auto => MenuMark::Check,
        C::ToggleTabBar if f.tab_bar => MenuMark::Check,
        C::ToggleGroup if f.tab_group => MenuMark::Check,
        C::ToggleTopmost if f.topmost => MenuMark::Check,
        C::ToggleTable if f.table => MenuMark::Check,
        C::ToggleTableHeader if f.table_header => MenuMark::Check,
        C::Table(TableOp::Filter) if f.table_filter_on => MenuMark::Check,
        // 挿入モードのときに印を付ける
        C::Edit(Command::ToggleOverwrite) if !f.overwrite => MenuMark::Check,
        // 選択のロックの間は、開始の項目に印を付ける
        C::Edit(Command::BeginSelect { boxed }) if f.lock == Some(lock_of(boxed)) => {
            MenuMark::Check
        }
        _ => MenuMark::None,
    }
}

/// `MenuBar::commands` の添字 `index` の項目の番号
pub(crate) fn item_id(index: usize) -> MenuId {
    MenuId::try_from(index.saturating_add(1)).unwrap_or(MenuId::MAX)
}

/// メニューバー全体の状態。`commands` は `MenuBar::commands`(ID は添字 + 1)。
/// 有効かつ印なしの項目は省略する(既定値)
pub(crate) fn menu_state(commands: &[AppCommand], f: &MenuFacts) -> MenuState {
    let mut state = MenuState::default();
    let access = |label: &str| access_key_label(label, f.access_parentheses);
    for (i, cmd) in commands.iter().enumerate() {
        let id = item_id(i);
        state.set(id, command_state(*cmd, f));
        if let Some(label) = label_override(*cmd, f) {
            state.set_label(id, access(&label));
        }
    }
    state
}

/// 今の状態で、メインメニューの項目の文言を差し替えるコマンドの文言(「(&X)」などのアクセスキーを含む)。
/// 「このウィンドウ以外を閉じる」はタブバーを出しているとき「このタブ以外を閉じる」、分割の 3 つは分けているかどうかで
/// 「分割」「分割の解除」、「自動判定」には判定した文字を添える。差し替えないコマンドは None。
/// 差し替えることのあるコマンドは、元の文言のときも返す(返さないと、画面のメニューに前の文言が残る)
fn label_override(cmd: AppCommand, f: &MenuFacts) -> Option<String> {
    match cmd {
        C::KeyMacroRecord if f.macro_recording => Some(tr(Id::MenuKeyMacroStop).to_string()),
        C::KeyMacroRecord => Some(tr(Id::MenuKeyMacroRecord).to_string()),
        C::CloseOthers => Some(tr(close_others_label(f)).to_string()),
        C::Split(menu) => Some(tr(split_label(menu, f)).to_string()),
        C::CsvDelimiter(None) => {
            let name = tr(delimiter_name(f.csv.auto_delimiter));
            Some(trf(Id::MenuCsvAutoWith, &[name]))
        }
        C::CsvQuote(None) => {
            let name = tr(quote_name(f.csv.auto_quote));
            Some(trf(Id::MenuCsvAutoWith, &[name]))
        }
        _ => None,
    }
}

/// コマンド `cmd` の、メインメニューでの項目の文言(アクセスキーの「(&X)」・`&` を含む。下の階層の見出しは付けない。
/// 今の状態による差し替え(`label_override`)を当てる)。メインメニューに無ければ None
pub(crate) fn main_menu_label(cmd: AppCommand, f: &MenuFacts) -> Option<String> {
    command_label(cmd)?;
    label_override(cmd, f).or_else(|| command_label(cmd).map(str::to_string))
}

/// コマンド `cmd` のメニュー項目をすべて無効化する(`commands` は `MenuBar::commands`。他の状態は維持)。
/// 設定保存先がないときのプロファイルマネージャなど、ウィンドウ状態以外の理由で無効にする場合に使う
pub(crate) fn disable_command(state: &mut MenuState, commands: &[AppCommand], cmd: AppCommand) {
    for (i, c) in commands.iter().enumerate() {
        if *c == cmd {
            let id = item_id(i);
            state.set(
                id,
                MenuItemState {
                    enabled: false,
                    ..state.get(id)
                },
            );
        }
    }
}

/// 範囲選択開始(`boxed` が偽)・矩形範囲選択開始に当たる選択のロック
fn lock_of(boxed: bool) -> SelLock {
    if boxed { SelLock::Box } else { SelLock::Range }
}

/// 区切り文字の名前の文言の ID(「自動判定(カンマ)」に添える)
fn delimiter_name(d: Delimiter) -> Id {
    match d {
        Delimiter::Comma => Id::CsvNameComma,
        Delimiter::Tab => Id::CsvNameTab,
        Delimiter::Semicolon => Id::CsvNameSemicolon,
        Delimiter::Bar => Id::CsvNameBar,
    }
}

/// 囲み文字の名前の文言の ID
fn quote_name(q: Quote) -> Id {
    match q {
        Quote::Double => Id::CsvNameDouble,
        Quote::Single => Id::CsvNameSingle,
        Quote::None => Id::CsvNameNone,
    }
}

/// 分割の項目の文言の ID(分けている側は「解除」)
fn split_label(menu: SplitMenu, f: &MenuFacts) -> Id {
    match menu {
        SplitMenu::Horz if f.split_horz => Id::MenuSplitVOff,
        SplitMenu::Horz => Id::MenuSplitV,
        SplitMenu::Vert if f.split_vert => Id::MenuSplitHOff,
        SplitMenu::Vert => Id::MenuSplitH,
        SplitMenu::Both if f.split_horz && f.split_vert => Id::MenuSplitVhOff,
        SplitMenu::Both => Id::MenuSplitVh,
    }
}

/// 「このウィンドウ以外を閉じる」の項目の文言の ID(タブバーを出しているときは「このタブ以外を閉じる」)
fn close_others_label(f: &MenuFacts) -> Id {
    if f.tab_bar {
        Id::MenuCloseOtherTabs
    } else {
        Id::MenuCloseOthers
    }
}

/// 既定のメニューの 1 つの項目: 文言の ID とコマンド(区切りの線は None)
pub(crate) type DefaultMenuItem = Option<(Id, AppCommand)>;

/// カスタムメニューの `index` 番目(右クリック・表の右クリック・タブ)の既定の並び。ほかのメニューは空
pub(crate) fn default_menu_items(index: usize) -> Vec<DefaultMenuItem> {
    let nodes: &[Node] = match index {
        MENU_CONTEXT => CONTEXT,
        MENU_TABLE_CONTEXT => TABLE_CONTEXT,
        MENU_TAB => TAB_MENU,
        _ => &[],
    };
    nodes
        .iter()
        .filter_map(|node| match node {
            Item(label, cmd) => Some(Some((*label, *cmd))),
            Separator => Some(None),
            Submenu(..) | Recent(..) => None,
        })
        .collect()
}

/// カスタムメニュー `index` 番目を現在の定義テーブルから構築する。表示項目と、
/// `popup_flatten` 順の各インデックスに対応するコマンド(区切り線・サブメニュー見出しは None)を返す。
/// `icons` が真ならアイコンのあるコマンドへアイコンを付ける(メニューバーと同じ表)。項目が無ければ空
pub(crate) fn popup_of(
    index: usize,
    f: &MenuFacts,
    icons: bool,
) -> (Vec<PopupItem>, Vec<Option<AppCommand>>) {
    custommenu::popup(&custommenu::current(), index, f, icons)
}

#[cfg(test)]
#[path = "../../../test/app/unit/menu/tests.rs"]
pub(crate) mod tests;
