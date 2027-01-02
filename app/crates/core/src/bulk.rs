//! すべて置換の Undo 記録。
//!
//! 置換した位置・消した文字列・入れた文字列の並びを、小さく持つ。
//! - 位置は、前の置換の終わり(置換前の本文での位置)からの間隔(4バイト)
//! - 消した文字列・入れた文字列は、それぞれ1本につないだ文字列と長さの配列(4バイト)で持つ。
//!   全部が同じ文字列なら(定数の置換後の文字列、大小を区別しない検索でない置換前の文字列)、1つだけ持つ
//!
//! 1件あたりの管理情報は、間隔の4バイトと、文字列が不揃いのときの長さの4バイト×2だけ(最大 12 バイト)。
//! 元に戻す・やり直しは、記録から置換の並びを作り、`TextBuffer::replaced` で当てる。

use std::ops::Range;

/// 文字列の並び。全部同じなら1つだけ持つ
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seq {
    Uniform {
        text: String,
        count: usize,
    },
    Each {
        /// つないだ文字列
        concat: String,
        lens: Vec<u32>,
    },
}

impl Seq {
    fn new() -> Self {
        Seq::Uniform {
            text: String::new(),
            count: 0,
        }
    }

    /// 末尾に追加する。長さが 4GB を超える要素は追加できない(false)
    fn push(&mut self, s: &str) -> bool {
        if s.len() > u32::MAX as usize {
            return false;
        }
        match self {
            Seq::Uniform { text, count } if *count == 0 => {
                *text = s.to_string();
                *count = 1;
            }
            Seq::Uniform { text, count } if text.as_str() == s => *count += 1,
            Seq::Uniform { text, count } => {
                // 不揃いになった: 同じだった分を展開する
                let mut concat = String::with_capacity(text.len() * *count + s.len());
                for _ in 0..*count {
                    concat.push_str(text);
                }
                let mut lens = vec![text.len() as u32; *count];
                concat.push_str(s);
                lens.push(s.len() as u32);
                *self = Seq::Each { concat, lens };
            }
            Seq::Each { concat, lens } => {
                concat.push_str(s);
                lens.push(s.len() as u32);
            }
        }
        true
    }

    fn bytes(&self) -> usize {
        match self {
            Seq::Uniform { text, .. } => text.len(),
            Seq::Each { concat, lens } => concat.len() + lens.len() * 4,
        }
    }

    fn cursor(&self) -> SeqCursor<'_> {
        SeqCursor { seq: self, off: 0 }
    }
}

/// `Seq` を先頭から順に読む
struct SeqCursor<'a> {
    seq: &'a Seq,
    /// `Each` のつないだ文字列の中の位置
    off: usize,
}

impl<'a> SeqCursor<'a> {
    /// 次の文字列(i 番目)。順に呼ぶ
    fn next(&mut self, i: usize) -> &'a str {
        match self.seq {
            Seq::Uniform { text, .. } => text,
            Seq::Each { concat, lens } => {
                let len = lens[i] as usize;
                let s = &concat[self.off..self.off + len];
                self.off += len;
                s
            }
        }
    }
}

/// 置換の並びの、消した文字列と入れた文字列だけ(位置が前の置換の続きに決まる置換を、小さく持つ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BulkTexts {
    removed: Seq,
    inserted: Seq,
}

impl BulkTexts {
    /// 大きさの見積もり(バイト。管理情報を含む)
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.removed.bytes() + self.inserted.bytes()
    }
}

/// まとめた置換の記録
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkEdit {
    /// 置換前の本文での、前の置換の終わり(最初は 0)から置換の先頭までの間隔
    gaps: Vec<u32>,
    removed: Seq,
    inserted: Seq,
}

impl BulkEdit {
    /// 置換の数
    pub fn len(&self) -> usize {
        self.gaps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.gaps.is_empty()
    }

    /// 最初の置換の先頭の位置(描き直しの目安)
    pub fn first_start(&self) -> usize {
        self.gaps.first().map_or(0, |&g| g as usize)
    }

    /// 記録の大きさの見積もり(バイト。管理情報を含む)
    pub fn bytes(&self) -> usize {
        self.gaps.len() * 4 + self.removed.bytes() + self.inserted.bytes()
    }

    /// やり直し(順向き)の置換の並び: 置換前の本文での範囲 → 入れた文字列
    pub fn forward_pieces(&self) -> Pieces<'_> {
        Pieces::new(self, false)
    }

    /// 元に戻す(逆向き)の置換の並び: 置換後の本文での範囲 → 消した文字列
    pub fn backward_pieces(&self) -> Pieces<'_> {
        Pieces::new(self, true)
    }

    /// 削除文字列と挿入文字列の複製
    pub(crate) fn texts(&self) -> BulkTexts {
        BulkTexts {
            removed: self.removed.clone(),
            inserted: self.inserted.clone(),
        }
    }

    /// `steps` の置換をこの記録に連結した 1 つの記録。`steps` は適用順で、いずれも置換数がこの記録と同じであり、
    /// k 番目はこの記録の k 番目の続きで隣の置換に届かない。`backward` なら手前を削除し続けた置換
    /// (続くほど先頭が前へ寄る)、そうでなければ後ろに続けた置換
    pub(crate) fn joined(&self, steps: &[BulkTexts], backward: bool) -> BulkEdit {
        let mut cursors: Vec<(SeqCursor<'_>, SeqCursor<'_>)> = steps
            .iter()
            .map(|s| (s.removed.cursor(), s.inserted.cursor()))
            .collect();
        let mut builder = BulkBuilder::new();
        let (mut removed, mut inserted) = (String::new(), String::new());
        let pieces = self.forward_pieces().zip(self.backward_pieces());
        for (k, ((range, first_inserted), (_, first_removed))) in pieces.enumerate() {
            removed.clear();
            inserted.clear();
            inserted.push_str(first_inserted);
            let mut start = range.start;
            if backward {
                // あとの置換ほど手前を消しているので、あとの置換から並べる
                for (r, i) in cursors.iter_mut().rev() {
                    removed.push_str(r.next(k));
                    inserted.push_str(i.next(k));
                }
                start -= removed.len();
                removed.push_str(first_removed);
            } else {
                removed.push_str(first_removed);
                for (r, i) in &mut cursors {
                    removed.push_str(r.next(k));
                    inserted.push_str(i.next(k));
                }
            }
            builder.push(start..start + removed.len(), &removed, &inserted);
        }
        // 置換の間隔は元の記録より広がらないので、記録できる
        builder.finish().expect("元の記録と同じ範囲に収まる")
    }
}

/// 置換の並び(`TextBuffer::replaced` に渡す)
pub struct Pieces<'a> {
    edit: &'a BulkEdit,
    backward: bool,
    i: usize,
    /// 前の置換の、置換前の本文での終わり
    old_prev_end: usize,
    /// ここまでの置換で、本文が長くなった量(置換後の位置 = 置換前の位置 + shift)
    shift: isize,
    removed: SeqCursor<'a>,
    inserted: SeqCursor<'a>,
}

impl<'a> Pieces<'a> {
    fn new(edit: &'a BulkEdit, backward: bool) -> Self {
        Self {
            edit,
            backward,
            i: 0,
            old_prev_end: 0,
            shift: 0,
            removed: edit.removed.cursor(),
            inserted: edit.inserted.cursor(),
        }
    }
}

impl<'a> Iterator for Pieces<'a> {
    type Item = (Range<usize>, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let gap = *self.edit.gaps.get(self.i)? as usize;
        let rem = self.removed.next(self.i);
        let ins = self.inserted.next(self.i);
        let old_start = self.old_prev_end + gap;
        let old_end = old_start + rem.len();
        let new_start = old_start.saturating_add_signed(self.shift);
        self.shift += ins.len() as isize - rem.len() as isize;
        self.old_prev_end = old_end;
        self.i += 1;
        Some(if self.backward {
            (new_start..new_start + ins.len(), rem)
        } else {
            (old_start..old_end, ins)
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.edit.gaps.len() - self.i;
        (n, Some(n))
    }
}

/// 記録を作る。置換を前から順に `push` する
pub struct BulkBuilder {
    gaps: Vec<u32>,
    removed: Seq,
    inserted: Seq,
    prev_end: usize,
    /// 間隔や文字列の長さが 4GB を超えた(記録できない)
    overflow: bool,
}

impl Default for BulkBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl BulkBuilder {
    pub fn new() -> Self {
        Self {
            gaps: Vec::new(),
            removed: Seq::new(),
            inserted: Seq::new(),
            prev_end: 0,
            overflow: false,
        }
    }

    /// 置換を追加する。`range` は置換前の本文での範囲(前の置換より後ろ)、`removed` はその範囲の文字列、
    /// `inserted` は挿入文字列
    pub fn push(&mut self, range: Range<usize>, removed: &str, inserted: &str) {
        debug_assert!(range.start >= self.prev_end);
        debug_assert_eq!(range.len(), removed.len());
        let gap = range.start.saturating_sub(self.prev_end);
        if gap > u32::MAX as usize {
            self.overflow = true;
        } else {
            self.gaps.push(gap as u32);
        }
        if !self.removed.push(removed) || !self.inserted.push(inserted) {
            self.overflow = true;
        }
        self.prev_end = range.end;
    }

    /// 追加済み記録のサイズ見積もり(バイト)。上限超過の確認に使用する
    pub fn bytes(&self) -> usize {
        self.gaps.len() * 4 + self.removed.bytes() + self.inserted.bytes()
    }

    /// 記録にする。記録できない(間隔や長さが大きすぎる)ときは None
    pub fn finish(self) -> Option<BulkEdit> {
        (!self.overflow).then_some(BulkEdit {
            gaps: self.gaps,
            removed: self.removed,
            inserted: self.inserted,
        })
    }
}
