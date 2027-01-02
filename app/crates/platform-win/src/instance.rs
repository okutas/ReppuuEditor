//! 2 回目起動時のインスタンス間受け渡し(`InstanceChannel`)。名前付きパイプを使用する。
//!
//! - 先行インスタンス: 名前を「初回インスタンス限定」(`FILE_FLAG_FIRST_PIPE_INSTANCE`)かつリモート接続拒否
//!   (`PIPE_REJECT_REMOTE_CLIENTS`)で作成する。作成できた場合は専用スレッドで「接続 → 受信(上限・タイムアウト付き)→
//!   1 バイト応答 → 切断」を繰り返す。セキュリティ属性は既定(作成ユーザーの権限)のまま。
//! - 後続インスタンス: パイプへ接続し(ビジー時は待機)、サーバープロセスのユーザーが一致することを検証したうえで
//!   フォアグラウンド化権限を付与し、ペイロード送信後に応答を待つ。
//!
//! パイプには 4 バイト長ヘッダ付きのフレームを流す。待機時に OS のブロッキング読み取りは使わず、
//! 読み取り可能バイト数をポーリングしてタイムアウトで抜けられるようにする。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::time::{Duration, Instant};

use reppuu_lang::{Id, tr, trf};
use reppuu_platform::{
    Claim, INSTANCE_MESSAGE_MAX, InstanceChannel, InstanceListener, PlatformError, Result,
    instance_pipe_name,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
};
use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, TOKEN_ELEVATION, TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
    TOKEN_USER, TokenElevation, TokenSessionId, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
    WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::{HRESULT, PCWSTR};

use crate::wide::to_wide;

/// パイプ名のプレフィックス
const PIPE_DIR: &str = r"\\.\pipe\";
/// 先行インスタンスが返す受領応答(1 バイト)
const REPLY: u8 = 0x06;
/// パイプの入出力バッファサイズ(バイト。目安)
const PIPE_BUFFER: u32 = 4096;
/// 先行インスタンスが接続後から受信完了までに許容する上限時間
const SERVER_READ_LIMIT: Duration = Duration::from_secs(3);
/// 読み取り可能バイト数のポーリング間隔
const POLL_INTERVAL: Duration = Duration::from_millis(5);
/// 接続失敗が続く場合のリトライ間隔(ビジーループ防止)
const CONNECT_RETRY: Duration = Duration::from_millis(100);

pub struct WinInstanceChannel;

/// クローズ漏れ防止用ハンドルラッパー
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: 自分で開いたハンドル
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn err(what: &str, e: impl std::fmt::Display) -> PlatformError {
    PlatformError(format!("{what}: {e}"))
}

/// `\\.\pipe\` の下の名前から、パイプのパス
fn pipe_path(name: &str) -> String {
    format!("{PIPE_DIR}{name}")
}

/// プロセスのトークン(`TOKEN_QUERY`)
fn open_token(process: HANDLE) -> Result<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: process は有効なハンドル。token は書き込み先
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }
        .map_err(|e| err(tr(Id::ErrInstanceOpenToken), e.message()))?;
    Ok(Owned(token))
}

/// トークンの情報(8 バイトにそろえた領域に入れて返す)
fn token_info(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>> {
    let mut len = 0u32;
    // SAFETY: 最初の呼び出しは、必要な大きさを知るためだけ(失敗するのが普通)
    let _ = unsafe { GetTokenInformation(token, class, None, 0, &raw mut len) };
    if len == 0 {
        return Err(PlatformError(tr(Id::ErrInstanceTokenSize).into()));
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: buf は len バイト以上の、8 バイトにそろえた領域
    unsafe {
        GetTokenInformation(
            token,
            class,
            Some(buf.as_mut_ptr().cast()),
            len,
            &raw mut len,
        )
    }
    .map_err(|e| err(tr(Id::ErrInstanceReadToken), e.message()))?;
    Ok(buf)
}

/// トークンのユーザー SID のバイト列
fn token_user_sid(token: HANDLE) -> Result<Vec<u8>> {
    let buf = token_info(token, TokenUser)?;
    // SAFETY: TokenUser の結果は TOKEN_USER で、SID はこの領域の中を指す。長さは GetLengthSid が返す
    unsafe {
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let sid = user.User.Sid;
        let n = GetLengthSid(sid) as usize;
        Ok(std::slice::from_raw_parts(sid.0 as *const u8, n).to_vec())
    }
}

/// 今のプロセスのトークン
fn own_token() -> Result<Owned> {
    // SAFETY: 引数なし(疑似ハンドルは閉じなくてよい)
    open_token(unsafe { GetCurrentProcess() })
}

/// パイプ名(`\\.\pipe\` 配下)を、自プロセスのユーザー・セッション・昇格状態と `location` から生成する
fn own_pipe_name(location: &str) -> Result<String> {
    let token = own_token()?;
    let sid = token_user_sid(token.0)?;
    let session = {
        let buf = token_info(token.0, TokenSessionId)?;
        // SAFETY: TokenSessionId の結果は 32 ビットの数
        unsafe { *buf.as_ptr().cast::<u32>() }
    };
    let elevated = {
        let buf = token_info(token.0, TokenElevation)?;
        // SAFETY: TokenElevation の結果は TOKEN_ELEVATION
        unsafe { (*buf.as_ptr().cast::<TOKEN_ELEVATION>()).TokenIsElevated != 0 }
    };
    Ok(instance_pipe_name(&sid, session, elevated, location))
}

/// 読めるバイト数(パイプが壊れた・閉じられたときは None)
fn available(handle: HANDLE) -> Option<u32> {
    let mut avail = 0u32;
    // SAFETY: handle は開いているパイプ。avail は書き込み先
    unsafe { PeekNamedPipe(handle, None, 0, None, Some(&raw mut avail), None) }
        .ok()
        .map(|()| avail)
}

/// `buf` が埋まるまで読み取る。読み取り可能バイト数をポーリングし、`deadline` 超過やパイプ切断時は None
fn read_exact_until(
    file: &mut File,
    handle: HANDLE,
    buf: &mut [u8],
    deadline: Instant,
) -> Option<()> {
    let mut got = 0;
    while got < buf.len() {
        let avail = available(handle)?;
        if avail == 0 {
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(POLL_INTERVAL);
            continue;
        }
        let take = (avail as usize).min(buf.len() - got);
        file.read_exact(&mut buf[got..got + take]).ok()?;
        got += take;
    }
    Some(())
}

/// 4 バイト長ヘッダ付きフレームを読み取る。上限超過・タイムアウト・途中切断時は None(上限超過分は読まない)
fn read_frame(file: &mut File, handle: HANDLE, deadline: Instant) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    read_exact_until(file, handle, &mut len, deadline)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > INSTANCE_MESSAGE_MAX {
        return None;
    }
    let mut payload = vec![0u8; len];
    read_exact_until(file, handle, &mut payload, deadline)?;
    Some(payload)
}

/// 待ち受け側(先行インスタンス)
struct Listener {
    pipe: File,
}

impl Listener {
    /// 接続 1 件分の処理: 受信 → 応答送信 → (切断前に)相手の読み取り完了を待機。
    /// 成功時は受信ペイロードを返す(失敗時は None)
    fn serve_one(&mut self) -> Option<Vec<u8>> {
        let handle = HANDLE(self.pipe.as_raw_handle());
        let payload = read_frame(&mut self.pipe, handle, Instant::now() + SERVER_READ_LIMIT)?;
        // 返事。相手が読み終えるまで待ってから切る(切ると、読まれていない返事は捨てられる)
        self.pipe.write_all(&[REPLY]).ok()?;
        // SAFETY: handle は開いているパイプ(相手が読み終えるか、閉じるまで待つ)
        let _ = unsafe { FlushFileBuffers(handle) };
        Some(payload)
    }
}

impl InstanceListener for Listener {
    fn listen(mut self: Box<Self>, on_message: Box<dyn Fn(Vec<u8>) + Send>) -> Result<()> {
        std::thread::Builder::new()
            .name("instance".to_string())
            .spawn(move || {
                loop {
                    let handle = HANDLE(self.pipe.as_raw_handle());
                    // SAFETY: handle は開いているパイプ(つながるまで待つ。重ね合わせの指定は渡さない)
                    let connected = match unsafe { ConnectNamedPipe(handle, None) } {
                        Ok(()) => true,
                        // すでにつながっていた(つなぐ前に相手が来ていた)のも、つながった扱い
                        Err(e) => e.code() == HRESULT::from_win32(ERROR_PIPE_CONNECTED.0),
                    };
                    if connected && let Some(payload) = self.serve_one() {
                        on_message(payload);
                    }
                    // SAFETY: handle は開いているパイプ
                    unsafe {
                        let _ = DisconnectNamedPipe(handle);
                    }
                    if !connected {
                        std::thread::sleep(CONNECT_RETRY);
                    }
                }
            })
            .map(|_| ())
            .map_err(|e| err(tr(Id::ErrInstanceListenThread), e))
    }
}

/// 接続先(サーバー側)プロセスが同一ユーザーのものか検証する。不一致または検証不能時はエラー。
/// 相手のプロセス ID を返す
fn verify_server(pipe: HANDLE) -> Result<u32> {
    let mut pid = 0u32;
    // SAFETY: pipe は開いているパイプ。pid は書き込み先
    unsafe { GetNamedPipeServerProcessId(pipe, &raw mut pid) }
        .map_err(|e| err(tr(Id::ErrInstancePeerQuery), e.message()))?;
    // SAFETY: 属性を問い合わせるだけの権限で開く
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| err(tr(Id::ErrInstancePeerOpen), e.message()))?;
    let process = Owned(process);
    let theirs = token_user_sid(open_token(process.0)?.0)?;
    let ours = token_user_sid(own_token()?.0)?;
    if theirs != ours {
        return Err(PlatformError(tr(Id::ErrInstancePeerOtherUser).into()));
    }
    Ok(pid)
}

/// パイプへ接続する。ビジー時(別の後続インスタンスが送信中)は `deadline` まで待機する
fn connect(path: &str, deadline: Instant) -> Result<File> {
    let wide = to_wide(path);
    loop {
        match OpenOptions::new().read(true).write(true).open(path) {
            Ok(f) => return Ok(f),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(PlatformError(tr(Id::ErrInstanceBusy).into()));
                }
                // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効
                let ready = unsafe {
                    WaitNamedPipeW(
                        PCWSTR(wide.as_ptr()),
                        left.as_millis().min(u128::from(u32::MAX)) as u32,
                    )
                };
                if !ready.as_bool() {
                    return Err(PlatformError(tr(Id::ErrInstanceBusy).into()));
                }
            }
            Err(e) => return Err(err(tr(Id::ErrInstanceConnect), e)),
        }
    }
}

impl InstanceChannel for WinInstanceChannel {
    fn pipe_name(&self, location: &str) -> Result<String> {
        own_pipe_name(location)
    }

    fn claim(&self, name: &str) -> Result<Claim> {
        let wide = to_wide(&pipe_path(name));
        // SAFETY: 文字列は NUL 終端で、呼び出しの間だけ有効。セキュリティの指定は渡さない(既定のまま)
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                None,
            )
        };
        if handle.is_invalid() {
            // SAFETY: 引数なし
            let code = unsafe { GetLastError() };
            // 「最初の 1 つ」の指定で、同じ名前が既にあると、アクセス拒否(またはふさがっている)で作れない
            return if code == ERROR_ACCESS_DENIED || code == ERROR_PIPE_BUSY {
                Ok(Claim::Taken)
            } else {
                Err(err(
                    tr(Id::ErrInstancePipeCreate),
                    trf(Id::ErrInstanceErrorCode, &[&code.0.to_string()]),
                ))
            };
        }
        // SAFETY: 直前に作成したパイプハンドル(File が所有権を持ち、スレッド終了時にクローズする)
        let pipe = unsafe { File::from_raw_handle(handle.0) };
        Ok(Claim::First(Box::new(Listener { pipe })))
    }

    fn send(&self, name: &str, payload: &[u8], timeout: Duration) -> Result<()> {
        if payload.len() > INSTANCE_MESSAGE_MAX {
            return Err(PlatformError(tr(Id::ErrInstanceTooLarge).into()));
        }
        let deadline = Instant::now() + timeout;
        let mut pipe = connect(&pipe_path(name), deadline)?;
        let handle = HANDLE(pipe.as_raw_handle());
        // 送る前に、相手が同じ利用者のプロセスか確かめる。前に出す権利を渡す
        let pid = verify_server(handle)?;
        // SAFETY: 相手のプロセスの番号。権利を渡せなくても、渡す自体は続ける
        let _ = unsafe { AllowSetForegroundWindow(pid) };
        let mut frame = Vec::with_capacity(4 + payload.len());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(payload);
        pipe.write_all(&frame)
            .map_err(|e| err(tr(Id::ErrInstanceSend), e))?;
        let mut reply = [0u8; 1];
        read_exact_until(&mut pipe, handle, &mut reply, deadline)
            .ok_or_else(|| PlatformError(tr(Id::ErrInstanceNoReply).into()))?;
        if reply[0] != REPLY {
            return Err(PlatformError(tr(Id::ErrInstanceBadReply).into()));
        }
        Ok(())
    }
}
