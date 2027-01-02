//! クリップボードの HTML 形式(`HTML Format`)のデータ生成(OS 非依存)。
//!
//! 先頭のヘッダーに `Version:0.9`、`StartHTML`・`EndHTML`・`StartFragment`・`EndFragment` を出力する。
//! 各位置はデータ先頭からの UTF-8 バイトオフセット(10 桁ゼロ埋めの固定長ヘッダー)。

const HEAD_LEN: usize = 105;
const BODY_OPEN: &str = "<html><body>\r\n<!--StartFragment-->";
const BODY_CLOSE: &str = "<!--EndFragment-->\r\n</body></html>";

/// HTML 断片 `fragment` からクリップボード用データ(UTF-8、終端の NUL は含まない)を生成する。
pub fn cf_html(fragment: &str) -> Vec<u8> {
    let start_html = HEAD_LEN;
    let start_fragment = start_html + BODY_OPEN.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + BODY_CLOSE.len();
    let head = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    debug_assert_eq!(head.len(), HEAD_LEN);
    let mut out = Vec::with_capacity(end_html);
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(BODY_OPEN.as_bytes());
    out.extend_from_slice(fragment.as_bytes());
    out.extend_from_slice(BODY_CLOSE.as_bytes());
    out
}

#[cfg(test)]
#[path = "../../../test/platform/unit/cfhtml/tests.rs"]
mod tests;
