//! アセンブラ: 行頭のラベル(`名前:`)と、`名前 PROC` から `名前 ENDP` まで

use super::util::{ident_end, is_ident, skip_space, slice};
use super::{Method, Sink};

/// ラベル名に使用できる記号
const LABEL_SYMBOLS: &[u8] = b"@$?.";
/// 手続きの開始・終了キーワード
const PROC: &[u8] = b"proc";
const ENDP: &[u8] = b"endp";

#[derive(Default)]
pub(super) struct Asm {
    /// `PROC` の中か
    in_proc: bool,
}

fn is_label_byte(b: u8) -> bool {
    is_ident(b) || LABEL_SYMBOLS.contains(&b)
}

impl Method for Asm {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let start = skip_space(m, 0);
        let mut end = start;
        while end < m.len() && is_label_byte(m[end]) {
            end += 1;
        }
        if end == start {
            return;
        }
        let name = slice(raw, start, end);
        if m.get(end) == Some(&b':') {
            sink.push(line, usize::from(self.in_proc), name);
            return;
        }
        let next = skip_space(m, end);
        if next == end {
            return;
        }
        let word = &m[next..ident_end(m, next)];
        if word.eq_ignore_ascii_case(PROC) {
            sink.push(line, 0, name);
            self.in_proc = true;
        } else if word.eq_ignore_ascii_case(ENDP) {
            self.in_proc = false;
        }
    }
}
