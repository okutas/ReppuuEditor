//! 桁計算に必要な最小インターフェースと、位置⇔桁の変換。
//! 桁の決め方(あいまい幅など)は view が持つので、core はトレイトを通して使う。
//! 超長い行(区間に分けた行。`segments.rs`)は、区間の情報から求める。普通の行と結果は同じ。

use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;

/// 書記素の桁数を返すトレイト(view の `Columns` が実装する)
pub trait ColumnMetric {
    /// 書記素1つの (桁数, タブか)。`col` はその開始桁(タブの計算に使う)。
    /// タブか = 幅が開始桁で決まる字(タブと、桁をそろえるために広げた区切り文字)
    fn measure(&self, grapheme: &str, col: u32) -> (u32, bool);

    /// 列の桁揃えを無効にした計測器。桁揃えを持つ場合のみ Some(持たなければ自身をそのまま使う)
    fn unaligned(&self) -> Option<&dyn ColumnMetric> {
        None
    }
}

/// 区間に分けた長い行を数えるときの数え方。区間の情報が、タブ幅の倍数で進むタブを前提にしているため、
/// 桁そろえは使わない
pub(crate) fn long_line_metric(metric: &dyn ColumnMetric) -> &dyn ColumnMetric {
    metric.unaligned().unwrap_or(metric)
}

/// 行頭から数えた、文字列全体の桁数(区間を使わない計算)
pub(crate) fn naive_total_cols(text: &str, metric: &dyn ColumnMetric) -> u32 {
    let mut col = 0;
    for g in text.graphemes(true) {
        col += metric.measure(g, col).0;
    }
    col
}

/// 行頭から数えた `pos_at_x`(区間を使わない計算)。行頭からのバイト位置を返す
pub(crate) fn naive_pos_at_x(
    text: &str,
    metric: &dyn ColumnMetric,
    target: f64,
    nearest: bool,
) -> usize {
    let target = target.max(0.0);
    let mut col = 0;
    for (i, g) in text.grapheme_indices(true) {
        let w = metric.measure(g, col).0;
        if target < f64::from(col + w) {
            // 半分より右なら後ろ
            let after = nearest && target - f64::from(col) >= f64::from(w) / 2.0;
            return if after { i + g.len() } else { i };
        }
        col += w;
    }
    text.len()
}

/// 行 `line` の全体の桁数
pub fn total_cols(buf: &TextBuffer, metric: &dyn ColumnMetric, line: usize) -> u32 {
    let start = buf.line_start(line);
    if let Some(l) = buf.long_line(start) {
        return l.total_cols();
    }
    naive_total_cols(&buf.slice(start..buf.line_end(line)), metric)
}

/// 行 `line` の先頭から位置 `pos` までの桁(0から)。`pos` が行の外なら、行末の桁
pub fn col_at(buf: &TextBuffer, metric: &dyn ColumnMetric, line: usize, pos: usize) -> u32 {
    let start = buf.line_start(line);
    let end = buf.line_end(line).min(pos).max(start);
    if let Some(l) = buf.long_line(start) {
        return l.col_at(buf, metric, end - start);
    }
    naive_total_cols(&buf.slice(start..end), metric)
}

/// 行 `line` の桁 `target` にある位置。全角文字の途中の桁は、その文字の左。
/// `nearest` が true(マウスのクリック)なら、文字の右半分はその文字の後ろ。
/// 行末より右なら行末(改行の手前)
pub fn pos_at_col(
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    line: usize,
    target: u32,
    nearest: bool,
) -> usize {
    pos_at_x(buf, metric, line, f64::from(target), nearest)
}

/// 行 `line`・桁 `col` に近い位置。再読み込み時にキャレットを元の行・桁へ戻すのに使う。
/// 行が無くなっていれば最後の行、桁が行末より右なら行末
pub fn pos_near(buf: &TextBuffer, metric: &dyn ColumnMetric, line: usize, col: u32) -> usize {
    let line = line.min(buf.len_lines() - 1);
    pos_at_col(buf, metric, line, col, false)
}

/// UTF-8 の文字の先頭のバイト(続きのバイトでない)
fn is_char_start(b: u8) -> bool {
    b & 0xC0 != 0x80
}

/// 行 `line` の先頭から位置 `pos` までの文字(Rust の `char`)の数(0から)。履歴のキャレットの桁に使う。
/// フォント・タブ幅・あいまい幅が変わっても変わらない数え方。
/// チャンクをたどって先頭バイトを数えるだけで、文字列を作らない(超長い行でも、`pos` までの長さに比例する軽さ)。
/// `pos` が行の外なら、行末までの数
pub fn char_col_at(buf: &TextBuffer, line: usize, pos: usize) -> u32 {
    let start = buf.line_start(line);
    let end = buf.line_end(line).min(pos).max(start);
    let mut count = 0usize;
    let mut ci = buf.chunk_index_at(start);
    while let (Some(chunk_start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
        if chunk_start >= end {
            break;
        }
        let bytes = text.as_bytes();
        let a = start.max(chunk_start) - chunk_start;
        let b = end.min(chunk_start + bytes.len()) - chunk_start;
        if a < b {
            count += bytes[a..b].iter().filter(|&&x| is_char_start(x)).count();
        }
        ci += 1;
    }
    count.min(u32::MAX as usize) as u32
}

/// 行 `line` の先頭から `chars` 文字進んだ位置。行末(改行の手前)を越えたら行末。
/// 行の残り全体は歩かない(`chars` 文字ぶんだけ)。履歴のキャレットを戻すのに使う
pub fn pos_at_char_col(buf: &TextBuffer, line: usize, chars: u32) -> usize {
    let start = buf.line_start(line);
    let end = buf.line_end(line);
    let mut remaining = chars as usize;
    let mut ci = buf.chunk_index_at(start);
    while let (Some(chunk_start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) {
        if chunk_start >= end {
            break;
        }
        let bytes = text.as_bytes();
        let a = start.max(chunk_start) - chunk_start;
        let b = end.min(chunk_start + bytes.len()) - chunk_start;
        if a < b {
            let piece = &bytes[a..b];
            let n = piece.iter().filter(|&&x| is_char_start(x)).count();
            if remaining < n {
                // この中に目的の文字がある: remaining 番目の文字の先頭を探す
                for (i, &x) in piece.iter().enumerate() {
                    if is_char_start(x) {
                        if remaining == 0 {
                            return chunk_start + a + i;
                        }
                        remaining -= 1;
                    }
                }
            }
            remaining -= n;
        }
        ci += 1;
    }
    end
}

/// 行 `line`・`chars` 文字目に近い位置。行が無くなっていれば最後の行、文字数が行末を越えていれば行末
/// (`pos_near` の文字数版。履歴復元・起動引数の行/桁指定・再読み込みに使う)
pub fn pos_near_chars(buf: &TextBuffer, line: usize, chars: u32) -> usize {
    let line = line.min(buf.len_lines() - 1);
    pos_at_char_col(buf, line, chars)
}

/// `pos_at_col` の、桁を小数で指定する版(マウスの位置を桁にした値)
pub fn pos_at_x(
    buf: &TextBuffer,
    metric: &dyn ColumnMetric,
    line: usize,
    target: f64,
    nearest: bool,
) -> usize {
    let start = buf.line_start(line);
    if let Some(l) = buf.long_line(start) {
        return start + l.pos_at_x(buf, metric, target, nearest);
    }
    let end = buf.line_end(line);
    start + naive_pos_at_x(&buf.slice(start..end), metric, target, nearest)
}

#[cfg(test)]
#[path = "../../../test/core/unit/columns/test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "../../../test/core/unit/columns/tests.rs"]
mod tests;
