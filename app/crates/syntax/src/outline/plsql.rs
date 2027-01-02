//! PL/SQL(大小区別なし): `PROCEDURE`・`FUNCTION` を抽出し、`PACKAGE`(`BODY`)を節にする

use super::util::{eq_ci, is_ident, skip_space, slice};
use super::{Method, Sink};

const KW_PROCEDURE: &str = "procedure";
const KW_FUNCTION: &str = "function";
const KW_PACKAGE: &str = "package";
const KW_BODY: &str = "body";
const KW_END: &str = "end";
const KW_CREATE: &str = "create";
/// 同一文内にこれらがある場合、後続の `PROCEDURE`・`FUNCTION`・`PACKAGE` は抽出しない
const DROP_WORDS: [&str; 2] = ["drop", "alter"];
/// 節の終端を表す行
const SLASH_LINE: &str = "/";
/// 修飾の区切り
const SCHEMA_SEPARATOR: u8 = b'.';

#[derive(Default)]
pub(super) struct Plsql {
    /// 現在の文に `DROP`・`ALTER` が含まれるか(`;` でリセット)
    dropping: bool,
    /// 開いているパッケージの名前
    package: Option<String>,
}

/// `i` から始まる識別子(`スキーマ.名前` を含む)の終端位置
fn name_end(m: &[u8], mut i: usize) -> usize {
    while i < m.len() && (is_ident(m[i]) || m[i] == SCHEMA_SEPARATOR) {
        i += 1;
    }
    i
}

/// `スキーマ.名前` から名前部分を取り出す
fn short_name(name: &str) -> &str {
    name.rsplit(char::from(SCHEMA_SEPARATOR))
        .next()
        .unwrap_or(name)
}

impl Method for Plsql {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        if raw.trim() == SLASH_LINE {
            self.package = None;
            self.dropping = false;
            return;
        }
        let mut i = 0;
        while i < m.len() {
            if m[i] == b';' {
                self.dropping = false;
                i += 1;
                continue;
            }
            if !is_ident(m[i]) {
                i += 1;
                continue;
            }
            let s = i;
            while i < m.len() && is_ident(m[i]) {
                i += 1;
            }
            let word = &m[s..i];
            // 次の語(スキーマ修飾名を含む)の範囲
            let n = skip_space(m, i);
            let e = name_end(m, n);
            if DROP_WORDS.iter().any(|w| eq_ci(word, w)) {
                self.dropping = true;
            } else if eq_ci(word, KW_CREATE) {
                self.package = None;
            } else if eq_ci(word, KW_END) {
                // `END パッケージ名;` で節が終わる
                let closes = e > n
                    && self.package.as_deref().is_some_and(|pkg| {
                        short_name(slice(raw, n, e)).eq_ignore_ascii_case(short_name(pkg))
                    });
                if closes {
                    self.package = None;
                }
            } else if self.dropping || e == n {
                continue;
            } else if eq_ci(word, KW_PROCEDURE) || eq_ci(word, KW_FUNCTION) {
                sink.push(line, usize::from(self.package.is_some()), slice(raw, n, e));
                i = e;
            } else if eq_ci(word, KW_PACKAGE) {
                let (mut ns, mut ne, mut label_body) = (n, e, false);
                if eq_ci(&m[n..e], KW_BODY) {
                    ns = skip_space(m, e);
                    ne = name_end(m, ns);
                    label_body = true;
                }
                if ne > ns {
                    let name = slice(raw, ns, ne);
                    let label = if label_body {
                        format!("{name} (BODY)")
                    } else {
                        name.to_string()
                    };
                    sink.push(line, 0, &label);
                    self.package = Some(name.to_string());
                    i = ne;
                }
            }
        }
    }
}
