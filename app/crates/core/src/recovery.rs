//! 異常終了からの復元: 復元データの読み書き形式、格納ディレクトリ内の検索、書き出しタイミング判定(OS 非依存)。
//!
//! 1 つの文書につき、置き場所の中に 2 つのファイルの組を作る。
//! - `<名前>.<番号>.body`: 本文。内部の UTF-8 のまま(BOM なし。改行は文書のまま。退避した文字もそのまま)。
//!   書き出しのたびに番号を増やした別の名前で書く
//! - `<名前>.info`: 情報(1 行 1 項目の文字。最初の行が見出し、最後の行が `end`)。どの番号の本文を指すかと、その大きさを持つ
//!
//! 新しい本文を一時ファイルへ書いて置き換え、次に情報を一時ファイルへ書いて置き換え、最後に古い本文を消す。
//! どの時点で止まっても、情報が指す本文は残っているので、前の組か新しい組のどちらかが必ず読める。
//! どの情報ファイルからも参照されない本文は中断した書き出しの残骸であり、所有プロセスが存在しなければスキャン時に削除する。
//! 情報があって本文の大きさが合わない組(壊れた組)は、読むときに見分けられる。
//! 時機(`next_write_at`・`autosave_step`)は、時刻を引数で受け取る純粋な関数。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reppuu_encoding::CharCode;
use reppuu_platform::DiskStamp;

use crate::buffer::TextBuffer;
use crate::eol::{EolKind, EolMode};

/// 本文のファイルの拡張子
pub const BODY_EXT: &str = "body";
/// 情報のファイルの拡張子
pub const INFO_EXT: &str = "info";
/// 書いている途中のファイルの拡張子(置き換える前)
pub const TEMP_EXT: &str = "tmp";
/// 情報の最初の行
const HEADER: &str = "reppuu-recovery 1";
/// 情報の最後の行
const FOOTER: &str = "end";
/// 文書が Unicode の改行(NEL・LS・PS)を改行として見るかを書く項目の名前(0 か 1)
const UNICODE_EOL_KEY: &str = "unicode_eol";

/// 最後の編集からこれだけたつと書き出す
pub const IDLE_WAIT: Duration = Duration::from_secs(30);
/// これを超える本文の文書は、前の書き出しから `LARGE_INTERVAL` たったときに書き出す(バイト)
pub const LARGE_LEN: u64 = 64 << 20;
pub const LARGE_INTERVAL: Duration = Duration::from_secs(300);

/// プロセスの見分け(番号と起動時刻。番号は使い回されるので、起動時刻も比べる)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessId {
    pub pid: u32,
    /// OS が返す起動時刻(比べるだけの数)
    pub start: u64,
}

/// 1 つの組の情報
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryInfo {
    /// 元のパス(無題なら None)
    pub path: Option<PathBuf>,
    pub code: CharCode,
    pub bom: bool,
    /// 入力改行コード
    pub eol: EolKind,
    /// 文書が持つ、改行として見る範囲(元の文書の指定で戻す。項目が無い古い情報は `Ascii`)
    pub eol_mode: EolMode,
    /// タイプの識別名と、一時適用か
    pub type_id: String,
    pub type_temp: bool,
    /// キャレットの位置(行・桁。どちらも 0 から、文字の数)
    pub caret_line: usize,
    pub caret_col: usize,
    /// 書き出した日時(UNIX 時刻の秒)
    pub written: i64,
    /// 書き出したプロセス
    pub owner: ProcessId,
    /// 元ファイルの保持していたディスクスタンプ
    pub disk: Option<DiskStamp>,
    /// 本文のファイルの大きさ(バイト)
    pub body_len: u64,
    /// 本文のファイルの番号(`<名前>.<番号>.body`)
    pub seq: u64,
}

/// 項目の値に使えない文字を `%` で書き換える
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("%0A", "\n")
        .replace("%0D", "\r")
        .replace("%25", "%")
}

fn eol_name(k: EolKind) -> &'static str {
    match k {
        EolKind::Crlf => "crlf",
        EolKind::Lf => "lf",
        EolKind::Cr => "cr",
        EolKind::Nel => "nel",
        EolKind::Ls => "ls",
        EolKind::Ps => "ps",
    }
}

fn eol_from_name(s: &str) -> Option<EolKind> {
    match s {
        "crlf" => Some(EolKind::Crlf),
        "lf" => Some(EolKind::Lf),
        "cr" => Some(EolKind::Cr),
        "nel" => Some(EolKind::Nel),
        "ls" => Some(EolKind::Ls),
        "ps" => Some(EolKind::Ps),
        _ => None,
    }
}

impl RecoveryInfo {
    /// 情報のファイルの中身
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let mut line = |k: &str, v: String| {
            out.push_str(k);
            out.push('=');
            out.push_str(&v);
            out.push('\n');
        };
        if let Some(p) = &self.path {
            line("path", escape(&p.to_string_lossy()));
        }
        line("code", self.code.recorded_dialog_name().to_string());
        line("bom", u8::from(self.bom).to_string());
        line("eol", eol_name(self.eol).to_string());
        line(
            UNICODE_EOL_KEY,
            u8::from(self.eol_mode == EolMode::Unicode).to_string(),
        );
        line("type", escape(&self.type_id));
        line("type_temp", u8::from(self.type_temp).to_string());
        line("caret_line", self.caret_line.to_string());
        line("caret_col", self.caret_col.to_string());
        line("written", self.written.to_string());
        line("pid", self.owner.pid.to_string());
        line("start", self.owner.start.to_string());
        if let Some(d) = &self.disk {
            if let Some(m) = d.modified.and_then(|m| m.duration_since(UNIX_EPOCH).ok()) {
                line(
                    "disk_modified",
                    format!("{}.{}", m.as_secs(), m.subsec_nanos()),
                );
            }
            line("disk_len", d.len.to_string());
            line("disk_read_only", u8::from(d.read_only).to_string());
        }
        line("body_len", self.body_len.to_string());
        line("seq", self.seq.to_string());
        format!("{HEADER}\n{out}{FOOTER}\n")
    }

    /// 情報のファイルの中身を読む。見出し・最後の行が無い、必要な項目が無い、値が正しくないときは Err(原因)
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("見出しが違う".to_string());
        }
        let mut map: Vec<(&str, &str)> = Vec::new();
        let mut ended = false;
        for l in lines {
            if l == FOOTER {
                ended = true;
                break;
            }
            let (k, v) = l.split_once('=').ok_or("行の形が正しくない")?;
            map.push((k, v));
        }
        if !ended {
            return Err("最後の行が無い".to_string());
        }
        let get = |k: &str| map.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
        let need = |k: &str| get(k).ok_or_else(|| format!("{k} が無い"));
        let num = |k: &str| -> Result<u64, String> {
            need(k)?
                .parse::<u64>()
                .map_err(|_| format!("{k} が数でない"))
        };
        let flag = |k: &str| -> Result<bool, String> {
            match need(k)? {
                "0" => Ok(false),
                "1" => Ok(true),
                _ => Err(format!("{k} が 0 か 1 でない")),
            }
        };
        let code = CharCode::from_name(need("code")?).ok_or("code が正しくない")?;
        let eol = eol_from_name(need("eol")?).ok_or("eol が正しくない")?;
        // 項目が無い古い情報は、CR・LF だけを改行として見る文書
        let eol_mode = if get(UNICODE_EOL_KEY).is_some() && flag(UNICODE_EOL_KEY)? {
            EolMode::Unicode
        } else {
            EolMode::Ascii
        };
        let disk = match get("disk_len") {
            Some(len) => {
                let modified = get("disk_modified").and_then(|m| {
                    let (s, n) = m.split_once('.')?;
                    Some(UNIX_EPOCH + Duration::new(s.parse().ok()?, n.parse().ok()?))
                });
                Some(DiskStamp {
                    modified,
                    len: len.parse().map_err(|_| "disk_len が数でない".to_string())?,
                    read_only: flag("disk_read_only")?,
                })
            }
            None => None,
        };
        Ok(Self {
            path: get("path").map(|p| PathBuf::from(unescape(p))),
            code,
            bom: flag("bom")?,
            eol,
            eol_mode,
            type_id: get("type").map(unescape).unwrap_or_default(),
            type_temp: get("type_temp").is_some_and(|v| v == "1"),
            caret_line: num("caret_line")? as usize,
            caret_col: num("caret_col")? as usize,
            written: need("written")?
                .parse::<i64>()
                .map_err(|_| "written が数でない".to_string())?,
            owner: ProcessId {
                pid: u32::try_from(num("pid")?).map_err(|_| "pid が大きすぎる".to_string())?,
                start: num("start")?,
            },
            disk,
            body_len: num("body_len")?,
            seq: num("seq")?,
        })
    }
}

/// 今の時刻(UNIX 時刻の秒)
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// 組の名前(プロセスの番号・起動時刻・ウィンドウの番号から)
pub fn slot_name(owner: ProcessId, window: u64) -> String {
    format!("{:x}-{:x}-{window}", owner.pid, owner.start)
}

/// 組の名前の先頭(プロセスの番号と起動時刻)を読む。読めなければ None
fn slot_owner(slot: &str) -> Option<ProcessId> {
    let mut it = slot.split('-');
    let pid = u32::from_str_radix(it.next()?, 16).ok()?;
    let start = u64::from_str_radix(it.next()?, 16).ok()?;
    Some(ProcessId { pid, start })
}

/// 本文のファイル(`seq` は書き出しごとに増える番号)
pub fn body_path(dir: &Path, slot: &str, seq: u64) -> PathBuf {
    dir.join(format!("{slot}.{seq}.{BODY_EXT}"))
}

/// 本文のファイルの名前から、組の名前と番号を求める(`<名前>.<番号>.body`)。その形でなければ None
fn parse_body_name(name: &str) -> Option<(&str, u64)> {
    let rest = name.strip_suffix(&format!(".{BODY_EXT}"))?;
    let (slot, seq) = rest.rsplit_once('.')?;
    Some((slot, seq.parse().ok()?))
}

pub fn info_path(dir: &Path, slot: &str) -> PathBuf {
    dir.join(format!("{slot}.{INFO_EXT}"))
}

fn temp_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{TEMP_EXT}"));
    path.with_file_name(name)
}

/// 組を消す(どの番号の本文も、情報も、書きかけの一時ファイルも。無いものは無視する)
pub fn remove_pair(dir: &Path, slot: &str) {
    let prefix = format!("{slot}.");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// ファイルへ書いて、置き換える
fn write_replacing(
    path: &Path,
    cancel: &AtomicBool,
    fill: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let temp = temp_of(path);
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)?;
        fill(&mut f)?;
        f.sync_all()?;
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("中止"));
        }
        drop(f);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// 組を書く(置き場所のフォルダーが無ければ作る)。新しい本文(番号 `info.seq`)→ 新しい情報 → 古い本文(番号 `prev_seq`)を消す、
/// の順に、本文と情報はそれぞれ一時ファイルへ書いて置き換える。どこで止まっても、前の組か新しい組のどちらかが読める。
/// `info.body_len` は、実際に書いた大きさに直して書く。中止の印が立ったら、書き終えた分も消す
pub fn write_pair(
    dir: &Path,
    slot: &str,
    snapshot: &TextBuffer,
    info: &RecoveryInfo,
    prev_seq: Option<u64>,
    cancel: &AtomicBool,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut written = 0u64;
    write_replacing(&body_path(dir, slot, info.seq), cancel, |f| {
        for chunk in snapshot.chunks() {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::other("中止"));
            }
            f.write_all(chunk.as_str().as_bytes())?;
            written += chunk.len() as u64;
        }
        Ok(())
    })?;
    let info = RecoveryInfo {
        body_len: written,
        ..info.clone()
    };
    write_replacing(&info_path(dir, slot), cancel, |f| {
        f.write_all(info.to_text().as_bytes())
    })?;
    // 新しい情報が指す本文ができたので、古い本文を消す
    if let Some(prev) = prev_seq.filter(|p| *p != info.seq) {
        let _ = std::fs::remove_file(body_path(dir, slot, prev));
    }
    // 中止フラグのセットと書き込み完了が前後した場合の後始末(所有プロセスが先に削除していても残らないようにする)
    if cancel.load(Ordering::Relaxed) {
        remove_pair(dir, slot);
    }
    Ok(())
}

/// 情報ファイルのみを更新する(所有プロセスを切り替える際。本文はそのまま)
pub fn rewrite_info(
    dir: &Path,
    slot: &str,
    info: &RecoveryInfo,
    cancel: &AtomicBool,
) -> std::io::Result<()> {
    write_replacing(&info_path(dir, slot), cancel, |f| {
        f.write_all(info.to_text().as_bytes())
    })
}

/// 見つけた組
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub dir: PathBuf,
    pub slot: String,
    pub info: RecoveryInfo,
}

impl Found {
    pub fn body(&self) -> PathBuf {
        body_path(&self.dir, &self.slot, self.info.seq)
    }

    /// 組を消す
    pub fn remove(&self) {
        remove_pair(&self.dir, &self.slot);
    }
}

/// 復元ディレクトリのスキャン結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    /// 生存プロセスに属さない、読み込み可能な組(書き出し日時順)
    pub found: Vec<Found>,
    /// 読めない組(組の名前と原因)。消さずに残す
    pub unreadable: Vec<(String, String)>,
    /// 情報ファイルが無く所有プロセスも存在しない途中ファイルを削除した件数
    pub cleaned: usize,
}

/// 格納ディレクトリ `dir` をスキャンする。`alive` が真のプロセスが所有する組には触れない。
/// フォルダーが無ければ空
pub fn scan(dir: &Path, alive: &dyn Fn(ProcessId) -> bool) -> Scan {
    let mut out = Scan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut infos: Vec<String> = Vec::new();
    let mut others: Vec<(String, PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if let Some(slot) = name.strip_suffix(&format!(".{INFO_EXT}")) {
            infos.push(slot.to_string());
        } else if let Some(stem) = name.split('.').next().filter(|_| {
            name.ends_with(&format!(".{BODY_EXT}")) || name.ends_with(&format!(".{TEMP_EXT}"))
        }) {
            others.push((stem.to_string(), path));
        }
    }
    // グループ名 → 読み込んだ情報(所有プロセスと対象本文の番号を、残存ファイルの後始末に使用)
    let mut read_infos: Vec<(String, RecoveryInfo)> = Vec::new();
    for slot in &infos {
        let read = std::fs::read_to_string(info_path(dir, slot))
            .map_err(|e| e.to_string())
            .and_then(|t| RecoveryInfo::parse(&t));
        let info = match read {
            Ok(i) => i,
            Err(why) => {
                out.unreadable.push((slot.clone(), why));
                continue;
            }
        };
        read_infos.push((slot.clone(), info.clone()));
        match std::fs::metadata(body_path(dir, slot, info.seq)) {
            Ok(m) if m.len() == info.body_len => {}
            Ok(m) => {
                out.unreadable.push((
                    slot.clone(),
                    format!("本文の大きさが合わない({} / {})", m.len(), info.body_len),
                ));
                continue;
            }
            Err(e) => {
                out.unreadable
                    .push((slot.clone(), format!("本文を読めない: {e}")));
                continue;
            }
        }
        if alive(info.owner) {
            continue;
        }
        out.found.push(Found {
            dir: dir.to_path_buf(),
            slot: slot.clone(),
            info,
        });
    }
    // どの情報ファイルからも参照されない本文と書きかけの一時ファイル(書き出し中断の残骸)。
    // 所有プロセスが存在しないものだけ削除する(所有者は情報ファイルがあればその値、無ければファイル名から取得)
    for (slot, path) in others {
        let info = read_infos.iter().find(|(s, _)| *s == slot).map(|(_, i)| i);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let pointed = match (info, parse_body_name(&name)) {
            (Some(i), Some((_, seq))) => seq == i.seq,
            _ => false,
        };
        // 情報が読めない組の本文は、残す(中身を調べたい人のために消さない)
        if pointed || (infos.contains(&slot) && info.is_none()) {
            continue;
        }
        let owner = info.map(|i| i.owner).or_else(|| slot_owner(&slot));
        if owner.is_some_and(|o| !alive(o)) && std::fs::remove_file(&path).is_ok() {
            out.cleaned += 1;
        }
    }
    out.found.sort_by(|a, b| {
        a.info
            .written
            .cmp(&b.info.written)
            .then_with(|| a.slot.cmp(&b.slot))
    });
    out
}

/// 書き出す時機を決めるための、文書の今の状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteBasis {
    /// 変更がある文書か(無題を含む)
    pub modified: bool,
    /// 読み込み中・保存中・書き出し中(終わってから書く)
    pub busy: bool,
    /// 前の書き出しのあとに変更があるか
    pub dirty: bool,
    /// 最後に編集した時刻
    pub last_edit: Option<Instant>,
    /// 前の書き出しを始めた時刻
    pub last_write: Option<Instant>,
    /// 本文の大きさ(バイト)
    pub len: u64,
}

/// 次に書き出す時刻。書き出さないとき(変更が無い・前の書き出しのあとに変更が無い・忙しい)は None。
/// ふつうの文書は、最後の編集から `IDLE_WAIT` たったとき。`LARGE_LEN` を超える本文は、前の書き出しから
/// `LARGE_INTERVAL` たったとき(まだ書き出していなければ、最後の編集から `IDLE_WAIT`)
pub fn next_write_at(b: &WriteBasis) -> Option<Instant> {
    if !b.modified || !b.dirty || b.busy {
        return None;
    }
    let idle = b.last_edit.map(|t| t + IDLE_WAIT);
    if b.len > LARGE_LEN {
        match b.last_write {
            Some(w) => Some(w + LARGE_INTERVAL),
            None => idle,
        }
    } else {
        idle
    }
}

/// いま書き出す時機か
pub fn write_due(b: &WriteBasis, now: Instant) -> bool {
    next_write_at(b).is_some_and(|t| t <= now)
}

/// 自動保存の時機を決めるための状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutosaveBasis {
    /// 設定が有効か
    pub enabled: bool,
    /// 間隔(分)
    pub minutes: u32,
    /// 間隔を数え始めた時刻(開いた・読み直した・保存した・見送った)
    pub since: Instant,
    /// 保存してよい文書か(変更がある・パスがある・ビューモードでも上書き禁止でもない・読み込み中でも保存中でもない)
    pub eligible: bool,
}

/// 自動保存の次の一手
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutosaveStep {
    /// 何もしない(無効)
    Idle,
    /// この時刻まで待つ
    Wait(Instant),
    /// 保存する
    Save,
    /// 間隔が経過したが保存対象外のため、計測起点をリセットする
    Rebase,
}

/// 自動保存の間隔の範囲(分)
pub const AUTOSAVE_MINUTES_MIN: u32 = 1;
pub const AUTOSAVE_MINUTES_MAX: u32 = 999;

pub fn autosave_step(b: &AutosaveBasis, now: Instant) -> AutosaveStep {
    if !b.enabled {
        return AutosaveStep::Idle;
    }
    let minutes = b.minutes.clamp(AUTOSAVE_MINUTES_MIN, AUTOSAVE_MINUTES_MAX);
    let due = b.since + Duration::from_secs(u64::from(minutes) * 60);
    if now < due {
        AutosaveStep::Wait(due)
    } else if b.eligible {
        AutosaveStep::Save
    } else {
        AutosaveStep::Rebase
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/recovery/tests.rs"]
mod tests;
