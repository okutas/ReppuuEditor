//! ルールファイル: 1 行に「見出し文字列 /// グループ名」を書いた規則リストから見出しを抽出する。
//!
//! `;Mode=`・`;RegexOption=`・`;CommentChar=`・`;Title=` 指令と、`Except`(除外)、`,Lv=`(親子階層)、
//! 先頭規則の空見出し文字列(ダミールート)に対応する。
//! `;Mode=RegexReplace` の「一致 /// 置換後 /// グループ名」では、置換文字列をキャプチャ展開した値を見出しにする。

use fancy_regex::Regex;

use super::util::INDENT_CHARS;
use super::{Method, Sink};

/// ルールファイル用の正規表現 1 件
pub trait RuleRegex: Send {
    /// `text` の最初の一致に対する各グループ範囲(0 は全体、未一致グループは None)。不一致なら None
    fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>>;
    /// 名前付きキャプチャグループのインデックス。該当なしなら None
    fn group_index(&self, name: &str) -> Option<usize>;
    /// 一致判定(既定は `captures` ベース。内蔵実装では高速パスで上書き)
    fn is_match(&self, text: &str) -> bool {
        self.captures(text).is_some()
    }
}

/// 正規表現コンパイル関数(パターンと有効な `;RegexOption=` の値を受け取る。失敗時は None)
pub type RuleRegexBuild = dyn Fn(&str, &str) -> Option<Box<dyn RuleRegex>>;

/// 内蔵の正規表現(`fancy_regex`)
struct BuiltinRegex(Regex);

impl RuleRegex for BuiltinRegex {
    fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        // 実行時エラー(バックトラック上限超過など)は不一致扱い
        let caps = self.0.captures(text).ok().flatten()?;
        Some(
            (0..caps.len())
                .map(|i| caps.get(i).map(|m| (m.start(), m.end())))
                .collect(),
        )
    }

    fn group_index(&self, name: &str) -> Option<usize> {
        self.0.capture_names().position(|n| n == Some(name))
    }

    fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text).unwrap_or(false)
    }
}

/// 内蔵正規表現ビルダ。`option` に `i` があれば大小区別なし、`x` があれば空白とコメントを無視する。他は無視
pub fn builtin_rule_regex(pattern: &str, option: &str) -> Option<Box<dyn RuleRegex>> {
    let mut flags = String::new();
    for flag in [OPTION_IGNORE_CASE, OPTION_EXTENDED] {
        if option.contains(flag) {
            flags.push(flag);
        }
    }
    let source = if flags.is_empty() {
        pattern.to_string()
    } else {
        format!("(?{flags}){pattern}")
    };
    Regex::new(&source)
        .ok()
        .map(|re| Box::new(BuiltinRegex(re)) as Box<dyn RuleRegex>)
}

/// `;RegexOption=` のうち内蔵正規表現が解釈するフラグ文字
const OPTION_IGNORE_CASE: char = 'i';
const OPTION_EXTENDED: char = 'x';
/// 置換文字列展開用の記号
const EXPAND_MARK: char = '$';
const EXPAND_WHOLE: char = '&';
const EXPAND_OPEN: char = '{';
const EXPAND_CLOSE: char = '}';

/// 見出し文字列とグループ名の区切り
const SEPARATOR: &str = " /// ";
/// 指令行のプレフィックス
const DIRECTIVE_MODE: &str = ";Mode=";
const DIRECTIVE_REGEX_OPTION: &str = ";RegexOption=";
const DIRECTIVE_COMMENT_CHAR: &str = ";CommentChar=";
const DIRECTIVE_TITLE: &str = ";Title=";
/// `;Mode=` の値
const MODE_REGEX: &str = "Regex";
const MODE_REGEX_REPLACE: &str = "RegexReplace";
/// 既定のコメント文字
const DEFAULT_COMMENT_CHAR: char = ';';
/// 通常モードで見出し文字列を区切る文字
const PATTERN_SEPARATOR: char = ',';
/// 除外指定のグループ名
const GROUP_EXCEPT: &str = "Except";
/// グループ名末尾の階層指定
const LEVEL_MARK: &str = ",Lv=";

/// 規則 1 件のマッチ方法
enum Matcher {
    /// 行頭(先頭空白をスキップ後)がいずれかで前方一致する(大小区別あり)
    Prefix(Vec<String>),
    /// 行全体との部分一致
    Regex(Box<dyn RuleRegex>),
}

struct Rule {
    matcher: Matcher,
    /// 見出しに使用する置換テンプレート(`RegexReplace` の 3 欄形式のみ)
    replacement: Option<String>,
    group: String,
    level: usize,
    except: bool,
}

/// パース済みのルールファイル
#[derive(Default)]
pub struct RuleSet {
    title: Option<String>,
    /// ダミールート(名前と階層)
    root: Option<(String, usize)>,
    rules: Vec<Rule>,
}

/// パース中の現在モード
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Regex,
    RegexReplace,
}

impl RuleSet {
    /// ルールファイル内容を内蔵正規表現でパースする。不正な行は無視する
    pub fn parse(text: &str) -> RuleSet {
        RuleSet::parse_with(text, &builtin_rule_regex)
    }

    /// ルールファイル内容をパースする。正規表現は `build`(パターン, 有効な `;RegexOption=` 値)で生成し、
    /// 生成できない行は無視する
    pub fn parse_with(text: &str, build: &RuleRegexBuild) -> RuleSet {
        let mut set = RuleSet::default();
        let mut mode = Mode::Normal;
        let mut regex_option = String::new();
        let mut comment = Some(DEFAULT_COMMENT_CHAR);
        let mut seen = 0usize;
        for line in text.split(['\r', '\n']) {
            if let Some(v) = line.strip_prefix(DIRECTIVE_MODE) {
                mode = match v.trim() {
                    MODE_REGEX => Mode::Regex,
                    MODE_REGEX_REPLACE => Mode::RegexReplace,
                    _ => Mode::Normal,
                };
                continue;
            }
            if let Some(v) = line.strip_prefix(DIRECTIVE_REGEX_OPTION) {
                regex_option = v.trim().to_string();
                continue;
            }
            if let Some(v) = line.strip_prefix(DIRECTIVE_COMMENT_CHAR) {
                comment = v.trim().chars().next();
                continue;
            }
            if let Some(v) = line.strip_prefix(DIRECTIVE_TITLE) {
                set.title = Some(v.trim().to_string());
                continue;
            }
            if line.trim().is_empty() || comment.is_some_and(|c| line.starts_with(c)) {
                continue;
            }
            let Some(first) = line.find(SEPARATOR) else {
                continue;
            };
            let heading = &line[..first];
            let (pattern, group, replacement) = if mode == Mode::RegexReplace
                && let Some(last) = line
                    .rfind(SEPARATOR)
                    .filter(|&l| l >= first + SEPARATOR.len())
            {
                (
                    heading,
                    &line[last + SEPARATOR.len()..],
                    Some(line[first + SEPARATOR.len()..last].to_string()),
                )
            } else {
                (heading, &line[first + SEPARATOR.len()..], None)
            };
            let (group, level) = parse_group(group);
            seen += 1;
            if pattern.is_empty() {
                // 先頭規則のみダミールートとして扱う
                if seen == 1 {
                    set.root = Some((group, level));
                }
                continue;
            }
            let matcher = if mode == Mode::Normal {
                let patterns: Vec<String> = pattern
                    .split(PATTERN_SEPARATOR)
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect();
                if patterns.is_empty() {
                    continue;
                }
                Matcher::Prefix(patterns)
            } else {
                match build(pattern, &regex_option) {
                    Some(re) => Matcher::Regex(re),
                    None => continue,
                }
            };
            set.rules.push(Rule {
                matcher,
                replacement,
                except: group == GROUP_EXCEPT,
                group,
                level,
            });
        }
        set
    }

    /// `;Title=` で指定されたウィンドウタイトル
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref().filter(|t| !t.is_empty())
    }
}

/// グループ名と末尾の `,Lv=数`(省略時は 0)
fn parse_group(text: &str) -> (String, usize) {
    let text = text.trim();
    if let Some(i) = text.rfind(LEVEL_MARK)
        && let Ok(level) = text[i + LEVEL_MARK.len()..].trim().parse::<usize>()
    {
        return (text[..i].trim().to_string(), level);
    }
    (text.to_string(), 0)
}

/// 置換テンプレート `template` をキャプチャ結果 `caps`(`text` 内位置)で展開する。
/// `$0`〜`$9`・`${名前}`(`group_index` で解決)・`$&`(全体)・`$$`(リテラル `$`)に対応。
/// 未一致グループ・未知の名前・範囲外番号は空文字。その他の `$`(未閉じ `${` を含む)はそのまま残す
pub(super) fn expand_replacement(
    template: &str,
    text: &str,
    caps: &[Option<(usize, usize)>],
    group_index: &dyn Fn(&str) -> Option<usize>,
) -> String {
    let part = |i: usize| {
        caps.get(i)
            .copied()
            .flatten()
            .and_then(|(a, b)| text.get(a..b))
            .unwrap_or("")
    };
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(pos) = rest.find(EXPAND_MARK) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + EXPAND_MARK.len_utf8()..];
        // 記号直後の消費バイト数(展開しない `$` は消費せずそのまま残す)
        let used = match after.chars().next() {
            Some(n) if n.is_ascii_digit() => {
                out.push_str(part(n.to_digit(10).map_or(0, |d| d as usize)));
                n.len_utf8()
            }
            Some(EXPAND_WHOLE) => {
                out.push_str(part(0));
                EXPAND_WHOLE.len_utf8()
            }
            Some(EXPAND_MARK) => {
                out.push(EXPAND_MARK);
                EXPAND_MARK.len_utf8()
            }
            Some(EXPAND_OPEN) => {
                let body = &after[EXPAND_OPEN.len_utf8()..];
                if let Some(end) = body.find(EXPAND_CLOSE) {
                    if let Some(index) = group_index(&body[..end]) {
                        out.push_str(part(index));
                    }
                    EXPAND_OPEN.len_utf8() + end + EXPAND_CLOSE.len_utf8()
                } else {
                    out.push(EXPAND_MARK);
                    0
                }
            }
            _ => {
                out.push(EXPAND_MARK);
                0
            }
        };
        rest = &after[used..];
    }
    out.push_str(rest);
    out
}

/// 親子パス上の 1 要素
struct Step {
    group: String,
    level: usize,
}

pub(super) struct RuleMethod {
    rules: RuleSet,
    path: Vec<Step>,
    root_pushed: bool,
}

impl RuleMethod {
    pub(super) fn new(rules: RuleSet) -> RuleMethod {
        RuleMethod {
            rules,
            path: Vec::new(),
            root_pushed: false,
        }
    }

    /// ダミールートがあれば最初の項目として出力する
    fn push_root(&mut self, sink: &mut Sink) {
        if self.root_pushed {
            return;
        }
        self.root_pushed = true;
        if let Some((name, level)) = &self.rules.root {
            sink.push(0, 0, name);
            self.path.push(Step {
                group: name.clone(),
                level: *level,
            });
        }
    }

    /// 一致した規則のグループの深さを決定し、パスを更新する
    fn place(&mut self, group: &str, level: usize) -> usize {
        if let Some(i) = self.path.iter().position(|s| s.group == group) {
            self.path.truncate(i + 1);
            return i;
        }
        // ルートはポップしない
        let keep = usize::from(self.rules.root.is_some());
        while self.path.len() > keep && self.path.last().is_some_and(|s| s.level > level) {
            self.path.pop();
        }
        self.path.push(Step {
            group: group.to_string(),
            level,
        });
        self.path.len() - 1
    }
}

impl Method for RuleMethod {
    fn piece(&mut self, line: usize, head: bool, raw: &str, _masked: &[u8], sink: &mut Sink) {
        self.push_root(sink);
        if !head {
            return;
        }
        let trimmed = raw.trim_start_matches(INDENT_CHARS);
        let hit = self.rules.rules.iter().find(|rule| match &rule.matcher {
            Matcher::Prefix(patterns) => patterns.iter().any(|p| trimmed.starts_with(p.as_str())),
            Matcher::Regex(re) => re.is_match(raw),
        });
        let Some(rule) = hit else {
            return;
        };
        if rule.except {
            return;
        }
        // 置換テンプレートを持つ規則はキャプチャ展開した文字列を見出しにする
        let heading = match (&rule.matcher, &rule.replacement) {
            (Matcher::Regex(re), Some(template)) => re
                .captures(raw)
                .map(|caps| expand_replacement(template, raw, &caps, &|name| re.group_index(name))),
            _ => None,
        };
        let (group, level) = (rule.group.clone(), rule.level);
        let depth = self.place(&group, level);
        sink.push(line, depth, heading.as_deref().unwrap_or(trimmed));
    }

    fn finish(&mut self, sink: &mut Sink) {
        self.push_root(sink);
    }
}
