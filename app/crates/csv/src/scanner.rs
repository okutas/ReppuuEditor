//! レコード区切り表が保持するスキャン状態と、本文を走査して状態を進めるスキャナ。
//!
//! `reader.rs` と同じ解析ルールを、レコード境界をまたいで途中から再開できるよう状態機械化したもの。
//! 区切り位置は行途中にも置くため、状態は「引用符内外の別」「フィールド位置」「列番号」を保持する。

use memchr::{memchr, memchr3};
use reppuu_syntax::{Scanner, TableState};

use crate::format::Format;

/// 引用符の内外およびフィールド内の位置状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// フィールド先頭(次が囲み文字なら引用を開始)。本文先頭および区切り文字・改行の直後
    #[default]
    FieldStart,
    /// 非引用フィールド途中、または閉じ囲み文字の後ろ(囲み文字は通常文字として扱う)
    Plain,
    /// 引用符内
    Quoted,
    /// 引用符内で直前が囲み文字(次も囲み文字ならエスケープ、区切り文字・改行なら引用終了)
    QuotedQuote,
}

/// スキャン途中の状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CsvState {
    pub mode: Mode,
    /// レコード内の列番号(0 始まり)
    pub col: u32,
    /// 直前の区切りからここまでに終了したレコード数(区切りに持たせる集計値)
    pub records: u32,
}

impl CsvState {
    /// 引用符内にいるか(囲み内改行で次行へ継続するフィールド途中)
    pub fn in_quote(&self) -> bool {
        matches!(self.mode, Mode::Quoted | Mode::QuotedQuote)
    }

    /// 本文先頭またはレコード終了直後と同じ状態か(0 列目のフィールド先頭)
    pub fn at_record_start(&self) -> bool {
        self.mode == Mode::FieldStart && self.col == 0
    }

    /// 行末まで走査した状態から次行先頭の状態を得る。引用符内の改行は値の一部なので状態を継続し、
    /// それ以外の改行はレコードを終了させる
    pub fn after_eol(&self) -> CsvState {
        if self.mode == Mode::Quoted {
            CsvState {
                records: 0,
                ..*self
            }
        } else {
            CsvState::default()
        }
    }
}

impl TableState for CsvState {
    /// 集計値は比較しない。解析状態が一致すれば後続の解析結果は同じになる
    fn converged(&self, other: &Self) -> bool {
        self.mode == other.mode && self.col == other.col
    }

    fn start_segment(&mut self) {
        self.records = 0;
    }
}

/// 本文を CSV として走査するスキャナ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CsvScanner {
    format: Format,
}

impl CsvScanner {
    pub fn new(format: Format) -> Self {
        Self { format }
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// `text` を `state` から走査し、`records` 件のレコードが終了した改行直後で停止する
    /// (`state.records` の増分で判定)。消費したバイト数を返す。`text` 末尾は本文末尾または区切り位置
    /// (CR と LF の間ではない)とみなす
    pub fn advance_records(&self, state: &mut CsvState, text: &str, records: u32) -> usize {
        self.run(state, text.as_bytes(), false, records, &mut NoSink)
    }

    /// 改行がチャンク途中で分断されている(末尾 CR で続きがある)場合は読み残すため None、
    /// そうでなければ改行直後の位置を返す
    fn eol_end(b: &[u8], i: usize, more: bool) -> Option<usize> {
        if b[i] == b'\r' {
            match b.get(i + 1) {
                Some(b'\n') => Some(i + 2),
                None if more => None,
                Some(_) | None => Some(i + 1),
            }
        } else {
            Some(i + 1)
        }
    }

    /// 解析ロジック本体。`b` を `st` から走査し、消費バイト数を返す。
    /// フィールド・レコード終端を `sink` に通知する(区切り表の走査では何もしないシンクを渡す)。
    /// `limit` 件のレコード終了時点で改行直後に停止する。`more` が true で末尾が CR の場合は読み残す
    pub(crate) fn run<K: Sink>(
        self,
        st: &mut CsvState,
        b: &[u8],
        more: bool,
        limit: u32,
        sink: &mut K,
    ) -> usize {
        let mut quoted = st.in_quote();
        self.run_with(st, b, more, limit, sink, &mut quoted)
    }

    /// `run` の、現在フィールドが引用符で始まったか(`quoted`)を外部で保持する版。
    /// 本文をチャンクごとに継続走査する際、前チャンク終了時の値を次チャンクへ引き継ぐ
    /// (閉じ囲み文字の後ろの通常文字でチャンクが分割されても、引用フィールドであることを保つため)
    pub(crate) fn run_with<K: Sink>(
        self,
        st: &mut CsvState,
        b: &[u8],
        more: bool,
        limit: u32,
        sink: &mut K,
        quoted: &mut bool,
    ) -> usize {
        let delim = self.format.delimiter.byte();
        let quote = self.format.quote.byte();
        let base = st.records;
        let n = b.len();
        let mut i = 0;
        while i < n {
            let c = b[i];
            let ends_record = match st.mode {
                Mode::Quoted => {
                    match quote.and_then(|q| memchr(q, &b[i..])) {
                        Some(k) => {
                            i += k + 1;
                            st.mode = Mode::QuotedQuote;
                        }
                        None if quote.is_some() => i = n,
                        // 囲みなしモードでは Quoted 状態にならない
                        None => st.mode = Mode::Plain,
                    }
                    false
                }
                Mode::Plain => {
                    i += memchr3(delim, b'\n', b'\r', &b[i..]).unwrap_or(n - i);
                    if i >= n {
                        break;
                    }
                    if b[i] == delim {
                        sink.field_end(i, *quoted);
                        *quoted = false;
                        st.col = st.col.saturating_add(1);
                        st.mode = Mode::FieldStart;
                        i += 1;
                        false
                    } else {
                        true
                    }
                }
                Mode::FieldStart | Mode::QuotedQuote => {
                    if Some(c) == quote {
                        *quoted = true;
                        st.mode = Mode::Quoted;
                        i += 1;
                        false
                    } else if c == delim {
                        sink.field_end(i, *quoted);
                        *quoted = false;
                        st.col = st.col.saturating_add(1);
                        st.mode = Mode::FieldStart;
                        i += 1;
                        false
                    } else if c == b'\n' || c == b'\r' {
                        true
                    } else {
                        st.mode = Mode::Plain;
                        i += 1;
                        false
                    }
                }
            };
            if ends_record {
                // CR が入力末尾にあり続きが来る可能性がある場合は読み残す
                let Some(end) = Self::eol_end(b, i, more) else {
                    return i;
                };
                sink.field_end(i, *quoted);
                *quoted = false;
                sink.record_end(end);
                i = end;
                st.records += 1;
                st.col = 0;
                st.mode = Mode::FieldStart;
                if st.records - base >= limit {
                    return i;
                }
            }
        }
        // 引用符内の CR も、区切りが CR/LF の間に来ないよう続きがある場合は読み残す
        if more && i == n && n > 0 && b[n - 1] == b'\r' && st.mode == Mode::Quoted {
            return n - 1;
        }
        sink.text_end(i, *quoted);
        i
    }
}

impl Scanner for CsvScanner {
    type State = CsvState;

    fn advance(&self, state: &mut CsvState, text: &str, more: bool) -> usize {
        self.run(state, text.as_bytes(), more, u32::MAX, &mut NoSink)
    }
}

/// 走査中にフィールド終端・レコード終端を受け取るシンク
pub(crate) trait Sink {
    /// フィールドが終了した。`end` は区切り文字または改行の相対位置
    fn field_end(&mut self, _end: usize, _quoted: bool) {}
    /// レコードが終了した。`next` は改行直後の相対位置
    fn record_end(&mut self, _next: usize) {}
    /// 入力末尾に達した(レコード終了で上限停止した場合は呼ばない)
    fn text_end(&mut self, _end: usize, _quoted: bool) {}
}

/// 通知を破棄するシンク(区切り表の走査用)
pub(crate) struct NoSink;

impl Sink for NoSink {}
