//! 超長い1行の区間。
//!
//! 一定の長さ L(既定 4KB)を超える行を、書記素の境目で**区間**に分ける。区間ごとに、バイト数と、桁について
//! 「区間の先頭から最初のタブまでの桁数 a」「最初のタブより後の桁数 b」(タブが無ければ全体の桁数だけ)を持つ。
//! 最初のタブでタブ位置にそろうので、b は区間がどの桁から始まっても変わらない。
//! 区間の開始桁 s から終わりの桁は次の式で求める(T はタブ幅)。
//! - タブの無い区間: s + a
//! - タブのある区間: p = s + a、q = (p ÷ T の切り捨て + 1) × T、終わりの桁 = q + b
//!
//! 区間情報は長い行のみが保持する(`LongLine`)。読み込みスレッドが `SegmentBuilder` で構築し、
//! 編集時は `TextBuffer::replace` が編集箇所周辺の区間のみ再構築する。
//! 桁の数え方(あいまい幅など)は `ColumnMetric` で、UI と同じものを使う。

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;
use crate::columns::{ColumnMetric, long_line_metric};
use crate::eol::{self, EolMode};
use crate::nav::{next_boundary, prev_boundary};
use crate::wrap::LongWrap;

/// 区間の長さ L の既定(バイト)
pub const DEFAULT_SEGMENT_LEN: usize = 4096;
/// L の下限(これより小さい指定は、この値にする)
pub const MIN_SEGMENT_LEN: usize = 16;

/// 区間分割の設定(桁計算方式と分割長 L)。フォント変更時は再構築する
#[derive(Clone)]
pub struct SegmentConfig {
    pub metric: Arc<dyn ColumnMetric + Send + Sync>,
    pub seg_len: usize,
}

impl SegmentConfig {
    pub fn new(metric: Arc<dyn ColumnMetric + Send + Sync>, seg_len: usize) -> Self {
        Self {
            metric,
            seg_len: seg_len.max(MIN_SEGMENT_LEN),
        }
    }

    /// タブ幅(桁 0 でのタブの幅)
    fn tab_width(&self) -> u32 {
        self.metric.measure("\t", 0).0.max(1)
    }
}

impl fmt::Debug for SegmentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegmentConfig")
            .field("seg_len", &self.seg_len)
            .finish_non_exhaustive()
    }
}

/// 区間1つの情報
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seg {
    pub bytes: u32,
    /// タブが無ければ全体の桁数。あれば、区間の先頭から最初のタブまでの桁数
    pub a: u32,
    /// 最初のタブより後の桁数(タブが無ければ 0)
    pub b: u32,
    pub tab: bool,
}

/// 区間の桁の数えかけ。書記素を順に足していく
struct Measuring<'a> {
    metric: &'a dyn ColumnMetric,
    col: u32,
    a: u32,
    tab: bool,
}

impl<'a> Measuring<'a> {
    fn new(metric: &'a dyn ColumnMetric) -> Self {
        Self {
            metric,
            col: 0,
            a: 0,
            tab: false,
        }
    }

    /// 書記素を1つ足す
    fn add(&mut self, grapheme: &str) {
        let (w, is_tab) = self.metric.measure(grapheme, self.col);
        if is_tab && !self.tab {
            // 最初のタブ: ここまでが a。タブの後は、タブ位置(T の倍数)から数える
            self.tab = true;
            self.a = self.col;
            self.col = 0;
        } else {
            self.col += w;
        }
    }

    /// 足した書記素の合計バイト数 `bytes` の区間にする
    fn finish(self, bytes: usize) -> Seg {
        if self.tab {
            Seg {
                bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
                a: self.a,
                b: self.col,
                tab: true,
            }
        } else {
            Seg {
                bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
                a: self.col,
                b: 0,
                tab: false,
            }
        }
    }
}

impl Seg {
    /// 区間の文字列から作る
    pub fn measure(text: &str, metric: &dyn ColumnMetric) -> Seg {
        let mut m = Measuring::new(metric);
        for g in text.graphemes(true) {
            m.add(g);
        }
        m.finish(text.len())
    }

    /// 開始桁 `s` から始まるときの、終わりの桁
    pub fn end_col(&self, s: u32, tab_width: u32) -> u32 {
        if self.tab {
            let p = s + self.a;
            (p / tab_width + 1) * tab_width + self.b
        } else {
            s + self.a
        }
    }
}

/// 書記素の境目の判定を飛ばしてよい文字: 直後の文字が `is_plain` か ASCII なら、この文字の直後は必ず境目になる
/// (Grapheme_Cluster_Break が Other で、絵文字でもない)。ASCII は CR(次が LF だと1つの書記素)以外。
/// 日本語の文書で多い、仮名・漢字・全角・半角カナ・罫線などだけを入れる。ここに無い文字は、普通に書記素に分けて調べる
fn is_plain(c: char) -> bool {
    match c as u32 {
        0x0D => false,
        // 最後の範囲は、全角形と半角カナ(濁点・半濁点 U+FF9E〜FF9F は直前の文字に付くので入れない)
        0x00..=0x7F
        | 0x0391..=0x03C9
        | 0x0410..=0x044F
        | 0x2500..=0x257F
        | 0x3000..=0x3029
        | 0x3041..=0x3096
        | 0x30A0..=0x30FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xFF01..=0xFF9D => true,
        _ => false,
    }
}

/// `text` の先頭から、区間を1つ切る: (切る位置(バイト), その区間)。切る位置は、書記素の境目で、L 以上になる最初の所。
/// 最後の書記素は、続きがあるかもしれないので切らない(`text` が行の途中までのとき)。切る所が無ければ None。
/// 区間の桁も同じ1回の走査で数える(`Seg::measure` と同じ結果)
fn cut_seg(text: &str, seg_len: usize, metric: &dyn ColumnMetric) -> Option<(usize, Seg)> {
    if text.len() < seg_len {
        return None;
    }
    let mut m = Measuring::new(metric);
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let mut chars = rest.chars();
        let x = chars.next()?;
        let n = x.len_utf8();
        // 次の文字が単純な文字(か ASCII)なら、x だけで書記素になる
        let simple = is_plain(x) && chars.next().is_some_and(|y| y.is_ascii() || is_plain(y));
        let len = if simple {
            n
        } else {
            rest.graphemes(true).next().map_or(n, str::len)
        };
        m.add(&rest[..len]);
        i += len;
        if i >= seg_len {
            return (i < text.len()).then(|| (i, m.finish(i)));
        }
    }
    None
}

/// 行の文字列(改行を除く)を区間に分ける。切る位置は `cut_seg` と同じ
pub fn segment_text(text: &str, cfg: &SegmentConfig) -> Vec<Seg> {
    let mut segs = Vec::new();
    let mut off = 0;
    while let Some((cut, seg)) = cut_seg(&text[off..], cfg.seg_len, &*cfg.metric) {
        segs.push(seg);
        off += cut;
    }
    segs.push(Seg::measure(&text[off..], &*cfg.metric));
    segs
}

/// 区間の位置の記録(累積)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cum {
    /// 行頭からのバイト位置
    byte: usize,
    /// 行頭からの桁
    col: u32,
}

/// 長い行を作るたびに増やす番号(`LongLine::serial`)
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// 長い行(区間が2つ以上)の情報
#[derive(Clone, Debug)]
pub struct LongLine {
    /// 行頭のバイト位置(本文の先頭から)
    start: usize,
    /// 行の内容のバイト数(改行を除く)
    len: usize,
    segs: Vec<Seg>,
    /// 各区間の開始位置(行頭から)
    cum: Vec<Cum>,
    total_cols: u32,
    /// 生成ごとに採番される ID(複製では不変)。バックグラウンドでの再計算結果が同じ内容の行に対応するか判定する
    serial: u64,
    /// 折り返し情報(`wrap.rs`)。必要時に追加するキャッシュ。編集で再構築した行は、左側で再利用した区間分だけ引き継ぐ
    wrap: Option<Arc<LongWrap>>,
}

/// 内容(位置・区間)が同じなら等しい。`serial` と折り返しの情報は比べない(あとから足すキャッシュ)
impl PartialEq for LongLine {
    fn eq(&self, o: &Self) -> bool {
        self.start == o.start
            && self.len == o.len
            && self.segs == o.segs
            && self.cum == o.cum
            && self.total_cols == o.total_cols
    }
}

impl Eq for LongLine {}

impl LongLine {
    pub fn new(start: usize, segs: Vec<Seg>, tab_width: u32) -> Self {
        let mut line = Self {
            start,
            len: 0,
            segs,
            cum: Vec::new(),
            total_cols: 0,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            wrap: None,
        };
        line.rebuild_cum(tab_width);
        line
    }

    /// 作るたびに変わる番号
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// 折り返しの情報(足りない分は呼び出し側が補う)
    pub fn wrap(&self) -> Option<&Arc<LongWrap>> {
        self.wrap.as_ref()
    }

    /// 折り返しの情報を入れる
    pub fn set_wrap(&mut self, wrap: Option<Arc<LongWrap>>) {
        self.wrap = wrap;
    }

    /// 区間 `i` の、行頭からのバイト位置の範囲
    pub fn seg_rel_range(&self, i: usize) -> Range<usize> {
        self.cum[i].byte..self.seg_end_byte(i)
    }

    /// 行頭からのバイト位置 `rel` を含む区間の番号(末尾以降は最後の区間)
    pub fn seg_index_by_byte(&self, rel: usize) -> usize {
        self.seg_by_byte(rel)
    }

    /// 区間 `i` の開始桁(行頭から。折り返さないで数えた桁)
    pub fn seg_start_col(&self, i: usize) -> u32 {
        self.cum[i].col
    }

    /// 行頭からの桁 `col`(折り返さないで数えた桁)を含む区間の番号(末尾以降は最後の区間)
    pub fn seg_index_by_col(&self, col: u32) -> usize {
        self.cum.partition_point(|c| c.col <= col).saturating_sub(1)
    }

    /// 左に使い回す区間 `keep` 個ぶんの折り返しの状態(区間 0〜keep の開始状態)を、残して返す
    fn wrap_prefix(&self, keep: usize) -> Option<Arc<LongWrap>> {
        let w = self.wrap.as_ref()?;
        let n = (keep + 1).min(w.states.len());
        (n > 0).then(|| {
            Arc::new(LongWrap {
                width: w.width,
                rules: w.rules.clone(),
                states: w.states[..n].to_vec(),
                end: None,
            })
        })
    }

    /// 区間の開始位置(バイト・桁)と行全体の長さ・桁数を再計算する
    fn rebuild_cum(&mut self, tab_width: u32) {
        self.cum.clear();
        self.cum.reserve(self.segs.len());
        let (mut byte, mut col) = (0usize, 0u32);
        for s in &self.segs {
            self.cum.push(Cum { byte, col });
            byte += s.bytes as usize;
            col = s.end_col(col, tab_width);
        }
        self.len = byte;
        self.total_cols = col;
    }

    pub fn start(&self) -> usize {
        self.start
    }

    /// 行の内容のバイト数(改行を除く)
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn seg_count(&self) -> usize {
        self.segs.len()
    }

    /// 行全体の桁数
    pub fn total_cols(&self) -> u32 {
        self.total_cols
    }

    pub fn segs(&self) -> &[Seg] {
        &self.segs
    }

    /// 区間 `i` の文字列(区間の境目は書記素の境目なので、文字の途中で切れない)
    pub(crate) fn seg_text(&self, buf: &TextBuffer, i: usize) -> String {
        buf.slice(self.start + self.cum[i].byte..self.start + self.seg_end_byte(i))
    }

    fn seg_end_byte(&self, i: usize) -> usize {
        self.cum[i].byte + self.segs[i].bytes as usize
    }

    /// 行頭からのバイト位置 `rel` を含む区間(末尾以降は最後の区間)
    fn seg_by_byte(&self, rel: usize) -> usize {
        self.cum
            .partition_point(|c| c.byte <= rel)
            .saturating_sub(1)
    }

    /// 桁 `col` を含む区間(行末より右は最後の区間)
    fn seg_by_col(&self, col: u32) -> usize {
        self.cum.partition_point(|c| c.col <= col).saturating_sub(1)
    }

    /// 行頭から位置 `rel`(書記素の境目)までの桁
    pub fn col_at(&self, buf: &TextBuffer, metric: &dyn ColumnMetric, rel: usize) -> u32 {
        if rel >= self.len {
            return self.total_cols;
        }
        let metric = long_line_metric(metric);
        let i = self.seg_by_byte(rel);
        let c = self.cum[i];
        let abs = self.start + c.byte;
        let text = buf.slice(abs..self.start + rel);
        let mut col = c.col;
        for g in text.graphemes(true) {
            col += metric.measure(g, col).0;
        }
        col
    }

    /// 行の桁 `target`(小数)にある位置(行頭から)。`TextBuffer` の普通の行と同じ決め方
    pub fn pos_at_x(
        &self,
        buf: &TextBuffer,
        metric: &dyn ColumnMetric,
        target: f64,
        nearest: bool,
    ) -> usize {
        let target = target.max(0.0);
        if target >= f64::from(self.total_cols) {
            return self.len;
        }
        let metric = long_line_metric(metric);
        let i = self.seg_by_col(target.floor() as u32);
        let c = self.cum[i];
        let text = buf.slice(self.start + c.byte..self.start + self.seg_end_byte(i));
        let mut col = c.col;
        for (off, g) in text.grapheme_indices(true) {
            let w = metric.measure(g, col).0;
            if target < f64::from(col + w) {
                let after = nearest && target - f64::from(col) >= f64::from(w) / 2.0;
                return c.byte + if after { off + g.len() } else { off };
            }
            col += w;
        }
        self.seg_end_byte(i)
    }

    /// 桁 `left_col`(含む)から `stop_col`(含まない)にかかる区間の文字列。描画に使う。
    /// 戻り値は (文字列の先頭の行頭からのバイト位置, その桁, 文字列)
    pub fn window(&self, buf: &TextBuffer, left_col: u32, stop_col: u32) -> (usize, u32, String) {
        let i0 = self.seg_by_col(left_col);
        let i1 = self
            .seg_by_col(stop_col.saturating_sub(1).max(left_col))
            .max(i0);
        let c = self.cum[i0];
        let text = buf.slice(self.start + c.byte..self.start + self.seg_end_byte(i1));
        (c.byte, c.col, text)
    }
}

/// 長い行の一覧(行頭の位置の順)と、区間に分けるための設定
#[derive(Clone, Debug, Default)]
pub struct LongIndex {
    cfg: Option<SegmentConfig>,
    lines: Vec<LongLine>,
}

/// 編集前に算出する、編集後の区間再構築プラン
pub(crate) struct EditPlan {
    /// 編集する範囲の始まりと終わりを含む行の、行頭の位置(編集前)。
    /// 始まりが行頭で、その前が CR だけの改行なら、前の行から(編集で LF が続いて CRLF になることがあるため)
    a_start: usize,
    b_start: usize,
    /// `a_start` の行番号(編集の前も後も同じ)
    first_line: usize,
    /// 終わりを含む行の、内容の終わり(改行の手前)の位置(編集前)
    b_end_old: usize,
    /// 編集した所の前の、そのまま使う区間
    reuse_left: Vec<Seg>,
    /// `reuse_left` に対応する、折り返しの状態(あれば)
    left_wrap: Option<Arc<LongWrap>>,
    /// 再構築範囲の開始位置(行頭。編集前後で不変)
    region_start: usize,
    /// 編集した所の後の、そのまま使う区間と、それが始まる位置(編集前)
    reuse_right: Vec<Seg>,
    region_end_old: usize,
    /// 編集前の範囲の終わり(`range.end`)と、編集による長さの変化
    delta: isize,
}

impl LongIndex {
    pub fn config(&self) -> Option<&SegmentConfig> {
        self.cfg.as_ref()
    }

    pub fn lines(&self) -> &[LongLine] {
        &self.lines
    }

    pub fn is_enabled(&self) -> bool {
        self.cfg.is_some()
    }

    /// 行頭が `start` の長い行
    pub fn find(&self, start: usize) -> Option<&LongLine> {
        if self.lines.is_empty() {
            return None;
        }
        let i = self.lines.partition_point(|l| l.start < start);
        self.lines.get(i).filter(|l| l.start == start)
    }

    /// 行頭が `start`、シリアル番号が `serial` の長い行へ折り返し情報を登録する(後付けキャッシュ)。
    /// 該当行が存在しないか再構築済みで番号が異なる場合は登録せず `false` を返す
    pub fn set_wrap(&mut self, start: usize, serial: u64, wrap: Arc<LongWrap>) -> bool {
        let i = self.lines.partition_point(|l| l.start < start);
        match self.lines.get_mut(i) {
            Some(l) if l.start == start && l.serial == serial => {
                l.wrap = Some(wrap);
                true
            }
            _ => false,
        }
    }

    /// 設定を更新して本文全体から再構築する(フォント変更時など。本文長に比例したコストがかかる)
    pub fn rebuild(&mut self, buf: &TextBuffer, cfg: Option<SegmentConfig>) {
        self.lines.clear();
        self.cfg = cfg;
        if let Some(cfg) = self.cfg.clone() {
            let mut b = SegmentBuilder::new_with(cfg, buf.eol_mode());
            for c in buf.chunks() {
                self.lines.extend(b.feed(c.as_str()));
            }
            self.lines.extend(b.finish());
        }
    }

    /// 読み込みスレッドが生成した長い行を追加する(行頭位置が既存要素より後ろであること)
    pub fn push_lines(&mut self, lines: Vec<LongLine>) {
        self.lines.extend(lines);
    }

    /// 編集(`range` を別の文字列で置き換える)の前に、作り直す範囲を決める。無効なら None
    pub(crate) fn plan(
        &self,
        buf: &TextBuffer,
        range: &Range<usize>,
        text: &str,
    ) -> Option<EditPlan> {
        self.cfg.as_ref()?;
        let (p, q) = (range.start, range.end);
        let mut la = buf.line_of(p);
        let mut a_start = buf.line_start(la);
        let lb = if q == p { la } else { buf.line_of(q) };
        let b_start = buf.line_start(lb);
        let b_end_old = buf.line_end(lb);
        // p が行頭で、その直前が CR だけの改行のとき、p に LF が来ると(LF を入れる、間を削除する)
        // その CR と LF が CRLF になり、前の行の改行が変わる。前の行から作り直す
        if la > 0 && a_start == p && buf.byte_at(p - 1) == Some(b'\r') {
            la -= 1;
            a_start = buf.line_start(la);
        }
        // 編集箇所の左側: 長い行なら書記素結合の可能性があるため、p の前の区間まで戻って再構築する
        let (reuse_left, left_wrap, region_start) = match self.find(a_start) {
            Some(a) => {
                let rel = p - a_start;
                let i = if rel == 0 { 0 } else { a.seg_by_byte(rel - 1) };
                let keep = i.saturating_sub(1);
                (
                    a.segs[..keep].to_vec(),
                    a.wrap_prefix(keep),
                    a_start + a.cum[keep].byte,
                )
            }
            None => (Vec::new(), None, a_start),
        };
        // 右: q を含む区間の、次の区間まで作り直す
        let (reuse_right, region_end_old) = match self.find(b_start) {
            Some(b) => {
                let rel = q - b_start;
                let last = b.segs.len() - 1;
                let j = if rel >= b.len {
                    last
                } else {
                    b.seg_by_byte(rel)
                };
                let upto = (j + 1).min(last);
                (b.segs[upto + 1..].to_vec(), b_start + b.seg_end_byte(upto))
            }
            None => (Vec::new(), 0),
        };
        Some(EditPlan {
            a_start,
            b_start,
            first_line: la,
            b_end_old,
            reuse_left,
            left_wrap,
            region_start,
            reuse_right,
            region_end_old,
            delta: text.len() as isize - (q - p) as isize,
        })
    }

    /// 編集のあと(`buf` は編集後)、計画に沿って、編集した所のまわりの区間だけを作り直す
    pub(crate) fn finish(&mut self, buf: &TextBuffer, plan: EditPlan) {
        let Some(cfg) = self.cfg.clone() else { return };
        let tab = cfg.tab_width();
        let seg_len = cfg.seg_len;
        let lo = self.lines.partition_point(|l| l.start < plan.a_start);
        let hi = self.lines.partition_point(|l| l.start <= plan.b_start);
        // 編集より後ろの長い行は、位置がずれるだけ
        for l in &mut self.lines[hi..] {
            l.start = l.start.saturating_add_signed(plan.delta);
        }
        // 作り直す行は、a_start の行から、編集後の「終わりの行の内容の終わり」を含む行まで。
        // 入れた文字列の改行の数では決めない(CR と LF が隣り合って CRLF になる、割れて別の改行になる、
        // といった編集で、行の数がずれるため)
        let first = plan.first_line;
        let end_new = plan.b_end_old.saturating_add_signed(plan.delta);
        let last = buf.line_of(end_new).max(first);
        let EditPlan {
            reuse_left,
            left_wrap,
            region_start,
            mut reuse_right,
            region_end_old,
            delta,
            ..
        } = plan;
        let mut records: Vec<LongLine> = Vec::new();
        for n in first..=last {
            let start = buf.line_start(n);
            let end = buf.line_end(n);
            let mut prefix: Vec<Seg> = Vec::new();
            let mut from = start;
            if n == first {
                prefix.clone_from(&reuse_left);
                from = region_start;
            }
            let mut suffix: Vec<Seg> = Vec::new();
            let mut to = end;
            if n == last && !reuse_right.is_empty() {
                suffix = std::mem::take(&mut reuse_right);
                to = region_end_old.saturating_add_signed(delta).min(end);
            }
            // 再構築範囲の右端が書記素境界でなくなった場合(編集で国旗や ZWJ シーケンスがずれたとき)、
            // 境界に当たるまで次の区間も再構築対象へ取り込む(毎回再分割せず最後に 1 回だけ分割する)
            let mut next = 0; // suffix[next..] は、そのまま使う区間
            while next < suffix.len() && !is_boundary(buf, to) {
                to = (to + suffix[next].bytes as usize).min(end);
                next += 1;
            }
            if next >= suffix.len() && !suffix.is_empty() {
                to = end;
            }
            let mut segs = segment_text(&buf.slice(from..to), &cfg);
            // 右の端に短い区間が残るなら、その区間と次の1区間をつないで1つにする(短い区間が増え続けないように。
            // つなぐだけで、切り直さない。大きさは 2L 未満)
            if next < suffix.len()
                && let Some(last) = segs.last().copied()
                && (last.bytes as usize) < seg_len / 2
            {
                let from_byte = to - last.bytes as usize;
                let mut merged_end = (to + suffix[next].bytes as usize).min(end);
                next += 1;
                while next < suffix.len() && !is_boundary(buf, merged_end) {
                    merged_end = (merged_end + suffix[next].bytes as usize).min(end);
                    next += 1;
                }
                segs.pop();
                segs.push(Seg::measure(
                    &buf.slice(from_byte..merged_end),
                    &*cfg.metric,
                ));
            }
            prefix.append(&mut segs);
            prefix.extend_from_slice(&suffix[next..]);
            if prefix.len() >= 2 {
                let mut line = LongLine::new(start, prefix, tab);
                // 先頭の行(編集した行)は、左に使い回した区間の折り返しの状態を引き継ぐ
                if n == first {
                    line.wrap.clone_from(&left_wrap);
                }
                records.push(line);
            }
        }
        self.lines.splice(lo..hi, records);
    }
}

/// `pos` が書記素の境目か(前の文字列の文脈も見る)
fn is_boundary(buf: &TextBuffer, pos: usize) -> bool {
    if pos == 0 || pos >= buf.len_bytes() {
        return true;
    }
    next_boundary(buf, prev_boundary(buf, pos)) == pos
}

/// 本文を前から順に受け取って、長い行の区間を作る(読み込みのスレッドで使う)。
/// 短い行は、文字列を一時的に持つだけで、区間は作らない
pub struct SegmentBuilder {
    cfg: SegmentConfig,
    tab: u32,
    /// 次に受け取る文字の、本文の先頭からのバイト位置
    abs: usize,
    line_start: usize,
    /// 行のうち、まだ区間に切っていない文字列
    acc: String,
    segs: Vec<Seg>,
    /// 行の終わりとして見る改行の範囲
    eol_mode: EolMode,
}

impl SegmentBuilder {
    pub fn new(cfg: SegmentConfig) -> Self {
        Self::new_with(cfg, EolMode::Ascii)
    }

    /// `new` の、改行の範囲の指定つき(NEL・LS・PS も行の終わりにするかを `eol_mode` で決める)
    pub fn new_with(cfg: SegmentConfig, eol_mode: EolMode) -> Self {
        let tab = cfg.tab_width();
        Self {
            cfg,
            tab,
            abs: 0,
            line_start: 0,
            acc: String::new(),
            segs: Vec::new(),
            eol_mode,
        }
    }

    /// 本文の続きを受け取り、ここで行が終わった長い行を返す
    pub fn feed(&mut self, text: &str) -> Vec<LongLine> {
        let mut out = Vec::new();
        let mut rest = text;
        // 改行は CRLF・LF・CR(指定が `Unicode` なら NEL・LS・PS も)。チャンクは CR と LF の間で分けないので、
        // 末尾の CR は CR だけの改行
        while let Some((p, n)) = eol::find_eol_with(rest.as_bytes(), self.eol_mode) {
            if self.acc.is_empty() && self.segs.is_empty() && p < self.cfg.seg_len {
                // このチャンク内で完結し L 未満の行(区間化不要)。文字列をコピーしない
                self.abs += p;
            } else {
                self.push(&rest[..p]);
                self.end_line(&mut out);
            }
            self.abs += n;
            self.line_start = self.abs;
            rest = &rest[p + n..];
        }
        self.push(rest);
        out
    }

    /// 本文の終わり。改行の無い最後の行を返す
    pub fn finish(&mut self) -> Vec<LongLine> {
        let mut out = Vec::new();
        self.end_line(&mut out);
        out
    }

    fn push(&mut self, piece: &str) {
        self.acc.push_str(piece);
        self.abs += piece.len();
        self.cut();
    }

    /// たまった文字列から、区間を切れるだけ切る(一から作る `segment_text` と同じ位置で切る)
    fn cut(&mut self) {
        if self.acc.len() < self.cfg.seg_len {
            return;
        }
        let mut off = 0;
        while let Some((cut, seg)) = cut_seg(&self.acc[off..], self.cfg.seg_len, &*self.cfg.metric)
        {
            self.segs.push(seg);
            off += cut;
        }
        self.acc.drain(..off);
    }

    fn end_line(&mut self, out: &mut Vec<LongLine>) {
        if !self.segs.is_empty() {
            if !self.acc.is_empty() {
                self.segs.push(Seg::measure(&self.acc, &*self.cfg.metric));
            }
            out.push(LongLine::new(
                self.line_start,
                std::mem::take(&mut self.segs),
                self.tab,
            ));
        }
        self.acc.clear();
        self.segs.clear();
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/segments/tests.rs"]
pub(crate) mod tests;
