//! ハブにおけるタグファイル生成操作。
//!
//! 生成はプロセス内で同時 1 つのみ(実行中はガード `TagMakeMark` を保持する)。ctags は出力をキャプチャしつつ
//! コンソールウィンドウを出さずに起動する。バックグラウンドスレッドが出力を読み取り(先頭分のみ保持)、
//! 終了を待機して終了コードと出力を 1 回の通知で渡す(`pump_tag_make`)。実行中も他操作はブロックしない。
//! アプリ終了時に実行中であれば停止する。

use std::io::{ErrorKind, Read};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use reppuu_config::trf;
use reppuu_platform::{ProcessControl, ProcessSpec};
use reppuu_search::tags::{ctags_arguments, ctags_file_list};

use super::*;
use crate::edit::Notice;
use crate::tagfile::{
    CTAGS_PROGRAM, MAKE_OUTPUT_KEEP_BYTES, MakeResult, TagMakePlan, ansi_code, ansi_encode,
    make_result, output_text, read_folder_entries,
};
use crate::tagfile_ui::TagMakeMark;

/// 出力を 1 回に読むバイト数
const READ_BLOCK_BYTES: usize = 16 * 1024;

/// 実行中のタグファイル生成
pub(super) struct TagMakeRun {
    /// ドロップ(終了)時に実行中フラグを下ろす
    _mark: TagMakeMark,
    control: Arc<dyn ProcessControl>,
    rx: Receiver<TagMakeEnd>,
    /// 起動元ウィンドウ
    origin: WinKey,
    /// タグファイル生成対象フォルダー
    folder: std::path::PathBuf,
}

/// 生成終了通知(読み取りスレッドから)
struct TagMakeEnd {
    /// 終了コード(取得不能時は None)
    exit: Option<i32>,
    /// ctags 出力の先頭部分(通知表示文字数上限まで)
    output: String,
}

impl Hub {
    /// ウィンドウ `key` にエラー通知を表示する(ウィンドウ不在時は何もしない)
    fn tag_make_error(&mut self, key: WinKey, text: String) {
        if let Some(win) = self.wins.get_mut(&key) {
            win.push_error(text);
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
    }

    /// タグファイル生成を開始する。別処理が実行中・ctags 不在・起動失敗時は起動元ウィンドウに通知する
    pub(super) fn start_tag_make(&mut self, origin: WinKey, plan: TagMakePlan) {
        let Some(mark) = TagMakeMark::take() else {
            if let Some(win) = self.wins.get_mut(&origin) {
                win.notices
                    .push(Notice::Message(tr(Id::TagsMakeBusy).to_string()));
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            return;
        };
        let Some(program) = self.common.process_runner.find_program(CTAGS_PROGRAM) else {
            self.tag_make_error(origin, tr(Id::TagsCtagsMissing).to_string());
            return;
        };
        // サブフォルダーを対象にしないときは、フォルダーの中のファイルの名前を、標準入力で渡す
        let stdin = (!plan.subfolders).then(|| {
            let code = ansi_code();
            ctags_file_list(&read_folder_entries(&plan.folder), &|name| {
                ansi_encode(code, name)
            })
        });
        let spec = ProcessSpec {
            program: program.display().to_string(),
            arguments: ctags_arguments(&plan.options, plan.subfolders),
            work_dir: Some(plan.folder.clone()),
            capture: true,
            stdin,
        };
        let run = match self.common.process_runner.start(&spec) {
            Ok(run) => run,
            Err(e) => {
                self.tag_make_error(origin, trf(Id::TagsMakeFailed, &[&e.to_string()]));
                return;
            }
        };
        let Some(mut output) = run.output else {
            run.control.kill();
            return;
        };
        let (tx, rx) = channel();
        let (proxy, control) = (self.proxy.clone(), run.control.clone());
        let spawned = std::thread::Builder::new()
            .name("tag-make".to_string())
            .spawn(move || {
                // 出力は先頭分のみ保持し、残りは読み捨てる(読まないと ctags がパイプ書き込みでブロックする)
                let mut kept: Vec<u8> = Vec::new();
                let mut buf = vec![0u8; READ_BLOCK_BYTES];
                loop {
                    match output.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let room = MAKE_OUTPUT_KEEP_BYTES.saturating_sub(kept.len());
                            kept.extend_from_slice(&buf[..n.min(room)]);
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                let exit = control.wait();
                let output = output_text(&kept, ansi_code());
                let _ = tx.send(TagMakeEnd { exit, output });
                let _ = proxy.send_event(UserEvent::TagMake);
            });
        if let Err(e) = spawned {
            run.control.kill();
            self.tag_make_error(origin, trf(Id::TagsMakeFailed, &[&e.to_string()]));
            return;
        }
        self.with_win(origin, |w| w.set_tag_make_running(true));
        self.tag_make = Some(TagMakeRun {
            _mark: mark,
            control: run.control,
            rx,
            origin,
            folder: plan.folder,
        });
    }

    /// 読み取りスレッドからの通知処理: 終了していれば起動元ウィンドウ(閉じていればアクティブウィンドウ)に
    /// 終了通知を出す。成功時はステータスバー、失敗時はメッセージボックス
    pub(super) fn pump_tag_make(&mut self) {
        let Some(run) = &self.tag_make else {
            return;
        };
        let end = match run.rx.try_recv() {
            Ok(end) => end,
            Err(TryRecvError::Empty) => return,
            // 終了通知が来ずに読み取りスレッドが停止した(終了コード不明)
            Err(TryRecvError::Disconnected) => TagMakeEnd {
                exit: None,
                output: String::new(),
            },
        };
        let Some(run) = self.tag_make.take() else {
            return;
        };
        self.with_win(run.origin, |w| w.set_tag_make_running(false));
        let target = if self.wins.contains_key(&run.origin) {
            Some(run.origin)
        } else {
            self.active
                .filter(|key| self.wins.contains_key(key))
                .or_else(|| self.order.first().copied())
        };
        let Some(target) = target else {
            return;
        };
        match make_result(&run.folder, end.exit, &end.output) {
            MakeResult::Made(text) => self.with_win(target, |w| w.tag_make_done_notice(text)),
            MakeResult::Failed(text) => self.tag_make_error(target, text),
        }
    }

    /// 動いているタグファイルの作成を止める(烈風を終えるとき。プロセスとその子をまとめて止める)
    pub(super) fn cancel_tag_make(&mut self) {
        if let Some(run) = &self.tag_make {
            run.control.kill();
        }
    }
}
