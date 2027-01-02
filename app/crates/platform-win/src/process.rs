//! 外部プログラム起動(`ProcessRunner`)。標準ライブラリの `std::process::Command` で起動し、
//! 出力をキャプチャする場合は標準出力・標準エラー出力を 1 つのパイプにまとめ、コンソールウィンドウを表示しない。
//! キャプチャしない場合は新規コンソールウィンドウで起動して完了を待たない。
//! 子プロセスもまとめて終了させるため、キャプチャ起動時はクローズ時終了指定のジョブオブジェクトへ登録する。

use std::ffi::c_void;
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use reppuu_platform::{
    PlatformError, ProcessControl, ProcessRun, ProcessRunner, ProcessSpec, Result,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::TerminateProcess;
use windows::core::PCWSTR;

/// コンソールウィンドウを表示しない
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 新しいコンソールウィンドウで起動する
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
/// 強制終了時の終了コード
const KILLED_EXIT_CODE: u32 = 1;

pub struct WinProcessRunner;

/// ジョブオブジェクトのハンドル(閉じると配下で動作中のプロセスも終了する)
struct Job(isize);

impl Job {
    /// 作成し、クローズ時に配下プロセスを終了する制限を設定する。失敗時は None
    fn create() -> Option<Job> {
        // SAFETY: 名前なし・既定のセキュリティでジョブを作成するのみ。取得したハンドルは `Job` の Drop で閉じる
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.ok()?;
        let job = Job(handle.0 as isize);
        // SAFETY: ゼロ初期化された構造体は有効な値(指定なし)
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` は呼び出しの間だけ有効で、指定サイズと一致する
        let set = unsafe {
            SetInformationJobObject(
                job.handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        // 制限設定に失敗したジョブは使用しない(`job` が drop されて閉じる)
        set.ok().map(|()| job)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }

    /// プロセスをジョブに登録する。失敗時は false
    fn assign(&self, process: HANDLE) -> bool {
        // SAFETY: 両方とも現在有効なハンドル
        unsafe { AssignProcessToJobObject(self.handle(), process) }.is_ok()
    }

    /// 配下のプロセスをすべて終了する
    fn terminate(&self) {
        // SAFETY: 有効なハンドル。すでに空でも失敗するだけ
        let _ = unsafe { TerminateJobObject(self.handle(), KILLED_EXIT_CODE) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: `create` で得たハンドルを 1 回だけ閉じる
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

/// キャプチャ起動の制御ハンドル
struct WinControl {
    /// wait は読み取りスレッドのみが行う(kill 側はこのロックを取らない)
    child: Mutex<Child>,
    /// 子プロセスのハンドル(`child` が生存中は有効)
    process: isize,
    job: Option<Job>,
}

impl ProcessControl for WinControl {
    fn kill(&self) {
        match &self.job {
            Some(job) => job.terminate(),
            None => {
                // ジョブへ登録できなかった場合は子プロセス単体を終了する
                // SAFETY: `child` を保持している間はハンドルが有効。終了済みでも失敗するだけ
                let _ = unsafe {
                    TerminateProcess(HANDLE(self.process as *mut c_void), KILLED_EXIT_CODE)
                };
            }
        }
    }

    fn wait(&self) -> Option<i32> {
        let mut child = self.child.lock().ok()?;
        child.wait().ok().and_then(|status| status.code())
    }
}

/// 非待機起動用の制御ハンドル(停止・待機ともに行わない)
struct DetachedControl;

impl ProcessControl for DetachedControl {
    fn kill(&self) {}

    fn wait(&self) -> Option<i32> {
        None
    }
}

fn failed(what: &str, e: &std::io::Error) -> PlatformError {
    PlatformError(format!("{what}: {e}"))
}

/// 標準入力パイプへ `bytes` を書き込んで閉じる(別スレッドで実行。相手が読まずに終了した場合の失敗は無視)
fn feed_stdin(mut child: Option<std::process::ChildStdin>, bytes: Vec<u8>) {
    if let Some(mut input) = child.take() {
        std::thread::spawn(move || {
            let _ = input.write_all(&bytes);
            // パイプを閉じて相手へ EOF を通知する
            drop(input);
        });
    }
}

impl ProcessRunner for WinProcessRunner {
    fn start(&self, spec: &ProcessSpec) -> Result<ProcessRun> {
        let mut cmd = Command::new(&spec.program);
        cmd.raw_arg(&spec.arguments);
        if let Some(dir) = &spec.work_dir {
            cmd.current_dir(dir);
        }
        if !spec.capture {
            // 新しいコンソールウィンドウで起動し、完了を待たない
            cmd.creation_flags(CREATE_NEW_CONSOLE);
            if spec.stdin.is_some() {
                cmd.stdin(Stdio::piped());
            }
            let mut child = cmd.spawn().map_err(|e| failed(&spec.program, &e))?;
            if let Some(bytes) = &spec.stdin {
                feed_stdin(child.stdin.take(), bytes.clone());
            }
            return Ok(ProcessRun {
                output: None,
                control: Arc::new(DetachedControl),
            });
        }
        // 標準出力と標準エラー出力を、1 つのパイプにまとめる
        let (reader, writer) = std::io::pipe().map_err(|e| failed("pipe", &e))?;
        let writer_err = writer.try_clone().map_err(|e| failed("pipe", &e))?;
        cmd.stdout(writer);
        cmd.stderr(writer_err);
        // 入力を送らない場合は null デバイスを渡す(入力待ちでの停止を防ぐ)
        cmd.stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().map_err(|e| failed(&spec.program, &e))?;
        // 親側の書き込み端を閉じる(閉じないと子終了後も EOF にならない)
        drop(cmd);
        if let Some(bytes) = &spec.stdin {
            feed_stdin(child.stdin.take(), bytes.clone());
        }
        let process = child.as_raw_handle();
        let job = Job::create().filter(|job| job.assign(HANDLE(process)));
        Ok(ProcessRun {
            output: Some(Box::new(reader)),
            control: Arc::new(WinControl {
                process: process as isize,
                child: Mutex::new(child),
                job,
            }),
        })
    }
}
