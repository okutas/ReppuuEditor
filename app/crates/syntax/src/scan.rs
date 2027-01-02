//! 色分け計算: 行頭状態と文字列から、色分け区間と行末状態を算出する。
//!
//! 文字列を UTF-8 バイト列として左から走査する。コメント・文字列・URL・数値・キーワードは
//! 重複しない区間として確定し(コメント・文字列内では他を探索しない)、その上に正規表現キーワードを重ねる。
//! 状態のみを進める場合(`advance`)は区間を生成せず、状態変化があり得る箇所だけを見て読み飛ばす。

use reppuu_core::{EolMode, eol_len_at_with, eol_len_before_with, find_eol_with};

use crate::COMMENT_COLUMN_MAX;
use crate::highlight::{HeredocStyle, Highlighter, is_word};
use crate::state::{COL_FAR, Heredoc, HeredocEnd, Hue, LineState, Quote, QuoteKind, Scan, Span};
use crate::typedef::StringEscape;

/// 文字列末尾や記号の途中で切れていないかを判定するため、末尾に残す先読み長(バイト)。
/// 生文字列の開始(`R"` + 区切り 16 文字 + `(`)より長い
const LOOKAHEAD: usize = 24;
/// 生文字列の区切り長の上限
const RAW_DELIM_MAX: usize = 16;
/// 生文字列の接頭辞を含む語の長さ上限(`u8R` など)
const RAW_PREFIX_MAX: usize = 6;
/// ヒアドキュメントの ID の長さの上限(バイト)
const HEREDOC_ID_MAX: usize = 32;
/// ヒアドキュメントの開始マークと ID(または引用符)の間に許す空白・タブ長の上限(バイト)
const HEREDOC_BLANK_MAX: usize = 8;
/// ヒアドキュメントの開始マーク判定に必要な先読み長
/// (マーク `<<<` / `<<-` の 3 + 間の空白 + 引用符 + ID + 引用符 + 次の 1 文字)。
/// 後続データがある場合は、これに満たない位置に開始マーク先頭があれば読み残す
const HEREDOC_LOOK: usize = 3 + HEREDOC_BLANK_MAX + 1 + HEREDOC_ID_MAX + 1 + 1;
/// 行頭の `#` の後ろの空白と、語の前後に許す空白長の上限(バイト)
const DIRECTIVE_BLANK_MAX: usize = 8;
/// 行頭が `#if 0` かを判定するのに必要な先読み長。後続データがある場合は、これに満たない行頭は読み残す
const DIRECTIVE_LOOK: usize = 48;
/// `#if 0` の深さの上限(超えたら数えない)
const IF0_DEPTH_MAX: u8 = u8::MAX;
/// 桁を数えるために行頭へ遡る最大バイト数
const COL_SCAN_BYTES: usize = COMMENT_COLUMN_MAX as usize * 4 + 8;
/// URL の始まり
const URL_SCHEMES: [&[u8]; 13] = [
    b"http://",
    b"https://",
    b"ftp://",
    b"file://",
    b"mailto:",
    b"ttp://",
    b"tp://",
    b"gopher://",
    b"news:",
    b"nntp://",
    b"telnet://",
    b"wais://",
    b"prospero://",
];
/// URL 先頭文字(小文字)。これ以外の文字では URL 開始を判定しない
const URL_HEADS: &[u8] = b"hfmtgnwp";
/// 先頭が省略された URL を開く際に補完する文字列(省略形 → 補完文字列)
const URL_COMPLETIONS: [(&[u8], &str); 2] = [(b"ttp://", "h"), (b"tp://", "ht")];
/// 英数字のほかに URL に使える半角の文字
const URL_SYMBOLS: &[u8] = b"-._~:/?#[]@!$&'()*+,;=%";
/// URL の末尾に付いていても URL に含めない文字
const URL_TRAILING: &[u8] = b".,)";
/// 語の先頭に付けられる記号
const WORD_SYMBOLS: &[u8] = b"#$@\\";

/// 位置から取得した URL 一致情報
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlHit {
    /// 文字列の中の範囲(バイト)
    pub start: usize,
    pub end: usize,
    /// OS に渡して開く文字列
    pub open: String,
}

enum Eol {
    No,
    Yes(usize),
    /// CR の後ろがまだ読めない
    Pending,
}

enum StrBody {
    /// 閉じる引用符の後ろの位置
    Closed(usize),
    /// 閉じる引用符が無いまま行末(または文字列末尾)に到達した位置
    Eol(usize),
    /// 後続が読めず確定できない位置
    Pending(usize),
}

enum Marker {
    Line(usize),
    Block(u8, usize),
}

/// 行頭判定の結果
enum LineStep {
    /// 判定に後続データが必要なため、行頭で読み残す
    Hold,
    /// 行を色分けし終えた。次に走査する位置
    Done(usize),
    /// 行頭ルールに一致しなかった(状態が更新されている場合あり)。現在位置から続行する
    Go,
}

/// ヒアドキュメント内の行が終端行か
enum Close {
    /// 終端行。ID の終端位置
    Yes(usize),
    No,
    /// 後続が読めず判定不能
    Unknown,
}

/// 行頭の `#` の行の種類
enum Directive {
    /// `#if`
    If,
    /// `#ifdef`・`#ifndef`
    IfOther,
    Endif,
    /// `#else`・`#elif`
    Else,
}

fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn is_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `from` から空白・タブを読み飛ばした位置
fn skip_blank(t: &[u8], from: usize) -> usize {
    from + t[from.min(t.len())..]
        .iter()
        .take_while(|&&b| is_blank(b))
        .count()
}

fn has_eol(t: &[u8], mode: EolMode) -> bool {
    find_eol_with(t, mode).is_some()
}

/// 通常の色分け状態で走査する状態か(ヒアドキュメント開始マーク行の残りを含む)
fn is_plain(state: LineState) -> bool {
    matches!(state, LineState::Normal | LineState::HeredocHead(_))
}

/// `t[j]` が `#` の行の種類と、語の終わりの位置(`#` と語の間の空白は許す)
fn directive(t: &[u8], j: usize) -> Option<(Directive, usize)> {
    let blanks = t[j + 1..]
        .iter()
        .take(DIRECTIVE_BLANK_MAX)
        .take_while(|&&b| is_blank(b))
        .count();
    let s = j + 1 + blanks;
    let len = t[s..].iter().take_while(|&&b| is_id_byte(b)).count();
    let kind = match &t[s..s + len] {
        b"if" => Directive::If,
        b"ifdef" | b"ifndef" => Directive::IfOther,
        b"endif" => Directive::Endif,
        b"else" | b"elif" | b"elifdef" | b"elifndef" => Directive::Else,
        _ => return None,
    };
    Some((kind, s + len))
}

/// 位置 `i` から始まるヒアドキュメント開始マークなら (ID 情報, マーク終端位置)
fn heredoc_start(t: &[u8], i: usize, style: HeredocStyle) -> Option<(Heredoc, usize)> {
    // シェルの `<<<word`(here-string)の 2 つ目の `<` からは開始とみなさない
    if style == HeredocStyle::Shell && i > 0 && t[i - 1] == b'<' {
        return None;
    }
    let rest = &t[i..];
    let (mut k, mut end) = match style {
        HeredocStyle::Php if rest.starts_with(b"<<<") => (i + 3, HeredocEnd::Php),
        HeredocStyle::Shell if rest.starts_with(b"<<") => (i + 2, HeredocEnd::Exact),
        _ => return None,
    };
    if style == HeredocStyle::Shell {
        match t.get(k) {
            Some(b'-') => {
                end = HeredocEnd::Tabs;
                k += 1;
            }
            Some(b'~') => {
                end = HeredocEnd::Spaces;
                k += 1;
            }
            _ => {}
        }
    }
    // マークと ID(または引用符)の間の空白・タブ
    let blanks = t[k..]
        .iter()
        .take(HEREDOC_BLANK_MAX + 1)
        .take_while(|&&b| is_blank(b))
        .count();
    if blanks > HEREDOC_BLANK_MAX {
        return None;
    }
    k += blanks;
    let quote = match t.get(k) {
        Some(&q @ (b'"' | b'\'')) => {
            k += 1;
            Some(q)
        }
        _ => None,
    };
    // ID は英字または `_` で始まる(`1<<2` のような数値は開始とみなさない)
    if !t
        .get(k)
        .is_some_and(|&b| b.is_ascii_alphabetic() || b == b'_')
    {
        return None;
    }
    let len = t[k..]
        .iter()
        .take(HEREDOC_ID_MAX + 1)
        .take_while(|&&b| is_id_byte(b))
        .count();
    if len > HEREDOC_ID_MAX {
        return None;
    }
    let mut mark_end = k + len;
    if let Some(q) = quote {
        if t.get(mark_end) != Some(&q) {
            return None;
        }
        mark_end += 1;
    }
    let id = Heredoc {
        hash: fnv(&t[k..k + len]),
        len: len as u8,
        end,
    };
    Some((id, mark_end))
}

/// ヒアドキュメント内の位置 `i`(行頭)からの行が終端行か。`more` が true で
/// 行の続きが読めていなければ `Unknown`
fn heredoc_close(h: Heredoc, t: &[u8], i: usize, more: bool, mode: EolMode) -> Close {
    let j = match h.end {
        HeredocEnd::Exact => i,
        HeredocEnd::Tabs => i + t[i..].iter().take_while(|&&b| b == b'\t').count(),
        HeredocEnd::Php | HeredocEnd::Spaces => skip_blank(t, i),
    };
    let len = usize::from(h.len);
    let rest = &t[j..];
    if rest.len() <= len && more && !has_eol(rest, mode) {
        return Close::Unknown;
    }
    if rest.len() < len || has_eol(&rest[..len], mode) || fnv(&rest[..len]) != h.hash {
        return Close::No;
    }
    let closed = match rest.get(len) {
        // 本文末尾は行末として扱う
        None => true,
        Some(&b) if h.end == HeredocEnd::Php => !is_id_byte(b),
        Some(_) => is_eol_at(rest, len, mode),
    };
    if closed {
        Close::Yes(j + len)
    } else {
        Close::No
    }
}

/// 位置 `i` の改行判定。改行バイト長は CRLF=2、LF/CR=1、NEL=2、LS/PS=3
/// (NEL・LS・PS は `mode` が `Unicode` のときのみ)
fn eol_at(t: &[u8], i: usize, more: bool, mode: EolMode) -> Eol {
    match t[i] {
        b'\n' => Eol::Yes(1),
        b'\r' => match t.get(i + 1) {
            Some(b'\n') => Eol::Yes(2),
            None if more => Eol::Pending,
            Some(_) | None => Eol::Yes(1),
        },
        _ if mode == EolMode::Unicode => match eol_len_at_with(t, i, mode) {
            0 => Eol::No,
            len => Eol::Yes(len),
        },
        _ => Eol::No,
    }
}

/// 位置 `i` が改行の始まりか(CR・LF、`mode` が `Unicode` なら NEL・LS・PS も)
fn is_eol_at(t: &[u8], i: usize, mode: EolMode) -> bool {
    match t.get(i) {
        Some(b'\n' | b'\r') => true,
        Some(_) if mode == EolMode::Unicode => eol_len_at_with(t, i, mode) > 0,
        _ => false,
    }
}

/// `from` 以降で最初の改行の位置(無ければ終わり)
fn eol_scan(t: &[u8], from: usize, mode: EolMode) -> usize {
    let from = from.min(t.len());
    find_eol_with(&t[from..], mode).map_or(t.len(), |(p, _)| from + p)
}

fn starts_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() >= needle.len() && hay[..needle.len()].eq_ignore_ascii_case(needle)
}

/// 半角英字の大小を区別せずに探す(`needle` は空でない)
fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let first = needle[0];
    let (lo, up) = (first.to_ascii_lowercase(), first.to_ascii_uppercase());
    let last = hay.len().checked_sub(needle.len())?;
    (0..=last).find(|&p| {
        let b = hay[p];
        (b == lo || b == up) && hay[p..p + needle.len()].eq_ignore_ascii_case(needle)
    })
}

fn utf8_len(b: u8) -> usize {
    match b {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    }
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// 文字数(UTF-8 継続バイトは除外)。`COL_FAR` で上限をクランプする
fn chars(t: &[u8]) -> u32 {
    let n = t.iter().filter(|&&b| b & 0xC0 != 0x80).count();
    u32::try_from(n).unwrap_or(COL_FAR).min(COL_FAR)
}

/// 位置 `i` の桁(0 始まり)。行頭が探索範囲外なら `COL_FAR`
fn col_at(t: &[u8], i: usize, base_col: u32, mode: EolMode) -> u32 {
    let lo = i.saturating_sub(COL_SCAN_BYTES);
    let mut j = i;
    while j > lo {
        // 直前が改行の終わりなら、ここが行頭
        let at_head = match mode {
            EolMode::Ascii => matches!(t[j - 1], b'\n' | b'\r'),
            EolMode::Unicode => eol_len_before_with(t, j, mode) > 0,
        };
        if at_head {
            return chars(&t[j..i]);
        }
        j -= 1;
    }
    if lo > 0 || base_col >= COL_FAR {
        COL_FAR
    } else {
        (base_col + chars(&t[..i])).min(COL_FAR)
    }
}

fn quote_hue(ch: u8) -> Hue {
    if ch == b'\'' {
        Hue::SingleQuote
    } else {
        Hue::DoubleQuote
    }
}

/// 区間を追加する(直前区間と隣接し同じ色なら結合する)
fn emit(out: &mut Option<&mut Vec<Span>>, start: usize, end: usize, hue: Hue) {
    if start >= end {
        return;
    }
    if let Some(v) = out.as_deref_mut() {
        match v.last_mut() {
            Some(last) if last.hue == hue && last.end == start => last.end = end,
            _ => v.push(Span { start, end, hue }),
        }
    }
}

/// `i` から始まる数値の終わり(`t[i]` は半角数字)
fn number_end(t: &[u8], i: usize) -> usize {
    let n = t.len();
    let digit = |j: usize| j < n && (t[j].is_ascii_digit() || t[j] == b'_');
    let mut j = i;
    let prefixed = t[i] == b'0' && i + 1 < n && matches!(t[i + 1], b'x' | b'X' | b'b' | b'B');
    if prefixed {
        j += 2;
    } else {
        while digit(j) {
            j += 1;
        }
        if j + 1 < n && t[j] == b'.' && t[j + 1].is_ascii_digit() {
            j += 1;
            while digit(j) {
                j += 1;
            }
        }
        if j < n && matches!(t[j], b'e' | b'E') {
            let mut k = j + 1;
            if k < n && matches!(t[k], b'+' | b'-') {
                k += 1;
            }
            if k < n && t[k].is_ascii_digit() {
                j = k;
                while j < n && t[j].is_ascii_digit() {
                    j += 1;
                }
            }
        }
    }
    while j < n && is_word(t[j]) {
        j += 1;
    }
    j
}

/// `i` から始まる URL の終わり。URL でなければ None
fn url_end(t: &[u8], i: usize) -> Option<usize> {
    if !URL_HEADS.contains(&t[i].to_ascii_lowercase()) {
        return None;
    }
    let scheme = URL_SCHEMES.iter().find(|s| starts_ci(&t[i..], s))?;
    let body = i + scheme.len();
    let mut end = body;
    while end < t.len() && (t[end].is_ascii_alphanumeric() || URL_SYMBOLS.contains(&t[end])) {
        end += 1;
    }
    while end > body && URL_TRAILING.contains(&t[end - 1]) {
        end -= 1;
    }
    (end > body).then_some(end)
}

impl Highlighter {
    /// 行末に着いたときの、次の行の行頭の状態
    pub fn line_end(&self, state: LineState) -> LineState {
        match state {
            LineState::LineComment => LineState::Normal,
            LineState::Str(q) if q.kind == QuoteKind::Plain && self.single_line => {
                LineState::Normal
            }
            // 開始マーク行が終わるとヒアドキュメント本体に入る
            LineState::HeredocHead(h) => LineState::Heredoc(h),
            s => s,
        }
    }

    /// 行頭(`i`)で `#if 0` の開始・範囲内の `#if`/`#endif`/`#else`・ヒアドキュメント終端行を判定する。
    /// `#if 0` やヒアドキュメントの色分けが無効なタイプでは呼ばない
    fn line_start(
        &self,
        scan: &mut Scan,
        t: &[u8],
        i: usize,
        more: bool,
        base_col: u32,
        out: &mut Option<&mut Vec<Span>>,
    ) -> LineStep {
        let n = t.len();
        // 行頭空白の直後が `#` で、指令の種類を確定するのに長さが足りない場合
        let mode = self.eol_mode;
        let short = |j: usize| more && n - j < DIRECTIVE_LOOK && !has_eol(&t[j..], mode);
        match scan.state {
            LineState::Normal if self.if0_on => {
                let j = skip_blank(t, i);
                if j >= n {
                    return if more { LineStep::Hold } else { LineStep::Go };
                }
                if t[j] != b'#' {
                    return LineStep::Go;
                }
                if short(j) {
                    return LineStep::Hold;
                }
                if let Some((Directive::If, word_end)) = directive(t, j)
                    && self.if0_start(t, word_end, base_col)
                {
                    let e = eol_scan(t, j, mode);
                    emit(out, i, e, Hue::If0);
                    scan.state = LineState::If0(1);
                    return LineStep::Done(e);
                }
                LineStep::Go
            }
            LineState::If0(depth) => {
                let j = skip_blank(t, i);
                if j >= n {
                    return if more { LineStep::Hold } else { LineStep::Go };
                }
                if t[j] != b'#' {
                    return LineStep::Go;
                }
                if short(j) {
                    return LineStep::Hold;
                }
                match directive(t, j) {
                    // 深さが上限のときは数えない
                    Some((Directive::If | Directive::IfOther, _)) if depth < IF0_DEPTH_MAX => {
                        scan.state = LineState::If0(depth + 1);
                    }
                    Some((Directive::Endif, _)) if depth <= 1 => {
                        // `#endif` の行まで色分けし、次の行から通常状態に戻す
                        let e = eol_scan(t, j, mode);
                        emit(out, i, e, Hue::If0);
                        scan.state = LineState::Normal;
                        return LineStep::Done(e);
                    }
                    Some((Directive::Endif, _)) => scan.state = LineState::If0(depth - 1),
                    // 範囲を終える行。この行以降は通常の色分け
                    Some((Directive::Else, _)) if depth <= 1 => scan.state = LineState::Normal,
                    _ => {}
                }
                LineStep::Go
            }
            LineState::Heredoc(h) => match heredoc_close(h, t, i, more, mode) {
                Close::Unknown => LineStep::Hold,
                Close::Yes(e) => {
                    emit(out, i, e, Hue::Heredoc);
                    scan.state = LineState::Normal;
                    LineStep::Done(e)
                }
                Close::No => LineStep::Go,
            },
            _ => LineStep::Go,
        }
    }

    /// 行頭の `#if` の直後(`word_end`)が、空白 + `0` + (空白を除いて)行末またはコメント開始か
    fn if0_start(&self, t: &[u8], word_end: usize, base_col: u32) -> bool {
        let z = skip_blank(t, word_end);
        if z == word_end || z - word_end > DIRECTIVE_BLANK_MAX || t.get(z) != Some(&b'0') {
            return false;
        }
        // `0` の後ろの空白・タブを飛ばし、その先が行末またはコメント開始のときのみ
        let after = skip_blank(t, z + 1);
        match t.get(after) {
            None => true,
            Some(_) if is_eol_at(t, after, self.eol_mode) => true,
            Some(_) => self.comment_at(t, after, base_col).is_some(),
        }
    }

    /// 状態のみを進める。`text` は改行を含んでよい。戻り値は消費したバイト数。
    /// `more` が true なら、後続があるため末尾で切れている可能性のある記号の手前で停止し、残りを消費しない
    /// (後続を連結し、未消費の位置から再呼び出しする)。false なら末尾まで読む
    pub fn advance(&self, scan: &mut Scan, text: &str, more: bool) -> usize {
        self.run(scan, text, more, None)
    }

    /// 1 行(または長い行の一部ウィンドウ)の色分け区間を `out` に追加する。`text` に改行を含めない。
    /// 終了時の `scan.state` は `text` 末尾の状態(行末遷移は `line_end` で行う)
    pub fn highlight(&self, scan: &mut Scan, text: &str, out: &mut Vec<Span>) {
        let from = out.len();
        self.run(scan, text, false, Some(&mut *out));
        if self.regexes.is_empty() {
            return;
        }
        self.overlay(text, out, from);
    }

    fn stop(&self, scan: &mut Scan, t: &[u8], i: usize, base_col: u32) -> usize {
        if self.needs_col {
            scan.col = col_at(t, i, base_col, self.eol_mode);
        }
        i
    }

    fn run(
        &self,
        scan: &mut Scan,
        text: &str,
        more: bool,
        mut out: Option<&mut Vec<Span>>,
    ) -> usize {
        let t = text.as_bytes();
        let n = t.len();
        let mode = self.eol_mode;
        let base_col = scan.col;
        let color = out.is_some();
        let mut i = 0usize;
        // 行頭判定(`#if 0`・ヒアドキュメント終端)が必要なタイプのみ行頭を追跡する
        let line_aware = self.if0_on || self.heredoc.is_some();
        let mut bol = line_aware && base_col == 0;
        // ブロックコメント開始位置(現在行での区間の先頭)
        let mut span_from: Option<usize> = None;
        while i < n {
            if bol {
                bol = false;
                match self.line_start(scan, t, i, more, base_col, &mut out) {
                    LineStep::Hold => return self.stop(scan, t, i, base_col),
                    LineStep::Done(e) => {
                        i = e;
                        continue;
                    }
                    LineStep::Go => {}
                }
            }
            if !color && is_plain(scan.state) {
                while i < n && !self.interest[t[i] as usize] {
                    i += 1;
                }
                if i >= n {
                    break;
                }
            }
            if !matches!(scan.state, LineState::Block(_)) {
                match eol_at(t, i, more, mode) {
                    Eol::Yes(len) => {
                        i += len;
                        scan.state = self.line_end(scan.state);
                        bol = line_aware;
                        continue;
                    }
                    Eol::Pending => return self.stop(scan, t, i, base_col),
                    Eol::No => {}
                }
            }
            match scan.state {
                LineState::Block(k) => {
                    let Some(bc) = self.blocks.get(usize::from(k)).and_then(Option::as_ref) else {
                        scan.state = LineState::Normal;
                        continue;
                    };
                    let s = span_from.take().unwrap_or(i);
                    match find_ci(&t[i..], &bc.end) {
                        Some(rel) => {
                            let e = i + rel + bc.end.len();
                            emit(&mut out, s, e, Hue::Comment);
                            i = e;
                            scan.state = LineState::Normal;
                        }
                        None if more => {
                            // 終端文字列がチャンク境界をまたぐ可能性があるため、その分だけ読み残す
                            let keep = (bc.end.len() - 1).min(n - i);
                            let mut stop = n - keep;
                            while stop > i && stop < n && t[stop] & 0xC0 == 0x80 {
                                stop -= 1;
                            }
                            emit(&mut out, s, stop, Hue::Comment);
                            return self.stop(scan, t, stop, base_col);
                        }
                        None => {
                            emit(&mut out, s, n, Hue::Comment);
                            i = n;
                        }
                    }
                }
                LineState::LineComment => {
                    let e = eol_scan(t, i, mode);
                    emit(&mut out, i, e, Hue::Comment);
                    i = e;
                }
                LineState::Str(q) => match self.str_body(q, t, i, more) {
                    StrBody::Closed(e) => {
                        emit(&mut out, i, e, quote_hue(q.ch));
                        i = e;
                        scan.state = LineState::Normal;
                    }
                    StrBody::Eol(e) => {
                        emit(&mut out, i, e, quote_hue(q.ch));
                        i = e;
                    }
                    StrBody::Pending(p) => {
                        emit(&mut out, i, p, quote_hue(q.ch));
                        return self.stop(scan, t, p, base_col);
                    }
                },
                LineState::If0(_) => {
                    let e = eol_scan(t, i, mode);
                    emit(&mut out, i, e, Hue::If0);
                    i = e;
                }
                LineState::Heredoc(_) => {
                    let e = eol_scan(t, i, mode);
                    emit(&mut out, i, e, Hue::Heredoc);
                    i = e;
                }
                LineState::Normal | LineState::HeredocHead(_) => {
                    let b = t[i];
                    let special = self.interest[b as usize];
                    let look = if b == b'<' && self.heredoc.is_some() {
                        HEREDOC_LOOK
                    } else {
                        LOOKAHEAD
                    };
                    if more && special && n - i < look {
                        // 引用符直前の判定文字も合わせて読み残す
                        let mut from = i - self.tail_hold(&t[..i]);
                        if look == HEREDOC_LOOK {
                            // `<` の連続を境界で分断しない(2 つ目の `<` から読むと直前の `<` が見えないため)
                            let run = t[..i].iter().rev().take_while(|&&c| c == b'<').count();
                            from = from.min(i - run);
                        }
                        return self.stop(scan, t, from, base_col);
                    }
                    if special && self.comment_on {
                        match self.comment_at(t, i, base_col) {
                            Some(Marker::Line(len)) => {
                                let e = eol_scan(t, i + len, mode);
                                if more && e >= n && matches!(scan.state, LineState::HeredocHead(_))
                                {
                                    // 行末が見えないコメントは状態が変わらないよう開始位置の手前で読み残す
                                    return self.stop(scan, t, i, base_col);
                                }
                                emit(&mut out, i, e, Hue::Comment);
                                i = e;
                                // ヒアドキュメント開始マーク行は、行末までコメントでも状態を維持する
                                if e >= n && scan.state == LineState::Normal {
                                    scan.state = LineState::LineComment;
                                }
                                continue;
                            }
                            Some(Marker::Block(k, len)) => {
                                scan.state = LineState::Block(k);
                                span_from = Some(i);
                                i += len;
                                if i >= n {
                                    emit(&mut out, span_from.take().unwrap_or(i), n, Hue::Comment);
                                }
                                continue;
                            }
                            None => {}
                        }
                    }
                    if ((b == b'\'' && self.single_on) || (b == b'"' && self.double_on))
                        && let Some((quote, from)) = self.string_start(t, i)
                    {
                        // 複数行文字列か、閉じ引用符が無くても行末まで塗る文字列か
                        let decided =
                            quote.kind != QuoteKind::Plain || !self.single_line || self.to_eol;
                        match self.str_body(quote, t, from, more) {
                            StrBody::Closed(e) => {
                                emit(&mut out, i, e, quote_hue(b));
                                i = e;
                                continue;
                            }
                            StrBody::Eol(e) if decided => {
                                emit(&mut out, i, e, quote_hue(b));
                                scan.state = LineState::Str(quote);
                                i = e;
                                continue;
                            }
                            StrBody::Pending(p) if decided => {
                                emit(&mut out, i, p, quote_hue(b));
                                scan.state = LineState::Str(quote);
                                return self.stop(scan, t, p, base_col);
                            }
                            StrBody::Pending(_) => return self.stop(scan, t, i, base_col),
                            // 閉じ引用符が無いため文字列開始とみなさない
                            StrBody::Eol(_) => {}
                        }
                    }
                    if b == b'<'
                        && scan.state == LineState::Normal
                        && let Some(style) = self.heredoc
                        && let Some((id, e)) = heredoc_start(t, i, style)
                    {
                        // 1 行に開始マークが複数あっても最初の 1 つだけ処理する
                        emit(&mut out, i, e, Hue::Heredoc);
                        scan.state = LineState::HeredocHead(id);
                        i = e;
                        continue;
                    }
                    if color {
                        i = self.plain_token(t, i, &mut out);
                    } else {
                        i += utf8_len(b).min(n - i);
                    }
                }
            }
        }
        let mut end = i.min(n);
        // 後続があるときは、引用符直前の判定文字(生文字列の接頭辞など)が分断されないよう読み残す
        if more && end == n && is_plain(scan.state) {
            end -= self.tail_hold(&t[..n]);
        }
        self.stop(scan, t, end, base_col)
    }

    /// 末尾にある「次の引用符が文字列開始かを決める文字」(`R`・`@`・`=` など)の長さ。
    /// 後続の先頭に引用符が来る可能性があるため、境界をまたがないよう読み残す
    fn tail_hold(&self, t: &[u8]) -> usize {
        let Some(&last) = t.last() else {
            return 0;
        };
        match self.escape {
            StringEscape::Html if self.single_on || self.double_on => {
                let spaces = t
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b' ' || b == b'\t')
                    .count();
                match t.len().checked_sub(spaces + 1) {
                    Some(at) if t[at] == b'=' => spaces + 1,
                    _ => 0,
                }
            }
            StringEscape::C | StringEscape::Csharp if self.double_on => {
                if last == b'R' {
                    // 語の頭(接頭辞の `u8` などを含む)から
                    let run = t.iter().rev().take_while(|&&b| is_word(b)).count();
                    if run <= RAW_PREFIX_MAX { run } else { 0 }
                } else if last == b'@' && self.escape == StringEscape::Csharp {
                    1
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    /// 色分け区間生成時の、コメント・文字列以外のトークン 1 個分(URL・数値・キーワード)。次の位置を返す
    fn plain_token(&self, t: &[u8], i: usize, out: &mut Option<&mut Vec<Span>>) -> usize {
        let n = t.len();
        let b = t[i];
        if self.words.has_free()
            && let Some((len, set)) = self.words.free_match(t, i)
        {
            emit(out, i, i + len, Hue::Keyword(set));
            return i + len;
        }
        let after_word = i > 0
            && (is_word(t[i - 1])
                || (self.dash && t[i - 1] == b'-' && i >= 2 && is_word(t[i - 2])));
        if is_word(b) {
            let mut j = i + 1;
            while j < n && self.in_word(t, j) {
                // 日本語や記号を含む語は英単語の途中からも始まるため、そこまでで切り上げる
                if self.words.has_free() && self.words.free_match(t, j).is_some() {
                    return j;
                }
                j += 1;
            }
            if !after_word {
                if self.url_on
                    && let Some(e) = url_end(t, i)
                {
                    emit(out, i, e, Hue::Url);
                    return e;
                }
                if self.number_on && b.is_ascii_digit() {
                    let e = number_end(t, i);
                    emit(out, i, e, Hue::Number);
                    // `-` を含む語の先頭数字だけを数値とする(残りは語の続き)
                    return e.max(j);
                }
                if let Some(set) = self.words.lookup(&t[i..j]) {
                    emit(out, i, j, Hue::Keyword(set));
                }
            }
            return j;
        }
        if self.words.symbol && WORD_SYMBOLS.contains(&b) && !after_word {
            let mut j = i + 1;
            while j < n && is_word(t[j]) {
                j += 1;
            }
            if j > i + 1
                && let Some(set) = self.words.lookup(&t[i..j])
            {
                emit(out, i, j, Hue::Keyword(set));
                return j;
            }
        }
        i + utf8_len(b).min(n - i)
    }

    /// 位置 `j` が語の継続文字か(単語構成文字、および `-` 許可タイプでは直後に単語構成文字が続く `-`)
    fn in_word(&self, t: &[u8], j: usize) -> bool {
        is_word(t[j]) || (self.dash && t[j] == b'-' && t.get(j + 1).is_some_and(|&c| is_word(c)))
    }

    /// 位置 `i` から始まるコメント(行コメント → ブロックコメントの順に判定)
    fn comment_at(&self, t: &[u8], i: usize, base_col: u32) -> Option<Marker> {
        for lc in &self.line_comments {
            if starts_ci(&t[i..], &lc.start)
                && (lc.column == 0 || col_at(t, i, base_col, self.eol_mode) + 1 == lc.column)
            {
                return Some(Marker::Line(lc.start.len()));
            }
        }
        for (k, bc) in self.blocks.iter().enumerate() {
            if let Some(bc) = bc
                && starts_ci(&t[i..], &bc.start)
            {
                return Some(Marker::Block(k as u8, bc.start.len()));
            }
        }
        None
    }

    /// 位置 `i` の引用符が文字列開始なら (種類, 本文開始位置)
    fn string_start(&self, t: &[u8], i: usize) -> Option<(Quote, usize)> {
        let q = t[i];
        let plain = |kind| Some((Quote { ch: q, kind }, i + 1));
        match self.escape {
            StringEscape::Plsql => plain(QuoteKind::Plain),
            StringEscape::Html => {
                // 属性の値だけ: 直前の空白でない文字が `=`
                let mut j = i;
                while j > 0 && matches!(t[j - 1], b' ' | b'\t') {
                    j -= 1;
                }
                (j > 0 && t[j - 1] == b'=')
                    .then(|| plain(QuoteKind::Plain))
                    .flatten()
            }
            esc => {
                if esc == StringEscape::Python && i + 2 < t.len() && t[i + 1] == q && t[i + 2] == q
                {
                    return Some((
                        Quote {
                            ch: q,
                            kind: QuoteKind::Triple,
                        },
                        i + 3,
                    ));
                }
                if q == b'"' {
                    if esc == StringEscape::Csharp && i > 0 && t[i - 1] == b'@' {
                        return plain(QuoteKind::Verbatim);
                    }
                    if matches!(esc, StringEscape::C | StringEscape::Csharp)
                        && let Some(raw) = raw_start(t, i, self.eol_mode)
                    {
                        return Some(raw);
                    }
                }
                plain(QuoteKind::Plain)
            }
        }
    }

    /// 文字列の本文を `from` から読む
    fn str_body(&self, q: Quote, t: &[u8], from: usize, more: bool) -> StrBody {
        let n = t.len();
        let mode = self.eol_mode;
        let mut j = from;
        while j < n {
            let c = t[j];
            if is_eol_at(t, j, mode) {
                return StrBody::Eol(j);
            }
            match q.kind {
                QuoteKind::Plain | QuoteKind::Triple => {
                    let backslash =
                        !matches!(self.escape, StringEscape::Plsql | StringEscape::Html);
                    if backslash && c == b'\\' {
                        if j + 1 >= n {
                            return if more {
                                StrBody::Pending(j)
                            } else {
                                StrBody::Eol(n)
                            };
                        }
                        // 次の文字をスキップ(直後が改行なら改行はスキップせず文字列終端とする)
                        j += if is_eol_at(t, j + 1, mode) { 1 } else { 2 };
                        continue;
                    }
                    if c == q.ch {
                        if q.kind == QuoteKind::Triple {
                            if j + 2 < n {
                                if t[j + 1] == q.ch && t[j + 2] == q.ch {
                                    return StrBody::Closed(j + 3);
                                }
                            } else if more && t[j + 1..].iter().all(|&b| b == q.ch) {
                                return StrBody::Pending(j);
                            }
                        } else if self.escape == StringEscape::Plsql {
                            // 引用符 2 つ連続で引用符 1 つを表す
                            match t.get(j + 1) {
                                Some(&b) if b == q.ch => {
                                    j += 2;
                                    continue;
                                }
                                None if more => return StrBody::Pending(j),
                                _ => return StrBody::Closed(j + 1),
                            }
                        } else {
                            return StrBody::Closed(j + 1);
                        }
                    }
                }
                QuoteKind::Verbatim => {
                    if c == q.ch {
                        match t.get(j + 1) {
                            Some(&b) if b == q.ch => {
                                j += 2;
                                continue;
                            }
                            None if more => return StrBody::Pending(j),
                            _ => return StrBody::Closed(j + 1),
                        }
                    }
                }
                QuoteKind::Raw { hash, len } => {
                    if c == b')' {
                        let len = usize::from(len);
                        match t.get(j + 1 + len) {
                            Some(&b'"') if fnv(&t[j + 1..j + 1 + len]) == hash => {
                                return StrBody::Closed(j + len + 2);
                            }
                            None if more => return StrBody::Pending(j),
                            _ => {}
                        }
                    }
                }
            }
            j += 1;
        }
        if more {
            StrBody::Pending(n)
        } else {
            StrBody::Eol(n)
        }
    }

    /// 正規表現キーワードの一致を、`out[from..]` の区間の上に重ねる
    fn overlay(&self, text: &str, out: &mut Vec<Span>, from: usize) {
        let over = self.overlay_spans(text);
        if over.is_empty() {
            return;
        }
        apply_overlay(over, out, from);
    }

    /// 正規表現キーワードの一致からオーバーレイ区間を算出する(開始位置順)。
    /// 定義順で前のキーワードが優先され、後ろは既存区間と重ならない部分のみ適用される
    fn overlay_spans(&self, text: &str) -> Vec<Span> {
        let mut over: Vec<Span> = Vec::new();
        for rule in &self.regexes {
            for m in rule.re.find_iter(text) {
                // 実行時エラー(バックトラック上限超過など)は不一致扱い
                let Ok(m) = m else { break };
                if m.start() < m.end() {
                    add_uncovered(&mut over, m.start(), m.end(), rule.hue);
                }
            }
        }
        over.sort_by_key(|s| s.start);
        over
    }

    /// `text`(1 行または長い行のウィンドウ。改行なし)を `scan` から色分けしたとき、
    /// 位置 `at`(`text` 内バイト位置)にある URL を返す。なければ None。
    /// 正規表現キーワード区間は色が URL のときのみ一致(区間の文字列のまま開く)。
    /// そうでなければ通常色分けの URL 区間内なら一致(先頭省略形は補完して開く)
    pub fn url_at(&self, mut scan: Scan, text: &str, at: usize) -> Option<UrlHit> {
        let hit = |start: usize, end: usize, open: String| UrlHit { start, end, open };
        if !self.regexes.is_empty() {
            let over = self.overlay_spans(text);
            if let Some(o) = over.iter().find(|o| o.start <= at && at < o.end) {
                return (o.hue == Hue::Url)
                    .then(|| text.get(o.start..o.end))
                    .flatten()
                    .map(|s| hit(o.start, o.end, s.to_string()));
            }
        }
        if !self.url_on {
            return None;
        }
        let mut spans = Vec::new();
        self.run(&mut scan, text, false, Some(&mut spans));
        let s = spans
            .iter()
            .find(|s| s.hue == Hue::Url && s.start <= at && at < s.end)?;
        let body = text.get(s.start..s.end)?;
        let head = URL_COMPLETIONS
            .iter()
            .find(|(bare, _)| starts_ci(body.as_bytes(), bare))
            .map_or("", |&(_, add)| add);
        Some(hit(s.start, s.end, format!("{head}{body}")))
    }
}

/// `over`(始まりの順の、重ねる区間)を `out[from..]` の区間の上に重ねる
fn apply_overlay(over: Vec<Span>, out: &mut Vec<Span>, from: usize) {
    let base: Vec<Span> = out.drain(from..).collect();
    let mut pieces: Vec<Span> = Vec::with_capacity(base.len() + over.len() * 2);
    for b in base {
        let mut cur = b.start;
        let first = over.partition_point(|o| o.end <= b.start);
        for o in &over[first..] {
            if o.start >= b.end {
                break;
            }
            if o.start > cur {
                pieces.push(Span {
                    start: cur,
                    end: o.start,
                    hue: b.hue,
                });
            }
            cur = cur.max(o.end);
        }
        if cur < b.end {
            pieces.push(Span {
                start: cur,
                end: b.end,
                hue: b.hue,
            });
        }
    }
    pieces.extend(over);
    pieces.sort_by_key(|s| s.start);
    out.extend(pieces);
}

/// 既存の区間 `over` と重複しない部分のみ `start..end` から追加する
fn add_uncovered(over: &mut Vec<Span>, start: usize, end: usize, hue: Hue) {
    let mut covered: Vec<(usize, usize)> = over
        .iter()
        .filter(|s| s.start < end && s.end > start)
        .map(|s| (s.start, s.end))
        .collect();
    covered.sort_unstable();
    let mut cur = start;
    for (s, e) in covered {
        if s > cur {
            over.push(Span {
                start: cur,
                end: s,
                hue,
            });
        }
        cur = cur.max(e);
    }
    if cur < end {
        over.push(Span {
            start: cur,
            end,
            hue,
        });
    }
}

/// `"` の位置 `i` が生文字列(`R"区切り(`)の開始なら (種類, 本文開始位置)
fn raw_start(t: &[u8], i: usize, mode: EolMode) -> Option<(Quote, usize)> {
    if i == 0 || t[i - 1] != b'R' {
        return None;
    }
    let r = i - 1;
    let boundary = |at: usize| at == 0 || !is_word(t[at - 1]);
    // `R` の前に付けられる接頭辞(`L`・`u`・`U`・`u8`)
    let prefixed = r >= 1
        && (matches!(t[r - 1], b'L' | b'u' | b'U') && boundary(r - 1)
            || t[r - 1] == b'8' && r >= 2 && t[r - 2] == b'u' && boundary(r - 2));
    if !(boundary(r) || prefixed) {
        return None;
    }
    let last = (i + 1 + RAW_DELIM_MAX).min(t.len().saturating_sub(1));
    for k in i + 1..=last {
        match t[k] {
            b'(' => {
                let delim = &t[i + 1..k];
                return Some((
                    Quote {
                        ch: b'"',
                        kind: QuoteKind::Raw {
                            hash: fnv(delim),
                            len: delim.len() as u8,
                        },
                    },
                    k + 1,
                ));
            }
            b' ' | b')' | b'\\' | b'\t' | b'"' | b'\n' | b'\r' => return None,
            // NEL・LS・PS(`mode` が `Unicode` のとき)も、区切りに使えない
            _ if is_eol_at(t, k, mode) => return None,
            _ => {}
        }
    }
    None
}
