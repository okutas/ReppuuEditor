//! ウィンドウアイコンの管理。ユーザー配置のアイコンファイル(`iconfiles`)または exe 内蔵リソース
//! (RT_GROUP_ICON 番号 1。build.rs)を、小アイコン(タイトルバー)と大アイコン(タスクバー、Alt+Tab)の
//! サイズで読み込む。サイズは表示倍率に応じた OS 推奨値(`SystemSettings::window_icon_sizes`。100%〜200% で
//! ぼやけないサイズが選ばれる)。倍率変更時に再読み込みする。

use std::path::{Path, PathBuf};

use reppuu_platform::SystemSettings;
use winit::window::Window;

use crate::iconfiles::{IconNames, within_size_limit};

/// アイコンのリソースの番号(res/reppuu.res の RT_GROUP_ICON)
#[cfg(windows)]
const ICON_ORDINAL: u16 = 1;

/// ウィンドウに設定するアイコンの取得元
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WindowIcon {
    /// 拡張子に OS が関連付けているアイコン(拡張子)
    Document(String),
    /// ユーザー配置のアイコンファイル
    File(PathBuf),
    /// exe 内蔵アイコン
    Builtin,
}

/// ウィンドウアイコンの取得元を決める。文書アイコンの拡張子 `doc_ext` があれば優先し、無ければ配置済み
/// アイコンファイル(`output` は検索結果ウィンドウか)、それも無ければ exe 内蔵アイコンを返す
pub(crate) fn window_icon(doc_ext: Option<String>, names: &IconNames, output: bool) -> WindowIcon {
    match doc_ext {
        Some(ext) => WindowIcon::Document(ext),
        None => names
            .window_icon_file(output)
            .map_or(WindowIcon::Builtin, WindowIcon::File),
    }
}

/// `window` にアプリのアイコン(ファイル `file`。None・読めない・大きすぎるファイルは exe のアイコン)を付ける。
/// どちらも読み込めなければ、何もしない(既定のアイコンのまま)
#[cfg(windows)]
pub(crate) fn apply(window: &Window, settings: &dyn SystemSettings, file: Option<&Path>) {
    use winit::dpi::PhysicalSize;
    use winit::platform::windows::{IconExtWindows, WindowExtWindows};
    use winit::window::Icon;

    let file = file.filter(|f| within_size_limit(f));
    let (small, big) = settings.window_icon_sizes(window.scale_factor());
    let load = |s: u32| {
        let size = Some(PhysicalSize::new(s, s));
        file.and_then(|f| Icon::from_path(f, size).ok())
            .or_else(|| Icon::from_resource(ICON_ORDINAL, size).ok())
    };
    window.set_window_icon(load(small));
    window.set_taskbar_icon(load(big));
}

#[cfg(not(windows))]
pub(crate) fn apply(_window: &Window, _settings: &dyn SystemSettings, _file: Option<&Path>) {}

/// ウィンドウアイコンに使う拡張子(小文字・ドットなし)。文書アイコン無効時や Grep 結果では None(現行アプリアイコンを使用)。
/// パスなし・拡張子なしの文書は `txt`(タブと同様)
pub(crate) fn doc_icon_ext(enabled: bool, output: bool, path: Option<&Path>) -> Option<String> {
    if !enabled || output {
        return None;
    }
    let ext = path
        .and_then(Path::extension)
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| !e.is_empty());
    Some(ext.unwrap_or_else(|| "txt".to_string()))
}

#[cfg(test)]
#[path = "../../../test/app/unit/icon/tests.rs"]
mod tests;
