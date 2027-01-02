//! レコード区切り表: 本文 4KB ごとに、スキャン状態と直前の区切りから終了したレコード数を保持する。
//!
//! 配置・編集後の更新・再走査・バックグラウンド走査結果の適用は、色分け用の状態区切り表と同じ仕組み
//! (`reppuu_syntax::StateTable`)を共有し、状態型のみ異なる。本モジュールでは次を提供する。
//! - バイト位置 → その位置のスキャン状態
//! - レコード数(未完了時は推定値)
//! - レコード番号 ↔ バイト位置
//!
//! 累計レコード数は各区切りに持たせず、区切りごとの増分を先頭から合算する(編集時の後続更新を避けるため)。

use reppuu_syntax::{
    CountEvent, Mark, StateTable, TAIL_SLACK, TableState, TextSource, count, recount,
};

use crate::scanner::{CsvScanner, CsvState};

/// レコード区切り表
pub type CsvTable = StateTable<CsvState>;

/// 位置からレコード番号を引く際、検証済み区切りから走査してよい最大距離(バイト)。超過時は None
pub const LOOKUP_LIMIT: usize = 1024 * 1024;

/// レコード数
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordCount {
    pub value: u64,
    /// 本文末尾まで走査完了した正確な値か(false なら進捗割合から外挿した推定値)
    pub exact: bool,
}

/// 未検証範囲をすべて再走査し、表を完了状態にする。UI スレッドで一括実行が許容されない箇所では使わない
/// (バックグラウンド走査では `recount` を分割して呼ぶ)
pub fn settle_table(table: &mut CsvTable, scanner: &CsvScanner, src: &dyn TextSource) {
    let mut events: Vec<CountEvent<CsvState>> = Vec::new();
    {
        let (start, old) = table.work();
        recount(scanner, src, start, old, usize::MAX, &|| false, &mut |e| {
            events.push(e);
        });
    }
    for e in events {
        table.apply(e);
    }
}

/// 本文全体を走査して構築した表(完了状態)
pub fn build_table(scanner: &CsvScanner, src: &dyn TextSource) -> CsvTable {
    let mut table = CsvTable::new();
    settle_table(&mut table, scanner, src);
    table
}

/// 本文の `start..end_old`(編集前の位置)を長さ変化 `delta` バイトで置換した後の表更新。
/// 前後 1 バイトずつ広げて無効化する。区切り直前が CR で置換先頭が LF の場合や、
/// 置換末尾が CR で直後が LF の場合に CRLF が分断されて誤カウントされるのを防ぐため、
/// 該当区切りを未検証状態に戻して再走査で正しく解析し直す
pub fn edit_table(table: &mut CsvTable, start: usize, end_old: usize, delta: isize) {
    table.edit(start.saturating_sub(1), end_old.saturating_add(1), delta);
}

/// 位置 `limit` 以下の区切りにおけるレコード数の合計
fn records_through(marks: &[Mark<CsvState>], limit: usize) -> u64 {
    let n = marks.partition_point(|m| m.pos <= limit);
    marks[..n].iter().map(|m| u64::from(m.scan.records)).sum()
}

/// 位置 `pos`(行頭または文字境界。CR と LF の間ではない)でのスキャン状態。
/// 直前の検証済み区切りから走査する。戻り値の `records` はその区切りからの増分
pub fn state_at(
    table: &CsvTable,
    scanner: &CsvScanner,
    src: &dyn TextSource,
    pos: usize,
) -> CsvState {
    let mark = table.nearest(pos);
    let (mut at, mut st) = (mark.pos, mark.scan);
    st.start_segment();
    count(scanner, src, &mut at, &mut st, pos, true, &mut |_, _| true);
    st
}

/// レコード数を返す。走査未完了の場合は推定値
pub fn record_count(table: &CsvTable, scanner: &CsvScanner, src: &dyn TextSource) -> RecordCount {
    let len = src.len();
    if len == 0 {
        return RecordCount {
            value: 0,
            exact: true,
        };
    }
    let verified = table.verified_to();
    let through = records_through(table.marks(), verified);
    let mark = table.nearest(verified);
    if verified + TAIL_SLACK >= len {
        // 最後の区切りから本文末尾までを走査する
        let (mut at, mut st) = (mark.pos, mark.scan);
        st.start_segment();
        count(scanner, src, &mut at, &mut st, len, true, &mut |_, _| true);
        let ended = through + u64::from(st.records);
        let value = if st.at_record_start() {
            ended
        } else {
            ended + 1
        };
        return RecordCount { value, exact: true };
    }
    // 走査済み区間の割合から外挿する(末尾レコード分として 1 加算)
    let value = if mark.pos == 0 {
        1
    } else {
        u64::try_from(u128::from(through) * len as u128 / mark.pos as u128)
            .unwrap_or(u64::MAX)
            .saturating_add(1)
    };
    RecordCount {
        value,
        exact: false,
    }
}

/// レコード `number`(0 始まり)の開始位置。未走査範囲にあるかレコードが存在しない場合は None
pub fn record_start(
    table: &CsvTable,
    scanner: &CsvScanner,
    src: &dyn TextSource,
    number: u64,
) -> Option<usize> {
    let len = src.len();
    if number == 0 {
        return (len > 0).then_some(0);
    }
    let marks = &table.marks()[..table
        .marks()
        .partition_point(|m| m.pos <= table.verified_to())];
    // 終了レコード数が number に達する区間の手前の区切りを探す
    let (mut cum, mut prev) = (0u64, Mark::<CsvState>::origin());
    let mut end = None;
    for m in marks {
        let after = cum + u64::from(m.scan.records);
        if after >= number {
            end = Some(m.pos);
            break;
        }
        (cum, prev) = (after, *m);
    }
    let end = match end {
        Some(e) => e,
        // 区切りより後ろ(本文末尾まで)を参照できるのは走査完了時のみ
        None if table.verified_to() + TAIL_SLACK >= len => len,
        None => return None,
    };
    let mut st = prev.scan;
    st.start_segment();
    let want = u32::try_from(number - cum).ok()?;
    let used = scanner.advance_records(&mut st, &src.read(prev.pos, end), want);
    let start = prev.pos + used;
    (st.records >= want && start < len).then_some(start)
}

/// 位置 `pos` を含むレコード番号(0 始まり)。検証済み区切りから `LOOKUP_LIMIT` 超離れている場合は None。
/// `pos` は行頭または文字境界(CR と LF の間ではない)。レコード先頭位置はそのレコード番号になる
pub fn record_of(
    table: &CsvTable,
    scanner: &CsvScanner,
    src: &dyn TextSource,
    pos: usize,
) -> Option<u64> {
    let mark = table.nearest(pos);
    if pos - mark.pos > LOOKUP_LIMIT {
        return None;
    }
    let before = records_through(table.marks(), mark.pos);
    let st = state_at(table, scanner, src, pos);
    Some(before + u64::from(st.records))
}
