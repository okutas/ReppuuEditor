//! 結果の末尾に出力するファイルパスの一覧（総数はすべて数え、パスは先頭の一部のみ保持する）。

use std::path::PathBuf;

/// 末尾に出力するパス数の上限
pub const LISTED_PATHS_MAX: usize = 100;

/// 総数と、先頭から `LISTED_PATHS_MAX` 件までのパス
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathList {
    total: usize,
    kept: Vec<PathBuf>,
}

impl PathList {
    pub fn push(&mut self, path: PathBuf) {
        self.total += 1;
        if self.kept.len() < LISTED_PATHS_MAX {
            self.kept.push(path);
        }
    }

    /// `other` の内容を末尾に追加する
    pub fn append(&mut self, other: PathList) {
        self.total += other.total;
        let room = LISTED_PATHS_MAX.saturating_sub(self.kept.len());
        self.kept.extend(other.kept.into_iter().take(room));
    }

    /// 総数（保持していないパスを含む）
    pub fn total(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// 保持しているパス一覧
    pub fn paths(&self) -> &[PathBuf] {
        &self.kept
    }

    /// 上限を超えて省略したパス数
    pub fn omitted(&self) -> usize {
        self.total - self.kept.len()
    }
}
