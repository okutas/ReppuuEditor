//! CSV のフォーマット定義: 区切り文字と囲み文字の組。

/// 区切り文字(4 種)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delimiter {
    Comma,
    Tab,
    Semicolon,
    Bar,
}

impl Delimiter {
    /// 全 4 種(判定候補のデフォルト順)
    pub const ALL: [Delimiter; 4] = [
        Delimiter::Comma,
        Delimiter::Tab,
        Delimiter::Semicolon,
        Delimiter::Bar,
    ];

    /// 本文(UTF-8)上の 1 バイト表現
    pub const fn byte(self) -> u8 {
        match self {
            Delimiter::Comma => b',',
            Delimiter::Tab => b'\t',
            Delimiter::Semicolon => b';',
            Delimiter::Bar => b'|',
        }
    }
}

/// 囲み文字(囲みなしを含む)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quote {
    /// `"`
    Double,
    /// `'`
    Single,
    /// 囲みなし
    None,
}

impl Quote {
    /// 本文上の 1 バイト表現。囲みなしの場合は None
    pub const fn byte(self) -> Option<u8> {
        match self {
            Quote::Double => Some(b'"'),
            Quote::Single => Some(b'\''),
            Quote::None => None,
        }
    }
}

/// 文書 1 件の CSV 解析フォーマット
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub delimiter: Delimiter,
    pub quote: Quote,
}

impl Default for Format {
    /// カンマ区切り、`"` 囲み
    fn default() -> Self {
        Self {
            delimiter: Delimiter::Comma,
            quote: Quote::Double,
        }
    }
}
