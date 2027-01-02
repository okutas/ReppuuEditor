//! 同名の C/C++ ヘッダー・ソースを切り替えて開くルール(UI を持たない純粋な関数): 使用可否と探索順。
//! 同一フォルダーのみを探索する。拡張子は大文字・小文字を区別しない。開く処理自体は「開く(O)」と同じ経路(ウィンドウ側)を使う。

use std::path::{Path, PathBuf};

/// ソースの拡張子(探す順)
const SOURCE_EXTENSIONS: [&str; 6] = ["c", "cpp", "cxx", "cc", "cp", "c++"];
/// ヘッダーの拡張子(探す順)
const HEADER_EXTENSIONS: [&str; 6] = ["h", "hpp", "hxx", "hh", "hp", "h++"];

/// 文書の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    /// ソース(探す相手はヘッダー)
    Source,
    /// ヘッダー(探す相手はソース)
    Header,
}

/// 拡張子 `ext` が `list` のどれか(大文字小文字は区別しない)
fn in_list(ext: &str, list: &[&str]) -> bool {
    list.iter().any(|known| ext.eq_ignore_ascii_case(known))
}

/// 文書のパスの種類。拡張子がソースでもヘッダーでもなければ None(コマンドは使えない)
pub(crate) fn source_kind(path: &Path) -> Option<SourceKind> {
    let ext = path.extension()?.to_str()?;
    if in_list(ext, &SOURCE_EXTENSIONS) {
        Some(SourceKind::Source)
    } else if in_list(ext, &HEADER_EXTENSIONS) {
        Some(SourceKind::Header)
    } else {
        None
    }
}

/// 同じフォルダーの、同じ名前(拡張子を除く)のファイルを、`exists` が真を返す最初のものにする。
/// ソースならヘッダーの拡張子を、ヘッダーならソースの拡張子を、この順に試す。拡張子がソースでもヘッダーでもなければ
/// None(使えない)。見つからなければ、探した相手の種類を持つ Err(ソースの文書なら `Header`)
pub(crate) fn find_counterpart(
    path: &Path,
    exists: impl Fn(&Path) -> bool,
) -> Option<Result<PathBuf, SourceKind>> {
    let (wanted, extensions) = match source_kind(path)? {
        SourceKind::Source => (SourceKind::Header, &HEADER_EXTENSIONS),
        SourceKind::Header => (SourceKind::Source, &SOURCE_EXTENSIONS),
    };
    Some(
        extensions
            .iter()
            .map(|ext| path.with_extension(ext))
            .find(|candidate| exists(candidate))
            .ok_or(wanted),
    )
}

#[cfg(test)]
#[path = "../../../test/app/unit/headersrc/tests.rs"]
mod tests;
