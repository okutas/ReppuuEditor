//! 入力欄の文字列を、区切り文字と引用符に従って分割する。

/// 引用符が閉じていない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnclosedQuote;

/// 引用符の文字
const QUOTE: char = '"';

/// `s` を `is_sep` が真の文字で分割する。`"` で囲んだ部分は区切り文字を含んでも 1 項目として扱い、`"` は結果に含めない。
/// 空の項目（引用符のみのものを含む）は除外する。引用符が閉じていなければエラー
pub(crate) fn split_fields(
    s: &str,
    is_sep: impl Fn(char) -> bool,
) -> Result<Vec<String>, UnclosedQuote> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        if c == QUOTE {
            quoted = !quoted;
        } else if !quoted && is_sep(c) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if quoted {
        return Err(UnclosedQuote);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}
