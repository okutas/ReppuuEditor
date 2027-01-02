//! 文字コードの判定・変換・退避(OS に依存しない)。
//!
//! - `CharCode`: 扱う文字コード(SJIS、JIS、EUC-JP、Latin1、UTF-16LE/BE、UTF-8、CESU-8、UTF-7、
//!   コードページ)と名前、BOM
//! - `detect`: 自動判定。先頭 32KB を対象に、BOM、ファイル内の宣言(XML・HTML・`coding`)、
//!   BOM なしの UTF-16(0x00 バイトの偏り)、内容(UTF-8・CESU-8・JIS・SJIS・EUC-JP・UTF-7 として
//!   正しくデコードできるか)の順に判定する。検査は `encoding_rs` のデコーダーなどで行い、変換テーブルは生成しない
//! - [`Decoder`] / [`Encoder`]: ストリーミング(チャンク単位)のデコード・エンコード(64KB 境界をまたぐ状態を保持)
//! - 退避文字(U+10FF00 + バイト値)、外字(U+E000〜U+E757)、ラウンドトリップしない SJIS 符号(U+100000 + 符号)
//!   の扱いは [`escape_char`]、[`is_escaped`]、[`base_char`] などを参照
//! - `scan_unmappable`: 保存すると失われる文字の検査
//! - [`CodePageApi`]: コードページ変換を行う OS API トレイト。起動時に [`register_code_page_api`] で登録する
//! - [`convert`]: 選択文字列の文字コード変換(バイト列としての再解釈)。UTF-7 の符号化・復号と
//!   Base64・uuencode の復号も含む

mod armor;
mod cesu8;
mod code;
mod codepage;
mod convert;
mod decode;
mod detect;
mod encode;
mod escape;
mod latin1;
mod mime;
mod runs;
mod tables;
mod utf7;

pub use crate::armor::{ArmorError, Uudecoded, decode_base64, decode_uu};
pub use crate::code::CharCode;
pub use crate::codepage::{
    CodePageApi, CodePageBytes, CodePageInfo, CodePageItem, code_page_exists, code_page_info,
    code_page_list, register_code_page_api, system_ansi_code_page, system_oem_code_page,
};
pub use crate::convert::{Conversion, ConvertError, convert};
pub use crate::decode::Decoder;
pub use crate::detect::{DETECT_LEN, Detection, detect, detect_with_default, detect_with_options};
pub use crate::encode::{Encoder, Unmappable, can_encode, scan_unmappable};
pub use crate::escape::{
    ESCAPE_BASE, HIGH_PUA_FIRST, HighChar, base_char, classify_high, escape_char, escaped_byte,
    is_escaped, is_gaiji, is_special,
};
pub use crate::mime::decode_mime_header_block;
pub use crate::utf7::{decode_utf7, encode_utf7};
