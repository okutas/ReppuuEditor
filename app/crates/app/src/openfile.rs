//! ファイルの開き先の決定と同一性判定。OS 非依存の純粋なロジック(ファイル ID を問い合わせる
//! `FileIdentity::of` のみ `FileStore` 経由で OS に問い合わせる)。
//!
//! オープン要求ごとに、(1) 同じファイルを開いているウィンドウがあればそれを前面に出す、
//! (2) 無ければ依頼元ウィンドウが空ならそこで開く、(3) それ以外は新しいウィンドウで開く。

use std::path::{Path, PathBuf};

use reppuu_config::same_path;
use reppuu_core::{CharCode, OpenMode};
use reppuu_platform::{FileId, FileStore};

/// 一度に開く件数の上限 `max`(設定。「開く」の複数選択・ドロップ・起動引数)で切り詰める。切り捨てた件数を返す
pub(crate) fn limit_open_count<T>(items: &mut Vec<T>, max: usize) -> usize {
    let dropped = items.len().saturating_sub(max);
    items.truncate(max);
    dropped
}

/// ファイルの開き先
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenPlace {
    /// 既存のウィンドウを前面に出す
    Existing,
    /// 依頼元ウィンドウで開く
    Current,
    /// 新しいウィンドウで開く
    New,
}

/// 開き先を決定する。`found` は同一ファイルを開いているウィンドウがあるか、
/// `allow_current` は依頼元ウィンドウが空なら再利用してよい要求か(外部からの要求は不可)、
/// `current_is_empty` は依頼元ウィンドウが現在空かを示す
pub(crate) fn decide_place(found: bool, allow_current: bool, current_is_empty: bool) -> OpenPlace {
    if found {
        OpenPlace::Existing
    } else if allow_current && current_is_empty {
        OpenPlace::Current
    } else {
        OpenPlace::New
    }
}

/// すでに開いているウィンドウへ明示的な文字コード指定でオープン要求が来た際、警告表示する文字コード。
/// 利用者の明示指定でない場合(履歴由来・自動判定)や、現在の文字コードと同じ場合は None
pub(crate) fn code_to_warn(mode: OpenMode, explicit: bool, current: CharCode) -> Option<CharCode> {
    match mode {
        OpenMode::Code(c) if explicit && c != current => Some(c),
        _ => None,
    }
}

/// ファイルの同一性判定に使う情報
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    /// 絶対パス文字列(ファイルシステムへ問い合わせずに生成)
    pub text: String,
    /// ファイル ID(ファイル不在・取得不可時は None)
    pub id: Option<FileId>,
    /// `canonicalize` 結果(ID が取得できた場合は算出しない。未取得かつ解決失敗時は None)
    pub canonical: Option<PathBuf>,
}

impl FileIdentity {
    /// `path` の同一性情報を OS に問い合わせて生成する(ネットワークパスでは待機が発生することがある)
    pub(crate) fn of(store: &dyn FileStore, path: &Path) -> Self {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let id = store.file_id(&abs).ok().flatten();
        let canonical = if id.is_none() {
            std::fs::canonicalize(&abs).ok()
        } else {
            None
        };
        Self {
            text: abs.to_string_lossy().into_owned(),
            id,
            canonical,
        }
    }
}

/// 同一ファイルか判定する。優先順位: (1) 両方の ID が取れれば ID 比較、
/// (2) 両方の `canonicalize` 結果があればその比較、(3) 絶対パス文字列の比較(大文字小文字と `/`・`\` の違いは無視)
pub(crate) fn same_identity(a: &FileIdentity, b: &FileIdentity) -> bool {
    if let (Some(x), Some(y)) = (&a.id, &b.id) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (&a.canonical, &b.canonical) {
        return x == y;
    }
    same_path(&a.text, &b.text)
}

#[cfg(test)]
#[path = "../../../test/app/unit/openfile/tests.rs"]
mod tests;
