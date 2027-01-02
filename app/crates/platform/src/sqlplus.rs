//! 起動中のコンソール SQL*Plus へ文字列送信・前面化を行うインターフェース(`SqlPlus`)。
//! OS に依存するコードは持たない。実装は platform-win が行う。

use crate::types::Result;

/// 対象プロセスの識別子(`SqlPlus::find` が返し、`write`・`activate` に渡す)
pub type SqlPlusProcess = u32;

/// SQL*Plus へのインターフェース
pub trait SqlPlus: Send + Sync {
    /// 起動中の SQL*Plus を探す。複数ある場合は起動時刻が最新のものを返す。無ければ None
    fn find(&self) -> Option<SqlPlusProcess>;
    /// 対象コンソールに `text` をキー入力として書き込み、続けて Enter を送信する。失敗時は理由を返す
    fn write(&self, process: SqlPlusProcess, text: &str) -> Result<()>;
    /// 対象コンソールウィンドウを前面化する。失敗時は理由を返す
    fn activate(&self, process: SqlPlusProcess) -> Result<()>;
}
