//! Grep の実行。3 つの担当スレッドに分けてバックグラウンドで動かす（OS 非依存）。
//!
//! - 走査スレッド（1 本）: `walk_files` の順にファイルを検出し、通し番号を付けて検索スレッドへ渡す。
//!   キューには長さの上限があり、集約スレッドが出力済みの番号から離れすぎないよう待機する
//! - 検索スレッド（複数）: ファイルを読み込み、検索して、1 ファイル分の結果を作成する。同時読み込み本文量には上限がある
//! - 集約スレッド（1 本）: 結果を通し番号順に並べ替え、見出し・フォルダ行・末尾と合わせて
//!   `core` の読み込みと同じイベント列（`LoadEvent`）として UI スレッドへ送信する
//!
//! UI スレッドは `GrepHandle::events` からイベントを受け取り、文書に反映する。ハンドルをドロップするとキャンセルフラグが立つ（待機しない）。

use std::cell::Cell;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use reppuu_config::Lang;
use reppuu_core::{
    CHUNK_TARGET, CharCode, Chunk, EolMode, LineWalker, LoadEvent, OpenMode, ReadSummary,
    SegmentBuilder, SegmentConfig, TextBuffer, TextRead, find_eol_with, read_text_file_eol,
    rfind_eol_with,
};

use super::list::PathList;
use super::output::{
    Assembler, CONTENT_LEAD_CHARS, CONTENT_MAX_CHARS, FileOutput, FileWriter, Heading, Layout,
    OutputKind, ReplaceReport, ReplaceTo, SkipReason, Trailer, charset_label, heading, trailer,
};
use super::pattern::FileFilter;
use super::reorder::Reorder;
use super::rewrite::{Cx, ReplaceSpec, Rewrite, disk_stamp_of, rewrite};
use super::walk::{FoundFile, WalkEnd, WalkOptions, WalkSummary, walk_files};
use crate::find::{ScanEnd, for_each_match, for_each_match_skipping};
use crate::matcher::{Matcher, SearchOptions};
use crate::scan::Match;
use crate::scan::WindowConfig;

/// 検索スレッド数の上限（利用可能な CPU 数とこの値の小さい方）
const EXAMINER_MAX: usize = 4;
/// 走査スレッドから検索スレッドへ渡すキューの長さ上限
const QUEUE_MAX: usize = 64;
/// 走査スレッドが、集約スレッドの出力済み番号より先行してよい件数
const AHEAD_MAX: u64 = 1024;
/// 同時に読み込む本文の合計上限（バイト）
pub const BODY_BUDGET_BYTES: usize = 128 << 20;
/// 結果送信間隔の上限（これより長くバッファリングしない）
const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
/// 1 ファイルの結果がこのサイズ（バイト）に達したら、途中結果として集約スレッドへ渡す
/// （結果の多い大きなファイルで、結果全体を一度に保持しないため）
const PART_BYTES: usize = 1 << 20;
/// 待機中にキャンセルフラグを確認する間隔
const POLL_INTERVAL: Duration = Duration::from_millis(5);
/// 一致の手前から取り出す長さ（バイト）。1 文字最大 4 バイトなので、100 文字より多く入る
const WINDOW_LEAD_BYTES: usize = (CONTENT_LEAD_CHARS + 1) * 4;
/// 一致から後ろへ取り出す長さ（バイト）
const WINDOW_AFTER_BYTES: usize = (CONTENT_MAX_CHARS + CONTENT_LEAD_CHARS) * 4;
/// 否該当行を一度に読み込む行数
const UNMATCHED_BLOCK: usize = 512;
/// 否該当行の読み込み長（バイト）。2,000 文字より多く入る
pub(super) const LINE_READ_BYTES: usize = (CONTENT_MAX_CHARS + 1) * 4;
/// 中止後、書き戻し途中だったファイルの結果を待つ時間上限
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// 「このファイルだけを検索」の対象ファイル
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlyFile {
    pub path: PathBuf,
    /// 開いている文書の現在の文字コード（文字コード指定が自動判別の場合にこの文字コードで読む）
    pub code: CharCode,
}

/// Grep の設定
pub struct GrepSpec {
    /// 検索条件（見出し用。ファイル名検索時は空）
    pub query: String,
    /// 照合器。`None` はファイル名検索（本文は読まない）
    pub matcher: Option<Arc<Matcher>>,
    /// 検索条件オプション（見出し用）
    pub options: SearchOptions,
    pub filter: FileFilter,
    pub subfolders: bool,
    pub kind: OutputKind,
    pub first_only: bool,
    /// 文字コード指定。`None` はファイルごとに自動判別する
    pub charset: Option<CharCode>,
    /// 結果行のフォーマット（検索場所を含む）
    pub layout: Layout,
    pub lang: Lang,
    /// 超長大行の照合ウィンドウ
    pub window: WindowConfig,
    /// 結果文書の長い行区間情報（指定があれば結果と一緒に生成して送る）
    pub segments: Option<SegmentConfig>,
    /// 結果文書の文字コードと BOM
    pub doc_code: CharCode,
    pub doc_bom: bool,
    /// Grep 置換設定（指定があれば検出箇所を置換して書き戻す。ファイル名検索・否該当行とは併用しない）
    pub replace: Option<ReplaceSpec>,
    /// 対象ファイル本文で NEL・LS・PS も改行として扱うか（対象ファイルの改行カウントに使用）。
    /// 結果文書の改行（`layout.eol`）とは別
    pub eol_mode: EolMode,
    /// 結果のヘッダー行（条件など）とフッター行（件数など）を出力しない（該当行の形式は変えない）
    pub no_frame: bool,
    /// 対象を単一ファイルに限定する（検索場所を走査せず、このファイルだけを調べる）。対象ファイル・除外指定は使わない
    pub only_file: Option<OnlyFile>,
}

/// 進捗（UI スレッドが参照する）
#[derive(Debug, Default)]
pub struct GrepProgress {
    files: AtomicUsize,
    hits: AtomicUsize,
}

impl GrepProgress {
    /// 処理済みファイル数（スキップしたものを含む）
    pub fn files(&self) -> usize {
        self.files.load(Ordering::Relaxed)
    }

    /// 検出した結果行数
    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }
}

/// 完了時のサマリ
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrepSummary {
    /// 出力した結果行数
    pub hits: usize,
    pub elapsed_ms: u64,
    /// 走査で検出したファイル数
    pub files_found: usize,
    /// 走査を完了した（false のときは途中で止まったため、`files_found` は 0 のまま = 不明）
    pub walk_done: bool,
    /// 内容を調べたファイル数
    pub files_checked: usize,
    /// 非テキストファイルのためスキップしたファイル数
    pub files_non_text: usize,
    /// 開けなかったファイル・フォルダ数
    pub unreadable: usize,
    pub canceled: bool,
    /// 結果行数の上限で打ち切った
    pub truncated: bool,
    /// Grep 置換: 置換箇所数
    pub replaced: usize,
    /// Grep 置換: 書き換えたファイル数
    pub files_written: usize,
    /// Grep 置換: スキップしたファイル数
    pub skipped: usize,
}

/// バックグラウンドから UI スレッドへ届くイベント
#[derive(Debug)]
pub enum GrepMsg {
    /// 結果文書へ反映するイベント（読み込みと同じ: ヘッダー・本文・長い行・完了）
    Load(LoadEvent),
    /// Grep 置換: 書き換えた、開いているファイル（変更なし）。UI スレッドが開き直し、開き直さなかったファイルを
    /// `GrepHandle::reply_reopen` で返すまで、バックグラウンドは結果の末尾を出力せず待機する
    Reopen(Vec<PathBuf>),
    /// すべて送信完了（`Load(Done)` の直後）
    Finished(GrepSummary),
}

/// 実行中の Grep ハンドル。ドロップするとキャンセルフラグを立てる（終了は待たない）
pub struct GrepHandle {
    pub events: Receiver<GrepMsg>,
    pub progress: Arc<GrepProgress>,
    cancel: Arc<AtomicBool>,
    reopen_reply: Sender<Vec<PathBuf>>,
}

impl GrepHandle {
    /// 実行を開始する。`wake` はイベント送信後に（集約スレッドから）呼ばれる
    pub fn start(mut spec: GrepSpec, wake: impl Fn() + Send + 'static) -> GrepHandle {
        let (out_tx, out_rx) = channel();
        let (reopen_tx, reopen_rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(GrepProgress::default());
        let segments = spec.segments.take();
        let shared = Arc::new(Shared {
            spec,
            cancel: cancel.clone(),
            progress: progress.clone(),
            gate: MemoryGate::new(BODY_BUDGET_BYTES),
            emitted: AtomicU64::new(0),
        });
        // 起動できなかった場合は、送信側がドロップされて受信側が切断されることで検出できる
        let _ = std::thread::Builder::new()
            .name("grep".into())
            .spawn(move || run(&shared, segments, out_tx, reopen_rx, Box::new(wake)));
        GrepHandle {
            events: out_rx,
            progress,
            cancel,
            reopen_reply: reopen_tx,
        }
    }

    /// 中止を要求する（結果の末尾に中断メッセージを出力して終了する）
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// `GrepMsg::Reopen` への応答: 開き直さなかったファイル一覧
    pub fn reply_reopen(&self, not_reopened: Vec<PathBuf>) {
        let _ = self.reopen_reply.send(not_reopened);
    }
}

impl Drop for GrepHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// 3 つの担当スレッドで共有する状態
struct Shared {
    spec: GrepSpec,
    cancel: Arc<AtomicBool>,
    progress: Arc<GrepProgress>,
    gate: MemoryGate,
    /// 集約スレッドが出力済みの番号（次に待機している番号）
    emitted: AtomicU64,
}

impl Shared {
    fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// 走査スレッドから検索スレッドへ渡す 1 件
struct Job {
    seq: u64,
    file: FoundFile,
}

/// 処理したファイル 1 件の種別
enum ItemKind {
    /// 内容を調べた
    Checked,
    /// 非テキストファイルのためスキップした
    NonText,
    /// 開けなかった
    Unreadable(PathBuf),
    /// ファイル名検索の 1 件
    Name,
    /// Grep 置換: 書き戻した。`was_open` は開いているウィンドウがあった（変更なし）
    Written {
        path: PathBuf,
        count: usize,
        was_open: bool,
    },
    /// Grep 置換: 置換せずにスキップした
    Skipped(SkipReason, PathBuf),
}

/// ファイル読み込み結果
enum Text {
    /// 本文と、文字コード・BOM
    Body(TextBuffer, CharCode, bool),
    /// 非テキスト
    Binary,
    /// 開けない・読めない
    Unreadable,
}

/// 検索スレッドから集約スレッドへ渡す、1 ファイル分の結果
struct Item {
    out: FileOutput,
    kind: ItemKind,
}

/// 検索・走査スレッドから集約スレッドへのメッセージ
enum Msg {
    /// 大きなファイルの結果の途中分（同じ番号の `Item` より前に出力する）
    Part {
        seq: u64,
        out: FileOutput,
    },
    Item {
        seq: u64,
        item: Item,
    },
    /// 走査完了。`total` は渡したファイル数
    Walked {
        total: u64,
        summary: WalkSummary,
    },
}

/// 同時に読み込む本文の合計サイズに上限を設けるゲート。上限を超えるファイルは他が終わるのを待って単独で読む
struct MemoryGate {
    limit: usize,
    state: Mutex<GateState>,
    freed: Condvar,
}

#[derive(Default)]
struct GateState {
    used: usize,
    /// 上限全体を使用するファイルが待機中の数（待機中は小さいファイルも追い越さない）
    exclusive_waiting: usize,
}

struct GateGuard<'a> {
    gate: &'a MemoryGate,
    taken: usize,
}

impl MemoryGate {
    fn new(limit: usize) -> Self {
        MemoryGate {
            limit,
            state: Mutex::new(GateState::default()),
            freed: Condvar::new(),
        }
    }

    /// `want` バイト分の枠を確保する（確保できるまで待機）。待機中に中止されたら `None`
    fn acquire(&self, want: usize, cancel: &AtomicBool) -> Option<GateGuard<'_>> {
        let taken = want.min(self.limit);
        let exclusive = taken >= self.limit;
        let mut state = self.state.lock().ok()?;
        if exclusive {
            state.exclusive_waiting += 1;
        }
        let granted = loop {
            if cancel.load(Ordering::Relaxed) {
                break false;
            }
            let fits = state.used + taken <= self.limit;
            if fits && (exclusive || state.exclusive_waiting == 0) {
                break true;
            }
            state = self.freed.wait_timeout(state, POLL_INTERVAL).ok()?.0;
        };
        if exclusive {
            state.exclusive_waiting -= 1;
        }
        if !granted {
            return None;
        }
        state.used += taken;
        Some(GateGuard { gate: self, taken })
    }
}

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.gate.state.lock() {
            state.used -= self.taken;
        }
        self.gate.freed.notify_all();
    }
}

/// 全体を実行する（集約スレッドで動作）
fn run(
    shared: &Arc<Shared>,
    segments: Option<SegmentConfig>,
    out: Sender<GrepMsg>,
    reopen: Receiver<Vec<PathBuf>>,
    wake: Box<dyn Fn() + Send>,
) {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(EXAMINER_MAX);
    let (job_tx, job_rx) = sync_channel::<Job>(QUEUE_MAX);
    let job_rx = Arc::new(Mutex::new(job_rx));
    let (res_tx, res_rx) = channel::<Msg>();
    {
        let (shared, res_tx) = (shared.clone(), res_tx.clone());
        let _ = std::thread::Builder::new()
            .name("grep-walk".into())
            .spawn(move || walk_thread(&shared, job_tx, res_tx));
    }
    for i in 0..threads {
        let (shared, job_rx, res_tx) = (shared.clone(), job_rx.clone(), res_tx.clone());
        let _ = std::thread::Builder::new()
            .name(format!("grep-scan-{i}"))
            .spawn(move || examine_thread(&shared, &job_rx, res_tx));
    }
    drop(res_tx);
    aggregate(shared, segments, &res_rx, out, &reopen, wake);
}

// ---- 走査スレッド ----

fn walk_thread(shared: &Shared, jobs: std::sync::mpsc::SyncSender<Job>, results: Sender<Msg>) {
    let spec = &shared.spec;
    // 単一ファイル指定時は走査せず、そのファイルだけを渡す（ディスク上のファイル）
    if let Some(only) = &spec.only_file {
        let size = std::fs::metadata(&only.path).map_or(0, |m| m.len());
        let file = FoundFile {
            path: only.path.clone(),
            place: 0,
            size,
        };
        let sent = jobs.send(Job { seq: 0, file }).is_ok();
        drop(jobs);
        let _ = results.send(Msg::Walked {
            total: u64::from(sent),
            summary: WalkSummary {
                end: WalkEnd::Completed,
                files_found: usize::from(sent),
                unreadable: PathList::default(),
            },
        });
        return;
    }
    let opts = WalkOptions {
        places: &spec.layout.places,
        filter: &spec.filter,
        subfolders: spec.subfolders,
    };
    let mut seq = 0u64;
    let summary = walk_files(&opts, &shared.cancel, |file| {
        // 集約スレッドが出力済みの番号から離れすぎないよう待機する
        while seq >= shared.emitted.load(Ordering::Acquire) + AHEAD_MAX {
            if shared.canceled() {
                return ControlFlow::Break(());
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        if jobs.send(Job { seq, file }).is_err() {
            return ControlFlow::Break(());
        }
        seq += 1;
        ControlFlow::Continue(())
    });
    drop(jobs);
    let _ = results.send(Msg::Walked {
        total: seq,
        summary,
    });
}

// ---- 検索スレッド ----

fn examine_thread(shared: &Shared, jobs: &Mutex<Receiver<Job>>, results: Sender<Msg>) {
    loop {
        if shared.canceled() {
            return;
        }
        // 待機中もロックを保持する（他の検索スレッドはロック待ちで順番に受け取る）
        let job = match jobs.lock() {
            Ok(rx) => rx.recv(),
            Err(_) => return,
        };
        let Ok(job) = job else { return };
        // 途中結果を渡す（集約スレッドが終了していれば false）
        let mut send_part = |out: FileOutput| {
            shared
                .progress
                .hits
                .fetch_add(out.hits(), Ordering::Relaxed);
            results.send(Msg::Part { seq: job.seq, out }).is_ok()
        };
        let Some(item) = shared.examine(&job.file, &mut send_part) else {
            return;
        };
        shared.progress.files.fetch_add(1, Ordering::Relaxed);
        shared
            .progress
            .hits
            .fetch_add(item.out.hits(), Ordering::Relaxed);
        if results.send(Msg::Item { seq: job.seq, item }).is_err() {
            return;
        }
    }
}

/// 一致位置探索中に持ち回る行位置キャッシュ（同一行の続きは前回位置から数える）
#[derive(Default)]
pub(super) struct LineCursor {
    valid: bool,
    line: usize,
    line_start: usize,
    line_end: usize,
    pos: usize,
    col: usize,
}

/// 一致箇所の位置情報
pub(super) struct Located {
    pub(super) line_start: usize,
    pub(super) line_end: usize,
    /// 桁（1 始まり。行頭からの文字数）
    pub(super) col: usize,
}

/// `pos` を含む行の先頭位置（直前の改行の直後。無ければ 0）。`pos` から手前へ改行を探索する
/// （行番号から算出する `TextBuffer::line_start` はチャンク内の行を再カウントするため、結果行が密な場合に遅い）。
/// 改行は本文のモードで判定する（`Unicode` なら NEL・LS・PS も。終了位置は改行のバイト長分だけ後ろ）
fn line_head(buf: &TextBuffer, pos: usize) -> usize {
    let mode = buf.eol_mode();
    let mut end = pos.min(buf.len_bytes());
    while end > 0 {
        let ci = buf.chunk_index_at(end - 1);
        let (Some(start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
            break;
        };
        let upto = (end - start).min(text.len());
        if let Some((i, n)) = rfind_eol_with(&text.as_bytes()[..upto], mode) {
            return start + i + n;
        }
        end = start;
    }
    0
}

/// `pos` を含む行の内容終了位置（`pos` 以降で最初の改行の手前。無ければ本文末尾）
fn line_tail(buf: &TextBuffer, pos: usize) -> usize {
    let mode = buf.eol_mode();
    let len = buf.len_bytes();
    let mut at = pos.min(len);
    while at < len {
        let ci = buf.chunk_index_at(at);
        let (Some(start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
            break;
        };
        if let Some((i, _)) = find_eol_with(&text.as_bytes()[at - start..], mode) {
            return at + i;
        }
        at = start + text.len();
    }
    len
}

impl LineCursor {
    /// 行 `line` 内の位置 `pos` を求める。同一行内では `pos` を昇順に渡す。
    /// 行頭と行末は `pos` 前後の改行を探索して求める（行ごとに 1 回）
    pub(super) fn locate(&mut self, buf: &TextBuffer, line: usize, pos: usize) -> Located {
        if !(self.valid && self.line == line && self.pos <= pos) {
            // CRLF の途中（CR と LF の間）は、その CRLF で終わる行に属させる
            let inside = if pos > 0
                && buf.byte_at(pos) == Some(b'\n')
                && buf.byte_at(pos - 1) == Some(b'\r')
            {
                pos - 1
            } else {
                pos
            };
            self.valid = true;
            self.line = line;
            self.line_start = line_head(buf, inside);
            self.line_end = line_tail(buf, inside);
            self.pos = self.line_start;
            self.col = 1;
        }
        self.col += count_chars(buf, self.pos, pos);
        self.pos = pos;
        Located {
            line_start: self.line_start,
            line_end: self.line_end,
            col: self.col,
        }
    }
}

/// 結果行に載せる、一致の前後だけのウィンドウ
pub(super) struct LineWindow {
    pub(super) text: String,
    /// ウィンドウ先頭から一致開始位置までの文字数
    pub(super) anchor: usize,
    /// ウィンドウが行の左・右を切り落としているか
    pub(super) cut_left: bool,
    pub(super) cut_right: bool,
}

/// 行のうち、位置 `start` の一致の前後だけを切り出す（超長大行の全体は取り出さない）。
/// 行頭・行末でクランプする
pub(super) fn line_window(buf: &TextBuffer, at: &Located, start: usize) -> LineWindow {
    let from = buf
        .align_down(start.saturating_sub(WINDOW_LEAD_BYTES))
        .max(at.line_start);
    let to = buf
        .align_up((start + WINDOW_AFTER_BYTES).min(at.line_end))
        .min(at.line_end);
    LineWindow {
        text: buf.slice(from..to),
        anchor: count_chars(buf, from, start),
        cut_left: from > at.line_start,
        cut_right: to < at.line_end,
    }
}

/// `a..b`（文字境界）の文字数。文字列を生成せずにカウントする
fn count_chars(buf: &TextBuffer, a: usize, b: usize) -> usize {
    let mut n = 0;
    let mut pos = a;
    let mut ci = buf.chunk_index_at(a);
    while pos < b {
        let (Some(start), Some(text)) = (buf.chunk_start(ci), buf.chunk_str(ci)) else {
            break;
        };
        let end = b.min(start + text.len());
        n += text[pos - start..end - start].chars().count();
        pos = end;
        ci += 1;
    }
    n
}

impl Shared {
    /// ファイル 1 件を調べる。途中で中止されたら `None`。
    /// `parts` は、結果が `PART_BYTES` 溜まるたびに途中結果を渡すコールバック（送信失敗時は false。Grep 置換では未使用）
    fn examine(&self, file: &FoundFile, parts: &mut dyn FnMut(FileOutput) -> bool) -> Option<Item> {
        let spec = &self.spec;
        let Some(matcher) = &spec.matcher else {
            return Some(Item {
                out: spec.layout.file_name_output(&file.path),
                kind: ItemKind::Name,
            });
        };
        let size = usize::try_from(file.size).unwrap_or(usize::MAX);
        let _slot = self.gate.acquire(size, &self.cancel)?;
        // 置換時は、読み込み前のファイルスタンプを取得しておく（読み込み後に外部変更されたか判定するため）
        let read_stamp = spec
            .replace
            .as_ref()
            .and_then(|rs| disk_stamp_of(&*rs.store, &file.path));
        let text = self.read_text(&file.path);
        let (buf, code, bom) = match text? {
            Text::Body(buf, code, bom) => (buf, code, bom),
            Text::Binary => {
                return Some(Item {
                    out: FileOutput::default(),
                    kind: ItemKind::NonText,
                });
            }
            Text::Unreadable => {
                return Some(Item {
                    out: FileOutput::default(),
                    kind: ItemKind::Unreadable(file.path.clone()),
                });
            }
        };
        let label = charset_label(code, bom, spec.lang);
        let mut writer = spec.layout.file_writer(&file.path, file.place, &label);
        let Some(rs) = &spec.replace else {
            if !self.scan_file(&buf, matcher, &mut writer, parts) {
                return None;
            }
            return Some(Item {
                out: writer.finish(),
                kind: ItemKind::Checked,
            });
        };
        let cx = Cx {
            rs,
            matcher,
            kind: spec.kind,
            first_only: spec.first_only,
            window: spec.window,
            cancel: &self.cancel,
        };
        let kind = match rewrite(&cx, &file.path, &buf, code, bom, read_stamp, &mut writer) {
            Rewrite::Canceled => return None,
            Rewrite::Unchanged => ItemKind::Checked,
            Rewrite::Written { count, was_open } => ItemKind::Written {
                path: file.path.clone(),
                count,
                was_open,
            },
            Rewrite::Skipped(reason) => ItemKind::Skipped(reason, file.path.clone()),
        };
        Some(Item {
            out: writer.finish(),
            kind,
        })
    }

    /// ファイルを読み込んで本文にする。途中で中止されたら `None`
    fn read_text(&self, path: &std::path::Path) -> Option<Text> {
        // 文字コード指定が自動判定で、対象が開いている文書のファイルなら、文書の現在の文字コードで読む
        let code = self
            .spec
            .charset
            .or_else(|| self.spec.only_file.as_ref().map(|o| o.code));
        let mode = code.map_or(OpenMode::Auto, OpenMode::Code);
        match read_text_file_eol(path, mode, self.spec.eol_mode, &self.cancel) {
            TextRead::Body { buffer, code, bom } => Some(Text::Body(buffer, code, bom)),
            TextRead::NonText => Some(Text::Binary),
            TextRead::Unreadable(_) => Some(Text::Unreadable),
            TextRead::Canceled => None,
        }
    }

    /// 読み込んだ本文から結果行を生成する。中止されたら false。
    /// 該当行・該当部分では、結果が `PART_BYTES` 溜まるたびに `parts` へ渡す
    fn scan_file(
        &self,
        buf: &TextBuffer,
        matcher: &Matcher,
        w: &mut FileWriter<'_>,
        parts: &mut dyn FnMut(FileOutput) -> bool,
    ) -> bool {
        let spec = &self.spec;
        let total = buf.len_bytes();
        if total == 0 {
            return true;
        }
        // 本文が改行で終わる場合、末尾の空行は存在しないものとして数えない
        let ends_with_eol = buf.eol_len_before(total) > 0;
        let mut walker = LineWalker::new(buf);
        if spec.kind == OutputKind::UnmatchedLine {
            let mut matched: Vec<usize> = Vec::new();
            // 行に 1 件分かれば足りるため、その行の残りの一致はスキップする
            let skip = Cell::new(false);
            let end = for_each_match_skipping(
                buf,
                matcher,
                0..total,
                spec.window,
                &self.cancel,
                &skip,
                |m| {
                    if ends_with_eol && m.range.start >= total {
                        return ControlFlow::Break(());
                    }
                    let (line, _) = walker.line(m.range.start);
                    if matched.last() != Some(&line) {
                        matched.push(line);
                    }
                    skip.set(true);
                    ControlFlow::Continue(())
                },
            );
            if end == ScanEnd::Canceled {
                return false;
            }
            return self.scan_unmatched(buf, &matched, ends_with_eol, w, parts);
        }
        let part = spec.kind == OutputKind::MatchedPart;
        let mut cursor = LineCursor::default();
        let mut last_line: Option<usize> = None;
        // 現在の行の内容終了位置（これ以下から始まる一致は同一行）
        let mut same_line_until: Option<usize> = None;
        // 該当行では、行の最初の一致を出力したら残りの一致を探さない（検索エンジン側でスキップさせる）
        let skip = Cell::new(false);
        let visit = |m: &Match| {
            let start = m.range.start;
            if ends_with_eol && start >= total {
                return ControlFlow::Break(());
            }
            // 超長大行など、検索エンジン側でスキップできなかった同一行の一致は、行番号を求めずにスキップする
            if !part && same_line_until.is_some_and(|end| start <= end) {
                return ControlFlow::Continue(());
            }
            let (line, _) = walker.line(start);
            if !part && last_line == Some(line) {
                return ControlFlow::Continue(());
            }
            last_line = Some(line);
            let at = cursor.locate(buf, line, start);
            same_line_until = Some(at.line_end);
            if part {
                // 一致文字列のみ（長すぎる場合は先頭から切り出す）
                let to = buf
                    .align_up((start + WINDOW_AFTER_BYTES).min(m.range.end))
                    .min(m.range.end);
                w.add_hit_in(
                    line + 1,
                    at.col,
                    &buf.slice(start..to),
                    0,
                    false,
                    to < m.range.end,
                );
            } else {
                let win = line_window(buf, &at, start);
                w.add_hit_in(
                    line + 1,
                    at.col,
                    &win.text,
                    win.anchor,
                    win.cut_left,
                    win.cut_right,
                );
                // この行の残りの一致は不要
                skip.set(true);
            }
            if spec.first_only || (w.pending_bytes() >= PART_BYTES && !parts(w.take_part())) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let end = if part {
            for_each_match(
                buf,
                matcher,
                0..total,
                spec.window,
                false,
                &self.cancel,
                visit,
            )
        } else {
            for_each_match_skipping(
                buf,
                matcher,
                0..total,
                spec.window,
                &self.cancel,
                &skip,
                visit,
            )
        };
        end != ScanEnd::Canceled
    }

    /// 一致を含まない行を出力する。`matched` は一致を含む行番号（昇順）
    fn scan_unmatched(
        &self,
        buf: &TextBuffer,
        matched: &[usize],
        ends_with_eol: bool,
        w: &mut FileWriter<'_>,
        parts: &mut dyn FnMut(FileOutput) -> bool,
    ) -> bool {
        let lines = if ends_with_eol {
            buf.len_lines() - 1
        } else {
            buf.len_lines()
        };
        let (mut line, mut next) = (0usize, 0usize);
        while line < lines {
            if self.canceled() {
                return false;
            }
            let count = UNMATCHED_BLOCK.min(lines - line);
            for l in buf.lines_from(line, count, LINE_READ_BYTES) {
                while next < matched.len() && matched[next] < l.number {
                    next += 1;
                }
                if matched.get(next) == Some(&l.number) {
                    continue;
                }
                w.add_hit_in(l.number + 1, 1, &l.text, 0, false, l.truncated);
                if self.spec.first_only {
                    return true;
                }
                if w.pending_bytes() >= PART_BYTES && !parts(w.take_part()) {
                    return true;
                }
            }
            line += count;
        }
        true
    }
}

// ---- 集約スレッド ----

/// 結果文字列をバッファリングし、文書のイベントとして送信する
struct Sink {
    out: Sender<GrepMsg>,
    wake: Box<dyn Fn() + Send>,
    builder: Option<SegmentBuilder>,
    eol: &'static str,
    /// 結果文書本文の改行カウント方式（チャンクと長い行区間はこのモードで改行を判定する）
    eol_mode: EolMode,
    /// 未送信の結果文字列（行単位）
    text: String,
    /// 送信済み本文のバイト数
    sent: u64,
    last_flush: Instant,
    /// 受信側がまだ有効か
    alive: bool,
}

impl Sink {
    fn send(&mut self, msg: GrepMsg) {
        if self.alive && self.out.send(msg).is_err() {
            self.alive = false;
        }
        (self.wake)();
    }

    /// 溜まった文字列をチャンクにして送信する。`force` が false なら、1 チャンク分（64KB）未満は残す
    fn flush(&mut self, force: bool) {
        // 先頭から順に切り出し、送信済み分は最後に 1 回だけ削除する（都度 drain すると蓄積量が大きい場合に遅い）
        let mut sent = 0;
        loop {
            let rest = &self.text[sent..];
            let len = rest.len();
            if len == 0 || (!force && len < CHUNK_TARGET) {
                break;
            }
            let cut = if len <= CHUNK_TARGET {
                len
            } else {
                line_end_within(rest, CHUNK_TARGET, self.eol)
            };
            let piece = rest[..cut].to_string();
            sent += cut;
            self.emit(piece);
        }
        self.text.drain(..sent);
        self.last_flush = Instant::now();
    }

    fn emit(&mut self, piece: String) {
        let long = self.builder.as_mut().map(|b| b.feed(&piece));
        self.sent += piece.len() as u64;
        let read_bytes = self.sent;
        self.send(GrepMsg::Load(LoadEvent::Chunk {
            chunk: Chunk::new_with(piece, self.eol_mode),
            read_bytes,
        }));
        if let Some(long) = long.filter(|l| !l.is_empty()) {
            self.send(GrepMsg::Load(LoadEvent::LongLines(long)));
        }
    }

    /// 送信間隔を超えたら、溜まっている分をフラッシュする
    fn flush_if_due(&mut self) {
        if !self.text.is_empty() && self.last_flush.elapsed() >= FLUSH_INTERVAL {
            self.flush(true);
        }
    }
}

/// `text` の先頭 `limit` バイトに収まる最後の行末位置（行末が無ければ次の行末）
fn line_end_within(text: &str, limit: usize, eol: &str) -> usize {
    let mut at = limit.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    if let Some(i) = text[..at].rfind(eol) {
        return i + eol.len();
    }
    text[at..]
        .find(eol)
        .map_or(text.len(), |i| at + i + eol.len())
}

/// Grep 置換結果の集計
struct ReplaceTally {
    report: ReplaceReport,
    /// 書き換えた、開いているファイル（変更なし）
    reopen: Vec<PathBuf>,
}

/// 末尾に出力するスキップ理由の表示順
const SKIP_ORDER: [SkipReason; 7] = [
    SkipReason::BakFile,
    SkipReason::OpenModified,
    SkipReason::ChangedOutside,
    SkipReason::BackupFailed,
    SkipReason::Unencodable,
    SkipReason::WriteFailed,
    SkipReason::NotReopened,
];

impl ReplaceTally {
    fn new() -> Self {
        ReplaceTally {
            report: ReplaceReport {
                skipped: SKIP_ORDER
                    .iter()
                    .map(|r| (*r, PathList::default()))
                    .collect(),
                ..ReplaceReport::default()
            },
            reopen: Vec::new(),
        }
    }

    /// 1 ファイル分の結果を集計する
    fn add(&mut self, kind: &ItemKind) {
        match kind {
            ItemKind::Written {
                path,
                count,
                was_open,
            } => {
                self.report.replaced += count;
                self.report.files_written += 1;
                if *was_open {
                    self.reopen.push(path.clone());
                }
            }
            ItemKind::Skipped(reason, path) => self.skip(*reason, path.clone()),
            _ => {}
        }
    }

    fn skip(&mut self, reason: SkipReason, path: PathBuf) {
        if let Some((_, list)) = self.report.skipped.iter_mut().find(|(r, _)| *r == reason) {
            list.push(path);
        }
    }
}

/// UI スレッドが開き直しを終えるまで待機し、開き直さなかったファイルを返す。
/// UI スレッドが終了した（ウィンドウを閉じた）場合は空を返す
fn wait_reopen(sink: &Sink, reply: &Receiver<Vec<PathBuf>>) -> Vec<PathBuf> {
    loop {
        match reply.recv_timeout(POLL_INTERVAL) {
            Ok(list) => return list,
            Err(RecvTimeoutError::Timeout) if sink.alive => {}
            Err(_) => return Vec::new(),
        }
    }
}

fn aggregate(
    shared: &Shared,
    segments: Option<SegmentConfig>,
    results: &Receiver<Msg>,
    out: Sender<GrepMsg>,
    reopen_reply: &Receiver<Vec<PathBuf>>,
    wake: Box<dyn Fn() + Send>,
) {
    let spec = &shared.spec;
    let started = Instant::now();
    let file_search = spec.matcher.is_none();
    let mut sink = Sink {
        out,
        wake,
        builder: segments.map(|cfg| SegmentBuilder::new_with(cfg, spec.eol_mode)),
        eol: spec.layout.eol,
        eol_mode: spec.eol_mode,
        text: String::new(),
        sent: 0,
        last_flush: Instant::now(),
        alive: true,
    };
    sink.send(GrepMsg::Load(LoadEvent::Header {
        file_len: 0,
        code: spec.doc_code,
        bom: spec.doc_bom,
    }));
    if !spec.no_frame {
        sink.text.push_str(&heading(
            &Heading {
                query: &spec.query,
                filter: &spec.filter,
                places: &spec.layout.places,
                subfolders: spec.subfolders,
                options: spec.options,
                charset: spec.charset,
                kind: spec.kind,
                first_only: spec.first_only,
                replace_to: spec.replace.as_ref().map(|r| {
                    if r.from_clipboard {
                        ReplaceTo::Clipboard
                    } else {
                        ReplaceTo::Text(&r.to_text)
                    }
                }),
            },
            spec.lang,
            spec.layout.eol,
        ));
    }
    sink.flush(true);

    let mut tally = spec.replace.is_some().then(ReplaceTally::new);
    let mut reorder: Reorder<Item> = Reorder::new();
    // 順番待ちで未出力のファイルの途中分（順番が来たら `Item` より前に追加する）
    let mut parts: std::collections::HashMap<u64, Vec<FileOutput>> =
        std::collections::HashMap::new();
    let mut assembler = Assembler::new(&spec.layout);
    let mut summary = GrepSummary::default();
    let mut unreadable = PathList::default();
    let mut total: Option<u64> = None;
    let mut walk_unreadable = PathList::default();
    let (mut truncated, mut completed) = (false, false);
    while !shared.canceled() {
        let mut disconnected = false;
        match results.recv_timeout(FLUSH_INTERVAL) {
            Ok(Msg::Item { seq, item }) => {
                // Grep 置換では、結果を受け取った時点で集計する（並べ替え待機中に中止されても取りこぼさない）
                if let Some(t) = &mut tally {
                    t.add(&item.kind);
                }
                reorder.push(seq, item);
            }
            Ok(Msg::Part { seq, out }) => parts.entry(seq).or_default().push(out),
            Ok(Msg::Walked {
                total: t,
                summary: walked,
            }) => {
                total = Some(t);
                walk_unreadable = walked.unreadable;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => disconnected = true,
        }
        'emit: loop {
            // 次に出力する番号のファイルの途中分から先に追加する（そのファイルの最後の `Item` より前に並ぶ）
            if let Some(list) = parts.remove(&reorder.next_seq()) {
                for out in list {
                    if !truncated && !assembler.push(&mut sink.text, out) {
                        truncated = true;
                        if tally.is_none() {
                            break 'emit;
                        }
                    }
                }
            }
            let Some(item) = reorder.pop_ready() else {
                break;
            };
            match item.kind {
                ItemKind::Checked | ItemKind::Written { .. } | ItemKind::Skipped(..) => {
                    summary.files_checked += 1;
                }
                ItemKind::NonText => summary.files_non_text += 1,
                ItemKind::Unreadable(path) => unreadable.push(path),
                ItemKind::Name => {}
            }
            // Grep 置換では、結果行数が上限に達しても置換自体は継続する（結果行のみ追加しない）
            if !truncated && !assembler.push(&mut sink.text, item.out) {
                truncated = true;
                if tally.is_none() {
                    break;
                }
            }
        }
        shared.emitted.store(reorder.next_seq(), Ordering::Release);
        if truncated && tally.is_none() {
            break;
        }
        sink.flush(false);
        sink.flush_if_due();
        if total.is_some_and(|t| reorder.next_seq() >= t) {
            completed = true;
            break;
        }
        if disconnected || !sink.alive {
            break;
        }
    }
    if let Some(t) = total {
        summary.files_found = t as usize;
    }
    summary.walk_done = total.is_some();
    // 打ち切り後は他スレッドも停止させる（Grep 置換では置換自体は止めない）
    if truncated && tally.is_none() {
        shared.cancel.store(true, Ordering::Relaxed);
    }
    summary.canceled = !completed && (tally.is_some() || !truncated);
    summary.truncated = truncated;
    summary.hits = assembler.hits();
    unreadable.append(walk_unreadable);
    summary.unreadable = unreadable.total();
    if let Some(t) = &mut tally {
        // 中止時、書き戻し途中だったファイルの結果も集計する（並べ替えや結果行の追加は行わない）
        if !completed {
            let until = Instant::now() + DRAIN_LIMIT;
            while Instant::now() < until {
                match results.recv_timeout(POLL_INTERVAL) {
                    Ok(Msg::Item { item, .. }) => {
                        t.add(&item.kind);
                        summary.files_checked += 1;
                    }
                    Ok(Msg::Part { .. } | Msg::Walked { .. }) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        // 書き換えた開いているファイルを UI スレッドが開き直すのを待ち、開き直さなかったファイルをカウントする
        if !t.reopen.is_empty() && sink.alive {
            sink.send(GrepMsg::Reopen(std::mem::take(&mut t.reopen)));
            for path in wait_reopen(&sink, reopen_reply) {
                t.skip(SkipReason::NotReopened, path);
            }
        }
        summary.replaced = t.report.replaced;
        summary.files_written = t.report.files_written;
        summary.skipped = t.report.skipped.iter().map(|(_, l)| l.total()).sum();
    }
    summary.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if !spec.no_frame {
        let tail = trailer(
            &Trailer {
                hits: summary.hits,
                elapsed_ms: summary.elapsed_ms,
                canceled: summary.canceled,
                truncated,
                files_checked: if file_search {
                    0
                } else {
                    summary.files_checked
                },
                files_non_text: summary.files_non_text,
                unreadable: &unreadable,
                replace: tally.as_ref().map(|t| &t.report),
            },
            spec.lang,
            spec.layout.eol,
        );
        sink.text.push_str(&tail);
    }
    sink.flush(true);
    if let Some(long) = sink.builder.as_mut().map(SegmentBuilder::finish)
        && !long.is_empty()
    {
        sink.send(GrepMsg::Load(LoadEvent::LongLines(long)));
    }
    let done = ReadSummary {
        bom: spec.doc_bom,
        bytes: sink.sent,
        ..ReadSummary::default()
    };
    sink.send(GrepMsg::Load(LoadEvent::Done(done)));
    sink.send(GrepMsg::Finished(summary));
}

#[cfg(test)]
#[path = "../../../../test/search/unit/grep/run/tests.rs"]
mod tests;
