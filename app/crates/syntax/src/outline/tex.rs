//! TeX: `\part`〜`\paragraph` の見出しコマンドを抽出する。波括弧内をそのまま見出しにする

use super::util::{LevelPath, skip_space, slice};
use super::{Method, Sink};

/// 見出しコマンド(上位階層順。インデックスを深さ順位として使用)
const COMMANDS: [&str; 6] = [
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
];

#[derive(Default)]
pub(super) struct Tex {
    path: LevelPath,
}

/// `at`(開き記号位置)から対応する閉じ記号の位置を返す。行内で閉じなければ None
fn matching(m: &[u8], at: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (i, &b) in m.iter().enumerate().skip(at) {
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

impl Method for Tex {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let mut i = 0;
        while i < m.len() {
            if m[i] != b'\\' {
                i += 1;
                continue;
            }
            // コマンド名(英字の連続)
            let s = i + 1;
            let mut e = s;
            while e < m.len() && m[e].is_ascii_alphabetic() {
                e += 1;
            }
            i = e.max(s);
            let Some(level) = COMMANDS.iter().position(|c| c.as_bytes() == &m[s..e]) else {
                continue;
            };
            // `*` と `[…]` をスキップし、`{…}` を読む
            let mut p = e;
            if m.get(p) == Some(&b'*') {
                p += 1;
            }
            p = skip_space(m, p);
            if m.get(p) == Some(&b'[') {
                let Some(close) = matching(m, p, b'[', b']') else {
                    return;
                };
                p = skip_space(m, close + 1);
            }
            if m.get(p) != Some(&b'{') {
                continue;
            }
            // コメント扱いで空白置換された `\%` の後ろに閉じ括弧がある場合は元の行で探索する
            let end = matching(m, p, b'{', b'}')
                .or_else(|| matching(raw.as_bytes(), p, b'{', b'}'))
                .unwrap_or(m.len());
            let title = slice(raw, p + 1, end).trim();
            if !title.is_empty() {
                let depth = self.path.place(level);
                sink.push(line, depth, title);
            }
            i = end;
        }
    }
}
