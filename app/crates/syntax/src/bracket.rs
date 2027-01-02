//! 対応括弧のペア定義と、ネストを数えて対応括弧を探す処理。
//! 本文の型に依存せず、チャンク文字列を順に受け取って走査する(大きな本文を一括で文字列化しないため)。

/// 括弧ペア(開き, 閉じ)。半角 5 組と全角 13 組
pub const BRACKET_PAIRS: [(char, char); 18] = [
    ('(', ')'),
    ('{', '}'),
    ('[', ']'),
    ('<', '>'),
    // ｢ ｣(半角の鉤括弧)
    ('\u{FF62}', '\u{FF63}'),
    // 【 】
    ('\u{3010}', '\u{3011}'),
    // 『 』
    ('\u{300E}', '\u{300F}'),
    // 「 」
    ('\u{300C}', '\u{300D}'),
    // ＜ ＞
    ('\u{FF1C}', '\u{FF1E}'),
    // ≪ ≫
    ('\u{226A}', '\u{226B}'),
    // 《 》
    ('\u{300A}', '\u{300B}'),
    // 全角の丸括弧
    ('\u{FF08}', '\u{FF09}'),
    // 〈 〉
    ('\u{3008}', '\u{3009}'),
    // ｛ ｝
    ('\u{FF5B}', '\u{FF5D}'),
    // 〔 〕
    ('\u{3014}', '\u{3015}'),
    // ［ ］
    ('\u{FF3B}', '\u{FF3D}'),
    // “ ”
    ('\u{201C}', '\u{201D}'),
    // 〝 〟
    ('\u{301D}', '\u{301F}'),
];

/// 括弧 `c` のペア番号と開き括弧かどうか。括弧でなければ None
pub fn bracket_of(c: char) -> Option<(usize, bool)> {
    BRACKET_PAIRS
        .iter()
        .enumerate()
        .find_map(|(i, &(open, close))| {
            if c == open {
                Some((i, true))
            } else if c == close {
                Some((i, false))
            } else {
                None
            }
        })
}

/// 対を探す向き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanDir {
    /// 開き括弧から、本文の後ろへ
    Forward,
    /// 閉じ括弧から、本文の前へ
    Backward,
}

/// 括弧 1 文字の UTF-8 バイト列
#[derive(Clone, Copy, Debug)]
struct Encoded {
    bytes: [u8; 4],
    len: usize,
}

impl Encoded {
    fn new(c: char) -> Self {
        let mut bytes = [0u8; 4];
        let len = c.encode_utf8(&mut bytes).len();
        Self { bytes, len }
    }

    fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn first(&self) -> u8 {
        self.bytes[0]
    }

    fn last(&self) -> u8 {
        self.bytes[self.len - 1]
    }
}

/// ネストを数えながら対応括弧を探す。対象ペアの開き・閉じのみを数え、ほかの括弧は無視する。
/// チャンクは文字境界で区切った `&str` を、探索方向の順に渡す
#[derive(Clone, Copy, Debug)]
pub struct BracketScan {
    open: char,
    close: char,
    open_enc: Encoded,
    close_enc: Encoded,
    dir: ScanDir,
    /// 探し始めた括弧の後ろで開いている、同じ組の括弧の数
    depth: usize,
}

impl BracketScan {
    /// 括弧 `c` の対応括弧を探すスキャナを生成する。開き括弧なら後方、閉じ括弧なら前方へ探索し、括弧でなければ None
    pub fn from_bracket(c: char) -> Option<Self> {
        let (index, is_open) = bracket_of(c)?;
        let (open, close) = BRACKET_PAIRS[index];
        Some(Self {
            open,
            close,
            open_enc: Encoded::new(open),
            close_enc: Encoded::new(close),
            dir: if is_open {
                ScanDir::Forward
            } else {
                ScanDir::Backward
            },
            depth: 0,
        })
    }

    pub fn dir(&self) -> ScanDir {
        self.dir
    }

    /// 探索対象の対応括弧(開始括弧の反対側)
    pub fn partner(&self) -> char {
        match self.dir {
            ScanDir::Forward => self.close,
            ScanDir::Backward => self.open,
        }
    }

    /// チャンク `piece`(本文の位置 `base` から開始)を走査する。対応括弧が見つかれば本文上の位置を返す。
    /// 後方探索では先頭から末尾へ、前方探索では末尾から先頭へチャンクを順に渡す。
    /// 見つからなければネスト状態を保持して None を返す(次のチャンクを渡す)
    pub fn feed(&mut self, piece: &str, base: usize) -> Option<usize> {
        let bytes = piece.as_bytes();
        match self.dir {
            ScanDir::Forward => self.feed_forward(bytes, base),
            ScanDir::Backward => self.feed_backward(bytes, base),
        }
    }

    fn feed_forward(&mut self, bytes: &[u8], base: usize) -> Option<usize> {
        let (open, close) = (self.open_enc, self.close_enc);
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == open.first() && bytes[i..].starts_with(open.as_slice()) {
                self.depth += 1;
                i += open.len;
            } else if b == close.first() && bytes[i..].starts_with(close.as_slice()) {
                if self.depth == 0 {
                    return Some(base + i);
                }
                self.depth -= 1;
                i += close.len;
            } else {
                i += 1;
            }
        }
        None
    }

    fn feed_backward(&mut self, bytes: &[u8], base: usize) -> Option<usize> {
        let (open, close) = (self.open_enc, self.close_enc);
        let mut end = bytes.len();
        while end > 0 {
            let b = bytes[end - 1];
            if b == close.last() && bytes[..end].ends_with(close.as_slice()) {
                self.depth += 1;
                end -= close.len;
            } else if b == open.last() && bytes[..end].ends_with(open.as_slice()) {
                if self.depth == 0 {
                    return Some(base + end - open.len);
                }
                self.depth -= 1;
                end -= open.len;
            } else {
                end -= 1;
            }
        }
        None
    }
}
