//! 履歴とお気に入り管理ダイアログの app 側実装。
//! 一覧表示データの構築、ボタン操作から履歴編集操作列(`HistoryEdit`)への変換、履歴ファイルへの書き込み、
//! ダイアログ文言の生成を担う。ウィンドウ表示は platform-win 側が担当し、操作のたびにここが呼ばれる。

use std::cell::Cell;
use std::time::SystemTime;

use reppuu_config::{
    EXCLUDE_MAX, FAVORITE_MAX, FavoriteKind, HISTORY_FILE, History, HistoryEdit, Id, Location,
    WordList, merge, same_path, tr, trf, word_fits_history,
};
use reppuu_platform::{
    FileStore, HistoryCommand, HistoryData, HistoryHandlers, HistoryReply, HistoryRow, HistoryTab,
    HistoryTexts, fill_tab_name,
};

use crate::app::Win;
use crate::edit::Notice;
use crate::manual::{self, HelpDialog};
use crate::recent::{HISTORY_KEEP, HistoryScope, clear_history};
use crate::shared::SharedHistory;

/// 1 行入力の入力できる文字数の上限
const INPUT_MAX_LEN: usize = 1024;

/// 語の履歴のタブの、語の履歴の種類(語の履歴でないタブは None)
fn word_list_of(tab: HistoryTab) -> Option<WordList> {
    match tab {
        HistoryTab::Find => Some(WordList::Find),
        HistoryTab::Replace => Some(WordList::Replace),
        HistoryTab::GrepFile => Some(WordList::GrepFiles),
        HistoryTab::GrepFolder => Some(WordList::GrepFolders),
        HistoryTab::GrepExcludeFile => Some(WordList::GrepExcludeFiles),
        HistoryTab::GrepExcludeFolder => Some(WordList::GrepExcludeFolders),
        HistoryTab::ExecCommand => Some(WordList::ExecCommands),
        HistoryTab::ExecDir => Some(WordList::ExecDirs),
        HistoryTab::File | HistoryTab::Folder | HistoryTab::Exclude => None,
    }
}

/// ファイル・フォルダーのタブの、お気に入りの種類
fn favorite_kind_of(tab: HistoryTab) -> Option<FavoriteKind> {
    match tab {
        HistoryTab::File => Some(FavoriteKind::File),
        HistoryTab::Folder => Some(FavoriteKind::Folder),
        _ => None,
    }
}

/// 一覧に出す中身(11 のタブ)。履歴は蓄えている全部(お気に入りを含む)を出す
pub(crate) fn dialog_data(h: &History) -> HistoryData {
    let words = |list: &[String]| -> Vec<HistoryRow> {
        list.iter()
            .map(|w| HistoryRow {
                text: w.clone(),
                ..HistoryRow::default()
            })
            .collect()
    };
    let mut data = HistoryData::default();
    for tab in HistoryTab::ALL {
        data.tabs[tab.index()] = match tab {
            HistoryTab::File => h
                .files
                .iter()
                .map(|r| HistoryRow {
                    favorite: h.is_favorite_file(&r.path),
                    text: r.path.clone(),
                    // パスだけの記録(管理のダイアログで足したもの)は、文字コードも行も出さない
                    encoding: r.encoding.clone(),
                    line: if r.encoding.is_empty() {
                        String::new()
                    } else {
                        (u64::from(r.line) + 1).to_string()
                    },
                })
                .collect(),
            HistoryTab::Folder => h
                .folders
                .iter()
                .map(|p| HistoryRow {
                    favorite: h.is_favorite_folder(p),
                    text: p.clone(),
                    ..HistoryRow::default()
                })
                .collect(),
            HistoryTab::Exclude => words(&h.excludes),
            HistoryTab::Find => words(&h.find),
            HistoryTab::Replace => words(&h.replace),
            HistoryTab::GrepFile => words(&h.grep.files),
            HistoryTab::GrepFolder => words(&h.grep.folders),
            HistoryTab::GrepExcludeFile => words(&h.grep.exclude_files),
            HistoryTab::GrepExcludeFolder => words(&h.grep.exclude_folders),
            HistoryTab::ExecCommand => words(&h.exec.commands),
            HistoryTab::ExecDir => words(&h.exec.dirs),
        };
    }
    data
}

/// 操作の結果、メッセージの行に出すこと
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Note {
    /// n 件を削除した
    Removed(usize),
    /// 除外リストがいっぱい
    ExcludeFull,
    /// お気に入りがいっぱい
    FavoriteFull,
}

/// 操作の計画: 履歴への操作の並びか、履歴(ファイル・フォルダー)のクリア
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub edits: Vec<HistoryEdit>,
    /// ファイル・フォルダーの履歴をすべて消す(全般の「履歴をクリア」と同じ関数を通す)
    pub clear: Option<HistoryScope>,
    /// 操作のあとに選ぶ行(行を決める文字)
    pub select: Option<String>,
    pub note: Option<Note>,
}

/// タブ `tab` の行の文字から、その行を外す操作
fn remove_edit(tab: HistoryTab, text: &str) -> HistoryEdit {
    match tab {
        HistoryTab::File => HistoryEdit::RemoveFile(text.to_string()),
        HistoryTab::Folder => HistoryEdit::RemoveFolder(text.to_string()),
        HistoryTab::Exclude => HistoryEdit::RemoveExclude(text.to_string()),
        _ => HistoryEdit::RemoveWord(
            word_list_of(tab).unwrap_or(WordList::Find),
            text.to_string(),
        ),
    }
}

/// タブ `tab` の先頭に足す操作
fn add_edit(tab: HistoryTab, text: &str) -> HistoryEdit {
    match tab {
        HistoryTab::File => HistoryEdit::AddFile(text.to_string()),
        HistoryTab::Folder => HistoryEdit::AddFolder(text.to_string()),
        HistoryTab::Exclude => HistoryEdit::AddExclude(text.to_string()),
        _ => HistoryEdit::AddWord(
            word_list_of(tab).unwrap_or(WordList::Find),
            text.to_string(),
        ),
    }
}

/// 2 つの行の文字が同じか(パスは大文字小文字・区切りを同じに見る)
fn same_text(tab: HistoryTab, a: &str, b: &str) -> bool {
    if matches!(tab, HistoryTab::File | HistoryTab::Folder) {
        same_path(a, b)
    } else {
        a == b
    }
}

/// 履歴 `h` に対する、ボタン・右クリックの操作 `cmd` の計画を立てる
pub(crate) fn plan_command(cmd: &HistoryCommand, h: &History) -> Plan {
    let data = dialog_data(h);
    let rows = |tab: HistoryTab| data.rows(tab);
    let is_fav = |tab: HistoryTab, text: &str| match tab {
        HistoryTab::File => h.is_favorite_file(text),
        HistoryTab::Folder => h.is_favorite_folder(text),
        _ => false,
    };
    let removing = |tab: HistoryTab, texts: Vec<String>| Plan {
        note: (!texts.is_empty()).then_some(Note::Removed(texts.len())),
        edits: texts.iter().map(|t| remove_edit(tab, t)).collect(),
        ..Plan::default()
    };
    match cmd {
        HistoryCommand::Add(tab, text) => {
            let tab = *tab;
            let text = if word_list_of(tab).is_some() {
                text.as_str()
            } else {
                text.trim()
            };
            if text.trim().is_empty() {
                return Plan::default();
            }
            // 同じ文字列が既にあれば、その行を選ぶだけ
            if let Some(row) = rows(tab).iter().find(|r| same_text(tab, &r.text, text)) {
                return Plan {
                    select: Some(row.text.clone()),
                    ..Plan::default()
                };
            }
            if tab == HistoryTab::Exclude && h.excludes.len() >= EXCLUDE_MAX {
                return Plan {
                    note: Some(Note::ExcludeFull),
                    ..Plan::default()
                };
            }
            if word_list_of(tab).is_some() && !word_fits_history(text) {
                return Plan::default();
            }
            Plan {
                edits: vec![add_edit(tab, text)],
                select: Some(text.to_string()),
                ..Plan::default()
            }
        }
        HistoryCommand::Edit(tab, old, new) => {
            let tab = *tab;
            let new = if word_list_of(tab).is_some() {
                new.as_str()
            } else {
                new.trim()
            };
            if new.trim().is_empty() || new == old {
                return Plan::default();
            }
            if word_list_of(tab).is_some() && !word_fits_history(new) {
                return Plan::default();
            }
            let mut edits = match tab {
                HistoryTab::Exclude => vec![HistoryEdit::SetExclude(old.clone(), new.to_string())],
                _ => vec![remove_edit(tab, old), add_edit(tab, new)],
            };
            // お気に入りの印は、書き換えた先へ引き継ぐ
            if let Some(kind) = favorite_kind_of(tab)
                && is_fav(tab, old)
            {
                edits.push(HistoryEdit::SetFavorite(kind, new.to_string(), true));
            }
            Plan {
                edits,
                select: Some(new.to_string()),
                ..Plan::default()
            }
        }
        HistoryCommand::ToggleFavorite(tab, text) => {
            let Some(kind) = favorite_kind_of(*tab) else {
                return Plan::default();
            };
            let on = !is_fav(*tab, text);
            let count = match kind {
                FavoriteKind::File => h.favorites.files.len(),
                FavoriteKind::Folder => h.favorites.folders.len(),
            };
            if on && count >= FAVORITE_MAX {
                return Plan {
                    note: Some(Note::FavoriteFull),
                    ..Plan::default()
                };
            }
            Plan {
                edits: vec![HistoryEdit::SetFavorite(kind, text.clone(), on)],
                select: Some(text.clone()),
                ..Plan::default()
            }
        }
        HistoryCommand::Remove(tab, texts) => removing(*tab, texts.clone()),
        HistoryCommand::RemoveAll(tab) => {
            let count = rows(*tab).len();
            match tab {
                // ファイル・フォルダーは、全般の「履歴をクリア」と同じ関数(クリアの番号も進む)
                HistoryTab::File | HistoryTab::Folder => Plan {
                    clear: Some(if *tab == HistoryTab::File {
                        HistoryScope::Files
                    } else {
                        HistoryScope::Folders
                    }),
                    note: (count > 0).then_some(Note::Removed(count)),
                    ..Plan::default()
                },
                _ => removing(*tab, rows(*tab).iter().map(|r| r.text.clone()).collect()),
            }
        }
        HistoryCommand::RemoveNotFavorite(tab) => {
            if !tab.has_favorite() {
                return Plan::default();
            }
            removing(
                *tab,
                rows(*tab)
                    .iter()
                    .filter(|r| !r.favorite)
                    .map(|r| r.text.clone())
                    .collect(),
            )
        }
        HistoryCommand::AddToExclude(tab, text) => {
            if !tab.can_exclude() || h.excludes.contains(text) {
                return Plan::default();
            }
            if h.excludes.len() >= EXCLUDE_MAX {
                return Plan {
                    note: Some(Note::ExcludeFull),
                    ..Plan::default()
                };
            }
            Plan {
                edits: vec![HistoryEdit::AddExclude(text.clone())],
                ..Plan::default()
            }
        }
    }
}

/// メッセージの行の文字
fn note_text(note: Note) -> String {
    match note {
        Note::Removed(n) => trf(Id::HistoryRemoved, &[&n.to_string()]),
        Note::ExcludeFull => tr(Id::HistoryExcludeFull).to_string(),
        Note::FavoriteFull => tr(Id::HistoryFavoriteFull).to_string(),
    }
}

/// 今の履歴の全体(このプロセスの記録と、読んだ結果を合わせたもの)
fn merged_view(history: &SharedHistory) -> History {
    let h = history.borrow();
    merge(&h.mine, &h.read, HISTORY_KEEP, HISTORY_KEEP)
}

/// 履歴ファイルを再読み込みして「読み込み済み結果」を置き換える(ダイアログ表示時・別プロセス更新時)。
/// 設定を使わない場合は何もしない
pub(crate) fn reload_history(history: &SharedHistory, loc: Option<&Location>) {
    let Some(loc) = loc else { return };
    let disk = reppuu_config::load_history(loc);
    let mut h = history.borrow_mut();
    h.read = disk;
    h.rev += 1;
}

/// 履歴ファイルの更新日時(無ければ None)
pub(crate) fn file_stamp(loc: Option<&Location>) -> Option<SystemTime> {
    std::fs::metadata(loc?.history_path())
        .and_then(|m| m.modified())
        .ok()
}

/// 操作 `cmd` を実行(履歴ファイルへ即時書き込み)し、再構築した一覧データとメッセージを返す。
/// 履歴の借用はこの関数内にとどめる。書き込み失敗時はメッセージで通知し、操作は次回書き込み時に再適用する
pub(crate) fn apply_command(
    history: &SharedHistory,
    store: &dyn FileStore,
    loc: Option<&Location>,
    cmd: &HistoryCommand,
) -> HistoryReply {
    let plan = plan_command(cmd, &merged_view(history));
    let mut message = plan.note.map(note_text).unwrap_or_default();
    if let Some(scope) = plan.clear {
        if let Err(e) = clear_history(history, store, loc, scope) {
            message = e;
        }
    } else if !plan.edits.is_empty() {
        let mut guard = history.borrow_mut();
        let h = &mut *guard;
        h.mine.apply_edits(&plan.edits);
        h.read.apply_edits(&plan.edits);
        h.pending.extend(plan.edits.iter().cloned());
        h.rev += 1;
        match loc {
            Some(loc) => match reppuu_config::save_history_edited(
                store,
                loc,
                &h.mine,
                &h.pending,
                &[],
                &[],
                HISTORY_KEEP,
                HISTORY_KEEP,
            ) {
                Ok(written) => {
                    h.mine.settle_after_write(written.clears);
                    h.read = written;
                    h.pending.clear();
                    h.dirty = false;
                    h.rev += 1;
                }
                Err(e) => {
                    h.dirty = true;
                    message = trf(
                        Id::HistorySaveFailed,
                        &[&loc.history_path().display().to_string(), &e.to_string()],
                    );
                }
            },
            None => h.pending.clear(),
        }
    }
    HistoryReply {
        data: dialog_data(&merged_view(history)),
        message,
        select: plan.select,
    }
}

/// ダイアログの文言
pub(crate) fn dialog_texts() -> HistoryTexts {
    let tab_ids = [
        Id::HistoryTabFile,
        Id::HistoryTabFolder,
        Id::HistoryTabExclude,
        Id::HistoryTabFind,
        Id::HistoryTabReplace,
        Id::HistoryTabGrepFile,
        Id::HistoryTabGrepFolder,
        Id::HistoryTabGrepExcludeFile,
        Id::HistoryTabGrepExcludeFolder,
        Id::HistoryTabExecCommand,
        Id::HistoryTabExecDir,
    ];
    let s = |id: Id| tr(id).to_string();
    HistoryTexts {
        title: s(Id::HistoryTitle),
        search_hint: s(Id::HistorySearchHint),
        tab_names: tab_ids.iter().map(|id| s(*id)).collect(),
        column_favorite: s(Id::HistoryColFavorite),
        column_path: s(Id::HistoryColPath),
        column_encoding: s(Id::HistoryColEncoding),
        column_line: s(Id::HistoryColLine),
        column_text: s(Id::HistoryColText),
        add_button: s(Id::HistoryAddButton),
        clear_label: s(Id::HistoryClearLabel),
        all_button: s(Id::HistoryClearAll),
        not_favorite_button: s(Id::HistoryClearNotFavorite),
        missing_button: s(Id::HistoryClearMissing),
        selected_button: s(Id::HistoryClearSelected),
        close_button: s(Id::DialogCloseButton),
        menu_edit: s(Id::HistoryMenuEdit),
        menu_add: s(Id::HistoryMenuAdd),
        menu_add_exclude: s(Id::HistoryMenuAddExclude),
        menu_not_favorite: s(Id::HistoryMenuNotFavorite),
        menu_missing: s(Id::HistoryMenuMissing),
        menu_all: s(Id::HistoryMenuAll),
        menu_selected: s(Id::HistoryMenuSelected),
        add_title: s(Id::HistoryAddTitle),
        add_prompt: s(Id::HistoryAddPrompt),
        edit_title: s(Id::HistoryEditTitle),
        edit_prompt: s(Id::HistoryEditPrompt),
        ok: s(Id::DialogOk),
        cancel: s(Id::DialogCancel),
        confirm_all: s(Id::HistoryConfirmAll),
        confirm_not_favorite: s(Id::HistoryConfirmNotFavorite),
        confirm_missing: s(Id::HistoryConfirmMissing),
        checking: s(Id::HistoryChecking),
        nothing_missing: s(Id::HistoryNothingMissing),
        input_max_len: INPUT_MAX_LEN,
    }
}

impl Win {
    /// ツール(T)の「履歴の管理...」。モーダルなので、イベントの処理を抜けてから出す(`Notice::HistoryDialog`)。
    /// 操作のたびに履歴ファイルへ書く(ダイアログを開いている間、履歴を借りたままにしない)
    pub(crate) fn history_dialog(&mut self) {
        let loc = self.config_loc.clone();
        reload_history(&self.history, loc.as_ref());
        let texts = dialog_texts();
        let initial = dialog_data(&merged_view(&self.history));
        let stamp = Cell::new(file_stamp(loc.as_ref()));
        let (history, store) = (&self.history, &*self.file_store);
        let run = |cmd: HistoryCommand| {
            let reply = apply_command(history, store, loc.as_ref(), &cmd);
            stamp.set(file_stamp(loc.as_ref()));
            reply
        };
        // ダイアログが前面に出た際、別プロセスが履歴を更新していたら再読み込みして通知する
        let refresh = || {
            let now = file_stamp(loc.as_ref());
            if now == stamp.get() {
                return None;
            }
            stamp.set(now);
            reload_history(history, loc.as_ref());
            Some(HistoryReply {
                data: dialog_data(&merged_view(history)),
                message: fill_tab_name(tr(Id::HistoryRefreshed), HISTORY_FILE),
                select: None,
            })
        };
        let result = manual::with_dialog(HelpDialog::History, || {
            self.dlg_history.show(
                self.owner(),
                &texts,
                &initial,
                &HistoryHandlers {
                    run: &run,
                    refresh: &refresh,
                },
            )
        });
        self.history_changed();
        if let Err(e) = result {
            self.notices.push(Notice::Error(e.to_string()));
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/history_ui/tests.rs"]
mod tests;
