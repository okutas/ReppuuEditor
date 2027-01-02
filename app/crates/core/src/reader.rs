//! 読み込み: 64KB ずつ読み、`encoding` crate でデコードして、UTF-8 のチャンクにする。
//! ファイル全体を一度に読む作業用のバッファは作らない(作業用は 64KB の読み込み用と、デコード結果の端数だけ)。
//! デコードした文字列でも、チャンクは CR と LF の間で分けない(CR で終わったら、次へ持ち越す)。

use std::io::Read;

use reppuu_encoding::{
    CharCode, DETECT_LEN, Decoder, decode_mime_header_block, detect_with_options,
};
use reppuu_lang::{Id, tr};
use reppuu_platform::DiskStamp;

use crate::chunk::{CHUNK_TARGET, Chunk, safe_split_at};
use crate::eol::EolMode;

/// 文字コードの指定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// 先頭 32KB から自動判定する
    Auto,
    /// 判定せずに、この文字コードで読む
    Code(CharCode),
}

/// 読み込みの結果のまとめ
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadSummary {
    /// BOM があって外したか。本文には入れない
    pub bom: bool,
    /// 読んだ本文(デコード後の UTF-8)のバイト数
    pub bytes: u64,
    /// CRLF の数
    pub crlf: u64,
    /// CR の付かない LF の数
    pub lf: u64,
    /// LF の付かない CR の数
    pub cr: u64,
    /// NEL(U+0085)の数。改行の数え方が `Unicode` のときだけ数える
    pub nel: u64,
    /// LS(U+2028)の数。同上
    pub ls: u64,
    /// PS(U+2029)の数。同上
    pub ps: u64,
    /// 読み込み開始時のディスクスタンプ(ファイル読み込み時のみ。外部変更の検知に使用)
    pub stamp: Option<DiskStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// 読み込みの失敗(OS のエラーの文)
    Io(String),
    /// 中止された
    Cancelled,
}

/// `buf` をできるだけ満たす(EOF まで)。読めたバイト数を返す
fn fill(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// 自動判定で読む(`read_chunks_as` の `OpenMode::Auto`)。`on_header` には BOM の有無だけを渡す
pub fn read_chunks(
    r: impl Read,
    mut on_header: impl FnMut(bool),
    on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    read_chunks_as(r, OpenMode::Auto, |_, bom| on_header(bom), on_chunk)
}

/// `r` を最後まで読み、チャンクごとに `on_chunk(チャンク, ここまでに読んだバイト数)` を呼ぶ。
/// `on_chunk` が false を返したら中止する(`Cancelled`)。
/// `on_header` は最初のチャンク前に、文字コード(自動判定結果を含む)と BOM の有無を通知する。
/// デコードできないバイトは、1バイトずつ退避した文字になる(開くのをやめない)
pub fn read_chunks_as(
    r: impl Read,
    mode: OpenMode,
    on_header: impl FnMut(CharCode, bool),
    on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    read_chunks_with(r, mode, false, on_header, on_chunk)
}

/// `read_chunks_as` の、`decode_mime_header` つき。真なら、最初の 64KB の塊を文字にしたあと、その中にヘッダー部
/// (空行の手前まで)があれば、符号化された語を復号して本文にする(空行が無いときは何もしない)
pub fn read_chunks_with(
    r: impl Read,
    mode: OpenMode,
    decode_mime_header: bool,
    on_header: impl FnMut(CharCode, bool),
    on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    read_chunks_full(r, mode, decode_mime_header, false, on_header, on_chunk)
}

/// `read_chunks_with` の、自動判別の指定つき。`prefer_cesu8` が真なら、自動判別で、UTF-8 としても CESU-8 としても
/// 正しいファイル(U+10000 以上の文字が無いもの)を CESU-8 とする
pub fn read_chunks_full(
    r: impl Read,
    mode: OpenMode,
    decode_mime_header: bool,
    prefer_cesu8: bool,
    on_header: impl FnMut(CharCode, bool),
    on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    read_chunks_full_eol(
        r,
        mode,
        decode_mime_header,
        prefer_cesu8,
        EolMode::Ascii,
        on_header,
        on_chunk,
    )
}

/// `read_chunks_full` の、改行の数え方の指定つき。チャンクは指定の数え方で改行を数え、
/// `ReadSummary` の改行の数も指定の数え方になる
pub fn read_chunks_full_eol(
    mut r: impl Read,
    mode: OpenMode,
    decode_mime_header: bool,
    prefer_cesu8: bool,
    eol_mode: EolMode,
    mut on_header: impl FnMut(CharCode, bool),
    mut on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    let io = |e: std::io::Error| ReadError::Io(e.to_string());
    let mut raw = vec![0u8; CHUNK_TARGET];
    let mut sum = ReadSummary::default();
    // 最初の読み込みで文字コードを決める(自動判定は先頭の 32KB。読み込みのスレッドで行う)
    let mut n = fill(&mut r, &mut raw).map_err(io)?;
    let mut eof = n < raw.len();
    let code = match mode {
        OpenMode::Auto => {
            // 決まらなかったときは、今までと同じ既定の文字コード
            detect_with_options(&raw[..n.min(DETECT_LEN)], CharCode::DEFAULT, prefer_cesu8).code
        }
        OpenMode::Code(c) => c,
    };
    let mut decoder = Decoder::new(code);
    // デコードした文字列のうち、まだチャンクにしていない分
    let mut pending = String::new();
    // 読んだバイト数(BOM を含む。進捗用)
    let mut consumed = 0u64;
    let mut first = true;
    loop {
        consumed += n as u64;
        decoder.decode(&raw[..n], eof, &mut pending);
        if first {
            first = false;
            sum.bom = decoder.had_bom();
            on_header(code, sum.bom);
            if decode_mime_header && let Some(text) = decode_mime_header_block(&pending) {
                pending = text;
            }
        }
        emit_chunks(
            &mut pending,
            eof,
            consumed,
            eol_mode,
            &mut sum,
            &mut on_chunk,
        )?;
        if eof {
            return Ok(sum);
        }
        n = fill(&mut r, &mut raw).map_err(io)?;
        eof = n < raw.len();
    }
}

/// 内部の本文(UTF-8。退避した文字をそのまま含む)を、そのまま読む。デコードも BOM の取り外しもしない
/// (復元用ファイルを読み込む経路。通常の UTF-8 読み込みに通すと退避文字が二重にエスケープされてしまう)。
/// 形式が正しくない UTF-8 は `Io`。`on_header` は、最初のチャンクの前に 1 回呼ぶ
pub fn read_chunks_internal(
    r: impl Read,
    on_header: impl FnMut(),
    on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    read_chunks_internal_eol(r, EolMode::Ascii, on_header, on_chunk)
}

/// `read_chunks_internal` の、改行の数え方の指定つき
pub fn read_chunks_internal_eol(
    mut r: impl Read,
    eol_mode: EolMode,
    mut on_header: impl FnMut(),
    mut on_chunk: impl FnMut(Chunk, u64) -> bool,
) -> Result<ReadSummary, ReadError> {
    let io = |e: std::io::Error| ReadError::Io(e.to_string());
    let bad = || ReadError::Io(tr(Id::ErrReadNotUtf8).to_string());
    let mut raw = vec![0u8; CHUNK_TARGET];
    let mut sum = ReadSummary::default();
    let mut pending = String::new();
    // 途中で切れた文字のバイト(次の読み込みで続きが来る)
    let mut carry: Vec<u8> = Vec::new();
    let mut consumed = 0u64;
    on_header();
    loop {
        let n = fill(&mut r, &mut raw).map_err(io)?;
        let eof = n < raw.len();
        consumed += n as u64;
        carry.extend_from_slice(&raw[..n]);
        let usable = match std::str::from_utf8(&carry) {
            Ok(s) => {
                pending.push_str(s);
                carry.len()
            }
            // 文字が途中で切れているだけなら、続きを待つ(終わりなら、壊れている)
            Err(e) if e.error_len().is_none() && !eof => {
                let upto = e.valid_up_to();
                pending.push_str(std::str::from_utf8(&carry[..upto]).map_err(|_| bad())?);
                upto
            }
            Err(_) => return Err(bad()),
        };
        carry.drain(..usable);
        emit_chunks(
            &mut pending,
            eof,
            consumed,
            eol_mode,
            &mut sum,
            &mut on_chunk,
        )?;
        if eof {
            return Ok(sum);
        }
    }
}

/// `pending` の先頭から、チャンクを満杯(`CHUNK_TARGET`)まで詰めて渡す。端数は次へ持ち越す(`eof` なら全部渡す)。
/// 末尾が CR のとき、続きが来るなら CR は渡さずに持ち越す(次が LF なら CRLF になるので、割らない)。
/// 持ち越した端数も、渡すチャンクも、文字の境目で切る(NEL・LS・PS は 1 文字なので途中で切れない)
fn emit_chunks(
    pending: &mut String,
    eof: bool,
    consumed: u64,
    eol_mode: EolMode,
    sum: &mut ReadSummary,
    on_chunk: &mut impl FnMut(Chunk, u64) -> bool,
) -> Result<(), ReadError> {
    loop {
        let mut avail = pending.len();
        if !eof && pending.ends_with('\r') {
            avail -= 1;
        }
        if avail == 0 || (!eof && avail < CHUNK_TARGET) {
            return Ok(());
        }
        let mut at = if avail <= CHUNK_TARGET {
            avail
        } else {
            safe_split_at(&pending[..avail], CHUNK_TARGET)
        };
        if at == 0 {
            at = avail;
        }
        // 改行数はチャンク生成時に集計する(ここでは再計算しない)
        let chunk = Chunk::new_with(pending[..at].to_string(), eol_mode);
        pending.drain(..at);
        let eols = chunk.eols();
        sum.crlf += eols.crlf as u64;
        sum.lf += eols.lf as u64;
        sum.cr += eols.cr as u64;
        sum.nel += eols.nel as u64;
        sum.ls += eols.ls as u64;
        sum.ps += eols.ps as u64;
        sum.bytes += at as u64;
        if !on_chunk(chunk, consumed) {
            return Err(ReadError::Cancelled);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/reader/tests.rs"]
mod tests;
