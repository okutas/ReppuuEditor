//! 列の桁揃え: テキストのまま各列の開始桁を揃えるための、列開始桁の配列を算出する。
//!
//! 各行を指定の区切り文字で分割し(囲み文字は考慮しない)、列ごとの最大桁数を求める。
//! 1 列の幅は `COLUMN_WIDTH_MAX` まで。列の開始桁は「前の開始桁 + 前の幅 + `COLUMN_GAP`」。

use memchr::memchr2;
use reppuu_core::ColumnMetric;
use unicode_segmentation::UnicodeSegmentation;

use crate::detect::Sample;

/// 1 列の幅の上限(桁)
pub const COLUMN_WIDTH_MAX: u32 = 40;
/// 列間の幅(区切り文字の 1 桁と余白 1 桁)
pub const COLUMN_GAP: u32 = 2;
/// 計測する列数の上限(列数の多い本文で配列が肥大化するのを防ぐ)
pub const COLUMNS_MAX: usize = 1024;

/// フィールド 1 つの桁数(行頭の桁 0 基準)
fn width_of(field: &str, metric: &dyn ColumnMetric) -> u32 {
    let mut col = 0;
    for g in field.graphemes(true) {
        col += metric.measure(g, col).0;
    }
    col
}

/// 列開始桁の配列(1 列目は 0)。`separator` は区切り文字(TSV はタブ、CSV はカンマ)。
/// サンプル末尾で切れた最後の行は集計しない
pub fn column_starts(sample: &Sample, separator: u8, metric: &dyn ColumnMetric) -> Vec<u32> {
    let text = sample.text.as_str();
    let b = text.as_bytes();
    let mut widths: Vec<u32> = Vec::new();
    let mut at = 0;
    while at < b.len() {
        let (line_end, next, terminated) = match memchr2(b'\n', b'\r', &b[at..]) {
            None => (b.len(), b.len(), false),
            Some(k) => {
                let e = at + k;
                let mut next = e + 1;
                if b[e] == b'\r' && b.get(next) == Some(&b'\n') {
                    next += 1;
                }
                (e, next, true)
            }
        };
        if !terminated && sample.truncated {
            break;
        }
        for (k, field) in text[at..line_end].split(separator as char).enumerate() {
            if k >= COLUMNS_MAX {
                break;
            }
            let w = width_of(field, metric).min(COLUMN_WIDTH_MAX);
            if k >= widths.len() {
                widths.push(w);
            } else {
                widths[k] = widths[k].max(w);
            }
        }
        at = next;
    }
    let mut starts = Vec::with_capacity(widths.len());
    let mut s = 0;
    for w in widths {
        starts.push(s);
        s += w + COLUMN_GAP;
    }
    starts
}

/// 桁 `col` より右にある最も近い列の開始桁。無ければ None(最右列の開始桁以降)
pub fn next_stop(starts: &[u32], col: u32) -> Option<u32> {
    starts.get(starts.partition_point(|&s| s <= col)).copied()
}
