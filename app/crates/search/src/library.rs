//! 正規表現ライブラリ（外部 DLL）でコンパイルしたパターン。照合対象文字列は UTF-8 で受け取り、
//! ライブラリには UTF-16 で渡し、返された位置を UTF-8 のバイト位置に変換して返す。

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use reppuu_platform::{PatternId, RegexLibrary};

/// 正規表現ライブラリでコンパイルしたパターン。ドロップ時に解放する
#[derive(Debug)]
pub struct LibraryRegex {
    lib: Arc<dyn RegexLibrary>,
    id: PatternId,
    groups: usize,
}

impl LibraryRegex {
    /// `options` はそのままライブラリに渡す。エラー時はライブラリが返したメッセージ
    pub fn new(lib: &Arc<dyn RegexLibrary>, pattern: &str, options: &str) -> Result<Self, String> {
        let (id, groups) = lib.compile(pattern, options)?;
        Ok(Self {
            lib: lib.clone(),
            id,
            groups,
        })
    }

    /// キャプチャグループ数（全体を表す 0 を含む）
    pub fn group_count(&self) -> usize {
        self.groups
    }

    /// `text` の `from`（UTF-8 のバイト位置、文字境界）から検索し、一致すればグループごとの範囲
    /// （UTF-8 のバイト位置。0 は全体、一致しなかったグループは `None`）を返す。実行時エラーは一致なしとして扱う
    pub fn captures_from(&self, text: &str, from: usize) -> Option<Vec<Option<Range<usize>>>> {
        if from > text.len() {
            return None;
        }
        WIDE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.prepare(text)?;
            let from16 = cache.to_utf16(from);
            let found = self.lib.find(self.id, &cache.wide, from16).ok()??;
            Some(
                found
                    .into_iter()
                    .map(|part| {
                        part.map(|r| cache.to_utf8(r.start)..cache.to_utf8(r.end))
                            .filter(|r| r.start <= r.end)
                    })
                    .collect(),
            )
        })
    }
}

impl Drop for LibraryRegex {
    fn drop(&mut self) {
        self.lib.free(self.id);
    }
}

thread_local! {
    /// このスレッドで最後に変換した文字列（同じ文字列で連続して呼ばれた場合は再利用する。スレッドローカルなので競合しない）
    static WIDE: RefCell<WideText> = const { RefCell::new(WideText::new()) };
}

/// UTF-8 文字列を UTF-16 に変換した結果と、位置の対応表
struct WideText {
    /// 変換元の文字列
    source: String,
    /// `source` を UTF-16 に変換したもの
    wide: Vec<u16>,
    /// UTF-8 のバイト位置 → UTF-16 位置（`source.len() + 1` 要素。文字の途中のバイトは、その文字の先頭位置）。
    /// ASCII のみの文字列では空（両位置が一致するため）
    to16: Vec<u32>,
    /// UTF-16 位置 → UTF-8 のバイト位置（`wide.len() + 1` 要素。サロゲートペアの 2 つ目は、その文字の先頭位置）。
    /// ASCII のみの文字列では空
    to8: Vec<u32>,
    /// `source` が変換済みか（初回呼び出しで空文字列も変換させるため）
    ready: bool,
}

impl WideText {
    const fn new() -> Self {
        Self {
            source: String::new(),
            wide: Vec::new(),
            to16: Vec::new(),
            to8: Vec::new(),
            ready: false,
        }
    }

    /// `text` を変換して保持する（前回と同じ文字列なら再利用する）。位置を 32 ビットで表せない長さなら `None`
    fn prepare(&mut self, text: &str) -> Option<()> {
        if self.ready && self.source == text {
            return Some(());
        }
        // 変換途中で失敗したときに古い対応表が使われないようリセットしておく
        self.ready = false;
        u32::try_from(text.len()).ok()?;
        self.source.clear();
        self.source.push_str(text);
        self.wide.clear();
        self.to16.clear();
        self.to8.clear();
        if text.is_ascii() {
            self.wide.extend(text.bytes().map(u16::from));
        } else {
            self.to16.reserve(text.len() + 1);
            self.to8.reserve(text.len() + 1);
            for (at, c) in text.char_indices() {
                let at16 = self.wide.len() as u32;
                let mut buf = [0u16; 2];
                let units = c.encode_utf16(&mut buf);
                self.to16.extend(std::iter::repeat_n(at16, c.len_utf8()));
                self.to8.extend(std::iter::repeat_n(at as u32, units.len()));
                self.wide.extend_from_slice(units);
            }
            self.to16.push(self.wide.len() as u32);
            self.to8.push(text.len() as u32);
        }
        self.ready = true;
        Some(())
    }

    /// UTF-8 のバイト位置を UTF-16 位置に変換する
    fn to_utf16(&self, at: usize) -> usize {
        if self.to16.is_empty() {
            at
        } else {
            self.to16.get(at).map_or(self.wide.len(), |&p| p as usize)
        }
    }

    /// UTF-16 位置を UTF-8 のバイト位置に変換する
    fn to_utf8(&self, at: usize) -> usize {
        if self.to8.is_empty() {
            at.min(self.source.len())
        } else {
            self.to8.get(at).map_or(self.source.len(), |&p| p as usize)
        }
    }
}
