//! 起動中コンソールの SQL*Plus への入力送信と、ウィンドウの前面表示(`SqlPlus`)。
//!
//! 対象はプロセス一覧内の `sqlplus.exe` のうち起動時刻が最新のもの。送信は `AttachConsole` で対象コンソールへ
//! アタッチし、入力(`CONIN$`)へキーイベントとして書き込む。アタッチ中はコンソール制御イベント(Ctrl+C・閉じる等)で
//! 烈風が終了しないよう無視ハンドラーを登録する。
//! 烈風が既にコンソールを所有していて `AttachConsole` が失敗した場合は、何も書き込まずエラーを返す
//! (自コンソールをデタッチして接続し直すことはしない)。`FreeConsole` は自前でアタッチした場合のみ呼ぶ。
//! 前面に出すウィンドウはアタッチ中に `GetConsoleWindow` で取得する。Windows Terminal 等の疑似コンソールでは
//! そのウィンドウは非表示であり、ルート所有者(`GA_ROOTOWNER`)が表示中の端末ウィンドウなので、所有者があればそちらを前面に出す。

use std::sync::Mutex;

use reppuu_platform::{PlatformError, Result, SqlPlus, SqlPlusProcess};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleWindow, INPUT_RECORD, INPUT_RECORD_0, KEY_EVENT,
    KEY_EVENT_RECORD, KEY_EVENT_RECORD_0, SetConsoleCtrlHandler, WriteConsoleInputW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOTOWNER, GetAncestor, IsIconic, IsWindow, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, w};

/// 対象実行ファイル名(大文字・小文字を区別しない)
const SQLPLUS_EXE: &str = "sqlplus.exe";
/// Enter キーの仮想キーコードとスキャンコード
const VK_RETURN: u16 = 0x0D;
const SCAN_RETURN: u16 = 0x1C;
/// Enter キーに対応する文字(CR)
const CHAR_RETURN: u16 = 0x0D;

pub(crate) struct WinSqlPlus {
    /// 前回送信時に取得した対象コンソールのウィンドウ (対象 PID, HWND)
    window: Mutex<Option<(SqlPlusProcess, isize)>>,
}

impl WinSqlPlus {
    pub(crate) fn new() -> Self {
        Self {
            window: Mutex::new(None),
        }
    }

    fn remember(&self, process: SqlPlusProcess, window: HWND) {
        if let Ok(mut slot) = self.window.lock() {
            *slot = Some((process, window.0 as isize));
        }
    }

    /// 記憶しているウィンドウのうち、`process` に対応し現在も有効なもの
    fn remembered(&self, process: SqlPlusProcess) -> Option<HWND> {
        let (pid, raw) = (*self.window.lock().ok()?)?;
        let hwnd = HWND(raw as *mut std::ffi::c_void);
        // SAFETY: ウィンドウハンドルの有効性確認のみ(無効でも false が返る)
        (pid == process && unsafe { IsWindow(Some(hwnd)) }.as_bool()).then_some(hwnd)
    }
}

/// コンソール制御イベントを無視するハンドラー(TRUE を返して既定処理を抑止する)
unsafe extern "system" fn ignore_console_event(_event: u32) -> BOOL {
    BOOL(1)
}

/// 対象コンソールへのアタッチ状態を管理するガード。生存中はコンソール制御イベントを無視し、
/// ドロップ時にデタッチおよびハンドラー解除を行う
struct Attached;

impl Attached {
    /// 対象コンソールへアタッチする。失敗時(烈風が既にコンソールを所有している場合等)はエラーを返す
    fn new(process: SqlPlusProcess) -> Result<Attached> {
        // アタッチ直後のイベントで終了しないよう、ハンドラーを先に登録する
        // SAFETY: 関数はプロセス終了まで有効な無視ハンドラー
        let _ = unsafe { SetConsoleCtrlHandler(Some(ignore_console_event), true) };
        // SAFETY: 対象 PID を渡すのみ。失敗時はコンソール状態が不変のためデタッチ不要
        if let Err(e) = unsafe { AttachConsole(process) } {
            // SAFETY: 直前に登録したハンドラーを解除する
            let _ = unsafe { SetConsoleCtrlHandler(Some(ignore_console_event), false) };
            return Err(PlatformError(format!("AttachConsole: {e}")));
        }
        Ok(Attached)
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        // SAFETY: `new` でアタッチしたコンソールから離脱し(成功時のみ生成)、登録したハンドラーを解除する
        unsafe {
            let _ = FreeConsole();
            let _ = SetConsoleCtrlHandler(Some(ignore_console_event), false);
        }
    }
}

/// `text` の各文字と、続く Enter を、キーを押す・離すの入力の並びにする
fn key_records(text: &str) -> Vec<INPUT_RECORD> {
    fn key(down: bool, vk: u16, scan: u16, ch: u16) -> INPUT_RECORD {
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: KEY_EVENT_RECORD {
                    bKeyDown: BOOL::from(down),
                    wRepeatCount: 1,
                    wVirtualKeyCode: vk,
                    wVirtualScanCode: scan,
                    uChar: KEY_EVENT_RECORD_0 { UnicodeChar: ch },
                    dwControlKeyState: 0,
                },
            },
        }
    }
    let mut records = Vec::with_capacity(text.len() * 2 + 2);
    for unit in text.encode_utf16() {
        records.push(key(true, 0, 0, unit));
        records.push(key(false, 0, 0, unit));
    }
    records.push(key(true, VK_RETURN, SCAN_RETURN, CHAR_RETURN));
    records.push(key(false, VK_RETURN, SCAN_RETURN, CHAR_RETURN));
    records
}

/// アタッチ中コンソールの入力バッファへ `records` を書き込む
fn write_input(records: &[INPUT_RECORD]) -> Result<()> {
    // SAFETY: 固定デバイス名でアタッチ済みコンソール入力を開く。ハンドルは下で閉じる
    let input = unsafe {
        CreateFileW(
            w!("CONIN$"),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| PlatformError(format!("CONIN$: {e}")))?;
    let mut written = 0u32;
    // SAFETY: `input` は直前に開いた有効なハンドルで、`records` と `written` は呼び出し中のみ有効
    let result = unsafe { WriteConsoleInputW(input, records, &raw mut written) }
        .map_err(|e| PlatformError(format!("WriteConsoleInputW: {e}")));
    // SAFETY: 上で開いたハンドルを 1 回だけ閉じる
    let _ = unsafe { CloseHandle(input) };
    result?;
    if written as usize == records.len() {
        Ok(())
    } else {
        Err(PlatformError(
            "WriteConsoleInputW: 一部しか書けなかった".into(),
        ))
    }
}

/// `hwnd` の表示可能なルート所有者(端末ウィンドウ)。所有者がなければ `hwnd` 自身
fn visible_owner(hwnd: HWND) -> HWND {
    // SAFETY: ウィンドウハンドルを渡すのみ。無効なら空ハンドルが返る
    let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
    if owner.is_invalid() { hwnd } else { owner }
}

/// ウィンドウを前面に出す(最小化中なら復元する)
fn bring_to_front(hwnd: HWND) {
    // SAFETY: ウィンドウハンドルを渡すのみ(無効でも失敗するだけ)
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// プロセス `pid` の起動時刻を取得する(取得失敗時は 0)
fn creation_time(pid: u32) -> u64 {
    // SAFETY: PID を読み取り専用権限で開く。成功時は下で閉じる
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return 0;
    };
    let zero = FILETIME::default();
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: `process` は有効なハンドルで、4 つの出力先は呼び出し中のみ有効
    let got = unsafe {
        GetProcessTimes(
            process,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    // SAFETY: 上で開いたハンドルを 1 回だけ閉じる
    let _ = unsafe { CloseHandle(process) };
    if got.is_ok() {
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)
    } else {
        0
    }
}

/// 一覧の名前(NUL までの UTF-16)が `sqlplus.exe` か(大文字小文字は区別しない)
fn is_sqlplus(name: &[u16]) -> bool {
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case(SQLPLUS_EXE)
}

impl SqlPlus for WinSqlPlus {
    fn find(&self) -> Option<SqlPlusProcess> {
        // SAFETY: プロセス一覧のスナップショットを作成するのみ。ハンドルは下で閉じる
        let snapshot: HANDLE = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..PROCESSENTRY32W::default()
        };
        let mut best: Option<(u64, SqlPlusProcess)> = None;
        // SAFETY: `snapshot` は有効なハンドルで、`entry.dwSize` を設定済み
        let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) }.is_ok();
        while more {
            if is_sqlplus(&entry.szExeFile) {
                let created = creation_time(entry.th32ProcessID);
                if best.is_none_or(|(latest, _)| created >= latest) {
                    best = Some((created, entry.th32ProcessID));
                }
            }
            // SAFETY: 同一ハンドルと `dwSize` 設定済みの同一バッファ
            more = unsafe { Process32NextW(snapshot, &raw mut entry) }.is_ok();
        }
        // SAFETY: 上で作成したハンドルを 1 回だけ閉じる
        let _ = unsafe { CloseHandle(snapshot) };
        best.map(|(_, pid)| pid)
    }

    fn write(&self, process: SqlPlusProcess, text: &str) -> Result<()> {
        let _attached = Attached::new(process)?;
        // アタッチ中に前面表示用のウィンドウハンドルをキャッシュしておく
        // SAFETY: 引数なし。アタッチ中コンソールのウィンドウ(なければ無効ハンドル)を返す
        let console = unsafe { GetConsoleWindow() };
        if !console.is_invalid() {
            self.remember(process, console);
        }
        write_input(&key_records(text))
    }

    fn activate(&self, process: SqlPlusProcess) -> Result<()> {
        let console = match self.remembered(process) {
            Some(hwnd) => hwnd,
            None => {
                let _attached = Attached::new(process)?;
                // SAFETY: 引数なし。アタッチ中コンソールのウィンドウ(なければ無効ハンドル)を返す
                let console = unsafe { GetConsoleWindow() };
                if console.is_invalid() {
                    return Err(PlatformError("GetConsoleWindow: 窓が無い".into()));
                }
                self.remember(process, console);
                console
            }
        };
        bring_to_front(visible_owner(console));
        Ok(())
    }
}
