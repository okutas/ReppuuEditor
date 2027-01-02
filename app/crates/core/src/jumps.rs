//! 移動履歴(ジャンプ位置の記録)と検索開始位置。いずれも本文のバイト位置で保持し、
//! 編集のたびに `track` の関数で追従更新する。
//!
//! 移動履歴はブラウザの「戻る」「進む」と同じ形: ジャンプするとき、移る前の位置を記録し、
//! 「前へ」で戻っている途中なら、今いる記録より後ろは捨てる。空のときはメモリを取らない。

use std::ops::Range;

use crate::track::{clamp_positions, shift_position, shift_positions};

/// 移動履歴に持つ件数(超えたら古いものから捨てる)
pub const JUMP_HISTORY_MAX: usize = 100;

/// 移動履歴
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpHistory {
    /// 記録した位置(古い順)
    entries: Vec<usize>,
    /// 「前へ」で戻っている途中なら、今いる記録の番号。途中でなければ None
    at: Option<usize>,
}

impl JumpHistory {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 記録した位置(古い順)
    pub fn entries(&self) -> &[usize] {
        &self.entries
    }

    /// 末尾と異なる位置であれば追加する。件数が上限を超えた場合は古い記録を破棄する
    fn push(&mut self, pos: usize) {
        if self.entries.last() == Some(&pos) {
            return;
        }
        if self.entries.len() >= JUMP_HISTORY_MAX {
            self.entries.remove(0);
        }
        self.entries.push(pos);
    }

    /// 位置 `pos` を記録する(ジャンプの前の位置、または「現在位置を登録」の今の位置)。
    /// 「前へ」で戻っている途中なら、今いる記録より後ろを捨ててから足す
    pub fn record(&mut self, pos: usize) {
        if let Some(i) = self.at.take() {
            self.entries.truncate(i + 1);
        }
        self.push(pos);
    }

    /// 「前へ」で行けるか。`current` は今のキャレットの位置
    pub fn can_prev(&self, current: usize) -> bool {
        match self.at {
            Some(i) => i > 0,
            // 途中でなければ、今の位置も記録して一つ前へ戻る
            None => match self.entries.last() {
                None => false,
                Some(&last) => last != current || self.entries.len() >= 2,
            },
        }
    }

    /// 「次へ」で行けるか
    pub fn can_next(&self) -> bool {
        self.at.is_some_and(|i| i + 1 < self.entries.len())
    }

    /// 一つ前の位置へ戻る。途中でなければ、今の位置 `current` を記録してから戻る。行けなければ None
    pub fn prev(&mut self, current: usize) -> Option<usize> {
        if !self.can_prev(current) {
            return None;
        }
        let here = if let Some(i) = self.at {
            i
        } else {
            self.push(current);
            self.entries.len() - 1
        };
        let target = here.checked_sub(1)?;
        self.at = Some(target);
        self.entries.get(target).copied()
    }

    /// 「前へ」で戻った分を一つ進む。行けなければ None
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<usize> {
        if !self.can_next() {
            return None;
        }
        let target = self.at? + 1;
        // 最後の記録に着いたら、戻っている途中ではなくなる
        self.at = (target + 1 < self.entries.len()).then_some(target);
        self.entries.get(target).copied()
    }
}

/// 編集に追従更新する本文位置: 移動履歴と検索開始位置
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackedPositions {
    pub jumps: JumpHistory,
    /// 検索・置換のパネルを開いてから最初に検索したときの、キャレットの位置
    pub search_start: Option<usize>,
}

impl TrackedPositions {
    /// 直す対象が無い(何もしなくてよい)
    fn is_idle(&self) -> bool {
        self.jumps.entries.is_empty() && self.search_start.is_none()
    }

    /// 直す対象の位置を、移動履歴、検索開始位置の順に並べたもの
    pub fn to_vec(&self) -> Vec<usize> {
        let mut v = self.jumps.entries.clone();
        v.extend(self.search_start);
        v
    }

    /// `to_vec` の並びのまま直した位置を戻す
    pub fn restore(&mut self, positions: &[usize]) {
        let n = self.jumps.entries.len();
        if positions.len() < n {
            return;
        }
        self.jumps.entries.copy_from_slice(&positions[..n]);
        if let (Some(p), Some(&q)) = (self.search_start.as_mut(), positions.get(n)) {
            *p = q;
        }
    }

    /// 1 回の編集(`range` を長さ `new_len` の文字列へ置換)に追従更新する
    pub fn shift(&mut self, range: &Range<usize>, new_len: usize) {
        for p in &mut self.jumps.entries {
            *p = shift_position(*p, range, new_len);
        }
        if let Some(p) = &mut self.search_start {
            *p = shift_position(*p, range, new_len);
        }
    }

    /// 置換リスト(置換前の本文での範囲 → 挿入文字列長。位置昇順・非重複)に追従更新する
    pub fn shift_pieces(&mut self, pieces: impl IntoIterator<Item = (Range<usize>, usize)>) {
        if self.is_idle() {
            return;
        }
        let mut v = self.to_vec();
        shift_positions(&mut v, pieces);
        self.restore(&v);
    }

    /// 置換リスト不明の一括編集後、本文長 `len` でクランプする
    pub fn clamp(&mut self, len: usize) {
        if self.is_idle() {
            return;
        }
        let mut v = self.to_vec();
        clamp_positions(&mut v, len);
        self.restore(&v);
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/jumps/tests.rs"]
mod tests;
