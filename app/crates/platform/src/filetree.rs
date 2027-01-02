//! ファイルツリーの項目型、ツリー操作(挿入・更新・削除・並べ替え・深さ調整・一括置換)、
//! および設定ダイアログ(`FileTreeDialog`)のインターフェース。OS に依存するコードは持たない。
//!
//! 項目は深さ付きの前順リストで保持する。深さ 0 が最上位であり、まとめフォルダー(`Group`)の直後の項目は
//! 深さが 1 段深ければその子要素となる。

use std::path::{Path, PathBuf};

use crate::import_export::{ExchangeButtons, ImportExportFiles};
use crate::services::FileFilter;
use crate::types::{NativeWindow, Result};

/// 設定ファイルに置ける項目の数の上限
pub const FILE_TREE_FILE_MAX: usize = 10_000;
/// 設定(`settings.toml`・`types.toml`)に置ける項目の数の上限
pub const FILE_TREE_SETTINGS_MAX: usize = 20;
/// 1 つのフォルダーに表示する項目数の上限
pub const FILE_TREE_FOLDER_MAX: usize = 10_000;
/// 項目の対象ファイルが空のときの表記
pub const FILE_TREE_ALL_FILES: &str = "*";
/// 項目文字列の区切り文字
const FIELD_SEPARATOR: char = '\t';
/// 項目文字列のフィールド数(種類・深さ・除外属性・パス・ラベル・ファイル)
const FIELD_COUNT: usize = 6;
/// 項目文字列で必須のフィールド数(種類・深さ・除外属性・パス)
const FIELD_COUNT_MIN: usize = 4;
/// 既定の項目のパス(開いている文書のフォルダー)
pub const FILE_TREE_CURRENT: &str = ".";

/// 項目の種類
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileTreeKind {
    /// フォルダー配下のファイルをツリー表示する
    #[default]
    Grep,
    /// 単一ファイル
    File,
    /// まとめフォルダー(ツリー内のみの仮想フォルダー)
    Group,
}

impl FileTreeKind {
    /// 項目文字列に記録する名前
    pub fn name(self) -> &'static str {
        match self {
            FileTreeKind::Grep => "grep",
            FileTreeKind::File => "file",
            FileTreeKind::Group => "folder",
        }
    }

    /// 名前から変換する。未知の名前は None
    pub fn from_name(name: &str) -> Option<FileTreeKind> {
        [FileTreeKind::Grep, FileTreeKind::File, FileTreeKind::Group]
            .into_iter()
            .find(|k| k.name() == name)
    }
}

/// ファイル属性(隠しファイル・読み取り専用・システムファイル)。除外指定とファイル属性判定の両方に使う
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileAttrs {
    pub hidden: bool,
    pub read_only: bool,
    pub system: bool,
}

/// 属性を表す文字(隠し・読み取り専用・システムの順)
const ATTR_LETTERS: [char; 3] = ['h', 'r', 's'];

impl FileAttrs {
    /// すべての属性がオフか
    pub fn is_empty(self) -> bool {
        !(self.hidden || self.read_only || self.system)
    }

    /// 文字列表現(`h`・`r`・`s`。該当なしなら空)
    pub fn letters(self) -> String {
        [self.hidden, self.read_only, self.system]
            .into_iter()
            .zip(ATTR_LETTERS)
            .filter_map(|(on, c)| on.then_some(c))
            .collect()
    }

    /// 文字列表現から変換する。未知の文字が含まれる場合は None
    pub fn from_letters(text: &str) -> Option<FileAttrs> {
        let mut attrs = FileAttrs::default();
        for c in text.chars() {
            match c {
                'h' => attrs.hidden = true,
                'r' => attrs.read_only = true,
                's' => attrs.system = true,
                _ => return None,
            }
        }
        Some(attrs)
    }

    /// 除外属性 `exclude` に該当するか(`self` が持つ属性のいずれかが `exclude` に含まれる)
    pub fn excluded_by(self, exclude: FileAttrs) -> bool {
        (self.hidden && exclude.hidden)
            || (self.read_only && exclude.read_only)
            || (self.system && exclude.system)
    }
}

/// ファイルツリーの項目 1 つ
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTreeItem {
    pub kind: FileTreeKind,
    /// 深さ(0 が最上位。まとめフォルダー内の項目は親より 1 段深い)
    pub depth: usize,
    /// 除外属性
    pub exclude: FileAttrs,
    /// パス(`.`・`<iniroot>`・`%名前%` を使用可能)
    pub path: String,
    /// ラベル(空ならパスを表示)
    pub label: String,
    /// 対象ファイル(Grep 項目用。空は `*`)
    pub files: String,
}

impl FileTreeItem {
    /// 既定の項目: Grep 項目 1 つ(パス `.`、ファイル `*`、ラベルなし、除外属性なし)
    pub fn default_item() -> FileTreeItem {
        FileTreeItem {
            kind: FileTreeKind::Grep,
            depth: 0,
            exclude: FileAttrs::default(),
            path: FILE_TREE_CURRENT.to_string(),
            label: String::new(),
            files: FILE_TREE_ALL_FILES.to_string(),
        }
    }

    /// ツリーに表示する文字列(ラベル。空ならパス)
    pub fn caption(&self) -> &str {
        if self.label.is_empty() {
            &self.path
        } else {
            &self.label
        }
    }

    /// 1 項目 1 行形式に変換する: `種類<TAB>深さ<TAB>除外属性<TAB>パス<TAB>ラベル<TAB>ファイル`。
    /// フィールド内のタブ・改行は区切りと混同しないよう空白に置換する
    pub fn to_line(&self) -> String {
        let clean = |s: &str| -> String {
            s.chars()
                .map(|c| {
                    if c == FIELD_SEPARATOR || c == '\r' || c == '\n' {
                        ' '
                    } else {
                        c
                    }
                })
                .collect()
        };
        let fields = [
            self.kind.name().to_string(),
            self.depth.to_string(),
            self.exclude.letters(),
            clean(&self.path),
            clean(&self.label),
            clean(&self.files),
        ];
        fields.join(&FIELD_SEPARATOR.to_string())
    }

    /// 項目文字列から復元する。形式不正(フィールド不足・未知の種類・深さが数値でない・未知の属性文字・
    /// まとめフォルダー以外でパスが空)の場合は None
    pub fn from_line(line: &str) -> Option<FileTreeItem> {
        let fields: Vec<&str> = line.splitn(FIELD_COUNT, FIELD_SEPARATOR).collect();
        if fields.len() < FIELD_COUNT_MIN {
            return None;
        }
        let kind = FileTreeKind::from_name(fields[0])?;
        let depth = fields[1].parse::<usize>().ok()?;
        let exclude = FileAttrs::from_letters(fields[2])?;
        let path = fields[3].to_string();
        if path.is_empty() && kind != FileTreeKind::Group {
            return None;
        }
        Some(FileTreeItem {
            kind,
            depth,
            exclude,
            path,
            label: fields.get(4).copied().unwrap_or("").to_string(),
            files: fields.get(5).copied().unwrap_or("").to_string(),
        })
    }
}

/// 項目配列を項目文字列配列に変換する
pub fn items_to_lines(items: &[FileTreeItem]) -> Vec<String> {
    items.iter().map(FileTreeItem::to_line).collect()
}

/// 項目文字列配列から項目配列を構築する(形式不正な行は破棄し、深さは `normalize_depths` で正規化する)
pub fn items_from_lines(lines: &[String]) -> Vec<FileTreeItem> {
    let mut items: Vec<FileTreeItem> = lines
        .iter()
        .filter_map(|l| FileTreeItem::from_line(l))
        .collect();
    normalize_depths(&mut items);
    items
}

/// ツリーとして妥当になるよう深さを正規化する。先頭項目は 0 とし、直前の項目がまとめフォルダーなら 1 段深くできるが、
/// そうでなければ直前の項目と同じ深さまでに切り詰める
pub fn normalize_depths(items: &mut [FileTreeItem]) {
    let mut prev: Option<(usize, bool)> = None;
    for item in items {
        let max = match prev {
            None => 0,
            Some((depth, is_group)) => depth + usize::from(is_group),
        };
        item.depth = item.depth.min(max);
        prev = Some((item.depth, item.kind == FileTreeKind::Group));
    }
}

/// 項目 `idx` とその中の項目(深さが深い続き)の終わり(含まない位置)
pub fn subtree_end(items: &[FileTreeItem], idx: usize) -> usize {
    let Some(item) = items.get(idx) else {
        return items.len();
    };
    let depth = item.depth;
    items[idx + 1..]
        .iter()
        .position(|i| i.depth <= depth)
        .map_or(items.len(), |n| idx + 1 + n)
}

/// 項目編集の失敗理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTreeEditError {
    /// まとめフォルダーと他の種類は相互に変更できない
    GroupMismatch,
}

/// 選択中の項目 `selected` の上に `item` を挿入する(深さは選択項目と同じ。未選択時は末尾に深さ 0 で追加)。
/// 挿入位置を返す
pub fn insert_above(
    items: &mut Vec<FileTreeItem>,
    selected: Option<usize>,
    mut item: FileTreeItem,
) -> usize {
    match selected.filter(|&i| i < items.len()) {
        Some(i) => {
            item.depth = items[i].depth;
            items.insert(i, item);
            i
        }
        None => append(items, item),
    }
}

/// 選択中の項目 `selected` の下(その配下の項目の次)に `item` を挿入する(深さは選択項目と同じ。
/// 未選択時は末尾に深さ 0 で追加)。挿入位置を返す
pub fn insert_below(
    items: &mut Vec<FileTreeItem>,
    selected: Option<usize>,
    mut item: FileTreeItem,
) -> usize {
    match selected.filter(|&i| i < items.len()) {
        Some(i) => {
            item.depth = items[i].depth;
            let at = subtree_end(items, i);
            items.insert(at, item);
            at
        }
        None => append(items, item),
    }
}

/// 末尾に深さ 0 で追加し、追加位置を返す
pub fn append(items: &mut Vec<FileTreeItem>, mut item: FileTreeItem) -> usize {
    item.depth = 0;
    items.push(item);
    items.len() - 1
}

/// 項目 `idx` を `item` の内容に更新する(深さは維持)。まとめフォルダーと他の種類は相互に変更できない
pub fn update(
    items: &mut [FileTreeItem],
    idx: usize,
    mut item: FileTreeItem,
) -> std::result::Result<(), FileTreeEditError> {
    let Some(old) = items.get_mut(idx) else {
        return Ok(());
    };
    if (old.kind == FileTreeKind::Group) != (item.kind == FileTreeKind::Group) {
        return Err(FileTreeEditError::GroupMismatch);
    }
    item.depth = old.depth;
    *old = item;
    Ok(())
}

/// 項目 `idx` を、その中の項目ごと削除する。次に選ぶ項目の位置を返す(無ければ None)
pub fn delete(items: &mut Vec<FileTreeItem>, idx: usize) -> Option<usize> {
    if idx >= items.len() {
        return None;
    }
    let end = subtree_end(items, idx);
    items.drain(idx..end);
    (!items.is_empty()).then(|| idx.min(items.len() - 1))
}

/// 項目 `idx` について、1 つ上の兄弟(同じ親の下にある、同じ深さの直前の項目)の位置。無ければ None
pub fn prev_sibling(items: &[FileTreeItem], idx: usize) -> Option<usize> {
    let depth = items.get(idx)?.depth;
    for i in (0..idx).rev() {
        match items[i].depth.cmp(&depth) {
            std::cmp::Ordering::Equal => return Some(i),
            std::cmp::Ordering::Less => return None,
            std::cmp::Ordering::Greater => {}
        }
    }
    None
}

/// 項目 `idx` を、その中の項目ごと、1 つ上の兄弟の前へ動かす。動かせなければ None。動かした先の位置を返す
pub fn move_up(items: &mut Vec<FileTreeItem>, idx: usize) -> Option<usize> {
    let prev = prev_sibling(items, idx)?;
    let end = subtree_end(items, idx);
    let block: Vec<FileTreeItem> = items.drain(idx..end).collect();
    items.splice(prev..prev, block);
    Some(prev)
}

/// 項目 `idx` を、その中の項目ごと、1 つ下の兄弟の後ろへ動かす。動かせなければ None。動かした先の位置を返す
pub fn move_down(items: &mut Vec<FileTreeItem>, idx: usize) -> Option<usize> {
    let depth = items.get(idx)?.depth;
    let end = subtree_end(items, idx);
    if items.get(end).is_none_or(|next| next.depth != depth) {
        return None;
    }
    let next_end = subtree_end(items, end);
    let block: Vec<FileTreeItem> = items.drain(idx..end).collect();
    let at = next_end - block.len();
    items.splice(at..at, block);
    Some(at)
}

/// 項目 `idx` をその配下の項目ごと 1 段深くする(右へ)。直前の兄弟がまとめフォルダーの場合のみ可能で、
/// そのフォルダーの末尾に追加される(直前の兄弟内の項目は `idx` の直前までに限られ位置は変わらない)。
/// 深くしたら true
pub fn indent(items: &mut [FileTreeItem], idx: usize) -> bool {
    let Some(prev) = prev_sibling(items, idx) else {
        return false;
    };
    if items[prev].kind != FileTreeKind::Group {
        return false;
    }
    let end = subtree_end(items, idx);
    for item in &mut items[idx..end] {
        item.depth += 1;
    }
    true
}

/// 項目 `idx` をその配下の項目ごと 1 段浅くする(左へ)。親のまとめフォルダーの末尾項目の次へ移動する。
/// 移動できなければ None。移動後の位置を返す
pub fn outdent(items: &mut Vec<FileTreeItem>, idx: usize) -> Option<usize> {
    let depth = items.get(idx)?.depth;
    if depth == 0 {
        return None;
    }
    let parent = (0..idx).rev().find(|&i| items[i].depth + 1 == depth)?;
    let parent_end = subtree_end(items, parent);
    let end = subtree_end(items, idx);
    let mut block: Vec<FileTreeItem> = items.drain(idx..end).collect();
    for item in &mut block {
        item.depth -= 1;
    }
    let at = parent_end - block.len();
    items.splice(at..at, block);
    Some(at)
}

/// すべての項目のパスの `from` を `to` に置き換える(大文字小文字を区別する)。`from` が空なら何もしない。
/// 置き換えた項目の数を返す
pub fn replace_paths(items: &mut [FileTreeItem], from: &str, to: &str) -> usize {
    if from.is_empty() {
        return 0;
    }
    let mut count = 0;
    for item in items {
        if item.path.contains(from) {
            item.path = item.path.replace(from, to);
            count += 1;
        }
    }
    count
}

/// 選択中の項目 `selected` の下に、ファイル項目として `paths` を追加する。
/// 選択項目がまとめフォルダーならその末尾(1 段深い位置)、そうでなければその直後(同じ深さ)に追加する。
/// 未選択時は末尾に深さ 0 で追加する。最初に挿入した位置を返す(`paths` が空なら None)
pub fn insert_files(
    items: &mut Vec<FileTreeItem>,
    selected: Option<usize>,
    paths: &[String],
) -> Option<usize> {
    if paths.is_empty() {
        return None;
    }
    let (at, depth) = match selected.filter(|&i| i < items.len()) {
        Some(i) => {
            let at = subtree_end(items, i);
            let depth = items[i].depth + usize::from(items[i].kind == FileTreeKind::Group);
            (at, depth)
        }
        None => (items.len(), 0),
    };
    let new: Vec<FileTreeItem> = paths
        .iter()
        .map(|p| FileTreeItem {
            kind: FileTreeKind::File,
            depth,
            path: p.clone(),
            ..FileTreeItem::default()
        })
        .collect();
    items.splice(at..at, new);
    Some(at)
}

// ---- 設定のダイアログ ----

/// 設定のダイアログの文言(`&` がアクセスキー)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTreeDialogLabels {
    /// 「各フォルダーの設定ファイルを読む」のチェック
    pub load_folder_files: String,
    /// 「既定の設定ファイル」の欄の見出しと、「読み込み」のボタン
    pub default_file: String,
    pub load: String,
    /// 種類の見出しと、3 つの選択肢(フォルダーから下・ファイル・まとめのフォルダー)
    pub kind: String,
    pub kind_grep: String,
    pub kind_file: String,
    pub kind_group: String,
    /// パス・ラベル・ファイルの欄の見出し
    pub path: String,
    pub label: String,
    pub files: String,
    /// 除く属性の見出しと、3 つのチェック(隠しファイル・読み取り専用・システムファイル)
    pub exclude: String,
    pub attr_hidden: String,
    pub attr_read_only: String,
    pub attr_system: String,
    /// 操作のボタン
    pub insert_above: String,
    pub insert_below: String,
    pub append: String,
    pub update: String,
    pub delete: String,
    pub insert_files: String,
    pub replace_paths: String,
    pub up: String,
    pub down: String,
    pub right: String,
    pub left: String,
    pub ok: String,
    pub cancel: String,
}

/// 設定のダイアログの入力の値(最初の値と、OK で返す値)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTreeDialogValues {
    pub load_folder_files: bool,
    pub default_file: String,
    pub items: Vec<FileTreeItem>,
}

/// 設定のダイアログの指定。文言は呼び出し側(app)が決める
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTreeDialogSpec {
    pub title: String,
    /// 上の行の設定元(「設定: 共通設定」など)
    pub source: String,
    pub labels: FileTreeDialogLabels,
    /// パスの「▼」のメニュー(項目の文言, 欄に入れる文字)
    pub path_menu: Vec<(String, String)>,
    /// 「更新」で変更できない組み合わせ時のメッセージ
    pub group_mismatch: String,
    /// 項目数上限がある場合(設定保存時)の上限値と超過時の確認メッセージ(はい・いいえ)
    pub limit: Option<(usize, String)>,
    /// 「既定の設定ファイル」の「...」で開くファイル選択ダイアログのタイトル・フィルタ・初期フォルダー
    pub browse_default_title: String,
    pub browse_default_filters: Vec<FileFilter>,
    pub browse_default_folder: Option<PathBuf>,
    /// パスの「...」で開くダイアログのタイトルと初期フォルダー(ファイル項目は「開く」、その他はフォルダー選択)
    pub browse_path_title: String,
    pub browse_path_filters: Vec<FileFilter>,
    pub browse_path_folder: Option<PathBuf>,
    /// 「ファイルを挿入」の「開く」ダイアログのタイトル
    pub insert_files_title: String,
    /// 「パスの一括置換」で置換前・置換後を 1 つずつ入力するダイアログのタイトル・見出し・ボタン
    pub replace_title: String,
    pub replace_from_label: String,
    pub replace_to_label: String,
    pub replace_ok: String,
    /// 左下のインポート・エクスポートボタンとファイルダイアログの指定
    pub exchange: ExchangeButtons,
    pub values: FileTreeDialogValues,
}

/// インポート結果: 成功時は項目リストと任意メッセージ、拒否時はエラー理由
pub type FileTreeImport = std::result::Result<(Vec<FileTreeItem>, Option<String>), String>;

/// ダイアログ表示中に行う処理のハンドラー
#[derive(Clone, Copy)]
pub struct FileTreeHandlers<'a> {
    /// 「読み込み」: 既定の設定ファイル名から項目を読み込む(失敗時はメッセージ文字列)
    pub load: &'a dyn Fn(&str) -> std::result::Result<Vec<FileTreeItem>, String>,
    /// 「インポート」: ファイルを読み込む
    pub import: &'a dyn Fn(&Path) -> FileTreeImport,
    /// 「エクスポート」: 項目を書き出す。Some は通知メッセージ
    pub export: &'a dyn Fn(&[FileTreeItem], &Path) -> Option<String>,
    /// ファイルダイアログの共通ルール
    pub files: &'a dyn ImportExportFiles,
}

pub trait FileTreeDialog {
    /// ファイルツリー設定ダイアログ(モーダル)。OK で入力値を返し、キャンセルなら None。
    /// 「読み込み」・「インポート」で読み込んだ項目リストでツリーを置き換える。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_file_tree(
        &self,
        owner: NativeWindow,
        spec: &FileTreeDialogSpec,
        handlers: FileTreeHandlers<'_>,
    ) -> Result<Option<FileTreeDialogValues>>;
}

#[cfg(test)]
#[path = "../../../test/platform/unit/filetree/tests.rs"]
mod tests;
