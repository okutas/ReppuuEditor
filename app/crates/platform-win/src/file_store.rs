//! 保存の OS 依存部分: リンクの解決、ファイルの状態、一時ファイル、置き換え

use std::ffi::{OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use reppuu_lang::{Id, tr, trf};
use reppuu_platform::{
    DiskStamp, FileHold, FileId, FileInfo, FileStore, LaunchFailure, LaunchSpec, LocalTime,
    PlatformError, Result, ShareMode,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_NO_ASSOCIATION, FILETIME, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_READONLY, FILE_FLAGS_AND_ATTRIBUTES, FILE_ID_INFO, FileIdInfo,
    FileTimeToLocalFileTime, GetDriveTypeW, GetFileAttributesW, GetFileInformationByHandle,
    GetFileInformationByHandleEx, MOVE_FILE_FLAGS, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    REPLACE_FILE_FLAGS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW, SetFileAttributesW,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    ASSOCF_IS_PROTOCOL, ASSOCSTR_PROGID, AssocQueryStringW, FO_DELETE, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SE_ERR_NOASSOC, SEE_MASK_CLASSNAME,
    SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HRESULT, PCWSTR, PWSTR};

use crate::wide::{path_wide, to_wide};

/// `GetDriveTypeW` が返す、リムーバブルのドライブの値
const DRIVE_TYPE_REMOVABLE: u32 = 2;
/// 固定ディスクの値
const DRIVE_TYPE_FIXED: u32 = 3;
/// FILETIME の起点(1601-01-01)から UNIX 時刻の起点(1970-01-01)までの秒数
const FILETIME_UNIX_EPOCH_SECS: u64 = 11_644_473_600;
/// 1 秒の FILETIME の刻み(100ns)の数
const TICKS_PER_SEC: u64 = 10_000_000;

/// 属性だけを読む権限(データへのアクセスではないので、ほかのアプリが排他で開いていても開ける)
const FILE_READ_ATTRIBUTES: u32 = 0x0080;
/// 読み・書き・削除の共有
const SHARE_ALL: u32 = 0x7;
/// 読みだけの共有
const SHARE_READ: u32 = 0x1;
/// 書き込み用に開けない理由(アクセス拒否・共有違反・ロック違反)の OS のエラー番号
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

/// ファイルのロック保持ハンドル(開いたままの File。ドロップ時に閉じる)
#[derive(Debug)]
struct WinHold(#[allow(dead_code)] File);

impl FileHold for WinHold {}
/// 64 ビットの番号しか取れなかったときの、ボリュームの番号に立てる印(128 ビットの取り方の値と混ざらないように)
const LEGACY_VOLUME_BIT: u64 = 1 << 63;
/// 一時ファイルの名前の頭(烈風エディタのものと分かる)
const TEMP_PREFIX: &str = ".~reppuu-save-";
const TEMP_SUFFIX: &str = ".tmp";
/// 置き換えるときの、元のファイルのバックアップの名前の頭
const OLD_PREFIX: &str = ".~reppuu-old-";

fn io_err(e: &std::io::Error) -> PlatformError {
    PlatformError(e.to_string())
}

fn win_err(e: &windows::core::Error) -> PlatformError {
    PlatformError(e.message())
}

/// `\\?\C:\...` を `C:\...` に、`\\?\UNC\server\share` を `\\server\share` に戻す(`canonicalize` の結果用)
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let units: Vec<u16> = p.as_os_str().encode_wide().collect();
    let s = String::from_utf16_lossy(&units);
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(OsString::from_wide(
            &format!(r"\\{rest}").encode_utf16().collect::<Vec<_>>(),
        ));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        // ドライブ文字で始まるものだけ戻す(それ以外の特殊な形は、そのまま)
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return PathBuf::from(rest);
        }
    }
    p
}

fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

pub struct WinFileStore {
    backup_dir: PathBuf,
}

impl WinFileStore {
    /// 本番の置き場所(`%LOCALAPPDATA%\Reppuu\backup\`。パッケージのときは、パッケージのフォルダーの下)
    pub fn new() -> Self {
        let base = crate::appdata::data_roots()
            .local
            .unwrap_or_else(std::env::temp_dir);
        Self {
            backup_dir: base.join("Reppuu").join("backup"),
        }
    }
}

impl Default for WinFileStore {
    fn default() -> Self {
        Self::new()
    }
}

fn attributes(path: &Path) -> Option<u32> {
    let w = path_wide(path);
    // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効
    let a = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
    (a != u32::MAX).then_some(a)
}

fn set_attributes(path: &Path, attrs: u32) -> Result<()> {
    let w = path_wide(path);
    // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効
    unsafe { SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attrs)) }
        .map_err(|e| win_err(&e))
}

/// 置き換え時の元ファイルのバックアップ名(同一フォルダー内。烈風エディタ由来と分かる名前)
fn backup_path(target: &Path) -> PathBuf {
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    dir.join(format!(
        "{OLD_PREFIX}{:x}-{nanos:x}-0{TEMP_SUFFIX}",
        std::process::id()
    ))
}

/// `ReplaceFileW` が失敗したあとの後始末。元の名前のファイルが無くなっていて、バックアップがあれば、
/// バックアップを元の名前へ戻す(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 のとき、元のファイルはバックアップの名前になる)。
/// 戻せなければ、バックアップと一時ファイルの場所を、エラーの文に入れる(どちらも消さない)
fn recover_after_failed_replace(
    backup: &Path,
    target: &Path,
    temp: &Path,
    cause: String,
) -> PlatformError {
    let target_gone = std::fs::symlink_metadata(target).is_err();
    if !target_gone || std::fs::symlink_metadata(backup).is_err() {
        return PlatformError(cause);
    }
    let (b, d) = (path_wide(backup), path_wide(target));
    // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効。保存先は無いので、上書きにはならない
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(b.as_ptr()),
            PCWSTR(d.as_ptr()),
            MOVE_FILE_FLAGS(MOVEFILE_WRITE_THROUGH.0),
        )
    };
    match moved {
        Ok(()) => PlatformError(cause),
        Err(e) => PlatformError(trf(
            Id::ErrSaveRestoreOriginal,
            &[
                &cause,
                &win_err(&e).to_string(),
                &backup.display().to_string(),
                &temp.display().to_string(),
            ],
        )),
    }
}

impl FileStore for WinFileStore {
    fn resolve_link(&self, path: &Path) -> Result<PathBuf> {
        // ファイル自体がリンクなら実体へ。置き換えるのは実体で、リンクは残る
        if is_link(path) {
            return std::fs::canonicalize(path)
                .map(strip_verbatim)
                .map_err(|e| io_err(&e));
        }
        // 置き場所のフォルダがリンク(ジャンクションを含む)なら、そのフォルダの実体へ
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && !parent.as_os_str().is_empty()
            && is_link(parent)
        {
            return std::fs::canonicalize(parent)
                .map(|p| strip_verbatim(p).join(name))
                .map_err(|e| io_err(&e));
        }
        Ok(path.to_path_buf())
    }

    fn file_info(&self, path: &Path) -> Result<Option<FileInfo>> {
        let f = match OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(SHARE_ALL)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&e)),
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: 開いているファイルのハンドルと、書き込み先の構造体
        unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &raw mut info) }
            .map_err(|e| win_err(&e))?;
        Ok(Some(FileInfo {
            read_only: info.dwFileAttributes & FILE_ATTRIBUTE_READONLY.0 != 0,
            hard_links: info.nNumberOfLinks,
        }))
    }

    fn can_write(&self, path: &Path) -> Result<bool> {
        // 書き込みの許しだけを求める(作らない・切り詰めない)。ほかの読み書き・消すは許して、すぐ閉じる
        match OpenOptions::new()
            .write(true)
            .share_mode(SHARE_ALL)
            .open(path)
        {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
            // アクセス権が無い・ほかのプロセスが書き込みを禁止している(共有違反・ロック違反)
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                ) =>
            {
                Ok(false)
            }
            Err(e) => Err(io_err(&e)),
        }
    }

    fn hold(&self, path: &Path, mode: ShareMode) -> Result<Box<dyn FileHold>> {
        let share = match mode {
            ShareMode::None => SHARE_ALL,
            ShareMode::DenyWrite => SHARE_READ,
            ShareMode::DenyReadWrite => 0,
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(share)
            .open(path)
            .map_err(|e| io_err(&e))?;
        Ok(Box::new(WinHold(file)))
    }

    fn disk_stamp(&self, path: &Path) -> Result<Option<DiskStamp>> {
        // 属性のみ読む権限で、全共有を許可して開く(他プロセスが排他オープン中でも読める)
        let f = match OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(SHARE_ALL)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&e)),
        };
        // 読み込みの印と同じ std のファイル情報で作る(両者の日時が同じ値になる)
        let meta = match f.metadata() {
            Ok(m) => m,
            Err(_) => std::fs::metadata(path).map_err(|e| io_err(&e))?,
        };
        Ok(Some(DiskStamp::from_metadata(&meta)))
    }

    fn file_id(&self, path: &Path) -> Result<Option<FileId>> {
        let f = match OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(SHARE_ALL)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&e)),
        };
        let handle = HANDLE(f.as_raw_handle());
        // 128 ビットの ID(ボリュームが対応していれば)。だめなら、64 ビットの番号を広げたもの
        // (2 つの取り方の値が混ざらないよう、広げた方はボリュームの番号の最上位のビットを立てる)
        let mut ex = FILE_ID_INFO::default();
        // SAFETY: 開いているファイルのハンドルと、書き込み先の構造体(大きさを渡す)
        let ex_ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut ex).cast::<c_void>(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        }
        .is_ok();
        if ex_ok {
            return Ok(Some(FileId {
                volume: ex.VolumeSerialNumber,
                index: u128::from_le_bytes(ex.FileId.Identifier),
            }));
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: 開いているファイルのハンドルと、書き込み先の構造体
        unsafe { GetFileInformationByHandle(handle, &raw mut info) }.map_err(|e| win_err(&e))?;
        Ok(Some(FileId {
            volume: LEGACY_VOLUME_BIT | u64::from(info.dwVolumeSerialNumber),
            index: u128::from(u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)),
        }))
    }

    fn create_temp(&self, target: &Path) -> Result<(File, PathBuf)> {
        let dir = match target.parent() {
            Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let pid = std::process::id();
        let mut last = None;
        for attempt in 0..16u32 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let name = format!("{TEMP_PREFIX}{pid:x}-{nanos:x}-{attempt}{TEMP_SUFFIX}");
            let path = dir.join(name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .attributes(FILE_ATTRIBUTE_HIDDEN.0)
                .open(&path)
            {
                Ok(f) => return Ok((f, path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(io_err(&e)),
            }
        }
        Err(last.map_or_else(
            || PlatformError(tr(Id::ErrSaveTempFile).into()),
            |e| io_err(&e),
        ))
    }

    fn replace(&self, temp: &Path, target: &Path) -> Result<()> {
        let original = attributes(target);
        let (t, d) = (path_wide(temp), path_wide(target));
        if let Some(orig) = original {
            // バックアップ名を指定する。指定しないと、ReplaceFileW が途中で失敗したとき(1176・1177)に、
            // 元のファイルが失われたまま残ることがある。成功したらバックアップは消す
            let backup = backup_path(target);
            let b = path_wide(&backup);
            // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効
            let result = unsafe {
                ReplaceFileW(
                    PCWSTR(d.as_ptr()),
                    PCWSTR(t.as_ptr()),
                    PCWSTR(b.as_ptr()),
                    REPLACE_FILE_FLAGS(REPLACEFILE_IGNORE_MERGE_ERRORS.0),
                    None,
                    None,
                )
            };
            if let Err(e) = result {
                return Err(recover_after_failed_replace(
                    &backup,
                    target,
                    temp,
                    win_err(&e).0,
                ));
            }
            // バックアップを消す(消せなくても、保存は成功)
            let _ = std::fs::remove_file(&backup);
            // 属性は元のファイルのまま(隠し属性の一時ファイルの属性が残っていたら戻す)。中身を書き換えたので
            // アーカイブ属性は立てる
            let want = orig | FILE_ATTRIBUTE_ARCHIVE.0;
            if attributes(target).is_some_and(|now| now != want) {
                let _ = set_attributes(target, want);
            }
            Ok(())
        } else {
            // 新しいファイル。一時ファイルの隠し属性は外してから名前を変える
            set_attributes(temp, FILE_ATTRIBUTE_ARCHIVE.0)?;
            // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効。既にあるファイルは上書きしない
            unsafe {
                MoveFileExW(
                    PCWSTR(t.as_ptr()),
                    PCWSTR(d.as_ptr()),
                    MOVE_FILE_FLAGS(MOVEFILE_WRITE_THROUGH.0),
                )
            }
            .map_err(|e| win_err(&e))
        }
    }

    fn backup_dir(&self) -> PathBuf {
        self.backup_dir.clone()
    }

    fn is_removable(&self, path: &Path) -> bool {
        let Some(root) = drive_root(path) else {
            return false;
        };
        let w = path_wide(&root);
        // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効
        unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) == DRIVE_TYPE_REMOVABLE }
    }

    fn local_time(&self, t: SystemTime) -> LocalTime {
        // UNIX 時刻 → FILETIME(1601 年からの 100ns) → 現地の FILETIME → 現地時刻
        let Ok(d) = t.duration_since(UNIX_EPOCH) else {
            return LocalTime::utc_of(t);
        };
        let ticks = (d.as_secs() + FILETIME_UNIX_EPOCH_SECS) * TICKS_PER_SEC
            + u64::from(d.subsec_nanos() / 100);
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = FILETIME::default();
        // SAFETY: 有効な読み取り元と書き込み先
        if unsafe { FileTimeToLocalFileTime(&raw const utc, &raw mut local) }.is_err() {
            return LocalTime::utc_of(t);
        }
        let local_ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
        let secs = (local_ticks / TICKS_PER_SEC) as i64 - FILETIME_UNIX_EPOCH_SECS as i64;
        LocalTime::from_unix_secs(secs)
    }

    fn process_start(&self, pid: u32) -> Option<u64> {
        // 読み取り専用権限で開く(終了済みや権限のないプロセスは開けないため None)
        // SAFETY: 番号を渡すだけ。開けたハンドルは、使い終えたら閉じる
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: 開いているプロセスのハンドルと、有効な書き込み先
        let got = unsafe {
            GetProcessTimes(
                h,
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        };
        // SAFETY: 上で開いたハンドル
        let _ = unsafe { CloseHandle(h) };
        got.ok()?;
        // 終了時刻が入っていれば、終わったプロセス(ハンドルがどこかに残っているだけ)
        if exited.dwLowDateTime != 0 || exited.dwHighDateTime != 0 {
            return None;
        }
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    fn reveal_file(&self, path: &Path) -> Result<()> {
        Self::reveal_in_explorer(path)
    }

    fn open_folder(&self, dir: &Path) -> Result<()> {
        Self::open_in_explorer(dir)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> Result<()> {
        std::fs::rename(from, to).map_err(|e| io_err(&e))
    }

    fn open_with_default(&self, path: &Path) -> std::result::Result<(), LaunchFailure> {
        let abs = std::path::absolute(path).map_err(|e| LaunchFailure::Failed(e.to_string()))?;
        let file = path_wide(&abs);
        shell_execute(None, &file, None, None, None)
    }

    fn open_url(&self, url: &str) -> std::result::Result<(), LaunchFailure> {
        // パスに直さず、文字列のまま OS に渡す
        shell_execute(None, &to_wide(url), None, None, None)
    }

    fn open_in_browser(&self, path: &Path) -> std::result::Result<(), LaunchFailure> {
        let abs = std::path::absolute(path).map_err(|e| LaunchFailure::Failed(e.to_string()))?;
        let file = path_wide(&abs);
        if let Some(class) = browser_class()
            && shell_execute(None, &file, None, None, Some(&class)).is_ok()
        {
            return Ok(());
        }
        // 既定ブラウザが特定できない・起動に失敗した場合はファイルの関連付けで開く
        self.open_with_default(&abs)
    }

    fn launch(&self, spec: &LaunchSpec) -> std::result::Result<(), LaunchFailure> {
        let verb = to_wide(if spec.elevated {
            VERB_ELEVATE
        } else {
            VERB_OPEN
        });
        let file = to_wide(&spec.program);
        let args = (!spec.args.is_empty()).then(|| to_wide(&spec.args));
        let dir = path_wide(&spec.dir);
        shell_execute(Some(&verb), &file, args.as_deref(), Some(&dir), None)
    }

    fn recycle(&self, path: &Path) -> Result<()> {
        // ごみ箱があるのは固定ディスクだけ。それ以外(リムーバブル・ネットワーク・ドライブ文字の無いパス)は、
        // 送ると完全に消えるので送らない
        let kind = drive_root(path).map(|root| {
            let w = path_wide(&root);
            // SAFETY: NUL 終端の文字列で、呼び出しの間だけ有効
            unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) }
        });
        if !recycle_allowed(kind) {
            return Err(PlatformError(tr(Id::ErrRecycleNoBin).into()));
        }
        // 相対パスのままだと、ごみ箱を通らずに消えるので、絶対パスにする
        let abs = std::path::absolute(path).map_err(|e| io_err(&e))?;
        // 二重の NUL で終わる並び(1 つだけ)
        let mut from: Vec<u16> = abs.as_os_str().encode_wide().collect();
        from.push(0);
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0)
                as u16,
            ..Default::default()
        };
        // SAFETY: `from` は二重の NUL で終わり、呼び出しの間だけ有効
        let code = unsafe { SHFileOperationW(&raw mut op) };
        if code != 0 || op.fAnyOperationsAborted.as_bool() {
            return Err(PlatformError(trf(
                Id::ErrRecycleFailed,
                &[&code.to_string()],
            )));
        }
        Ok(())
    }
}

impl WinFileStore {
    /// エクスプローラーで `path` のあるフォルダーを開き、そのファイルを選んだ形にする
    fn reveal_in_explorer(path: &Path) -> Result<()> {
        use std::os::windows::process::CommandExt;
        let abs = std::path::absolute(path).map_err(|e| io_err(&e))?;
        // 引数は `/select,"<パス>"` の形(パスに空白があっても、エクスプローラーが 1 つのパスとして読む)
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", abs.display()))
            .spawn()
            .map(drop)
            .map_err(|e| io_err(&e))
    }

    /// エクスプローラーでフォルダー `dir` を開く
    fn open_in_explorer(dir: &Path) -> Result<()> {
        use std::os::windows::process::CommandExt;
        let abs = std::path::absolute(dir).map_err(|e| io_err(&e))?;
        // パスに空白があっても 1 つのパスとして読まれるよう、引用符で囲む
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("\"{}\"", abs.display()))
            .spawn()
            .map(drop)
            .map_err(|e| io_err(&e))
    }
}

/// 管理者権限で起動する動詞と通常起動の動詞
const VERB_ELEVATE: &str = "runas";
const VERB_OPEN: &str = "open";

/// ウェブページを開く既定アプリを問い合わせるときの URL スキーム
const BROWSER_PROTOCOL: &str = "https";
/// アプリの登録の名前を受け取る領域の長さ(終端の NUL を含む文字数)
const PROG_ID_CAPACITY: usize = 256;

/// ウェブページを開く既定アプリ(`https`)の ProgID (NUL 終端)。取得できなければ None
fn browser_class() -> Option<Vec<u16>> {
    let protocol = to_wide(BROWSER_PROTOCOL);
    let mut buf = [0u16; PROG_ID_CAPACITY];
    let mut len = buf.len() as u32;
    // SAFETY: `protocol` は NUL 終端で、呼び出しの間だけ有効。`buf` の長さを `len` で渡している
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_PROGID,
            PCWSTR(protocol.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &raw mut len,
        )
    };
    // `len` は終端の NUL を含む文字数。1 以下は空の名前
    (result.is_ok() && len > 1)
        .then(|| buf.get(..len as usize).map(<[u16]>::to_vec))
        .flatten()
}

/// `ShellExecuteExW` で起動する。`verb`・`args`・`dir` が None の項目は既定(null)。`class` があれば
/// その ProgID のアプリで開く。文字列はいずれも NUL 終端。
/// 関連付けが無い場合などに OS のダイアログを表示せず(`SEE_MASK_FLAG_NO_UI`)、エラーとして返す
fn shell_execute(
    verb: Option<&[u16]>,
    file: &[u16],
    args: Option<&[u16]>,
    dir: Option<&[u16]>,
    class: Option<&[u16]>,
) -> std::result::Result<(), LaunchFailure> {
    let ptr = |v: Option<&[u16]>| v.map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let class_mask = if class.is_some() {
        SEE_MASK_CLASSNAME
    } else {
        0
    };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | class_mask,
        lpClass: ptr(class),
        lpVerb: ptr(verb),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: ptr(args),
        lpDirectory: ptr(dir),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: 渡す文字列は NUL で終わり、呼び出しの間だけ有効。構造体は初期化済みで、大きさを入れてある
    let result = unsafe { ShellExecuteExW(&raw mut info) };
    match result {
        Ok(()) => Ok(()),
        Err(e) => Err(launch_failure_of(
            e.code(),
            info.hInstApp.0 as usize,
            &e.message(),
        )),
    }
}

/// 起動の失敗の分け方。`code` は `GetLastError` を HRESULT にしたもの、`inst` は `hInstApp`(失敗のとき `SE_ERR_*`)
fn launch_failure_of(code: HRESULT, inst: usize, message: &str) -> LaunchFailure {
    if code == HRESULT::from_win32(ERROR_CANCELLED.0) {
        LaunchFailure::Cancelled
    } else if code == HRESULT::from_win32(ERROR_NO_ASSOCIATION.0) || inst == SE_ERR_NOASSOC as usize
    {
        LaunchFailure::NoAssociation
    } else {
        LaunchFailure::Failed(message.trim().to_string())
    }
}

/// ごみ箱へ送ってよいドライブの種類か(`GetDriveTypeW` の値。ドライブ文字が無いパスは None)。固定ディスクだけ
fn recycle_allowed(drive_type: Option<u32>) -> bool {
    drive_type == Some(DRIVE_TYPE_FIXED)
}

/// `path` のあるドライブの根(`C:\`)。ドライブ文字で始まらないパス(ネットワークなど)は None
fn drive_root(path: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(path).ok()?;
    match abs.components().next()? {
        std::path::Component::Prefix(p) => match p.kind() {
            std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => {
                Some(PathBuf::from(format!("{}:\\", letter as char)))
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/file_store/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../test/platform-win/unit/file_store/recover_tests.rs"]
mod recover_tests;

#[cfg(test)]
#[path = "../../../test/platform-win/unit/file_store/stamp_tests.rs"]
mod stamp_tests;

#[cfg(test)]
#[path = "../../../test/platform-win/unit/file_store/lock_tests.rs"]
mod lock_tests;
