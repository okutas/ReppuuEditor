//! 表の行番号とレコード番号の相互変換。
//!
//! 表の行は可視レコードだけを数えた番号。絞り込んでいないとき(可視フラグが無いとき)は、
//! 表の行番号 = レコード番号。現在セル・範囲・表示位置は表の行で保持し、本文位置・レコード開始位置との変換、
//! 表操作に渡すレコード、行番号帯・ステータスバー・行ジャンプのレコード番号は、ここを通して変換する。

use reppuu_csv::{RecordCount, RecordIndex, Visibility};

/// 表の行 `row` のレコードの番号。空の行(見える数の行)以降は、レコードの数から続く番号
pub(crate) fn record_of_row(marks: Option<&Visibility>, row: usize) -> usize {
    match marks {
        None => row,
        Some(v) => v
            .record_of_row(row)
            .unwrap_or_else(|| v.record_count() + (row - v.visible_count().min(row))),
    }
}

/// レコード `record` の表の行の番号。隠れているレコードは、その後ろで最初に見えるレコードの行
/// (無ければ空の行)。レコードの数以降は空の行
pub(crate) fn row_of_record(marks: Option<&Visibility>, record: usize) -> usize {
    match marks {
        None => record,
        Some(v) => v.visible_before(record),
    }
}

/// レコード索引を表の行番号でアクセスできるようにラップしたもの。
/// 件数・開始位置・位置からの番号検索をすべて表の行番号で扱う。
/// 絞り込んでいないときはレコード番号と同一
pub(crate) struct RowIndex<'a> {
    raw: &'a RecordIndex<'a>,
    marks: Option<&'a Visibility>,
}

impl<'a> RowIndex<'a> {
    pub(crate) fn new(raw: &'a RecordIndex<'a>, marks: Option<&'a Visibility>) -> Self {
        Self { raw, marks }
    }

    /// 絞り込みフラグを使わない生の索引(レコード番号ベース)
    pub(crate) fn raw(&self) -> &RecordIndex<'a> {
        self.raw
    }

    /// 表の行数(空行を含まない。未計測なら概算値とフラグ)。絞り込み中は可視レコード数
    pub(crate) fn count(&self) -> RecordCount {
        let all = self.raw.count();
        match self.marks {
            None => all,
            Some(v) => RecordCount {
                value: v.visible_count() as u64,
                exact: all.exact,
            },
        }
    }

    /// レコード数(絞り込みに関わらない。未計測なら概算値とフラグ)
    pub(crate) fn records(&self) -> RecordCount {
        self.raw.count()
    }

    /// 表の行 `row` のレコードの番号
    pub(crate) fn record_of_row(&self, row: usize) -> usize {
        record_of_row(self.marks, row)
    }

    /// レコードの番号 `record` の表の行の番号
    pub(crate) fn row_of_record(&self, record: usize) -> usize {
        row_of_record(self.marks, record)
    }

    /// 表の行 `row` のレコードの始まりの位置。レコードが無い・まだ数えていない所にあるときは None
    pub(crate) fn start(&self, row: u64) -> Option<usize> {
        self.raw.start(self.record_of_row(row as usize) as u64)
    }

    /// 位置 `pos` を含むレコードの表の行番号。遠くて引けないときは None
    pub(crate) fn of(&self, pos: usize) -> Option<u64> {
        self.raw
            .of(pos)
            .map(|r| self.row_of_record(r as usize) as u64)
    }
}
