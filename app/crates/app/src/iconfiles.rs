//! ユーザー配置のアイコン・画像ファイル(コマンド画像およびアプリアイコン): 使用ファイルの解決、読み込み、キャッシュ。
//! 配置先は設定フォルダーの `icons` と EXE 同階層の `icons`(この順に探索する)。
//!
//! ファイル名一覧から使用ファイルを決める部分(`IconNames`)はディスク I/O を行わない。
//! フォルダー内ファイル一覧は初回必要時に 1 度だけ走査する(`rescan` で再走査)。画像本体は初回使用時に読み込み、
//! リサイズ後の画像のみをキャッシュする。状態はプロセスで 1 つ、UI スレッド専用。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use reppuu_platform::{IconSource, ImageBuf, MenuIcon, MenuImage, fit_image};

use crate::cmdnames::{row_id, row_of_command};
use crate::icons::command_icon;
use crate::keymap::AppCommand;

/// アイコン・画像を配置するフォルダー名
const ICONS_DIR: &str = "icons";
/// ウィンドウ・タスクトレイのアイコンファイル名
const APP_ICON_FILE: &str = "app.ico";
/// 検索結果ウィンドウのアイコンファイル名
const GREP_ICON_FILE: &str = "grep.ico";
/// コマンド画像の識別名サフィックス
const IMAGE_SUFFIX: &str = ".png";
/// ダークテーマ用画像の識別名サフィックス
const DARK_IMAGE_SUFFIX: &str = ".dark.png";
/// 読み込み対象ファイルのサイズ上限(バイト)
const FILE_BYTES_MAX: u64 = 1024 * 1024;
/// 画像の一辺の上限(ピクセル)
const IMAGE_SIDE_LIMIT: u32 = 1024;
/// PNG 先頭 8 バイトのシグネチャ
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
/// PNG 先頭チャンク種別(サイズ情報を保持)
const PNG_HEADER_CHUNK: &[u8] = b"IHDR";
/// 画像サイズ確認に必要な PNG 先頭バイト数
const PNG_HEAD_LEN: usize = 24;

/// 2 つのフォルダーにある、ファイルの名前の一覧
#[derive(Debug, Default)]
pub(crate) struct IconNames {
    /// 探す順のフォルダーと、その中のファイル名一覧(小文字化済み。Windows 前提で大文字・小文字を区別しない)
    folders: Vec<(PathBuf, HashSet<String>)>,
}

impl IconNames {
    /// 探す順に並べた (フォルダー, 中のファイルの名前) から作る
    pub(crate) fn new(folders: Vec<(PathBuf, Vec<String>)>) -> Self {
        Self {
            folders: folders
                .into_iter()
                .filter(|(_, names)| !names.is_empty())
                .map(|(dir, names)| (dir, names.iter().map(|n| n.to_lowercase()).collect()))
                .collect(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// フォルダーを順に見て、それぞれの中で `names` を順に探し、初めに見つかったファイル
    fn find(&self, names: &[&str]) -> Option<PathBuf> {
        let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
        self.folders.iter().find_map(|(dir, files)| {
            names
                .iter()
                .zip(&lower)
                .find(|(_, l)| files.contains(*l))
                .map(|(name, _)| dir.join(name))
        })
    }

    /// 識別名 `id` のコマンドの画像。ダークのときは、それぞれのフォルダーで、ダーク用の画像を先に探す
    pub(crate) fn image_file(&self, id: &str, dark: bool) -> Option<PathBuf> {
        let normal = format!("{id}{IMAGE_SUFFIX}");
        if !dark {
            return self.find(&[&normal]);
        }
        let dark = format!("{id}{DARK_IMAGE_SUFFIX}");
        self.find(&[&dark, &normal])
    }

    /// ウィンドウのアイコンにするファイル。検索の結果のウィンドウ(`output`)は専用のファイル、無ければ
    /// アプリのアイコンのファイル。どれも無ければ None
    pub(crate) fn window_icon_file(&self, output: bool) -> Option<PathBuf> {
        output
            .then(|| self.find(&[GREP_ICON_FILE]))
            .flatten()
            .or_else(|| self.find(&[APP_ICON_FILE]))
    }
}

/// `head`(ファイルの先頭)が、一辺の上限に収まる大きさの PNG のものか
fn png_within_limit(head: &[u8]) -> bool {
    let Some(head) = head.get(..PNG_HEAD_LEN) else {
        return false;
    };
    let side = |at: usize| {
        head[at..at + 4]
            .iter()
            .fold(0u32, |n, &b| (n << 8) | u32::from(b))
    };
    let fits = |len: u32| (1..=IMAGE_SIDE_LIMIT).contains(&len);
    head.starts_with(&PNG_SIGNATURE)
        && &head[12..16] == PNG_HEADER_CHUNK
        && fits(side(16))
        && fits(side(20))
}

/// `path` が、大きさの上限に収まるファイルか
pub(crate) fn within_size_limit(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= FILE_BYTES_MAX)
}

/// 画像のファイルを読む。PNG でない・上限を超える(展開する前に確かめる)・読めないときは None
fn read_image(path: &Path) -> Option<ImageBuf> {
    if !within_size_limit(path) {
        return None;
    }
    let mut head = [0u8; PNG_HEAD_LEN];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .ok()?;
    if !png_within_limit(&head) {
        return None;
    }
    reppuu_platform_win::load_image(path).ok()
}

/// フォルダー `dir` の中のファイルの名前(無い・読めないときは空)
fn file_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

#[derive(Default)]
struct Store {
    /// 探す順のフォルダー
    dirs: Vec<PathBuf>,
    /// 探索済みファイル名一覧(未走査なら None)
    names: Option<Rc<IconNames>>,
    /// (ファイル, 枠の一辺) ごとのリサイズ済み画像キャッシュ
    images: HashMap<(PathBuf, u32), Arc<ImageBuf>>,
    /// 再走査前のキャッシュ画像。再読込して内容が同一なら同じ `Arc` を再利用する
    /// (画像インスタンスごとに生成するメニュー用ビットマップの増殖を防ぐため)
    stale: HashMap<(PathBuf, u32), Arc<ImageBuf>>,
    /// 読み込みに失敗したファイル
    unreadable: HashSet<PathBuf>,
    /// コマンド識別名ごとのメニュー用画像プロバイダ
    sources: HashMap<String, Rc<CommandImage>>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::default());
}

/// 1 つのコマンド画像を描画時に解決するプロバイダ
#[derive(Debug)]
struct CommandImage {
    id: String,
}

impl IconSource for CommandImage {
    fn image(&self, side: u32, dark: bool) -> Option<Arc<ImageBuf>> {
        image_of_id(&self.id, side, dark)
    }
}

/// 探索フォルダーを設定する(起動時 1 回のみ。ここではディスクを読まない)。`config_dir` は設定フォルダー
/// (不使用時は None)、`exe_dir` は EXE フォルダー(不明時は空)
pub(crate) fn init(config_dir: Option<&Path>, exe_dir: &Path) {
    let exe_dir = Some(exe_dir).filter(|d| !d.as_os_str().is_empty());
    let dirs = [config_dir, exe_dir]
        .into_iter()
        .flatten()
        .map(settings_icons_dir)
        .collect();
    STORE.with(|s| s.borrow_mut().dirs = dirs);
}

/// 設定フォルダー `config_dir` 内のアイコン配置フォルダー
pub(crate) fn settings_icons_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(ICONS_DIR)
}

/// ファイル名一覧を再走査し、キャッシュ済み画像を破棄する(次回描画時に再読み込み)。
/// 戻り値はアイコン・画像の再適用が必要かどうか(再走査前後のどちらかにファイルが存在するか)
pub(crate) fn rescan() -> bool {
    let had = !names().is_empty();
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        s.names = None;
        let old = std::mem::take(&mut s.images);
        s.stale = old;
        s.unreadable.clear();
    });
    let has = !names().is_empty();
    had || has
}

/// ファイルの名前の一覧(まだ調べていなければ、ここで調べる)
pub(crate) fn names() -> Rc<IconNames> {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(names) = &s.names {
            return Rc::clone(names);
        }
        let folders = s.dirs.iter().map(|d| (d.clone(), file_names(d))).collect();
        let names = Rc::new(IconNames::new(folders));
        s.names = Some(Rc::clone(&names));
        names
    })
}

/// 識別名 `id` のコマンドの、一辺 `side` の枠に収まる大きさの画像。無い・読めないときは None
fn image_of_id(id: &str, side: u32, dark: bool) -> Option<Arc<ImageBuf>> {
    let key = (names().image_file(id, dark)?, side);
    let (found, unreadable) = STORE.with(|s| {
        let s = s.borrow();
        (s.images.get(&key).cloned(), s.unreadable.contains(&key.0))
    });
    if found.is_some() || unreadable {
        return found;
    }
    // 読み込み中は状態を借用しない(IO 中に OS イベントが再入しても借用できるように)
    let read = read_image(&key.0).map(|source| fit_image(&source, side));
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        let old = s.stale.remove(&key);
        let Some(read) = read else {
            s.unreadable.insert(key.0);
            return None;
        };
        let image = old
            .filter(|old| **old == read)
            .unwrap_or_else(|| Arc::new(read));
        s.images.insert(key, Arc::clone(&image));
        Some(image)
    })
}

/// タスクトレイのアイコンにする、置かれたファイル。無い・大きすぎるときは None(exe のアイコン)
pub(crate) fn tray_icon_file() -> Option<PathBuf> {
    names()
        .window_icon_file(false)
        .filter(|f| within_size_limit(f))
}

/// コマンド `cmd` の、一辺 `side` の枠に収まる大きさの画像。画像が無い・読めないときは None
pub(crate) fn command_image(cmd: AppCommand, side: u32, dark: bool) -> Option<Arc<ImageBuf>> {
    if names().is_empty() {
        return None;
    }
    image_of_id(&row_id(row_of_command(cmd)?), side, dark)
}

/// メニュー項目に付けるコマンド `cmd` のアイコン。画像ファイルがあれば画像(描画時に読込。失敗時は既定グリフへフォールバック)、
/// 無ければ既定グリフ。どちらも無ければ None
pub(crate) fn menu_icon(cmd: AppCommand) -> Option<MenuIcon> {
    let glyph = command_icon(cmd);
    let names = names();
    let id = (!names.is_empty())
        .then(|| row_of_command(cmd).map(row_id))
        .flatten()
        // ダーク用の画像だけのコマンドもある
        .filter(|id| names.image_file(id, true).is_some());
    let Some(id) = id else {
        return glyph.map(MenuIcon::Glyph);
    };
    let source = STORE.with(|s| {
        Rc::clone(
            s.borrow_mut()
                .sources
                .entry(id.clone())
                .or_insert_with(|| Rc::new(CommandImage { id })),
        )
    });
    Some(MenuIcon::Image(MenuImage {
        source,
        fallback: glyph,
    }))
}

#[cfg(test)]
#[path = "../../../test/app/unit/iconfiles/tests.rs"]
mod tests;
