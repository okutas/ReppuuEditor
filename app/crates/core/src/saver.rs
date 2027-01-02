//! バックグラウンドスレッドでの保存。
//! スナップショット(`TextBuffer` の複製。チャンクは共有されるので軽い)だけを受け取って書き出すため、
//! 保存中も文書を編集できる。進捗と結果はチャネルで UI スレッドへ送り、`wake` で通知する。
//!
//! 手順: リンクを実体に解決 → 読み取り専用なら保存しない → 同じフォルダの一時ファイルへ書く →
//! `FlushFileBuffers` → 置き換え(`FileStore::replace`)。ハードリンクが2つ以上ある、または一時ファイルを
//! 作れないときは、バックアップを取ってから元のファイルへ直接上書きする。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reppuu_encoding::{CharCode, Encoder, scan_unmappable};
use reppuu_lang::{Id, trf};
use reppuu_platform::{DiskStamp, FileHold, FileStore, ShareMode};

use crate::backup::{BackupOptions, BackupPlan, CopyFailure, plan_backup, write_backup};
use crate::buffer::TextBuffer;

/// 保存リクエスト
#[derive(Clone, Debug)]
pub struct SaveParams {
    /// 保存先(リンクの解決の前)
    pub path: PathBuf,
    /// 書き出す本文(開始時点のスナップショット。内部の本文は UTF-8)
    pub snapshot: TextBuffer,
    /// 書き出す文字コード。チャンクごとにエンコードして書く(改行は変換しない)
    pub code: CharCode,
    /// 先頭に BOM を付けるか(BOM を付けられない文字コードでは付けない)
    pub bom: bool,
    /// 置換前に元ファイルをコピーするバックアップ指定(`None` または新規保存時は作成しない)
    pub backup: Option<BackupOptions>,
}

/// 保存すると失われる文字(書き出す文字コードで表せない文字)の情報
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LossInfo {
    /// 表せない文字の数
    pub count: u64,
    /// 最初の1つの、本文の先頭からのバイト位置と、その文字
    pub first_pos: usize,
    pub first_char: char,
}

/// `LossInfo` 通知に対する UI からの応答
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveAnswer {
    /// 表せない文字を「?」にして保存する(バックアップの確認では、作って保存する)
    Continue,
    /// 保存しない
    Stop,
    /// バックアップの確認で、バックアップを作らずに保存する
    SkipBackup,
}

/// バックアップを写す前の確認への、答え
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupReply {
    /// 作って保存する
    Make,
    /// 作らずに保存する
    Skip,
    /// 保存しない
    Cancel,
}

/// 保存処理中にバックアップに関する確認・通知を UI とやり取りするコールバック群
pub struct BackupIo<'a> {
    /// 写す前の確認。元のファイルとバックアップのパスを見せる
    pub confirm: &'a mut dyn FnMut(&Path, &Path) -> BackupReply,
    /// バックアップを作れなかったとき、バックアップなしで上書きを続けるか。引数は原因
    pub failed: &'a mut dyn FnMut(&str) -> bool,
    /// ごみ箱へ送れなかった(バックアップは残っている)
    pub recycle_failed: &'a mut dyn FnMut(&Path),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveErrorKind {
    /// 読み取り専用の属性がある(属性は外さない)
    ReadOnly,
    /// そのほか(権限、ロック、容量、ネットワークなど)。原因は `reason`
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveError {
    pub kind: SaveErrorKind,
    /// OS が返した原因の文
    pub reason: String,
    /// 直接上書きの途中で失敗したときに残したバックアップ
    pub backup: Option<PathBuf>,
    /// 置き換えに失敗して保存先が無くなったときに残した、編集した内容の一時ファイル
    pub kept: Option<PathBuf>,
}

/// 保存スレッドへ渡す自プロセスのファイルロック情報
pub struct SaveHold {
    /// 現在保持しているファイルロック(保存先と同一ファイルの場合のみ。置換直前に解放する)
    pub held: Option<Box<dyn FileHold>>,
    /// 保存後に保存先をロックする場合の共有モード(ロックしないなら `None`)
    pub after: Option<ShareMode>,
}

/// 保存完了後のファイルロック結果
#[derive(Debug)]
pub struct HoldOutcome {
    /// 保持しているファイルロック(未保持なら `None`)
    pub hold: Option<Box<dyn FileHold>>,
    /// 再ロックを試みたが失敗した
    pub failed: bool,
}

/// 保存スレッドから UI スレッドへ送る通知
#[derive(Debug)]
pub enum SaveEvent {
    /// 本文(内部の UTF-8)を書いた量(バイト)と、全体
    Progress {
        written: u64,
        total: u64,
    },
    /// 保存先の文字コードで表せない文字がある。UI の応答(`SaveHandle::answer`)待ち
    Loss(LossInfo),
    /// 保存先ファイルが保持しているスタンプと異なる(外部で書き換えられた)。UI の応答(`SaveHandle::answer`)待ち
    Changed,
    /// バックアップ作成前の確認。UI の応答(`SaveHandle::answer`)待ち(`Continue`=作成、`SkipBackup`=省略して保存、`Stop`=中止)
    BackupConfirm {
        source: PathBuf,
        backup: PathBuf,
    },
    /// バックアップ作成に失敗した。バックアップなしで続行するか UI の応答(`Continue` / `Stop`)待ち
    BackupFailed {
        reason: String,
    },
    /// 作ったバックアップをごみ箱へ送れなかった(バックアップは残っている)。答えは要らない
    BackupRecycleFailed(PathBuf),
    /// 保存完了直前に 1 回送信するファイルロックの引き継ぎ結果(`Done`・`Failed`・`Cancelled` より前に届く)
    Hold(HoldOutcome),
    /// 保存できた。`path` は実際に書いたパス(リンクを解決したあと)、`stamp` は書き終えたファイルの印
    Done {
        path: PathBuf,
        stamp: Option<DiskStamp>,
    },
    Failed(SaveError),
    /// 中止された(元のファイルはそのまま)
    Cancelled,
}

#[derive(Debug)]
pub enum SaveFailure {
    Cancelled,
    Error(SaveError),
}

fn failed(reason: impl ToString) -> SaveFailure {
    SaveFailure::Error(SaveError {
        kind: SaveErrorKind::Failed,
        reason: reason.to_string(),
        backup: None,
        kept: None,
    })
}

/// 表せない文字を先頭から走査する(チャンクごとに中断フラグを確認)。
/// UTF-8・UTF-16 も検査する(U+100000 以上の「そのほか」の補助私用領域 B の文字は、どの文字コードでも
/// 「?」になる。F4 のバイトだけを見る軽い検査)。退避した文字は数えない
fn find_loss(p: &SaveParams, cancel: &AtomicBool) -> Result<Option<LossInfo>, SaveFailure> {
    let mut count = 0u64;
    let mut first = None;
    let mut base = 0usize;
    for chunk in p.snapshot.chunks() {
        if cancel.load(Ordering::Relaxed) {
            return Err(SaveFailure::Cancelled);
        }
        let r = scan_unmappable(p.code, chunk.as_str());
        if first.is_none()
            && let Some((off, c)) = r.first
        {
            first = Some((base + off, c));
        }
        count += r.count;
        base += chunk.len();
    }
    Ok(first.map(|(first_pos, first_char)| LossInfo {
        count,
        first_pos,
        first_char,
    }))
}

/// 本文を書く。BOM、チャンクの順にエンコードして書く(全体を一度に変換するバッファは作らない)。
/// チャンクごとに中止の印と進捗を見る。進捗は本文(内部の UTF-8)の書いたバイト数
fn write_body(
    file: &mut File,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), SaveFailure> {
    let total = p.snapshot.len_bytes() as u64;
    let mut enc = Encoder::new(p.code, p.bom);
    let mut out: Vec<u8> = Vec::with_capacity(crate::chunk::CHUNK_MAX + 16);
    // 書いたバイト数(ファイルに出したもの)
    let mut written = 0u64;
    let mut read = 0u64;
    // 先頭の BOM(あれば)を出す
    enc.encode("", false, &mut out);
    let emit = |file: &mut File, bytes: &[u8], written: &mut u64| -> Result<(), SaveFailure> {
        file.write_all(bytes).map_err(failed)?;
        *written += bytes.len() as u64;
        Ok(())
    };
    emit(file, &out, &mut written)?;
    progress(read, total);
    let utf8 = p.code == CharCode::Utf8;
    for chunk in p.snapshot.chunks() {
        if cancel.load(Ordering::Relaxed) {
            return Err(SaveFailure::Cancelled);
        }
        let text = chunk.as_str();
        if utf8 && !text.as_bytes().contains(&0xF4) {
            // U+100000 以上の文字(退避した文字など)が無い UTF-8 は、変換せずにそのまま書く
            emit(file, text.as_bytes(), &mut written)?;
        } else {
            out.clear();
            enc.encode(text, false, &mut out);
            emit(file, &out, &mut written)?;
        }
        read += text.len() as u64;
        progress(read, total);
    }
    // 最後の入力(JIS は ASCII の状態に戻す)
    out.clear();
    enc.encode("", true, &mut out);
    emit(file, &out, &mut written)?;
    Ok(())
}

/// 保存処理中のバックアップ手順。事前に計画・確認(`prepare`)し、一時ファイル書き込み後・置換前に
/// コピー(`run`)し、置換後にごみ箱へ移動(`finish`)する
struct BackupStep<'a> {
    /// 作ると決まった計画(作らないなら None)
    plan: Option<BackupPlan>,
    io: Option<BackupIo<'a>>,
    /// 本文の大きさ(進み具合の計算用。写した分は、これの後ろに足す)
    body_total: u64,
    /// 写し終えた
    made: bool,
    /// 本文書き込みより先にバックアップをコピーする経路(直接上書き)か。進捗が後退しないようコピーを前半に配分する
    lead: bool,
    /// 進み具合の本文の分に足す値(直接上書きで写し終えたあとは、写した大きさ)
    offset: std::rc::Rc<std::cell::Cell<u64>>,
}

impl<'a> BackupStep<'a> {
    /// 計画を立て、必要なら確認する。保存先が無いとき・指示が無いときは何もしない。
    /// 名前が正しくない・確認で保存をやめたときは `Cancelled`
    fn prepare(
        store: &dyn FileStore,
        p: &SaveParams,
        target: &Path,
        existed: bool,
        io: Option<BackupIo<'a>>,
        offset: std::rc::Rc<std::cell::Cell<u64>>,
    ) -> Result<Self, SaveFailure> {
        let mut step = Self {
            plan: None,
            io,
            body_total: p.snapshot.len_bytes() as u64,
            made: false,
            lead: false,
            offset,
        };
        let Some(opts) = &p.backup else {
            return Ok(step);
        };
        if !existed {
            return Ok(step);
        }
        let previous = store
            .disk_stamp(target)
            .ok()
            .flatten()
            .and_then(|s| s.modified);
        match plan_backup(store, opts, target, previous, std::time::SystemTime::now()) {
            Err(e) => {
                if step.ask_failed(&e.0) {
                    Ok(step)
                } else {
                    Err(SaveFailure::Cancelled)
                }
            }
            Ok(plan) => {
                let reply = match step.io.as_mut() {
                    Some(io) if opts.confirm => (io.confirm)(target, &plan.path),
                    _ => BackupReply::Make,
                };
                match reply {
                    BackupReply::Make => step.plan = Some(plan),
                    BackupReply::Skip => {}
                    BackupReply::Cancel => return Err(SaveFailure::Cancelled),
                }
                Ok(step)
            }
        }
    }

    /// 作れなかったことを尋ねる。バックアップなしで続けるなら true(問い合わせ先が無ければ続けない)
    fn ask_failed(&mut self, reason: &str) -> bool {
        match self.io.as_mut() {
            Some(io) => (io.failed)(reason),
            None => false,
        }
    }

    /// 写す分の大きさ(進み具合の全体に足す)
    fn extra(&self) -> u64 {
        self.plan.as_ref().map_or(0, |p| p.source_len)
    }

    /// 写す。作れなければ、続けるかを尋ねる(続けないなら `Cancelled`)
    fn run(
        &mut self,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        release: &mut dyn FnMut(),
    ) -> Result<(), SaveFailure> {
        let Some(plan) = self.plan.as_ref() else {
            return Ok(());
        };
        let body = self.body_total;
        let extra = plan.source_len;
        // 本文より先に写すときは、写した分を 0 から。あとに写すときは、本文を書いた分の後ろに続ける
        let (lead, first) = (self.lead, if self.lead { 0 } else { body });
        if lead {
            self.offset.set(0);
        }
        let result = write_backup(
            plan,
            cancel,
            &mut |copied| progress(first + copied, body),
            release,
        );
        if lead {
            self.offset.set(extra);
        }
        match result {
            Ok(()) => {
                self.made = true;
                Ok(())
            }
            Err(CopyFailure::Cancelled) => Err(SaveFailure::Cancelled),
            Err(CopyFailure::Failed(reason)) => {
                if self.ask_failed(&reason) {
                    self.plan = None;
                    Ok(())
                } else {
                    Err(SaveFailure::Cancelled)
                }
            }
        }
    }

    /// 置き換えたあと。ごみ箱へ送る指示があれば送る(送れなくても保存は成功)
    fn finish(&mut self, store: &dyn FileStore) {
        if !self.made {
            return;
        }
        let Some(plan) = &self.plan else {
            return;
        };
        if plan.recycle
            && store.recycle(&plan.path).is_err()
            && let Some(io) = self.io.as_mut()
        {
            (io.recycle_failed)(&plan.path);
        }
    }
}

/// 保存の途中で続ける、外部での書き換えの確かめ。比べる相手は、前に確かめたときに見た印
struct StampGuard<'a> {
    /// 前に確かめたときに見た印
    last: DiskStamp,
    ask: &'a mut dyn FnMut() -> bool,
}

impl<'a> StampGuard<'a> {
    fn new(check: ExternalCheck<'a>) -> Self {
        Self {
            last: check.expect,
            ask: check.ask,
        }
    }

    /// 今の印を `last` と比べる。違えば `ask` で尋ね、続けないなら false。見た印は次の相手にする(同じ変更で 2 度尋ねない)。
    /// 印を取れない・書き出し先が無いときは、尋ねず、相手も替えない
    fn recheck(&mut self, store: &dyn FileStore, target: &Path) -> bool {
        let Ok(Some(now)) = store.disk_stamp(target) else {
            return true;
        };
        let differs = now.content_differs(&self.last);
        self.last = now;
        !differs || (self.ask)()
    }
}

/// 外部変更チェックが有効なら再確認する。中止時は `Cancelled`
fn recheck_external(
    guard: &mut Option<StampGuard<'_>>,
    store: &dyn FileStore,
    target: &Path,
) -> Result<(), SaveFailure> {
    match guard {
        Some(g) => {
            if g.recheck(store, target) {
                Ok(())
            } else {
                Err(SaveFailure::Cancelled)
            }
        }
        None => Ok(()),
    }
}

/// 一時ファイルへ書いて置き換える(通常の手順)
#[allow(clippy::too_many_arguments)]
fn save_via_temp(
    store: &dyn FileStore,
    p: &SaveParams,
    target: &Path,
    existed: bool,
    mut file: File,
    temp: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    release: &mut dyn FnMut(),
    backup: &mut BackupStep<'_>,
    guard: &mut Option<StampGuard<'_>>,
) -> Result<(), SaveFailure> {
    let remove_temp = || {
        let _ = std::fs::remove_file(temp);
    };
    let written = write_body(&mut file, p, cancel, progress).and_then(|()| {
        // ディスクへの反映を待つ(Windows では FlushFileBuffers)
        file.sync_all().map_err(failed)
    });
    drop(file);
    if let Err(e) = written {
        remove_temp();
        return Err(e);
    }
    // バックアップを写す前に、外部で書き換えられていないかを確かめ直す
    if let Err(e) = recheck_external(guard, store, target) {
        remove_temp();
        return Err(e);
    }
    // 元のファイルのバックアップ(書き終えたあと、置き換える前)
    if let Err(e) = backup.run(cancel, progress, release) {
        remove_temp();
        return Err(e);
    }
    // 置き換えを始めたら、もう中止できない。その直前が最後の機会
    if cancel.load(Ordering::Relaxed) {
        remove_temp();
        return Err(SaveFailure::Cancelled);
    }
    // 置き換える直前に、もう一度確かめ直す
    if let Err(e) = recheck_external(guard, store, target) {
        remove_temp();
        return Err(e);
    }
    // 置換直前に自プロセスのファイルロックを解除する(置換には他ハンドルが閉じていなければならない)
    release();
    if let Err(e) = store.replace(temp, target) {
        // 元のファイルがあったのに、保存先が無くなっている(置き換えの途中で失敗し、戻せなかった)ときは、
        // 編集した内容の入った一時ファイルが最後の砦なので、消さずに残して場所を通知する
        if existed && std::fs::symlink_metadata(target).is_err() {
            return Err(SaveFailure::Error(SaveError {
                kind: SaveErrorKind::Failed,
                reason: e.to_string(),
                backup: None,
                kept: Some(temp.to_path_buf()),
            }));
        }
        remove_temp();
        return Err(failed(e));
    }
    Ok(())
}

/// バックアップの中身を、保存先に書き戻す。書き込みと同じく、保存先を開き直して(write + truncate)中身を書くので、
/// ファイルの同一性(ハードリンク)と属性(隠し・システム)は保たれる
fn restore_from_backup(backup: &Path, target: &Path) -> std::io::Result<()> {
    let mut src = File::open(backup)?;
    let mut dst = OpenOptions::new().write(true).truncate(true).open(target)?;
    std::io::copy(&mut src, &mut dst)?;
    dst.sync_all()
}

/// バックアップを取ってから、元のファイルへ直接上書きする(ハードリンクがあるとき、一時ファイルを作れないとき)。
/// 中止したら、バックアップから元に戻す。書き込みに失敗したら、バックアップを残して場所を通知する
#[allow(clippy::too_many_arguments)]
fn save_in_place(
    store: &dyn FileStore,
    p: &SaveParams,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    release: &mut dyn FnMut(),
    backup_step: &mut BackupStep<'_>,
    guard: &mut Option<StampGuard<'_>>,
) -> Result<(), SaveFailure> {
    // 利用者のバックアップを写す前に、外部で書き換えられていないかを確かめ直す
    recheck_external(guard, store, target)?;
    // バックアップを取り、書き込み用に開く前に、自分の押さえを外す
    release();
    // 利用者のバックアップ(ここで取る退避とは別)
    backup_step.run(cancel, progress, release)?;
    let dir = store.backup_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| failed(trf(Id::ErrSaveBackupDir, &[&e.to_string()])))?;
    let name = target
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().into_owned());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let backup = dir.join(format!("{name}.{stamp:x}.bak"));
    std::fs::copy(target, &backup)
        .map_err(|e| failed(trf(Id::ErrSaveBackupCopy, &[&e.to_string()])))?;
    let discard_backup = || {
        let _ = std::fs::remove_file(&backup);
    };
    // 書き込み用に開く直前に、もう一度確かめ直す(まだ何も書き換えていない)
    if let Err(e) = recheck_external(guard, store, target) {
        discard_backup();
        return Err(e);
    }
    let mut file = match OpenOptions::new().write(true).truncate(true).open(target) {
        Ok(f) => f,
        Err(e) => {
            // まだ何も書き換えていない
            discard_backup();
            return Err(failed(e));
        }
    };
    let written =
        write_body(&mut file, p, cancel, progress).and_then(|()| file.sync_all().map_err(failed));
    drop(file);
    match written {
        Ok(()) => {
            discard_backup();
            Ok(())
        }
        Err(SaveFailure::Cancelled) => match restore_from_backup(&backup, target) {
            Ok(()) => {
                discard_backup();
                Err(SaveFailure::Cancelled)
            }
            Err(e) => Err(SaveFailure::Error(SaveError {
                kind: SaveErrorKind::Failed,
                reason: trf(Id::ErrSaveRestoreAfterCancel, &[&e.to_string()]),
                backup: Some(backup),
                kept: None,
            })),
        },
        Err(SaveFailure::Error(mut e)) => {
            e.backup = Some(backup);
            Err(SaveFailure::Error(e))
        }
    }
}

/// 保存を行う(呼び出したスレッドで)。成功したら、実際に書いたパスを返す。
/// 表せない文字があっても確認せず、「?」にして書く(確認が要るときは `write_file_with`)
pub fn write_file(
    store: &dyn FileStore,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, SaveFailure> {
    write_file_with(store, p, cancel, progress, &mut |_| true)
}

/// `write_file` の、表せない文字の確認つき版。保存する文字コードで表せない文字があれば、書き出す前に
/// `ask` を呼ぶ(読み取り専用の確認の後)。`ask` が false を返したら、保存しない(`Cancelled`)
pub fn write_file_with(
    store: &dyn FileStore,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    ask: &mut dyn FnMut(&LossInfo) -> bool,
) -> Result<PathBuf, SaveFailure> {
    write_file_checked(store, p, cancel, progress, ask, None)
}

/// 外部変更の検証設定。書き出し前に `expect` と比較し、保存途中(バックアップ前・置換直前。
/// 直接上書き時は書き込みオープン直前)にも前回確認したスタンプと再比較する
pub struct ExternalCheck<'a> {
    /// 覚えているファイルの印(最初の確かめの相手)
    pub expect: DiskStamp,
    /// 今のファイルが比べる相手(最初は `expect`、以降は前に確かめたときに見た印)と違うとき、書き続けるかを尋ねる
    /// (false なら保存しない)
    pub ask: &'a mut dyn FnMut() -> bool,
}

/// `write_file_with` に、外部書き換えの確かめを足したもの。書き出す前(読み取り専用確認の後、表せない文字の検査の前)に
/// 確かめ、保存の途中(バックアップを写す前・置き換える直前。直接上書きでは書き込み用に開く直前)にも、
/// 前に見た印と比べて確かめ直す。書き出す先のファイルが無いときは、確かめない
pub fn write_file_checked(
    store: &dyn FileStore,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    ask: &mut dyn FnMut(&LossInfo) -> bool,
    check: Option<ExternalCheck<'_>>,
) -> Result<PathBuf, SaveFailure> {
    write_file_released(store, p, cancel, progress, ask, check, &mut || {})
}

/// `write_file_checked` に、置き換え直前(直接上書き時はバックアップ取得前)に呼ぶ `release` を追加したもの
/// (自プロセスのファイルロック解除用)
pub fn write_file_released(
    store: &dyn FileStore,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    ask: &mut dyn FnMut(&LossInfo) -> bool,
    check: Option<ExternalCheck<'_>>,
    release: &mut dyn FnMut(),
) -> Result<PathBuf, SaveFailure> {
    write_file_backed(store, p, cancel, progress, ask, check, release, None)
}

/// `write_file_released` に、バックアップの問い合わせ先 `backup_io` を足したもの。
/// `p.backup` があり、保存先がすでにあれば、表せない文字の確認のあと(本文を書き出す前)に名前を決めて、必要なら確認し、
/// 一時ファイルへ書き終えたあと・置き換える前に元のファイルを写す。`backup_io` が None のときは、確認せずに作り、
/// 作れなければ保存しない
#[allow(clippy::too_many_arguments)]
pub fn write_file_backed(
    store: &dyn FileStore,
    p: &SaveParams,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    ask: &mut dyn FnMut(&LossInfo) -> bool,
    check: Option<ExternalCheck<'_>>,
    release: &mut dyn FnMut(),
    backup_io: Option<BackupIo<'_>>,
) -> Result<PathBuf, SaveFailure> {
    let target = store.resolve_link(&p.path).map_err(failed)?;
    let info = store.file_info(&target).map_err(failed)?;
    if info.is_some_and(|i| i.read_only) {
        return Err(SaveFailure::Error(SaveError {
            kind: SaveErrorKind::ReadOnly,
            reason: String::new(),
            backup: None,
            kept: None,
        }));
    }
    // 外部での書き換えの確かめ。保存の途中でも、前に見た印と比べて確かめ直す
    let mut guard = check.map(StampGuard::new);
    recheck_external(&mut guard, store, &target)?;
    // 表せない文字の検査は、書き出しの前に(100MB でも UI を止めないよう、保存のスレッドで行う)
    let loss = find_loss(p, cancel)?;
    if let Some(loss) = loss
        && !ask(&loss)
    {
        return Err(SaveFailure::Cancelled);
    }
    // バックアップ: 名前を決めて、必要なら確認する(本文を書き出す前)
    let offset = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let mut backup =
        BackupStep::prepare(store, p, &target, info.is_some(), backup_io, offset.clone())?;
    // 進み具合は、本文を書く分に、バックアップを写す分を足したものを全体にする
    // (直接上書きの形では、写すのが先なので、本文の分に写した大きさを足して、戻らないようにする)
    let extra = backup.extra();
    let mut progress =
        move |written: u64, total: u64| progress(written + offset.get(), total + extra);
    // ハードリンクが2つ以上あると、置き換えでリンクが切れる
    if info.is_some_and(|i| i.hard_links >= 2) {
        backup.lead = true;
        save_in_place(
            store,
            p,
            &target,
            cancel,
            &mut progress,
            release,
            &mut backup,
            &mut guard,
        )?;
        backup.finish(store);
        return Ok(target);
    }
    match store.create_temp(&target) {
        Ok((file, temp)) => save_via_temp(
            store,
            p,
            &target,
            info.is_some(),
            file,
            &temp,
            cancel,
            &mut progress,
            release,
            &mut backup,
            &mut guard,
        )?,
        // 一時ファイルを作れない(フォルダに書けないなど)。元のファイルがあれば、直接上書きを試す
        Err(_) if info.is_some() => {
            backup.lead = true;
            save_in_place(
                store,
                p,
                &target,
                cancel,
                &mut progress,
                release,
                &mut backup,
                &mut guard,
            )?;
        }
        Err(e) => return Err(failed(e)),
    }
    backup.finish(store);
    Ok(target)
}

/// 実行中の保存
pub struct SaveHandle {
    /// 保存先として指示されたパス(リンクの解決の前)
    pub path: PathBuf,
    pub events: Receiver<SaveEvent>,
    cancel: Arc<AtomicBool>,
    /// `SaveEvent::Loss` への答えを送る
    answers: Sender<SaveAnswer>,
    thread: Option<JoinHandle<()>>,
}

impl SaveHandle {
    /// 保存を開始する。`wake` は通知をチャネルへ送った後に呼ばれる(別スレッドから呼び出される)
    pub fn start(
        params: SaveParams,
        store: Arc<dyn FileStore>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        Self::start_checked(params, store, wake, None)
    }

    /// `expect` があれば、書く前に今のファイルの印と比べ、違えば `SaveEvent::Changed` で尋ねる
    /// (`SaveHandle::answer` に `Continue` を返すと書き続け、`Stop` なら保存しない)
    pub fn start_checked(
        params: SaveParams,
        store: Arc<dyn FileStore>,
        wake: impl Fn() + Send + 'static,
        expect: Option<DiskStamp>,
    ) -> Self {
        Self::start_held(params, store, wake, expect, None)
    }

    /// `start_checked` に自プロセスのファイルロック受け渡しを追加したもの。ロックは置換直前に解放し、保存後に再ロックして
    /// `SaveEvent::Hold` で返す
    pub fn start_held(
        params: SaveParams,
        store: Arc<dyn FileStore>,
        wake: impl Fn() + Send + 'static,
        expect: Option<DiskStamp>,
        hold: Option<SaveHold>,
    ) -> Self {
        let (tx, rx) = channel();
        let (answers, answer_rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let path = params.path.clone();
        let thread = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                run(
                    &params, &*store, &tx, &answer_rx, &cancel, &wake, expect, hold,
                );
            })
        };
        Self {
            path,
            events: rx,
            cancel,
            answers,
            thread: Some(thread),
        }
    }

    /// `SaveEvent::Loss` に答える。保存のスレッドは、答えが来るまで待っている
    pub fn answer(&self, a: SaveAnswer) {
        let _ = self.answers.send(a);
    }

    /// 中止を伝える(スレッドは次のチャンクの前に止まる)
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for SaveHandle {
    fn drop(&mut self) {
        // ドロップ時は中止を要求するだけで終了を待たない
        self.cancel();
        drop(self.thread.take());
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    params: &SaveParams,
    store: &dyn FileStore,
    tx: &Sender<SaveEvent>,
    answers: &Receiver<SaveAnswer>,
    cancel: &AtomicBool,
    wake: &dyn Fn(),
    expect: Option<DiskStamp>,
    hold: Option<SaveHold>,
) {
    let send = |ev: SaveEvent| {
        let _ = tx.send(ev);
        wake();
    };
    // UI の答えを待つ(待つ間も、中止の印は見る)。中止された・UI 側が捨てられたときは None
    let wait_choice = || -> Option<SaveAnswer> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            match answers.recv_timeout(Duration::from_millis(50)) {
                Ok(a) => return Some(a),
                Err(RecvTimeoutError::Timeout) => {}
                // UI 側が捨てられた
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    };
    // 続けてよければ true
    let wait_answer = || wait_choice() == Some(SaveAnswer::Continue);
    // 進捗はパーセンテージが変わったときだけ通知する
    let mut last_pct = u64::MAX;
    let mut progress = |written: u64, total: u64| {
        let pct = (written * 100).checked_div(total).unwrap_or(100);
        if pct != last_pct {
            last_pct = pct;
            send(SaveEvent::Progress { written, total });
        }
    };
    // 表現できない文字がある: UI に通知して応答を待つ(待機中も中止フラグを確認する)
    let mut ask = |loss: &LossInfo| -> bool {
        send(SaveEvent::Loss(*loss));
        wait_answer()
    };
    // 保存先が外部で変更されている: UI に通知して応答を待つ
    let mut ask_changed = || -> bool {
        send(SaveEvent::Changed);
        wait_answer()
    };
    let check = expect.map(|expect| ExternalCheck {
        expect,
        ask: &mut ask_changed,
    });
    // バックアップ作成前の確認、作成失敗時の確認、ごみ箱移動失敗の通知
    let mut backup_confirm = |source: &Path, backup: &Path| -> BackupReply {
        send(SaveEvent::BackupConfirm {
            source: source.to_path_buf(),
            backup: backup.to_path_buf(),
        });
        match wait_choice() {
            Some(SaveAnswer::Continue) => BackupReply::Make,
            Some(SaveAnswer::SkipBackup) => BackupReply::Skip,
            _ => BackupReply::Cancel,
        }
    };
    let mut backup_failed = |reason: &str| -> bool {
        send(SaveEvent::BackupFailed {
            reason: reason.to_string(),
        });
        wait_answer()
    };
    let mut backup_recycle_failed = |path: &Path| {
        send(SaveEvent::BackupRecycleFailed(path.to_path_buf()));
    };
    let backup_io = params.backup.is_some().then_some(BackupIo {
        confirm: &mut backup_confirm,
        failed: &mut backup_failed,
        recycle_failed: &mut backup_recycle_failed,
    });
    // 自プロセスのファイルロック: 解除期間を短くするため置換直前に解放する
    let (mut held, after) = match hold {
        Some(h) => (h.held, h.after),
        None => (None, None),
    };
    let had_hold = held.is_some();
    let mut release = || drop(held.take());
    let result = write_file_backed(
        store,
        params,
        cancel,
        &mut progress,
        &mut ask,
        check,
        &mut release,
        backup_io,
    );
    // 再ロック: 成功時は保存先を、失敗時でもロック解除済みなら元ファイルを再ロックする。失敗時は通知する
    let hold_path = match &result {
        Ok(path) => Some(path.clone()),
        Err(_) => store.resolve_link(&params.path).ok(),
    };
    let outcome = if held.is_some() {
        HoldOutcome {
            hold: held.take(),
            failed: false,
        }
    } else if let (Some(mode), Some(path)) = (after, hold_path)
        && (result.is_ok() || had_hold)
    {
        match store.hold(&path, mode) {
            Ok(hold) => HoldOutcome {
                hold: Some(hold),
                failed: false,
            },
            Err(_) => HoldOutcome {
                hold: None,
                failed: true,
            },
        }
    } else {
        HoldOutcome {
            hold: None,
            failed: false,
        }
    };
    send(SaveEvent::Hold(outcome));
    match result {
        Ok(path) => {
            let stamp = store.disk_stamp(&path).ok().flatten();
            send(SaveEvent::Done { path, stamp });
        }
        Err(SaveFailure::Cancelled) => send(SaveEvent::Cancelled),
        Err(SaveFailure::Error(e)) => send(SaveEvent::Failed(e)),
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/saver/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../test/core/unit/saver/backup_tests.rs"]
mod backup_tests;
