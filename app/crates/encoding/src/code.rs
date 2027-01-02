//! 文字コードの種類と名前。

use std::borrow::Cow;

use crate::codepage;

/// 扱う文字コード。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CharCode {
    /// Shift_JIS。Windows の CP932 として扱う(区別しない)。
    Sjis,
    /// ISO-2022-JP。
    Jis,
    EucJp,
    /// UTF-16 リトルエンディアン。
    Utf16Le,
    Utf16Be,
    Utf8,
    /// Windows-1252(0x80〜0x9F の割り当てが無い 5 つのバイトは退避する)。
    Latin1,
    /// UTF-16 サロゲートペアを各 3 バイト(計 6 バイト)で表す UTF-8。
    Cesu8,
    Utf7,
    /// 番号指定のコードページ。変換は OS API(`CodePageApi`)経由で行う。
    /// 組み込みの種類で扱える番号は `CharCode::from_code_page` で該当バリアントに変換して使う。
    CodePage(u16),
}

/// ステータスバー用の表示名。
const STATUS_SJIS: &str = "SJIS";
const STATUS_JIS: &str = "JIS";
const STATUS_EUC: &str = "EUC";
const STATUS_UTF16: &str = "UTF-16";
const STATUS_UTF16BE: &str = "U16BE";
const STATUS_UTF8: &str = "UTF-8";
const STATUS_LATIN1: &str = "Latin1";
const STATUS_CESU8: &str = "CESU-8";
const STATUS_UTF7: &str = "UTF-7";

/// 一覧用の表示名。
const DIALOG_EUC: &str = "EUC-JP";
const DIALOG_UTF16BE: &str = "UTF-16BE";
const DIALOG_LATIN1: &str = "Latin1 (Windows-1252)";

/// Latin1 の別名(設定・履歴・起動引数で受ける名前)。
const ALIAS_LATIN1: &str = "windows-1252";

/// コードページ名の接頭辞(`CP1251` 形式)。
const CODE_PAGE_PREFIX: &str = "CP";

/// BOM のバイト列。
const BOM_UTF8: &[u8] = &[0xEF, 0xBB, 0xBF];
const BOM_UTF16LE: &[u8] = &[0xFF, 0xFE];
const BOM_UTF16BE: &[u8] = &[0xFE, 0xFF];
const BOM_UTF7: &[u8] = b"+/v8-";

/// 組み込みバリアントへ正規化するコードページ番号。
const CP_SJIS: u16 = 932;
const CP_EUC: [u16; 2] = [20932, 51932];
const CP_JIS: [u16; 3] = [50220, 50221, 50222];
const CP_UTF8: u16 = 65001;
const CP_UTF7: u16 = 65000;
const CP_UTF16LE: u16 = 1200;
const CP_UTF16BE: u16 = 1201;
const CP_LATIN1: u16 = 1252;

impl CharCode {
    /// 基本一覧(6 種)。
    pub const ALL: [CharCode; 6] = [
        CharCode::Sjis,
        CharCode::Jis,
        CharCode::EucJp,
        CharCode::Utf16Le,
        CharCode::Utf16Be,
        CharCode::Utf8,
    ];

    /// 拡張種類を含む一覧(コードページは含まない)。
    pub const ALL_LISTED: [CharCode; 9] = [
        CharCode::Sjis,
        CharCode::Jis,
        CharCode::EucJp,
        CharCode::Latin1,
        CharCode::Utf16Le,
        CharCode::Utf16Be,
        CharCode::Utf8,
        CharCode::Cesu8,
        CharCode::Utf7,
    ];

    /// 新規文書および自動判定失敗時の既定文字コード。
    pub const DEFAULT: CharCode = CharCode::Utf8;

    /// コードページ番号から文字コードを求める。組み込みで扱えるものは該当バリアントへ正規化する
    /// (932 → SJIS、20932・51932 → EUC、50220〜50222 → JIS、65001 → UTF-8、65000 → UTF-7、
    /// 1200 → UTF-16、1201 → UTF-16BE、1252 → Latin1)。
    pub fn from_code_page(number: u16) -> CharCode {
        match number {
            CP_SJIS => CharCode::Sjis,
            n if CP_EUC.contains(&n) => CharCode::EucJp,
            n if CP_JIS.contains(&n) => CharCode::Jis,
            CP_UTF8 => CharCode::Utf8,
            CP_UTF7 => CharCode::Utf7,
            CP_UTF16LE => CharCode::Utf16Le,
            CP_UTF16BE => CharCode::Utf16Be,
            CP_LATIN1 => CharCode::Latin1,
            n => CharCode::CodePage(n),
        }
    }

    /// ステータスバーの名前(「SJIS」「U16BE」など。コードページは `CP` + 番号)。
    pub fn status_name(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            CharCode::Sjis => STATUS_SJIS,
            CharCode::Jis => STATUS_JIS,
            CharCode::EucJp => STATUS_EUC,
            CharCode::Utf16Le => STATUS_UTF16,
            CharCode::Utf16Be => STATUS_UTF16BE,
            CharCode::Utf8 => STATUS_UTF8,
            CharCode::Latin1 => STATUS_LATIN1,
            CharCode::Cesu8 => STATUS_CESU8,
            CharCode::Utf7 => STATUS_UTF7,
            CharCode::CodePage(n) => return Cow::Owned(code_page_status_name(n)),
        })
    }

    /// ダイアログ一覧用の表示名。コードページは OS API が返す名前(未登録時は `CP` + 番号)。
    pub fn dialog_name(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            CharCode::Sjis => STATUS_SJIS,
            CharCode::Jis => STATUS_JIS,
            CharCode::EucJp => DIALOG_EUC,
            CharCode::Utf16Le => STATUS_UTF16,
            CharCode::Utf16Be => DIALOG_UTF16BE,
            CharCode::Utf8 => STATUS_UTF8,
            CharCode::Latin1 => DIALOG_LATIN1,
            CharCode::Cesu8 => STATUS_CESU8,
            CharCode::Utf7 => STATUS_UTF7,
            CharCode::CodePage(n) => {
                return Cow::Owned(
                    codepage::code_page_name(n).unwrap_or_else(|| code_page_status_name(n)),
                );
            }
        })
    }

    /// 設定ファイル保存用の表示名。`dialog_name` と同じだが、コードページは `from_name` で復元できるよう
    /// `CP` + 番号にする。
    pub fn recorded_dialog_name(self) -> Cow<'static, str> {
        match self {
            CharCode::CodePage(_) => self.status_name(),
            _ => self.dialog_name(),
        }
    }

    /// BOM を付けられるか。
    pub fn bom_allowed(self) -> bool {
        matches!(
            self,
            CharCode::Utf16Le
                | CharCode::Utf16Be
                | CharCode::Utf8
                | CharCode::Cesu8
                | CharCode::Utf7
        )
    }

    /// BOM の既定(UTF-16 系だけ「あり」)。
    pub fn bom_on_by_default(self) -> bool {
        matches!(self, CharCode::Utf16Le | CharCode::Utf16Be)
    }

    /// BOM のバイト列(付けられない文字コードでは空)。
    pub fn bom_bytes(self) -> &'static [u8] {
        match self {
            CharCode::Utf8 | CharCode::Cesu8 => BOM_UTF8,
            CharCode::Utf16Le => BOM_UTF16LE,
            CharCode::Utf16Be => BOM_UTF16BE,
            CharCode::Utf7 => BOM_UTF7,
            _ => &[],
        }
    }

    /// 名前(ステータスバー名・一覧名・別名・`CP` + 番号。大文字小文字を区別しない)から文字コードを引く。
    /// `--encoding` 指定などに使用する。`CP` + 番号は `from_code_page` で正規化する。
    pub fn from_name(name: &str) -> Option<CharCode> {
        if let Some(code) = CharCode::ALL_LISTED.into_iter().find(|c| {
            c.status_name().eq_ignore_ascii_case(name) || c.dialog_name().eq_ignore_ascii_case(name)
        }) {
            return Some(code);
        }
        if name.eq_ignore_ascii_case(ALIAS_LATIN1) {
            return Some(CharCode::Latin1);
        }
        let digits = strip_prefix_ignore_case(name, CODE_PAGE_PREFIX)?;
        parse_code_page_number(digits).map(CharCode::from_code_page)
    }

    /// ステータスバーの表示文字列。BOM 付きなら「 BOM付」を付加する。
    pub fn status_text(self, bom: bool) -> String {
        if bom && self.bom_allowed() {
            format!("{} BOM付", self.status_name())
        } else {
            self.status_name().into_owned()
        }
    }

    /// 1 文字が 3 バイト以上、または状態を持つコードページ(退避および保存時の文字欠落検査が無効)か。
    /// API 未登録または OS に存在しない番号は退避が働くため false。
    pub fn is_unchecked_code_page(self) -> bool {
        match self {
            CharCode::CodePage(n) => codepage::is_unchecked(n),
            _ => false,
        }
    }
}

/// コードページのステータスバーの名前(`CP1251`)。
fn code_page_status_name(number: u16) -> String {
    format!("{CODE_PAGE_PREFIX}{number}")
}

/// `s` の先頭が `prefix`(大文字小文字を区別しない)に一致すれば、残りの部分文字列を返す。
pub(crate) fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// 数字のみの文字列をコードページ番号(1〜65535)としてパースする。
pub(crate) fn parse_code_page_number(digits: &str) -> Option<u16> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u16>().ok().filter(|&n| n != 0)
}
