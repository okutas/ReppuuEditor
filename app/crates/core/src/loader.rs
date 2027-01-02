//! バックグラウンドスレッドでの読み込み。
//! チャンクと進捗をチャネル経由で UI スレッドへ送り、`wake` で UI スレッドを起こす。

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use reppuu_encoding::CharCode;
use reppuu_platform::DiskStamp;

use crate::chunk::Chunk;
use crate::eol::EolMode;
use crate::reader::{
    OpenMode, ReadError, ReadSummary, read_chunks_full_eol, read_chunks_internal_eol,
};
use crate::segments::{LongLine, SegmentBuilder, SegmentConfig};

/// 読み込みスレッドから UI スレッドへ送る通知
#[derive(Debug)]
pub enum LoadEvent {
    /// 最初に1回。ファイルの大きさ、読む文字コード(自動判定の結果を含む)、BOM の有無
    Header {
        file_len: u64,
        code: CharCode,
        bom: bool,
    },
    /// 本文の続き。`read_bytes` はここまでに読んだバイト数(BOM を含む。進捗用)
    Chunk { chunk: Chunk, read_bytes: u64 },
    /// 直前までのチャンクで行が終了した超長い行の区間情報(`LoadHandle::start_with` で指定した場合のみ)。
    /// 行頭の位置は本文の先頭(BOM を除く)から
    LongLines(Vec<LongLine>),
    /// 最後まで読んだ
    Done(ReadSummary),
    /// 読めなかった(ファイルを開けない、など)。中止は `Cancelled`
    Failed(ReadError),
}

/// 読み込みの指定(文字コードの指定とは別)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
    /// 最初の 64KB の中にヘッダー部(空行の手前まで)があれば、符号化された語を復号して本文にする
    pub decode_mime_header: bool,
    /// 文字コードの自動判別で、UTF-8 としても CESU-8 としても正しいファイルを CESU-8 とする
    pub prefer_cesu8: bool,
    /// 改行として見る範囲(読んだチャンクと、長い行の区間の作り方が、この指定で改行を見る)。既定は CR・LF だけ
    pub eol_mode: EolMode,
}

/// 読み込む元
#[derive(Clone, Copy, Debug)]
enum Source {
    /// ファイル(文字コードを判定するか、指定する)
    File(OpenMode, LoadOptions),
    /// 内部の本文を書いたファイル(復元用の書き出し)。文字コードと BOM は、文書の属性として渡す
    Internal {
        code: CharCode,
        bom: bool,
        eol_mode: EolMode,
    },
}

/// 実行中の読み込み
pub struct LoadHandle {
    pub path: PathBuf,
    pub events: Receiver<LoadEvent>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LoadHandle {
    /// 読み込みを開始する。`wake` は通知をチャネルへ送った後に呼ばれる(別スレッドから呼び出される)
    pub fn start(path: &Path, wake: impl Fn() + Send + 'static) -> Self {
        Self::start_with(path, wake, None)
    }

    /// `segments` があれば長い行の区間情報もこのスレッドで構築する(UI と同じ桁計算を使用)。文字コードは自動判定
    pub fn start_with(
        path: &Path,
        wake: impl Fn() + Send + 'static,
        segments: Option<SegmentConfig>,
    ) -> Self {
        Self::start_mode(path, wake, segments, OpenMode::Auto)
    }

    /// 文字コードの指定つき(`OpenMode::Code` なら、自動判定をしない)
    pub fn start_mode(
        path: &Path,
        wake: impl Fn() + Send + 'static,
        segments: Option<SegmentConfig>,
        mode: OpenMode,
    ) -> Self {
        Self::start_options(path, wake, segments, mode, LoadOptions::default())
    }

    /// 読み込みの指定(`LoadOptions`)つき
    pub fn start_options(
        path: &Path,
        wake: impl Fn() + Send + 'static,
        segments: Option<SegmentConfig>,
        mode: OpenMode,
        options: LoadOptions,
    ) -> Self {
        Self::start_source(path, wake, segments, Source::File(mode, options))
    }

    /// 内部本文ファイル(復元用データ)をデコードや退避文字の変換なしでそのまま読み込む。
    /// 文書の文字コード・BOM には元ファイルの `code`・`bom` を設定し、改行認識範囲は `eol_mode` に従う
    pub fn start_internal_eol(
        path: &Path,
        wake: impl Fn() + Send + 'static,
        segments: Option<SegmentConfig>,
        code: CharCode,
        bom: bool,
        eol_mode: EolMode,
    ) -> Self {
        Self::start_source(
            path,
            wake,
            segments,
            Source::Internal {
                code,
                bom,
                eol_mode,
            },
        )
    }

    fn start_source(
        path: &Path,
        wake: impl Fn() + Send + 'static,
        segments: Option<SegmentConfig>,
        source: Source,
    ) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let (path, cancel) = (path.to_path_buf(), cancel.clone());
            std::thread::spawn(move || run(&path, &tx, &cancel, &wake, segments, source))
        };
        Self {
            path: path.to_path_buf(),
            events: rx,
            cancel,
            thread: Some(thread),
        }
    }

    /// 中止を要求する(スレッドは次の 64KB 読み込み前に停止する)
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for LoadHandle {
    fn drop(&mut self) {
        // ドロップ時は中止を要求するだけで終了を待たない(UI スレッドをブロックしない)
        self.cancel();
        drop(self.thread.take());
    }
}

fn run(
    path: &Path,
    tx: &Sender<LoadEvent>,
    cancel: &AtomicBool,
    wake: &dyn Fn(),
    segments: Option<SegmentConfig>,
    source: Source,
) {
    let eol_mode = match source {
        Source::File(_, options) => options.eol_mode,
        Source::Internal { eol_mode, .. } => eol_mode,
    };
    let mut builder = segments.map(|cfg| SegmentBuilder::new_with(cfg, eol_mode));
    // 受信側がドロップ済みなら送信失敗となるが、それは中断の合図でもある
    let send = |ev: LoadEvent| -> bool {
        let ok = tx.send(ev).is_ok();
        wake();
        ok
    };
    // 書き込みを禁止せずに開く(Windows の std は読み取りで共有を許す)
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            send(LoadEvent::Failed(ReadError::Io(e.to_string())));
            return;
        }
    };
    // 読み込み開始時のディスクスタンプ(読み込み中の外部変更を後で検知できるよう、読む前に取得する)
    let meta = file.metadata().ok();
    let file_len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    let stamp = meta.as_ref().map(DiskStamp::from_metadata);
    let mut on_chunk = |chunk: Chunk, read_bytes: u64| {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        // 長い行の区間は、チャンクを渡す前にこのスレッドで作る(行が終わったものだけ、あとで渡す)
        let long = builder.as_mut().map(|b| b.feed(chunk.as_str()));
        let ok = send(LoadEvent::Chunk { chunk, read_bytes });
        if let Some(long) = long.filter(|l| !l.is_empty()) {
            send(LoadEvent::LongLines(long));
        }
        ok
    };
    let result = match source {
        Source::File(mode, options) => read_chunks_full_eol(
            file,
            mode,
            options.decode_mime_header,
            options.prefer_cesu8,
            options.eol_mode,
            |code, bom| {
                send(LoadEvent::Header {
                    file_len,
                    code,
                    bom,
                });
            },
            &mut on_chunk,
        ),
        Source::Internal { code, bom, .. } => read_chunks_internal_eol(
            file,
            eol_mode,
            || {
                send(LoadEvent::Header {
                    file_len,
                    code,
                    bom,
                });
            },
            &mut on_chunk,
        )
        // 完了通知には BOM の有無も含まれるため、渡された属性に合わせる
        .map(|mut sum| {
            sum.bom = bom;
            sum
        }),
    };
    match result {
        Ok(mut sum) => {
            // 復元用ファイルのスタンプは元ファイルのものではないため設定しない(呼び出し側で元ファイルのスタンプを設定する)
            sum.stamp = matches!(source, Source::File(..))
                .then_some(stamp)
                .flatten();
            if let Some(long) = builder
                .as_mut()
                .map(SegmentBuilder::finish)
                .filter(|l| !l.is_empty())
            {
                send(LoadEvent::LongLines(long));
            }
            send(LoadEvent::Done(sum));
        }
        Err(e) => {
            send(LoadEvent::Failed(e));
        }
    }
    // file は read_chunks が持っていて、ここまでに閉じている
}

#[cfg(test)]
#[path = "../../../test/core/unit/loader/tests.rs"]
mod tests;
