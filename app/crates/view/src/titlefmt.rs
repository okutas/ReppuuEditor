//! ウィンドウタイトルとタブタイトルの書式展開。OS 非依存の純粋関数。
//!
//! `$` に 1 文字を続けた変数(`$f` ファイル名など)と、`${条件?文字列1$:文字列2$}` の条件分岐が使える。
//! 言語に応じた文言・日付/時刻文字列・簡易パスは呼び出し側が生成して `FormatVars` へ渡す。

/// 展開に使う値
#[derive(Clone, Debug, Default)]
pub struct FormatVars<'a> {
    /// ウィンドウが非アクティブ(条件 `I`)
    pub inactive: bool,
    /// ビューモード(条件 `R` の 1 つ目)
    pub view_mode: bool,
    /// 上書き禁止(条件 `R` の 2 つ目)
    pub read_only: bool,
    /// 変更がある(条件 `U`)
    pub modified: bool,
    /// Grep の結果のウィンドウ(条件 `w` の 1 つ目)
    pub grep_window: bool,
    /// アウトプットのウィンドウ(条件 `w` の 2 つ目)
    pub output_window: bool,
    /// キーボードマクロの記録中(条件 `M`)
    pub macro_recording: bool,
    /// 文書のパス(無ければ None)
    pub path: Option<&'a str>,
    /// パスの簡易表示(`$N`)・フォルダーの簡易表示(`$E`)
    pub path_display: Option<&'a str>,
    pub dir_display: Option<&'a str>,
    /// Grep の結果のウィンドウの名前(`$h`)
    pub grep_title: Option<&'a str>,
    /// 無題の通し番号(1 から。`$n`。1 番は空、2 番以降は数字)
    pub untitled_no: u32,
    /// タイプの名前(`$B`)
    pub type_name: &'a str,
    /// 選択の最初の 1 行・キャレットの単語(`$C`)。無ければ None
    pub caret_text: Option<&'a str>,
    /// キャレットの論理桁(バイト数 + 1)・論理行(`$x`・`$y`)。無ければ None
    pub caret_x: Option<u32>,
    pub caret_y: Option<u32>,
    /// 今の日付・時刻(`$d`・`$t`)
    pub date: &'a str,
    pub time: &'a str,
    /// ファイルの更新日時(`$D`・`$T`)。無ければ None(「保存されていません」の文言になる)
    pub stamp_date: Option<&'a str>,
    pub stamp_time: Option<&'a str>,
    /// アプリ名(`$A`)・バージョン(`$V`)・実行ファイルのパス(`$S`)・設定ファイルのパス(`$I`)・
    /// 実行中のマクロのパス(`$M`)
    pub app_name: &'a str,
    pub version: &'a str,
    pub exe_path: &'a str,
    pub settings_path: &'a str,
    pub macro_path: &'a str,
    /// 今のプロファイルの名前(`$<profile>`。「(既定)」のときは空)
    pub profile: &'a str,
    /// 状態マーク(`$m`: ビューモード・上書き禁止)・復元マーク(`$q`)。先頭空白を含むローカライズ済み文言
    pub mode_mark: &'a str,
    pub recovered_mark: &'a str,
    /// 無題の文言・保存されていない日時の文言(言語に従う)
    pub untitled: &'a str,
    pub not_saved: &'a str,
}

/// 書式が使う値の種類
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatUse {
    /// キャレットの位置・選択に依る(`$C` `$x` `$y`)
    pub caret: bool,
    /// 今の日付・時刻に依る(`$d` `$t`)
    pub time: bool,
}

/// 書式が、キャレットの位置・今の時刻を使うかを調べる
pub fn format_uses(format: &str) -> FormatUse {
    let chars: Vec<char> = format.chars().collect();
    let mut out = FormatUse::default();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            match chars[i + 1] {
                'C' | 'x' | 'y' => out.caret = true,
                'd' | 't' => out.time = true,
                _ => {}
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// 書式を展開する。制御文字(改行・タブなど)は空白 1 つにする
pub fn expand_format(format: &str, vars: &FormatVars) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    expand_into(&chars, vars, &mut out);
    out.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn expand_into(chars: &[char], v: &FormatVars, out: &mut String) {
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' || i + 1 >= chars.len() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let next = chars[i + 1];
        if next == '{' {
            if let Some(cond) = parse_condition(chars, i + 2) {
                let pick = pick_part(cond.kind, v, cond.parts.len());
                if let Some(&(a, b)) = cond.parts.get(pick) {
                    expand_into(&chars[a..b], v, out);
                }
                i = cond.end;
            } else {
                // 閉じていない条件は、そこから終わりまでをそのまま出す
                out.extend(&chars[i..]);
                return;
            }
            continue;
        }
        if next == '<' && chars[i + 1..].starts_with(&['<', 'p', 'r', 'o', 'f', 'i', 'l', 'e', '>'])
        {
            // プロファイルの名前(「(既定)」のときは空)
            out.push_str(v.profile);
            i += 1 + "<profile>".len();
            continue;
        }
        if let Some(text) = variable(next, v) {
            out.push_str(&text);
        } else {
            out.push('$');
            out.push(next);
        }
        i += 2;
    }
}

/// 条件の読み取り結果
struct Condition {
    kind: char,
    /// 文字列の範囲(`chars` の中の位置)
    parts: Vec<(usize, usize)>,
    /// 条件の終わりの次の位置
    end: usize,
}

/// `${` の次(`start`)から条件を読む。閉じていない・書き方が違うときは None
fn parse_condition(chars: &[char], start: usize) -> Option<Condition> {
    let kind = *chars.get(start)?;
    if chars.get(start + 1) != Some(&'?') {
        return None;
    }
    let mut parts = Vec::new();
    let mut part_start = start + 2;
    let mut depth = 0usize;
    let mut i = start + 2;
    while i + 1 < chars.len() {
        if chars[i] != '$' {
            i += 1;
            continue;
        }
        match chars[i + 1] {
            '{' => depth += 1,
            '}' if depth == 0 => {
                parts.push((part_start, i));
                return Some(Condition {
                    kind,
                    parts,
                    end: i + 2,
                });
            }
            '}' => depth -= 1,
            ':' if depth == 0 => {
                parts.push((part_start, i));
                part_start = i + 2;
            }
            _ => {}
        }
        i += 2;
    }
    None
}

/// 条件で選ぶ文字列の番号(`count` は書かれている文字列の数)。知らない条件は偽として最後の文字列
fn pick_part(kind: char, v: &FormatVars, count: usize) -> usize {
    match kind {
        'R' => {
            if v.view_mode {
                0
            } else if v.read_only {
                1
            } else {
                2
            }
        }
        'w' => {
            if v.grep_window {
                0
            } else if v.output_window {
                1
            } else {
                2
            }
        }
        'U' => usize::from(!v.modified),
        'M' => usize::from(!v.macro_recording),
        'I' => usize::from(!v.inactive),
        _ => count.saturating_sub(1),
    }
}

/// パスの最後の名前
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// パスのフォルダー(最後の区切りの前。区切りが無ければ空)
fn dir_of(path: &str) -> &str {
    path.rfind(['\\', '/']).map_or("", |i| &path[..i])
}

/// 変数 1 つの展開結果。未定義の文字は None
fn variable(c: char, v: &FormatVars) -> Option<String> {
    let untitled = || v.untitled.to_string();
    Some(match c {
        '$' => "$".to_string(),
        'A' => v.app_name.to_string(),
        'F' => v.path.map_or_else(untitled, str::to_string),
        'f' => v.path.map_or_else(untitled, |p| file_name(p).to_string()),
        'g' => v.path.map_or_else(untitled, |p| {
            let name = file_name(p);
            match name.rfind('.') {
                Some(i) if i > 0 => name[..i].to_string(),
                _ => name.to_string(),
            }
        }),
        '/' => v.path.map_or_else(untitled, |p| p.replace('\\', "/")),
        'N' => v
            .path_display
            .or(v.path)
            .map_or_else(untitled, str::to_string),
        'n' => {
            if v.path.is_none() && v.untitled_no >= 2 {
                v.untitled_no.to_string()
            } else {
                String::new()
            }
        }
        'E' => v.dir_display.unwrap_or("").to_string(),
        'e' => v.path.map(dir_of).unwrap_or("").to_string(),
        'B' => v.type_name.to_string(),
        'b' => v
            .path
            .and_then(|p| {
                let name = file_name(p);
                name.rfind('.').filter(|&i| i > 0).map(|i| &name[i + 1..])
            })
            .unwrap_or("")
            .to_string(),
        'Q' | 'p' | 'P' => String::new(),
        'C' => v.caret_text.unwrap_or("").to_string(),
        'x' => v.caret_x.map(|n| n.to_string()).unwrap_or_default(),
        'y' => v.caret_y.map(|n| n.to_string()).unwrap_or_default(),
        'd' => v.date.to_string(),
        't' => v.time.to_string(),
        'D' => v.stamp_date.unwrap_or(v.not_saved).to_string(),
        'T' => v.stamp_time.unwrap_or(v.not_saved).to_string(),
        'V' => v.version.to_string(),
        'h' => v.grep_title.unwrap_or("").to_string(),
        'S' => v.exe_path.to_string(),
        'I' => v.settings_path.to_string(),
        'M' => v.macro_path.to_string(),
        'm' => v.mode_mark.to_string(),
        'q' => v.recovered_mark.to_string(),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "../../../test/view/unit/titlefmt/tests.rs"]
mod tests;
