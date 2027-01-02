//! ファイル名のソート規則。

/// 名前を並べ替えるときのソートキー。大小を区別しない順（小文字化した名前）で比較し、同じなら元の名前の順になる。
/// キー同士を `cmp` で比較して並べ替える
pub(crate) fn name_sort_key(name: &str) -> (String, String) {
    (name.to_lowercase(), name.to_string())
}
