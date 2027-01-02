//! 本文の一部を編集したときに、解析結果が変わるレコード範囲と、その範囲内のレコード数を求める。
//!
//! 解析ロジックの二重実装を避けるため、区切り表と同じコンポーネント(`CsvScanner`)を使用する。

use reppuu_syntax::TextSource;

use crate::format::Format;
use crate::scanner::{CsvScanner, CsvState};
use crate::table::LOOKUP_LIMIT;

/// 編集範囲より後ろの本文を最初に読む長さ(バイト)。同期しなければ 8 倍ずつ `LOOKUP_LIMIT` まで広げる
const FIRST_WINDOW: usize = 4096;

/// 編集によって影響を受けるレコード範囲
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditSpan {
    /// 編集前後で、どちらも初めてレコード開始位置として一致する位置。
    /// 編集範囲の後ろの本文の先頭からのバイト数。これより後ろのレコード区切りは不変
    pub tail_sync: usize,
    /// 編集前の本文において、範囲先頭を含むレコード開始から `tail_sync` 手前までに始まるレコード数
    pub old_records: u32,
    /// 編集後の本文において、同範囲(`tail_sync` 手前まで)に始まるレコード数
    pub new_records: u32,
}

/// 編集前または編集後の本文を、レコード開始位置の列として読み進める補助構造体
struct Side {
    scanner: CsvScanner,
    /// 範囲先頭から「置換文字列 + 後続本文」を連結した文字列
    text: String,
    state: CsvState,
    pos: usize,
    /// 先頭がレコード開始位置であり、まだ出力していない場合の位置
    head_pending: Option<usize>,
    /// 置換文字列の長さ
    prefix: usize,
    /// 後続本文として読み込んだ長さ
    window: usize,
    /// 後続本文が本文末尾まで到達しているか
    at_end: bool,
    /// 末尾位置を既に出力したか
    end_yielded: bool,
    /// 集計済みのレコード開始数(現在の候補 `held` は含めない)
    counted: u32,
    /// 現在の候補。後続本文の先頭からのバイトオフセット
    held: Option<usize>,
}

impl Side {
    /// `after_cr` は、開始直前の CR が改行であり、先頭の LF をその改行の一部(CRLF)として扱うか
    fn new(
        scanner: CsvScanner,
        start: CsvState,
        after_cr: bool,
        changed: &str,
        tail: &str,
        at_end: bool,
    ) -> Self {
        let mut text = String::with_capacity(changed.len() + tail.len());
        text.push_str(changed);
        text.push_str(tail);
        let skip_lf = after_cr && text.starts_with('\n');
        let mut side = Self {
            scanner,
            text,
            state: CsvState {
                records: 0,
                ..start
            },
            pos: usize::from(skip_lf),
            head_pending: start.at_record_start().then_some(usize::from(skip_lf)),
            prefix: changed.len(),
            window: tail.len(),
            at_end,
            end_yielded: false,
            counted: 0,
            held: None,
        };
        side.fetch();
        side
    }

    /// 次のレコード開始位置(`text` 先頭基準)。無ければ None
    fn raw_next(&mut self) -> Option<usize> {
        if let Some(head) = self.head_pending.take() {
            return Some(head);
        }
        if self.pos >= self.text.len() {
            return None;
        }
        let before = self.state.records;
        let used = self
            .scanner
            .advance_records(&mut self.state, &self.text[self.pos..], 1);
        if self.state.records > before {
            self.pos += used;
            Some(self.pos)
        } else {
            self.pos = self.text.len();
            None
        }
    }

    /// 置換文字列より後ろにある次の候補を取得する。手前のレコード開始位置はカウントする
    fn fetch(&mut self) {
        let len = self.text.len();
        self.held = loop {
            match self.raw_next() {
                Some(o) if o < self.prefix => self.counted += 1,
                // 読み込み窓の末尾ちょうどで終わるレコードは、後続文字次第で位置が変わるため使わない
                Some(o) if o == len && !self.at_end => break None,
                Some(o) => {
                    let t = o - self.prefix;
                    self.end_yielded |= t == self.window;
                    break Some(t);
                }
                None => {
                    // 本文末尾はレコード開始位置と同様に同期点とみなす
                    if self.at_end && !self.end_yielded {
                        self.end_yielded = true;
                        break Some(self.window);
                    }
                    break None;
                }
            }
        };
    }

    /// 現在の候補をカウントして次の候補へ進む
    fn advance(&mut self) {
        if self.held.is_some() {
            self.counted += 1;
        }
        self.fetch();
    }
}

/// 本文の範囲 `s..e` を `inserted` に置換したときに影響するレコード範囲を求める。
///
/// - `start`: 位置 `s`(CR と LF の間ではない)でのスキャナ状態
/// - `after_cr`: `s` の直前が CR かどうか。引用符外の CR(`start` がレコード開始状態)で、
///   編集後の `s` が LF で始まる場合は CRLF の続きとして扱い、`s` ではなく LF の後ろを開始位置にする。
///   編集前の `s` が LF で始まること(`s` が CR/LF の間)は無い前提(呼び出し側で `s` を 1 バイト戻す)
/// - `removed`: 編集前の `s..e`
/// - `tail`: 編集前の `e..`(編集前後で共通の後続本文)の読み取りソース。位置 0 が `e` に対応し、
///   必要な分だけ `read` で取得する
/// - `reaches_end`: `tail` の終端が本文末尾に達しているか
///
/// 編集前は `start` から `removed + tail`、編集後は `start` から `inserted + tail` を読む。
/// 両者がともにレコード開始状態となる最小の `tail` オフセットを `tail_sync` とする
/// (CRLF は 1 つの改行で、開始位置は LF の直後。`start` がレコード開始なら置換文字列先頭も開始位置)。
/// `reaches_end` が true なら `tail` 末尾も同期点とみなす。探索は先頭から `LOOKUP_LIMIT` バイトまでとし、
/// 同期しなければ None を返す。
/// レコード数は、`s` を含むレコードの先頭(`s` が開始位置なら `s`)から `tail_sync` 手前までに始まるものを数える。
/// 本文末尾の改行の後ろにはレコードは存在しない
pub fn edit_span(
    format: Format,
    start: CsvState,
    after_cr: bool,
    removed: &str,
    inserted: &str,
    tail: &(impl TextSource + ?Sized),
    reaches_end: bool,
) -> Option<EditSpan> {
    let scanner = CsvScanner::new(format);
    let limit = tail.len().min(LOOKUP_LIMIT);
    let mut window = limit.min(FIRST_WINDOW);
    loop {
        let cut = tail.align_down(window);
        let at_end = reaches_end && cut == tail.len();
        let part = tail.read(0, cut);
        let mut old = Side::new(scanner, start, false, removed, &part, at_end);
        let mut new = Side::new(scanner, start, after_cr, inserted, &part, at_end);
        // 小さい方の候補を進めて、同じ位置に同期するまで追う
        while let (Some(a), Some(b)) = (old.held, new.held) {
            if a == b {
                // 範囲先頭がレコード途中なら、それを含むレコード 1 件分を加算する
                let head = u32::from(!start.at_record_start());
                return Some(EditSpan {
                    tail_sync: a,
                    old_records: old.counted + head,
                    new_records: new.counted + head,
                });
            }
            if a < b {
                old.advance();
            } else {
                new.advance();
            }
        }
        if window >= limit {
            return None;
        }
        window = (window * 8).min(limit);
    }
}
