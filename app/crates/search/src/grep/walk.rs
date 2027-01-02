//! 検索場所のフォルダを走査し、対象ファイルを順に列挙する（`std` のみ使用、OS 非依存）。
//!
//! 走査順は決定的: 検索場所を指定順に処理し、各フォルダ内は「ファイル（名前順、大小無視）」→
//! 「サブフォルダ（名前順）」。同一フォルダ・同一条件なら常に同じ順序になる。
//! ディレクトリのシンボリックリンク・ジャンクションには進入しない（循環防止）。ファイルのリンクはその先を調べる。
//! 開けないフォルダはスキップして `unreadable` にカウントする。

use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::names::name_sort_key;

use super::list::PathList;
use super::pattern::FileFilter;

/// 走査で検出したファイル 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    pub path: PathBuf,
    /// 何番目の検索場所配下か（0 始まり）
    pub place: usize,
    /// ファイルサイズ（バイト。取得できなければ 0）
    pub size: u64,
}

/// 走査オプション
#[derive(Clone, Copy, Debug)]
pub struct WalkOptions<'a> {
    pub places: &'a [PathBuf],
    pub filter: &'a FileFilter,
    /// サブフォルダも再帰的に走査する
    pub subfolders: bool,
}

/// 走査の終了理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkEnd {
    /// すべて走査した
    Completed,
    /// キャンセルフラグが立った
    Canceled,
    /// 呼び出し側が中断した
    Stopped,
}

/// 走査結果のサマリ
#[derive(Clone, Debug)]
pub struct WalkSummary {
    pub end: WalkEnd,
    /// 検出して渡したファイル数
    pub files_found: usize,
    /// 開けなかったフォルダ（配下のファイルは未走査）
    pub unreadable: PathList,
}

/// フォルダ内の 1 エントリ
struct Item {
    /// ソートキー（ファイル名のソート規則）
    key: (String, String),
    path: PathBuf,
    size: u64,
}

/// フォルダ内の項目一覧。それぞれ名前順
#[derive(Default)]
struct Listing {
    files: Vec<Item>,
    dirs: Vec<Item>,
}

/// `opts` に従って走査し、条件に一致するファイルを 1 件ずつ `visit` に渡す。
/// `visit` が `Break` を返すか `cancel` が立てばそこで停止する
pub fn walk_files(
    opts: &WalkOptions<'_>,
    cancel: &AtomicBool,
    mut visit: impl FnMut(FoundFile) -> ControlFlow<()>,
) -> WalkSummary {
    let mut files_found = 0usize;
    let mut unreadable = PathList::default();
    let finish = |end, files_found, unreadable| WalkSummary {
        end,
        files_found,
        unreadable,
    };
    for (place, root) in opts.places.iter().enumerate() {
        // 深さ優先でサブフォルダを名前順に取り出すため、逆順に積む
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return finish(WalkEnd::Canceled, files_found, unreadable);
            }
            let Some(listing) = list_dir(&dir, opts, &mut unreadable) else {
                unreadable.push(dir);
                continue;
            };
            for file in listing.files {
                if cancel.load(Ordering::Relaxed) {
                    return finish(WalkEnd::Canceled, files_found, unreadable);
                }
                files_found += 1;
                let found = FoundFile {
                    path: file.path,
                    place,
                    size: file.size,
                };
                if visit(found).is_break() {
                    return finish(WalkEnd::Stopped, files_found, unreadable);
                }
            }
            stack.extend(listing.dirs.into_iter().rev().map(|d| d.path));
        }
    }
    finish(WalkEnd::Completed, files_found, unreadable)
}

/// `dir` の内容を列挙し、対象ファイルと進入するサブフォルダを名前順で返す。
/// フォルダ自体が開けなければ `None`。個々のエントリが読めなかった場合は `unreadable` に追加する
fn list_dir(dir: &Path, opts: &WalkOptions<'_>, unreadable: &mut PathList) -> Option<Listing> {
    let read = fs::read_dir(dir).ok()?;
    let mut listing = Listing::default();
    for entry in read {
        let Ok(entry) = entry else {
            unreadable.push(dir.to_path_buf());
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            unreadable.push(path);
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        // 種別とサイズを取得する。シンボリックリンクは参照先を確認し、ディレクトリなら辿らない
        let (is_dir, size) = if file_type.is_symlink() {
            match fs::metadata(&path) {
                Ok(m) if m.is_dir() => continue,
                Ok(m) => (false, m.len()),
                // リンク切れはファイルとして扱い、開けないことは検索側でカウントする
                Err(_) => (false, 0),
            }
        } else if file_type.is_dir() {
            (true, 0)
        } else if file_type.is_file() {
            (false, entry.metadata().map_or(0, |m| m.len()))
        } else {
            continue;
        };
        if is_dir {
            if !opts.subfolders || opts.filter.excludes_dir(&name) {
                continue;
            }
        } else if !opts.filter.accepts_file(&name, &path) {
            continue;
        }
        let item = Item {
            key: name_sort_key(&name),
            path,
            size,
        };
        if is_dir {
            listing.dirs.push(item);
        } else {
            listing.files.push(item);
        }
    }
    listing.files.sort_by(by_name);
    listing.dirs.sort_by(by_name);
    Some(listing)
}

/// 名前順比較（大小を区別せず、同じなら元の名前順）
fn by_name(a: &Item, b: &Item) -> std::cmp::Ordering {
    a.key.cmp(&b.key)
}
