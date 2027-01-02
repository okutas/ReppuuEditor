//! Perl: `sub 名前` と、`package` の節。POD と `__END__` 以降は見ない

use super::util::{is_ident, skip_space, slice};
use super::{Method, Sink};

const KW_SUB: &[u8] = b"sub";
const KW_PACKAGE: &[u8] = b"package";
/// POD の開始(行頭の `=` + 英字)と終了
const POD_END: &[u8] = b"=cut";
/// これ以降を無視するマーカー行
const END_MARKS: [&[u8]; 2] = [b"__END__", b"__DATA__"];
/// 名前の前に付くと変数・参照になるシジル記号
const SIGILS: &[u8] = b"$@%&>{";

#[derive(Default)]
pub(super) struct Perl {
    in_pod: bool,
    ended: bool,
    /// `package` を見たあとか
    in_package: bool,
}

/// `i` から始まる名前(`::` を含んでよい)の終端位置。無ければ `i`
fn name_end(m: &[u8], i: usize) -> usize {
    if !m
        .get(i)
        .is_some_and(|&b| is_ident(b) && !b.is_ascii_digit())
    {
        return i;
    }
    let mut e = i;
    loop {
        if e < m.len() && is_ident(m[e]) {
            e += 1;
        } else if m.get(e) == Some(&b':') && m.get(e + 1) == Some(&b':') {
            e += 2;
        } else {
            return e;
        }
    }
}

impl Perl {
    /// `sub 名前` を検出したら項目として追加する。`at` は `sub` の直後の位置
    fn sub_at(&self, line: usize, raw: &str, m: &[u8], at: usize, sink: &mut Sink) {
        let s = skip_space(m, at);
        if s == at {
            return;
        }
        let e = name_end(m, s);
        if e == s {
            return;
        }
        // 名前の後ろが本体・引数・属性・行末のいずれか(`sub 名前;` は前方宣言のため除外)
        let next = skip_space(m, e);
        if next >= m.len() || matches!(m[next], b'{' | b'(' | b':') {
            sink.push(line, usize::from(self.in_package), slice(raw, s, e));
        }
    }
}

impl Method for Perl {
    fn piece(&mut self, line: usize, head: bool, raw: &str, m: &[u8], sink: &mut Sink) {
        if !head || self.ended {
            return;
        }
        let b = raw.as_bytes();
        if b.starts_with(POD_END) {
            self.in_pod = false;
            return;
        }
        if self.in_pod {
            return;
        }
        if b.first() == Some(&b'=') && b.get(1).is_some_and(u8::is_ascii_alphabetic) {
            self.in_pod = true;
            return;
        }
        if END_MARKS.iter().any(|mark| b.starts_with(mark)) {
            self.ended = true;
            return;
        }
        let mut first = true;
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
            let word = &m[s..i];
            let variable = s > 0 && SIGILS.contains(&m[s - 1]);
            if !variable && first && word == KW_PACKAGE {
                let n = skip_space(m, i);
                let e = name_end(m, n);
                if n > i && e > n {
                    sink.push(line, 0, slice(raw, n, e));
                    self.in_package = true;
                    i = e;
                }
            } else if !variable && word == KW_SUB {
                self.sub_at(line, raw, m, i, sink);
            }
            first = false;
        }
    }
}
