//! バイト列を行単位に分割するユーティリティ（ファイル全体をメモリに載せない）。
//!
//! 読み込みチャンクを順に渡すと、行が完成するたびにコールバックを呼ぶ。チャンク境界で行や CR+LF が分断されても正しく分割する。
//! 1 行が上限を超えたら上限までを渡して切り詰めフラグを立て、残りを破棄する。

use std::ops::ControlFlow;

use memchr::{memchr, memchr2};

const CR: u8 = b'\r';
const LF: u8 = b'\n';

/// 行終端として扱う文字
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Terminators {
    /// LF のみ（CR は行内容として扱う）
    Lf,
    /// CR・LF・CRLF（いずれも 1 つの改行として扱う）
    Any,
}

/// 行分割器
pub(crate) struct LineSplitter {
    terminators: Terminators,
    /// 1 行あたり保持する最大バイト数
    cap: usize,
    /// チャンクをまたいだ行のここまでの内容
    buf: Vec<u8>,
    /// 現在の行が上限を超えて超過分を破棄したか
    cut: bool,
    /// 直前の行終端の後ろにバイトがあったか
    open_line: bool,
    /// 直前のチャンクが CR で終わった（次チャンク先頭の LF は同じ改行）
    after_cr: bool,
}

impl LineSplitter {
    pub(crate) fn new(terminators: Terminators, cap: usize) -> LineSplitter {
        LineSplitter {
            terminators,
            cap,
            buf: Vec::new(),
            cut: false,
            open_line: false,
            after_cr: false,
        }
    }

    /// チャンク `chunk` を入力する。行が完成するたびに `sink(行, 切り詰めフラグ)` を呼ぶ（改行は含めない）。
    /// `sink` が `Break` を返したらそこで停止し `Break` を返す
    pub(crate) fn feed(
        &mut self,
        chunk: &[u8],
        sink: &mut impl FnMut(&[u8], bool) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let mut pos = 0;
        if self.after_cr {
            self.after_cr = false;
            if chunk.first() == Some(&LF) {
                pos = 1;
            }
        }
        while pos < chunk.len() {
            let rest = &chunk[pos..];
            let found = match self.terminators {
                Terminators::Lf => memchr(LF, rest),
                Terminators::Any => memchr2(CR, LF, rest),
            };
            let Some(i) = found else {
                self.push(rest);
                break;
            };
            let piece = &rest[..i];
            let term = rest[i];
            pos += i + 1;
            if self.buf.is_empty() {
                // チャンク内に収まった行はコピーせずに渡す
                let cut = piece.len() > self.cap;
                let line = if cut { &piece[..self.cap] } else { piece };
                sink(line, cut)?;
            } else {
                self.push(piece);
                let cut = self.cut;
                let line = std::mem::take(&mut self.buf);
                let flow = sink(&line, cut);
                // 取り出したバッファを再利用する
                self.buf = line;
                self.buf.clear();
                self.cut = false;
                flow?;
            }
            self.open_line = false;
            if self.terminators == Terminators::Any && term == CR {
                match chunk.get(pos) {
                    Some(&LF) => pos += 1,
                    Some(_) => {}
                    None => self.after_cr = true,
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// 入力終端。改行で終わっていない最終行があれば渡す
    pub(crate) fn finish(
        &mut self,
        sink: &mut impl FnMut(&[u8], bool) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        if !self.open_line {
            return ControlFlow::Continue(());
        }
        self.open_line = false;
        let cut = self.cut;
        let line = std::mem::take(&mut self.buf);
        self.cut = false;
        sink(&line, cut)
    }

    /// 行途中のバイトを追加する（上限超過分は破棄する）
    fn push(&mut self, piece: &[u8]) {
        if piece.is_empty() {
            return;
        }
        self.open_line = true;
        let room = self.cap.saturating_sub(self.buf.len());
        if piece.len() > room {
            self.buf.extend_from_slice(&piece[..room]);
            self.cut = true;
        } else {
            self.buf.extend_from_slice(piece);
        }
    }
}
