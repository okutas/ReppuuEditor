//! 改行(CRLF・LF・CR、指定があれば NEL・LS・PS も)の種類、数え方、探し方。
//!
//! 「CR の直後に LF」は CRLF、「CR の直後が LF でない、または本文の末尾」は CR だけの改行。
//! チャンクは CR と LF の間で分けない(`chunk.rs`)ので、チャンクの中だけで数えられる。
//!
//! NEL・LS・PS を改行にするかは、文書ごとの指定(`EolMode`)で決める。指定の無い関数は CR・LF だけを見る。
//! 指定を取る関数(`*_with`)は、指定が `Ascii` なら指定の無い関数と同じ道を通る。

use memchr::{memchr_iter, memchr2, memchr2_iter, memrchr2};

/// NEL(U+0085)の UTF-8 の 2 バイト
const NEL_LEAD: u8 = 0xC2;
const NEL_TAIL: u8 = 0x85;
/// LS(U+2028)・PS(U+2029)の UTF-8 の 3 バイト
const LS_PS_LEAD: u8 = 0xE2;
const LS_PS_MID: u8 = 0x80;
const LS_TAIL: u8 = 0xA8;
const PS_TAIL: u8 = 0xA9;
/// NEL の長さ(バイト)
const NEL_LEN: usize = 2;
/// LS・PS の長さ(バイト)
const LS_PS_LEN: usize = 3;
/// NEL・LS・PS の UTF-8 先頭バイト(NEL は C2、LS・PS は E2)。バイト走査時の判定目印に使用する
pub const UNICODE_EOL_LEADS: [u8; 2] = [NEL_LEAD, LS_PS_LEAD];
/// CR・LF と文字の改行を一度に探すとき、1 回に見る範囲(バイト)。
/// 片方しか無い本文で、もう一方を遠くまで探し続けないための区切り
const SCAN_WINDOW: usize = 4096;

/// 改行として見る文字の範囲
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EolMode {
    /// CR・LF だけ(既定)
    #[default]
    Ascii,
    /// CR・LF に加えて、NEL・LS・PS も改行
    Unicode,
}

/// 改行コードの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EolKind {
    Crlf,
    Lf,
    Cr,
    Nel,
    Ls,
    Ps,
}

impl EolKind {
    /// 改行の文字列
    pub fn as_str(self) -> &'static str {
        match self {
            EolKind::Crlf => "\r\n",
            EolKind::Lf => "\n",
            EolKind::Cr => "\r",
            EolKind::Nel => "\u{85}",
            EolKind::Ls => "\u{2028}",
            EolKind::Ps => "\u{2029}",
        }
    }
}

/// 文書全体の改行の数(種類ごと)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EolCounts {
    pub crlf: u64,
    pub lf: u64,
    pub cr: u64,
    pub nel: u64,
    pub ls: u64,
    pub ps: u64,
}

impl EolCounts {
    /// 改行の数(CRLF は1つ)
    pub fn total(&self) -> u64 {
        self.crlf + self.lf + self.cr + self.nel + self.ls + self.ps
    }

    /// 6 種類(CRLF・LF・CR・NEL・LS・PS)のうち2種類以上がある
    pub fn is_mixed(&self) -> bool {
        [self.crlf, self.lf, self.cr, self.nel, self.ls, self.ps]
            .into_iter()
            .filter(|&n| n > 0)
            .count()
            >= 2
    }

    /// NEL・LS・PS が1つでもある
    pub fn has_unicode(&self) -> bool {
        self.nel + self.ls + self.ps > 0
    }
}

/// 改行の数(種類ごと)。チャンクが持つ
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub crlf: usize,
    pub lf: usize,
    pub cr: usize,
    pub nel: usize,
    pub ls: usize,
    pub ps: usize,
}

impl Tally {
    /// 改行の数(CRLF は1つ)
    pub fn total(&self) -> usize {
        self.crlf + self.lf + self.cr + self.nel + self.ls + self.ps
    }

    pub fn add(&mut self, o: Tally) {
        self.crlf += o.crlf;
        self.lf += o.lf;
        self.cr += o.cr;
        self.nel += o.nel;
        self.ls += o.ls;
        self.ps += o.ps;
    }

    pub fn counts(&self) -> EolCounts {
        EolCounts {
            crlf: self.crlf as u64,
            lf: self.lf as u64,
            cr: self.cr as u64,
            nel: self.nel as u64,
            ls: self.ls as u64,
            ps: self.ps as u64,
        }
    }

    /// NEL・LS・PS が1つでもある
    pub fn has_unicode(&self) -> bool {
        self.nel + self.ls + self.ps > 0
    }
}

/// `b` の中の改行を種類ごとに数える。`b` の末尾の CR は CR だけの改行
pub fn tally(b: &[u8]) -> Tally {
    let lf_all = memchr_iter(b'\n', b).count();
    let (mut cr_all, mut crlf) = (0, 0);
    for p in memchr_iter(b'\r', b) {
        cr_all += 1;
        if b.get(p + 1) == Some(&b'\n') {
            crlf += 1;
        }
    }
    Tally {
        crlf,
        lf: lf_all - crlf,
        cr: cr_all - crlf,
        ..Tally::default()
    }
}

/// `full[..off]` の中で終わる改行の数(`off` が CRLF の途中なら、その改行は数えない)。
/// 直後の LF を見るため、`full` は `off` より後ろも含めて渡す
pub fn eols_before(full: &[u8], off: usize) -> usize {
    let pre = &full[..off];
    let mut n = memchr_iter(b'\n', pre).count();
    for p in memchr_iter(b'\r', pre) {
        if full.get(p + 1) != Some(&b'\n') {
            n += 1;
        }
    }
    n
}

/// `b` 内の各改行について、終わりの位置(改行直後のバイト)を順に返す。`b` 末尾の CR は CR だけの改行
pub fn eol_ends(b: &[u8]) -> impl Iterator<Item = usize> + '_ {
    memchr2_iter(b'\r', b'\n', b).filter_map(move |p| {
        if b[p] == b'\r' && b.get(p + 1) == Some(&b'\n') {
            // CRLF は LF のところで数える
            None
        } else {
            Some(p + 1)
        }
    })
}

/// `b` で最初の改行を探す: (内容の長さ, 改行の長さ)。無ければ None。`b` の末尾の CR は CR だけの改行
pub fn find_eol(b: &[u8]) -> Option<(usize, usize)> {
    let p = memchr::memchr2(b'\r', b'\n', b)?;
    let len = if b[p] == b'\r' && b.get(p + 1) == Some(&b'\n') {
        2
    } else {
        1
    };
    Some((p, len))
}

/// `b` の先頭にある改行の種類(改行で始まっていなければ None)
pub fn kind_at(b: &[u8]) -> Option<EolKind> {
    match b.first()? {
        b'\n' => Some(EolKind::Lf),
        b'\r' if b.get(1) == Some(&b'\n') => Some(EolKind::Crlf),
        b'\r' => Some(EolKind::Cr),
        _ => None,
    }
}

/// 書記素が改行(LF、CRLF、CR)か
pub fn is_eol(g: &str) -> bool {
    matches!(g, "\n" | "\r\n" | "\r")
}

/// `text` の改行(CRLF・LF・CR のどれも)をすべて `eol` にそろえる
pub fn normalize(text: &str, eol: EolKind) -> String {
    let b = text.as_bytes();
    let Some(first) = memchr::memchr2(b'\r', b'\n', b) else {
        return text.to_string();
    };
    let to = eol.as_str();
    let mut out = String::with_capacity(text.len() + text.len() / 16 + 2);
    let (mut last, mut skip_to) = (0, 0);
    for p in memchr2_iter(b'\r', b'\n', &b[first..]).map(|p| p + first) {
        if p < skip_to {
            // CRLF の LF
            continue;
        }
        out.push_str(&text[last..p]);
        out.push_str(to);
        last = if b[p] == b'\r' && b.get(p + 1) == Some(&b'\n') {
            p + 2
        } else {
            p + 1
        };
        skip_to = last;
    }
    out.push_str(&text[last..]);
    out
}

// ---- 改行モード(EolMode)指定付き API ----

/// `b[p..]` が NEL・LS・PS で始まるなら、その種類とバイトの長さ。
/// UTF-8 の先頭バイト(C2・E2)は続きのバイトと取り違えないので、文字の途中から読み始めても誤らない。
/// `b` の末尾で切れているときは、範囲の外を読まずに None
fn unicode_eol_at(b: &[u8], p: usize) -> Option<(EolKind, usize)> {
    match *b.get(p)? {
        NEL_LEAD if b.get(p + 1) == Some(&NEL_TAIL) => Some((EolKind::Nel, NEL_LEN)),
        LS_PS_LEAD if b.get(p + 1) == Some(&LS_PS_MID) => match b.get(p + 2) {
            Some(&LS_TAIL) => Some((EolKind::Ls, LS_PS_LEN)),
            Some(&PS_TAIL) => Some((EolKind::Ps, LS_PS_LEN)),
            _ => None,
        },
        _ => None,
    }
}

/// `b[..pos]` が NEL・LS・PS で終わるなら、その種類とバイトの長さ
fn unicode_eol_before(b: &[u8], pos: usize) -> Option<(EolKind, usize)> {
    if pos >= NEL_LEN && b[pos - NEL_LEN..pos] == [NEL_LEAD, NEL_TAIL] {
        return Some((EolKind::Nel, NEL_LEN));
    }
    if pos >= LS_PS_LEN && b[pos - LS_PS_LEN..pos - 1] == [LS_PS_LEAD, LS_PS_MID] {
        return match b[pos - 1] {
            LS_TAIL => Some((EolKind::Ls, LS_PS_LEN)),
            PS_TAIL => Some((EolKind::Ps, LS_PS_LEN)),
            _ => None,
        };
    }
    None
}

/// `b[p]` が CR か LF のとき、その位置から始まる改行(始まりの位置・バイトの長さ・種類)
fn ascii_eol_at(b: &[u8], p: usize) -> (usize, usize, EolKind) {
    match b[p] {
        b'\r' if b.get(p + 1) == Some(&b'\n') => (p, 2, EolKind::Crlf),
        b'\r' => (p, 1, EolKind::Cr),
        _ => (p, 1, EolKind::Lf),
    }
}

/// `from` 以降で最初の改行(始まりの位置・バイトの長さ・種類)。NEL・LS・PS も改行として見る。
/// CR・LF を探す範囲と、NEL・LS・PS を探す範囲を `SCAN_WINDOW` ごとにそろえて進めるので、
/// 一方しか無い本文でも、もう一方を探して本文の終わりまで走ることは無い
fn next_eol_unicode(b: &[u8], from: usize) -> Option<(usize, usize, EolKind)> {
    let mut s = from;
    while s < b.len() {
        let e = (s + SCAN_WINDOW).min(b.len());
        let ascii = memchr2(b'\r', b'\n', &b[s..e]).map(|p| p + s);
        // NEL・LS・PS は、見つけた CR・LF より前だけを探す
        let limit = ascii.unwrap_or(e);
        let uni = first_unicode_in(b, s, limit);
        if uni.is_some() {
            return uni;
        }
        if let Some(p) = ascii {
            return Some(ascii_eol_at(b, p));
        }
        s = e;
    }
    None
}

/// `b[lo..hi]` に始まる最初の NEL・LS・PS(始まりの位置・バイトの長さ・種類)。
/// 文字の続きが `hi` より後ろにあってもよい(`b` の中で読む)
fn first_unicode_in(b: &[u8], lo: usize, hi: usize) -> Option<(usize, usize, EolKind)> {
    memchr2_iter(NEL_LEAD, LS_PS_LEAD, &b[lo..hi])
        .map(|p| p + lo)
        .find_map(|p| unicode_eol_at(b, p).map(|(k, n)| (p, n, k)))
}

/// `b` の最後の改行(始まりの位置・バイトの長さ・種類)。NEL・LS・PS も改行として見る。
/// 範囲を `SCAN_WINDOW` ごとに後ろから見る(`next_eol_unicode` と同じ理由)
fn last_eol_unicode(b: &[u8]) -> Option<(usize, usize, EolKind)> {
    let mut e = b.len();
    while e > 0 {
        let s = e.saturating_sub(SCAN_WINDOW);
        let ascii = memrchr2(b'\r', b'\n', &b[s..e]).map(|p| p + s);
        // NEL・LS・PS は、見つけた CR・LF より後ろだけを探す
        let lo = ascii.unwrap_or(s);
        let uni = memchr2_iter(NEL_LEAD, LS_PS_LEAD, &b[lo..e])
            .rev()
            .map(|p| p + lo)
            .find_map(|p| unicode_eol_at(b, p).map(|(k, n)| (p, n, k)));
        if uni.is_some() {
            return uni;
        }
        if let Some(p) = ascii {
            // 最後の CR・LF が LF なら、直前が CR のとき CRLF
            return Some(if b[p] == b'\n' && p > 0 && b[p - 1] == b'\r' {
                (p - 1, 2, EolKind::Crlf)
            } else {
                ascii_eol_at(b, p)
            });
        }
        e = s;
    }
    None
}

/// NEL・LS・PS の数を (NEL, LS, PS) で返す
pub(crate) fn count_unicode(b: &[u8]) -> (usize, usize, usize) {
    let (mut nel, mut ls, mut ps) = (0, 0, 0);
    for p in memchr2_iter(NEL_LEAD, LS_PS_LEAD, b) {
        match unicode_eol_at(b, p) {
            Some((EolKind::Nel, _)) => nel += 1,
            Some((EolKind::Ls, _)) => ls += 1,
            Some((EolKind::Ps, _)) => ps += 1,
            _ => {}
        }
    }
    (nel, ls, ps)
}

/// `tally` の指定付き。`Unicode` なら、NEL・LS・PS も数える
pub fn tally_with(b: &[u8], mode: EolMode) -> Tally {
    let mut t = tally(b);
    if mode == EolMode::Unicode {
        (t.nel, t.ls, t.ps) = count_unicode(b);
    }
    t
}

/// `eols_before` の指定付き。`Unicode` なら、`full[..off]` の中で終わる NEL・LS・PS も数える
pub fn eols_before_with(full: &[u8], off: usize, mode: EolMode) -> usize {
    let n = eols_before(full, off);
    if mode == EolMode::Ascii {
        return n;
    }
    n + memchr2_iter(NEL_LEAD, LS_PS_LEAD, &full[..off])
        .filter(|&p| unicode_eol_at(full, p).is_some_and(|(_, len)| p + len <= off))
        .count()
}

/// `eol_ends` の指定付き
pub fn eol_ends_with(b: &[u8], mode: EolMode) -> impl Iterator<Item = usize> + '_ {
    EolEnds {
        b,
        pos: 0,
        unicode: mode == EolMode::Unicode,
        ascii: None,
        uni: None,
    }
}

/// `eol_ends_with` の中身。次の改行を探して、その終わりの位置を返す。
/// CR・LF と NEL・LS・PS はそれぞれ次回位置をキャッシュし、通過したときのみ再検索する
/// (どちらかが無い本文でも、無いほうを探して何度も本文の終わりまで走らない)
struct EolEnds<'a> {
    b: &'a [u8],
    pos: usize,
    unicode: bool,
    /// 次の CR・LF の位置。まだ探していなければ None、本文の終わりまで無いと分かっていれば Some(None)
    ascii: Option<Option<usize>>,
    /// 次の NEL・LS・PS(始まりの位置・バイトの長さ)。意味は `ascii` と同じ
    uni: Option<Option<(usize, usize)>>,
}

impl Iterator for EolEnds<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let from = self.pos;
        let rest = self.b.get(from..)?;
        let ascii = match self.ascii {
            Some(None) => None,
            Some(Some(p)) if p >= from => Some(p),
            _ => {
                let found = memchr2(b'\r', b'\n', rest).map(|p| p + from);
                self.ascii = Some(found);
                found
            }
        };
        let uni = match self.uni {
            _ if !self.unicode => None,
            Some(None) => None,
            Some(Some(u)) if u.0 >= from => Some(u),
            _ => {
                let found = first_unicode_in(self.b, from, self.b.len()).map(|(p, n, _)| (p, n));
                self.uni = Some(found);
                found
            }
        };
        let (start, len) = match (ascii, uni) {
            (Some(a), Some((u, n))) if u < a => (u, n),
            (Some(a), _) => {
                let (s, l, _) = ascii_eol_at(self.b, a);
                (s, l)
            }
            (None, Some(u)) => u,
            (None, None) => return None,
        };
        self.pos = start + len;
        Some(self.pos)
    }
}

/// `find_eol` の指定付き: (内容の長さ, 改行のバイトの長さ)
pub fn find_eol_with(b: &[u8], mode: EolMode) -> Option<(usize, usize)> {
    if mode == EolMode::Ascii {
        return find_eol(b);
    }
    next_eol_unicode(b, 0).map(|(start, len, _)| (start, len))
}

/// `b` で最後の改行を探す: (内容の長さ = 改行の始まり位置, 改行のバイト長)。無ければ None。
/// `b` の末尾の CR は CR だけの改行
pub fn rfind_eol_with(b: &[u8], mode: EolMode) -> Option<(usize, usize)> {
    if mode == EolMode::Ascii {
        let p = memrchr2(b'\r', b'\n', b)?;
        return Some(if b[p] == b'\n' && p > 0 && b[p - 1] == b'\r' {
            (p - 1, 2)
        } else {
            (p, 1)
        });
    }
    last_eol_unicode(b).map(|(start, len, _)| (start, len))
}

/// `kind_at` の指定付き
pub fn kind_at_with(b: &[u8], mode: EolMode) -> Option<EolKind> {
    if mode == EolMode::Unicode
        && let Some((kind, _)) = unicode_eol_at(b, 0)
    {
        return Some(kind);
    }
    kind_at(b)
}

/// `b[pos..]` が改行で始まるときの、その改行のバイトの長さ(CRLF は 2、NEL は 2、LS・PS は 3)。
/// 改行で始まっていなければ 0。`b` の末尾の CR は CR だけの改行
pub fn eol_len_at_with(b: &[u8], pos: usize, mode: EolMode) -> usize {
    if mode == EolMode::Unicode
        && let Some((_, len)) = unicode_eol_at(b, pos)
    {
        return len;
    }
    match b.get(pos) {
        Some(b'\r') if b.get(pos + 1) == Some(&b'\n') => 2,
        Some(b'\n' | b'\r') => 1,
        _ => 0,
    }
}

/// `b[..pos]` の終わりにある改行のバイトの長さ(CRLF は 2、NEL は 2、LS・PS は 3。改行で終わっていなければ 0)。
/// CR は、直後が LF かどうかを見ずに 1 とする
pub fn eol_len_before_with(b: &[u8], pos: usize, mode: EolMode) -> usize {
    if pos == 0 {
        return 0;
    }
    if mode == EolMode::Unicode
        && let Some((_, len)) = unicode_eol_before(b, pos)
    {
        return len;
    }
    match b[pos - 1] {
        b'\n' if pos >= 2 && b[pos - 2] == b'\r' => 2,
        b'\n' | b'\r' => 1,
        _ => 0,
    }
}

/// `is_eol` の指定付き
pub fn is_eol_with(g: &str, mode: EolMode) -> bool {
    is_eol(g) || (mode == EolMode::Unicode && matches!(g, "\u{85}" | "\u{2028}" | "\u{2029}"))
}

/// 1 文字が改行の文字(CR・LF、`Unicode` なら NEL・LS・PS も)か
pub fn is_eol_char_with(c: char, mode: EolMode) -> bool {
    matches!(c, '\r' | '\n')
        || (mode == EolMode::Unicode && matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}'))
}

/// `text` の最初の改行の手前まで(改行を含まない)。改行が無ければ `text` の全部
pub fn first_line_with(text: &str, mode: EolMode) -> &str {
    match find_eol_with(text.as_bytes(), mode) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// `normalize` の指定付き。`Unicode` なら、NEL・LS・PS も `eol` にそろえる
pub fn normalize_with(text: &str, eol: EolKind, mode: EolMode) -> String {
    if mode == EolMode::Ascii {
        return normalize(text, eol);
    }
    let b = text.as_bytes();
    let Some(mut cur) = next_eol_unicode(b, 0) else {
        return text.to_string();
    };
    let to = eol.as_str();
    let mut out = String::with_capacity(text.len() + text.len() / 16 + 2);
    let mut last = 0;
    loop {
        let (start, len, _) = cur;
        out.push_str(&text[last..start]);
        out.push_str(to);
        last = start + len;
        match next_eol_unicode(b, last) {
            Some(next) => cur = next,
            None => break,
        }
    }
    out.push_str(&text[last..]);
    out
}
