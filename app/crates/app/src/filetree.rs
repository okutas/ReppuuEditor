//! ファイルツリーの UI 非依存ロジック。
//!
//! 項目読み込み元の優先順位(各フォルダーの設定ファイル・既定の設定ファイル・共通またはタイプ別設定)、パス解決、
//! 項目からツリーノードへの構築、単一フォルダー内の列挙(除外属性・対象フィルタ・並び順・上限)、再構築判定を扱う。
//! フォルダー読み取りは `FolderReader` トレイトに分離している。ウィンドウとの連携は `filetree_ui.rs` を参照。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reppuu_config::{
    FILE_TREE_FILE_NAME, Id, expand_meta, file_tree_items_of, parse_file_tree_file, tr, trf,
};
use reppuu_platform::{
    FILE_TREE_ALL_FILES, FILE_TREE_FILE_MAX, FILE_TREE_FOLDER_MAX, FILE_TREE_SETTINGS_MAX,
    FileAttrs, FileTreeItem, FileTreeKind, FileTreeNode, FileTreeNodeKind, MetaEnv,
    items_from_lines,
};
use reppuu_search::grep::FileFilter;

/// パスの中で、項目を読んだ設定ファイルのフォルダーを表す書き方
pub(crate) const INIROOT_TAG: &str = "<iniroot>";

/// 項目の設定元
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FtSource {
    /// 共通設定(`settings.toml`)
    Common,
    /// タイプ別設定(`types.toml`)
    Type,
    /// 設定ファイル(各フォルダーの `_reppuu_filetree.toml`・既定の設定ファイル)
    File(PathBuf),
}

impl FtSource {
    /// ウィンドウ上部の 1 行に表示する設定元(「設定: 共通設定」など)
    pub(crate) fn caption(&self) -> String {
        match self {
            FtSource::Common => tr(Id::FileTreeSourceCommon).to_string(),
            FtSource::Type => tr(Id::FileTreeSourceType).to_string(),
            FtSource::File(path) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into(),
                );
                trf(Id::FileTreeSourceFile, &[&name])
            }
        }
    }
}

/// 設定に置いた項目と、それを読むときの指定(共通かタイプ別かのどちらか一方の値)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SettingsInput {
    /// 各フォルダーの設定ファイルを読む
    pub load_folder_files: bool,
    /// 既定の設定ファイル(空は使わない。相対は設定フォルダーから)
    pub default_file: String,
    /// 設定に置いた項目の文字列
    pub items: Vec<String>,
    /// 設定元が、タイプ別設定か(偽は共通設定)
    pub type_level: bool,
}

/// 読んだ項目
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoadedItems {
    pub items: Vec<FileTreeItem>,
    pub source: FtSource,
    /// 設定ファイルの項目が上限を超えて、超えた分を捨てたか
    pub dropped: bool,
}

/// 設定ファイルの項目の文字列から項目の並びを作る(形の合わない項目は捨てる。上限を超えた分も捨て、捨てたら true)
pub(crate) fn items_of_file(lines: Vec<String>) -> (Vec<FileTreeItem>, bool) {
    let over = lines.len() > FILE_TREE_FILE_MAX;
    let mut lines = lines;
    lines.truncate(FILE_TREE_FILE_MAX);
    (items_from_lines(&lines), over)
}

/// 読み込んだ設定ファイル `text` の項目と、使わなかった数(形の合わないもの・上限を超えたもの)。
/// `items` が無いときは None(空の並びとは区別する)
pub(crate) fn imported_items(text: &str) -> Option<(Vec<FileTreeItem>, usize)> {
    let lines = file_tree_items_of(text)?;
    let total = lines.len();
    let (items, _) = items_of_file(lines);
    let skipped = total - items.len();
    Some((items, skipped))
}

/// 設定に置いた項目の文字列から項目の並びを作る(形の合わない項目と、20 個を超えた分は捨てる)
pub(crate) fn items_of_settings(lines: &[String]) -> Vec<FileTreeItem> {
    let end = lines.len().min(FILE_TREE_SETTINGS_MAX);
    items_from_lines(&lines[..end])
}

/// 設定ファイルの名前から、実際のパスを決める(相対のパスは設定フォルダーから。設定フォルダーが無ければそのまま)
pub(crate) fn default_file_path(name: &str, config_dir: Option<&Path>) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let path = Path::new(name);
    match config_dir {
        Some(dir) if path.is_relative() => Some(dir.join(path)),
        _ => Some(path.to_path_buf()),
    }
}

/// 項目を読む(上から先に見つかったもの): 1. 各フォルダーの設定ファイルを読む設定なら、`doc_folder` から上へ探した
/// 最初の設定ファイル、2. 既定の設定ファイル、3. 設定に置いた項目。項目が 1 つも無ければ、既定の項目
/// (`.` の Grep の項目)にする。`read` はファイルの中身を読む(無ければ None)
pub(crate) fn choose_items(
    input: &SettingsInput,
    doc_folder: Option<&Path>,
    config_dir: Option<&Path>,
    read: &dyn Fn(&Path) -> Option<String>,
) -> LoadedItems {
    let from_file = |path: PathBuf, text: String| {
        let (items, dropped) = items_of_file(parse_file_tree_file(&text));
        LoadedItems {
            items,
            source: FtSource::File(path),
            dropped,
        }
    };
    let mut loaded = None;
    if input.load_folder_files
        && let Some(folder) = doc_folder
    {
        loaded = folder.ancestors().find_map(|dir| {
            let path = dir.join(FILE_TREE_FILE_NAME);
            read(&path).map(|text| from_file(path, text))
        });
    }
    if loaded.is_none()
        && let Some(path) = default_file_path(&input.default_file, config_dir)
        && let Some(text) = read(&path)
    {
        loaded = Some(from_file(path, text));
    }
    let mut loaded = loaded.unwrap_or_else(|| LoadedItems {
        items: items_of_settings(&input.items),
        source: if input.type_level {
            FtSource::Type
        } else {
            FtSource::Common
        },
        dropped: false,
    });
    if loaded.items.is_empty() {
        loaded.items.push(FileTreeItem::default_item());
    }
    loaded
}

/// 項目のパス `path` を、実際のパスにする。メタ文字列(`%名前%`)を展開し、`<iniroot>` を `iniroot`(項目を読んだ
/// 設定ファイルのフォルダー)に替え、相対のパスは `dot`(開いている文書のフォルダー)から引く。`.` は `dot`
pub(crate) fn resolve_path(
    path: &str,
    dot: Option<&Path>,
    iniroot: Option<&Path>,
    env: &dyn MetaEnv,
) -> PathBuf {
    let mut text = path.trim().to_string();
    if text.contains('%') {
        text = expand_meta(&text, env);
    }
    if text.contains(INIROOT_TAG)
        && let Some(root) = iniroot
    {
        text = text.replace(INIROOT_TAG, &root.to_string_lossy());
    }
    let resolved = Path::new(&text);
    match dot {
        Some(dot) if text == "." => dot.to_path_buf(),
        Some(dot) if resolved.is_relative() => dot.join(resolved),
        _ => resolved.to_path_buf(),
    }
}

/// 項目を読んだ設定ファイルのフォルダー(設定から読んだときは設定フォルダー)
pub(crate) fn iniroot_of<'a>(
    source: &'a FtSource,
    config_dir: Option<&'a Path>,
) -> Option<&'a Path> {
    match source {
        FtSource::File(path) => path.parent(),
        FtSource::Common | FtSource::Type => config_dir,
    }
}

// ---- フォルダーの中 ----

/// フォルダーの中の 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
    pub attrs: FileAttrs,
}

/// フォルダー読み取りインターフェース
pub(crate) trait FolderReader: Send + Sync {
    /// フォルダー内のエントリ名・ディレクトリ判定・属性を返す。読み取り失敗時はエラー
    fn read(&self, dir: &Path) -> io::Result<Vec<FolderEntry>>;
}

/// 標準ライブラリでフォルダーを読む `FolderReader` 実装
pub(crate) struct StdFolderReader;

#[cfg(windows)]
fn attrs_of(meta: &std::fs::Metadata, _name: &str) -> FileAttrs {
    use std::os::windows::fs::MetadataExt;
    const ATTR_READONLY: u32 = 0x1;
    const ATTR_HIDDEN: u32 = 0x2;
    const ATTR_SYSTEM: u32 = 0x4;
    let bits = meta.file_attributes();
    FileAttrs {
        hidden: bits & ATTR_HIDDEN != 0,
        read_only: bits & ATTR_READONLY != 0,
        system: bits & ATTR_SYSTEM != 0,
    }
}

#[cfg(not(windows))]
fn attrs_of(meta: &std::fs::Metadata, name: &str) -> FileAttrs {
    FileAttrs {
        hidden: name.starts_with('.'),
        read_only: meta.permissions().readonly(),
        system: false,
    }
}

impl FolderReader for StdFolderReader {
    fn read(&self, dir: &Path) -> io::Result<Vec<FolderEntry>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let Ok(entry) = entry else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            // 別の場所へのリンクは、先がフォルダーならフォルダーとして出す
            let is_dir = meta.is_dir()
                || (meta.file_type().is_symlink()
                    && std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir()));
            let attrs = attrs_of(&meta, &name);
            out.push(FolderEntry {
                name,
                is_dir,
                attrs,
            });
        }
        Ok(out)
    }
}

/// フォルダーの中に何を出すかの指定(Grep の項目から、その中のフォルダーへ引き継ぐ)
#[derive(Clone, Debug)]
pub(crate) struct FolderSpec {
    /// 対象ファイル(Grep のファイル指定と同じ書式)
    pub filter: FileFilter,
    /// 除く属性
    pub exclude: FileAttrs,
}

impl FolderSpec {
    /// 項目の指定から作る。対象ファイルの書き方が正しくなければ、すべてのファイルにする
    pub(crate) fn of_item(item: &FileTreeItem) -> FolderSpec {
        let files = if item.files.trim().is_empty() {
            FILE_TREE_ALL_FILES
        } else {
            item.files.as_str()
        };
        let filter = FileFilter::parse(files, "", "", false).unwrap_or_else(|_| {
            FileFilter::parse(FILE_TREE_ALL_FILES, "", "", false)
                .expect("すべてのファイルの指定は読める")
        });
        FolderSpec {
            filter,
            exclude: item.exclude,
        }
    }
}

/// フォルダー内の表示結果(ウィンドウへ渡す前の中間形)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListedEntry {
    pub name: String,
    pub is_dir: bool,
}

/// フォルダーの列挙結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// ソート済みエントリ(上限まで)
    pub entries: Vec<ListedEntry>,
    /// 上限超過で省略された件数
    pub more: usize,
}

/// 並び: フォルダーが先、名前の順(大文字小文字を区別しない。同じなら元の名前の順)
fn entry_order(a: &ListedEntry, b: &ListedEntry) -> Ordering {
    b.is_dir
        .cmp(&a.is_dir)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

/// フォルダー `dir` の中を読み、除く属性・対象ファイル・除外フォルダーで絞り、並べ、1 万個までにする
pub(crate) fn list_folder(
    reader: &dyn FolderReader,
    dir: &Path,
    spec: &FolderSpec,
) -> io::Result<Listing> {
    let mut entries: Vec<ListedEntry> = reader
        .read(dir)?
        .into_iter()
        .filter(|e| !e.attrs.excluded_by(spec.exclude))
        .filter(|e| {
            if e.is_dir {
                !spec.filter.excludes_dir(&e.name)
            } else {
                spec.filter.accepts_file(&e.name, &dir.join(&e.name))
            }
        })
        .map(|e| ListedEntry {
            name: e.name,
            is_dir: e.is_dir,
        })
        .collect();
    entries.sort_by(entry_order);
    let more = entries.len().saturating_sub(FILE_TREE_FOLDER_MAX);
    entries.truncate(FILE_TREE_FOLDER_MAX);
    Ok(Listing { entries, more })
}

// ---- ツリーノード ----

/// app 側で保持するツリーノード 1 件の内部情報
#[derive(Clone, Debug)]
pub(crate) struct FtNode {
    pub kind: FileTreeNodeKind,
    /// ファイル・フォルダーのパス(グループフォルダーと注記行は None)
    pub path: Option<PathBuf>,
    /// フォルダー内の表示条件(フォルダーの場合)
    pub spec: Option<Arc<FolderSpec>>,
}

/// ツリーノードの ID 採番と逆引きテーブル
#[derive(Debug, Default)]
pub(crate) struct NodeTable {
    nodes: HashMap<usize, FtNode>,
    next_id: usize,
}

impl NodeTable {
    /// ノードを登録して ID を返す。ID はテーブルを再構築しても重複しない(古い非同期結果の識別用)
    fn register(&mut self, node: FtNode) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.nodes.insert(id, node);
        id
    }

    pub(crate) fn get(&self, id: usize) -> Option<&FtNode> {
        self.nodes.get(&id)
    }

    /// 項目を全部捨てる(番号の数え方は続ける)
    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
    }
}

/// 項目の並びから最上位のツリーノード群を構築する(前順の深さで入れ子にする)。
/// Grep 項目は初期状態で展開済みかつ未読のフォルダー。ラベルが空ならフルパスを表示する
pub(crate) fn build_roots(
    items: &[FileTreeItem],
    table: &mut NodeTable,
    resolve: &dyn Fn(&str) -> PathBuf,
) -> Vec<FileTreeNode> {
    let mut pos = 0;
    build_level(items, &mut pos, 0, table, resolve)
}

fn build_level(
    items: &[FileTreeItem],
    pos: &mut usize,
    depth: usize,
    table: &mut NodeTable,
    resolve: &dyn Fn(&str) -> PathBuf,
) -> Vec<FileTreeNode> {
    let mut out = Vec::new();
    while *pos < items.len() && items[*pos].depth >= depth {
        let item = &items[*pos];
        *pos += 1;
        let full = resolve(&item.path);
        let text = if item.label.is_empty() {
            full.display().to_string()
        } else {
            item.label.clone()
        };
        let node = match item.kind {
            FileTreeKind::Group => {
                let children = build_level(items, pos, depth + 1, table, resolve);
                // まとめのフォルダーのラベルが無いときは、パスの文字をそのまま出す(フルパスにはならない)
                let text = if item.label.is_empty() {
                    item.path.clone()
                } else {
                    text
                };
                add_node(
                    table,
                    NodeSpec::group(text, children),
                    FileTreeNodeKind::Group,
                )
            }
            FileTreeKind::Grep => add_node(
                table,
                NodeSpec::folder(text, full, Arc::new(FolderSpec::of_item(item)), true),
                FileTreeNodeKind::Folder,
            ),
            FileTreeKind::File => {
                add_node(table, NodeSpec::file(text, full), FileTreeNodeKind::File)
            }
        };
        out.push(node);
    }
    out
}

/// ツリーノード 1 件分の構築パラメータ(テーブル登録してウィンドウへ渡す前の中間形)
struct NodeSpec {
    text: String,
    path: Option<PathBuf>,
    spec: Option<Arc<FolderSpec>>,
    open: bool,
    children: Vec<FileTreeNode>,
}

impl NodeSpec {
    fn group(text: String, children: Vec<FileTreeNode>) -> Self {
        Self {
            text,
            path: None,
            spec: None,
            open: true,
            children,
        }
    }

    fn folder(text: String, path: PathBuf, spec: Arc<FolderSpec>, open: bool) -> Self {
        Self {
            text,
            path: Some(path),
            spec: Some(spec),
            open,
            children: Vec::new(),
        }
    }

    fn file(text: String, path: PathBuf) -> Self {
        Self {
            text,
            path: Some(path),
            spec: None,
            open: false,
            children: Vec::new(),
        }
    }

    fn note(text: String) -> Self {
        Self {
            text,
            path: None,
            spec: None,
            open: false,
            children: Vec::new(),
        }
    }
}

/// ノードをテーブルに登録し、ウィンドウへ渡す `FileTreeNode` を生成する。フォルダーは未読状態
fn add_node(table: &mut NodeTable, spec: NodeSpec, kind: FileTreeNodeKind) -> FileTreeNode {
    let id = table.register(FtNode {
        kind,
        path: spec.path,
        spec: spec.spec,
    });
    FileTreeNode {
        id,
        text: spec.text,
        kind,
        lazy: kind == FileTreeNodeKind::Folder,
        open: spec.open,
        children: spec.children,
    }
}

/// フォルダー `dir` の列挙結果から子ツリーノード群を生成する。子フォルダーは未読の閉じたノードとし、`spec` を継承する。
/// 上限超過分は「(ほかに N 個)」の 1 行で示す
pub(crate) fn nodes_of_listing(
    listing: &Listing,
    dir: &Path,
    spec: &Arc<FolderSpec>,
    table: &mut NodeTable,
) -> Vec<FileTreeNode> {
    let mut out: Vec<FileTreeNode> = listing
        .entries
        .iter()
        .map(|e| {
            let path = dir.join(&e.name);
            if e.is_dir {
                add_node(
                    table,
                    NodeSpec::folder(e.name.clone(), path, spec.clone(), false),
                    FileTreeNodeKind::Folder,
                )
            } else {
                add_node(
                    table,
                    NodeSpec::file(e.name.clone(), path),
                    FileTreeNodeKind::File,
                )
            }
        })
        .collect();
    if listing.more > 0 {
        // 開けない行
        let text = trf(Id::FileTreeMore, &[&listing.more.to_string()]);
        out.push(add_node(
            table,
            NodeSpec::note(text),
            FileTreeNodeKind::Note,
        ));
    }
    out
}

// ---- 再構築判定 ----

/// ツリー構築時の条件(設定元・項目・`.` が指すフォルダー)。一致すれば再構築しない
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuildKey {
    pub source: FtSource,
    pub items: Vec<FileTreeItem>,
    pub dot: Option<PathBuf>,
}

/// 再構築が必要か(未構築または現在条件と不一致の場合に true)
pub(crate) fn needs_rebuild(built: Option<&BuildKey>, now: &BuildKey) -> bool {
    built != Some(now)
}

// ---- ダイアログの「▼」のメニュー ----

/// パスの「▼」のメニュー(文言の ID, 欄に入れる文字)
pub(crate) const PATH_MENU: [(Id, &str); 7] = [
    (Id::FileTreePathCurrent, "."),
    (Id::FileTreePathIniRoot, INIROOT_TAG),
    (Id::FileTreePathDocuments, "%MyDoc%"),
    (Id::FileTreePathDesktop, "%Desktop%"),
    (Id::FileTreePathTemp, "%TEMP%"),
    (Id::FileTreePathReppuu, "%REPPUU%"),
    (Id::FileTreePathReppuuData, "%REPPUUDATA%"),
];

#[cfg(test)]
#[path = "../../../test/app/unit/filetree/tests.rs"]
mod tests;
