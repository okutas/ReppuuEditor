//! タグファイル探索範囲の走査と、各タグファイルの読み込み。
//!
//! 文書のフォルダから上位へ遡り、`tags` があれば読む。次の探索先は、メタデータ行で指定されていればその先、無ければ 1 つ上のフォルダ。
//! 各タグファイルは先頭から 1 行ずつ読み込み（全体をメモリに載せない）、一致を読んだ順に返す。
//! ファイル存在確認・オープン・ANSI デコードは外部から受け取り、OS API を直接呼ばない。

use std::collections::HashSet;
use std::io::{self, ErrorKind, Read};
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_encoding::CharCode;

use super::charset::{AnsiDecoder, UTF8_BOM, decide_code, decode_path, decode_text};
use super::entry::{EntryReader, TagLine, TagPlace};
use super::lines::{LineSplitter, Terminators};
use super::locate::Located;
use super::matching::{TagMatcher, TagQuery};
use super::{
    READ_CHUNK_BYTES, TAG_ENCODING_PROBE_BYTES, TAG_FILE_NAME, TAG_FILES_MAX, TAG_HITS_MAX,
    TAG_LINE_MAX_BYTES,
};

/// 次のタグファイルを指定するメタデータ行キー
const KEY_SEARCH_NEXT: &[u8] = b"!_TAG_S_SEARCH_NEXT";

/// ファイル存在確認とオープン（リーダー取得）のトレイト
pub trait TagFiles {
    /// ファイルが存在するか
    fn exists(&self, path: &Path) -> bool;
    /// 先頭から読むリーダーを返す
    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>>;
}

/// `std::fs` を使用する `TagFiles` 実装
#[derive(Clone, Copy, Debug, Default)]
pub struct FsTagFiles;

impl TagFiles for FsTagFiles {
    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }
}

/// 読み込むタグファイルの範囲（設定値）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagRange {
    /// 最初に見つかったタグファイルのみ
    None,
    /// 一致が見つかったタグファイルまで（無ければ次も読む）
    UntilFound,
    /// 名前が完全一致するヒットがあるタグファイルまで
    UntilExact,
    /// 上位へ遡れるだけすべて
    All,
}

/// 検索条件
#[derive(Clone, Copy)]
pub struct TagSearch<'a> {
    /// 探索開始フォルダ（文書のフォルダ）
    pub start_dir: &'a Path,
    pub query: &'a TagQuery,
    pub range: TagRange,
    /// タグファイルの文字コードが判定できなかった場合のフォールバック文字コード
    pub default_code: CharCode,
}

/// 一覧に表示するヒット 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagHit {
    pub name: String,
    /// 階層（文書のフォルダを 0 とし、上位へ遡るたび・次のタグファイルへ移るたびに +1）
    pub level: usize,
    /// 行番号。場所が数値ならその行、検索パターンなら `line:` フィールドの行（無ければ `None`）
    pub line: Option<usize>,
    pub kind: String,
    /// ファイル欄（記載どおり）
    pub file: String,
    pub remarks: String,
    /// 開くファイルのフルパス（タグファイルのフォルダを基準に解決）
    pub path: PathBuf,
    pub place: TagPlace,
}

impl TagHit {
    /// 開く行番号（1 始まり）を特定する。場所が数値ならその行。検索パターンなら定義ファイルから特定し、
    /// 未検出（読み込み不可）時は `line:` フィールド、それも無ければ 1。キャンセルされた場合は `None`
    pub fn resolve_line(&self, files: &dyn TagFiles, cancel: &AtomicBool) -> Option<usize> {
        let fallback = self.line.unwrap_or(1).max(1);
        match &self.place {
            TagPlace::Line(n) => Some((*n).max(1)),
            TagPlace::Pattern(pattern) => {
                let Ok(mut reader) = files.open(&self.path) else {
                    return Some(fallback);
                };
                match pattern.locate(&mut reader, cancel) {
                    Located::Found(n) => Some(n),
                    Located::NotFound => Some(fallback),
                    Located::Canceled => None,
                }
            }
        }
    }
}

/// 検索完了時のサマリ
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TagSearchSummary {
    /// 開いて読み込んだタグファイル数
    pub tag_files_read: usize,
    /// 返したヒット数
    pub hits: usize,
    /// ヒット数が `TAG_HITS_MAX` を超えたため打ち切った
    pub exceeded: bool,
    /// キャンセルフラグが立って停止した
    pub canceled: bool,
}

/// 1 つのタグファイルの走査結果
#[derive(Default)]
struct FileScan {
    /// このファイルで返したヒット数
    hits: usize,
    /// 上記のうち、名前が完全一致した件数
    exact: usize,
    /// メタデータ行で指定された次のフォルダ
    next: Option<PathBuf>,
    exceeded: bool,
    canceled: bool,
}

/// 走査中に引き回す状態
struct ScanEnv<'a, 'b> {
    matcher: &'a TagMatcher,
    default_code: CharCode,
    ansi: AnsiDecoder<'a>,
    cancel: &'a AtomicBool,
    /// これまでに返したヒット総数
    total_hits: &'b mut usize,
    on_hit: &'b mut dyn FnMut(TagHit),
}

/// `req` に従ってタグファイルを辿り、一致を読んだ順に 1 件ずつ `on_hit` に渡す。
/// ヒット数が `TAG_HITS_MAX` を超えるか `cancel` が立てば停止する（停止したタグファイルから次へは進まない）。
/// 読めないタグファイルはスキップする
pub fn search_tags(
    req: &TagSearch<'_>,
    files: &dyn TagFiles,
    ansi: AnsiDecoder<'_>,
    cancel: &AtomicBool,
    on_hit: &mut dyn FnMut(TagHit),
) -> TagSearchSummary {
    let mut summary = TagSearchSummary::default();
    let Some(matcher) = TagMatcher::new(req.query) else {
        return summary;
    };
    let mut visited: HashSet<String> = HashSet::new();
    let mut cursor = Some((req.start_dir.to_path_buf(), 0usize));
    while let Some((dir, level)) = cursor.take() {
        if cancel.load(Ordering::Relaxed) {
            summary.canceled = true;
            break;
        }
        if visited.len() >= TAG_FILES_MAX {
            break;
        }
        let Some((tag_dir, tag_path, level)) = find_tag_file(dir, level, files, &mut visited)
        else {
            break;
        };
        let scan = match files.open(&tag_path) {
            Ok(reader) => {
                summary.tag_files_read += 1;
                let mut env = ScanEnv {
                    matcher: &matcher,
                    default_code: req.default_code,
                    ansi,
                    cancel,
                    total_hits: &mut summary.hits,
                    on_hit: &mut *on_hit,
                };
                scan_file(reader, &tag_dir, level, &mut env)
            }
            Err(_) => FileScan::default(),
        };
        if scan.exceeded || scan.canceled {
            summary.exceeded = scan.exceeded;
            summary.canceled = scan.canceled;
            break;
        }
        let stop = match req.range {
            TagRange::None => true,
            TagRange::UntilFound => scan.hits > 0,
            TagRange::UntilExact => scan.exact > 0,
            TagRange::All => false,
        };
        if stop {
            break;
        }
        cursor = scan
            .next
            .or_else(|| tag_dir.parent().map(Path::to_path_buf))
            .map(|d| (d, level + 1));
    }
    summary
}

/// `dir` から上位へ遡り、未読のタグファイルを探す。見つかれば（フォルダ、パス、階層）を返す
/// （既読として `visited` に登録する）。ドライブ（UNC は共有）ルートまで無ければ `None`
fn find_tag_file(
    mut dir: PathBuf,
    mut level: usize,
    files: &dyn TagFiles,
    visited: &mut HashSet<String>,
) -> Option<(PathBuf, PathBuf, usize)> {
    loop {
        let candidate = dir.join(TAG_FILE_NAME);
        if files.exists(&candidate) && visited.insert(path_key(&candidate)) {
            return Some((dir, candidate, level));
        }
        let parent = dir.parent()?.to_path_buf();
        dir = parent;
        level += 1;
    }
}

/// 同一ファイル判定用のキー（フルパスの小文字化）
fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// 1 つのタグファイルを先頭から走査する
fn scan_file(
    mut reader: Box<dyn Read>,
    tag_dir: &Path,
    level: usize,
    env: &mut ScanEnv<'_, '_>,
) -> FileScan {
    let mut scan = FileScan::default();
    let head = read_head(&mut *reader);
    let complete = head.len() < TAG_ENCODING_PROBE_BYTES;
    let code = decide_code(&head, complete, env.default_code);
    let entry_reader = EntryReader {
        code,
        ansi: env.ansi,
    };
    let mut first_line = true;
    let mut next_written: Option<String> = None;
    let mut splitter = LineSplitter::new(Terminators::Lf, TAG_LINE_MAX_BYTES + 1);
    let mut sink = |raw: &[u8], cut: bool| {
        if env.cancel.load(Ordering::Relaxed) {
            scan.canceled = true;
            return ControlFlow::Break(());
        }
        let raw = if first_line {
            first_line = false;
            raw.strip_prefix(UTF8_BOM).unwrap_or(raw)
        } else {
            raw
        };
        if cut {
            return ControlFlow::Continue(());
        }
        match TagLine::classify(raw) {
            TagLine::Skip => {}
            TagLine::Info { key, value } => {
                if key == KEY_SEARCH_NEXT {
                    next_written = Some(decode_path(value, env.ansi).trim().to_string());
                }
            }
            TagLine::Entry(raw_entry) => {
                let name = decode_text(raw_entry.name_bytes(), code);
                let Some(exact) = env.matcher.test(&name) else {
                    return ControlFlow::Continue(());
                };
                let Some(entry) = raw_entry.read(&entry_reader) else {
                    return ControlFlow::Continue(());
                };
                if *env.total_hits >= TAG_HITS_MAX {
                    scan.exceeded = true;
                    return ControlFlow::Break(());
                }
                *env.total_hits += 1;
                scan.hits += 1;
                scan.exact += usize::from(exact);
                (env.on_hit)(TagHit {
                    path: resolve_tag_path(tag_dir, &entry.file),
                    name: entry.name,
                    level,
                    line: entry.line,
                    kind: entry.kind,
                    file: entry.file,
                    remarks: entry.remarks,
                    place: entry.place,
                });
            }
        }
        ControlFlow::Continue(())
    };
    let mut flow = splitter.feed(&head, &mut sink);
    let mut buf = vec![0u8; READ_CHUNK_BYTES];
    while flow.is_continue() {
        match reader.read(&mut buf) {
            Ok(0) => {
                let _ = splitter.finish(&mut sink);
                break;
            }
            Ok(n) => flow = splitter.feed(&buf[..n], &mut sink),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            // 読み込み不能になったらそこで終了する（後続行は無いものとする）
            Err(_) => break,
        }
    }
    scan.next = next_written
        .filter(|s| !s.is_empty())
        .map(|s| resolve_tag_path(tag_dir, &s));
    scan
}

/// 先頭を `TAG_ENCODING_PROBE_BYTES` まで（またはファイル末尾まで）読み込む
fn read_head(reader: &mut dyn Read) -> Vec<u8> {
    let mut head = Vec::with_capacity(TAG_ENCODING_PROBE_BYTES);
    let mut buf = vec![0u8; TAG_ENCODING_PROBE_BYTES];
    while head.len() < TAG_ENCODING_PROBE_BYTES {
        let want = TAG_ENCODING_PROBE_BYTES - head.len();
        match reader.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    head
}

/// タグファイル記載のパスをフルパスへ解決する。`/` と `\` を同一区切りとして扱い、先頭の `./` を除去する。
/// 相対パスは `base`（タグファイルのフォルダ）基準。`.` と `..` は文字列上で正規化する
pub fn resolve_tag_path(base: &Path, written: &str) -> PathBuf {
    let mut rest = written;
    while let Some(next) = rest.strip_prefix("./").or_else(|| rest.strip_prefix(".\\")) {
        rest = next;
    }
    let native: String = rest
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' {
                std::path::MAIN_SEPARATOR
            } else {
                c
            }
        })
        .collect();
    let path = PathBuf::from(native);
    let full = if path.is_absolute() {
        path
    } else {
        base.join(path)
    };
    normalize(&full)
}

/// `.` と `..` を文字列上で正規化する（`..` で遡れない場合は残す）
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
