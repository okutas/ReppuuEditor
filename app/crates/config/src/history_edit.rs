//! 履歴管理(お気に入り・除外・語履歴の編集)の型と操作適用ロジック。
//! 管理ダイアログでの操作は `HistoryEdit` の列として表現し、履歴保存のたびに
//! 再読み込みした既存ファイルと自プロセスの記録の両方に適用してからマージする(`merge_edited`)。

use crate::history::{FileRecord, History, push_word, same_path};
use crate::items::HISTORY_MAX;

/// お気に入りの種別ごとの上限
pub const FAVORITE_MAX: usize = 100;
/// 除外項目の上限
pub const EXCLUDE_MAX: usize = 100;

/// お気に入り(ファイルパス一覧とフォルダーパス一覧)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Favorites {
    pub files: Vec<String>,
    pub folders: Vec<String>,
}

/// お気に入りの種別
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FavoriteKind {
    File,
    Folder,
}

/// 語履歴の種別(検索・置換・Grep の 4 欄・外部コマンドの 2 欄)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordList {
    Find,
    Replace,
    GrepFiles,
    GrepFolders,
    GrepExcludeFiles,
    GrepExcludeFolders,
    ExecCommands,
    ExecDirs,
}

/// 管理ダイアログの操作 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryEdit {
    /// 履歴・お気に入りから指定ファイルを削除する
    RemoveFile(String),
    /// 履歴・お気に入りから指定フォルダーを削除する
    RemoveFolder(String),
    /// 語履歴から指定語を削除する
    RemoveWord(WordList, String),
    /// お気に入りフラグを設定・解除する
    SetFavorite(FavoriteKind, String, bool),
    /// 除外項目を追加する
    AddExclude(String),
    /// 除外項目を削除する
    RemoveExclude(String),
    /// 除外項目 `from` を `to` に書き換える(`from` が無ければ `to` を追加する)
    SetExclude(String, String),
    /// 「追加」で登録したファイル(履歴の先頭へ。既存記録が無ければパスのみの記録を作成)
    AddFile(String),
    /// 「追加」で登録したフォルダー(履歴の先頭へ)
    AddFolder(String),
    /// 「追加」で登録した語(履歴の先頭へ)
    AddWord(WordList, String),
}

/// `list` からお気に入り(`is_fav` が true)を残しつつ、非お気に入りが `max` 件に収まるよう末尾から切り詰める
pub fn truncate_keeping<T>(list: &mut Vec<T>, max: usize, is_fav: impl Fn(&T) -> bool) {
    let mut n = 0usize;
    list.retain(|x| {
        if is_fav(x) {
            return true;
        }
        n += 1;
        n <= max
    });
}

impl Favorites {
    fn list_mut(&mut self, kind: FavoriteKind) -> &mut Vec<String> {
        match kind {
            FavoriteKind::File => &mut self.files,
            FavoriteKind::Folder => &mut self.folders,
        }
    }

    /// パス `path` がお気に入りか
    pub fn contains(&self, kind: FavoriteKind, path: &str) -> bool {
        let list = match kind {
            FavoriteKind::File => &self.files,
            FavoriteKind::Folder => &self.folders,
        };
        list.iter().any(|p| same_path(p, path))
    }
}

impl History {
    fn words_mut(&mut self, list: WordList) -> &mut Vec<String> {
        match list {
            WordList::Find => &mut self.find,
            WordList::Replace => &mut self.replace,
            WordList::GrepFiles => &mut self.grep.files,
            WordList::GrepFolders => &mut self.grep.folders,
            WordList::GrepExcludeFiles => &mut self.grep.exclude_files,
            WordList::GrepExcludeFolders => &mut self.grep.exclude_folders,
            WordList::ExecCommands => &mut self.exec.commands,
            WordList::ExecDirs => &mut self.exec.dirs,
        }
    }

    /// 操作 1 件を適用する
    pub fn apply_edit(&mut self, edit: &HistoryEdit) {
        match edit {
            HistoryEdit::RemoveFile(path) => {
                self.files.retain(|r| !same_path(&r.path, path));
                self.fresh_files.retain(|p| !same_path(p, path));
                self.favorites.files.retain(|p| !same_path(p, path));
            }
            HistoryEdit::RemoveFolder(path) => {
                self.folders.retain(|p| !same_path(p, path));
                self.fresh_folders.retain(|p| !same_path(p, path));
                self.favorites.folders.retain(|p| !same_path(p, path));
            }
            HistoryEdit::RemoveWord(list, word) => self.words_mut(*list).retain(|w| w != word),
            HistoryEdit::SetFavorite(kind, path, on) => {
                let list = self.favorites.list_mut(*kind);
                list.retain(|p| !same_path(p, path));
                if *on && list.len() < FAVORITE_MAX {
                    list.insert(0, path.clone());
                }
            }
            HistoryEdit::AddExclude(path) => {
                if !path.is_empty()
                    && !self.excludes.contains(path)
                    && self.excludes.len() < EXCLUDE_MAX
                {
                    self.excludes.push(path.clone());
                }
            }
            HistoryEdit::RemoveExclude(path) => self.excludes.retain(|p| p != path),
            HistoryEdit::SetExclude(from, to) => {
                match self.excludes.iter().position(|p| p == from) {
                    Some(i) => {
                        self.excludes[i].clone_from(to);
                        // 変更先と同一の項目が他にあれば 1 つに重複排除する
                        let mut seen = false;
                        self.excludes.retain(|p| {
                            let same = p == to;
                            let keep = !(same && seen);
                            seen |= same;
                            keep
                        });
                    }
                    None => self.apply_edit(&HistoryEdit::AddExclude(to.clone())),
                }
            }
            HistoryEdit::AddFile(path) => {
                // 既存記録があれば文字コードや位置を保ったまま先頭へ移動する
                let record = self
                    .files
                    .iter()
                    .find(|r| same_path(&r.path, path))
                    .cloned()
                    .unwrap_or_else(|| FileRecord {
                        path: path.clone(),
                        ..FileRecord::default()
                    });
                self.push_file(record, HISTORY_MAX as usize);
            }
            HistoryEdit::AddFolder(path) => self.push_folder(path.clone(), HISTORY_MAX as usize),
            HistoryEdit::AddWord(list, word) => {
                push_word(self.words_mut(*list), word);
            }
        }
    }

    /// 操作リストを順に適用する
    pub fn apply_edits(&mut self, edits: &[HistoryEdit]) {
        for edit in edits {
            self.apply_edit(edit);
        }
    }

    /// ファイル `path` がお気に入りか
    pub fn is_favorite_file(&self, path: &str) -> bool {
        self.favorites.contains(FavoriteKind::File, path)
    }

    /// フォルダー `path` がお気に入りか
    pub fn is_favorite_folder(&self, path: &str) -> bool {
        self.favorites.contains(FavoriteKind::Folder, path)
    }
}

// ---- 除外の照合 ----

/// 比較用の正規化: `/` を `\` に揃え、小文字化する
fn fold(s: &str) -> Vec<char> {
    s.replace('/', "\\")
        .chars()
        .flat_map(char::to_lowercase)
        .collect()
}

/// `*`(0 文字以上)と `?`(任意の 1 文字)を含むパターン `pattern` が `text` 全体に一致するか
fn wildcard_match(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    // 直近の `*` のパターン位置と、その `*` にマッチさせた `text` 側の位置
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// 除外パターン `pattern`(メタ文字列は `expand` で展開)が `path` に一致するか判定する。
/// フルパス全体を対象に、大文字小文字を区別せず `/` と `\` を同一視して照合する。
/// 一致するパスの配下(フォルダー指定時の中身)も一致扱いとする(末尾に `\*` を付加して再照合する)
pub fn exclude_matches(pattern: &str, path: &str, expand: &dyn Fn(&str) -> String) -> bool {
    let expanded = expand(pattern);
    let mut p = fold(expanded.trim());
    while p.last() == Some(&'\\') {
        p.pop();
    }
    if p.is_empty() {
        return false;
    }
    let text = fold(path);
    if wildcard_match(&p, &text) {
        return true;
    }
    p.extend(['\\', '*']);
    wildcard_match(&p, &text)
}

/// 除外パターン列 `patterns` のいずれかに `path` が一致するか
pub fn path_excluded(patterns: &[String], path: &str, expand: &dyn Fn(&str) -> String) -> bool {
    patterns.iter().any(|p| exclude_matches(p, path, expand))
}

#[cfg(test)]
#[path = "../../../test/config/unit/history_edit/tests.rs"]
mod tests;
