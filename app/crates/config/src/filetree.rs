//! ファイルツリー設定ファイル(`_reppuu_filetree.toml`)の読み書き。
//!
//! テーブル前のルートにキー `items`(1 項目 = 1 文字列の配列)を持つ TOML ファイル。
//! 項目文字列自体のエンコード・デコードは `reppuu_platform` の `FileTreeItem` が担う。

use std::fmt::Write as _;

use crate::lang::{Id, Lang, language};
use crate::settings::push_note;
use crate::toml::{Doc, EOL, LineKind, Scope, Value, render_string};

/// 各フォルダーに配置する設定ファイル名
pub const FILE_TREE_FILE_NAME: &str = "_reppuu_filetree.toml";
/// 項目配列のキー
const ITEMS_KEY: &str = "items";
/// 新規作成ファイルの先頭に付与する説明コメントの文字列 ID
const FILE_HEADER: [Id; 2] = [Id::NoteFileTreeHeader1, Id::NoteFileTreeHeader2];

/// テーブル前にある `items` 行のインデックス
fn items_line(doc: &Doc) -> Option<usize> {
    doc.lines.iter().position(
        |l| matches!((&l.kind, &l.scope), (LineKind::Entry(e), Scope::None) if e.key == ITEMS_KEY),
    )
}

/// 設定ファイルから項目文字列の配列を読み込む(`items` が無い・配列でない場合は空)
pub fn parse_file_tree_file(text: &str) -> Vec<String> {
    file_tree_items_of(text).unwrap_or_default()
}

/// 設定ファイル内の `items` を返す(`items` が無い・配列でない場合は None)
pub fn file_tree_items_of(text: &str) -> Option<Vec<String>> {
    let doc = Doc::parse(text);
    items_line(&doc).and_then(|i| match &doc.lines[i].kind {
        LineKind::Entry(e) => match &e.value {
            Some(Value::List(items)) => Some(items.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// 設定ファイル `text` の `items` を差し替えた文字列を返す(コメントや他キーは維持する。
/// `text` が空なら現在の UI 言語の説明付きで新規作成)。出力は UTF-8(BOM なし)・CRLF
pub fn edit_file_tree_file(text: &str, items: &[String]) -> String {
    edit_file_tree_file_in(text, items, language())
}

/// `edit_file_tree_file` の本体(新規作成時の説明言語を `lang` で指定する)
pub(crate) fn edit_file_tree_file_in(text: &str, items: &[String], lang: Lang) -> String {
    let mut block = String::new();
    if items.is_empty() {
        let _ = write!(block, "{ITEMS_KEY} = []{EOL}");
    } else {
        let _ = write!(block, "{ITEMS_KEY} = [{EOL}");
        for item in items {
            let _ = write!(block, "  {},{EOL}", render_string(item));
        }
        let _ = write!(block, "]{EOL}");
    }
    let mut doc = Doc::parse(if text.trim().is_empty() { "" } else { text });
    if doc.lines.is_empty() {
        let mut head = String::new();
        for id in FILE_HEADER {
            push_note(&mut head, lang, id);
        }
        head.push_str(EOL);
        return format!("{head}{block}");
    }
    let new_lines = Doc::parse(&block).lines;
    if let Some(i) = items_line(&doc) {
        let continues = match &doc.lines[i].kind {
            LineKind::Entry(e) => e.continues,
            _ => 0,
        };
        doc.lines.splice(i..=i + continues, new_lines);
    } else {
        // テーブル内に入らないよう、最初のテーブルの前に挿入する
        let at = doc
            .lines
            .iter()
            .position(|l| matches!(l.kind, LineKind::Table(_) | LineKind::TableArray(_)))
            .unwrap_or(doc.lines.len());
        doc.lines.splice(at..at, new_lines);
    }
    doc.to_text()
}

#[cfg(test)]
#[path = "../../../test/config/unit/filetree/tests.rs"]
mod tests;
