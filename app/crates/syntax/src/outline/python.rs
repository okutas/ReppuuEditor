//! Python: `class 名前`・`def 名前`・`async def 名前` をインデント深さでツリー化する

use super::util::{ident_end, skip_space, slice};
use super::{Method, Sink};

/// タブ 1 個分の桁幅
const TAB_STOP: usize = 8;
/// 見出し対象キーワード
const KW_CLASS: &[u8] = b"class";
const KW_DEF: &[u8] = b"def";
const KW_ASYNC: &[u8] = b"async";

#[derive(Default)]
pub(super) struct Python {
    /// 開いている項目のインデント桁(浅いものが先頭)
    open: Vec<usize>,
}

/// 行頭インデントの桁数(タブは 8 桁境界へ揃える)と、インデント終端位置
fn indent_of(m: &[u8]) -> (usize, usize) {
    let (mut col, mut i) = (0, 0);
    while i < m.len() {
        match m[i] {
            b' ' => col += 1,
            b'\t' => col = (col / TAB_STOP + 1) * TAB_STOP,
            _ => break,
        }
        i += 1;
    }
    (col, i)
}

/// `class`・`def`(`async def` を含む)直後の識別子範囲
fn defined_name(m: &[u8], at: usize) -> Option<(usize, usize)> {
    let mut e = ident_end(m, at);
    let mut word = &m[at..e];
    if word == KW_ASYNC {
        let s = skip_space(m, e);
        if s == e {
            return None;
        }
        e = ident_end(m, s);
        word = &m[s..e];
        if word != KW_DEF {
            return None;
        }
    } else if word != KW_CLASS && word != KW_DEF {
        return None;
    }
    let s = skip_space(m, e);
    let n = ident_end(m, s);
    (s > e && n > s).then_some((s, n))
}

impl Method for Python {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let (col, at) = indent_of(m);
        // 空行(コメントのみの行を含む)および複数行からの閉じ括弧行ではブロックを閉じない
        if at >= m.len() || matches!(m[at], b')' | b']' | b'}') {
            return;
        }
        // インデントが同値かそれより浅い行で、深いブロックを閉じる
        while self.open.last().is_some_and(|&c| c >= col) {
            self.open.pop();
        }
        if let Some((s, e)) = defined_name(m, at) {
            sink.push(line, self.open.len(), slice(raw, s, e));
            self.open.push(col);
        }
    }
}
