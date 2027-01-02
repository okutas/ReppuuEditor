//! 値型の判定(数値・日付・時刻・文字列・空)、ソートキー比較、および並び替え順序の算出。
//!
//! 数値・日付・時刻としての解釈は比較時のみ行い、本文の表記は書き換えない。

use std::borrow::Cow;
use std::cmp::Ordering;

use reppuu_core::{TextBuffer, reorder_pieces};

use crate::edit::{Control, EditCtx, EditError, PieceSink, emit, record_eol};
use crate::format::Format;
use crate::reader::Record;
use crate::span::BufRecords;
use crate::value::record_column_value;
use crate::visible::Visibility;

/// ソート時に比較するキー値
#[derive(Clone, Debug, PartialEq)]
pub enum SortKey {
    /// 数値(日付・時刻は 1899-12-30 を 0、1 日を 1 としたシリアル値)
    Number(f64),
    /// 文字列(Unicode 小文字化済み)
    Text(Box<str>),
    /// 空文字またはフィールド欠損
    Empty,
}

/// 値(フィールド欠損時は None)をソートキーに分類する
pub fn sort_key(value: Option<&str>) -> SortKey {
    match value {
        None | Some("") => SortKey::Empty,
        Some(v) => match number_value(v) {
            Some(n) => SortKey::Number(n),
            None => SortKey::Text(lower_text(v).into_owned().into_boxed_str()),
        },
    }
}

/// レコード `record` の列 `column` からソートキーを生成する
pub fn record_sort_key(
    buf: &TextBuffer,
    format: Format,
    record: &Record,
    column: usize,
) -> SortKey {
    sort_key(record_column_value(buf, format, record, column).as_deref())
}

/// キー種別の優先順位(小さいほど先)。昇順は 数値→文字列→空、降順は 文字列→数値→空
fn rank(key: &SortKey, descending: bool) -> u8 {
    match (key, descending) {
        (SortKey::Number(_), false) | (SortKey::Text(_), true) => 0,
        (SortKey::Text(_), false) | (SortKey::Number(_), true) => 1,
        (SortKey::Empty, _) => 2,
    }
}

/// ソート順で `a` と `b` を比較する。空は昇順・降順ともに末尾に置く
pub fn compare_keys(a: &SortKey, b: &SortKey, descending: bool) -> Ordering {
    let by_kind = rank(a, descending).cmp(&rank(b, descending));
    if by_kind != Ordering::Equal {
        return by_kind;
    }
    let ord = match (a, b) {
        (SortKey::Number(x), SortKey::Number(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (SortKey::Text(x), SortKey::Text(y)) => x.cmp(y),
        _ => Ordering::Equal,
    };
    if descending { ord.reverse() } else { ord }
}

/// ソート後の順序インデックス配列を求める。`keys` には本文順のソート対象キーを渡す(非表示レコードは除外)。
/// 戻り値の k 番目は、配置先 k 番目に置く元インデックスを表す(安定ソート)。
/// 順序が変わらない場合(要素数 2 未満を含む)は None。キャンセル要求時は `Canceled`
pub fn sort_order(
    keys: &[SortKey],
    descending: bool,
    control: &Control,
) -> Result<Option<Vec<usize>>, EditError> {
    if keys.len() < 2 {
        return Ok(None);
    }
    control.check()?;
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&a, &b| compare_keys(&keys[a], &keys[b], descending));
    control.check()?;
    if order.iter().enumerate().all(|(k, &i)| k == i) {
        Ok(None)
    } else {
        Ok(Some(order))
    }
}

/// 列 `column` の値でレコードを並べ替える置換操作を生成する。
/// `first_start` から `rows` 件を走査し、レコード番号は `first_record` から数える。
/// `hidden` 指定時、非表示レコードはソート対象外として現在位置に残す(表示レコードの位置間でのみ並べ替える)。
/// 各レコードは末尾改行を含めて移動する。対象 2 件未満または順序不変なら何も出力しない。
/// 置換は変更範囲を単一置換にまとめて渡し、進捗更新とキャンセル確認を行う
#[allow(clippy::too_many_arguments)]
pub fn sort_records(
    ctx: &EditCtx,
    first_start: usize,
    first_record: usize,
    rows: usize,
    column: usize,
    descending: bool,
    hidden: Option<&Visibility>,
    control: &Control,
    sink: &mut dyn PieceSink,
) -> Result<(), EditError> {
    // 対象レコードごとの (開始位置, 本体終端, 改行込み終端) とソートキー
    let mut bounds: Vec<(usize, usize, usize)> = Vec::new();
    let mut keys: Vec<SortKey> = Vec::new();
    for (done, rec) in BufRecords::new(ctx.buf, ctx.format, first_start)
        .take(rows)
        .enumerate()
    {
        control.step(done + 1)?;
        if hidden.is_some_and(|v| !v.is_visible(first_record + done)) {
            continue;
        }
        bounds.push((rec.start(), rec.end(), rec.next));
        keys.push(record_sort_key(ctx.buf, ctx.format, &rec, column));
    }
    let Some(order) = sort_order(&keys, descending, control)? else {
        return Ok(());
    };
    let (Some(first), Some(last)) = (bounds.first(), bounds.last()) else {
        return Ok(());
    };
    let base = first.0;
    let text = ctx.buf.slice(base..last.2);
    for b in &mut bounds {
        *b = (b.0 - base, b.1 - base, b.2 - base);
    }
    if let Some((range, new_text)) =
        reorder_pieces(&text, base, &bounds, &order, record_eol(ctx).as_str())
    {
        emit(sink, range, &new_text);
    }
    Ok(())
}

/// Unicode 小文字化した文字列を返す。変換不要な場合はコピーせず借用する
pub(crate) fn lower_text(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|c| c.is_ascii() && !c.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

/// 値が数値・日付・時刻の形式ならその数値を返す(前後の半角スペースとタブは無視)
pub(crate) fn number_value(s: &str) -> Option<f64> {
    let t = s.trim_matches([' ', '\t']);
    if t.is_empty() {
        return None;
    }
    parse_number(t)
        .or_else(|| parse_date_time(t))
        .or_else(|| parse_time(t))
}

fn digits_at(b: &[u8], mut i: usize, out: &mut String) -> usize {
    while i < b.len() && b[i].is_ascii_digit() {
        out.push(b[i] as char);
        i += 1;
    }
    i
}

/// 数値形式: 符号・整数部(3 桁ごとの `,` 可)・小数部・指数部・`%`
fn parse_number(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    let negative = match b.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    let mut int = String::new();
    i = digits_at(b, i, &mut int);
    if b.get(i) == Some(&b',') {
        // 先頭グループは 1〜3 桁、以降のグループはすべて 3 桁
        if int.is_empty() || int.len() > 3 {
            return None;
        }
        while b.get(i) == Some(&b',') {
            let group = b.get(i + 1..i + 4)?;
            if !group.iter().all(u8::is_ascii_digit) {
                return None;
            }
            if b.get(i + 4).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            int.push_str(&s[i + 1..i + 4]);
            i += 4;
        }
    }
    let mut frac = String::new();
    if b.get(i) == Some(&b'.') {
        i = digits_at(b, i + 1, &mut frac);
    }
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    let mut exp = String::new();
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        match b.get(i) {
            Some(b'-') => {
                exp.push('-');
                i += 1;
            }
            Some(b'+') => i += 1,
            _ => {}
        }
        let before = exp.len();
        i = digits_at(b, i, &mut exp);
        if exp.len() == before {
            return None;
        }
    }
    let percent = b.get(i) == Some(&b'%');
    if percent {
        i += 1;
    }
    if i != b.len() {
        return None;
    }
    let text = format!(
        "{}{}.{}e{}",
        if negative { "-" } else { "" },
        if int.is_empty() { "0" } else { &int },
        if frac.is_empty() { "0" } else { &frac },
        if exp.is_empty() { "0" } else { &exp },
    );
    let n: f64 = text.parse().ok()?;
    Some(if percent { n / 100.0 } else { n })
}

/// 1〜2 桁の半角数字
fn small_number(s: &str) -> Option<u32> {
    if (1..=2).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 1970 年 1 月 1 日からの日数
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 日付形式(`2026/12/16`・`2026-12-16`・`2026年12月16日`)。1899-12-30 からの日数
fn parse_date(s: &str) -> Option<f64> {
    let year_text = s.get(..4)?;
    if !year_text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let year: i64 = year_text.parse().ok()?;
    let rest = &s[4..];
    let (month, day) = if let Some(r) = rest.strip_prefix('/') {
        r.split_once('/')?
    } else if let Some(r) = rest.strip_prefix('-') {
        r.split_once('-')?
    } else {
        let (m, d) = rest.strip_prefix('年')?.split_once('月')?;
        (m, d.strip_suffix('日')?)
    };
    let (month, day) = (small_number(month)?, small_number(day)?);
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let days =
        days_from_civil(year, i64::from(month), i64::from(day)) - days_from_civil(1899, 12, 30);
    Some(days as f64)
}

/// 時刻形式(`時:分`・`時:分:秒`)。1 日を 1 とした小数
fn parse_time(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let hour = small_number(parts.next()?)?;
    let minute = small_number(parts.next()?)?;
    let second = match parts.next() {
        Some(p) => small_number(p)?,
        None => 0,
    };
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(f64::from(hour * 3600 + minute * 60 + second) / 86_400.0)
}

/// 日付、または日付と時刻(半角スペース 1 つ以上で区切る)
fn parse_date_time(s: &str) -> Option<f64> {
    match s.split_once(' ') {
        None => parse_date(s),
        Some((date, time)) => {
            let time = time.trim_start_matches(' ');
            Some(parse_date(date)? + parse_time(time)?)
        }
    }
}
