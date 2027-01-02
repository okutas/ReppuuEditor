//! 検索場所（フォルダ）欄の解析。

use std::path::{Component, Path, PathBuf};

use super::fields::split_fields;

/// 欄内のフォルダ区切り文字
const PLACE_SEPARATOR: char = ';';

/// 検索場所欄のエラー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacesError {
    /// フォルダが 1 つも指定されていない
    Empty,
    /// 引用符が閉じていない
    UnclosedQuote,
    /// 相対パスだが、基準となる文書のフォルダが無い
    NeedsBase,
}

/// 入力文字列をフォルダのリストに変換する（記述順を維持）。
/// 相対パスは `base`（現在の文書のフォルダ）を基準に解決し、`.` と `..` を正規化する
pub fn parse_places(field: &str, base: Option<&Path>) -> Result<Vec<PathBuf>, PlacesError> {
    let items =
        split_fields(field, |c| c == PLACE_SEPARATOR).map_err(|_| PlacesError::UnclosedQuote)?;
    let mut out = Vec::new();
    for item in &items {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let path = Path::new(item);
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.ok_or(PlacesError::NeedsBase)?.join(path)
        };
        out.push(normalize(&full));
    }
    if out.is_empty() {
        return Err(PlacesError::Empty);
    }
    Ok(out)
}

/// 存在しない、またはフォルダではない最初の検索場所を返す
pub fn first_invalid_place(places: &[PathBuf]) -> Option<&Path> {
    places.iter().map(PathBuf::as_path).find(|p| !p.is_dir())
}

/// `.` を除去し、`..` で直前のディレクトリを取り除く（ファイルシステムにはアクセスしない）
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(Component::ParentDir.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
