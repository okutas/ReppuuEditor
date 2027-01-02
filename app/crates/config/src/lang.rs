//! UI 言語と文字列テーブル。実体は `reppuu-lang` に置き、ここから再公開する
//! (config 内の `crate::lang::…` や `reppuu_config::tr` などの既存呼び出しを維持するため)。

pub use reppuu_lang::*;

#[cfg(test)]
#[path = "../../../test/config/unit/lang/tests.rs"]
mod tests;
