//! Windows の実装。GDI + DirectWrite で描画する。
//! 外部に公開するのは、実装を生成するファクトリ関数のみ。`app` は `reppuu-platform` のトレイト経由で利用する。

#![cfg(windows)]

mod appdata;
mod c2;
mod choice_dialog;
mod clipboard;
mod codepage;
mod color;
mod compare_dialog;
mod control_dialog;
mod darkdlg;
mod darkdwm;
mod darkmenu;
mod darkui;
mod datetime;
mod dialog;
mod dialog_classic;
mod dialog_help;
mod diff_dialog;
mod dlgtemplate;
mod dragdrop;
mod eudc;
mod exec_dialog;
mod extlib;
mod fallback;
mod file_store;
mod file_tree_dialog;
mod font;
mod font_dialog;
mod glyph;
mod grid;
mod help;
mod iconfont;
mod imageload;
mod imestate;
mod import_export;
mod instance;
mod line;
mod list_dialog;
mod lvutil;
mod measurer;
mod menu;
mod menuicon;
mod metaenv;
mod name_dialog;
mod outline_window;
mod pick_dialog;
mod popup;
mod process;
mod reconvert;
mod settings_dialog;
mod sqlplus;
mod system;
mod table_filter_dialog;
mod tag_list_dialog;
mod tag_make_dialog;
mod text_dialog;
mod tooltip;
mod tray;
mod uifont;
mod update_dialog;
mod user_classes;
mod wide;

use std::sync::Arc;

use reppuu_platform::{
    ChoiceDialog, Clipboard, FileDialog, FileStore, FontDialog, FontSpec, InstanceChannel,
    ListDialog, MainWindowOps, MenuHost, MessageBox, MouseCapture, NativeWindow, PhysicalSize,
    PopupMenu, Renderer, Result, SettingsDialog, SystemSettings, TextMeasurer, Tooltip,
    UpdateDialog,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
};

use crate::font::win_err;

/// 共有の DirectWrite ファクトリを生成する
fn create_factory() -> std::result::Result<IDWriteFactory, String> {
    // SAFETY: 種類は共有で、渡すのは定数だけ
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
        .map_err(win_err("DWriteCreateFactory"))
}

/// GDI + DirectWrite ベースの描画層を生成する。`size` は物理ピクセル、`scale` は表示スケール(1.0 = 100%)
pub fn create_renderer(
    window: NativeWindow,
    size: PhysicalSize,
    scale: f64,
    font: &FontSpec,
) -> Result<Box<dyn Renderer>> {
    Ok(Box::new(c2::create(window, size, scale, font)?))
}

/// OS の設定(ホイールの行数など)を読む
pub fn create_system_settings() -> Box<dyn SystemSettings> {
    Box::new(system::WinSettings)
}

/// メッセージボックス
pub fn create_message_box() -> Box<dyn MessageBox> {
    Box::new(system::WinMessageBox)
}

/// 「一覧から1つ選ぶ + チェック」のダイアログ(文字コードの指定)
pub fn create_choice_dialog() -> Box<dyn ChoiceDialog> {
    Box::new(choice_dialog::WinChoiceDialog)
}

/// OS のコードページ API を登録する(起動時に 1 回。起動引数と設定を読み込む前に呼ぶ)
pub use crate::codepage::register as register_code_page_api;

/// 「一覧から 1 つ選んで 3 つのボタンのどれかで閉じる」ダイアログ(タイプ別設定一覧)
pub fn create_list_dialog() -> Box<dyn ListDialog> {
    Box::new(list_dialog::WinListDialog)
}

/// 現在のユーザーの `Software\Classes` を操作する API (ファイルの関連付けの読み書き・削除)
pub fn create_user_classes() -> Arc<dyn reppuu_platform::UserClasses> {
    Arc::new(user_classes::WinUserClasses)
}

/// 外部 DLL (正規表現ライブラリ・MIGEMO)を読み込む API。読み込むのは渡されたフルパスのファイルのみ
pub fn create_external_libraries() -> Arc<dyn reppuu_platform::ExternalLibraries> {
    Arc::new(extlib::WinExternalLibraries)
}

/// コントロールコード入力ダイアログ
pub fn create_control_code_dialog() -> Box<dyn reppuu_platform::ControlCodeDialog> {
    Box::new(control_dialog::WinControlCodeDialog)
}

/// 絞り込み欄付きの 2 列一覧から 1 行選ぶダイアログ(コードページ選択)
pub fn create_pick_list_dialog() -> Box<dyn reppuu_platform::PickListDialog> {
    Box::new(pick_dialog::WinPickListDialog)
}

/// ファイル内容比較のダイアログ
pub fn create_compare_dialog() -> Box<dyn reppuu_platform::CompareDialog> {
    Box::new(compare_dialog::WinCompareDialog)
}

/// DIFF差分表示のダイアログ
pub fn create_diff_dialog() -> Box<dyn reppuu_platform::DiffDialog> {
    Box::new(diff_dialog::WinDiffDialog)
}

/// 外部コマンド実行ダイアログ
pub fn create_exec_dialog() -> Box<dyn reppuu_platform::ExecDialog> {
    Box::new(exec_dialog::WinExecDialog)
}

/// 表の列の絞り込みダイアログ
pub fn create_table_filter_dialog() -> Box<dyn reppuu_platform::TableFilterDialog> {
    Box::new(table_filter_dialog::WinTableFilterDialog)
}

/// タグジャンプ一覧ダイアログ
pub fn create_tag_list_dialog() -> Box<dyn reppuu_platform::TagListDialog> {
    Box::new(tag_list_dialog::WinTagListDialog)
}

/// タグファイル作成ダイアログ
pub fn create_tag_make_dialog() -> Box<dyn reppuu_platform::TagMakeDialog> {
    Box::new(tag_make_dialog::WinTagMakeDialog)
}

/// ファイルツリー設定ダイアログ
pub fn create_file_tree_dialog() -> Box<dyn reppuu_platform::FileTreeDialog> {
    Box::new(file_tree_dialog::WinFileTreeDialog)
}

/// 外部プログラムを起動して出力を受け取る API (プロセス内で 1 つを共有)
pub fn create_process_runner() -> Arc<dyn reppuu_platform::ProcessRunner> {
    Arc::new(process::WinProcessRunner)
}

/// 実行中のコンソールの SQL*Plus へ書き込み・前面表示を行う API (プロセス内で 1 つを共有)
pub fn create_sqlplus() -> Arc<dyn reppuu_platform::SqlPlus> {
    Arc::new(sqlplus::WinSqlPlus::new())
}

/// HTML ヘルプを開く API (プロセス内で 1 つを共有。`hhctrl.ocx` は最初に開くときに読み込む)
pub fn create_help_viewer() -> Arc<dyn reppuu_platform::HelpViewer> {
    Arc::new(help::WinHelpViewer::new())
}

/// 外部で書き換えられたファイルの通知ダイアログ
pub fn create_update_dialog() -> Box<dyn UpdateDialog> {
    Box::new(update_dialog::WinUpdateDialog)
}

/// 読み取り専用の複数行欄とコピー・閉じるボタンを持つダイアログ(ファイルのプロパティ)
pub fn create_text_dialog() -> Box<dyn reppuu_platform::TextDialog> {
    Box::new(text_dialog::WinTextDialog)
}

/// 共通設定(簡易設定)のダイアログ
pub fn create_settings_dialog() -> Box<dyn SettingsDialog> {
    Box::new(settings_dialog::WinSettingsDialog)
}

pub use settings_dialog::settings_page_sizes;

pub use dialog_help::{HelpHandler, HelpSource, set_help_handler};

/// 1 行入力のダイアログ
pub fn create_text_input_dialog() -> Box<dyn reppuu_platform::TextInputDialog> {
    Box::new(settings_dialog::WinTextInputDialog)
}

/// プロセスをモニターごとの DPI 対応(V2)に設定する。通常はイベントループ(winit)が同じ設定を行うが、起動時の
/// プロファイルマネージャはそれより前に表示されるため、先に設定しておく(ダイアログを表示すると DPI 対応を変更できなくなり、
/// その後の全ウィンドウがぼやけるため)。設定済みの 2 回目以降は何も変わらない
pub fn become_dpi_aware() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: 定数を渡すだけ。すでに決まっていて失敗しても、続けられる
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// 名前を入力する小さなダイアログ(プロファイル名)
pub fn create_name_dialog() -> Box<dyn reppuu_platform::NameDialog> {
    Box::new(name_dialog::WinNameDialog)
}

/// 履歴とお気に入り管理ダイアログ
pub fn create_history_dialog() -> Box<dyn reppuu_platform::HistoryDialog> {
    Box::new(settings_dialog::WinHistoryDialog)
}

/// 文字色統一・背景色統一のダイアログ
pub fn create_color_unify_dialog() -> Box<dyn reppuu_platform::ColorUnifyDialog> {
    Box::new(settings_dialog::WinColorUnifyDialog)
}

/// フォントダイアログ(「フォント設定...」)
pub fn create_font_dialog() -> Box<dyn FontDialog> {
    Box::new(font_dialog::WinFontDialog)
}

/// ポップアップメニュー(右クリックメニュー)
pub fn create_popup_menu() -> Box<dyn PopupMenu> {
    Box::new(popup::WinPopupMenu)
}

pub use crate::dragdrop::{drag_threshold, init_ole};

/// ウィンドウのドラッグ&ドロップ(UI スレッドで生成して使用する)
pub fn create_drag_drop() -> Box<dyn reppuu_platform::DragDrop> {
    Box::new(dragdrop::WinDragDrop::new())
}

/// メニューバー(UI スレッドで生成して使用する)
pub fn create_menu_host() -> Box<dyn MenuHost> {
    Box::new(menu::WinMenuHost::new())
}

/// アウトラインウィンドウ(UI スレッドで生成して使用する)
pub fn create_outline_window() -> Box<dyn reppuu_platform::OutlineWindow> {
    Box::new(outline_window::WinOutlineWindow::new())
}

/// イベントループ生成時に渡すメッセージフック(winit の `with_msg_hook`)。表示中のアウトラインウィンドウ宛ての
/// キーを OS のダイアログ処理(Tab・Enter・Esc・アクセスキー)へ渡し、ウィンドウ内の F11・Alt+F2 を app へ通知する。
/// 処理したら true。`msg` は winit が渡す `MSG` を指すポインタ
pub fn outline_message_hook(msg: *const std::ffi::c_void) -> bool {
    outline_window::message_hook(msg)
}

/// OS コントロールの配色(UI スレッドで使用。プロセス内で 1 つを共有)
pub fn create_ui_theme() -> Box<dyn reppuu_platform::UiTheme> {
    Box::new(darkui::WinUiTheme)
}

/// ツールチップ(ツールバーのボタン用。UI スレッドで生成して使用する)
pub fn create_tooltip() -> Box<dyn Tooltip> {
    Box::new(tooltip::WinTooltip::new())
}

/// クリップボード
pub fn create_clipboard() -> Box<dyn Clipboard> {
    Box::new(clipboard::WinClipboard)
}

/// 現在の日付・時刻の文字列(OS の書式)
pub fn create_date_time() -> Box<dyn reppuu_platform::DateTimeText> {
    Box::new(datetime::WinDateTime)
}

/// メタ文字列(`%名前%`)の解決先。`data_dir` は設定ファイルのあるフォルダー(設定を使わないときは None)
pub fn create_meta_env(data_dir: Option<String>) -> Box<dyn reppuu_platform::MetaEnv> {
    Box::new(metaenv::WinMetaEnv::new(data_dir))
}

/// マウスのキャプチャ
pub fn create_mouse_capture() -> Box<dyn MouseCapture> {
    Box::new(system::WinMouseCapture)
}

/// 2 回目の起動時の受け渡し(名前付きパイプ)
pub fn create_instance_channel() -> Box<dyn InstanceChannel> {
    Box::new(instance::WinInstanceChannel)
}

/// タスクトレイ(通知領域のアイコン・グローバルホットキー・メニュー)。UI スレッドで生成して使用する。
/// 通知を受ける隠しウィンドウを作成する。`on_event` はそのウィンドウプロシージャから呼ばれるため、軽量な処理にとどめてイベントを送信すること
pub fn create_tray_host(
    on_event: Box<dyn Fn(reppuu_platform::TrayEvent)>,
) -> Result<Box<dyn reppuu_platform::TrayHost>> {
    Ok(Box::new(tray::WinTrayHost::new(on_event)?))
}

/// 主ウィンドウの操作(前面表示、有効・無効の切り替え)
pub fn create_main_window_ops() -> Box<dyn MainWindowOps> {
    Box::new(system::WinMainWindowOps)
}

pub fn create_measurer() -> Result<Box<dyn TextMeasurer>> {
    Ok(Box::new(measurer::DwriteMeasurer::new()?))
}

pub use dialog::set_classic_dialog;
pub use imageload::load_image;

/// ファイルダイアログ(開く、名前を付けて保存)
pub fn create_file_dialog() -> Box<dyn FileDialog> {
    Box::new(dialog::WinFileDialog)
}

pub use appdata::{DataRoots, data_roots, is_packaged};

/// 保存の OS 依存部分。バックアップの配置先は、`data_roots` の `local` 配下の `Reppuu\backup\`
pub fn create_file_store() -> Arc<dyn FileStore> {
    Arc::new(file_store::WinFileStore::new())
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/tests.rs"]
pub(crate) mod tests;
