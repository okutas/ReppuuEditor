//! タグファイルの 1 行解析。
//!
//! 1 行は `名前<TAB>ファイル<TAB>場所` の形式で、後ろに `;"` と TAB 区切りの拡張フィールドを続けられる。
//! 場所は行番号または検索パターン（`/…/`・`?…?`）。検索パターンは定義行のバイト列のコピーであるため TAB・`;"` を含み得る。
//! そのため TAB で分割せず、終了デリミタまで読んでから拡張フィールドに進む。検索パターンはバイト列のまま保持する（文字コード決定が不要）。

use reppuu_encoding::CharCode;

use super::charset::{AnsiDecoder, decode_path, decode_text};
use super::{TAB, TAG_LINE_MAX_BYTES};

/// メタデータ行の接頭辞
const INFO_PREFIX: &[u8] = b"!_";
/// 拡張フィールド開始マーカー
const FIELDS_MARK: &[u8] = b";\"";
/// 種類フィールド名・行番号フィールド名
const FIELD_KIND: &str = "kind:";
const FIELD_LINE: &str = "line:";
/// 備考フィールドを連結する区切り
const REMARK_SEPARATOR: &str = " ";
/// 検索パターンのデリミタ（`/` と `?`）
const DELIMITERS: [u8; 2] = *b"/?";
/// 検索パターン内のエスケープ文字
const BACKSLASH: u8 = b'\\';
/// 検索パターンの行頭・行末アンカー
const ANCHOR_START: u8 = b'^';
const ANCHOR_END: u8 = b'$';
const CARRIAGE_RETURN: u8 = b'\r';

/// 検索パターン。定義ファイルの行（バイト列）と照合する
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinePattern {
    /// `\/`・`\?`・`\\` をアンエスケープしたバイト列（先頭の `^`・末尾の `$` は含まない）
    pub bytes: Vec<u8>,
    /// 先頭が `^`（行頭アンカー）
    pub at_start: bool,
    /// 末尾が `$`（行末アンカー）
    pub at_end: bool,
}

/// タグの場所
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagPlace {
    /// 論理行(1 から)
    Line(usize),
    /// 検索パターン
    Pattern(LinePattern),
}

/// タグファイル 1 行の解析結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagEntry {
    pub name: String,
    /// ファイル欄（記載どおり）
    pub file: String,
    pub place: TagPlace,
    /// 種類（無ければ空）
    pub kind: String,
    /// 行番号。場所が数値ならその行、検索パターンなら `line:` フィールドの行（無ければ `None`）
    pub line: Option<usize>,
    /// 備考（その他のフィールドを記述順に空白 1 つで連結したもの。無ければ空）
    pub remarks: String,
}

/// 名前・ファイル・場所を分割済みで、まだデコードしていない 1 行
#[derive(Clone, Copy, Debug)]
pub struct RawEntry<'a> {
    name: &'a [u8],
    file: &'a [u8],
    /// ファイル欄の後ろ（場所と拡張フィールド）
    rest: &'a [u8],
}

/// 行種別の判定結果
#[derive(Clone, Copy, Debug)]
pub enum TagLine<'a> {
    /// 空行・TAB 不足行・長さ上限超過行
    Skip,
    /// メタデータ行（`!_` で始まる）。`key` は最初の TAB より前、`value` は最初と 2 つ目の TAB の間（無ければ空）
    Info { key: &'a [u8], value: &'a [u8] },
    /// タグの行
    Entry(RawEntry<'a>),
}

/// 名前・拡張フィールド用文字コードと、ファイル欄デコード関数
#[derive(Clone, Copy)]
pub struct EntryReader<'a> {
    pub code: CharCode,
    pub ansi: AnsiDecoder<'a>,
}

impl<'a> TagLine<'a> {
    /// ファイルから切り出した 1 行 `raw`（LF を含まない）を判別する。行末の CR は除去する。
    /// 空行・TAB が 2 つ未満の行・`TAG_LINE_MAX_BYTES` を超える行は `Skip`
    pub fn classify(raw: &'a [u8]) -> TagLine<'a> {
        let line = raw.strip_suffix(&[CARRIAGE_RETURN]).unwrap_or(raw);
        if line.is_empty() || line.len() > TAG_LINE_MAX_BYTES {
            return TagLine::Skip;
        }
        if line.starts_with(INFO_PREFIX) {
            let mut parts = line.splitn(3, |&b| b == TAB);
            let key = parts.next().unwrap_or_default();
            let value = parts.next().unwrap_or_default();
            return TagLine::Info { key, value };
        }
        let mut parts = line.splitn(3, |&b| b == TAB);
        match (parts.next(), parts.next(), parts.next()) {
            (Some(name), Some(file), Some(rest)) => TagLine::Entry(RawEntry { name, file, rest }),
            _ => TagLine::Skip,
        }
    }
}

impl RawEntry<'_> {
    /// 名前のバイト
    pub fn name_bytes(&self) -> &[u8] {
        self.name
    }

    /// 全体を読み込む。場所が解析できない場合は `None`
    pub fn read(&self, reader: &EntryReader<'_>) -> Option<TagEntry> {
        let (place, fields) = parse_place(self.rest)?;
        let mut entry = TagEntry {
            name: decode_text(self.name, reader.code).into_owned(),
            file: decode_path(self.file, reader.ansi),
            line: match &place {
                TagPlace::Line(n) => Some(*n),
                TagPlace::Pattern(_) => None,
            },
            place,
            kind: String::new(),
            remarks: String::new(),
        };
        if !fields.is_empty() {
            apply_fields(&mut entry, &decode_text(fields, reader.code));
        }
        Some(entry)
    }
}

/// `raw` 1 行を解析する（`TagLine::classify` と `RawEntry::read` の組み合わせ）。タグ行でなければ `None`
pub fn parse_tag_entry(raw: &[u8], reader: &EntryReader<'_>) -> Option<TagEntry> {
    match TagLine::classify(raw) {
        TagLine::Entry(e) => e.read(reader),
        _ => None,
    }
}

/// 場所を解析し、場所とそれに続く拡張フィールド（`;"` 以降）のバイト列を返す。解析できなければ `None`
fn parse_place(rest: &[u8]) -> Option<(TagPlace, &[u8])> {
    let first = *rest.first()?;
    if DELIMITERS.contains(&first) {
        let (pattern, after) = parse_pattern(rest)?;
        return Some((TagPlace::Pattern(pattern), fields_after(after)));
    }
    if !first.is_ascii_digit() {
        return None;
    }
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    let number = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
    let mut after = &rest[digits..];
    // 数字の後ろに `;` と検索パターンが続く場合は、行番号を採用する（検索パターンは読み飛ばす）
    if let Some(next) = after.strip_prefix(b";")
        && next.first().is_some_and(|b| DELIMITERS.contains(b))
        && let Some((_, rest_after)) = parse_pattern(next)
    {
        after = rest_after;
    }
    Some((TagPlace::Line(number), fields_after(after)))
}

/// 場所の後ろの `;"` 以降（拡張フィールド）。マーカーが無ければ空
fn fields_after(after: &[u8]) -> &[u8] {
    after.strip_prefix(FIELDS_MARK).unwrap_or_default()
}

/// デリミタで始まる検索パターンを読む。終了デリミタ（`\` の直後の 1 バイトはスキップ）までを読み、後続バイトも返す。
/// 閉じていなければ `None`
fn parse_pattern(s: &[u8]) -> Option<(LinePattern, &[u8])> {
    let delimiter = *s.first()?;
    let mut i = 1;
    while i < s.len() {
        match s[i] {
            BACKSLASH => i += 2,
            b if b == delimiter => return Some((LinePattern::from_written(&s[1..i]), &s[i + 1..])),
            _ => i += 1,
        }
    }
    None
}

impl LinePattern {
    /// デリミタ内のバイト列から構築する。先頭の `^`・末尾の `$` を外し、`\/`・`\?`・`\\` をアンエスケープする
    fn from_written(written: &[u8]) -> LinePattern {
        let at_start = written.first() == Some(&ANCHOR_START);
        let body = &written[usize::from(at_start)..];
        // 末尾の `$` の直前に `\` が奇数個並んでいる場合、エスケープされたリテラルでありアンカーではない
        let at_end = body.last() == Some(&ANCHOR_END)
            && body[..body.len() - 1]
                .iter()
                .rev()
                .take_while(|&&b| b == BACKSLASH)
                .count()
                % 2
                == 0;
        let body = &body[..body.len() - usize::from(at_end)];
        let mut bytes = Vec::with_capacity(body.len());
        let mut iter = body.iter().copied().peekable();
        while let Some(b) = iter.next() {
            if b == BACKSLASH
                && let Some(&next) = iter.peek()
                && (DELIMITERS.contains(&next) || next == BACKSLASH)
            {
                bytes.push(next);
                iter.next();
            } else {
                bytes.push(b);
            }
        }
        LinePattern {
            bytes,
            at_start,
            at_end,
        }
    }
}

/// 拡張フィールド（TAB 区切り文字列）を解析し、種類・行番号・備考を `entry` に格納する
fn apply_fields(entry: &mut TagEntry, fields: &str) {
    let mut kind: Option<&str> = None;
    let mut line: Option<usize> = None;
    let mut remarks: Vec<&str> = Vec::new();
    for field in fields.split(char::from(TAB)).filter(|f| !f.is_empty()) {
        if let Some(v) = field.strip_prefix(FIELD_KIND)
            && kind.is_none()
        {
            kind = Some(v);
        } else if let Some(n) = field.strip_prefix(FIELD_LINE).and_then(|v| v.parse().ok())
            && line.is_none()
        {
            line = Some(n);
        } else if !field.contains(':') && kind.is_none() {
            kind = Some(field);
        } else {
            remarks.push(field);
        }
    }
    entry.kind = kind.unwrap_or_default().to_string();
    entry.remarks = remarks.join(REMARK_SEPARATOR);
    if matches!(entry.place, TagPlace::Pattern(_)) {
        entry.line = line;
    }
}
