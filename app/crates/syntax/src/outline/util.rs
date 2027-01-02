//! 各解析方式で共通に使うユーティリティ: 文字種判定、バイト列走査、見出し階層の算出

/// 行頭の空白(飛ばす文字)
pub(crate) const INDENT_CHARS: [char; 3] = [' ', '　', '\t'];

/// 識別子に使えるバイト(ASCII 英数字・`_`・UTF-8 マルチバイト文字)
pub(crate) fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// 空白(半角空白とタブ)
pub(crate) fn is_space(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// `i` から空白を飛ばした位置
pub(crate) fn skip_space(m: &[u8], mut i: usize) -> usize {
    while i < m.len() && is_space(m[i]) {
        i += 1;
    }
    i
}

/// `i` から始まる名前の終わり
pub(crate) fn ident_end(m: &[u8], mut i: usize) -> usize {
    while i < m.len() && is_ident(m[i]) {
        i += 1;
    }
    i
}

/// 元の行の `a..b`。文字境界でなければ空文字列
pub(crate) fn slice(raw: &str, a: usize, b: usize) -> &str {
    raw.get(a..b).unwrap_or("")
}

/// 半角英字の大小を区別せずに `word` と同じか
pub(crate) fn eq_ci(m: &[u8], word: &str) -> bool {
    m.eq_ignore_ascii_case(word.as_bytes())
}

/// 末尾の空白を除いた長さ
pub(crate) fn trimmed_len(m: &[u8]) -> usize {
    let mut n = m.len();
    while n > 0 && is_space(m[n - 1]) {
        n -= 1;
    }
    n
}

/// 見出しレベル(小さいほど上位階層)から深さを決定する。
/// スタックには現在レベルより小さい値のみ残し、その要素数を深さとする(1 → 3 → 2 なら 0, 1, 1)
#[derive(Debug, Default)]
pub(crate) struct LevelPath {
    path: Vec<usize>,
}

impl LevelPath {
    pub(crate) fn place(&mut self, level: usize) -> usize {
        self.path.retain(|&l| l < level);
        let depth = self.path.len();
        self.path.push(level);
        depth
    }
}
