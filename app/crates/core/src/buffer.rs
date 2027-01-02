//! 本文: UTF-8 のチャンクの列。
//!
//! - 位置は本文の先頭からのバイト位置
//! - 改行は CRLF・LF・CR の3つ(CRLF は1つの改行)。作るときの指定が `Unicode` なら、NEL・LS・PS も改行になる
//!   (指定は作ったあとに変えられない)。チャンクは CR と LF の間で分けない
//! - 行番号⇔位置は、チャンクの累計で見当をつけ、チャンクの中を memchr で探す(全行分の表は持たない)
//! - チャンクは `Arc` で共有する。書き換えるときだけ複製するので、`clone` はスナップショットになる

use std::ops::Range;
use std::sync::Arc;

use memchr::memchr_iter;

use crate::chunk::{CHUNK_MAX, CHUNK_MIN, CHUNK_SPLIT, Chunk, split_text, split_text_with};
use crate::eol::{self, EolCounts, EolKind, EolMode, Tally};
use crate::segments::{LongIndex, LongLine, SegmentConfig};
use crate::wrap::LongWrap;

/// `replaced` が超長い行の区間について変更行のみ更新する(全体を再構築しない)置換件数の上限。
/// 置換 1 件の適用は本文長によらず軽量(チャンク表の再構築はチャンク数に比例)なため、少数の置換(行操作・Undo)に使う
const INCREMENTAL_PIECES: usize = 16;
/// 同じく影響する行(置換前の行と挿入文字列の改行)の総数上限。影響行ごとに行頭・行末を引くため、
/// 1 行あたり数 µs(空行ばかりのチャンクでは数十 µs)かかる。全体再構築(100MB で約 16 ms)より十分小さく保つ
const INCREMENTAL_LINES: usize = 64;
/// 同じく、入れる文字列の大きさの上限(バイト)
const INCREMENTAL_BYTES: usize = 1 << 20;

/// チャンクの中の位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    chunk: usize,
    off: usize,
}

/// 1行分の取り出し結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// 行番号(0から)
    pub number: usize,
    /// 行の先頭のバイト位置
    pub start: usize,
    /// 改行(CRLF、LF、CR)を除いた内容。長い行は `max_bytes` までで切る
    pub text: String,
    /// 内容を `max_bytes` で切ったか
    pub truncated: bool,
    /// 区間に分けた長い行(`text` は空。見える桁の文字列は `LongLine::window` で取る)
    pub long: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TextBuffer {
    chunks: Vec<Arc<Chunk>>,
    /// 各チャンクの先頭のバイト位置
    starts: Vec<usize>,
    /// 各チャンクの末尾までの改行の数の累計(CRLF は1つ)
    eol_end: Vec<usize>,
    /// 文書全体の改行の数(種類ごと。チャンクの数の合計で、編集のたびに更新する)
    eols: Tally,
    /// 改行の数え方。作るときに決め、変えない。このバッファーのチャンクはすべてこの指定で数える
    mode: EolMode,
    /// 超長い行の区間の情報(`segments.rs`)
    pub(crate) long: LongIndex,
}

/// チャンクの改行のうち、`kind` の数
fn tally_of(t: &Tally, kind: EolKind) -> usize {
    match kind {
        EolKind::Crlf => t.crlf,
        EolKind::Lf => t.lf,
        EolKind::Cr => t.cr,
        EolKind::Nel => t.nel,
        EolKind::Ls => t.ls,
        EolKind::Ps => t.ps,
    }
}

/// Undo 記録に含める改行種別コードの下位ビット数
const EOL_CODE_BITS: u32 = 2;
/// その下位ビットのマスク
const EOL_CODE_MASK: u32 = (1 << EOL_CODE_BITS) - 1;
/// 下位ビットがこの値なら、種別コードは次の 1 要素に格納される
/// (下位ビットに収まらない種別用。0・1・2 は従来どおり下位ビットに格納する)
const EOL_CODE_ESCAPE: u32 = EOL_CODE_MASK;

/// Undo 記録に含める改行種別コード
fn eol_code(k: EolKind) -> u32 {
    match k {
        EolKind::Crlf => 0,
        EolKind::Lf => 1,
        EolKind::Cr => 2,
        EolKind::Nel => 3,
        EolKind::Ls => 4,
        EolKind::Ps => 5,
    }
}

fn eol_from_code(c: u32) -> EolKind {
    match c {
        0 => EolKind::Crlf,
        1 => EolKind::Lf,
        2 => EolKind::Cr,
        3 => EolKind::Nel,
        4 => EolKind::Ls,
        _ => EolKind::Ps,
    }
}

/// Undo 記録に改行 1 つ分(前の改行からの間隔と元の種別)を追加する。
/// 種別コードが下位ビットに収まらない場合は、下位ビットを `EOL_CODE_ESCAPE` にして次の要素に格納する
fn push_eol_record(record: &mut Vec<u32>, gap: u32, kind: EolKind) {
    let code = eol_code(kind);
    if code < EOL_CODE_ESCAPE {
        record.push((gap << EOL_CODE_BITS) | code);
    } else {
        record.push((gap << EOL_CODE_BITS) | EOL_CODE_ESCAPE);
        record.push(code);
    }
}

/// チャンクの中の最初の改行(内容の長さ, 改行のバイトの長さ)。
/// NEL・LS・PS が 1 つでもあるチャンクだけ、チャンクの指定で探す(無いチャンクは CR・LF だけを探す)
fn find_eol_in(c: &Chunk, b: &[u8]) -> Option<(usize, usize)> {
    if c.eols.has_unicode() {
        eol::find_eol_with(b, c.mode)
    } else {
        eol::find_eol(b)
    }
}

/// チャンクの中の `b` の先頭にある改行の種類(`find_eol_in` と同じ決まり)
fn kind_at_in(c: &Chunk, b: &[u8]) -> Option<EolKind> {
    if c.eols.has_unicode() {
        eol::kind_at_with(b, c.mode)
    } else {
        eol::kind_at(b)
    }
}

fn floor_char_boundary(s: &str, mut at: usize) -> usize {
    at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl TextBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 改行の数え方を決めて、空のバッファーを作る
    pub fn new_with(mode: EolMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// 改行の数え方(作るときに決めた指定)
    pub fn eol_mode(&self) -> EolMode {
        self.mode
    }

    /// チャンクの列から作る(空のチャンクは捨てる)
    pub fn from_chunks(chunks: impl IntoIterator<Item = Chunk>) -> Self {
        Self::from_chunks_with(chunks, EolMode::Ascii)
    }

    /// 指定付き `from_chunks`。指定と異なる数え方のチャンクは再カウントして追加する
    pub fn from_chunks_with(chunks: impl IntoIterator<Item = Chunk>, mode: EolMode) -> Self {
        let mut b = Self::new_with(mode);
        for c in chunks {
            b.push_chunk(Arc::new(c));
        }
        b
    }

    /// 文字列から作る(小さな文書用)
    pub fn from_text(text: &str) -> Self {
        Self::from_chunks(split_text(text, CHUNK_SPLIT))
    }

    /// 末尾にチャンクを追加する(読み込み用。統合・分割は行わない)。
    /// 前のチャンクが CR で終わり、このチャンクが LF で始まることはない(CRLF を分割しない)。
    /// チャンクの数え方がこのバッファーの指定と異なる場合は再カウントしてから追加する
    pub fn push_chunk(&mut self, mut chunk: Arc<Chunk>) {
        if chunk.is_empty() {
            return;
        }
        if chunk.mode != self.mode {
            let c = Arc::make_mut(&mut chunk);
            c.mode = self.mode;
            c.recount();
        }
        let (start, eols_before) = self.end_totals();
        self.starts.push(start);
        self.eol_end.push(eols_before + chunk.eols.total());
        self.eols.add(chunk.eols);
        self.chunks.push(chunk);
    }

    fn end_totals(&self) -> (usize, usize) {
        match (self.starts.last(), self.eol_end.last(), self.chunks.last()) {
            (Some(&s), Some(&l), Some(c)) => (s + c.len(), l),
            _ => (0, 0),
        }
    }

    pub fn len_bytes(&self) -> usize {
        self.end_totals().0
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// 行数(改行の数 + 1。末尾が改行なら最後に空の行がある)
    pub fn len_lines(&self) -> usize {
        self.end_totals().1 + 1
    }

    /// 文書全体の改行の数(種類ごと)。チャンクの数の合計なので、いつでも軽く出せる(編集の後も正しい)
    pub fn eol_counts(&self) -> EolCounts {
        self.eols.counts()
    }

    /// 本文の最初の改行の種類。改行が無ければ None
    pub fn first_eol(&self) -> Option<EolKind> {
        let ci = self.eol_end.partition_point(|&e| e < 1);
        let c = self.chunks.get(ci)?;
        let b = c.text.as_bytes();
        let (p, _) = find_eol_in(c, b)?;
        kind_at_in(c, &b[p..])
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Arc<Chunk>> {
        self.chunks.iter()
    }

    /// 位置 `pos` を含むチャンクの番号(境目ならあとのチャンク。末尾なら最後のチャンク)。検索がチャンクを直接たどるために使う
    pub fn chunk_index_at(&self, pos: usize) -> usize {
        self.chunk_at(pos)
    }

    /// チャンク `ci` の先頭のバイト位置。番号が範囲外なら None
    pub fn chunk_start(&self, ci: usize) -> Option<usize> {
        self.starts.get(ci).copied()
    }

    /// チャンク `ci` の文字列。番号が範囲外なら None
    pub fn chunk_str(&self, ci: usize) -> Option<&str> {
        self.chunks.get(ci).map(|c| c.as_str())
    }

    /// チャンク `ci` の手前までの改行の数
    fn eols_before_chunk(&self, ci: usize) -> usize {
        if ci == 0 { 0 } else { self.eol_end[ci - 1] }
    }

    /// 位置 `pos` を含むチャンク(境目ならあとのチャンク。末尾なら最後のチャンク)
    fn chunk_at(&self, pos: usize) -> usize {
        self.starts.partition_point(|&s| s <= pos).saturating_sub(1)
    }

    // ---- 行 ----

    /// 行 `line` の先頭のバイト位置。行数を超えたら末尾の行の先頭
    pub fn line_start(&self, line: usize) -> usize {
        let line = line.min(self.len_lines() - 1);
        if line == 0 {
            return 0;
        }
        // line 番目の改行を含むチャンク
        let ci = self.eol_end.partition_point(|&e| e < line);
        let k = line - self.eols_before_chunk(ci);
        let c = &self.chunks[ci];
        let t = c.text.as_bytes();
        let p = if c.eols.has_unicode() {
            // NEL・LS・PS があるチャンクだけ、指定つきの探し方を通る
            eol::eol_ends_with(t, c.mode).nth(k - 1)
        } else if c.eols.cr == 0 {
            // CR だけの改行が無いチャンクは、改行の終わりは LF の次(CRLF も LF で終わる)。LF だけを探せば速い
            memchr_iter(b'\n', t).nth(k - 1).map(|p| p + 1)
        } else {
            eol::eol_ends(t).nth(k - 1)
        };
        self.starts[ci] + p.expect("改行の数と一致する")
    }

    /// バイト位置 `pos` を含む行(0から)。CRLF の途中(CR と LF の間)なら、その CRLF で終わる行
    pub fn line_of(&self, pos: usize) -> usize {
        if self.chunks.is_empty() {
            return 0;
        }
        let pos = pos.min(self.len_bytes());
        let ci = self.chunk_at(pos);
        let off = pos - self.starts[ci];
        let c = &self.chunks[ci];
        let n = if c.eols.has_unicode() {
            // NEL・LS・PS があるチャンクだけ、指定つきの数え方を通る
            eol::eols_before_with(c.text.as_bytes(), off, c.mode)
        } else if c.eols.cr == 0 {
            // CR だけの改行が無いチャンクは、LF 数がそのまま改行数(CRLF の途中の CR は、LF が範囲外なので数えない)
            memchr_iter(b'\n', &c.text.as_bytes()[..off]).count()
        } else {
            eol::eols_before(c.text.as_bytes(), off)
        };
        self.eols_before_chunk(ci) + n
    }

    fn cursor_at(&self, pos: usize) -> Cursor {
        if self.chunks.is_empty() {
            return Cursor { chunk: 0, off: 0 };
        }
        let ci = self.chunk_at(pos);
        Cursor {
            chunk: ci,
            off: pos - self.starts[ci],
        }
    }

    /// 位置 `pos` から始まる改行の種類。改行で始まっていなければ None
    /// (NEL・LS・PS は、本文の指定が `Unicode` のときだけ。改行は 1 つのチャンクの中に収まる)
    pub fn eol_kind_at(&self, pos: usize) -> Option<EolKind> {
        if pos >= self.len_bytes() {
            return None;
        }
        let ci = self.chunk_at(pos);
        eol::kind_at_with(
            &self.chunks[ci].text.as_bytes()[pos - self.starts[ci]..],
            self.mode,
        )
    }

    /// 位置 `pos` から始まる改行のバイト数(CRLF は2、LF と CR は1、NEL は2、LS・PS は3)。
    /// 改行で始まっていなければ 0
    pub fn eol_len_at(&self, pos: usize) -> usize {
        if self.eols.has_unicode() {
            // NEL・LS・PS がある本文だけ、指定つきの見方を通る(改行は1つのチャンクの中に収まる)
            if pos >= self.len_bytes() {
                return 0;
            }
            let ci = self.chunk_at(pos);
            return eol::eol_len_at_with(
                self.chunks[ci].text.as_bytes(),
                pos - self.starts[ci],
                self.mode,
            );
        }
        match self.byte_at(pos) {
            Some(b'\r') if self.byte_at(pos + 1) == Some(b'\n') => 2,
            Some(b'\n' | b'\r') => 1,
            _ => 0,
        }
    }

    /// 位置 `pos` の直前で終わる改行のバイト数(CRLF は2、LF と CR は1、NEL は2、LS・PS は3)。
    /// 改行で終わっていなければ 0。CR は、直後が LF かどうかを見ずに1とする
    pub fn eol_len_before(&self, pos: usize) -> usize {
        let pos = pos.min(self.len_bytes());
        if pos == 0 {
            return 0;
        }
        let ci = self.chunk_at(pos - 1);
        eol::eol_len_before_with(
            self.chunks[ci].text.as_bytes(),
            pos - self.starts[ci],
            self.mode,
        )
    }

    /// 1行を読んで、次の行の先頭を返す。内容は `max_bytes` までで切る
    fn scan_line(&self, mut c: Cursor, max_bytes: usize) -> (String, bool, Cursor) {
        let mut out = String::new();
        let mut truncated = false;
        let push = |s: &str, out: &mut String, truncated: &mut bool| {
            let room = max_bytes.saturating_sub(out.len());
            if s.len() <= room {
                out.push_str(s);
            } else {
                out.push_str(&s[..floor_char_boundary(s, room)]);
                *truncated = true;
            }
        };
        while c.chunk < self.chunks.len() {
            let t = self.chunks[c.chunk].text.as_str();
            let rest = &t.as_bytes()[c.off..];
            if let Some((p, n)) = find_eol_in(&self.chunks[c.chunk], rest) {
                push(&t[c.off..c.off + p], &mut out, &mut truncated);
                c.off += p + n;
                if c.off >= t.len() {
                    c = Cursor {
                        chunk: c.chunk + 1,
                        off: 0,
                    };
                }
                return (out, truncated, c);
            }
            push(&t[c.off..], &mut out, &mut truncated);
            c = Cursor {
                chunk: c.chunk + 1,
                off: 0,
            };
        }
        // 改行の無い最後の行
        (out, truncated, c)
    }

    /// 行 `first` から最大 `count` 行を読む。行ごとに内容を `max_bytes` までで切る。
    /// 区間に分けた長い行は、内容を読まない(`text` は空、`long` が true)。
    /// 1回の検索のあとは前から順に読むので、表示範囲の行数に比例する時間で済む
    pub fn lines_from(&self, first: usize, count: usize, max_bytes: usize) -> Vec<Line> {
        let total = self.len_lines();
        if first >= total {
            return Vec::new();
        }
        let start = self.line_start(first);
        let mut cursor = self.cursor_at(start);
        let mut pos = start;
        let mut lines = Vec::with_capacity(count.min(total - first));
        for number in first..(first + count).min(total) {
            if let Some(l) = self.long.find(pos) {
                lines.push(Line {
                    number,
                    start: pos,
                    text: String::new(),
                    truncated: true,
                    long: true,
                });
                // 次の行の先頭: 行の終わりの次(改行の分を飛ばす)
                let end = pos + l.len();
                pos = (end + self.eol_len_at(end)).min(self.len_bytes());
                cursor = if pos >= self.len_bytes() {
                    Cursor {
                        chunk: self.chunks.len(),
                        off: 0,
                    }
                } else {
                    self.cursor_at(pos)
                };
                continue;
            }
            let (text, truncated, next) = self.scan_line(cursor, max_bytes);
            lines.push(Line {
                number,
                start: pos,
                text,
                truncated,
                long: false,
            });
            // 次の行の先頭のバイト位置
            pos = if next.chunk >= self.chunks.len() {
                self.len_bytes()
            } else {
                self.starts[next.chunk] + next.off
            };
            cursor = next;
        }
        lines
    }

    // ---- 超長い行の区間(segments.rs) ----

    /// 超長い行の区間に分ける設定を変えて、本文全体から作り直す(`None` なら使わない)。
    /// 本文の長さに比例した時間がかかるので、本文が空のうちか、フォントを変えたときだけ呼ぶ
    pub fn set_segments(&mut self, cfg: Option<SegmentConfig>) {
        let mut long = std::mem::take(&mut self.long);
        long.rebuild(self, cfg);
        self.long = long;
    }

    /// 行頭が `start` の、区間に分けた長い行
    pub fn long_line(&self, start: usize) -> Option<&LongLine> {
        self.long.find(start)
    }

    pub fn long_index(&self) -> &LongIndex {
        &self.long
    }

    /// 長い行の折り返しの情報を入れる(`serial` が合うときだけ。折り返しの層が、数えた結果を残すため)
    pub fn set_long_wrap(&mut self, start: usize, serial: u64, wrap: Arc<LongWrap>) -> bool {
        self.long.set_wrap(start, serial, wrap)
    }

    /// 読み込みのスレッドが作った長い行の区間を足す
    pub fn push_long_lines(&mut self, lines: Vec<LongLine>) {
        self.long.push_lines(lines);
    }

    /// 行の内容(改行を除く)。`max_bytes` までで切る
    pub fn line_text(&self, line: usize, max_bytes: usize) -> String {
        self.lines_from(line, 1, max_bytes)
            .pop()
            .map(|l| l.text)
            .unwrap_or_default()
    }

    /// 範囲の文字列
    pub fn slice(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.len_bytes());
        let mut out = String::with_capacity(end.saturating_sub(range.start));
        if range.start >= end {
            return out;
        }
        let mut ci = self.chunk_at(range.start);
        while ci < self.chunks.len() && self.starts[ci] < end {
            let s = self.starts[ci];
            let t = self.chunks[ci].text.as_str();
            let a = range.start.max(s) - s;
            let b = end.min(s + t.len()) - s;
            out.push_str(&t[a..b]);
            ci += 1;
        }
        out
    }

    /// 全体を1つの文字列にする
    pub fn to_string_all(&self) -> String {
        self.chunks.iter().map(|c| c.text.as_str()).collect()
    }

    /// 位置 `pos` のバイト。範囲外は None
    pub fn byte_at(&self, pos: usize) -> Option<u8> {
        if pos >= self.len_bytes() {
            return None;
        }
        let ci = self.chunk_at(pos);
        self.chunks[ci]
            .text
            .as_bytes()
            .get(pos - self.starts[ci])
            .copied()
    }

    /// `pos` 以上で、文字の境目になる最小の位置(UTF-8 の続きのバイトを飛ばす)
    pub fn align_up(&self, mut pos: usize) -> usize {
        while self.byte_at(pos).is_some_and(|b| b & 0xC0 == 0x80) {
            pos += 1;
        }
        pos.min(self.len_bytes())
    }

    /// `pos` 以下で、文字の境目になる最大の位置
    pub fn align_down(&self, mut pos: usize) -> usize {
        pos = pos.min(self.len_bytes());
        while pos > 0 && self.byte_at(pos).is_some_and(|b| b & 0xC0 == 0x80) {
            pos -= 1;
        }
        pos
    }

    /// `pos` が CRLF の途中(CR と LF の間)なら、LF の後ろへ進めた位置。キャレットを置けない所を避ける
    pub fn skip_crlf_middle(&self, pos: usize) -> usize {
        if pos > 0 && self.byte_at(pos) == Some(b'\n') && self.byte_at(pos - 1) == Some(b'\r') {
            pos + 1
        } else {
            pos
        }
    }

    /// 行 `line` の内容の終わり(改行の手前)の位置。最後の行は本文の終わり
    pub fn line_end(&self, line: usize) -> usize {
        if line + 1 >= self.len_lines() {
            return self.len_bytes();
        }
        let next = self.line_start(line + 1);
        if self.eols.has_unicode() {
            // NEL・LS・PS がある本文は、直前の改行のバイト数で戻る(NEL は 2、LS・PS は 3)
            return next - self.eol_len_before(next);
        }
        // 直前は改行の終わり。LF の前が CR なら CRLF
        if next >= 2
            && self.byte_at(next - 1) == Some(b'\n')
            && self.byte_at(next - 2) == Some(b'\r')
        {
            next - 2
        } else {
            next - 1
        }
    }

    // ---- 改行をそろえる ----

    /// すべての改行を `to` にする(指定と違う改行だけを書き換える。改行の無い最後の行は変えない)。
    /// 行の数は変わらない。`record` があれば、書き換えた改行の元の種別を `EolRewrite::entries` 形式で追記する
    /// (改行の通し番号の間隔と元の種類。`restore_eols` で戻せる)。
    /// `positions`(書き換え前の位置)は、書き換え後の位置に直す。書き換えた改行が1つでもあれば true。
    /// 改行の数が 2^30 以上のときは記録しない(呼び出し側が避ける)
    pub fn convert_eols(
        &mut self,
        to: EolKind,
        mut record: Option<&mut Vec<u32>>,
        positions: &mut [usize],
    ) -> bool {
        let record_ok = self.eols.total() < (1 << 30);
        let mut last_end = 0usize;
        let mut changed = false;
        self.rewrite_eols(
            positions,
            |_, t| t.total() == tally_of(t, to),
            |k, cur| {
                if cur != to {
                    changed = true;
                    if record_ok && let Some(r) = record.as_deref_mut() {
                        push_eol_record(r, (k - last_end) as u32, cur);
                        last_end = k + 1;
                    }
                }
                to
            },
        );
        changed
    }

    /// `convert_eols` で書き換えた改行を、記録(`entries`)どおり元の種類に戻す。
    /// `positions`(書き換え後の位置)は、戻した後の位置に直す
    pub fn restore_eols(&mut self, entries: &[u32], positions: &mut [usize]) {
        // 記録を、改行の通し番号と元の種類にする
        let mut ords: Vec<(usize, EolKind)> = Vec::with_capacity(entries.len());
        let mut next = 0usize;
        let mut it = entries.iter();
        while let Some(&e) = it.next() {
            let k = next + (e >> EOL_CODE_BITS) as usize;
            let code = if e & EOL_CODE_MASK == EOL_CODE_ESCAPE {
                // 種類の番号が次の値に入っている(足りなければ、壊れた記録なので読むのをやめる)
                let Some(&code) = it.next() else { break };
                code
            } else {
                e & EOL_CODE_MASK
            };
            ords.push((k, eol_from_code(code)));
            next = k + 1;
        }
        let i = std::cell::Cell::new(0usize);
        self.rewrite_eols(
            positions,
            |ord0, t| {
                ords.get(i.get())
                    .is_none_or(|&(k, _)| k >= ord0 + t.total())
            },
            |k, cur| match ords.get(i.get()) {
                Some(&(o, kind)) if o == k => {
                    i.set(i.get() + 1);
                    kind
                }
                _ => cur,
            },
        );
    }

    /// 改行を1つずつ `decide(通し番号, 現在の種別)` で変換する本体。チャンクごとに `skip(先頭改行の通し番号, 改行数)`
    /// が true ならスキップする。変更があったチャンクのみ再構築し、上限を超えたら分割する。
    /// 索引と超長い行の区間は最後に再構築する
    fn rewrite_eols(
        &mut self,
        positions: &mut [usize],
        mut skip: impl FnMut(usize, &Tally) -> bool,
        mut decide: impl FnMut(usize, EolKind) -> EolKind,
    ) {
        let n = self.chunks.len();
        let mut new_chunks: Vec<Arc<Chunk>> = Vec::with_capacity(n);
        // 位置は小さい順に 1 度だけ歩く(`order` は位置の小さい順の番号。`next` は、まだ直していない一番前)。
        // 改行ごとに位置のすべてを見て回らないので、位置が多くても改行の数に比例する時間で済む
        let mut order: Vec<usize> = (0..positions.len()).collect();
        order.sort_by_key(|&i| positions[i]);
        let mut next = 0usize;
        let (mut ordinal, mut old_start) = (0usize, 0usize);
        // 前のチャンクまでの長さの変化
        let mut delta = 0isize;
        let mut any = false;
        for (ci, c) in self.chunks.iter().enumerate() {
            let len = c.len();
            let last = ci + 1 == n;
            let ord0 = ordinal;
            ordinal += c.eols.total();
            // 前のチャンクまでの位置は直し終えているので、このチャンクの位置は「最後のチャンクか、終わりより前」
            let in_chunk = |p: usize| p < old_start + len || last;
            if skip(ord0, &c.eols) {
                while next < order.len() && in_chunk(positions[order[next]]) {
                    let p = &mut positions[order[next]];
                    *p = p.saturating_add_signed(delta);
                    next += 1;
                }
                new_chunks.push(c.clone());
                old_start += len;
                continue;
            }
            let t = c.text.as_str();
            let b = t.as_bytes();
            let mut out = String::with_capacity(len + len / 32 + 8);
            let (mut at, mut local, mut k) = (0usize, 0isize, ord0);
            let mut changed = false;
            while let Some((p, m)) = find_eol_in(c, &b[at..]) {
                let (s, e) = (at + p, at + p + m);
                // この改行の終わりより前の位置は、ここまでの変化で決まる
                while next < order.len() && positions[order[next]] < old_start + e {
                    let pos = &mut positions[order[next]];
                    *pos = pos.saturating_add_signed(delta + local);
                    next += 1;
                }
                let cur = kind_at_in(c, &b[s..]).unwrap_or(EolKind::Lf);
                let target = decide(k, cur);
                k += 1;
                out.push_str(&t[at..s]);
                out.push_str(target.as_str());
                local += target.as_str().len() as isize - m as isize;
                changed |= target != cur;
                at = e;
            }
            out.push_str(&t[at..]);
            while next < order.len() && in_chunk(positions[order[next]]) {
                let pos = &mut positions[order[next]];
                *pos = pos.saturating_add_signed(delta + local);
                next += 1;
            }
            delta += local;
            if changed {
                any = true;
                if out.len() > CHUNK_MAX {
                    new_chunks.extend(
                        split_text_with(&out, CHUNK_SPLIT, self.mode)
                            .into_iter()
                            .map(Arc::new),
                    );
                } else {
                    new_chunks.push(Arc::new(Chunk::new_with(out, self.mode)));
                }
            } else {
                new_chunks.push(c.clone());
            }
            old_start += len;
        }
        // 範囲の外の位置は、末尾へ
        let end = old_start.saturating_add_signed(delta);
        for &i in &order[next..] {
            positions[i] = end;
        }
        if !any {
            return;
        }
        self.chunks = new_chunks;
        self.rebuild_index(0);
        // 行の先頭の位置がずれるので、超長い行の区間は作り直す
        if let Some(cfg) = self.long.config().cloned() {
            self.set_segments(Some(cfg));
        }
    }

    // ---- まとめた置換 ----

    /// `pieces`(置換前の本文での範囲 → 挿入文字列。位置昇順・非重複。範囲は文字境界)で置き換えた
    /// 新しい本文を作成する。`&self` から生成するためバックグラウンドスレッドで呼べる(スナップショットで作成し、UI スレッドで入れ替える)。
    /// 未変更チャンクは `Arc` のまま共有し、変更チャンクのみ再構築する(全体を1つの文字列にコピーしない)。
    /// 置換が複数チャンクにまたがる場合は、対象チャンクをまとめて再構築する。
    /// チャンクの不変条件(最大サイズ、CR と LF を分割しない)と超長い行の区間(設定があれば全体再構築)を保つ
    pub fn replaced<'a>(
        &self,
        pieces: impl IntoIterator<Item = (Range<usize>, &'a str)>,
    ) -> TextBuffer {
        let mut source = pieces.into_iter();
        let head: Vec<(Range<usize>, &'a str)> =
            source.by_ref().take(INCREMENTAL_PIECES + 1).collect();
        // 超長い行の区間の設定があるとき、全体を作り直すと本文の長さに比例した時間がかかる。置換が少なく、
        // 触る行も少ないときは、普通の編集(`replace`)と同じに、触った行の区間だけを直す
        if self.long.is_enabled()
            && !self.chunks.is_empty()
            && head.len() <= INCREMENTAL_PIECES
            && self.touches_few_lines(&head)
        {
            let mut out = self.clone();
            // 後ろの置換から当てると、前の置換の位置(置換前の本文での位置)がずれない
            for (r, t) in head.into_iter().rev() {
                out.replace(r, t);
            }
            return out;
        }
        let mut it = head.into_iter().chain(source).peekable();
        let mut chunks: Vec<Arc<Chunk>> = Vec::with_capacity(self.chunks.len());
        let n = self.chunks.len();
        if n == 0 {
            // 空の本文には、先頭への挿入だけがある
            let mut s = String::new();
            for (_, t) in it.by_ref() {
                s.push_str(t);
            }
            Self::push_text(&mut chunks, s, self.mode);
        }
        let mut ci = 0;
        while ci < n {
            let cs = self.starts[ci];
            let ce = cs + self.chunks[ci].len();
            let is_last = ci + 1 == n;
            // 先頭がこのチャンクの中にある置換(本文の終わりへの挿入は、最後のチャンク)があるか
            if !it.peek().is_some_and(|(r, _)| r.start < ce || is_last) {
                chunks.push(self.chunks[ci].clone());
                ci += 1;
                continue;
            }
            // 置換にかかるチャンクをまとめて作り直す: ci から k まで(置換が次のチャンクへ続くなら広げる)
            let first = ci;
            let mut k = ci;
            let mut avail_end = ce;
            let mut text = String::with_capacity(self.chunks[ci].len() + 64);
            let mut cursor = cs;
            while let Some((r, _)) = it.peek() {
                if !(r.start < avail_end || k + 1 == n) {
                    break;
                }
                let (r, t) = it.next().expect("peek した");
                while r.end > avail_end && k + 1 < n {
                    k += 1;
                    avail_end = self.starts[k] + self.chunks[k].len();
                }
                debug_assert!(r.start >= cursor && r.start <= r.end);
                self.copy_old(first, cursor, r.start, &mut text);
                text.push_str(t);
                cursor = cursor.max(r.end);
            }
            self.copy_old(first, cursor, avail_end, &mut text);
            Self::push_text(&mut chunks, text, self.mode);
            ci = k + 1;
        }
        Self::fix_seams(&mut chunks, self.mode);
        let mut out = TextBuffer::new_with(self.mode);
        for c in chunks {
            out.push_chunk(c);
        }
        if let Some(cfg) = self.long.config().cloned() {
            out.set_segments(Some(cfg));
        }
        out
    }

    /// 置換リストが影響する行数(置換前の行数と挿入文字列の改行数)および挿入サイズが小さいか
    fn touches_few_lines(&self, pieces: &[(Range<usize>, &str)]) -> bool {
        let (mut lines, mut bytes) = (0usize, 0usize);
        for (r, t) in pieces {
            lines += 1 + self.line_of(r.end) - self.line_of(r.start);
            lines += t.bytes().filter(|&b| b == b'\n' || b == b'\r').count();
            if self.mode == EolMode::Unicode {
                let n = eol::tally_with(t.as_bytes(), self.mode);
                lines += n.nel + n.ls + n.ps;
            }
            bytes += t.len();
            if lines > INCREMENTAL_LINES || bytes > INCREMENTAL_BYTES {
                return false;
            }
        }
        true
    }

    /// チャンク `first` 以降の、置換前本文の `a..b` を `out` に追記する
    fn copy_old(&self, first: usize, a: usize, b: usize, out: &mut String) {
        let mut pos = a;
        let mut ci = first;
        while pos < b && ci < self.chunks.len() {
            let cs = self.starts[ci];
            let t = self.chunks[ci].text.as_str();
            let end = b.min(cs + t.len());
            if pos < end {
                out.push_str(&t[pos - cs..end - cs]);
                pos = end;
            }
            ci += 1;
        }
    }

    /// 再構築した文字列をチャンク化して追加する(空なら追加しない。最大サイズを超えたら分割する)
    fn push_text(chunks: &mut Vec<Arc<Chunk>>, mut text: String, mode: EolMode) {
        if text.is_empty() {
            return;
        }
        if text.len() > CHUNK_MAX {
            chunks.extend(
                split_text_with(&text, CHUNK_SPLIT, mode)
                    .into_iter()
                    .map(Arc::new),
            );
        } else {
            // 作る間に文字列が伸びて、確保量が倍近くになっていることがある(置換で長くなるとき)。必要な分だけにする
            text.shrink_to_fit();
            chunks.push(Arc::new(Chunk::new_with(text, mode)));
        }
    }

    /// 再構築後のチャンク境界で CR と LF が分断されていたら修正する
    fn fix_seams(chunks: &mut Vec<Arc<Chunk>>, mode: EolMode) {
        let mut i = 0;
        while i + 1 < chunks.len() {
            if chunks[i].text.ends_with('\r') && chunks[i + 1].text.starts_with('\n') {
                let a = Arc::make_mut(&mut chunks[i]);
                a.text.pop();
                a.recount();
                if chunks[i + 1].len() >= CHUNK_MAX {
                    // 次が満杯で CR を足せない: LF を取り出して、「\r\n」だけのチャンクを間に挟む
                    let b = Arc::make_mut(&mut chunks[i + 1]);
                    b.text.remove(0);
                    b.recount();
                    chunks.insert(i + 1, Arc::new(Chunk::new_with("\r\n".to_string(), mode)));
                } else {
                    let b = Arc::make_mut(&mut chunks[i + 1]);
                    b.text.insert(0, '\r');
                    b.recount();
                }
            }
            i += 1;
        }
        chunks.retain(|c| !c.is_empty());
    }

    // ---- 編集 ----

    fn rebuild_index(&mut self, from: usize) {
        self.starts.truncate(from);
        self.eol_end.truncate(from);
        let (mut start, mut eols) = (0, 0);
        if from > 0 {
            start = self.starts[from - 1] + self.chunks[from - 1].len();
            eols = self.eol_end[from - 1];
        }
        for c in &self.chunks[from..] {
            self.starts.push(start);
            start += c.len();
            eols += c.eols.total();
            self.eol_end.push(eols);
        }
        // 文書全体の改行の数は、チャンクの数の合計
        let mut total = Tally::default();
        for c in &self.chunks {
            total.add(c.eols);
        }
        self.eols = total;
    }

    /// 編集で変更されたチャンク `first..=last` の前後を整える: 空チャンクを削除し、
    /// 境界で CRLF が分断されていれば修正し、小さいチャンクを隣と統合する
    fn settle(&mut self, first: usize, last: usize) {
        let from = first.saturating_sub(1);
        self.chunks.retain(|c| !c.is_empty());
        let mut end = last + 1;
        // CR が前のチャンクの末尾、LF が次のチャンクの先頭にあるなら、CR を次へ移す
        let mut i = from;
        while i + 1 < self.chunks.len() && i <= end {
            if self.chunks[i].text.ends_with('\r') && self.chunks[i + 1].text.starts_with('\n') {
                let a = Arc::make_mut(&mut self.chunks[i]);
                a.text.pop();
                a.recount();
                if self.chunks[i + 1].len() >= CHUNK_MAX {
                    // 次のチャンクが満杯で CR を足せない: LF を取り出して、「\r\n」だけのチャンクを間に挟む
                    let b = Arc::make_mut(&mut self.chunks[i + 1]);
                    b.text.remove(0);
                    b.recount();
                    self.chunks.insert(
                        i + 1,
                        Arc::new(Chunk::new_with("\r\n".to_string(), self.mode)),
                    );
                    end += 1;
                } else {
                    let b = Arc::make_mut(&mut self.chunks[i + 1]);
                    b.text.insert(0, '\r');
                    b.recount();
                }
            }
            i += 1;
        }
        self.chunks.retain(|c| !c.is_empty());
        // 小さいものを、まとめても最大に収まる隣とまとめる
        let mut i = from;
        while i + 1 < self.chunks.len() && i <= end {
            let (a, b) = (self.chunks[i].len(), self.chunks[i + 1].len());
            if (a < CHUNK_MIN || b < CHUNK_MIN) && a + b <= CHUNK_MAX {
                let next = self.chunks.remove(i + 1);
                let cur = Arc::make_mut(&mut self.chunks[i]);
                cur.text.push_str(&next.text);
                // 境目に CR と LF が並ぶことは無いので、改行の数は足し合わせでよい
                cur.eols.add(next.eols);
            }
            // まとめは編集の周りの組ごとに1回だけ(小さいチャンクが続いても、全体を1つにしない)
            i += 1;
        }
        self.rebuild_index(from.min(self.chunks.len()));
    }

    /// 位置 `at`(文字の境目)に `s` を入れる
    pub fn insert(&mut self, at: usize, s: &str) {
        self.replace(at..at, s);
    }

    /// 範囲(文字の境目)を削除する
    pub fn delete(&mut self, range: Range<usize>) {
        self.replace(range, "");
    }

    /// 範囲(文字境界)を `s` で置き換える。超長い行の区間は編集箇所の周辺のみ再構築する
    pub fn replace(&mut self, range: Range<usize>, s: &str) {
        let end = range.end.min(self.len_bytes());
        let range = range.start.min(end)..end;
        let plan = self.long.plan(self, &range, s);
        self.raw_delete(range.clone());
        self.raw_insert(range.start, s);
        if let Some(plan) = plan {
            let mut long = std::mem::take(&mut self.long);
            long.finish(self, plan);
            self.long = long;
        }
    }

    fn raw_insert(&mut self, at: usize, s: &str) {
        if s.is_empty() {
            return;
        }
        let at = at.min(self.len_bytes());
        if self.chunks.is_empty() {
            for c in split_text_with(s, CHUNK_SPLIT, self.mode) {
                self.push_chunk(Arc::new(c));
            }
            return;
        }
        // 境目なら前のチャンクの末尾に足す
        let mut ci = self.chunk_at(at);
        if ci > 0 && at == self.starts[ci] {
            ci -= 1;
        }
        let off = at - self.starts[ci];
        debug_assert!(self.chunks[ci].text.is_char_boundary(off));
        let (first, last);
        if self.chunks[ci].len() + s.len() <= CHUNK_MAX {
            let c = Arc::make_mut(&mut self.chunks[ci]);
            c.text.insert_str(off, s);
            c.recount();
            (first, last) = (ci, ci);
        } else {
            let old = &self.chunks[ci].text;
            let mut joined = String::with_capacity(old.len() + s.len());
            joined.push_str(&old[..off]);
            joined.push_str(s);
            joined.push_str(&old[off..]);
            let pieces: Vec<Arc<Chunk>> = split_text_with(&joined, CHUNK_SPLIT, self.mode)
                .into_iter()
                .map(Arc::new)
                .collect();
            let n = pieces.len();
            self.chunks.splice(ci..=ci, pieces);
            (first, last) = (ci, ci + n - 1);
        }
        self.rebuild_index(first);
        self.settle(first, last);
    }

    fn raw_delete(&mut self, range: Range<usize>) {
        let end = range.end.min(self.len_bytes());
        let start = range.start;
        if start >= end {
            return;
        }
        let c0 = self.chunk_at(start);
        let c1 = self.chunk_at(end - 1);
        let (o0, o1) = (start - self.starts[c0], end - self.starts[c1]);
        if c0 == c1 {
            let c = Arc::make_mut(&mut self.chunks[c0]);
            c.text.replace_range(o0..o1, "");
            c.recount();
        } else {
            let a = Arc::make_mut(&mut self.chunks[c0]);
            a.text.truncate(o0);
            a.recount();
            let b = Arc::make_mut(&mut self.chunks[c1]);
            b.text.replace_range(..o1, "");
            b.recount();
            self.chunks.drain(c0 + 1..c1);
        }
        self.rebuild_index(c0);
        self.settle(c0, if c0 == c1 { c0 } else { c0 + 1 });
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/buffer/tests.rs"]
mod tests;
