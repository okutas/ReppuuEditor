//! 非テキストファイルの判定（実装は `core` 側にあり、既存のパスから参照できるよう再エクスポートしている）。

pub use reppuu_core::{NON_TEXT_PROBE_BYTES, is_non_text};
