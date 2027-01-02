//! 折り返しルール(英文ワードラップ・禁則・ぶら下げ・折り返し行インデント)と、
//! 非既定ルール適用時の改行位置決定ロジック(OS 非依存)。
//!
//! 既定ルール(`WrapRules::is_current`)のときは本モジュールを使わず、`wrap.rs` の通常処理を通す。
//! 切れ目の決め方は `walk` の 1 か所にあり、表示行を取り出す・数える・位置を求めるすべてが同じ関数を通す。
//! 歩く単位は文字列 1 つ(普通の行は行全体、長い行は 1 区間)と、その先頭の状態。

use std::iter::Peekable;
use std::sync::Arc;

use unicode_segmentation::{GraphemeIndices, UnicodeSegmentation};

use crate::columns::ColumnMetric;
use crate::wrap::{RowSpan, SegState, WRAP_MIN_COLS};

/// 句読点ぶら下げの文字(固定)
const HANG_CHARS: [char; 8] = ['、', '。', '，', '．', '､', '｡', ',', '.'];
/// 単語の文字(ASCII の図形文字)の範囲
const WORD_FIRST: u8 = 0x21;
const WORD_LAST: u8 = 0x7E;
/// 半角空白(英文ワードラップが入のとき、はみ出してもぶら下げる)
const SPACE: &str = " ";
/// 字下げに数える空白
const TAB_CHAR: char = '\t';
const HALF_SPACE: char = ' ';
const FULL_SPACE: char = '\u{3000}';
/// ぶら下げを止める区切りの文字(単語の途中の `.`・`,`)
const WORD_PUNCT: [&str; 2] = [".", ","];

/// 折り返した行の字下げの方法
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WrapIndent {
    /// 字下げしない
    None,
    /// 1 つ目の表示行の最後のタブの後ろに合わせる
    Tab,
    /// 行頭の字下げに合わせる(タブ・半角空白と、指定の文字以外の書記素が初めて出る桁)
    LineStart {
        /// 全角空白も字下げとみなす
        zenkaku_space: bool,
        /// ほかに字下げとみなす文字
        chars: Arc<[char]>,
    },
}

/// 折り返しルール。文字集合は `Arc` で保持し複製コストを抑える
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrapRules {
    /// 英文ワードラップ(単語の途中で折り返さない)
    pub word_wrap: bool,
    /// 行頭禁則。None なら切、Some なら入でその文字の集まり
    pub kinsoku_head: Option<Arc<[char]>>,
    /// 行末禁則。None なら切、Some なら入でその文字の集まり
    pub kinsoku_tail: Option<Arc<[char]>>,
    /// 句読点ぶら下げ
    pub hang_punct: bool,
    /// 改行ぶら下げ(入のとき、折り返し桁ちょうどで終わる行の後ろに空の表示行を足さない)
    pub hang_eol: bool,
    /// 折り返した行の字下げ
    pub indent: WrapIndent,
}

impl WrapRules {
    /// 既定ルール(標準の折り返しと同じ位置で折り返す)
    pub const CURRENT: WrapRules = WrapRules {
        word_wrap: false,
        kinsoku_head: None,
        kinsoku_tail: None,
        hang_punct: false,
        hang_eol: true,
        indent: WrapIndent::None,
    };

    /// 既定ルールと等価か(文字集合が空の有効設定は無効と同じとみなす)
    pub fn is_current(&self) -> bool {
        let off = |set: &Option<Arc<[char]>>| set.as_ref().is_none_or(|c| c.is_empty());
        !self.word_wrap
            && off(&self.kinsoku_head)
            && off(&self.kinsoku_tail)
            && !self.hang_punct
            && self.hang_eol
            && self.indent == WrapIndent::None
    }
}

/// 既定ルールの静的インスタンス(`RowLayout` から `'static` で参照)
pub static CURRENT_RULES: WrapRules = WrapRules::CURRENT;

/// 文字の集まり `set` に、書記素 `g` の最初の文字が入っているか
fn in_set(set: &Option<Arc<[char]>>, g: &str) -> bool {
    set.as_ref()
        .is_some_and(|s| g.chars().next().is_some_and(|c| s.contains(&c)))
}

/// 単語の文字か(ASCII の図形文字 1 文字の書記素)
fn is_word(g: &str) -> bool {
    matches!(g.as_bytes(), [b] if (WORD_FIRST..=WORD_LAST).contains(b))
}

/// 句読点ぶら下げの文字か
fn is_hang(g: &str) -> bool {
    g.chars().next().is_some_and(|c| HANG_CHARS.contains(&c))
}

/// 字下げに数える書記素か
fn is_indent_char(g: &str, zenkaku_space: bool, chars: &[char]) -> bool {
    g.chars().next().is_some_and(|c| {
        c == TAB_CHAR || c == HALF_SPACE || (zenkaku_space && c == FULL_SPACE) || chars.contains(&c)
    })
}

/// タブの桁数を、使える桁 `usable` の端で切る(1 桁は残す)
fn clamp_tab(cols: u32, col: u32, usable: u32) -> u32 {
    cols.min(usable.saturating_sub(col)).max(1)
}

/// 折り返さずに置いたときの書記素 `g` の桁数(開始桁 `col`、使える桁 `usable`)
pub(crate) fn flat_cols_of(m: &dyn ColumnMetric, g: &str, col: u32, usable: u32) -> u32 {
    let (cols, is_tab) = m.measure(g, col);
    if is_tab {
        clamp_tab(cols, col, usable)
    } else {
        cols
    }
}

/// 折り返さずに `text` を並べたときの終わりの桁(開始桁 `col`、使える桁 `usable`)
pub(crate) fn flat_end_col(m: &dyn ColumnMetric, text: &str, mut col: u32, usable: u32) -> u32 {
    for g in text.graphemes(true) {
        col += flat_cols_of(m, g, col, usable);
    }
    col
}

/// 書記素を順に読む。ASCII だけの文字列はバイトで読み、位置を指して読み直せる
struct Cursor<'a> {
    text: &'a str,
    ascii: bool,
    /// ASCII のときの、次に読むバイト位置
    pos: usize,
    /// それ以外のときの読み手(`base` から先の文字列を読む)
    it: Option<Peekable<GraphemeIndices<'a>>>,
    base: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str, ascii: bool) -> Self {
        Self {
            text,
            ascii,
            pos: 0,
            it: (!ascii).then(|| text.grapheme_indices(true).peekable()),
            base: 0,
        }
    }

    /// 次の書記素の (位置, 書記素) を読み進める
    fn read(&mut self) -> Option<(usize, &'a str)> {
        if self.ascii {
            let i = self.pos;
            let text = self.text;
            (i < text.len()).then(|| {
                self.pos += 1;
                (i, &text[i..=i])
            })
        } else {
            let (i, g) = self.it.as_mut()?.next()?;
            Some((self.base + i, g))
        }
    }

    /// 次の書記素(読み進めない)
    fn peek(&mut self) -> Option<&'a str> {
        if self.ascii {
            let text = self.text;
            (self.pos < text.len()).then(|| &text[self.pos..=self.pos])
        } else {
            self.it.as_mut()?.peek().map(|&(_, g)| g)
        }
    }

    /// 位置 `b`(書記素境界)から再読み込みする
    fn seek(&mut self, b: usize) {
        if self.ascii {
            self.pos = b;
        } else {
            self.base = b;
            self.it = Some(self.text[b..].grapheme_indices(true).peekable());
        }
    }
}

/// 歩くときの前提
pub(crate) struct Ctx<'a> {
    /// 折り返し桁
    pub w: u32,
    pub metric: &'a dyn ColumnMetric,
    pub rules: &'a WrapRules,
    /// 区間に分けた長い行の区間か(字下げをせず、区間の外の書記素を見ない)
    pub in_long: bool,
    /// この文字列の終わりが論理行の終わりか
    pub ends_line: bool,
    /// 論理行の後ろに改行があるか
    pub has_eol: bool,
}

/// 閉じた表示行 1 つ
#[derive(Clone, Copy)]
pub(crate) struct Closed {
    /// 表示行の番号(行の中で 0 から)
    pub row: u32,
    /// 表示行の終わり(歩いた文字列の中の位置)
    pub end: usize,
    /// 表示行の本文の桁(字下げを含まない)
    pub cols: u32,
    /// 表示行の字下げの桁
    pub indent: u32,
    /// 改行ぶら下げが切のため、足した空の表示行の手前の行
    pub eol_extra: bool,
}

/// 歩き終わり
pub(crate) struct WalkEnd {
    /// 最後の表示行の番号と、その表示行の本文の桁
    pub state: SegState,
    /// 字下げの桁(1 つ目の表示行を閉じたあとに決まる。決まる前は 0)
    pub indent: u32,
    /// `on_close` が true を返して打ち切った
    pub stopped: bool,
}

/// `text` を状態 `init` から歩き、表示行を閉じるたびに `on_close` を呼ぶ(true を返したら打ち切る)。
/// 最後の表示行は閉じない(終わりの状態として返す)
pub(crate) fn walk(
    cx: &Ctx,
    text: &str,
    init: SegState,
    on_close: impl FnMut(Closed) -> bool,
) -> WalkEnd {
    let ascii = text.is_ascii();
    let mut run = Run {
        cx,
        text,
        ascii,
        on_close,
        row: init.row,
        col: init.col,
        indent: 0,
        row_first: 0,
        base_col: init.col,
        word: None,
    };
    let stopped = run.run();
    WalkEnd {
        state: SegState {
            row: run.row,
            col: run.col,
        },
        indent: run.indent,
        stopped,
    }
}

struct Run<'a, 'b, F> {
    cx: &'b Ctx<'a>,
    text: &'b str,
    ascii: bool,
    on_close: F,
    row: u32,
    /// 今の表示行の本文の桁
    col: u32,
    /// 字下げの桁(2 つ目の表示行から)
    indent: u32,
    /// 今の表示行の最初の書記素の位置(区間の途中から続く行は 0)
    row_first: usize,
    /// `row_first` での桁(区間の途中から続く行だけ 0 でない)
    base_col: u32,
    /// 直前までの単語の先頭の位置と、その前の桁
    word: Option<(usize, u32)>,
}

impl<F: FnMut(Closed) -> bool> Run<'_, '_, F> {
    /// 今の表示行で使える桁
    fn usable(&self) -> u32 {
        if self.row == 0 {
            self.cx.w
        } else {
            self.cx.w.saturating_sub(self.indent)
        }
    }

    /// 今の表示行の字下げの桁
    fn row_indent(&self) -> u32 {
        if self.row == 0 { 0 } else { self.indent }
    }

    /// 今の表示行を位置 `end`(本文の桁 `cols`)で閉じて、次の表示行を始める。打ち切るなら true
    fn close(&mut self, end: usize, cols: u32, eol_extra: bool) -> bool {
        let closed = Closed {
            row: self.row,
            end,
            cols,
            indent: self.row_indent(),
            eol_extra,
        };
        let stop = (self.on_close)(closed);
        if self.row == 0 && !self.cx.in_long {
            self.indent = indent_of_first_row(self.cx, self.text, end);
        }
        self.row += 1;
        self.col = 0;
        self.row_first = end;
        self.base_col = 0;
        self.word = None;
        stop
    }

    /// 歩く。打ち切ったら true
    fn run(&mut self) -> bool {
        let cx = self.cx;
        let rules = cx.rules;
        let mut cur = Cursor::new(self.text, self.ascii);
        // 句読点・空白をぶら下げた表示行は、次の書記素が来たときに閉じる(行の最後なら閉じない)
        let mut hang_pending = false;
        // ぶら下げているのが空白か(続く半角空白もこの表示行に入れる)
        let mut space_hang = false;
        while let Some((i, g)) = cur.read() {
            if hang_pending {
                // 空白のぶら下げの間は、続く半角空白もこの表示行に入れる(区間の最後の空白は、行の終わりでない限り入れない)
                if space_hang && g == SPACE && !self.last_in_slice(&mut cur) {
                    self.col += cx.metric.measure(g, self.col).0;
                    continue;
                }
                hang_pending = false;
                space_hang = false;
                if self.close(i, self.col, false) {
                    return true;
                }
            }
            let usable = self.usable();
            let (cols, is_tab) = cx.metric.measure(g, self.col);
            let over = if is_tab {
                self.col >= usable
            } else {
                self.col > 0 && self.col + cols > usable
            };
            if !over {
                let before = self.col;
                self.col += if is_tab {
                    clamp_tab(cols, before, usable)
                } else {
                    cols
                };
                if is_word(g) {
                    if self.word.is_none() {
                        self.word = Some((i, before));
                    }
                } else {
                    self.word = None;
                }
                continue;
            }
            // はみ出した。句読点をぶら下げるか、切れ目を決める
            let next = cur.peek();
            // 英文ワードラップが入のとき、はみ出した半角空白は、続く半角空白とともにこの表示行に入れ、
            // 次の表示行を空白から始めない(句読点のぶら下げより先に見る)
            if rules.word_wrap && g == SPACE && !self.last_in_slice_with(next) {
                self.col += cols;
                self.word = None;
                hang_pending = true;
                space_hang = true;
                continue;
            }
            if rules.hang_punct && is_hang(g) && !self.hang_blocked(i, g, next) {
                self.col += if is_tab {
                    clamp_tab(cols, self.col, usable)
                } else {
                    cols
                };
                self.word = None;
                hang_pending = true;
                continue;
            }
            let (b, b_cols) = self.break_pos(i, g);
            if self.close(b, b_cols, false) {
                return true;
            }
            cur.seek(b);
        }
        // 改行ぶら下げが切のとき、最後の表示行が折り返し桁いっぱいなら、改行だけの表示行を足す
        if cx.ends_line
            && cx.has_eol
            && !rules.hang_eol
            && self.row_indent() + self.col >= cx.w
            && self.close(self.text.len(), self.col, true)
        {
            return true;
        }
        false
    }

    /// 今の書記素が区間の最後で、行の終わりでないか(次の区間が見えないので、ぶら下げない)。
    /// `next` は今の書記素の次の書記素
    fn last_in_slice_with(&self, next: Option<&str>) -> bool {
        self.cx.in_long && next.is_none() && !self.cx.ends_line
    }

    /// `last_in_slice_with` を、読み進めた位置 `cur`(今の書記素を読んだあと)から求める版
    fn last_in_slice(&self, cur: &mut Cursor) -> bool {
        self.last_in_slice_with(cur.peek())
    }

    /// 句読点 `g`(位置 `i`、次の書記素 `next`)をぶら下げてはいけない場合か
    fn hang_blocked(&self, i: usize, g: &str, next: Option<&str>) -> bool {
        let (cx, rules) = (self.cx, self.cx.rules);
        // 次の書記素が行頭禁則の文字なら、ぶら下げるとそれが行頭に来る
        if next.is_some_and(|n| in_set(&rules.kinsoku_head, n)) {
            return true;
        }
        if rules.word_wrap && WORD_PUNCT.contains(&g) {
            // 数字や名前の中の点(前後が単語の文字)は、ぶら下げると単語の途中で切れる
            if self.word.is_some() && next.is_some_and(is_word) {
                return true;
            }
            // 区間の最初の書記素は、前の書記素が前の区間にあって確かめられない
            if cx.in_long && i == 0 {
                return true;
            }
        }
        // 区間の最後の書記素は、次の区間を見られない(行の終わりなら見る必要が無い)
        self.last_in_slice_with(next)
    }

    /// 位置 `b` の 1 つ前の書記素の位置(今の表示行の中にあるときだけ)
    fn prev_start(&self, b: usize) -> Option<usize> {
        if b <= self.row_first {
            return None;
        }
        if self.ascii {
            return Some(b - 1);
        }
        self.text[self.row_first..b]
            .graphemes(true)
            .next_back()
            .map(|q| b - q.len())
    }

    /// 書記素 `g`(位置 `i`)が入りきらないときの切れ目 (位置, その手前の表示行の本文の桁)。
    /// 英文ワードラップ・行頭禁則・行末禁則の順に、切れ目を前へ戻す。
    /// 禁則で戻すと表示行が空になる(または前の区間の書記素が要る)ときは、戻さず `g` の前で切る
    fn break_pos(&self, i: usize, g: &str) -> (usize, u32) {
        let (text, rules) = (self.text, self.cx.rules);
        let first = self.row_first;
        let mut b = i;
        let mut known = Some(self.col);
        if rules.word_wrap
            && is_word(g)
            && let Some((ws, ws_col)) = self.word
            && ws > first
        {
            b = ws;
            known = Some(ws_col);
        }
        // 切れ目の直後が行頭禁則の文字なら、1 つ前の書記素ごと次の表示行へ送る(その書記素も行頭禁則なら何もしない)
        if rules.kinsoku_head.is_some() && in_set(&rules.kinsoku_head, &text[b..]) {
            match self.prev_start(b) {
                Some(q) if q > first => {
                    if !in_set(&rules.kinsoku_head, &text[q..b]) {
                        b = q;
                        known = None;
                    }
                }
                _ => return (i, self.col),
            }
        }
        // 切れ目の直前が行末禁則の文字なら、その書記素を次の表示行へ送る
        if rules.kinsoku_tail.is_some()
            && let Some(q) = self.prev_start(b)
            && in_set(&rules.kinsoku_tail, &text[q..b])
        {
            if q <= first {
                return (i, self.col);
            }
            b = q;
            known = None;
        }
        let cols = known.unwrap_or_else(|| {
            flat_end_col(
                self.cx.metric,
                &text[first..b],
                self.base_col,
                self.usable(),
            )
        });
        (b, cols)
    }
}

/// 論理行の内容 `text` のうち 1 つ目の表示行(`text[..row0_end]`)から、折り返した行の字下げの桁を求める。
/// 使える桁が `WRAP_MIN_COLS` を下回るほど深いときは字下げしない。
/// 行頭に合わせるときは、1 つ目の表示行が空白だけになっても字下げを求められるよう、行頭から読む
fn indent_of_first_row(cx: &Ctx, text: &str, row0_end: usize) -> u32 {
    let (w, m) = (cx.w, cx.metric);
    let limit = w.saturating_sub(WRAP_MIN_COLS);
    match &cx.rules.indent {
        WrapIndent::None => 0,
        WrapIndent::Tab => {
            // 最後のタブの文字の後ろの桁(桁そろえで広げた区切り文字は数えない)
            let (mut col, mut after_tab) = (0, 0);
            for g in text[..row0_end].graphemes(true) {
                col += flat_cols_of(m, g, col, w);
                if g.starts_with(TAB_CHAR) {
                    after_tab = col;
                }
            }
            if after_tab > limit { 0 } else { after_tab }
        }
        WrapIndent::LineStart {
            zenkaku_space,
            chars,
        } => {
            let mut col = 0;
            for g in text.graphemes(true) {
                if !is_indent_char(g, *zenkaku_space, chars) {
                    return col;
                }
                col += flat_cols_of(m, g, col, w);
                // これ以上深い字下げは使わない(行頭の空白が長く続く行を、最後まで読まない)
                if col > limit {
                    return 0;
                }
            }
            0
        }
    }
}

/// 論理行の内容 `text` を表示行に分割する(非既定ルール用)。空行も表示行 1 つ
pub(crate) fn rule_line_rows(
    text: &str,
    w: u32,
    m: &dyn ColumnMetric,
    rules: &WrapRules,
    has_eol: bool,
) -> Vec<RowSpan> {
    let cx = Ctx {
        w,
        metric: m,
        rules,
        in_long: false,
        ends_line: true,
        has_eol,
    };
    let mut rows = Vec::new();
    let mut start = 0;
    let end = walk(&cx, text, SegState::default(), |c| {
        rows.push(RowSpan {
            start,
            end: c.end,
            cols: c.cols,
            indent: c.indent,
        });
        start = c.end;
        false
    });
    rows.push(RowSpan {
        start,
        end: text.len(),
        cols: end.state.col,
        indent: if end.state.row == 0 { 0 } else { end.indent },
    });
    rows
}

/// `rule_line_rows` の行数のみ返す版
pub(crate) fn rule_count_rows(
    text: &str,
    w: u32,
    m: &dyn ColumnMetric,
    rules: &WrapRules,
    has_eol: bool,
) -> u32 {
    let cx = Ctx {
        w,
        metric: m,
        rules,
        in_long: false,
        ends_line: true,
        has_eol,
    };
    walk(&cx, text, SegState::default(), |_| false).state.row + 1
}

/// 長い行の区間文字列 `text` を状態 `st` から走査した後の状態(非既定ルール用)。
/// `ends_line` は区間が行の最後か、`has_eol` は行の後ろに改行があるか
pub(crate) fn rule_advance(
    text: &str,
    st: SegState,
    w: u32,
    m: &dyn ColumnMetric,
    rules: &WrapRules,
    ends_line: bool,
    has_eol: bool,
) -> SegState {
    let cx = Ctx {
        w,
        metric: m,
        rules,
        in_long: true,
        ends_line,
        has_eol,
    };
    walk(&cx, text, st, |_| false).state
}
