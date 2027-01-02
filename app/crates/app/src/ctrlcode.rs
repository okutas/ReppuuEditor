//! コントロールコードのダイアログの一覧: 0x00〜0x1F と 0x7F。
//! コードの名前(NUL・SOH…)は言語で変えず、説明だけ日本語と英語を持つ。

use reppuu_config::{Id, Lang, language, tr};
use reppuu_platform::{ControlCodeDialogSpec, ControlCodeRow};

/// (コード, 表記の文字, 名前, 日本語の説明, 英語の説明)
const CODES: [(u8, char, &str, &str, &str); 33] = [
    (0x00, '@', "NUL", "空文字", "Null"),
    (0x01, 'A', "SOH", "ヘッダ開始", "Start of Heading"),
    (0x02, 'B', "STX", "テキスト開始", "Start of Text"),
    (0x03, 'C', "ETX", "テキスト終了", "End of Text"),
    (0x04, 'D', "EOT", "伝送終了", "End of Transmission"),
    (0x05, 'E', "ENQ", "問い合わせ", "Enquiry"),
    (0x06, 'F', "ACK", "肯定応答", "Acknowledge"),
    (0x07, 'G', "BEL", "ベル", "Bell"),
    (0x08, 'H', "BS", "後退", "Backspace"),
    (0x09, 'I', "HT", "水平タブ", "Horizontal Tab"),
    (0x0A, 'J', "LF", "改行", "Line Feed"),
    (0x0B, 'K', "VT", "垂直タブ", "Vertical Tab"),
    (0x0C, 'L', "FF", "改ページ", "Form Feed"),
    (0x0D, 'M', "CR", "復帰", "Carriage Return"),
    (0x0E, 'N', "SO", "シフトアウト", "Shift Out"),
    (0x0F, 'O', "SI", "シフトイン", "Shift In"),
    (
        0x10,
        'P',
        "DLE",
        "データリンクエスケープ",
        "Data Link Escape",
    ),
    (0x11, 'Q', "DC1", "装置制御 1", "Device Control 1"),
    (0x12, 'R', "DC2", "装置制御 2", "Device Control 2"),
    (0x13, 'S', "DC3", "装置制御 3", "Device Control 3"),
    (0x14, 'T', "DC4", "装置制御 4", "Device Control 4"),
    (0x15, 'U', "NAK", "否定応答", "Negative Acknowledge"),
    (0x16, 'V', "SYN", "同期", "Synchronous Idle"),
    (
        0x17,
        'W',
        "ETB",
        "伝送ブロック終了",
        "End of Transmission Block",
    ),
    (0x18, 'X', "CAN", "取消", "Cancel"),
    (0x19, 'Y', "EM", "媒体終端", "End of Medium"),
    (0x1A, 'Z', "SUB", "置換", "Substitute"),
    (0x1B, '[', "ESC", "エスケープ", "Escape"),
    (0x1C, '\\', "FS", "ファイル分離", "File Separator"),
    (0x1D, ']', "GS", "グループ分離", "Group Separator"),
    (0x1E, '^', "RS", "レコード分離", "Record Separator"),
    (0x1F, '_', "US", "ユニット分離", "Unit Separator"),
    (0x7F, '?', "DEL", "削除", "Delete"),
];

/// ダイアログの指定
pub(crate) fn dialog_spec() -> ControlCodeDialogSpec {
    let ja = language() == Lang::Ja;
    ControlCodeDialogSpec {
        title: tr(Id::CtrlCodeTitle).to_string(),
        columns: [
            tr(Id::CtrlCodeColCode).to_string(),
            tr(Id::CtrlCodeColNotation).to_string(),
            tr(Id::CtrlCodeColName).to_string(),
            tr(Id::CtrlCodeColDesc).to_string(),
        ],
        rows: CODES
            .iter()
            .map(|&(code, key, name, desc_ja, desc_en)| ControlCodeRow {
                key,
                cells: [
                    format!("0x{code:02X}"),
                    format!("^{key}"),
                    name.to_string(),
                    (if ja { desc_ja } else { desc_en }).to_string(),
                ],
            })
            .collect(),
        ok_text: tr(Id::DialogOk).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
    }
}

/// 一覧の行 `row` のコードの文字
pub(crate) fn code_char(row: usize) -> Option<char> {
    CODES.get(row).map(|c| char::from(c.0))
}

#[cfg(test)]
#[path = "../../../test/app/unit/ctrlcode/tests.rs"]
mod tests;
