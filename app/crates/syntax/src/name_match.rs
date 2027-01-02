//! ファイル名と拡張子の欄の照合

use crate::OUTPUT_TOKEN;

/// 拡張子の欄を、空でない欄ごとに分ける(前後の空白は除く)
fn entries(field: &str) -> impl Iterator<Item = &str> {
    field.split(',').map(str::trim).filter(|e| !e.is_empty())
}

/// 欄に Grep の結果のウィンドウを表す語(`output`)があるか
pub fn has_output_token(field: &str) -> bool {
    entries(field).any(|e| e.eq_ignore_ascii_case(OUTPUT_TOKEN))
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// `*`(任意の 0 文字以上)・`?`(任意の 1 文字)のワイルドカード `pattern` が `name` 全体に一致するか(大小区別なし)
fn wildcard_matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().map(lower).collect();
    let n: Vec<char> = name.chars().map(lower).collect();
    let (mut pi, mut ni) = (0, 0);
    // 直近の `*` の位置と、そのとき `*` が受け持っている文字の終わり
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) && p[pi] != '*' {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// ファイル名 `name`(パスの末尾要素)が拡張子欄 `field` のいずれかに一致するか。
/// `*`・`?` を含む指定はファイル名全体と、含まない指定は最後のドット以降の拡張子と照合する。
/// `output` は Grep 結果ウィンドウ用なのでここでは一致させない
pub fn extension_matches(field: &str, name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e);
    entries(field).any(|entry| {
        if entry.eq_ignore_ascii_case(OUTPUT_TOKEN) {
            return false;
        }
        if entry.contains(['*', '?']) {
            wildcard_matches(entry, name)
        } else {
            ext.is_some_and(|e| e.eq_ignore_ascii_case(entry))
        }
    })
}
