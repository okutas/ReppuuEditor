//! 元に戻す・やり直し。
//! 編集を「位置・削除した文字列・入れた文字列」と、前後のキャレット・選択の位置で記録する。
//! 件数には上限を設けず、メモリ量だけに上限を設ける(超えたら古いものから捨てる)。

use std::collections::VecDeque;

use crate::bulk::{BulkEdit, BulkTexts};
use crate::eol::EolKind;

/// Undo 情報のメモリ量の上限(バイト)。
pub const UNDO_LIMIT_BYTES: usize = 32 * 1024 * 1024;
/// 1件あたりの管理情報の見積もり(バイト)
const EDIT_OVERHEAD: usize = 96;

/// 選択: 起点とキャレットの2つの位置(バイト位置)。同じなら選択なし
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn at(pos: usize) -> Self {
        Self {
            anchor: pos,
            caret: pos,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.caret)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.caret)
    }

    pub fn len(&self) -> usize {
        self.end() - self.start()
    }
}

/// 編集の種類。続けた編集をまとめるかどうかに使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// 続けて打った文字
    Typing,
    /// 続けた Backspace
    Backspace,
    /// 続けた Delete
    Delete,
    /// まとめない(Enter、貼り付け、切り取り、IME の確定、選択範囲の置き換えなど)
    Other,
}

/// 1回の編集(元に戻す単位)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// 編集した位置(編集前も後も同じ先頭)
    pub pos: usize,
    pub removed: String,
    pub inserted: String,
    pub before: Selection,
    pub after: Selection,
    pub kind: EditKind,
    /// 一括書き換え記録(改行コード統一、すべて置換、複数カーソル編集)。
    /// あれば、`pos`・`removed`・`inserted` は使わない
    pub eol: Option<Rewrite>,
    /// どのまとめた操作の編集か(`History::begin_chain` の番号)。まとめの外は None。
    /// まとめの外で元に戻す・やり直すときは、同じ番号の記録を続けて戻す・やり直す
    pub chain: Option<u32>,
}

/// 1回の元に戻す単位にまとめた書き換え
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// すべての改行を1つの種類にそろえた
    Eol(EolRewrite),
    /// すべて置換
    Bulk(BulkEdit),
    /// 複数カーソルの書き換え(置換の並びと、前後のカーソルの並び)
    Cursors(Box<CursorEdit>),
}

/// すべてのカーソルの選択(位置の順)と、主なカーソルの番号
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CursorList {
    pub sels: Vec<Selection>,
    pub primary: usize,
}

/// 複数カーソルの書き換えの、続けた入力・削除のつながり方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    /// 前の記録の続きにできない(どれかのカーソルが書き換えていない、置換やカーソルがまとまった)
    Never,
    /// 前の記録の続きにできるが、あとには続けられない(キャレットが入れた文字列の後ろにない)
    Last,
    /// あとに続けられる
    Open,
}

/// 複数カーソル編集の記録。連続した入力・削除は位置を保持せず文字列のみを追記する
/// (入力のたびに既存記録を再構築しない)。Undo 時に 1 つの置換リストへ統合する
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorEdit {
    bulk: BulkEdit,
    /// `bulk` の続きとしてつなげた置換の文字列(当てた順)
    follow: Vec<BulkTexts>,
    /// `follow` の大きさの合計(バイト)
    follow_bytes: usize,
    before: CursorList,
    after: CursorList,
    /// k 番目の置換の消す範囲の終わりから、次の置換の先頭までの長さ(続きが隣の置換に届かないかを見る)。
    /// あとに続けられない記録では空
    room: Vec<usize>,
    follow_on: Follow,
}

impl CursorEdit {
    pub(crate) fn new(
        bulk: BulkEdit,
        before: CursorList,
        after: CursorList,
        follow_on: Follow,
    ) -> Self {
        let mut room = Vec::new();
        if follow_on == Follow::Open {
            let mut end = 0;
            for (i, (r, _)) in bulk.forward_pieces().enumerate() {
                if i > 0 {
                    room.push(r.start - end);
                }
                end = r.end;
            }
        }
        Self {
            bulk,
            follow: Vec::new(),
            follow_bytes: 0,
            before,
            after,
            room,
            follow_on,
        }
    }

    /// 記録の大きさの見積もり(バイト)
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.bulk.bytes()
            + self.follow_bytes
            + (self.before.sels.len() + self.after.sels.len()) * std::mem::size_of::<Selection>()
            + self.room.len() * std::mem::size_of::<usize>()
    }

    /// 置換の並び(続きをつなげた記録は、`compact` のあとで使う)
    pub(crate) fn bulk(&self) -> &BulkEdit {
        &self.bulk
    }

    pub(crate) fn before(&self) -> &CursorList {
        &self.before
    }

    pub(crate) fn after(&self) -> &CursorList {
        &self.after
    }

    /// 次の書き換え `next` を、続きとしてつなげる(`backward` なら手前を消し続ける削除)。つなげられなければ false。
    /// かかる時間は、カーソルの数と、足す文字の長さに比例する
    fn try_append(&mut self, next: &CursorEdit, backward: bool) -> bool {
        if self.follow_on != Follow::Open
            || next.follow_on == Follow::Never
            || self.after != next.before
        {
            return false;
        }
        // k 番目の続きが消すのは、手前を消すなら 1 つ前の置換との間、後ろを消すなら次の置換との間まで
        let skip = usize::from(backward);
        let lens = || next.bulk.forward_pieces().map(|(r, _)| r.len()).skip(skip);
        if lens().zip(&self.room).any(|(n, &room)| n > room) {
            return false;
        }
        for (n, room) in lens().zip(&mut self.room) {
            *room -= n;
        }
        let texts = next.bulk.texts();
        self.follow_bytes += texts.bytes();
        self.follow.push(texts);
        self.after = next.after.clone();
        self.follow_on = next.follow_on;
        true
    }

    /// つなげた続きを 1 つの置換の並びにする。このあとは、続きをつなげない
    pub(crate) fn compact(&mut self, backward: bool) {
        self.follow_on = Follow::Never;
        self.room = Vec::new();
        if self.follow.is_empty() {
            return;
        }
        self.bulk = self.bulk.joined(&self.follow, backward);
        self.follow = Vec::new();
        self.follow_bytes = 0;
    }
}

/// 文書のすべての改行を1つの種類にそろえた書き換えの記録(1回の元に戻す単位)。
/// 書き換えた改行の元の種類だけを、改行の通し番号の間隔といっしょに持つ(CRLF・LF・CR は1つにつき4バイト、
/// NEL・LS・PS は種類の番号が別の値に入るので8バイト)。
/// 行の数は変わらないので、通し番号は書き換えの前も後も同じ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolRewrite {
    /// そろえた先の改行
    pub to: EolKind,
    /// 書き換えた改行ごとに `(前の書き換えた改行の次からの間隔) << 2 | 元の種類の番号(0=CRLF、1=LF、2=CR)`。
    /// 元の種類が NEL(3)・LS(4)・PS(5) のときは、低位 2 ビットを 3 にして、種類の番号(3・4・5)を次の値に入れる
    pub entries: Vec<u32>,
}

impl Edit {
    fn bytes(&self) -> usize {
        self.removed.len()
            + self.inserted.len()
            + EDIT_OVERHEAD
            + match &self.eol {
                Some(Rewrite::Eol(r)) => r.entries.len() * 4,
                Some(Rewrite::Bulk(b)) => b.bytes(),
                Some(Rewrite::Cursors(c)) => c.bytes(),
                None => 0,
            }
    }
}

/// 保存開始時点のトークン(`History::begin_save` が返し、`finish_save` に渡す)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveMark(usize);

#[derive(Debug)]
pub struct History {
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    /// undo の合計のメモリ量(バイト)
    bytes: usize,
    /// 保存した状態のときの undo の件数。None は、その状態へ戻れない
    saved_at: Option<usize>,
    /// 保存中(バックグラウンド書き出し中)の開始時点での undo 件数。None は未保存中または復元不可
    pending_save: Option<usize>,
    /// 直前の編集に、続けて同じ種類の編集をまとめてよいか
    open: bool,
    /// 操作をまとめて 1 回の元に戻すにしている間(`begin_chain` から `end_chain` まで)の、まとめの番号
    chain: Option<u32>,
    /// 次の `begin_chain` が使うまとめの番号
    next_chain_id: u32,
    limit: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new(UNDO_LIMIT_BYTES)
    }
}

impl History {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            bytes: 0,
            saved_at: Some(0),
            pending_save: None,
            open: false,
            chain: None,
            next_chain_id: 0,
            limit,
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// 1回の操作で記録するバイト数が上限を超えるか(超えるなら、実行前に確認する)
    pub fn exceeds_limit(&self, operation_bytes: usize) -> bool {
        operation_bytes + EDIT_OVERHEAD > self.limit
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// 保存した状態と違うか
    pub fn is_modified(&self) -> bool {
        self.saved_at != Some(self.undo.len())
    }

    /// 今を保存した状態にする
    pub fn mark_saved(&mut self) {
        self.saved_at = Some(self.undo.len());
        // 保存した状態の編集に、続けてまとめない
        self.open = false;
    }

    /// 保存を始める。その時点を覚え、続けて打つ文字をその時点の編集にまとめないよう区切る。
    /// 保存が終わったら `finish_save` で、その時点を保存した状態にする
    pub fn begin_save(&mut self) -> SaveMark {
        self.open = false;
        self.pending_save = Some(self.undo.len());
        SaveMark(self.undo.len())
    }

    /// 保存が終わった。始めた時点の状態に戻れるなら、その時点を保存した状態にして true。
    /// 保存中に履歴を捨てた、やり直しの枝を捨てた、などで戻れなくなっていたら false(変更ありのまま)
    pub fn finish_save(&mut self, mark: SaveMark) -> bool {
        let ok = self.pending_save == Some(mark.0);
        if ok {
            self.saved_at = Some(mark.0);
        }
        self.pending_save = None;
        ok
    }

    /// 保存を中止した、または失敗した
    pub fn abort_save(&mut self) {
        self.pending_save = None;
    }

    /// 続けた編集のまとめを区切る(キャレットの移動、元に戻す、など)
    pub fn break_group(&mut self) {
        self.open = false;
    }

    /// 履歴をすべて捨てる(元に戻せない操作のあと)。今は保存した状態ではない
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.bytes = 0;
        self.saved_at = None;
        self.pending_save = None;
        self.open = false;
    }

    /// これから `end_chain` までの編集を、同じまとめの番号にする(まとめの外では、続けて 1 回で元に戻す・やり直す)。
    /// 続けて打った文字のまとめ(`break_group`)とは別。まとめの先頭は、前の編集にまとめない
    pub fn begin_chain(&mut self) {
        self.chain = Some(self.next_chain_id);
        self.next_chain_id = self.next_chain_id.wrapping_add(1);
        self.open = false;
    }

    /// 操作のまとめを終える。続けて打った文字を、まとめの最後の編集にまとめない
    pub fn end_chain(&mut self) {
        self.chain = None;
        self.open = false;
    }

    /// 操作のまとめの間か
    pub fn in_chain(&self) -> bool {
        self.chain.is_some()
    }

    /// 今のまとめの番号(まとめの外は None)
    pub fn current_chain(&self) -> Option<u32> {
        self.chain
    }

    /// 次に元に戻す(`undo` が真)・やり直すときに当たる記録を、当たる順に返す。
    /// 先頭の記録がまとめた操作の編集で、そのまとめが今のまとめでないなら、同じまとめの番号の記録を続けて含める。
    /// 今のまとめ(実行中)の編集と、まとめの外の編集は 1 件だけ
    pub fn next_chain(&self, undo: bool) -> Vec<&Edit> {
        let mut records = if undo {
            Box::new(self.undo.iter().rev()) as Box<dyn Iterator<Item = &Edit>>
        } else {
            Box::new(self.redo.iter().rev())
        };
        let mut out = Vec::new();
        let Some(first) = records.next() else {
            return out;
        };
        out.push(first);
        if let Some(id) = first.chain.filter(|id| Some(*id) != self.chain) {
            out.extend(records.take_while(|e| e.chain == Some(id)));
        }
        out
    }

    /// 編集を記録する。連続した同種の編集は直前の 1 件へマージする
    pub fn record(&mut self, mut e: Edit) {
        // 操作をまとめている間は、まとめの番号を付ける
        e.chain = self.chain;
        // やり直しの枝は捨てる。保存した状態がその枝にあったら、戻れなくなる
        if !self.redo.is_empty() {
            self.redo.clear();
        }
        if self.saved_at.is_some_and(|s| s > self.undo.len()) {
            self.saved_at = None;
        }
        if self.pending_save.is_some_and(|s| s > self.undo.len()) {
            self.pending_save = None;
        }
        if self.open && self.try_merge(&e) {
            self.open = true;
            return;
        }
        self.bytes += e.bytes();
        self.open = matches!(
            e.kind,
            EditKind::Typing | EditKind::Backspace | EditKind::Delete
        );
        self.undo.push_back(e);
        self.evict();
    }

    /// `e` が置き換えた文字のうち、`top` が入れた文字の中にある分が、入れた文字と同じか
    fn overlaps_inserted(top: &Edit, e: &Edit) -> bool {
        let off = e.pos - top.pos;
        let inside = (top.inserted.len() - off).min(e.removed.len());
        match (top.inserted.get(off..off + inside), e.removed.get(..inside)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    fn try_merge(&mut self, e: &Edit) -> bool {
        // 保存した状態の編集には、まとめない
        if self.saved_at == Some(self.undo.len()) {
            return false;
        }
        let Some(top) = self.undo.back_mut() else {
            return false;
        };
        if top.kind != e.kind || top.chain != e.chain {
            return false;
        }
        let before = top.bytes();
        // まとめた書き換えは、複数カーソルの続けた入力・削除どうしだけをつなげる(ふつうの編集とはつなげない)
        if top.eol.is_some() || e.eol.is_some() {
            let (Some(Rewrite::Cursors(t)), Some(Rewrite::Cursors(n))) = (&mut top.eol, &e.eol)
            else {
                return false;
            };
            if !t.try_append(n, e.kind == EditKind::Backspace) {
                return false;
            }
            top.after = e.after;
            self.bytes = self.bytes - before + top.bytes();
            self.evict();
            return true;
        }
        let merged = match e.kind {
            // 続けて打った文字。上書きモードで置き換えた文字(removed)も、入力といっしょにつなげる
            // (位置が続いていれば、置き換えた元の文字も続いている)
            EditKind::Typing if e.pos == top.pos + top.inserted.len() => {
                top.inserted.push_str(&e.inserted);
                top.removed.push_str(&e.removed);
                true
            }
            // 直前の入力で補った文字(上書きの桁揃え空白)を、続く入力文字が置き換えた場合。
            // 置換対象が直前の挿入文字列と一致する範囲を差し替えてマージする
            // (直前の挿入範囲を超えて置換した分は元の削除文字列に追記する)
            EditKind::Typing
                if e.pos >= top.pos
                    && e.pos < top.pos + top.inserted.len()
                    && Self::overlaps_inserted(top, e) =>
            {
                let off = e.pos - top.pos;
                let inside = (top.inserted.len() - off).min(e.removed.len());
                let post = top.inserted[off + inside..].to_string();
                top.removed.push_str(&e.removed[inside..]);
                top.inserted.truncate(off);
                top.inserted.push_str(&e.inserted);
                top.inserted.push_str(&post);
                true
            }
            EditKind::Backspace
                if top.inserted.is_empty()
                    && e.inserted.is_empty()
                    && e.pos + e.removed.len() == top.pos =>
            {
                top.removed.insert_str(0, &e.removed);
                top.pos = e.pos;
                true
            }
            EditKind::Delete
                if top.inserted.is_empty() && e.inserted.is_empty() && e.pos == top.pos =>
            {
                top.removed.push_str(&e.removed);
                true
            }
            _ => false,
        };
        if merged {
            top.after = e.after;
            self.bytes = self.bytes - before + top.bytes();
            self.evict();
        }
        merged
    }

    /// 上限超過分を古い記録から破棄する(最後の 1 件は残す)
    fn evict(&mut self) {
        while self.bytes > self.limit && self.undo.len() > 1 {
            if let Some(old) = self.undo.pop_front() {
                self.bytes -= old.bytes();
                // 保存した状態が、捨てた分より前なら、戻れなくなる
                self.saved_at = self.saved_at.and_then(|s| s.checked_sub(1));
                self.pending_save = self.pending_save.and_then(|s| s.checked_sub(1));
            }
        }
    }

    /// 次に元に戻す編集(取り出さずに見るだけ)
    pub fn peek_undo(&self) -> Option<&Edit> {
        self.undo.back()
    }

    /// 次にやり直す編集(取り出さずに見るだけ)
    pub fn peek_redo(&self) -> Option<&Edit> {
        self.redo.last()
    }

    /// 元に戻す編集を取り出す(呼び出し側が反対の操作をして、`push_redo` で渡す)
    pub fn pop_undo(&mut self) -> Option<Edit> {
        let e = self.undo.pop_back()?;
        self.bytes -= e.bytes();
        self.open = false;
        Some(e)
    }

    pub fn push_redo(&mut self, e: Edit) {
        self.redo.push(e);
    }

    pub fn pop_redo(&mut self) -> Option<Edit> {
        self.open = false;
        self.redo.pop()
    }

    /// やり直した編集を undo に戻す
    pub fn push_undo(&mut self, e: Edit) {
        self.bytes += e.bytes();
        self.undo.push_back(e);
        self.open = false;
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/history/tests.rs"]
mod tests;
