//! Visual Basic(大小区別なし): `Sub`・`Function`・`Property` を抽出し、`Class`・`Module` を節にする

use super::util::{eq_ci, is_ident, slice};
use super::{Method, Sink};

/// 手続き宣言の前に置ける修飾子
const MODIFIERS: [&str; 20] = [
    "public",
    "private",
    "friend",
    "protected",
    "static",
    "shared",
    "overrides",
    "overridable",
    "mustoverride",
    "notoverridable",
    "overloads",
    "shadows",
    "async",
    "iterator",
    "partial",
    "mustinherit",
    "notinheritable",
    "readonly",
    "writeonly",
    "default",
];
/// 節として扱うキーワード
const SECTIONS: [&str; 2] = ["class", "module"];
/// 手続きとして扱うキーワード
const PROCEDURES: [&str; 2] = ["sub", "function"];
const KW_PROPERTY: &str = "property";
const KW_END: &str = "end";
const KW_DECLARE: &str = "declare";
/// `Property` に続くアクセサ種別と表示表記
const ACCESSORS: [(&str, &str); 3] = [("get", "Get"), ("let", "Let"), ("set", "Set")];
/// 行頭から走査する単語数の上限
const WORDS_MAX: usize = 8;

#[derive(Default)]
pub(super) struct Vb {
    /// 開いている `Class`・`Module` のネスト深さ
    depth: usize,
}

/// 行の単語(識別子)の範囲を先頭から `WORDS_MAX` 個まで取得し、`declare` を含むかも返す
fn words_of(m: &[u8]) -> (Vec<(usize, usize)>, bool) {
    let mut words = Vec::new();
    let mut declare = false;
    let mut i = 0;
    while i < m.len() {
        if !is_ident(m[i]) {
            i += 1;
            continue;
        }
        let s = i;
        while i < m.len() && is_ident(m[i]) {
            i += 1;
        }
        declare |= eq_ci(&m[s..i], KW_DECLARE);
        if words.len() < WORDS_MAX {
            words.push((s, i));
        }
    }
    (words, declare)
}

impl Method for Vb {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let (words, declare) = words_of(m);
        let word = |k: usize| words.get(k).map(|&(s, e)| &m[s..e]);
        let text = |k: usize| words.get(k).map_or("", |&(s, e)| slice(raw, s, e));
        let is = |k: usize, kw: &str| word(k).is_some_and(|w| eq_ci(w, kw));
        let mut k = 0;
        while word(k).is_some_and(|w| MODIFIERS.iter().any(|md| eq_ci(w, md))) {
            k += 1;
        }
        let Some(first) = word(k) else {
            return;
        };
        if eq_ci(first, KW_END) {
            if SECTIONS.iter().any(|kw| is(k + 1, kw)) {
                self.depth = self.depth.saturating_sub(1);
            }
            return;
        }
        if declare {
            return;
        }
        if SECTIONS.iter().any(|kw| eq_ci(first, kw)) {
            if word(k + 1).is_some() {
                sink.push(line, self.depth, text(k + 1));
                self.depth += 1;
            }
        } else if PROCEDURES.iter().any(|kw| eq_ci(first, kw)) {
            if word(k + 1).is_some() {
                sink.push(line, self.depth, text(k + 1));
            }
        } else if eq_ci(first, KW_PROPERTY) && word(k + 1).is_some() {
            let accessor = ACCESSORS.iter().find(|(kw, _)| is(k + 1, kw));
            match accessor {
                Some((_, shown)) if word(k + 2).is_some() => {
                    sink.push(line, self.depth, &format!("{} ({shown})", text(k + 2)));
                }
                Some(_) => {}
                None => sink.push(line, self.depth, text(k + 1)),
            }
        }
    }
}
