//! ファイル名の簡易表示: 置換と、長いパスの省略(半角幅で計測)。OS 非依存の純粋関数。

use reppuu_config::NameRule;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const ELLIPSIS: &str = "...";

/// 文字列の幅(半角 = 1、全角 = 2)
pub fn text_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

fn is_separator(c: char) -> bool {
    c == '\\' || c == '/'
}

/// パス `path` の幅が `max_cells` を超えるとき、途中を「...」で縮める。先頭(ドライブと最初のフォルダー)を残し、
/// 末尾はファイル名から上へフォルダーを 1 つずつ追加して、全体が `max_cells` 以内に収まる限り多く残す
/// (例: `C:\Users\...\projects\docs\readme.txt`)。先頭とファイル名だけで収まらなければ、先頭を
/// 最初のフォルダーだけ、さらに先頭なし(「...\ファイル名」)の順に減らす(それぞれ末尾をできるだけ多く残す)。
/// それでもファイル名が長すぎるときは、ファイル名の途中を「...」で縮める(拡張子は残す)
pub fn shorten_path(path: &str, max_cells: usize) -> String {
    let len = text_width(path);
    if len <= max_cells {
        return path.to_string();
    }
    let shortened = shorten_dirs(path, max_cells, len);
    if text_width(&shortened) <= max_cells {
        return shortened;
    }
    shorten_file_name(&shortened, max_cells)
}

/// フォルダーの部分を縮める(ファイル名は縮めない)
fn shorten_dirs(path: &str, max_cells: usize, len: usize) -> String {
    // 先頭の区切りの連続(`\\server` の `\\` など)を飛ばして、各要素の終わりの区切りの位置を集める
    let lead = path.len() - path.trim_start_matches(is_separator).len();
    let ends: Vec<usize> = path[lead..]
        .char_indices()
        .filter(|&(_, c)| is_separator(c))
        .map(|(i, _)| i + lead)
        .collect();
    let Some(&last) = ends.last() else {
        return path.to_string();
    };
    // 先頭の候補: 2 つの要素(ドライブと最初のフォルダー)、1 つの要素、無しの順。
    // 先頭ごとに、末尾の始まり(区切りの位置)を前から試す(前ほど末尾が長い)。
    // 先頭と末尾の間に 1 文字以上の要素が残る(縮める)もので、元より短く、`max_cells` 以内に収まる最初のものにする
    let heads: Vec<Option<usize>> = [ends.get(1), ends.first()]
        .into_iter()
        .flatten()
        .map(|&e| Some(e))
        .chain(std::iter::once(None))
        .collect();
    for head_end in heads {
        let head = head_end.map_or("", |e| &path[..=e]);
        // 先頭の終わりの次(先頭なしなら文字列の先頭)から、末尾の始まりの区切りまでが、縮められる部分
        let elide_from = head_end.map_or(0, |e| e + 1);
        for &start in ends.iter().filter(|&&s| s > elide_from) {
            let shortened = format!("{head}{ELLIPSIS}{}", &path[start..]);
            let n = text_width(&shortened);
            if n < len && n <= max_cells {
                return shortened;
            }
        }
    }
    // どれも収まらなければ、いちばん縮めたもの(先頭なしで、ファイル名だけ)。それでも短くならなければ、そのまま
    let shortest = format!("{ELLIPSIS}{}", &path[last..]);
    if text_width(&shortest) < len {
        shortest
    } else {
        path.to_string()
    }
}

/// ファイル名(最後の区切りより後ろ)の途中を「...」で縮めて、全体を `max_cells` に近づける(拡張子は残す)。
/// フォルダーの部分だけで幅を使い切るときも、ファイル名には最低限の幅を残す
fn shorten_file_name(path: &str, max_cells: usize) -> String {
    const NAME_MIN_CELLS: usize = 8;
    let split = path.rfind(is_separator).map_or(0, |i| i + 1);
    let (dir, name) = path.split_at(split);
    let budget = max_cells
        .saturating_sub(text_width(dir))
        .max(NAME_MIN_CELLS);
    format!("{dir}{}", ellipsize_middle(name, budget))
}

/// `name` の幅が `budget` を超えるとき、拡張子を残して、前の部分を「...」までで切る
fn ellipsize_middle(name: &str, budget: usize) -> String {
    if text_width(name) <= budget {
        return name.to_string();
    }
    // 拡張子(最後の `.` から。名前の先頭の `.` は除く)。長すぎる拡張子は残さない
    let ext = name
        .rfind('.')
        .filter(|&i| i > 0)
        .map(|i| &name[i..])
        .filter(|e| text_width(e) * 2 <= budget)
        .unwrap_or("");
    let head_budget = budget.saturating_sub(ELLIPSIS.len() + text_width(ext));
    let mut head = String::new();
    let mut used = 0;
    for c in name.chars() {
        let w = UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > head_budget {
            break;
        }
        head.push(c);
        used += w;
    }
    format!("{head}{ELLIPSIS}{ext}")
}

/// 置換前文字列 `from`(展開済み)を、`text` 中のすべての出現箇所(大文字小文字を区別しない)で `to` に置き換える
fn replace_ignore_case(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_string();
    }
    let needle: Vec<char> = from.chars().map(fold).collect();
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<char> = chars.iter().map(|&c| fold(c)).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if i + needle.len() <= chars.len() && folded[i..i + needle.len()] == needle[..] {
            out.push_str(to);
            i += needle.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// 大文字小文字を区別しない照合のための、1 文字の小文字化(1 文字に収まるものだけ)
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// ファイル名の簡易表示。置換(`rules` を上から順に、前の結果へ。置換前は `expand` でメタ文字列を展開する)を当て、
/// `ellipsis` が Some(n) なら、結果が半角 n 文字分を超えるとき縮める
pub fn display_name(
    path: &str,
    rules: &[NameRule],
    ellipsis: Option<usize>,
    expand: &dyn Fn(&str) -> String,
) -> String {
    let mut text = path.to_string();
    for rule in rules {
        text = replace_ignore_case(&text, &expand(&rule.from), &rule.to);
    }
    match ellipsis {
        Some(n) => shorten_path(&text, n),
        None => text,
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/names/tests.rs"]
mod tests;
