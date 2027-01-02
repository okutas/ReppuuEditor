//! HTML ヘルプを開くインターフェース(`HelpViewer`)。OS に依存するコードは持たない。
//! 実装は platform-win が行う。

use std::path::Path;

use crate::types::{NativeWindow, Result};

/// HTML ヘルプビューア
pub trait HelpViewer: Send + Sync {
    /// ヘルプファイル `file` を語 `word` で索引検索して開く(見つからなければ索引を開く)。
    /// `single` が true ならプロセス内で 1 つのビューアを使い回し、false なら `owner` のウィンドウごとに別ビューアで開く。
    /// ビューアを使えない・開けない場合はエラー理由を返す
    fn lookup(&self, owner: NativeWindow, file: &Path, word: &str, single: bool) -> Result<()>;
    /// ヘルプファイル `file` の目次を開く(`single` と `owner` は `lookup` と同じ)
    fn contents(&self, owner: NativeWindow, file: &Path, single: bool) -> Result<()>;
    /// 開いているヘルプウィンドウをすべて閉じる(終了前に呼ぶ。未表示なら何もしない)
    fn close_all(&self);
}
