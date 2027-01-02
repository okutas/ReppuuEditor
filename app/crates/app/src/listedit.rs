//! 設定ページで項目リストを編集するときの共通ヘルパー: 挿入位置と操作後の選択インデックス。
//! 操作可否(上限・境界)は呼び出し側が事前に判定する。

/// `item` を選択中の項目 `selected` の前に挿入する(未選択なら末尾)。戻り値は挿入位置
pub(crate) fn insert_item<T>(items: &mut Vec<T>, selected: Option<usize>, item: T) -> usize {
    let at = selected.unwrap_or(items.len()).min(items.len());
    items.insert(at, item);
    at
}

/// `at` の項目を削除する。戻り値は次の選択インデックス(同じ位置、無ければ 1 つ前、空なら None)
pub(crate) fn remove_item<T>(items: &mut Vec<T>, at: usize) -> Option<usize> {
    items.remove(at);
    items.len().checked_sub(1).map(|last| at.min(last))
}

/// `at` の項目を 1 つ前(`up`)または後ろの項目と入れ替える。戻り値は移動先のインデックス
pub(crate) fn move_item<T>(items: &mut [T], at: usize, up: bool) -> usize {
    let to = if up { at - 1 } else { at + 1 };
    items.swap(at, to);
    to
}
