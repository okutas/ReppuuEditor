//! 色分けの値の型: 行頭の状態、色の種類、色分けの区間

use reppuu_platform::COLOR_NAMES;

use crate::COMMENT_COLUMN_MAX;

/// 行をまたぐ文字列の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteKind {
    /// ふつうの引用符
    Plain,
    /// 引用符 3 つで囲む文字列
    Triple,
    /// `@"…"`(引用符 2 つで引用符 1 つ。`\` は普通の文字)
    Verbatim,
    /// 生文字列。区切りは長さとハッシュ値で保持する(テーブルを持たず小さい値のまま比較できる)
    Raw { hash: u32, len: u8 },
}

/// 文字列の中の状態: 始めた引用符(`'` か `"`)と種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quote {
    pub ch: u8,
    pub kind: QuoteKind,
}

/// ヒアドキュメントの終わりの行の探し方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeredocEnd {
    /// 前の空白を除いた行頭が ID で、その次が英数字・`_` でない行
    Php,
    /// 行全体が ID の行
    Exact,
    /// 前のタブを除くと、行全体が ID の行(`<<-`)
    Tabs,
    /// 前の空白・タブを除くと、行全体が ID の行(`<<~`)
    Spaces,
}

/// ヒアドキュメント終端の ID。文字列自体は保持せず、長さとハッシュ値で持つ
/// (生文字列の区切りと同じ方式。状態表の各チェックポイントのサイズを増やさないため)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heredoc {
    pub hash: u32,
    pub len: u8,
    pub end: HeredocEnd,
}

/// 色分けの途中状態。行頭状態として保持・比較できる
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineState {
    /// 何の中でもない
    #[default]
    Normal,
    /// ブロックコメント(0 が 1 つ目、1 が 2 つ目)の中
    Block(u8),
    /// 行コメントの途中(行の途中からの色分けでだけ現れる。行末で普通に戻る)
    LineComment,
    /// 文字列の中
    Str(Quote),
    /// `#if 0` の範囲の中(深さ 1〜255。`#if`・`#ifdef`・`#ifndef` で深くなる)
    If0(u8),
    /// ヒアドキュメントの始まりの印を読んだ行の、残り(普通の色分けで読み、行末でヒアドキュメントの中になる)
    HeredocHead(Heredoc),
    /// ヒアドキュメントの中
    Heredoc(Heredoc),
}

/// 桁の指定があるコメントが始まれない桁(行の途中から数え始めたときの桁)
pub(crate) const COL_FAR: u32 = COMMENT_COLUMN_MAX + 1;

/// 色分け走査の現在位置: 状態と次に読む文字の桁(行頭からの文字数。桁指定コメントのみ使用)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    pub state: LineState,
    pub(crate) col: u32,
}

impl Default for Scan {
    /// 本文の先頭: 普通の状態の行頭
    fn default() -> Self {
        Scan::line_head(LineState::Normal)
    }
}

impl Scan {
    /// 行頭から始める
    pub const fn line_head(state: LineState) -> Scan {
        Scan { state, col: 0 }
    }

    /// 行の途中から始める(桁は分からないので、桁の指定のあるコメントは始まらない)
    pub const fn mid_line(state: LineState) -> Scan {
        Scan {
            state,
            col: COL_FAR,
        }
    }
}

/// 色の種類。色項目 1 つに対応する(色分け対象項目のみ)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hue {
    Comment,
    SingleQuote,
    DoubleQuote,
    Number,
    Url,
    /// 強調キーワード(0〜9 が 1〜10)
    Keyword(u8),
    /// 正規表現キーワード(0〜9 が 1〜10)
    Regex(u8),
    /// `#if 0` の範囲
    If0,
    /// ヒアドキュメント
    Heredoc,
}

/// 強調キーワード・正規表現キーワードの数
pub const HUE_GROUP: usize = 10;
/// `Hue` の数
pub const HUE_COUNT: usize = 5 + HUE_GROUP * 2 + 2;

/// 色の項目の名前(設定ファイルのキー)。`Hue::index` の順
const HUE_NAMES: [&str; HUE_COUNT] = [
    COLOR_NAMES.comment,
    COLOR_NAMES.single_quote,
    COLOR_NAMES.double_quote,
    COLOR_NAMES.number,
    COLOR_NAMES.url,
    COLOR_NAMES.keyword1,
    COLOR_NAMES.keyword2,
    COLOR_NAMES.keyword3,
    COLOR_NAMES.keyword4,
    COLOR_NAMES.keyword5,
    COLOR_NAMES.keyword6,
    COLOR_NAMES.keyword7,
    COLOR_NAMES.keyword8,
    COLOR_NAMES.keyword9,
    COLOR_NAMES.keyword10,
    COLOR_NAMES.regex1,
    COLOR_NAMES.regex2,
    COLOR_NAMES.regex3,
    COLOR_NAMES.regex4,
    COLOR_NAMES.regex5,
    COLOR_NAMES.regex6,
    COLOR_NAMES.regex7,
    COLOR_NAMES.regex8,
    COLOR_NAMES.regex9,
    COLOR_NAMES.regex10,
    COLOR_NAMES.if0,
    COLOR_NAMES.heredoc,
];

impl Hue {
    /// 配列上のインデックス(0..`HUE_COUNT`)
    pub fn index(self) -> usize {
        match self {
            Hue::Comment => 0,
            Hue::SingleQuote => 1,
            Hue::DoubleQuote => 2,
            Hue::Number => 3,
            Hue::Url => 4,
            Hue::Keyword(n) => 5 + usize::from(n).min(HUE_GROUP - 1),
            Hue::Regex(n) => 5 + HUE_GROUP + usize::from(n).min(HUE_GROUP - 1),
            Hue::If0 => 5 + HUE_GROUP * 2,
            Hue::Heredoc => 5 + HUE_GROUP * 2 + 1,
        }
    }

    /// インデックスから復元する
    pub fn from_index(index: usize) -> Option<Hue> {
        match index {
            0 => Some(Hue::Comment),
            1 => Some(Hue::SingleQuote),
            2 => Some(Hue::DoubleQuote),
            3 => Some(Hue::Number),
            4 => Some(Hue::Url),
            i if i < 5 + HUE_GROUP => Some(Hue::Keyword((i - 5) as u8)),
            i if i < 5 + HUE_GROUP * 2 => Some(Hue::Regex((i - 5 - HUE_GROUP) as u8)),
            i if i == 5 + HUE_GROUP * 2 => Some(Hue::If0),
            i if i == 5 + HUE_GROUP * 2 + 1 => Some(Hue::Heredoc),
            _ => None,
        }
    }

    /// 色の項目の名前
    pub fn name(self) -> &'static str {
        HUE_NAMES[self.index()]
    }

    /// 色項目名から引く。色分け対象項目でなければ None
    pub fn from_name(name: &str) -> Option<Hue> {
        HUE_NAMES
            .iter()
            .position(|n| *n == name)
            .and_then(Hue::from_index)
    }
}

/// 色分けの区間: 文字列の中のバイトの範囲と色の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub hue: Hue,
}
