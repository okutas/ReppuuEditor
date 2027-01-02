//! 文字コードの自動判定。
//!
//! ファイルの先頭 32KB だけを見て、次の順に決める。決まらなければ既定の文字コードにする。
//!
//! 1. 空のファイル
//! 2. BOM(UTF-8・UTF-16・UTF-7)
//! 3. ファイル内の宣言(XML の `encoding`、HTML の `meta` の `charset`、先頭 2 行の `coding`)
//! 4. BOM なしの UTF-16(0x00 バイトの偏りでエンディアンを推定し、妥当性を確認)
//! 5. UTF-8・CESU-8・JIS・SJIS・EUC-JP のうち、内容をその文字コードとして正しくデコードできるもの。
//!    0x80 以上のバイトがない場合は BOM なし UTF-7 として妥当か
//!
//! 内容の検証は `encoding_rs` のデコーダーで行う(置換なしデコード)。
//! Latin1 とコードページ(宣言がないもの)は、内容からは選ばない。

use encoding_rs::{EUC_JP, Encoding, ISO_2022_JP, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE};

use crate::cesu8::{self, FOUR_BYTE_LEAD};
use crate::code::{CharCode, parse_code_page_number, strip_prefix_ignore_case};
use crate::codepage;
use crate::utf7;

/// 自動判定で読み取る先頭バイト数(32KB)。
pub const DETECT_LEN: usize = 32 * 1024;

/// BOM なし UTF-16 と推定する 0x00 バイトの偏り閾値。多い側が 1 個以上かつ少ない側のこの倍数以上であること
/// (UTF-16 の英数字では片側バイトが 0x00 になるが、他の文字コードの文章では通常ほぼ現れない)。
const UTF16_BIAS: usize = 4;

/// 不正箇所が 0x80 以上のバイト数の 1/N 以下であれば、少量の破損混入として許容する閾値。
const BROKEN_TOLERANCE: usize = 100;

/// デコーダー出力バッファ長(UTF-16 コードユニット単位)。
const READ_CHUNK: usize = 1024;

/// 名前で直接判定する宣言ラベル。
const LABEL_UTF7: &str = "utf-7";
const LABEL_CESU8: &str = "cesu-8";
const LABELS_LATIN1: [&str; 3] = ["iso-8859-1", "windows-1252", "latin1"];

/// コードページ番号を表すラベル接頭辞(`windows-1251`・`x-cp1251`・`cp1251`)。長い方を優先して照合する。
const CODE_PAGE_LABEL_PREFIXES: [&str; 3] = ["windows-", "x-cp", "cp"];

/// 判定の結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detection {
    pub code: CharCode,
    /// 先頭に BOM があったか(BOM が見つかって決まった場合だけ true)。
    pub bom: bool,
}

/// 先頭 `DETECT_LEN` バイトから文字コードを判定する。決まらなければ UTF-8。
pub fn detect(head: &[u8]) -> Detection {
    detect_with_default(head, CharCode::DEFAULT)
}

/// 判定不能時の既定文字コードを指定する版。
pub fn detect_with_default(head: &[u8], default: CharCode) -> Detection {
    detect_with_options(head, default, false)
}

/// 判定不能時の既定文字コードと CESU-8 優先フラグを指定する版。優先時は、
/// UTF-8 としても CESU-8 としても正しいファイル(U+10000 以上の文字が無いもの)を CESU-8 とする。
pub fn detect_with_options(head: &[u8], default: CharCode, prefer_cesu8: bool) -> Detection {
    let d = &head[..head.len().min(DETECT_LEN)];
    let plain = |code| Detection { code, bom: false };
    if d.is_empty() {
        return plain(default);
    }
    if let Some(found) = bom_of(d) {
        return found;
    }
    if let Some(code) = declared_code(d) {
        return plain(code);
    }
    if let Some(code) = bomless_utf16(d) {
        return plain(code);
    }
    // 上限まで読み込んだ場合、後続データが存在する可能性がある
    let maybe_cut = head.len() >= DETECT_LEN;
    plain(code_by_content(d, prefer_cesu8, maybe_cut).unwrap_or(default))
}

// ---------------------------------------------------------------------------
// BOM
// ---------------------------------------------------------------------------

fn bom_of(d: &[u8]) -> Option<Detection> {
    [CharCode::Utf8, CharCode::Utf16Le, CharCode::Utf16Be]
        .into_iter()
        .find(|code| d.starts_with(code.bom_bytes()))
        .or_else(|| utf7::has_bom(d).then_some(CharCode::Utf7))
        .map(|code| Detection { code, bom: true })
}

// ---------------------------------------------------------------------------
// ファイルの中の宣言
// ---------------------------------------------------------------------------

/// 宣言が見つかり、烈風が扱う文字コードならそれを返す。XML、HTML、`coding` の順に探し、
/// 最初に見つかった名前を使う。扱わない文字コード(UTF-16 を含む)の宣言は、無いものとする。
fn declared_code(d: &[u8]) -> Option<CharCode> {
    let name = xml_encoding_name(d)
        .or_else(|| meta_charset_name(d))
        .or_else(|| coding_comment_name(d))?;
    code_of_label(name)
}

/// ラベル名から対応する文字コードを求める。
/// 直接判定(Latin1・CESU-8・UTF-7)、Web 標準ラベル(WHATWG Encoding)、コードページ番号の順に調べる。
/// UTF-16 の宣言は、ASCII 互換で読めている時点で実体が UTF-16 ではないため無視する。
fn code_of_label(name: &[u8]) -> Option<CharCode> {
    if let Some(code) = named_code(name) {
        return Some(code);
    }
    if let Some(encoding) = Encoding::for_label(name) {
        return if encoding == SHIFT_JIS {
            Some(CharCode::Sjis)
        } else if encoding == EUC_JP {
            Some(CharCode::EucJp)
        } else if encoding == ISO_2022_JP {
            Some(CharCode::Jis)
        } else if encoding == UTF_8 {
            Some(CharCode::Utf8)
        } else {
            code_page_label(name)
        };
    }
    code_page_label(name)
}

/// 名前で直接見分ける宣言(別名の表には頼らない)。
fn named_code(name: &[u8]) -> Option<CharCode> {
    let is = |label: &str| name.eq_ignore_ascii_case(label.as_bytes());
    if is(LABEL_UTF7) {
        Some(CharCode::Utf7)
    } else if is(LABEL_CESU8) {
        Some(CharCode::Cesu8)
    } else if LABELS_LATIN1.iter().any(|label| is(label)) {
        Some(CharCode::Latin1)
    } else {
        None
    }
}

/// `windows-NNNN`・`cpNNNN`・`x-cpNNNN` 形式のコードページを解決する。API が登録済みかつ OS に存在する番号のみ採用する。
/// UTF-16 を指す番号は、他の UTF-16 宣言と同様に無視する。
fn code_page_label(name: &[u8]) -> Option<CharCode> {
    let name = std::str::from_utf8(name).ok()?;
    let digits = CODE_PAGE_LABEL_PREFIXES
        .iter()
        .find_map(|prefix| strip_prefix_ignore_case(name, prefix))?;
    let number = parse_code_page_number(digits)?;
    if !codepage::code_page_exists(number) {
        return None;
    }
    match CharCode::from_code_page(number) {
        CharCode::Utf16Le | CharCode::Utf16Be => None,
        code => Some(code),
    }
}

fn is_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_blank(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&b| is_blank(b)).count();
    &s[n..]
}

/// 宣言の名前に使う文字。
fn is_label_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')
}

/// 先頭から、名前に使う文字の並び。
fn take_label(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&b| is_label_char(b)).count();
    &s[..n]
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn find_ignore_case(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// XML の宣言。先頭(空白を除く)が `<?xml` のとき、`?>` までの中の `encoding = "名前"` の名前。
fn xml_encoding_name(d: &[u8]) -> Option<&[u8]> {
    let d = skip_blank(d);
    if !d.starts_with(b"<?xml") {
        return None;
    }
    let decl = &d[..find(d, b"?>").unwrap_or(d.len())];
    let key = b"encoding";
    let after_key = &decl[find(decl, key)? + key.len()..];
    let after_eq = skip_blank(skip_blank(after_key).strip_prefix(b"=")?);
    let quote = *after_eq.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let body = &after_eq[1..];
    let close = body.iter().position(|&b| b == quote)?;
    Some(&body[..close])
}

/// HTML の `meta`。`<meta` から `>` までの中の `charset = 名前`(引用符は有っても無くてもよい)の名前。
/// `charset="..."` も `content="text/html; charset=..."` も同じ読み方で扱う。
fn meta_charset_name(d: &[u8]) -> Option<&[u8]> {
    let open = b"<meta";
    let mut from = 0;
    while let Some(p) = find_ignore_case(&d[from..], open) {
        let tag_start = from + p + open.len();
        let tag_end = d[tag_start..]
            .iter()
            .position(|&b| b == b'>')
            .map_or(d.len(), |e| tag_start + e);
        if let Some(name) = charset_value(&d[tag_start..tag_end]) {
            return Some(name);
        }
        from = tag_start;
    }
    None
}

/// タグの中の `charset`、`=`、(引用符)、名前。
fn charset_value(tag: &[u8]) -> Option<&[u8]> {
    let key = b"charset";
    let after_key = &tag[find_ignore_case(tag, key)? + key.len()..];
    let after_eq = skip_blank(skip_blank(after_key).strip_prefix(b"=")?);
    let value = match after_eq.first() {
        Some(b'"' | b'\'') => &after_eq[1..],
        _ => after_eq,
    };
    let name = take_label(value);
    (!name.is_empty()).then_some(name)
}

/// 先頭 2 行の `coding:`・`coding=`(Python・Emacs の書き方)。行頭(空白を除く)が `#` の行か、
/// `-*-` を含む行だけを見る。
fn coding_comment_name(d: &[u8]) -> Option<&[u8]> {
    let mut rest = d;
    for _ in 0..2 {
        let (line, next) = split_first_line(rest);
        rest = next;
        let is_comment = skip_blank(line).starts_with(b"#") || find(line, b"-*-").is_some();
        if !is_comment {
            continue;
        }
        for key in [b"coding:".as_slice(), b"coding=".as_slice()] {
            if let Some(p) = find(line, key) {
                let name = take_label(skip_blank_in_line(&line[p + key.len()..]));
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// 行の中の空白(スペースとタブ)を飛ばす。
fn skip_blank_in_line(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&b| b == b' ' || b == b'\t').count();
    &s[n..]
}

/// 最初の 1 行(改行を含まない)と、その後ろ。改行は LF・CRLF・CR のどれでもよい。
fn split_first_line(s: &[u8]) -> (&[u8], &[u8]) {
    match s.iter().position(|&b| b == b'\n' || b == b'\r') {
        None => (s, &[]),
        Some(i) => {
            let skip = if s[i] == b'\r' && s.get(i + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            (&s[..i], &s[i + skip..])
        }
    }
}

// ---------------------------------------------------------------------------
// BOM の無い UTF-16
// ---------------------------------------------------------------------------

/// 2 バイトずつ見て、0x00 のバイトが偶数番目(0 から数える)にある数と奇数番目にある数を比べる。
/// 奇数番目に偏っていればリトルエンディアン、偶数番目に偏っていればビッグエンディアンの候補にして、
/// その向きで(対になっていないサロゲートが無く)読めれば、それに決める。
fn bomless_utf16(d: &[u8]) -> Option<CharCode> {
    let (mut even, mut odd) = (0usize, 0usize);
    for pair in d.as_chunks::<2>().0 {
        even += usize::from(pair[0] == 0);
        odd += usize::from(pair[1] == 0);
    }
    let (code, encoding) = if odd >= 1 && odd >= even * UTF16_BIAS {
        (CharCode::Utf16Le, UTF_16LE)
    } else if even >= 1 && even >= odd * UTF16_BIAS {
        (CharCode::Utf16Be, UTF_16BE)
    } else {
        return None;
    };
    (read_as(encoding, d).malformed == 0).then_some(code)
}

// ---------------------------------------------------------------------------
// 中身から決める
// ---------------------------------------------------------------------------

/// ある文字コードとして読んだ結果。
struct Reading {
    /// 不正シーケンスの箇所数(検出後も読み続けて集計する)。
    malformed: usize,
    /// 読めた字のうち、ASCII でない字の数。
    wide: usize,
    /// そのうち、日本語の文章に多い字(ひらがな・カタカナ・漢字・全角の記号と英数字)の数。
    japanese: usize,
}

impl Reading {
    /// 正しく読めない所が無く、ASCII でない字が 1 つ以上ある。
    fn is_clean(&self) -> bool {
        self.malformed == 0 && self.wide >= 1
    }

    /// `self` の方が `other` より日本語頻出文字の比率が高いか(除算を避け乗算で比較)。
    fn more_japanese_than(&self, other: &Reading) -> bool {
        self.japanese * other.wide > other.japanese * self.wide
    }
}

/// 日本語文章で頻出する文字か。U+3000〜U+30FF は全角記号・ひらがな・カタカナ。
/// 誤った文字コードでデコードすると半角カナや希少文字が増えるため、比較判定の手がかりに使う。
fn is_japanese_unit(u: u16) -> bool {
    matches!(u, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF01..=0xFF5E)
}

/// `d` を `encoding` で置換なしデコードする。バッファ境界で途切れた末尾の 1 文字は不正箇所に数えない(非終端扱い)。
fn read_as(encoding: &'static Encoding, d: &[u8]) -> Reading {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut out = [0u16; READ_CHUNK];
    let mut reading = Reading {
        malformed: 0,
        wide: 0,
        japanese: 0,
    };
    let mut rest = d;
    loop {
        let (result, read, written) =
            decoder.decode_to_utf16_without_replacement(rest, &mut out, false);
        for &u in &out[..written] {
            // 下位サロゲートは、上位サロゲートと合わせて 1 字なので数えない
            if u >= 0x80 && !(0xDC00..=0xDFFF).contains(&u) {
                reading.wide += 1;
                reading.japanese += usize::from(is_japanese_unit(u));
            }
        }
        rest = &rest[read..];
        match result {
            encoding_rs::DecoderResult::InputEmpty => break,
            encoding_rs::DecoderResult::OutputFull => {}
            encoding_rs::DecoderResult::Malformed(..) => reading.malformed += 1,
        }
        if read == 0 && written == 0 {
            break;
        }
    }
    reading
}

/// UTF-8・CESU-8・JIS・SJIS・EUC-JP(0x80 以上のバイトが無ければ UTF-7)のどれとして読めるかで決める。
/// 決まらなければ None。
fn code_by_content(d: &[u8], prefer_cesu8: bool, maybe_cut: bool) -> Option<CharCode> {
    let high_bytes = d.iter().filter(|&&b| b >= 0x80).count();
    let has_escape = d.contains(&0x1B);
    // ASCII だけ(JIS の切り替えも無い)なら、どの文字コードとも言えない。
    // ただし、`+` で始まる Base64 の並びが読めるなら、BOM の無い UTF-7
    if high_bytes == 0 && !has_escape {
        return utf7::looks_like_utf7(d, maybe_cut).then_some(CharCode::Utf7);
    }
    let utf8 = read_as(UTF_8, d);
    let sjis = read_as(SHIFT_JIS, d);
    let euc = read_as(EUC_JP, d);
    // JIS は 7 ビットで書かれ、ESC で文字集合を切り替えるので、ESC があり 0x80 以上のバイトが無いときだけ候補にする
    let jis = (has_escape && high_bytes == 0).then(|| read_as(ISO_2022_JP, d));

    // 日本語の文章が偶然に UTF-8 として正しく読めることはまず無いので、UTF-8 を先に確かめる
    if utf8.is_clean() {
        // 優先する指定のときは、4 バイトの並びが無い(CESU-8 としても正しい)ものを CESU-8 とする
        let also_cesu8 = !d.iter().any(|&b| b >= FOUR_BYTE_LEAD);
        return Some(if prefer_cesu8 && also_cesu8 {
            CharCode::Cesu8
        } else {
            CharCode::Utf8
        });
    }
    // UTF-8 として正しくないが、サロゲートの対が 6 バイトで書かれた CESU-8 として正しい
    if high_bytes > 0 {
        let cesu8 = cesu8::scan(d);
        if cesu8.valid && cesu8.pairs > 0 {
            return Some(CharCode::Cesu8);
        }
    }
    if jis.as_ref().is_some_and(Reading::is_clean) {
        return Some(CharCode::Jis);
    }
    match (sjis.is_clean(), euc.is_clean()) {
        (true, false) => return Some(CharCode::Sjis),
        (false, true) => return Some(CharCode::EucJp),
        (true, true) => {
            return Some(best_by_japanese(&[
                (CharCode::Sjis, &sjis),
                (CharCode::EucJp, &euc),
            ]));
        }
        (false, false) => {}
    }

    // 完全に妥当な候補がない場合、少量の破損を含むファイルとして不正箇所が最小の候補を選ぶ
    // (破損箇所は読み込み時に退避して保持する)
    let candidates: Vec<(CharCode, &Reading)> = [
        (CharCode::Utf8, &utf8),
        (CharCode::Sjis, &sjis),
        (CharCode::EucJp, &euc),
    ]
    .into_iter()
    .filter(|(_, r)| r.wide >= 1)
    .collect();
    let fewest = candidates.iter().map(|(_, r)| r.malformed).min()?;
    if fewest * BROKEN_TOLERANCE > high_bytes {
        return None;
    }
    let tied: Vec<(CharCode, &Reading)> = candidates
        .into_iter()
        .filter(|(_, r)| r.malformed == fewest)
        .collect();
    Some(best_by_japanese(&tied))
}

/// 日本語頻出文字の比率が最も高い候補を返す。同率なら配列の先頭側を優先する。
fn best_by_japanese(candidates: &[(CharCode, &Reading)]) -> CharCode {
    let mut best = candidates[0];
    for &(code, reading) in &candidates[1..] {
        if reading.more_japanese_than(best.1) {
            best = (code, reading);
        }
    }
    best.0
}
