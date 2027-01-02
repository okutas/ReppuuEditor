//! 通し番号順への並べ替え。
//!
//! 番号は 0 から欠番なく割り当てる（スキップするファイルにも番号を振り、空の結果を渡す）。
//! 到着順が前後しても、欠けている番号が届くまで後続の要素を保持し、連番で出力する。

use std::collections::BTreeMap;

/// 順序付けバッファ
#[derive(Debug)]
pub struct Reorder<T> {
    /// 次に出力する番号
    next: u64,
    waiting: BTreeMap<u64, T>,
}

impl<T> Default for Reorder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Reorder<T> {
    pub fn new() -> Self {
        Reorder {
            next: 0,
            waiting: BTreeMap::new(),
        }
    }

    /// 番号 `seq` の要素を追加する。すでに出力済みの番号は破棄する（重複到着時は先着を残す）
    pub fn push(&mut self, seq: u64, item: T) {
        if seq >= self.next {
            self.waiting.entry(seq).or_insert(item);
        }
    }

    /// 次に出力すべき番号の要素が到着していれば取り出す
    pub fn pop_ready(&mut self) -> Option<T> {
        let item = self.waiting.remove(&self.next)?;
        self.next += 1;
        Some(item)
    }

    /// 待機中（出力順待ち）の要素数
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// 次に出力する番号
    pub fn next_seq(&self) -> u64 {
        self.next
    }
}
