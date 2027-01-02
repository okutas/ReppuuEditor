//! 正規表現キーワード 1 件の書式: `色項目名 /パターン/k`(`ki` は大小区別なし)。
//! パターンに `/` を含む場合は `色項目名 m#パターン#k`

/// パース済みの正規表現キーワード
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexKeyword {
    /// 色項目名(`regex1` など)
    pub color: String,
    pub pattern: String,
    pub ignore_case: bool,
}

/// 区切り文字 `delim` で閉じるまでを読む。戻り値は (パターン, 閉じ区切りの直後)。
/// `\` の直後の文字はスキップする(区切り文字をエスケープしている場合は区切り文字だけを残す)
fn take_pattern(s: &str, delim: char) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            let (_, next) = chars.next()?;
            if next == delim {
                out.push(next);
            } else {
                out.push('\\');
                out.push(next);
            }
        } else if c == delim {
            return Some((out, &s[i + c.len_utf8()..]));
        } else {
            out.push(c);
        }
    }
    None
}

/// 1 件パースする。書式が不正なら None(正規表現パターンの妥当性は検証しない)
pub fn parse_regex_keyword(text: &str) -> Option<RegexKeyword> {
    let text = text.trim();
    let split = text.find(char::is_whitespace)?;
    let color = &text[..split];
    if color.is_empty() || !color.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let rest = text[split..].trim_start();
    let (delim, body) = if let Some(after) = rest.strip_prefix('m') {
        let d = after.chars().next()?;
        if d.is_alphanumeric() || d.is_whitespace() || d == '\\' {
            return None;
        }
        (d, &after[d.len_utf8()..])
    } else {
        let after = rest.strip_prefix('/')?;
        ('/', after)
    };
    let (pattern, flags) = take_pattern(body, delim)?;
    let ignore_case = match flags.trim() {
        "k" => false,
        "ki" => true,
        _ => return None,
    };
    if pattern.is_empty() {
        return None;
    }
    Some(RegexKeyword {
        color: color.to_string(),
        pattern,
        ignore_case,
    })
}
