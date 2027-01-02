//! コードページ(OS の変換を使う文字コード)。
//!
//! 変換は OS の変換 API(`CodePageApi`)で行い、起動時に 1 回だけ登録する。API が未登録または OS に存在しない番号では、
//! 0x80 以上のバイトをすべて退避する(書き込み時は退避文字を元のバイトに戻し、ASCII 以外の文字は `?` に置換してカウントする)。
//!
//! - 1 文字が 1・2 バイトまでのコードページ: 初回使用時に API から変換テーブルを構築する(1 バイト 256 エントリと
//!   先頭バイト × 後続バイトの組)。ラウンドトリップ可能な組のみテーブルに登録し、
//!   不可・未定義の組は除外する(読み込み時に退避する)。テーブルはコードページごとに 1 度生成してキャッシュする
//! - 1 文字が 3 バイト以上のコードページ: 入力をバッファに蓄積し、最後にまとめて API へ渡す。退避と保存時の文字欠落検査は無効

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::encode::Unmappable;
use crate::escape::{HIGH_PUA_FIRST, HighChar, classify_high, push_escaped};
use crate::runs::{SpecialChar, ascii_run_len, decode_runs, encode_runs};

/// 1 つのコードページの情報。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodePageInfo {
    /// OS が返す名前(番号つき)。
    pub name: String,
    /// 1 文字の最大のバイト数。
    pub max_char_size: u32,
    /// 先頭バイトの範囲(両端を含む。無ければ空)。
    pub lead_ranges: Vec<(u8, u8)>,
}

/// コードページの一覧の 1 項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodePageItem {
    pub number: u16,
    pub name: String,
}

/// UTF-16 からバイト列への変換の結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodePageBytes {
    pub bytes: Vec<u8>,
    /// 表せない文字を、OS の既定の文字に置き換えたか。
    pub used_default: bool,
}

/// コードページ変換を行う OS API トレイト。
pub trait CodePageApi: Send + Sync {
    /// 使えるコードページの一覧(番号の小さい順)。
    fn list(&self) -> Vec<CodePageItem>;

    /// 1 つのコードページの情報。OS に無い番号は `None`。
    fn info(&self, number: u16) -> Option<CodePageInfo>;

    /// バイト列を UTF-16 に変換する。`strict` が true なら不正な並びをエラー(`None`)にする。
    /// false の場合、不正な並びの扱いは OS に委ねる。
    fn bytes_to_utf16(&self, number: u16, bytes: &[u8], strict: bool) -> Option<Vec<u16>>;

    /// UTF-16 をバイト列に変換する。表現できない文字は OS の既定文字に置換し、置換発生の有無も返す。
    fn utf16_to_bytes(&self, number: u16, units: &[u16]) -> Option<CodePageBytes>;

    /// OS 既定の ANSI コードページ番号(不明時は `None`)。
    fn ansi_code_page(&self) -> Option<u16> {
        None
    }

    /// OS の OEM コードページ番号(不明時は `None`)。
    fn oem_code_page(&self) -> Option<u16> {
        None
    }
}

/// 登録済みの API と生成した変換テーブルのキャッシュ。
struct Registry {
    api: Arc<dyn CodePageApi>,
    entries: Mutex<HashMap<u16, Arc<CpEntry>>>,
}

impl Registry {
    fn new(api: Arc<dyn CodePageApi>) -> Registry {
        Registry {
            api,
            entries: Mutex::new(HashMap::new()),
        }
    }
}

/// プロセス全体で共有する登録情報。
static GLOBAL: OnceLock<Arc<Registry>> = OnceLock::new();

/// コードページ変換 API を登録する(プロセスで 1 つ、起動時に 1 回のみ)。登録できたら true、
/// 登録済みなら false。
pub fn register_code_page_api(api: Arc<dyn CodePageApi>) -> bool {
    GLOBAL.set(Arc::new(Registry::new(api))).is_ok()
}

/// 登録済みのレジストリを取得する。
fn registry() -> Option<Arc<Registry>> {
    GLOBAL.get().cloned()
}

/// コードページの一覧を返す(API 未登録時は空)。
pub fn code_page_list() -> Vec<CodePageItem> {
    registry().map(|r| r.api.list()).unwrap_or_default()
}

/// コードページの情報を返す(API 未登録または OS に存在しない番号は `None`)。
pub fn code_page_info(number: u16) -> Option<CodePageInfo> {
    registry()?.api.info(number)
}

/// OS 既定の ANSI コードページ番号を返す(API 未登録または不明時は `None`)。
pub fn system_ansi_code_page() -> Option<u16> {
    registry()?.api.ansi_code_page()
}

/// OS の OEM コードページ番号を返す(API 未登録または不明時は `None`)。
pub fn system_oem_code_page() -> Option<u16> {
    registry()?.api.oem_code_page()
}

/// OS が返すコードページ名を返す(API 未登録または OS に存在しない番号は `None`)。
pub(crate) fn code_page_name(number: u16) -> Option<String> {
    code_page_info(number).map(|i| i.name)
}

/// API が登録されており、OS に指定番号が存在するか。
pub fn code_page_exists(number: u16) -> bool {
    code_page_info(number).is_some_and(|i| i.max_char_size > 0)
}

/// 退避および文字欠落検査が無効(1 文字が 3 バイト以上)なコードページか。
pub(crate) fn is_unchecked(number: u16) -> bool {
    code_page_info(number).is_some_and(|i| i.max_char_size > MAX_TABLE_CHAR_SIZE)
}

/// テーブル変換に対応する 1 文字の最大バイト数。
const MAX_TABLE_CHAR_SIZE: u32 = 2;

/// コードページごとの変換エントリ。
pub(crate) enum CpEntry {
    /// API が未登録または OS に存在しない番号。
    Missing,
    Table(Box<CpTable>),
    /// 入力全体をバッファに蓄積して OS 変換 API に渡す方式。
    Whole {
        api: Arc<dyn CodePageApi>,
    },
}

/// 指定コードページの変換エントリを取得する(初回生成後はキャッシュを再利用)。
pub(crate) fn resolve(number: u16) -> Arc<CpEntry> {
    let Some(reg) = registry() else {
        return missing();
    };
    let mut entries = reg.entries.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = entries.get(&number) {
        return Arc::clone(entry);
    }
    let entry = Arc::new(build_entry(&reg.api, number));
    entries.insert(number, Arc::clone(&entry));
    entry
}

fn missing() -> Arc<CpEntry> {
    static MISSING: OnceLock<Arc<CpEntry>> = OnceLock::new();
    Arc::clone(MISSING.get_or_init(|| Arc::new(CpEntry::Missing)))
}

fn build_entry(api: &Arc<dyn CodePageApi>, number: u16) -> CpEntry {
    let Some(info) = api.info(number) else {
        return CpEntry::Missing;
    };
    match info.max_char_size {
        0 => CpEntry::Missing,
        1..=MAX_TABLE_CHAR_SIZE => {
            CpEntry::Table(Box::new(build_table(api.as_ref(), number, &info)))
        }
        _ => CpEntry::Whole {
            api: Arc::clone(api),
        },
    }
}

// ---------------------------------------------------------------------------
// 変換テーブル
// ---------------------------------------------------------------------------

/// テーブルの未定義センチネル(有効な Unicode スカラー値より大きく、`char::from_u32` で `None` になる)。
const NONE: u32 = u32::MAX;
/// 非先頭バイトのセンチネル。
const NO_ROW: u16 = u16::MAX;
/// エンコード表の値におけるバイト長ビットシフト量。値は `(バイト長 << 16) | バイト列` で、0 は表現不可。
const LEN_SHIFT: u32 = 16;
/// 1 つの先頭バイトに対する後続バイトのエントリ数。
const TRAIL_COUNT: usize = 256;
/// BMP の文字の数。
const BMP_COUNT: usize = 0x1_0000;
/// 表現不可文字の代替バイト既定値(`?`)。
const QUESTION: u8 = b'?';

pub(crate) struct CpTable {
    /// 1 バイト → 文字(`NONE` は未定義)。先頭バイトは常に `NONE`
    single: [u32; 256],
    /// 先頭バイト → `pairs` の行インデックス(非先頭バイトは `NO_ROW`)
    lead_row: [u16; 256],
    /// 行 × 後続バイト(256 個)→ 文字(`NONE` は未定義)
    pairs: Vec<u32>,
    /// 0x00〜0x7F が ASCII と恒等写像か(true ならテーブルを引かず高速コピー可能)
    ascii_identity: bool,
    /// BMP 文字 → バイト列(0 は表現不可)
    enc_bmp: Vec<u32>,
    /// BMP 外の文字 → バイト列(コードポイント昇順)
    enc_astral: Vec<(u32, u32)>,
    /// 表現不可文字の代替バイト
    question: u8,
}

impl CpTable {
    #[inline]
    fn single(&self, b: u8) -> Option<char> {
        char::from_u32(self.single[b as usize])
    }

    #[inline]
    fn lead_row(&self, b: u8) -> Option<usize> {
        let row = self.lead_row[b as usize];
        (row != NO_ROW).then_some(row as usize)
    }

    #[inline]
    fn pair(&self, row: usize, trail: u8) -> Option<char> {
        char::from_u32(self.pairs[row * TRAIL_COUNT + trail as usize])
    }

    /// エンコード表を引く(0 は表現不可)。
    #[inline]
    fn lookup(&self, c: char) -> u32 {
        let v = c as u32;
        if (v as usize) < BMP_COUNT {
            self.enc_bmp[v as usize]
        } else {
            self.enc_astral
                .binary_search_by_key(&v, |&(k, _)| k)
                .map_or(0, |i| self.enc_astral[i].1)
        }
    }

    /// `lookup` で得た符号を出力する。
    #[inline]
    fn push_code(out: &mut Vec<u8>, code: u32) {
        if code >> LEN_SHIFT == 1 {
            out.push(code as u8);
        } else {
            out.push((code >> 8) as u8);
            out.push(code as u8);
        }
    }

    fn add_encoding(&mut self, c: char, code: u32) {
        let v = c as u32;
        if (v as usize) < BMP_COUNT {
            self.enc_bmp[v as usize] = code;
        } else {
            self.enc_astral.push((v, code));
        }
    }
}

/// UTF-16 列が単一の文字を表せばそれを返す。U+FFFD および U+100000 以上(退避領域と重複)は除外する。
/// 複数コードユニットはサロゲートペア 1 組のみ採用する。
fn one_char(units: &[u16]) -> Option<char> {
    let mut it = char::decode_utf16(units.iter().copied());
    let c = it.next()?.ok()?;
    if it.next().is_some() || c == char::REPLACEMENT_CHARACTER || c as u32 >= HIGH_PUA_FIRST {
        return None;
    }
    Some(c)
}

/// `bytes` を厳密モードでデコードし、単一文字になる場合にそれを返す。
fn decode_strict(api: &dyn CodePageApi, number: u16, bytes: &[u8]) -> Option<char> {
    one_char(&api.bytes_to_utf16(number, bytes, true)?)
}

/// `c` の再エンコード結果が `bytes` と一致するか(既定文字置換は不一致扱い)。
fn round_trips(api: &dyn CodePageApi, number: u16, c: char, bytes: &[u8]) -> bool {
    let mut buf = [0u16; 2];
    let units = c.encode_utf16(&mut buf);
    matches!(
        api.utf16_to_bytes(number, units),
        Some(r) if !r.used_default && r.bytes == bytes
    )
}

fn build_table(api: &dyn CodePageApi, number: u16, info: &CodePageInfo) -> CpTable {
    let mut t = CpTable {
        single: [NONE; 256],
        lead_row: [NO_ROW; 256],
        pairs: Vec::new(),
        ascii_identity: false,
        enc_bmp: vec![0; BMP_COUNT],
        enc_astral: Vec::new(),
        question: QUESTION,
    };
    let mut is_lead = [false; 256];
    if info.max_char_size >= 2 {
        for &(first, last) in &info.lead_ranges {
            if first == 0 && last == 0 {
                continue;
            }
            for b in first..=last {
                is_lead[b as usize] = true;
            }
        }
    }
    for b in 0..=u8::MAX {
        if is_lead[b as usize] {
            continue;
        }
        if let Some(c) = decode_strict(api, number, &[b])
            && round_trips(api, number, c, &[b])
        {
            t.single[b as usize] = c as u32;
            t.add_encoding(c, (1 << LEN_SHIFT) | u32::from(b));
        }
    }
    let mut rows = 0usize;
    for lead in 0..=u8::MAX {
        if !is_lead[lead as usize] {
            continue;
        }
        let row = rows;
        rows += 1;
        t.lead_row[lead as usize] = row as u16;
        t.pairs.resize(rows * TRAIL_COUNT, NONE);
        for trail in 0..=u8::MAX {
            let bytes = [lead, trail];
            if let Some(c) = decode_strict(api, number, &bytes)
                && round_trips(api, number, c, &bytes)
            {
                t.pairs[row * TRAIL_COUNT + trail as usize] = c as u32;
                t.add_encoding(c, (2 << LEN_SHIFT) | u32::from(u16::from_be_bytes(bytes)));
            }
        }
    }
    t.ascii_identity = (0..0x80u8).all(|b| t.single[b as usize] == u32::from(b));
    t.enc_astral.sort_unstable();
    let q = t.lookup('?');
    if q >> LEN_SHIFT == 1 {
        t.question = q as u8;
    }
    t
}

// ---------------------------------------------------------------------------
// デコード
// ---------------------------------------------------------------------------

/// テーブルを用いてデコードし、消費バイト数を返す(最終チャンク以外では末尾の先頭バイトを持ち越す)。
pub(crate) fn decode_table(t: &CpTable, input: &[u8], last: bool, out: &mut String) -> usize {
    decode_runs(input, t.ascii_identity, out, |input, i, out| {
        let b = input[i];
        let Some(row) = t.lead_row(b) else {
            match t.single(b) {
                Some(c) => out.push(c),
                None => push_escaped(out, &input[i..=i]),
            }
            return 1;
        };
        if i + 1 >= input.len() {
            if last {
                push_escaped(out, &input[i..=i]);
                return 1;
            }
            return 0;
        }
        if let Some(c) = t.pair(row, input[i + 1]) {
            out.push(c);
            2
        } else {
            // 未登録のペアは先頭バイトのみ退避し、後続バイトは再処理する
            push_escaped(out, &input[i..=i]);
            1
        }
    })
}

/// テーブルを持たないコードページのデコード(ASCII 以外はすべて退避する)。
pub(crate) fn decode_missing(input: &[u8], out: &mut String) -> usize {
    decode_runs(input, true, out, |input, i, out| {
        push_escaped(out, &input[i..=i]);
        1
    })
}

/// 蓄積したバイト列を OS API でデコードして追記し、バッファを空にする。変換失敗時は退避して追記する。
pub(crate) fn finish_whole_decode(
    api: &dyn CodePageApi,
    number: u16,
    held: &mut Vec<u8>,
    out: &mut String,
) {
    if held.is_empty() {
        return;
    }
    match api.bytes_to_utf16(number, held, false) {
        Some(units) => out.extend(char::decode_utf16(units).map(|r| match r {
            Ok(c) if (c as u32) < HIGH_PUA_FIRST => c,
            _ => char::REPLACEMENT_CHARACTER,
        })),
        None => push_escaped(out, held),
    }
    held.clear();
}

// ---------------------------------------------------------------------------
// エンコード
// ---------------------------------------------------------------------------

/// テーブルを用いてエンコードする。表現不可文字は代替バイト `?` に置換してカウントする。
pub(crate) fn encode_table(t: &CpTable, input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    encode_runs(
        input,
        t.ascii_identity,
        t.question,
        SpecialChar::Original,
        out,
        rep,
        |c, out| match t.lookup(c) {
            0 => false,
            code => {
                CpTable::push_code(out, code);
                true
            }
        },
    );
}

/// テーブルを持たないコードページのエンコード(ASCII と退避バイト以外は `?` に置換してカウントする)。
pub(crate) fn encode_missing(input: &str, out: &mut Vec<u8>, rep: &mut Unmappable) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let run = ascii_run_len(&bytes[i..]);
        out.extend_from_slice(&bytes[i..i + run]);
        i += run;
        if i >= bytes.len() {
            break;
        }
        let Some(c) = input[i..].chars().next() else {
            break;
        };
        let off = i;
        i += c.len_utf8();
        if let Some(HighChar::Escaped(b)) = (c as u32 >= HIGH_PUA_FIRST).then(|| classify_high(c)) {
            out.push(b);
        } else {
            out.push(QUESTION);
            rep.note(off, c);
        }
    }
}

/// 一括変換コードページ向けに文字列を UTF-16 で蓄積する。退避文字など変換不可なものは `?` に置換する。
pub(crate) fn hold_whole_encode(input: &str, units: &mut Vec<u16>) {
    let mut buf = [0u16; 2];
    for mut c in input.chars() {
        if c as u32 >= HIGH_PUA_FIRST {
            c = match classify_high(c) {
                HighChar::Special { original, .. } => original,
                _ => '?',
            };
        }
        units.extend_from_slice(c.encode_utf16(&mut buf));
    }
}

/// 蓄積した UTF-16 を OS API でバイト列に変換して追記し、バッファを空にする。既定文字置換が発生した場合
/// または変換失敗時は `count` を 1 として返す。
pub(crate) fn finish_whole_encode(
    api: &dyn CodePageApi,
    number: u16,
    units: &mut Vec<u16>,
    out: &mut Vec<u8>,
) -> Unmappable {
    let mut rep = Unmappable::default();
    if units.is_empty() {
        return rep;
    }
    match api.utf16_to_bytes(number, units) {
        Some(r) => {
            out.extend_from_slice(&r.bytes);
            rep.count = u64::from(r.used_default);
        }
        None => rep.count = 1,
    }
    units.clear();
    rep
}

// ---------------------------------------------------------------------------
// エンコード可否の検査
// ---------------------------------------------------------------------------

/// `c` が表現可能か。退避文字やラウンドトリップしない SJIS 符号は本来の文字で判定する。
pub(crate) fn can_encode(entry: &CpEntry, c: char) -> bool {
    let v = c as u32;
    match entry {
        CpEntry::Whole { .. } => true,
        CpEntry::Missing => {
            v < 0x80 || (v >= HIGH_PUA_FIRST && matches!(classify_high(c), HighChar::Escaped(_)))
        }
        CpEntry::Table(t) => {
            if v < 0x80 && t.ascii_identity {
                return true;
            }
            let mut c = c;
            if v >= HIGH_PUA_FIRST {
                match classify_high(c) {
                    HighChar::Escaped(_) => return true,
                    HighChar::Special { original, .. } => c = original,
                    HighChar::Other => return false,
                }
            }
            t.lookup(c) != 0
        }
    }
}

/// `text` 内の表現不可文字の個数と先頭位置を返す(一括変換コードページでは常に 0)。
pub(crate) fn scan_unmappable(entry: &CpEntry, text: &str) -> Unmappable {
    let mut rep = Unmappable::default();
    let skip_ascii = match entry {
        CpEntry::Whole { .. } => return rep,
        CpEntry::Missing => true,
        CpEntry::Table(t) => t.ascii_identity,
    };
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if skip_ascii {
            i += ascii_run_len(&bytes[i..]);
            if i >= bytes.len() {
                break;
            }
        }
        let Some(c) = text[i..].chars().next() else {
            break;
        };
        if !can_encode(entry, c) {
            rep.note(i, c);
        }
        i += c.len_utf8();
    }
    rep
}
