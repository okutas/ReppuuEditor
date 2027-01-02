//! 折り返しと表示行の歩き方。OS に依存しない(桁の数え方は `ColumnMetric` で受ける)。
//!
//! - 表示行: 論理行(改行で区切った行)を、折り返し桁 W に収まるだけ書記素を並べて分けたもの
//! - 表示行の住所は `RowRef { line, row }`
//! - 折り返さない(`WrapSpec::OFF`)ときは、1論理行 = 1表示行として動く
//! - 長い行(区間分割行。`segments.rs`)は区間開始状態(`SegState`)を `LongWrap` に保持し、
//!   可視範囲付近のみ走査する。`LongWrap` は `LongLine` が保持する後付けキャッシュ

use std::cell::RefCell;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;
use crate::columns::{self, ColumnMetric, long_line_metric};
use crate::segments::LongLine;
use crate::wraprules::{
    CURRENT_RULES, Closed, Ctx, WrapRules, flat_cols_of, flat_end_col, rule_advance,
    rule_count_rows, rule_line_rows, walk,
};

/// 折り返し桁の下限と上限
pub const WRAP_MIN_COLS: u32 = 10;
pub const WRAP_MAX_COLS: u32 = 10240;

/// 折り返しの指定: 折り返し桁 W、または折り返さない
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WrapSpec(u32);

impl WrapSpec {
    /// 折り返さない
    pub const OFF: WrapSpec = WrapSpec(0);

    /// 折り返し桁 `w`(10〜10240 に収める)
    pub fn cols(w: u32) -> Self {
        Self(w.clamp(WRAP_MIN_COLS, WRAP_MAX_COLS))
    }

    /// 折り返し桁。折り返さないときは None
    pub fn width(self) -> Option<u32> {
        (self.0 > 0).then_some(self.0)
    }

    pub fn is_on(self) -> bool {
        self.0 > 0
    }
}

/// 論理行が編集でどう変わったか(表示行の数の表を差分で直すため)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineChange {
    /// 論理行の並びは変わらない(表示行の数にも響かない)
    #[default]
    None,
    /// 編集前の行 `first` から `old` 行を、`new` 行に置き換えた
    Span {
        first: usize,
        old: usize,
        new: usize,
    },
    /// 全体を再構築した(すべて置換など)
    All,
}

/// 表示行の位置: 論理行番号と行内表示行番号(いずれも 0 始まり)。順序は (line, row)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct RowRef {
    pub line: usize,
    pub row: u32,
}

/// 論理行の中の表示行1つ。位置は行頭からのバイト数
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSpan {
    pub start: usize,
    /// 次の表示行の `start`(最後の表示行は行の内容の終わり。改行を含まない)
    pub end: usize,
    /// この表示行の本文の桁数(字下げを含まない)
    pub cols: u32,
    /// 字下げの桁(1 つ目の表示行・字下げしないときは 0)
    pub indent: u32,
}

/// 書記素を1つ置いた結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// この書記素から新しい表示行になった
    pub new_row: bool,
    /// 置いた桁(表示行の中)
    pub col: u32,
    pub cols: u32,
}

/// 書記素を順に置いて、表示行の切れ目を決める
pub struct Walker<'a> {
    w: u32,
    metric: &'a dyn ColumnMetric,
    /// 表示行の中の桁(0..=W。W のときは表示行がいっぱい)
    pub col: u32,
}

impl<'a> Walker<'a> {
    pub fn new(w: u32, metric: &'a dyn ColumnMetric, col: u32) -> Self {
        Self { w, metric, col }
    }

    /// 書記素 `g` を置く。入りきらなければ次の表示行へ送る
    pub fn place(&mut self, g: &str) -> Placed {
        let (mut cols, is_tab) = self.metric.measure(g, self.col);
        let mut new_row = false;
        if is_tab {
            // タブは表示行の先頭を 0 として数える。W をまたぐときは W で切る(タブはその表示行の終わりまで)
            if self.col >= self.w {
                new_row = true;
                self.col = 0;
                cols = self.metric.measure(g, 0).0;
            }
            cols = cols.min(self.w - self.col).max(1);
        } else if self.col > 0 && self.col + cols > self.w {
            new_row = true;
            self.col = 0;
        }
        let at = self.col;
        self.col += cols;
        Placed {
            new_row,
            col: at,
            cols,
        }
    }
}

/// ASCII だけで、タブを含まない(1バイト = 1桁で数えられる)。
/// 列の桁そろえがあるときは、幅を広げる区切りの字(タブ・カンマ)も含まないこと
fn is_plain_ascii(text: &str, m: &dyn ColumnMetric) -> bool {
    let b = text.as_bytes();
    text.is_ascii()
        && if m.unaligned().is_some() {
            memchr::memchr2(b'\t', b',', b).is_none()
        } else {
            memchr::memchr(b'\t', b).is_none()
        }
}

/// 行の内容 `text`(改行を含まない)を表示行に分ける。空の行も表示行1つ
pub fn line_rows(text: &str, spec: WrapSpec, m: &dyn ColumnMetric) -> Vec<RowSpan> {
    let Some(w) = spec.width() else {
        return vec![RowSpan {
            start: 0,
            end: text.len(),
            cols: columns::naive_total_cols(text, m),
            indent: 0,
        }];
    };
    if is_plain_ascii(text, m) {
        if text.is_empty() {
            return vec![RowSpan {
                start: 0,
                end: 0,
                cols: 0,
                indent: 0,
            }];
        }
        let (w, n) = (w as usize, text.len());
        return (0..n)
            .step_by(w)
            .map(|s| {
                let e = (s + w).min(n);
                RowSpan {
                    start: s,
                    end: e,
                    cols: (e - s) as u32,
                    indent: 0,
                }
            })
            .collect();
    }
    let mut walker = Walker::new(w, m, 0);
    let mut rows = Vec::new();
    let mut start = 0;
    for (i, g) in text.grapheme_indices(true) {
        let before = walker.col;
        if walker.place(g).new_row {
            rows.push(RowSpan {
                start,
                end: i,
                cols: before,
                indent: 0,
            });
            start = i;
        }
    }
    rows.push(RowSpan {
        start,
        end: text.len(),
        cols: walker.col,
        indent: 0,
    });
    rows
}

/// `line_rows` のルール指定版。`has_eol` は行末に改行があるか(改行ぶら下げオフ時のみ参照)。
/// 既定ルールまたは折り返しオフ時は `line_rows` と同一
pub fn line_rows_with(
    text: &str,
    spec: WrapSpec,
    m: &dyn ColumnMetric,
    rules: &WrapRules,
    has_eol: bool,
) -> Vec<RowSpan> {
    match spec.width() {
        Some(w) if !rules.is_current() => rule_line_rows(text, w, m, rules, has_eol),
        _ => line_rows(text, spec, m),
    }
}

/// `count_rows` のルール指定版(`line_rows_with` と同じルールで計数する)
pub fn count_rows_with(
    text: &str,
    spec: WrapSpec,
    m: &dyn ColumnMetric,
    rules: &WrapRules,
    has_eol: bool,
) -> u32 {
    match spec.width() {
        Some(w) if !rules.is_current() => rule_count_rows(text, w, m, rules, has_eol),
        _ => count_rows(text, spec, m),
    }
}

/// `line_rows` の行数のみ返す版
pub fn count_rows(text: &str, spec: WrapSpec, m: &dyn ColumnMetric) -> u32 {
    let Some(w) = spec.width() else { return 1 };
    if is_plain_ascii(text, m) {
        return u32::try_from(text.len())
            .unwrap_or(u32::MAX)
            .div_ceil(w)
            .max(1);
    }
    let mut walker = Walker::new(w, m, 0);
    let mut n = 1;
    for g in text.graphemes(true) {
        if walker.place(g).new_row {
            n += 1;
        }
    }
    n
}

/// 長い行の区間先頭での状態: 行内での表示行番号と、その表示行内での桁(0..=W)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SegState {
    pub row: u32,
    pub col: u32,
}

/// 長い行の折り返し情報。区間 `0..states.len()` の開始状態を保持し、先頭から順次追加する
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LongWrap {
    /// この情報を作ったときの折り返し桁
    pub width: u32,
    /// 作成時の折り返しルール
    pub rules: WrapRules,
    pub states: Vec<SegState>,
    /// 最後の区間の終わりの状態。全部の区間を歩いたら Some
    /// (改行ぶら下げが切で、改行だけの表示行を足すときは、その表示行まで含む)
    pub end: Option<SegState>,
}

impl LongWrap {
    /// 既定ルールの情報
    pub fn new(width: u32) -> Self {
        Self::with_rules(width, WrapRules::CURRENT)
    }

    /// 指定ルール `rules` の情報
    pub fn with_rules(width: u32, rules: WrapRules) -> Self {
        Self {
            width,
            rules,
            states: vec![SegState::default()],
            end: None,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.end.is_some()
    }

    /// 行全体の表示行の数(全部歩いたとき)
    pub fn total_rows(&self) -> Option<u32> {
        self.end.map(|e| e.row + 1)
    }
}

/// 区間の文字列 `text` を、状態 `st` から歩いた後の状態
fn advance(text: &str, st: SegState, w: u32, m: &dyn ColumnMetric) -> SegState {
    if text.is_empty() {
        return st;
    }
    if is_plain_ascii(text, m) {
        // 1バイト = 1桁。表示行がいっぱい(col == W)のときは、次の1文字で次の表示行になる
        let t = u64::from(st.col) + text.len() as u64;
        let added = (t - 1) / u64::from(w);
        return SegState {
            row: st.row + u32::try_from(added).unwrap_or(u32::MAX),
            col: (t - added * u64::from(w)) as u32,
        };
    }
    let mut walker = Walker::new(w, m, st.col);
    let mut row = st.row;
    for g in text.graphemes(true) {
        if walker.place(g).new_row {
            row += 1;
        }
    }
    SegState {
        row,
        col: walker.col,
    }
}

/// 長い行 `ll` の折り返し情報を、区間 `upto` の開始状態が求まる位置(または末尾)まで伸長する。
/// `stop` が true を返したら途中で返す(バックグラウンドスレッド中断)。伸長不要なら `existing` をそのまま返す
pub fn extend_long_wrap(
    buf: &TextBuffer,
    ll: &LongLine,
    m: &dyn ColumnMetric,
    w: u32,
    existing: Option<&Arc<LongWrap>>,
    upto: usize,
    stop: &dyn Fn() -> bool,
) -> Arc<LongWrap> {
    extend_long_wrap_with(buf, ll, m, w, &CURRENT_RULES, existing, upto, stop)
}

/// `extend_long_wrap` のルール指定版。`existing` は折り返し桁とルールが一致する場合のみ再利用する
#[allow(clippy::too_many_arguments)]
pub fn extend_long_wrap_with(
    buf: &TextBuffer,
    ll: &LongLine,
    m: &dyn ColumnMetric,
    w: u32,
    rules: &WrapRules,
    existing: Option<&Arc<LongWrap>>,
    upto: usize,
    stop: &dyn Fn() -> bool,
) -> Arc<LongWrap> {
    let valid = existing.filter(|x| x.width == w && x.rules == *rules);
    if let Some(x) = valid
        && (x.is_complete() || x.states.len() > upto)
    {
        return x.clone();
    }
    let mut lw = match valid {
        Some(x) => (**x).clone(),
        None => LongWrap::with_rules(w, rules.clone()),
    };
    extend_in_place(&mut lw, buf, ll, m, upto, stop);
    Arc::new(lw)
}

/// 長い行 `ll` の後ろに改行があるか(行の次にも行があるか)
fn long_has_eol(buf: &TextBuffer, ll: &LongLine) -> bool {
    buf.line_of(ll.start()) + 1 < buf.len_lines()
}

/// `extend_long_wrap` の、手元の `LongWrap` を直接伸ばす版(1区間ずつ何度も伸ばすときに、複製を繰り返さない)
fn extend_in_place(
    lw: &mut LongWrap,
    buf: &TextBuffer,
    ll: &LongLine,
    m: &dyn ColumnMetric,
    upto: usize,
    stop: &dyn Fn() -> bool,
) {
    let w = lw.width;
    let m = long_line_metric(m);
    let custom = !lw.rules.is_current();
    // 改行ぶら下げが切のときだけ、行の後ろの改行を見る
    let has_eol = custom && !lw.rules.hang_eol && long_has_eol(buf, ll);
    let mut n = 0usize;
    while lw.end.is_none() && lw.states.len() <= upto {
        let i = lw.states.len() - 1;
        let r = ll.seg_rel_range(i);
        let text = buf.slice(ll.start() + r.start..ll.start() + r.end);
        let next = if custom {
            let last = i + 1 == ll.seg_count();
            rule_advance(&text, lw.states[i], w, m, &lw.rules, last, has_eol)
        } else {
            advance(&text, lw.states[i], w, m)
        };
        if i + 1 < ll.seg_count() {
            lw.states.push(next);
        } else {
            lw.end = Some(next);
        }
        n += 1;
        if n.is_multiple_of(256) && stop() {
            break;
        }
    }
}

/// 長い行で、保存済み折り返し情報の先を UI スレッドが走査してよい上限長(バイト)。
/// これより先は推定値で表示行を算出する(計数完了までの一時的な扱い。`Ideal`)
const LONG_WALK_BYTES: usize = 32 * 1024;

/// 長い行の折り返しの情報のうち、いま使うもの(同じ `RowLayout` の間は使い回す)
struct LongCache {
    /// 行頭の位置
    start: usize,
    lw: Arc<LongWrap>,
    /// 行全体の表示行の数(求めたら)
    total: Option<u32>,
}

/// 長い行の、確かめた範囲の先の住所の決め方(見込み)。
/// 区間 `f` の先頭までは正確(`s` はその先頭の状態、`a_f` はその先頭の桁)で、そこから先は、桁の数を折り返し桁 `w` で
/// 割って行を決める。幅の広い文字を次の行へ送らないので、数え終わったあとの折り返しと少しずれることがある
/// (行の最初の文字は桁 0 に描く。行の最初の文字は、その行における境目の桁以降で最初に始まる書記素)。
/// 数え終わるまでの間だけで、数え終わったら正確な住所になる
#[derive(Clone, Copy)]
struct Ideal {
    f: usize,
    s: SegState,
    a_f: u32,
    w: u32,
}

impl Ideal {
    /// 行頭からの桁 `abs`(折り返さないで数えた桁。`a_f` 以上)の、見込みの桁 t(行 `s.row` の先頭を 0 とする)
    fn t(&self, abs: u32) -> u64 {
        u64::from(self.s.col) + u64::from(abs.saturating_sub(self.a_f))
    }

    /// t の行(`s.row` からの数)
    fn k(&self, t: u64) -> u32 {
        (t / u64::from(self.w)).min(u64::from(u32::MAX)) as u32
    }
}

/// 表示行の歩き方。本文・桁の数え方・折り返しの指定を束ねたもの(不変参照だけで動く)
pub struct RowLayout<'a> {
    pub buf: &'a TextBuffer,
    pub metric: &'a dyn ColumnMetric,
    pub spec: WrapSpec,
    /// true なら、長い行で折り返しの情報が足りないとき、歩かずに見積もり(下限)で数える
    /// (スクロールの上限・スクロールバーのように、正確さより速さを取る所で使う)。
    /// 長い行は、どちらの場合も UI のスレッドで行の残りを歩かない(`LONG_WALK_BYTES` の先は見込み)
    pub estimate: bool,
    /// 折り返しルール。既定は既定ルール
    pub rules: &'a WrapRules,
    /// 長い行で、保存された情報から先へ歩いてよい本文の長さ(バイト)。既定は `LONG_WALK_BYTES`
    walk_bytes: usize,
    long_cache: RefCell<Option<LongCache>>,
}

fn never() -> bool {
    false
}

impl<'a> RowLayout<'a> {
    /// 正確に数える(長い行は、保存された情報の近くだけを歩き、その先は見込みにする)
    pub fn new(buf: &'a TextBuffer, metric: &'a dyn ColumnMetric, spec: WrapSpec) -> Self {
        Self {
            buf,
            metric,
            spec,
            estimate: false,
            rules: &CURRENT_RULES,
            walk_bytes: LONG_WALK_BYTES,
            long_cache: RefCell::new(None),
        }
    }

    /// 折り返しルールを設定する
    pub fn with_rules(mut self, rules: &'a WrapRules) -> Self {
        self.rules = rules;
        self
    }

    /// 長い行で情報が足りないときは見積もりで数える
    pub fn with_estimate(
        buf: &'a TextBuffer,
        metric: &'a dyn ColumnMetric,
        spec: WrapSpec,
    ) -> Self {
        Self {
            buf,
            metric,
            spec,
            estimate: true,
            rules: &CURRENT_RULES,
            walk_bytes: LONG_WALK_BYTES,
            long_cache: RefCell::new(None),
        }
    }

    /// 行 `line` が、区間に分けた長い行か
    pub fn is_long_line(&self, line: usize) -> bool {
        self.long(line).is_some()
    }

    fn long(&self, line: usize) -> Option<&'a LongLine> {
        self.buf.long_line(self.buf.line_start(line))
    }

    fn line_text(&self, line: usize) -> String {
        self.buf.line_text(line, usize::MAX)
    }

    /// 行の内容のバイト数(改行を除く)
    fn line_len(&self, line: usize) -> usize {
        self.buf.line_end(line) - self.buf.line_start(line)
    }

    /// 論理行 `line` の後ろに改行があるか(文書の最後の行には無い)
    fn has_eol(&self, line: usize) -> bool {
        line + 1 < self.buf.len_lines()
    }

    /// 折り返しが有効かつ既定以外のルールを使用しているか
    fn custom(&self) -> bool {
        self.spec.is_on() && !self.rules.is_current()
    }

    /// 論理行 `line` の表示行の数。長い行で、折り返しの情報がまだ足りなければ、保存された情報の近くだけを歩き、
    /// 先は見込み(`Ideal`)で数える(UI のスレッドで行の残りを歩かない)
    pub fn rows_in_line(&self, line: usize) -> u32 {
        if !self.spec.is_on() {
            return 1;
        }
        match self.long(line) {
            Some(ll) => self.long_total_rows(ll),
            None => count_rows_with(
                &self.line_text(line),
                self.spec,
                self.metric,
                self.rules,
                self.has_eol(line),
            ),
        }
    }

    /// `rows_in_line` の見積もり版(`rows_in_line` と同じ。長い行も歩かないので、違いは無い)
    pub fn rows_in_line_estimate(&self, line: usize) -> u32 {
        self.rows_in_line(line)
    }

    // ---- 長い行(折り返しの情報が足りないときは、近くだけ歩いて、先は見込み) ----

    /// 長い行 `ll` の折り返しの情報: 保存された情報から、`LONG_WALK_BYTES` の分だけ先まで歩いて足したもの。
    /// 同じ `RowLayout` の間は使い回す。完成していれば、保存された情報そのまま
    fn long_base(&self, ll: &LongLine) -> Arc<LongWrap> {
        if let Some(c) = self.long_cache.borrow().as_ref()
            && c.start == ll.start()
        {
            return c.lw.clone();
        }
        let w = self.spec.width().unwrap_or(WRAP_MAX_COLS);
        let stored = ll.wrap().filter(|x| x.width == w && x.rules == *self.rules);
        let lw = match stored {
            Some(x) if x.is_complete() => x.clone(),
            _ => {
                let n0 = stored.map_or(1, |x| x.states.len());
                let reach = ll.seg_rel_range(n0 - 1).start + self.walk_bytes;
                let j = ll.seg_index_by_byte(reach);
                // 最後の区間まで届くなら、最後まで歩いて完成させる
                let upto = if j + 1 >= ll.seg_count() {
                    ll.seg_count()
                } else {
                    j
                };
                extend_long_wrap_with(
                    self.buf,
                    ll,
                    self.metric,
                    w,
                    self.rules,
                    stored,
                    upto,
                    &never,
                )
            }
        };
        *self.long_cache.borrow_mut() = Some(LongCache {
            start: ll.start(),
            lw: lw.clone(),
            total: None,
        });
        lw
    }

    /// 見込みの範囲があるか(折り返しの情報が完成していなければ)。区間 `f` の先頭までが正確
    fn ideal_of(lw: &LongWrap, ll: &LongLine) -> Option<Ideal> {
        if lw.is_complete() {
            return None;
        }
        let f = lw.states.len() - 1;
        Some(Ideal {
            f,
            s: lw.states[f],
            a_f: ll.seg_start_col(f),
            w: lw.width,
        })
    }

    /// 区間 `j` の書記素を順に `each(行頭からのバイト位置, 行頭からの桁, 桁数)` へ渡す。`each` が true を返したら止める。
    /// 戻りは、止まった所(または区間の終わり)の行頭からの桁。桁は折り返さないで数えた桁(区間の情報と同じ)
    fn walk_seg(
        &self,
        ll: &LongLine,
        j: usize,
        mut each: impl FnMut(usize, u32, u32) -> bool,
    ) -> u32 {
        let r = ll.seg_rel_range(j);
        let text = self.buf.slice(ll.start() + r.start..ll.start() + r.end);
        let mut col = ll.seg_start_col(j);
        let metric = long_line_metric(self.metric);
        for (i, g) in text.grapheme_indices(true) {
            let cols = metric.measure(g, col).0;
            if each(r.start + i, col, cols) {
                return col;
            }
            col += cols;
        }
        col
    }

    /// 見込みの範囲で、t が `target` 以上になる最初の書記素: (行頭からのバイト位置, t)。行の終わりまで無ければ None。
    /// 見込みの行の先頭の書記素を探すのに使う
    fn ideal_first_at(&self, ll: &LongLine, id: &Ideal, target: u64) -> Option<(usize, u64)> {
        let abs = u64::from(id.a_f) + target.saturating_sub(u64::from(id.s.col));
        let mut j = ll
            .seg_index_by_col(abs.min(u64::from(u32::MAX)) as u32)
            .max(id.f);
        while j < ll.seg_count() {
            let mut found = None;
            self.walk_seg(ll, j, |rel, col, _| {
                let t = id.t(col);
                if t >= target {
                    found = Some((rel, t));
                    true
                } else {
                    false
                }
            });
            if found.is_some() {
                return found;
            }
            j += 1;
        }
        None
    }

    /// 見込み範囲の行 `k`(`s.row` からの数)にある最初の書記素の t。行 0 は、正確な範囲で始まるので 0
    fn ideal_row_first_t(&self, ll: &LongLine, id: &Ideal, k: u32) -> u64 {
        if k == 0 {
            return 0;
        }
        let target = u64::from(k) * u64::from(id.w);
        self.ideal_first_at(ll, id, target)
            .map_or(target, |(_, t)| t)
    }

    /// 長い行 `ll` の表示行の数。完成していれば正確、そうでなければ見込み
    fn long_total_rows(&self, ll: &LongLine) -> u32 {
        let lw = self.long_base(ll);
        if let Some(c) = self.long_cache.borrow().as_ref()
            && c.start == ll.start()
            && let Some(n) = c.total
        {
            return n;
        }
        let n = match Self::ideal_of(&lw, ll) {
            None => lw.total_rows().unwrap_or(1),
            Some(id) => {
                // 最後の書記素のある行まで(最後の書記素が、見込みの行の境目の手前で始まるかを見る)
                let last = ll.seg_count() - 1;
                let mut last_start = ll.seg_start_col(last);
                self.walk_seg(ll, last, |_, col, _| {
                    last_start = col;
                    false
                });
                let k = id.k(id.t(last_start));
                id.s.row.saturating_add(k).saturating_add(1)
            }
        };
        if let Some(c) = self.long_cache.borrow_mut().as_mut() {
            c.total = Some(n);
        }
        n
    }

    /// 論理行 `line` の表示行を `from` から最大 `count` 個
    pub fn rows(&self, line: usize, from: u32, count: u32) -> Vec<RowSpan> {
        if count == 0 {
            return Vec::new();
        }
        let Some(w) = self.spec.width() else {
            if from > 0 {
                return Vec::new();
            }
            let cols = match self.long(line) {
                Some(ll) => ll.total_cols(),
                None => columns::naive_total_cols(&self.line_text(line), self.metric),
            };
            return vec![RowSpan {
                start: 0,
                end: self.line_len(line),
                cols,
                indent: 0,
            }];
        };
        match self.long(line) {
            Some(ll) => self.long_rows(ll, w, from, count),
            None => line_rows_with(
                &self.line_text(line),
                self.spec,
                self.metric,
                self.rules,
                self.has_eol(line),
            )
            .into_iter()
            .skip(from as usize)
            .take(count as usize)
            .collect(),
        }
    }

    /// 長い行の表示行 `from` から `count` 個
    fn long_rows(&self, ll: &LongLine, w: u32, from: u32, count: u32) -> Vec<RowSpan> {
        let lw = self.long_base(ll);
        let ideal = Self::ideal_of(&lw, ll);
        // 正確に歩く区間の終わり(含まない)。見込みの範囲は区間 f の先頭から
        let exact_end = ideal.map_or(ll.seg_count(), |i| i.f);
        // 表示行 `from` の先頭がある区間 j: 開始状態が「行の番号が from より小さい」または「ちょうど from の先頭」の最後の区間
        let cond = |s: &SegState| s.row < from || (s.row == from && s.col == 0);
        let p = lw.states.partition_point(cond);
        // 見込みの範囲から始めるとき: (行頭からのバイト位置, 行の最初の書記素の t)
        let mut ideal_start: Option<(usize, u64)> = None;
        let j = if p < lw.states.len() {
            p - 1
        } else {
            let last = lw.states.len() - 1;
            match ideal {
                None => {
                    if lw.is_complete() && lw.total_rows().is_some_and(|t| from >= t) {
                        return Vec::new();
                    }
                    last
                }
                Some(id) => {
                    // 表示行 `from` は見込みの範囲にある
                    ideal_start = if from == id.s.row {
                        Some((ll.seg_rel_range(id.f).start, 0))
                    } else {
                        self.ideal_first_at(ll, &id, u64::from(from - id.s.row) * u64::from(id.w))
                    };
                    if ideal_start.is_none() {
                        return Vec::new();
                    }
                    last
                }
            }
        };
        let mut out = Vec::new();
        let mut row;
        let mut row_start: Option<usize>;
        // 見込みの範囲で、いまの行の最初の書記素の t(正確な範囲から続く行は 0)
        let mut first_t = 0u64;
        let mut walker_cols = 0u32;
        if let Some((rel, t)) = ideal_start {
            row = ideal.map_or(from, |i| i.s.row) + ideal.map_or(0, |i| i.k(t));
            row_start = Some(rel);
            first_t = if from == ideal.map_or(from, |i| i.s.row) {
                0
            } else {
                t
            };
        } else {
            // 正確な範囲を、区間 j から見込みの範囲の手前まで歩く
            let st = lw.states[j];
            row = st.row;
            row_start = (st.col == 0).then(|| ll.seg_rel_range(j).start);
            if self.rules.is_current() {
                let mut walker = Walker::new(w, long_line_metric(self.metric), st.col);
                for seg in j..exact_end {
                    let r = ll.seg_rel_range(seg);
                    let text = self.buf.slice(ll.start() + r.start..ll.start() + r.end);
                    for (i, g) in text.grapheme_indices(true) {
                        let before = walker.col;
                        if walker.place(g).new_row {
                            if row >= from
                                && let Some(s) = row_start
                            {
                                out.push(RowSpan {
                                    start: s,
                                    end: r.start + i,
                                    cols: before,
                                    indent: 0,
                                });
                                if out.len() == count as usize {
                                    return out;
                                }
                            }
                            row += 1;
                            row_start = Some(r.start + i);
                        }
                    }
                }
                walker_cols = walker.col;
            } else {
                // 決まりが入: 区間ごとに、その区間の開始状態から同じ歩き方で歩く
                let has_eol = !self.rules.hang_eol && long_has_eol(self.buf, ll);
                let mut cur = st;
                for seg in j..exact_end {
                    let r = ll.seg_rel_range(seg);
                    let text = self.buf.slice(ll.start() + r.start..ll.start() + r.end);
                    let cx = self.long_ctx(ll, seg, w, has_eol);
                    let end = walk(&cx, &text, cur, |c: Closed| {
                        if c.row >= from
                            && let Some(s) = row_start
                        {
                            out.push(RowSpan {
                                start: s,
                                end: r.start + c.end,
                                cols: c.cols,
                                indent: 0,
                            });
                            if out.len() == count as usize {
                                return true;
                            }
                        }
                        row_start = Some(r.start + c.end);
                        false
                    });
                    if end.stopped {
                        return out;
                    }
                    Self::check_seg_end(&lw, ll, seg, end.state);
                    cur = end.state;
                }
                row = cur.row;
                walker_cols = cur.col;
            }
        }
        let Some(id) = ideal else {
            // 完成した情報: 最後の表示行
            if row >= from
                && let Some(s) = row_start
            {
                out.push(RowSpan {
                    start: s,
                    end: ll.len(),
                    cols: walker_cols,
                    indent: 0,
                });
            }
            return out;
        };
        // 見込みの範囲を歩く: t を折り返し桁で割った商が増える所から、次の表示行
        let from_rel = ideal_start.map(|(rel, _)| rel);
        for seg in id.f..ll.seg_count() {
            let r = ll.seg_rel_range(seg);
            if from_rel.is_some_and(|b| r.end <= b) {
                continue;
            }
            let mut done = false;
            self.walk_seg(ll, seg, |rel, col, _| {
                if from_rel.is_some_and(|b| rel < b) {
                    return false;
                }
                let t = id.t(col);
                let no = id.s.row.saturating_add(id.k(t));
                if no > row {
                    if row >= from
                        && let Some(s) = row_start
                    {
                        out.push(RowSpan {
                            start: s,
                            end: rel,
                            cols: (t - first_t).min(u64::from(u32::MAX)) as u32,
                            indent: 0,
                        });
                        if out.len() == count as usize {
                            done = true;
                            return true;
                        }
                    }
                    row = no;
                    row_start = Some(rel);
                    first_t = t;
                }
                false
            });
            if done {
                return out;
            }
        }
        if row >= from
            && let Some(s) = row_start
        {
            let t_end = id.t(ll.total_cols());
            out.push(RowSpan {
                start: s,
                end: ll.len(),
                cols: t_end.saturating_sub(first_t).min(u64::from(u32::MAX)) as u32,
                indent: 0,
            });
        }
        out
    }

    /// 長い行の区間 `seg` を歩くときの前提(決まりが入のとき)。`has_eol` は、行の後ろの改行を見るか
    fn long_ctx(&self, ll: &LongLine, seg: usize, w: u32, has_eol: bool) -> Ctx<'_> {
        Ctx {
            w,
            metric: long_line_metric(self.metric),
            rules: self.rules,
            in_long: true,
            ends_line: seg + 1 == ll.seg_count(),
            has_eol,
        }
    }

    /// 区間 `seg` を歩いた終わりの状態が、保存された情報の次の区間の開始状態(最後なら終わりの状態)と合うか確かめる
    /// (計数処理と展開処理の不整合を早期検出するデバッグ用検証)
    fn check_seg_end(lw: &LongWrap, ll: &LongLine, seg: usize, end: SegState) {
        let want = if seg + 1 < ll.seg_count() {
            lw.states.get(seg + 1).copied()
        } else {
            lw.end
        };
        debug_assert!(
            want.is_none_or(|s| s == end),
            "区間 {seg} の終わりの状態が合わない"
        );
    }

    /// 表示行 `r` の、本文の先頭からのバイト位置の範囲。住所が行の外なら最後の表示行
    pub fn row_range(&self, r: RowRef) -> std::ops::Range<usize> {
        let start = self.buf.line_start(r.line);
        if let Some(s) = self.rows(r.line, r.row, 1).first() {
            start + s.start..start + s.end
        } else {
            let end = self.buf.line_end(r.line);
            end..end
        }
    }

    /// 表示行 `r`(論理行の中の位置・桁・字下げ)。住所が行の外なら None
    pub fn row_span(&self, r: RowRef) -> Option<RowSpan> {
        self.rows(r.line, r.row, 1).first().copied()
    }

    /// 住所 `r` の表示行が、論理行の最後の表示行か
    pub fn is_last_row(&self, r: RowRef) -> bool {
        if !self.spec.is_on() {
            return true;
        }
        self.rows(r.line, r.row, 2).len() < 2
    }

    /// 位置 `pos` の表示行と、その表示行の中の桁。
    /// 表示行の境目(前の表示行の終わり = 次の表示行頭)では、`upstream` なら前の表示行の終わり
    pub fn locate(&self, pos: usize, upstream: bool) -> (RowRef, u32) {
        let buf = self.buf;
        let pos = pos.min(buf.len_bytes());
        let line = buf.line_of(pos);
        let (start, end) = (buf.line_start(line), buf.line_end(line));
        let rel = pos.clamp(start, end) - start;
        let Some(w) = self.spec.width() else {
            return (
                RowRef { line, row: 0 },
                columns::col_at(buf, self.metric, line, pos),
            );
        };
        if let Some(ll) = self.long(line) {
            return self.locate_long(line, ll, w, rel, upstream);
        }
        let text = self.line_text(line);
        if self.custom() {
            return self.locate_with_rules(line, &text, w, rel, upstream);
        }
        let spans = line_rows(&text, self.spec, self.metric);
        let last = spans.len() - 1;
        let idx = spans
            .iter()
            .enumerate()
            .find(|(i, s)| *i == last || rel < s.end || (rel == s.end && upstream))
            .map_or(last, |(i, _)| i);
        let s = spans[idx];
        let upto = rel.max(s.start);
        let col = if is_plain_ascii(&text[s.start..upto], self.metric) {
            u32::try_from(upto - s.start).unwrap_or(u32::MAX)
        } else {
            let mut walker = Walker::new(w, self.metric, 0);
            for g in text[s.start..upto].graphemes(true) {
                walker.place(g);
            }
            walker.col
        };
        (
            RowRef {
                line,
                row: u32::try_from(idx).unwrap_or(u32::MAX),
            },
            col,
        )
    }

    /// `locate` のルール有効版(通常行)。桁はインデント加算済み。
    /// 改行ぶら下げが切で足した空の表示行がある行では、行末の位置は `upstream` に関わらずその表示行
    fn locate_with_rules(
        &self,
        line: usize,
        text: &str,
        w: u32,
        rel: usize,
        upstream: bool,
    ) -> (RowRef, u32) {
        let spans = rule_line_rows(text, w, self.metric, self.rules, self.has_eol(line));
        let last = spans.len() - 1;
        let extra = last > 0 && spans[last].start == spans[last].end;
        let idx = if extra && rel >= text.len() {
            last
        } else {
            spans
                .iter()
                .enumerate()
                .find(|(i, s)| *i == last || rel < s.end || (rel == s.end && upstream))
                .map_or(last, |(i, _)| i)
        };
        let s = spans[idx];
        let upto = rel.max(s.start);
        let cols = flat_end_col(
            self.metric,
            &text[s.start..upto],
            0,
            w.saturating_sub(s.indent),
        );
        (
            RowRef {
                line,
                row: u32::try_from(idx).unwrap_or(u32::MAX),
            },
            s.indent + cols,
        )
    }

    /// `locate_long` のルール有効版。対象位置を含む区間を開始状態から走査する。
    /// 表示行の切れ目は、その表示行が閉じる所まで歩いて決める(位置の書記素で打ち切らない)
    fn locate_long_with_rules(
        &self,
        line: usize,
        ll: &LongLine,
        lw: &LongWrap,
        j: usize,
        rel: usize,
        upstream: bool,
    ) -> (RowRef, u32) {
        let w = self.spec.width().unwrap_or(WRAP_MAX_COLS);
        let st = lw.states[j.min(lw.states.len() - 1)];
        let r = ll.seg_rel_range(j);
        let text = self.buf.slice(ll.start() + r.start..ll.start() + r.end);
        let has_eol = !self.rules.hang_eol && long_has_eol(self.buf, ll);
        let cx = self.long_ctx(ll, j, w, has_eol);
        let at = rel.saturating_sub(r.start);
        // 位置を含む表示行について、この区間での始まりと、その始まりの桁(前の区間から続く表示行は、区間先頭の桁)
        let (mut row_start, mut row_col) = (0usize, st.col);
        let mut hit = None;
        let end = walk(&cx, &text, st, |c: Closed| {
            // 足した空の表示行の手前の行の終わりは、位置が行末のとき足した表示行に譲る
            if at < c.end || (at == c.end && upstream && !c.eol_extra) {
                hit = Some(c.row);
                return true;
            }
            (row_start, row_col) = (c.end, 0);
            false
        });
        let row = hit.unwrap_or(end.state.row);
        let upto = at.max(row_start).min(text.len());
        let cols = flat_end_col(
            long_line_metric(self.metric),
            &text[row_start..upto],
            row_col,
            w,
        );
        (RowRef { line, row }, cols)
    }

    fn locate_long(
        &self,
        line: usize,
        ll: &LongLine,
        w: u32,
        rel: usize,
        upstream: bool,
    ) -> (RowRef, u32) {
        let j = ll.seg_index_by_byte(rel);
        let lw = self.long_base(ll);
        // 見込みの範囲(区間 f の先頭から先)は、別の決め方
        if let Some(id) = Self::ideal_of(&lw, ll)
            && j >= id.f
        {
            return self.locate_ideal(line, ll, &id, rel, upstream);
        }
        if !self.rules.is_current() {
            return self.locate_long_with_rules(line, ll, &lw, j, rel, upstream);
        }
        let st = lw.states[j.min(lw.states.len() - 1)];
        let r = ll.seg_rel_range(j);
        let text = self.buf.slice(ll.start() + r.start..ll.start() + r.end);
        let mut walker = Walker::new(w, long_line_metric(self.metric), st.col);
        let mut row = st.row;
        for (i, g) in text.grapheme_indices(true) {
            if r.start + i >= rel {
                let before = walker.col;
                let p = walker.place(g);
                if p.new_row && !upstream {
                    return (RowRef { line, row: row + 1 }, 0);
                }
                return (RowRef { line, row }, before);
            }
            if walker.place(g).new_row {
                row += 1;
            }
        }
        (RowRef { line, row }, walker.col)
    }

    /// `locate_long` の、見込みの範囲(区間 f の先頭から先)の版。書記素の開始位置の t を折り返し桁で割った商が行。
    /// 行の中の桁は、その行の最初の書記素からの桁
    fn locate_ideal(
        &self,
        line: usize,
        ll: &LongLine,
        id: &Ideal,
        rel: usize,
        upstream: bool,
    ) -> (RowRef, u32) {
        let j = ll.seg_index_by_byte(rel).max(id.f);
        // 位置 `rel` の書記素と、その前の書記素(同じ区間内)の (開始 t, 桁数)
        let mut at: Option<(u64, u32)> = None;
        let mut prev: Option<(u64, u32)> = None;
        self.walk_seg(ll, j, |b, col, cols| {
            let t = id.t(col);
            if b >= rel {
                at = Some((t, cols));
                true
            } else {
                prev = Some((t, cols));
                false
            }
        });
        let at_row = |k: u32| id.s.row.saturating_add(k);
        let (t, k_of_pos) = if let Some((t, _)) = at {
            (t, id.k(t))
        } else {
            // 行の終わり: 最後の書記素の行の、その書記素の後ろ
            let Some((t0, cols)) = prev else {
                return (
                    RowRef {
                        line,
                        row: id.s.row,
                    },
                    id.s.col,
                );
            };
            let k = id.k(t0);
            let first = self.ideal_row_first_t(ll, id, k);
            let col = (t0 + u64::from(cols)).saturating_sub(first);
            return (
                RowRef {
                    line,
                    row: at_row(k),
                },
                col.min(u64::from(u32::MAX)) as u32,
            );
        };
        let first = self.ideal_row_first_t(ll, id, k_of_pos);
        // 行の最初の書記素で、前の行の終わりに置く指定のとき
        if upstream && k_of_pos > 0 && first == t {
            let prev_first = self.ideal_row_first_t(ll, id, k_of_pos - 1);
            let col = t.saturating_sub(prev_first);
            return (
                RowRef {
                    line,
                    row: at_row(k_of_pos - 1),
                },
                col.min(u64::from(u32::MAX)) as u32,
            );
        }
        (
            RowRef {
                line,
                row: at_row(k_of_pos),
            },
            t.saturating_sub(first).min(u64::from(u32::MAX)) as u32,
        )
    }

    /// 表示行 `r` の、桁 `x`(小数)にある位置(本文の先頭から)と、`upstream`(表示行の終わりの位置で、
    /// 次の表示行が続くとき true)。全角文字の途中は左、`nearest`(マウス)なら右半分は後ろ。
    /// 表示行の終わりより右は、表示行の終わり
    pub fn pos_at(&self, r: RowRef, x: f64, nearest: bool) -> (usize, bool) {
        let buf = self.buf;
        if !self.spec.is_on() {
            return (
                columns::pos_at_x(buf, self.metric, r.line, x, nearest),
                false,
            );
        }
        let w = self.spec.width().unwrap_or(WRAP_MAX_COLS);
        let start = buf.line_start(r.line);
        let spans = self.rows(r.line, r.row, 1);
        let Some(s) = spans.first().copied() else {
            let end = buf.line_end(r.line);
            return (end, false);
        };
        let last = s.end >= self.line_len(r.line);
        let text = buf.slice(start + s.start..start + s.end);
        let x = x.max(0.0);
        // 区間に分けた長い行は、桁そろえをしない数え方で歩く
        let metric = if self.long(r.line).is_some() {
            long_line_metric(self.metric)
        } else {
            self.metric
        };
        if !self.rules.is_current() {
            // 決まりが入: 字下げを引いた桁で、折り返さずに数える(字下げより左は表示行の最初の書記素の前)
            let usable = w.saturating_sub(s.indent);
            let x = (x - f64::from(s.indent)).max(0.0);
            let mut col = 0u32;
            for (i, g) in text.grapheme_indices(true) {
                let cols = flat_cols_of(metric, g, col, usable);
                if x < f64::from(col + cols) {
                    let after = nearest && x - f64::from(col) >= f64::from(cols) / 2.0;
                    let byte = s.start + if after { i + g.len() } else { i };
                    return (start + byte, byte == s.end && !last);
                }
                col += cols;
            }
            return (start + s.end, !last);
        }
        let mut walker = Walker::new(w, metric, 0);
        for (i, g) in text.grapheme_indices(true) {
            let p = walker.place(g);
            if x < f64::from(p.col + p.cols) {
                let after = nearest && x - f64::from(p.col) >= f64::from(p.cols) / 2.0;
                let byte = s.start + if after { i + g.len() } else { i };
                return (start + byte, byte == s.end && !last);
            }
        }
        (start + s.end, !last)
    }

    /// `from` から `delta` 表示行動いた住所(文書の先頭・末尾で止まる)
    pub fn step(&self, from: RowRef, delta: i64) -> RowRef {
        self.step_rest(from, delta).0
    }

    /// `step` の、文書の外に出るときは None にする版(描く表示行が文書の終わりを過ぎたかの判定)
    pub fn try_step(&self, from: RowRef, delta: i64) -> Option<RowRef> {
        let (r, rest) = self.step_rest(from, delta);
        (rest == 0).then_some(r)
    }

    /// (動いた先, 動ききれなかった残り)。残りは、先頭を越えようとしたとき負、末尾を越えようとしたとき正
    pub fn step_rest(&self, from: RowRef, delta: i64) -> (RowRef, i64) {
        let last_line = self.buf.len_lines() - 1;
        let mut cur = RowRef {
            line: from.line.min(last_line),
            row: from.row,
        };
        if !self.spec.is_on() {
            let line = (cur.line as i64 + delta).clamp(0, last_line as i64) as usize;
            let rest = delta - (line as i64 - cur.line as i64);
            return (RowRef { line, row: 0 }, rest);
        }
        // 先頭の行の中の表示行の番号が行の中に収まるように(長い行は、行全体を歩かずに確かめる)
        if let Some(n) = self.count_capped(cur.line, cur.row) {
            cur.row = cur.row.min(n - 1);
        }
        let mut d = delta;
        let mut rest = 0;
        while d > 0 {
            // 行きたい表示行の番号 `cap` がこの行にあるか。あれば行の数は要らない(長い行を最後まで歩かない)
            let cap = (u64::from(cur.row) + d as u64).min(u64::from(u32::MAX)) as u32;
            match self.count_capped(cur.line, cap) {
                None => {
                    cur.row = cap;
                    break;
                }
                Some(n) => {
                    let left = i64::from(n - 1 - cur.row.min(n - 1));
                    if cur.line >= last_line {
                        cur.row = n - 1;
                        rest = d - left;
                        break;
                    }
                    d -= left + 1;
                    cur = RowRef {
                        line: cur.line + 1,
                        row: 0,
                    };
                }
            }
        }
        while d < 0 {
            if -d <= i64::from(cur.row) {
                cur.row -= (-d) as u32;
                break;
            }
            if cur.line == 0 {
                rest = d + i64::from(cur.row);
                cur.row = 0;
                break;
            }
            d += i64::from(cur.row) + 1;
            let line = cur.line - 1;
            // 前の行へ移るときだけ、その行の最後の表示行が要る(行の数を数える)
            let n = self.rows_in_line(line);
            cur = RowRef { line, row: n - 1 };
        }
        (cur, rest)
    }

    /// 行 `line` の表示行の数が `cap` 以下なら Some(その数)。`cap` を超えるなら None(表示行の番号 `cap` がある)。
    /// 長い行は、保存された情報の近くだけを歩き、先は見込みで数える(行全体は歩かない)
    pub fn count_capped(&self, line: usize, cap: u32) -> Option<u32> {
        if !self.spec.is_on() {
            return (cap >= 1).then_some(1);
        }
        let n = self.rows_in_line(line);
        (n <= cap).then_some(n)
    }

    /// `a` から `b` までの表示行の数(`b` が後ろなら正)。`limit` を超えたら None
    pub fn distance(&self, a: RowRef, b: RowRef, limit: u64) -> Option<i64> {
        if b < a {
            return self.distance(b, a, limit).map(|d| -d);
        }
        if a.line == b.line {
            let d = i64::from(b.row) - i64::from(a.row);
            return (d.unsigned_abs() <= limit).then_some(d);
        }
        if !self.spec.is_on() {
            let d = (b.line - a.line) as u64;
            return (d <= limit).then_some(d as i64);
        }
        // 行の残りを数える。遠ければ(`limit` を超えるなら)行全体を歩かずに None
        let cap = a.row.saturating_add(limit.min(u64::from(u32::MAX)) as u32);
        let n = self.count_capped(a.line, cap)?;
        let mut total = u64::from(n - a.row.min(n - 1));
        for line in a.line + 1..b.line {
            if total > limit {
                return None;
            }
            let room = (limit - total).min(u64::from(u32::MAX)) as u32;
            total += u64::from(self.count_capped(line, room)?);
        }
        total += u64::from(b.row);
        (total <= limit).then_some(total as i64)
    }

    /// 文書の最後の表示行
    pub fn last_row(&self) -> RowRef {
        let line = self.buf.len_lines() - 1;
        RowRef {
            line,
            row: self.rows_in_line(line) - 1,
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/wrap/tests.rs"]
mod tests;
