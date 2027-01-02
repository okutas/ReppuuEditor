//! ブックマーク(論理行マーク)と、編集に伴う追従更新。
//!
//! 昇順の論理行番号(0 始まり)の配列で保持し、マークが無いときはメモリを確保しない。
//! 編集のたびに編集範囲と挿入文字列から行の移動情報(`LineMove`)を求め、各マークに適用する。
//! 一括置換では置換を先頭から順に適用し、本文の改行を順次カウントして行番号を求める(置換ごとに再検索しない)。

use std::ops::Range;

use memchr::memchr_iter;

use crate::buffer::TextBuffer;
use crate::eol::{self, EolMode};

/// 1 回の書き換えが論理行をどう動かすか。行の番号は、書き換える前の(その時点の)ものを使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMove {
    /// 書き換えの始まりの行
    pub first: usize,
    /// 書き換えの終わりの行
    pub last: usize,
    /// 始まりが行頭か
    pub starts_at_head: bool,
    /// 終わりが行頭か
    pub ends_at_head: bool,
    /// 何も消さない(挿入だけ)か
    pub inserts_only: bool,
    /// 増減した行数(挿入文字列の改行数 - 削除される改行数)
    pub delta: isize,
}

impl LineMove {
    /// マーク行 `m` の編集後の行番号。削除等で外れる場合は None
    pub fn moved(&self, m: usize) -> Option<usize> {
        let shifted = || Some(m.saturating_add_signed(self.delta));
        if m < self.first {
            Some(m)
        } else if m == self.first {
            if !self.starts_at_head || (!self.inserts_only && self.first == self.last) {
                Some(m)
            } else if self.inserts_only {
                shifted()
            } else {
                None
            }
        } else if m < self.last {
            None
        } else if m == self.last {
            if self.ends_at_head { shifted() } else { None }
        } else {
            shifted()
        }
    }

    /// どのマークも移動しない編集か
    pub(crate) fn is_noop(&self) -> bool {
        self.delta == 0 && self.first == self.last
    }
}

/// 本文の改行を順次カウントしながらバイト位置の行番号を求める(位置は昇順で渡す)
pub struct LineWalker<'a> {
    buf: &'a TextBuffer,
    /// これまでに求めた位置と、その行
    at: Option<(usize, usize)>,
    /// 直前に参照したチャンク(先頭位置, 文字列)。同一チャンク内では再検索を省く
    chunk: Option<(usize, &'a str)>,
}

impl<'a> LineWalker<'a> {
    pub fn new(buf: &'a TextBuffer) -> Self {
        Self {
            buf,
            at: None,
            chunk: None,
        }
    }

    /// 位置 `pos` を含むチャンク(先頭の位置、文字列)
    fn chunk_of(&mut self, pos: usize) -> Option<(usize, &'a str)> {
        if let Some((cs, t)) = self.chunk
            && pos >= cs
            && pos < cs + t.len()
        {
            return self.chunk;
        }
        let buf = self.buf;
        let ci = buf.chunk_index_at(pos);
        let found = (buf.chunk_start(ci)?, buf.chunk_str(ci)?);
        self.chunk = Some(found);
        self.chunk
    }

    /// 位置 `p` のバイト(本文の終わり以降は None)
    fn byte(&mut self, p: usize) -> Option<u8> {
        let (cs, t) = self.chunk_of(p)?;
        t.as_bytes().get(p - cs).copied()
    }

    /// `pos` の行と、`pos` が行頭か。`pos` は前に渡したもの以降
    /// (前に戻ったときは再検索するため遅くなるだけで、結果は正しい)
    pub fn line(&mut self, pos: usize) -> (usize, bool) {
        let pos = pos.min(self.buf.len_bytes());
        let line = match self.at {
            Some((p, l)) if p <= pos => l + self.count(p, pos),
            _ => self.buf.line_of(pos),
        };
        self.at = Some((pos, line));
        (line, self.at_head(pos))
    }

    /// `a..b` で終わる改行の数(チャンクごとに数える)
    fn count(&mut self, a: usize, b: usize) -> usize {
        let mut pos = a;
        let mut n = 0;
        while pos < b {
            let Some((cs, text)) = self.chunk_of(pos) else {
                break;
            };
            let end = b.min(cs + text.len());
            if end <= pos {
                break;
            }
            n += eols_between(text.as_bytes(), pos - cs, end - cs, self.buf.eol_mode());
            pos = end;
        }
        n
    }

    /// `pos` が行頭か(先頭、または直前が改行の終わり)
    fn at_head(&mut self, pos: usize) -> bool {
        if pos == 0 {
            return true;
        }
        match self.byte(pos - 1) {
            Some(b'\n') => true,
            Some(b'\r') => self.byte(pos) != Some(b'\n'),
            // NEL・LS・PS(指定が `Unicode` のとき)の直後も行頭
            Some(_) if self.buf.eol_mode() == EolMode::Unicode => self.buf.eol_len_before(pos) > 0,
            _ => false,
        }
    }
}

/// `full[a..b]` の中で終わる改行の数(CRLF は 1 つ。`b` が CRLF の途中ならその改行は数えない。
/// `mode` が `Unicode` なら、NEL・LS・PS も数える)
fn eols_between(full: &[u8], a: usize, b: usize, mode: EolMode) -> usize {
    let seg = &full[a..b];
    let mut n = memchr_iter(b'\n', seg).count();
    for p in memchr_iter(b'\r', seg) {
        if full.get(a + p + 1) != Some(&b'\n') {
            n += 1;
        }
    }
    if mode == EolMode::Unicode {
        let (nel, ls, ps) = eol::count_unicode(seg);
        n += nel + ls + ps;
    }
    n
}

/// 昇順の論理行の並び
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmarks {
    lines: Vec<usize>,
}

impl Bookmarks {
    pub fn new() -> Self {
        Self::default()
    }

    /// 昇順の行の並びから作る(順序が乱れていても整える)
    pub fn from_lines(mut lines: Vec<usize>) -> Self {
        lines.sort_unstable();
        lines.dedup();
        Self { lines }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// 昇順の行の並び(描画が二分探索で引く)
    pub fn as_slice(&self) -> &[usize] {
        &self.lines
    }

    pub fn contains(&self, line: usize) -> bool {
        self.lines.binary_search(&line).is_ok()
    }

    /// マークを設定する。すでに存在すれば何もしない
    pub fn set(&mut self, line: usize) {
        if let Err(i) = self.lines.binary_search(&line) {
            self.lines.insert(i, line);
        }
    }

    /// マークを切り替える。設定したら true
    pub fn toggle(&mut self, line: usize) -> bool {
        match self.lines.binary_search(&line) {
            Ok(i) => {
                self.lines.remove(i);
                false
            }
            Err(i) => {
                self.lines.insert(i, line);
                true
            }
        }
    }

    pub fn clear(&mut self) {
        self.lines = Vec::new();
    }

    /// `line` より後ろで最も近いマーク行
    pub fn next_after(&self, line: usize) -> Option<usize> {
        let i = self.lines.partition_point(|&m| m <= line);
        self.lines.get(i).copied()
    }

    /// `line` より前で最も近いマーク行
    pub fn prev_before(&self, line: usize) -> Option<usize> {
        let i = self.lines.partition_point(|&m| m < line);
        i.checked_sub(1).map(|i| self.lines[i])
    }

    pub fn first(&self) -> Option<usize> {
        self.lines.first().copied()
    }

    pub fn last(&self) -> Option<usize> {
        self.lines.last().copied()
    }

    /// 行数が `lines` になった際、末尾行以降のマークを破棄する
    pub fn truncate_lines(&mut self, lines: usize) {
        let i = self.lines.partition_point(|&m| m < lines);
        self.lines.truncate(i);
    }

    /// `other` のマークを追加する(重複は除く)
    pub fn union(&mut self, other: &Bookmarks) {
        if other.lines.is_empty() {
            return;
        }
        if self.lines.is_empty() {
            self.lines.clone_from(&other.lines);
            return;
        }
        let mut out = Vec::with_capacity(self.lines.len() + other.lines.len());
        let (mut a, mut b) = (self.lines.iter().peekable(), other.lines.iter().peekable());
        while let (Some(&&x), Some(&&y)) = (a.peek(), b.peek()) {
            let v = x.min(y);
            if x == v {
                a.next();
            }
            if y == v {
                b.next();
            }
            out.push(v);
        }
        out.extend(a.chain(b));
        self.lines = out;
    }

    /// 置換リスト(`buf` 内の範囲 → 挿入文字列。位置昇順・非重複)を先頭から順に適用する。
    /// `buf` は書き換える前の本文
    pub fn apply_pieces<'a>(
        &mut self,
        buf: &TextBuffer,
        pieces: impl IntoIterator<Item = (Range<usize>, &'a str)>,
    ) {
        if self.lines.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.lines.len());
        let mut cursor = Sweep::new(&self.lines);
        let mut changed = false;
        for raw in PieceMoves::new(buf, pieces) {
            let mv = raw.line_move(cursor.shift);
            if mv.is_noop() {
                continue;
            }
            changed = true;
            cursor.apply(&mut out, &mv);
        }
        if changed {
            cursor.finish(&mut out);
            self.lines = out;
        }
    }
}

/// 置換 1 つが論理行をどう動かすか。行の番号は、書き換える前の本文のもの
/// (前の置換による行移動は含まない。`line_move` で累積移動量を加算して `LineMove` に変換する)
#[derive(Clone, Copy, Debug)]
pub(crate) struct PieceMove {
    pub first: usize,
    pub last: usize,
    pub starts_at_head: bool,
    pub ends_at_head: bool,
    pub inserts_only: bool,
    /// 入れる文字列の改行の数
    pub inserted_eols: usize,
}

impl PieceMove {
    /// 前の置換の累積移動量 `shift` を加算した、現在の行番号での移動情報
    pub(crate) fn line_move(&self, shift: isize) -> LineMove {
        LineMove {
            first: self.first.saturating_add_signed(shift),
            last: self.last.saturating_add_signed(shift),
            starts_at_head: self.starts_at_head,
            ends_at_head: self.ends_at_head,
            inserts_only: self.inserts_only,
            delta: self.inserted_eols as isize - (self.last - self.first) as isize,
        }
    }
}

/// 置換リスト(位置昇順・非重複)を先頭から順に `PieceMove` へ変換する。
/// 改行を順次カウントして行番号を求める(置換ごとに再検索しない)
pub(crate) struct PieceMoves<'a, I> {
    buf: &'a TextBuffer,
    walker: LineWalker<'a>,
    pieces: I,
    /// 前の置換の終わり(書き換える前の本文での位置)と、そこが書き換えたあとの本文で行頭か
    prev_end: Option<(usize, bool)>,
}

impl<'a, 'p, I> PieceMoves<'a, I>
where
    I: Iterator<Item = (Range<usize>, &'p str)>,
{
    pub(crate) fn new(buf: &'a TextBuffer, pieces: impl IntoIterator<IntoIter = I>) -> Self {
        Self {
            buf,
            walker: LineWalker::new(buf),
            pieces: pieces.into_iter(),
            prev_end: None,
        }
    }
}

impl<'p, I> Iterator for PieceMoves<'_, I>
where
    I: Iterator<Item = (Range<usize>, &'p str)>,
{
    type Item = PieceMove;

    fn next(&mut self) -> Option<PieceMove> {
        let (range, text) = self.pieces.next()?;
        let (first, head_before) = self.walker.line(range.start);
        let (last, ends_at_head) = self.walker.line(range.end);
        // 前の置換と隣り合うときは、始まりの直前は前の置換で入れた文字列なので、行頭かはそれで決める
        let starts_at_head = match self.prev_end {
            Some((end, head)) if end == range.start => head,
            _ => head_before,
        };
        // この置換のあとの本文で、終わりの位置が行頭か
        let mode = self.buf.eol_mode();
        let tb = text.as_bytes();
        let head_after = match tb.last() {
            None => starts_at_head,
            Some(b'\r') => self.buf.byte_at(range.end) != Some(b'\n'),
            // LF、NEL・LS・PS(指定が `Unicode` のとき)で終わるなら、行頭
            Some(_) => eol::eol_len_before_with(tb, tb.len(), mode) > 0,
        };
        self.prev_end = Some((range.end, head_after));
        Some(PieceMove {
            first,
            last,
            starts_at_head,
            ends_at_head,
            inserts_only: range.is_empty(),
            inserted_eols: eol::tally_with(tb, mode).total(),
        })
    }
}

/// マーク配列を先頭から一度だけ走査し、行移動を順次適用する。
/// 未処理のマークは累積移動量(`shift`)で遅延反映する(最後にまとめて適用)
struct Sweep<'a> {
    old: &'a [usize],
    next: usize,
    /// ここまでの動きの合計
    shift: isize,
}

impl<'a> Sweep<'a> {
    fn new(old: &'a [usize]) -> Self {
        Self {
            old,
            next: 0,
            shift: 0,
        }
    }

    /// 書き換える前の行 `line` の、ここまでの動きを足した番号
    fn current(&self, line: usize) -> usize {
        line.saturating_add_signed(self.shift)
    }

    /// 1 回の移動(現在の行番号基準)を適用し、確定したマークを `out` に追加する
    fn apply(&mut self, out: &mut Vec<usize>, mv: &LineMove) {
        // 前の移動で `mv.first` に到達したマークは、今回の移動でも再判定する
        let pending = (out.last() == Some(&mv.first)).then(|| out.pop()).flatten();
        // `mv.first` より前の印は、動かさず(前の動きの分だけずらして)出す
        let rest = &self.old[self.next..];
        let n = rest.partition_point(|&m| self.current(m) < mv.first);
        out.extend(rest[..n].iter().map(|&m| self.current(m)));
        self.next += n;
        if let Some(m) = pending {
            push_line(out, mv.moved(m));
        }
        while let Some(&m) = self.old.get(self.next) {
            let cur = self.current(m);
            if cur > mv.last {
                break;
            }
            push_line(out, mv.moved(cur));
            self.next += 1;
        }
        self.shift += mv.delta;
    }

    /// 残りの印を、動きの合計だけずらして出す
    fn finish(&mut self, out: &mut Vec<usize>) {
        out.extend(self.old[self.next..].iter().map(|&m| self.current(m)));
        self.next = self.old.len();
    }
}

/// 昇順かつ重複なしで追加する
fn push_line(out: &mut Vec<usize>, line: Option<usize>) {
    if let Some(l) = line
        && out.last() != Some(&l)
    {
        out.push(l);
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/bookmarks/tests.rs"]
mod tests;
