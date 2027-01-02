//! タグ名の照合。完全一致・前方一致・部分一致と、大文字小文字の区別。
//!
//! 区別しない場合の比較方法は検索照合器と同じ（全角英字・ラテン文字も同一視する）。
//! ラウンドトリップしない SJIS の符号を表す文字は、本来の文字へ読み替えて比較する。

use crate::matcher::{Matcher, SearchOptions};

use super::charset::fold_special;

/// 名前の照合方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagMatch {
    /// 名前がキーワードと完全一致
    Exact,
    /// 名前がキーワードで始まる
    Prefix,
    /// 名前がキーワードを含む
    Contains,
}

/// 検索キーワードと照合条件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagQuery {
    pub keyword: String,
    pub mode: TagMatch,
    /// 英大文字と小文字を区別する
    pub case_sensitive: bool,
}

/// コンパイル済みの照合器。構築後は不変
#[derive(Debug)]
pub struct TagMatcher {
    mode: TagMatch,
    /// 大文字小文字を区別するときのキーワード（読み替え済み）
    keyword: String,
    /// 大文字小文字を区別しないときの照合器
    folded: Option<Matcher>,
}

impl TagMatcher {
    /// `query` から構築する。キーワードが空（空白のみを含む）なら `None`
    pub fn new(query: &TagQuery) -> Option<TagMatcher> {
        if query.keyword.trim().is_empty() {
            return None;
        }
        let folded = if query.case_sensitive {
            None
        } else {
            let opts = SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: false,
            };
            Some(Matcher::new(&query.keyword, opts).ok()?)
        };
        Some(TagMatcher {
            mode: query.mode,
            keyword: fold_special(&query.keyword).into_owned(),
            folded,
        })
    }

    /// 名前 `name` が一致するか。一致する場合は、完全一致か（大小区別は条件に従う）を返す
    pub fn test(&self, name: &str) -> Option<bool> {
        let name = fold_special(name);
        let (hit, exact) = match &self.folded {
            None => {
                let exact = name == self.keyword;
                let hit = match self.mode {
                    TagMatch::Exact => exact,
                    TagMatch::Prefix => name.starts_with(&self.keyword),
                    TagMatch::Contains => name.contains(&self.keyword),
                };
                (hit, exact)
            }
            Some(matcher) => match matcher.search(&name, 0, None) {
                // 左端の一致を見る。名前先頭から始まる一致があればそれが左端になる
                Some(range) => {
                    let exact = range.start == 0 && range.end == name.len();
                    let hit = match self.mode {
                        TagMatch::Exact => exact,
                        TagMatch::Prefix => range.start == 0,
                        TagMatch::Contains => true,
                    };
                    (hit, exact)
                }
                None => (false, false),
            },
        };
        hit.then_some(exact)
    }
}
