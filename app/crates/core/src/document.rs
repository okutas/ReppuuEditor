//! 文書: 本文と、文書の属性(BOM、改行コード、読み込みの状態)

use std::path::PathBuf;
use std::sync::Arc;

use reppuu_encoding::CharCode;
use reppuu_platform::DiskStamp;

use crate::buffer::TextBuffer;
use crate::eol::{EolCounts, EolKind, EolMode};
use crate::loader::LoadEvent;
use crate::reader::{ReadError, ReadSummary};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// 読み込み中ではない
    Idle,
    /// 読み込み中(編集はできない)
    Loading { file_len: u64, read_bytes: u64 },
}

pub struct Document {
    pub buffer: TextBuffer,
    /// ファイルのパス。新規の文書は None
    pub path: Option<PathBuf>,
    /// UTF-8 の BOM(本文には入れず、保存のときに付け直す)
    pub bom: bool,
    /// 文字コード(読み込みで決まった文字コード。新規の文書は UTF-8)。本文は常に UTF-8 で持つ
    pub code: CharCode,
    /// 「文字コードの指定」で、次の保存で使う文字コード・BOM だけを変えた(本文は変えていない)。
    /// 保存できたら false に戻る。true の間は、本文に変更が無くても保存し、閉じるときに確認する
    pub charset_changed: bool,
    /// 入力改行コード: Enter で入る改行と、貼り付けた文字列の改行をそろえる先。
    /// 開いたときはファイルの最初の改行の種類(無ければ CRLF)。本文の改行は変えない
    pub input_eol: EolKind,
    pub load: LoadState,
    /// 変更があるか
    pub modified: bool,
    /// ディスク上のファイルのスタンプ情報(読み込み開始時・保存完了時のもの。無題や取得失敗時は None)
    pub disk: Option<DiskStamp>,
}

/// `apply` の結果
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    /// 本文が増えた、または進捗が変わった
    Progress,
    /// 読み込みが終わった
    Finished,
    /// 読み込みに失敗した(中止を含む)。文書内容の初期化は呼び出し側が行う
    Failed(ReadError),
}

impl Document {
    /// 空の文書(新規の文書の既定: BOM なし、CRLF)
    pub fn empty(path: Option<PathBuf>) -> Self {
        Self::empty_with(path, EolMode::Ascii)
    }

    /// 改行モード指定付き `empty`(本文の改行カウントは `eol_mode` に固定され、後から変更できない)
    pub fn empty_with(path: Option<PathBuf>, eol_mode: EolMode) -> Self {
        Self {
            buffer: TextBuffer::new_with(eol_mode),
            path,
            bom: false,
            code: CharCode::DEFAULT,
            charset_changed: false,
            input_eol: EolKind::Crlf,
            load: LoadState::Idle,
            modified: false,
            disk: None,
        }
    }

    /// これからファイルを読む文書
    pub fn loading(path: PathBuf) -> Self {
        Self::loading_with(path, EolMode::Ascii)
    }

    /// 改行モード指定付き `loading`
    pub fn loading_with(path: PathBuf, eol_mode: EolMode) -> Self {
        let mut d = Self::empty_with(Some(path), eol_mode);
        d.load = LoadState::Loading {
            file_len: 0,
            read_bytes: 0,
        };
        d
    }

    /// 文書全体の CRLF・LF・CR の数(チャンクの数の合計。編集の後も正しい)
    pub fn eol_counts(&self) -> EolCounts {
        self.buffer.eol_counts()
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.load, LoadState::Loading { .. })
    }

    /// 読み込みの進捗(0〜100)。読み込み中でなければ None
    pub fn load_percent(&self) -> Option<u32> {
        match self.load {
            LoadState::Loading {
                file_len,
                read_bytes,
            } => Some(
                (read_bytes.min(file_len) * 100)
                    .checked_div(file_len)
                    .unwrap_or(0) as u32,
            ),
            LoadState::Idle => None,
        }
    }

    /// 全体の行数の見込み。読み込み中は、ここまでの行数をファイルの大きさへ伸ばして見積もる
    pub fn estimated_lines(&self) -> usize {
        let known = self.buffer.len_lines();
        match self.load {
            LoadState::Loading {
                file_len,
                read_bytes,
            } if read_bytes > 0 => {
                let est = (known as u128 * u128::from(file_len) / u128::from(read_bytes)) as usize;
                est.max(known)
            }
            _ => known,
        }
    }

    /// 読み込みイベントを反映する
    pub fn apply(&mut self, ev: LoadEvent) -> Applied {
        match ev {
            LoadEvent::Header {
                file_len,
                code,
                bom,
            } => {
                self.code = code;
                self.bom = bom;
                self.load = LoadState::Loading {
                    file_len,
                    read_bytes: 0,
                };
                Applied::Progress
            }
            LoadEvent::Chunk { chunk, read_bytes } => {
                let had_eol = self.buffer.eol_counts().total() > 0;
                self.buffer.push_chunk(Arc::new(chunk));
                // 最初の改行が来たら、入力改行コードをその時点で決める(読み込み中のステータスバーのため)
                if !had_eol && let Some(k) = self.buffer.first_eol() {
                    self.input_eol = k;
                }
                if let LoadState::Loading { file_len, .. } = self.load {
                    self.load = LoadState::Loading {
                        file_len,
                        read_bytes,
                    };
                }
                Applied::Progress
            }
            LoadEvent::LongLines(lines) => {
                self.buffer.push_long_lines(lines);
                Applied::Progress
            }
            LoadEvent::Done(ReadSummary { bom, stamp, .. }) => {
                self.bom = bom;
                self.disk = stamp;
                // 入力改行コードは、ファイルの最初の改行。改行が無ければ CRLF
                self.input_eol = self.buffer.first_eol().unwrap_or(EolKind::Crlf);
                self.load = LoadState::Idle;
                Applied::Finished
            }
            LoadEvent::Failed(e) => Applied::Failed(e),
        }
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/document/tests.rs"]
mod tests;
