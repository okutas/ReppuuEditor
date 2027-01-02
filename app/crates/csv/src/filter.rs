//! 列のフィルタ条件(値一覧・比較演算)の評価、ユニーク値の一覧収集、および絞り込みの適用。

use std::cmp::Ordering;
use std::collections::HashSet;

use reppuu_core::TextBuffer;

use crate::edit::{Control, EditError};
use crate::format::Format;
use crate::reader::Record;
use crate::sortkey::{SortKey, compare_keys, lower_text, number_value, sort_key};
use crate::span::BufRecords;
use crate::value::record_column_value;
use crate::visible::{Visibility, VisibilityBuilder};

/// 値一覧で値を識別する最大長(バイト)。文字境界で切り詰める
pub const VALUE_KEY_BYTES: usize = 1024;

/// 値一覧に収集するユニーク値数の上限
pub const DISTINCT_VALUES_MAX: usize = 10_000;

/// 値の先頭 `VALUE_KEY_BYTES` バイト(文字境界で切り詰める)
pub fn value_key(value: &str) -> &str {
    if value.len() <= VALUE_KEY_BYTES {
        return value;
    }
    let mut end = VALUE_KEY_BYTES;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// 比較演算子
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    Equal,
    NotEqual,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
}

/// 選択した値の集合。値は先頭 `VALUE_KEY_BYTES` バイトで識別する(大文字・小文字を区別)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValueSet {
    keys: HashSet<String>,
    has_empty: bool,
}

impl ValueSet {
    /// `values` は選択した値(長い値は先頭のみ使用し、空文字は無視する)。`has_empty` は「空」を選択したか
    pub fn new<'a>(values: impl IntoIterator<Item = &'a str>, has_empty: bool) -> Self {
        Self {
            keys: values
                .into_iter()
                .filter(|v| !v.is_empty())
                .map(|v| value_key(v).to_string())
                .collect(),
            has_empty,
        }
    }

    /// 選択した値(先頭 `VALUE_KEY_BYTES` バイト。順序は不定)
    pub fn values(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(String::as_str)
    }

    /// 「空」を選択しているか
    pub fn has_empty(&self) -> bool {
        self.has_empty
    }

    /// 値の先頭 `VALUE_KEY_BYTES` バイトが選択に含まれているか
    pub fn contains(&self, value: &str) -> bool {
        if value.is_empty() {
            self.has_empty
        } else {
            self.keys.contains(value_key(value))
        }
    }
}

/// 比較演算子と比較対象値の組
#[derive(Clone, Debug, PartialEq)]
pub struct CompareSpec {
    op: CompareOp,
    operand: String,
    operand_lower: String,
    operand_number: Option<f64>,
}

impl CompareSpec {
    pub fn new(op: CompareOp, operand: &str) -> Self {
        Self {
            op,
            operand: operand.to_string(),
            operand_lower: lower_text(operand).into_owned(),
            operand_number: number_value(operand),
        }
    }

    pub fn op(&self) -> CompareOp {
        self.op
    }

    /// 比較対象値(入力のまま)
    pub fn operand(&self) -> &str {
        &self.operand
    }

    /// 値(フィールドが存在しない場合は None)が条件に一致するか
    fn matches(&self, value: Option<&str>) -> bool {
        let v = value.unwrap_or("");
        if self.operand.is_empty() {
            return match self.op {
                CompareOp::Equal => v.is_empty(),
                CompareOp::NotEqual => !v.is_empty(),
                CompareOp::Contains | CompareOp::StartsWith | CompareOp::EndsWith => true,
                _ => false,
            };
        }
        match self.op {
            CompareOp::Equal => self.equals(v),
            CompareOp::NotEqual => !self.equals(v),
            CompareOp::Contains => lower_text(v).contains(self.operand_lower.as_str()),
            CompareOp::NotContains => !lower_text(v).contains(self.operand_lower.as_str()),
            CompareOp::StartsWith => lower_text(v).starts_with(self.operand_lower.as_str()),
            CompareOp::EndsWith => lower_text(v).ends_with(self.operand_lower.as_str()),
            CompareOp::Greater
            | CompareOp::GreaterEqual
            | CompareOp::Less
            | CompareOp::LessEqual => {
                let Some(ord) = self.order(v) else {
                    return false;
                };
                match self.op {
                    CompareOp::Greater => ord == Ordering::Greater,
                    CompareOp::GreaterEqual => ord != Ordering::Less,
                    CompareOp::Less => ord == Ordering::Less,
                    _ => ord != Ordering::Greater,
                }
            }
        }
    }

    /// 両者が数値形式なら数値として、そうでなければ小文字化した文字列として等しいか判定する
    fn equals(&self, v: &str) -> bool {
        if let (Some(on), Some(vn)) = (self.operand_number, number_value(v)) {
            on == vn
        } else {
            lower_text(v) == self.operand_lower.as_str()
        }
    }

    /// 値と比較対象値の大小を返す。比較対象が数値形式なら数値形式の値のみを数値比較する。
    /// そうでなければ、空でない値を小文字化文字列として比較する
    fn order(&self, v: &str) -> Option<Ordering> {
        if let Some(on) = self.operand_number {
            return number_value(v)?.partial_cmp(&on);
        }
        if v.is_empty() {
            return None;
        }
        Some(lower_text(v).as_ref().cmp(self.operand_lower.as_str()))
    }
}

/// 1 列に対するフィルタ条件
#[derive(Clone, Debug, PartialEq)]
pub enum ColumnCondition {
    /// 選択した値のいずれかと一致する
    Values(ValueSet),
    /// 比較演算子と比較対象値
    Compare(CompareSpec),
}

impl ColumnCondition {
    /// 値(該当列のフィールドが無い場合は None。空として扱う)が条件に一致するか
    pub fn matches(&self, value: Option<&str>) -> bool {
        match self {
            ColumnCondition::Values(set) => set.contains(value.unwrap_or("")),
            ColumnCondition::Compare(spec) => spec.matches(value),
        }
    }
}

/// 列番号(0 始まり)とその列のフィルタ条件
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnFilter {
    pub column: usize,
    pub condition: ColumnCondition,
}

/// 列 `at` の前に `count` 列挿入した後の列番号へ条件を更新する
pub fn shift_filters_for_insert(filters: &mut [ColumnFilter], at: usize, count: usize) {
    for f in filters {
        if f.column >= at {
            f.column += count;
        }
    }
}

/// 列 `at` から `count` 列削除した後の列番号へ条件を更新する。削除列の条件は取り除く
pub fn shift_filters_for_delete(filters: &mut Vec<ColumnFilter>, at: usize, count: usize) {
    filters.retain(|f| f.column < at || f.column >= at + count);
    for f in filters.iter_mut() {
        if f.column >= at {
            f.column -= count;
        }
    }
}

/// レコードが全条件に一致するか(条件が空なら一致)
pub fn record_matches(
    filters: &[ColumnFilter],
    buf: &TextBuffer,
    format: Format,
    record: &Record,
) -> bool {
    filters.iter().all(|f| {
        f.condition
            .matches(record_column_value(buf, format, record, f.column).as_deref())
    })
}

/// フィルタを適用する。全レコードを先頭から走査し、可視フラグを生成する。
/// `keep_first` が true(見出し行固定時)なら、先頭レコードは条件評価せず常に表示する。
/// 進捗(処理レコード数)とキャンセルフラグは `control` で受け取る
pub fn apply_filters(
    buf: &TextBuffer,
    format: Format,
    filters: &[ColumnFilter],
    keep_first: bool,
    control: &Control,
) -> Result<Visibility, EditError> {
    let mut builder = VisibilityBuilder::new();
    for (i, record) in BufRecords::new(buf, format, 0).enumerate() {
        control.step(i + 1)?;
        builder.push((keep_first && i == 0) || record_matches(filters, buf, format, &record));
    }
    Ok(builder.finish())
}

/// 値一覧に表示するユニーク値 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedValue {
    /// 値の先頭 `VALUE_KEY_BYTES` バイト
    pub text: String,
    /// 値が `VALUE_KEY_BYTES` バイトを超え、`text` が先頭部分のみか
    pub truncated: bool,
}

impl CollectedValue {
    /// 一覧に 1 行で表示する文字列。改行(CRLF も 1 文字)を「↵」、タブを「→」へ置換し、切り詰め時は末尾に「…」を付ける
    pub fn display(&self) -> String {
        let mut out = String::with_capacity(self.text.len() + 3);
        let mut chars = self.text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push('↵');
                }
                '\n' => out.push('↵'),
                '\t' => out.push('→'),
                c => out.push(c),
            }
        }
        if self.truncated {
            out.push('…');
        }
        out
    }
}

/// 収集したユニーク値の一覧
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValueCollection {
    /// ユニーク値。ソート順の昇順(空は含めない)
    pub values: Vec<CollectedValue>,
    /// 空の値(フィールド欠損を含む)が存在したか
    pub has_empty: bool,
    /// ユニーク値が `DISTINCT_VALUES_MAX` を超えたか(超えた場合は出現順の先頭 `DISTINCT_VALUES_MAX` 件のみ保持)
    pub overflow: bool,
}

/// 列 `column` の値を収集する。`others` には他列の条件だけを渡す(一致レコードの値のみ収集)。
/// `skip_first` が true(見出し行固定時)なら先頭レコードを除外する。
/// 値の重複判定は先頭 `VALUE_KEY_BYTES` バイトで行う(大文字・小文字を区別)。
/// 上限到達後は新規値を追加せず、空値の有無を確認するため、見つかるか終端まで走査する
pub fn collect_values(
    buf: &TextBuffer,
    format: Format,
    column: usize,
    others: &[ColumnFilter],
    skip_first: bool,
    control: &Control,
) -> Result<ValueCollection, EditError> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut values: Vec<CollectedValue> = Vec::new();
    let mut has_empty = false;
    let mut overflow = false;
    for (i, record) in BufRecords::new(buf, format, 0).enumerate() {
        control.step(i + 1)?;
        if skip_first && i == 0 {
            continue;
        }
        if !record_matches(others, buf, format, &record) {
            continue;
        }
        let value = record_column_value(buf, format, &record, column);
        let v = value.as_deref().unwrap_or("");
        if v.is_empty() {
            has_empty = true;
            if overflow {
                break;
            }
            continue;
        }
        if overflow {
            continue;
        }
        let key = value_key(v);
        if seen.contains(key) {
            continue;
        }
        if values.len() >= DISTINCT_VALUES_MAX {
            overflow = true;
            if has_empty {
                break;
            }
            continue;
        }
        seen.insert(key.to_string());
        values.push(CollectedValue {
            text: key.to_string(),
            truncated: key.len() < v.len(),
        });
    }
    control.check()?;
    let mut keyed: Vec<(SortKey, CollectedValue)> = values
        .into_iter()
        .map(|v| (sort_key(Some(&v.text)), v))
        .collect();
    keyed.sort_by(|a, b| compare_keys(&a.0, &b.0, false));
    Ok(ValueCollection {
        values: keyed.into_iter().map(|(_, v)| v).collect(),
        has_empty,
        overflow,
    })
}
