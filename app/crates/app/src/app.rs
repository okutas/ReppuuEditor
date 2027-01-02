//! 1 つのウィンドウ(`Win`)の状態と winit イベント処理。ウィンドウを表示し、文書(読み込み中を含む)を
//! view が生成した描画命令リストで描画する。全ウィンドウを保持してイベントを振り分けるのは `hub.rs`。
//! 編集(キー、マウス、IME、クリップボード)は `edit.rs`。

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use reppuu_core::{
    Applied, Bookmarks, CharCode, CursorSnapshot, DEFAULT_SEGMENT_LEN, Document, Editor, EolMode,
    LoadEvent, LoadHandle, LoadOptions, LoadState, OpenMode, ReadError, RowLayout, RowRef,
    SegmentConfig, WrapSpec, pos_near_chars,
};
use reppuu_csv::{CsvScanner, Quote, RecordCount, RecordIndex};
use reppuu_platform::{
    ChoiceDialog, Clipboard, DrawItem, DrawList, FileDialog, FileStore, FontDialog, FontMetrics,
    FontSpec, ListDialog, MainWindowOps, MenuHost, MenuId, MessageBox, MessageButtons, MessageKind,
    MessageResult, MouseCapture, NativeMenu, NativeWindow, OutlineEvent, OutlineWindow, Palette,
    PhysicalSize, PopupMenu, Rect, Renderer, SettingsDialog, SystemSettings, TextMeasurer, Theme,
    Tooltip, UiTheme, UpdateDialog,
};
use reppuu_search::Matcher;
use reppuu_ui::{Env, FunctionKeys, Panel, TabBar, TabHit, Toolbar, draw_completion, draw_help};
use reppuu_view::{
    Columns, CursorLine, EditView, Geometry, Guides, HighlightFn, HighlightQuery, MarkColorFn,
    MarkFn, MinimapMarks, PanelLayer, Preedit, RowIndex, RowRecord, ScreenParams, Symbols,
    TableParams, ViewLimits, Viewport, WrapView, autoscroll_mark_radius, build_pane, build_table,
    columns_total, gutter_digits, limits, limits_wrapped, minimap_fill_missing,
    push_autoscroll_mark, push_minimap, push_split_chrome, push_window_bands, scaled_px, strings,
};
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Theme as WinTheme, Window, WindowId};

use crate::alignstate::AlignPlan;
use crate::args::Args;
use crate::bg::{BgJob, PendingBulk};
use crate::config::{self, Prefs};
use crate::csvstate::{CsvColors, overlay_spans};
use crate::deferred::DeferredQueue;
use crate::edit::{Notice, TextDrag, ignores_activating_press};
use crate::filetype::DocType;
use crate::find::SearchState;
use crate::grepargs::GrepStartup;
use crate::highlight::{BufSource, HighlightCtx};
use crate::icon;
use crate::iconfiles;
use crate::isearch::ISearch;
use crate::keymap::accepts_key;
use crate::layout;
use crate::menu::{self, MenuFacts};
use crate::openfile::limit_open_count;
use crate::outline_ui::{OutlineJob, OutlineStatus};
use crate::outline_window_ui::{OutlineView, outline_checks_of};
use crate::recent::{self, PendingRestore, RestoreTarget};
use crate::replace_ui::ReplaceState;
use crate::save::{OpenRequest, SaveJob};
use crate::search_ui::PanelKind;
use crate::search_ui::marks_in;
use crate::shared::{HistoryStore, SharedHistory};
use crate::startup::{Delivery, ScrollOrigin, Startup, WindowGeometry};
use crate::tabbar_ui::panel_measure;
use crate::tablerows::record_of_row;
use crate::tablestate::{table_frame_for, table_size_of};
use crate::titles::NameStyle;
use crate::toolbar_ui;
use crate::winlist::{self, WinInfo};
use crate::winsize::ArrangeGuard;

/// ウィンドウを識別する ID(生成順の連番。閉じたウィンドウの番号は再利用しない)。バックグラウンドスレッドが通知を送る
/// 宛先指定に使うため `Send`。winit の `WindowId` は OS のウィンドウハンドルであり、破棄後に別ウィンドウへ再利用されると
/// 古い通知が新しいウィンドウに届く恐れがあるため、自前の連番を用いる
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WinKey(pub u64);

/// バックグラウンドスレッド等から UI スレッドを起こすイベント。`Wake` 以外は宛先ウィンドウの ID を持つ
/// (閉じたウィンドウ宛てのイベントは受信側で破棄する)
#[derive(Debug)]
pub enum UserEvent {
    LoadProgress(WinKey),
    SaveProgress(WinKey),
    /// バックグラウンド検索・すべて置換が完了した
    Background(WinKey),
    /// バックグラウンドの表示行数再計算の結果が届いた
    RowCount(WinKey),
    /// バックグラウンドの色分け境界再計算の結果が届いた
    Highlight(WinKey),
    /// バックグラウンドの CSV レコード境界再計算の結果が届いた
    CsvCount(WinKey),
    /// Grep 結果が届いた
    Grep(WinKey),
    /// Grep 検索場所チェック(バックグラウンドスレッド)の結果が届いた
    GrepCheck(WinKey),
    /// アウトライン解析結果が届いた
    Outline(WinKey),
    /// 表の絞り込みフラグ計算(バックグラウンド)の結果が届いた
    TableFilter(WinKey),
    /// ファイルツリーのフォルダー一覧取得(バックグラウンドスレッド)の結果が届いた
    FileTree(WinKey),
    /// キーワードヘルプ辞書のバックグラウンド読み込みが完了した(待機中ウィンドウ向け)
    KeywordDicts(WinKey),
    /// 差分計算の結果が届いた
    Diff(WinKey),
    /// 外部コマンドの出力が届いた(プロセス全体で 1 つのみ実行可能なため宛先 ID はない)
    Exec,
    /// タグファイル作成が完了した(プロセス全体で 1 つのみ実行可能なため宛先 ID はない)
    TagMake,
    /// 開いているファイルの変更確認(バックグラウンドスレッド)の結果が届いた
    Watch(WinKey),
    /// 復元用データの書き出し(バックグラウンドスレッド)が完了した
    Recovery(WinKey),
    /// 起動後の復元用データスキャン(バックグラウンドスレッド)の結果が届いた
    RecoveryScan(reppuu_core::Scan),
    /// アウトラインウィンドウからのイベント
    OutlineWindow(WinKey, OutlineEvent),
    /// メニューバーの項目が選択された(項目 ID と選択時のメニュー世代)
    Menu(WinKey, MenuId, u32),
    /// OS が先に捕捉するキー(Alt+F4・Alt+F10)が押された
    OsKey(WinKey, reppuu_platform::OsKey),
    /// ドラッグ&ドロップ(他アプリ・ウィンドウから)のイベント
    Drop(WinKey, reppuu_platform::DropEvent),
    /// 後続起動した烈風からのオープン要求(2 回目の起動)。読み込めなかった場合は破棄理由
    External(Result<Box<Delivery>, String>),
    /// タスクトレイからのイベント(メニュー表示要求・新規作成)
    Tray(reppuu_platform::TrayEvent),
    /// イベントループを起床させるだけの通知(受信時は何もしない)。`about_to_wait` 内でメニューやダイアログのモーダルループを回した後に送る。
    /// winit はイベントハンドラ実行中に届いたイベント(WM_CLOSE 等)を保留し、非保留処理されたイベントか `NewEvents` まで流さない。
    /// 起床させないと保留されたまま待機に入り、終了要求が処理されない
    Wake,
}

/// ウィンドウの整列方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrangeKind {
    /// 少しずつずらして重ねる
    Cascade,
    /// 上下に並べる(横長)
    Stacked,
    /// 左右に並べる(縦長)
    SideBySide,
}

/// ウィンドウからハブ(`hub.rs`)への要求。ウィンドウは直接実行せずキューに積み、イベント処理を抜けたあとに
/// ハブがまとめて実行する(新規ウィンドウ作成にはウィンドウメソッドが持たない `ActiveEventLoop` が必要なため)
pub(crate) enum HubRequest {
    /// 空の新規ウィンドウを開く
    NewWindow,
    /// ファイルを開く。要求ごとに同じファイルを開いているウィンドウがあれば前面に出し、なければ
    /// `allow_current` で要求元ウィンドウが空ならそこへ、それ以外は新規ウィンドウで開く
    Open {
        requests: Vec<OpenRequest>,
        allow_current: bool,
        /// 2 回目の起動で渡された要求(グループ化時、設定 `open_new_window` で新グループにする)
        external: bool,
    },
    /// 2 回目の起動で渡された要求(ファイル・グループ・タイプ・大きさと位置・Grep・Grep パネル)を起動時と同様に適用する
    Delivered(Box<Delivery>),
    /// 設定が変更された(新しい設定値を他の全ウィンドウへ適用する)
    SettingsChanged {
        settings: Box<reppuu_config::Settings>,
        prefs: Box<Prefs>,
    },
    /// キー割り当て表が変更された(要求元以外の全ウィンドウで表示を更新する)
    KeysChanged,
    /// メインメニュー構成またはそこに表示されるカスタムメニューが変更された(全ウィンドウでメニューバーを差し替える)
    MenuBarChanged,
    /// ツールバー構成またはボタン名が変更された(全ウィンドウでツールバーを再構築する)
    ToolbarChanged,
    /// 配置された画像・アイコンファイルを再スキャンした(全ウィンドウとタスクトレイのアイコンを再適用する)
    IconFilesChanged,
    /// 全ウィンドウを閉じる(`CloseAll`・`QuitAll`・`ExitApp`。要求元は最後)または要求元以外を閉じる(`CloseOthers`)。
    /// `command` は呼び出し元コマンド。開いた順に 1 つずつ閉じ、変更があれば確認し、キャンセルされたら残りは中断する
    CloseWindows { command: crate::keymap::AppCommand },
    /// ウィンドウ管理ダイアログを表示する(要求元ウィンドウをオーナーとし、全ウィンドウを保持するハブが表示する)
    WindowManager,
    /// 開いた順で次(`forward`)または前のウィンドウを前面に出す
    StepWindow { forward: bool },
    /// 指定ウィンドウを前面に出す(ウィンドウ一覧からの選択)
    Activate(WinKey),
    /// `subject` のタブを基準に `scope` の範囲のタブを閉じる(閉じる順に 1 つずつ処理。
    /// 変更があればそのタブに切り替えて保存確認し、キャンセルされたら残りは中断する)
    CloseScope {
        scope: crate::groups::CloseScope,
        subject: WinKey,
    },
    /// 全ウィンドウに開いた順で「すべて保存」(変更のある文書を確認なしで上書き保存)を要求する。
    /// 保存完了は待たない(文書ごとにバックグラウンドで進行)
    SaveAll,
    /// 空の新規グループ(新規ウィンドウ)を開く
    NewGroup,
    /// タブ操作(タブ移動・グループ移動・分離・他グループへの移動)。基準は要求元ウィンドウ(現在のタブ)
    TabOp(crate::groups::TabOp),
    /// タブドラッグのドロップ(ドロップ位置判定と移動はハブが担当)
    TabDrop(crate::groups::TabDrop),
    /// 右クリックされたタブ(`index` 番目)に切り替えて前面に出し、右ボタン解放時にタブメニューを表示するフラグを立てる
    /// (`x`, `y` は押下位置。切替先ウィンドウはマウス移動未受信のためこれを現在位置とする)
    ActivateForMenu {
        key: WinKey,
        index: usize,
        x: i32,
        y: i32,
    },
    /// ウィンドウを整列する(重ねて・上下に・左右に)
    Arrange(ArrangeKind),
    /// 全ウィンドウを最小化する
    MinimizeAll,
    /// Grep を開始する。新規ウィンドウを作成し結果を出力する(同時実行は 1 つ。実行中なら要求元ウィンドウへ通知)
    Grep(Box<crate::grep_ui::GrepRequest>),
    /// タグジャンプ: `request` のファイルを通常経路で開く(既開なら前面に出してキャレット移動)。
    /// `has_line` が偽(行・桁未指定)なら、既開時はキャレット位置維持、新規オープン時は先頭を開く。
    /// `from` は要求元ウィンドウの元位置(0 始まりの行・桁)で、タグジャンプバック用にスタックへ積む
    TagJump {
        request: OpenRequest,
        has_line: bool,
        from: (usize, u32),
        /// ジャンプ先を開いたあと要求元ウィンドウを閉じる(ジャンプ先が自身なら閉じない)
        close_origin: bool,
    },
    /// タグジャンプバック: 記録された元のうち最新(未クローズ)のウィンドウ位置へ戻る
    TagJumpBack,
    /// Grep 置換で書き換えられた既開ファイルを再読み込みする。要求元(結果)ウィンドウへ未再読込ファイルを返す
    GrepReopen { paths: Vec<std::path::PathBuf> },
    /// 異常終了時の復元データを復元する。1 件ずつ、要求元ウィンドウが空ならそこへ、それ以外は新規ウィンドウで開く
    Recover(Vec<reppuu_core::Found>),
    /// ファイル内容比較: `target` ウィンドウの本文スナップショットとキャレット位置・本文世代を取得し、
    /// 要求元ウィンドウの比較処理へ渡す(ウィンドウ不在・読込中なら要求元ウィンドウへ通知)
    Compare { target: WinKey, side_by_side: bool },
    /// ファイル内容比較の結果(要求元ウィンドウから)。`found` は最初の相違位置(要求元, 相手)。
    /// ハブが相手の存続および比較中の変更有無を確認し、双方のキャレットを移動する
    CompareDone {
        target: WinKey,
        found: Option<(usize, usize)>,
        other_generation: u64,
        side_by_side: bool,
    },
    /// DIFF 差分表示: `target` ウィンドウの本文スナップショットを取得し、要求元ウィンドウの比較処理へ渡す
    /// (ウィンドウ不在・読込中なら要求元ウィンドウへ通知)
    Diff {
        target: WinKey,
        settings: Box<reppuu_config::DiffSettings>,
    },
    /// 外部コマンドを開始する(プロセス全体で同時実行は 1 つ。実行中なら要求元ウィンドウへ通知)。
    /// 出力先がアウトプットの場合、アウトプットウィンドウ(なければ要求元グループの別タブ)を作成して前面に出す
    Exec(Box<crate::exec::ExecPlan>),
    /// 実行中の外部コマンドを中止する(プロセスと子プロセスをまとめて停止)
    ExecCancel,
    /// タグファイルを作成する(プロセス全体で同時実行は 1 つ。ctags 不在・実行中なら要求元ウィンドウへ通知)
    MakeTags(Box<crate::tagfile::TagMakePlan>),
    /// アウトプットウィンドウを前面に出す(なければ空ウィンドウを作成)
    ShowOutput,
}

/// 読込中の再描画間隔(進捗とスクロールバー更新)
const PROGRESS_INTERVAL: Duration = Duration::from_millis(60);
/// 1 回の通知で読込イベントを反映する時間上限(UI 応答を止めないため)
pub(crate) const PUMP_BUDGET: Duration = Duration::from_millis(8);
/// Grep 結果の再描画における 1 回あたりの時間予算(超過分は次回へ回す)
const GREP_PAINT_BUDGET: Duration = Duration::from_millis(8);
/// Grep 結果の再描画を分割する帯の高さ(行数)
const GREP_PAINT_BAND_ROWS: i32 = 6;

/// 描画層と関連リソース。ウィンドウより先に破棄する(`Win` のフィールド宣言順)
pub(crate) struct Gfx {
    pub renderer: Box<dyn Renderer>,
    pub measurer: Box<dyn TextMeasurer>,
    pub font: FontSpec,
    pub columns: Columns,
    pub metrics: FontMetrics,
    pub size: PhysicalSize,
    pub scale: f64,
    /// 本文に適用中の文字間隔・行間隔(物理ピクセル。`with_spacing` と描画層の行間隔に適用した値)
    pub spacing: (i32, i32),
}

/// スクロールバーのつまみをつかんでいる間の状態
#[derive(Clone, Copy)]
pub(crate) struct BarDrag {
    pub vertical: bool,
    /// つまみの先頭からつかんだ位置までの距離
    pub grab: i32,
}

/// 1 ウィンドウ分の状態(画面・文書・実行中ジョブ・入力途中状態)。
/// 履歴および設定ファイル値はウィンドウごとにコピーを持つ(設定変更はハブが全ウィンドウへ配信する)
pub struct Win {
    /// 描画層。ウィンドウより先に破棄する(フィールド宣言順)
    pub(crate) gfx: Option<Gfx>,
    pub(crate) window: Option<Window>,
    /// このウィンドウの識別 ID(バックグラウンドスレッドやメニューの通知宛先)
    pub(crate) key: WinKey,
    pub(crate) proxy: EventLoopProxy<UserEvent>,
    /// ハブへの要求キュー(イベント処理を抜けた後にハブが取り出す)
    pub(crate) requests: Vec<HubRequest>,
    /// 履歴(全ウィンドウ共有。借用中に他ウィンドウやハブを呼ばない)
    pub(crate) history: SharedHistory,
    /// 正規表現ライブラリ(外部 DLL)の状態(全ウィンドウ共有。借用中に他ウィンドウやハブを呼ばない)
    pub(crate) regex_lib: crate::extlib::SharedRegexLibrary,
    /// MIGEMO(外部 DLL と辞書)の状態(全ウィンドウ共有。借用中に他ウィンドウやハブを呼ばない)
    pub(crate) migemo: crate::extlib::SharedMigemo,
    /// メインウィンドウ操作(前面化・有効/無効の切り替え)
    pub(crate) main_ops: Box<dyn MainWindowOps>,
    /// 送信済みで未処理の起床通知があるか(通知の過剰蓄積を防止)
    wake_pending: Arc<AtomicBool>,
    pub(crate) settings: Box<dyn SystemSettings>,
    pub(crate) message_box: Box<dyn MessageBox>,
    pub(crate) popup_menu: Box<dyn PopupMenu>,
    /// メニューバー
    pub(crate) menu_host: Box<dyn MenuHost>,
    /// メニューバー項目 ID(1 始まり)に対応するコマンド(未装着時は空)
    pub(crate) menu_commands: Vec<crate::keymap::AppCommand>,
    /// 状態に応じて文言を差し替える項目ルール(`menu_commands` と同時更新)
    menu_rules: Vec<crate::mainmenu::ItemRule>,
    /// 項目 ID とコマンドの対応を更新した世代。旧メニューからの選択通知を破棄するために使用
    menu_generation: Rc<Cell<u32>>,
    /// メニューへ最後に反映した状態(無効化・チェック判定用。変化時のみ再反映)
    pub(crate) menu_synced: Option<MenuFacts>,
    /// タイトルバーのアイコンドラッグ用に最後に渡したファイル(文書パス変更時のみ更新)
    drag_file_synced: Option<PathBuf>,
    /// 設定ファイルの値(起動時読込、共通設定ダイアログ・表示切替・設定再読込で更新。`prefs` は本値から生成)
    pub(crate) settings_values: reppuu_config::Settings,
    /// 共通設定ダイアログ・フォントダイアログ(OS 標準部品)
    pub(crate) dlg_settings: Box<dyn SettingsDialog>,
    /// タイプ別設定一覧ダイアログ
    pub(crate) dlg_list: Box<dyn ListDialog>,
    /// 名前入力ダイアログ(プロファイルマネージャの新規作成・名前変更)
    pub(crate) dlg_name: Box<dyn reppuu_platform::NameDialog>,
    /// コントロールコード入力ダイアログ
    pub(crate) dlg_ctrl: Box<dyn reppuu_platform::ControlCodeDialog>,
    /// コードページ選択ダイアログ(絞り込み欄付き 2 列一覧)
    pub(crate) dlg_pick: Box<dyn reppuu_platform::PickListDialog>,
    /// DIFF 差分表示ダイアログ
    pub(crate) dlg_diff: Box<dyn reppuu_platform::DiffDialog>,
    /// 外部コマンド実行ダイアログ
    pub(crate) dlg_exec: Box<dyn reppuu_platform::ExecDialog>,
    /// タグジャンプ一覧ダイアログ
    pub(crate) dlg_tag_list: Box<dyn reppuu_platform::TagListDialog>,
    /// タグファイル作成ダイアログ
    pub(crate) dlg_tag_make: Box<dyn reppuu_platform::TagMakeDialog>,
    /// 表の列絞り込みダイアログ
    pub(crate) dlg_table_filter: Box<dyn reppuu_platform::TableFilterDialog>,
    /// ファイルツリー設定ダイアログ
    pub(crate) dlg_file_tree: Box<dyn reppuu_platform::FileTreeDialog>,
    /// ファイル内容比較ダイアログ
    pub(crate) dlg_compare: Box<dyn reppuu_platform::CompareDialog>,
    /// 現在日時文字列の取得(OS 書式)
    pub(crate) date_time: Box<dyn reppuu_platform::DateTimeText>,
    pub(crate) dlg_font: Box<dyn FontDialog>,
    /// 履歴とお気に入り管理ダイアログ
    pub(crate) dlg_history: Box<dyn reppuu_platform::HistoryDialog>,
    /// ツールバー。表示可否は `toolbar_visible()`
    pub(crate) toolbar: Toolbar,
    /// ツールバーの検索ボックス状態。表示可否は `search_box_shown()`
    pub(crate) search_box: crate::search_box::SearchBox,
    /// ボタン番号(左から 0 始まり、区切り除外)に対応するコマンド
    pub(crate) toolbar_commands: Vec<crate::keymap::AppCommand>,
    /// ツールバーへ最後に反映した状態(無効化判定用。変化時のみ再反映)
    pub(crate) toolbar_synced: Option<MenuFacts>,
    /// ツールバー要素生成時の検索ボックス幅・表示スケール・差し替え画像の明暗(未適用時は None)。
    /// 全体が None なら次回再構築する
    pub(crate) toolbar_built: Option<(Option<i32>, u64, Option<bool>)>,
    /// ツールチップ(OS コントロール)
    pub(crate) tooltip: Box<dyn Tooltip>,
    /// 現在ツールチップを表示対象としているボタン
    pub(crate) tooltip_for: Option<usize>,
    /// ミニマップ状態(キャッシュ行・描画前提・押下状態・ツールチップ)。表示可否は `minimap_enabled()`
    pub(crate) mm: crate::minimap_ui::MinimapState,
    /// 背景色と合成済みの背景画像ビットマップ(現在のタイプで指定され読込成功時)とそのキャッシュキー
    pub(crate) bg_bitmap: Option<Arc<reppuu_platform::BgBitmap>>,
    pub(crate) bg_key: Option<crate::bgimage_ui::BgKey>,
    /// タイプ設定・テーマが変化した(次回描画前に背景画像ビットマップを再決定する)
    pub(crate) bg_dirty: bool,
    /// 背景画像ビットマップが切り替わった(次回描画時にペイン全体を再描画する)
    pub(crate) bg_repaint: bool,
    /// ファンクションキーバー。表示可否は `function_keys_visible()`
    pub(crate) fkeys: FunctionKeys,
    /// バーの高さを決める UI フォント高(物理ピクセル。表示中でタブフォント指定あり時に計測。0 は未指定)
    pub(crate) fkey_font_h: i32,
    /// バーへ最後に反映した状態(無効化判定用。変化時のみ再描画)
    pub(crate) fkey_synced: Option<MenuFacts>,
    /// このウィンドウがキーマクロを記録中
    pub(crate) macro_recording: bool,
    /// このウィンドウがキーマクロを実行中(実行中のみ Some)
    pub(crate) macro_run: Option<crate::macrorun::MacroRun>,
    /// キーマクロ実行中のステータスバー通知
    pub(crate) macro_status: Option<String>,
    /// `run_command` の再入深さ(最外の 1 回のみキーマクロに記録する)
    pub(crate) command_depth: u32,
    /// バーに最後に反映した修飾キー(Shift・Ctrl・Alt)
    pub(crate) fkey_shown_mods: ModifiersState,
    /// ボタン押下時の修飾キー(解放時にこの組み合わせのコマンドを実行)
    pub(crate) fkey_press_mods: ModifiersState,
    /// 現在ツールチップを表示対象としているボタンと修飾キー
    pub(crate) fkey_tip_for: Option<(usize, ModifiersState)>,
    /// 背景画像の相対パス基準フォルダー(タイプ別設定の配置先)
    pub(crate) bg_dir: Option<PathBuf>,
    /// 自グループの状態(ハブから配信)
    pub(crate) group_info: crate::groups::GroupInfo,
    /// 非表示で作成する(グループの新規タブ。ハブが枠位置をコピーしてから表示する)
    pub(crate) create_hidden: bool,
    /// タブバーに表示するタブ一覧(グループ化時は自グループ、それ以外は全ウィンドウ)
    pub(crate) shown_tabs: Vec<WinInfo>,
    /// タブバー。表示可否は `tabbar_visible()`
    pub(crate) tabbar: TabBar,
    /// 現在ツールチップを表示対象としているタブバー位置
    pub(crate) tab_tip_for: Option<TabHit>,
    /// タブバーの余白を直前にクリックした時刻と位置(ダブルクリック判定)
    pub(crate) last_tab_click: Option<(Instant, PhysicalPosition<f64>)>,
    /// 右ボタン押下時のタブバー位置(解放時に同じ位置ならメニュー表示)
    pub(crate) tab_right: Option<TabHit>,
    /// 中ボタン押下時のタブバー位置(解放時に同じタブ上なら閉じる)
    pub(crate) tab_middle: Option<TabHit>,
    /// タブ上のホイール端数(タッチパッド等。1 ノッチ = 1)
    pub(crate) tab_wheel_rest: f64,
    /// ビューモード(ウィンドウ状態。別ファイルを開いても維持)
    pub(crate) view_mode: bool,
    /// 「文字コードの指定」ダイアログ
    pub(crate) choice_dialog: Box<dyn ChoiceDialog>,
    /// 外部変更通知ダイアログ
    pub(crate) update_dialog: Box<dyn UpdateDialog>,
    /// ファイルのプロパティダイアログ
    pub(crate) text_dialog: Box<dyn reppuu_platform::TextDialog>,
    /// 外部変更監視(監視方式・バックグラウンド確認・次回確認時刻)
    pub(crate) watch: crate::watch::WatchRun,
    /// 上書き禁止判定とファイルロック(排他制御)
    pub(crate) lock: crate::lock::LockState,
    /// 異常終了時の復元用データ書き出し(タイミング・バックグラウンド書出・復元済みフラグ)
    pub(crate) recovery: crate::recovery::RecoveryRun,
    /// 自動保存の間隔計測開始時刻
    pub(crate) autosave: crate::autosave::AutosaveRun,
    pub(crate) file_dialog: Box<dyn FileDialog>,
    pub(crate) file_store: Arc<dyn FileStore>,
    /// ファイル関連付け(現在ユーザーの `Software\Classes`)の窓口
    pub(crate) user_classes: Arc<dyn reppuu_platform::UserClasses>,
    /// 稼働中コンソールの SQL*Plus への送信・前面化窓口
    pub(crate) sqlplus: Arc<dyn reppuu_platform::SqlPlus>,
    /// HTML ヘルプ表示窓口
    pub(crate) help_viewer: Arc<dyn reppuu_platform::HelpViewer>,
    pub(crate) clipboard: Box<dyn Clipboard>,
    pub(crate) mouse_capture: Box<dyn MouseCapture>,
    pub(crate) editor: Editor,
    pub(crate) viewport: Viewport,
    /// 現在のペインを除く各ペインの表示位置(並びは `editor` が持つ他ペイン選択と同じ。ペイン数 - 1 個)
    pub(crate) other_viewports: Vec<Viewport>,
    /// 分割状態(分割方向・現在のペイン番号・分割バードラッグ)
    pub(crate) panes: crate::split::PaneState,
    /// アウトラインウィンドウのドッキング状態(ドッキング辺・追従配置・適用済み記憶番号)
    pub(crate) dock: crate::dock_ui::DockState,
    /// 設定値(設定ファイルから読込。起動時読込、保存時に再読込)
    pub(crate) prefs: Prefs,
    /// OS のアプリモードがダークか(「OS に従う」テーマ時に使用)
    pub(crate) system_dark: bool,
    /// タイトルバーに最後に設定したテーマ(`None` は未設定、`Some(None)` は OS に従う)
    title_theme: Option<Option<WinTheme>>,
    /// OS コンポーネント(メニュー・ツールチップ・アウトラインウィンドウ・烈風ダイアログ)の配色
    pub(crate) ui_theme: Box<dyn UiTheme>,
    /// 現在のテーマと文書描画用パレット(現在はテーマのパレットそのまま)
    pub(crate) theme: Theme,
    pub(crate) palette: Palette,
    /// 設定ファイルの配置場所(起動時に 1 回だけ決定。未決定なら None で設定不使用)
    pub(crate) config_loc: Option<reppuu_config::Location>,
    /// 現在の文書タイプ(オープン時・リネーム時に決定。一時適用は開き直しまで有効)
    pub(crate) doc_type: DocType,
    /// 現在の文書の折り返しモード(Ctrl+Alt+X/S/W による一時切替。別文書を開くと設定値に戻る)
    pub(crate) wrap_mode: config::WrapMode,
    /// タイプの既定折り返しモード(別文書を開いたときに戻る値)
    pub(crate) default_wrap: config::WrapMode,
    /// ルーラー表示有無(タイプ設定)
    pub(crate) ruler: bool,
    /// 表示記号(タイプ設定)
    pub(crate) symbols: Symbols,
    /// 本文ガイド線と偶数行背景色(タイプ設定)
    pub(crate) guides: Guides,
    /// カーソル位置縦線を最後に描画したときのキャレット桁情報(非表示時は None)
    guide_key: Option<GuideKey>,
    /// 文書全体の表示行数テーブル。現在使用中の折り返し指定(`spec()`)も保持
    pub(crate) rows: RowIndex,
    /// バックグラウンドの表示行数再計算ジョブ
    pub(crate) row_job: Option<crate::rowcount::RowJob>,
    /// 行数再計算の起床通知が送信済みで未処理か
    pub(crate) row_wake_pending: Arc<AtomicBool>,
    /// 色分けの行頭状態チェックポイント表とバックグラウンド再計算(行をまたぐ状態を持たないタイプは None)
    pub(crate) hl_state: Option<crate::hlstate::HlState>,
    /// 境界再計算の起床通知が送信済みで未処理か
    pub(crate) hl_wake_pending: Arc<AtomicBool>,
    /// 暫定状態で描画した箇所がある場合、正確に描画できるようになる検証済み位置(それまでは再描画しない)
    pub(crate) hl_provisional: Option<usize>,
    /// インデントスタイル検出の文書ごとの状態(結果・判定待ちフラグ)
    pub(crate) indent_detect: crate::indentdetect::IndentDetect,
    /// CSV の解釈設定(現在の文書だけの指定・判定結果)
    pub(crate) csv: crate::csvstate::CsvDoc,
    /// CSV レコード境界表とバックグラウンド再計算(列色分けを使わない文書は None)
    pub(crate) csv_marks: Option<crate::csvstate::CsvMarks>,
    /// 表形式表示の文書ごとの状態(列幅・見出し固定。ペインごとの状態は `panes.tables`)
    pub(crate) table: crate::tablestate::TableDoc,
    /// CSV 再計算の起床通知が送信済みで未処理か
    pub(crate) csv_wake_pending: Arc<AtomicBool>,
    /// 暫定状態で列色を描画した箇所がある場合、正確に描画できるようになる検証済み位置
    pub(crate) csv_provisional: Option<usize>,
    /// 列の桁そろえ幅決定用の範囲がそろうのを待っているか(TSV/CSV モードで未決定)
    pub(crate) align_due: bool,
    /// 行ジャンプで「折り返し単位の行番号」を選択中か(アプリ終了まで保持)
    pub(crate) jump_wrap_unit: bool,
    /// 設定のフォントサイズ(pt)。Ctrl+ホイールの拡大縮小はこれを基準倍率とする(設定には書き戻さない)
    pub(crate) base_font_pt: f32,
    /// Ctrl+ホイールの端数(タッチパッド等。1 ノッチ = 1)
    pub(crate) zoom_remainder: f64,
    /// 表示位置に反映済みの先頭上余白行数(パネル高さに合わせる。`sync_top_pad`)
    pub(crate) pad_applied: usize,
    /// これまでに表示した行の最大桁数(横スクロール範囲)
    pub(crate) max_cols: u32,
    /// 句読点ぶら下げの余白を確保するか(指定桁折り返し時の横スクロール範囲計算用。`reset_rows`)
    pub(crate) hang_margin: bool,
    /// 行番号の桁数(読込中は見込み値で決め、途中で縮小しない)
    pub(crate) digits: usize,
    loader: Option<LoadHandle>,
    /// 読込中に保留しているキャレット・表示位置の復元(開き直し・履歴・起動引数)。
    /// 対象行を読み終えた時点で適用する。ユーザーがキャレット移動・スクロールした場合は破棄する
    restore: Option<PendingRestore>,
    /// 自動判定で開いた場合の履歴上の前回文字コードとキャレット復元先
    /// (判定結果と異なる場合に確認する)
    enc_check: Option<(CharCode, Option<RestoreTarget>)>,
    /// メニューへ最後に反映した履歴リビジョン(`HistoryStore::rev`)
    pub(crate) menu_recent_rev: Option<u64>,
    /// 現在いずれかのウィンドウで開いているファイルパス一覧(自身を含む。ハブが配信。最近使ったファイルの印用)
    pub(crate) open_paths: Vec<String>,
    /// ダイアログ表示中のみ保持する他ウィンドウで開いているファイルパス(ハブから渡される。名前を付けて保存の確認用)
    pub(crate) other_paths: Vec<PathBuf>,
    /// 開いている全ウィンドウ情報(開いた順、自身を含む。ハブが配信。ウィンドウ一覧用)
    pub(crate) windows: Vec<WinInfo>,
    /// `windows` が更新され、メニューバーのウィンドウ一覧への反映が未完了
    window_menu_dirty: bool,
    /// 「常に手前に表示」状態(このウィンドウのみ。非永続)
    pub(crate) topmost: bool,
    /// ドロップされたパス(winit が 1 件ずつ別イベントで送るためキューに溜め、イベント処理後に一括処理する)
    pub(crate) dropped: Vec<PathBuf>,
    initial_path: Option<PathBuf>,
    /// 起動引数ファイルを開く際の文字コード指定(未指定は自動判定)
    initial_mode: OpenMode,
    /// 起動引数 `-X`・`-Y` から生成したキャレット復元先
    initial_caret: Option<RestoreTarget>,
    /// 起動引数 `-VX`・`-VY`: 最初のファイル読込完了後に適用する左端桁・上端行
    initial_scroll: Option<ScrollOrigin>,
    /// 起動引数 `-TYPE` の拡張子(最初のファイルに一時適用するタイプ)
    initial_type_ext: Option<String>,
    /// 起動引数 `-SX`・`-SY`・`-WX`・`-WY`(または 2 回目起動での指定)によるウィンドウ外側矩形
    /// (ウィンドウ作成時に 1 回のみ適用)
    pub(crate) launch_geometry: Option<WindowGeometry>,
    /// 外側の大きさ・位置を明示指定して生成したウィンドウ(大きさ・位置を記憶しない)
    pub(crate) geometry_fixed: bool,
    /// ファイルオープン中のみ一時適用するタイプ識別名(起動引数 `-TYPE`)
    pub(crate) open_type: Option<String>,
    /// 起動引数 `-R`(ビューモード起動)
    initial_view: bool,
    pub(crate) modifiers: ModifiersState,
    pub(crate) mouse: PhysicalPosition<f64>,
    /// マウスポインターがウィンドウ内にあるか(`mouse` が最新位置か)
    pub(crate) cursor_in_window: bool,
    pub(crate) bar_drag: Option<BarDrag>,
    /// 本文ドラッグ(選択)状態
    pub(crate) text_drag: Option<TextDrag>,
    /// カーソル追加ドラッグ開始時のカーソル一覧。`TextDrag::cursor` がある場合のみ使用
    pub(crate) cursor_drag_base: Option<CursorSnapshot>,
    /// 本文上で右ボタンを押下中(解放時にコンテキストメニューを表示)
    pub(crate) right_in_text: bool,
    /// 直前のクリック時刻と位置(ダブルクリック判定)
    pub(crate) last_click: Option<(Instant, PhysicalPosition<f64>)>,
    /// 本文での連続クリック回数(ダブル = 2、トリプル = 3、クアドラプル = 4)
    pub(crate) click_count: u8,
    /// ウィンドウアクティブ化のための本文押下を無視中(続く解放イベントも無視する)
    pub(crate) ignored_press: bool,
    /// キャレットを可視範囲に収める際、端を超えたときにスクロールする行数(上下キー処理中のみ設定値。通常は 1)
    pub(crate) scroll_chunk: usize,
    /// OS のドラッグ&ドロップ機構(ドロップターゲットとテキストドラッグ開始)
    pub(crate) drag_drop: Box<dyn reppuu_platform::DragDrop>,
    /// テキストのドロップ受け入れ可否を OS 側へ通知したキャッシュ値
    pub(crate) drop_accepting: Option<bool>,
    /// 選択範囲内を押下し、ドラッグ開始距離をまだ移動していない状態
    pub(crate) dnd_press: Option<crate::dnd::DndPress>,
    /// ウィンドウ内で実行中のドラッグ&ドロップ状態
    pub(crate) dnd: Option<crate::dnd::DndState>,
    /// ドロップ位置(挿入線を描画)と端での自動スクロール次回時刻
    pub(crate) drop_pos: Option<usize>,
    pub(crate) drop_scroll_next: Option<Instant>,
    /// 再変換へ渡した文字列に関する情報(元選択範囲と本文世代・文字列・本文開始位置)
    pub(crate) reconvert_key: Option<(usize, usize, u64)>,
    pub(crate) reconvert_text: String,
    pub(crate) reconvert_base: usize,
    /// 単語補完の候補ポップアップ(表示中のみ Some)
    pub(crate) completion: Option<crate::complete_ui::CompletionState>,
    /// オートスクロール状態(中ボタンで開始。動作中のみタイマー起床)
    pub(crate) auto_scroll: Option<crate::edit::AutoScroll>,
    /// ステータスバーの文字コード欄・挿入/上書き欄への直前クリック時刻と位置(ダブルクリック判定)
    pub(crate) last_status_click: Option<(Instant, PhysicalPosition<f64>)>,
    /// ステータスバーの選択文字数・バイト数集計(大きい選択はバックグラウンド集計)
    pub(crate) selcount: crate::selcount::SelCount,
    /// ステータスバーの選択カウント方式のウィンドウ単位オーバーライド(None は設定値。設定変更時にリセット)
    pub(crate) selection_bytes_override: Option<bool>,
    /// キーワードヘルプ状態(説明ポップアップ・検索順・右クリックメニュー用スナップショット)
    pub(crate) keyhelp: crate::keyhelp_ui::KeyHelp,
    /// キーワードヘルプ辞書(全ウィンドウ共有)
    pub(crate) dict_store: crate::keyhelp_ui::SharedDictStore,
    /// ウィンドウタイトルへ最後に設定した文字列(変化なし時はスキップ)
    pub(crate) last_title: std::cell::RefCell<String>,
    /// ウィンドウアイコンの適用元(未適用時は None)
    pub(crate) window_icon_applied: std::cell::RefCell<Option<icon::WindowIcon>>,
    /// 無題文書の通し番号(タイトル書式 `$n` 用。0 は未採番)
    pub(crate) untitled_no: std::cell::Cell<u32>,
    /// タイトル書式がキャレット・選択を参照する場合の前回生成キー
    pub(crate) title_caret_key: Option<(reppuu_core::Selection, u64)>,
    /// ホイールスクロール端数(タッチパッド等)
    pub(crate) wheel_remainder: (f64, f64),
    /// ホイール割り当てコマンド用の軸別(横・縦)ノッチ端数(下・右が正)
    pub(crate) wheel_notch_rest: (f64, f64),
    /// 本文上で右ボタンを押下した際のキーストローク(解放時に割り当て検索。本文外は None)
    pub(crate) right_stroke: Option<crate::keyname::KeyStroke>,
    /// 押下中のマウス中・サイドボタン(ホイール組み合わせ判定用)
    pub(crate) held_buttons: crate::wheelkeys::HeldButtons,
    /// スムーススクロールの残量(行, 桁)と次フレーム時刻
    pub(crate) smooth_rest: (i64, i64),
    pub(crate) smooth_next: Option<Instant>,
    /// IME 変換中文字列
    pub(crate) preedit: Option<Preedit>,
    /// IME 候補ウィンドウ位置として最後に通知した矩形
    pub(crate) last_ime_rect: Option<Rect>,
    /// キャレット点滅状態(表示側フラグ・次回切替時刻・間隔。非点滅設定時は None)
    pub(crate) caret_visible: bool,
    pub(crate) next_blink: Option<Instant>,
    pub(crate) blink_interval: Option<Duration>,
    pub(crate) focused: bool,
    /// 蓄積中の未描画領域(読込進捗等)
    pending: Vec<Rect>,
    /// Grep 結果の再描画が時間予算内に終わらず `pending` に残っている状態(次回へ継続)
    paint_backlog: bool,
    last_paint: Instant,
    /// 同一エラーの連続出力を抑止するための直前エラー文字列
    last_error: Option<String>,
    /// 保留中のエラー・確認通知(ウィンドウ表示後、イベント処理を抜けてから表示)
    pub(crate) notices: DeferredQueue<Notice>,
    /// 実行中の保存ジョブ(バックグラウンドスレッド)
    pub(crate) saver: Option<SaveJob>,
    /// 保存通知が送信済みで未処理か
    pub(crate) save_wake_pending: Arc<AtomicBool>,
    /// クローズ確定フラグ(確認済み)。イベント処理後にハブが破棄する
    pub(crate) exit_requested: bool,
    /// ウィンドウサイズやアウトラインウィンドウ位置・サイズを記憶・履歴保存するか(`Common::remember_geometry`)
    pub(crate) remember_geometry: bool,
    /// 烈風の整列操作に伴うサイズ変更を記憶しないためのガード
    pub(crate) arrange_guard: ArrangeGuard,
    /// 現在の検索設定(アプリ終了まで保持)
    pub(crate) search: SearchState,
    /// 検索パネル(表示中のみ Some)
    pub(crate) panel: Option<Panel>,
    /// 入力フォーカスがパネル側にあるか(false は本文)
    pub(crate) panel_focus: bool,
    /// パネル入力欄で IME 変換中か
    pub(crate) panel_composing: bool,
    /// パネル上でマウスボタン押下中(解放までパネルへ転送)
    pub(crate) panel_drag: bool,
    /// IME 許可状態(パネル入力欄が IME を使用するかで切替)
    pub(crate) ime_allowed: bool,
    /// ステータスバー左側の通知(次のキー・クリックで消去)
    pub(crate) status_notice: Option<String>,
    /// 検索マーク用照合器(None なら強調しない)
    pub(crate) marks: Option<Arc<Matcher>>,
    /// 表示中パネルの種類(パネル表示時のみ有効)
    pub(crate) panel_kind: PanelKind,
    /// 置換パネルの状態(アプリ終了まで保持)
    pub(crate) replace: ReplaceState,
    /// 行ジャンプの前回入力値
    pub(crate) jump_text: String,
    /// 実行中のバックグラウンド検索・すべて置換(同時 1 つ)
    pub(crate) bg: Option<BgJob>,
    /// 本文変更ごとにインクリメントする世代番号(古いバックグラウンド結果の破棄判定用)
    pub(crate) generation: u64,
    /// 強調中の対括弧(キャレット隣接括弧とその対)と計算時の状態
    pub(crate) brackets: crate::bracket::BracketState,
    /// ステータスバー左側に出すバックグラウンド処理進捗(「検索中」「置換中 N 件」等)
    pub(crate) bg_status: Option<String>,
    /// 進捗の次回更新時刻
    pub(crate) bg_tick: Option<Instant>,
    /// 差分計算ジョブ(検索・置換とは別枠)、そのステータスバー表示文、次回更新時刻
    pub(crate) diff_job: Option<crate::diff_ui::DiffJob>,
    pub(crate) diff_status: Option<String>,
    pub(crate) diff_tick: Option<Instant>,
    /// 表の絞り込みフラグ計算ジョブ(検索・置換とは別枠)、表示文、次回更新時刻
    pub(crate) filter_job: Option<crate::tablefilter::FilterJob>,
    pub(crate) filter_status: Option<String>,
    pub(crate) filter_tick: Option<Instant>,
    /// Undo 記録上限超過のため確認待ちのすべて置換結果
    pub(crate) pending_bulk: Option<PendingBulk>,
    /// 同じく確認待ちの大量矩形・字下げ結果(`big.rs`)
    pub(crate) pending_big: Option<crate::big::PendingBig>,
    /// 同じく確認待ちの表書き換え結果(`tablejob.rs`)
    pub(crate) pending_table: Option<crate::tablejob::PendingTable>,
    /// 文字コード指定の開き直し時に引き継ぐブックマーク(読込完了時に適用)
    pub(crate) carried_bookmarks: Option<Bookmarks>,
    /// 検索・置換パネルを開いてから検索開始位置が未記録か(初回ボタン押下で記録)
    pub(crate) search_start_pending: bool,
    /// インクリメンタルサーチ状態(開始〜終了中のみ Some)
    pub(crate) isearch: Option<ISearch>,
    /// Grep 結果ウィンドウのタイトル名(「【Grep】条件」)。別ファイル・新規文書に切り替わるまで保持
    /// (アウトプットウィンドウも「【アウトプット】」を保持)
    pub(crate) result_title: Option<String>,
    /// アウトプットウィンドウか(`result_title` を持つうち外部コマンド出力用のもの。文書切替で通常ウィンドウへ戻る)
    pub(crate) output_window: bool,
    /// 外部コマンド実行中で Esc 中止が可能なウィンドウか(起動元ウィンドウとアウトプットウィンドウ)
    pub(crate) exec_running: bool,
    /// ステータスバー左側に出す外部コマンド実行中通知
    pub(crate) exec_status: Option<String>,
    /// バックグラウンドのタグ処理(ダイレクトタグジャンプ探索・オープン前の行位置取得。`bg` とは別枠)
    pub(crate) tag_job: Option<crate::tagfile_ui::TagJob>,
    /// ステータスバー左側に出すタグ探索中通知
    pub(crate) tag_status: Option<String>,
    /// ステータスバー左側に出すタグファイル作成中通知(開始元ウィンドウのみ)
    pub(crate) tag_make_status: Option<String>,
    /// 実行中の Grep(結果ウィンドウのみ。`bg` とは別枠)
    pub(crate) grep: Option<crate::grep_ui::GrepRun>,
    /// Grep 起床通知が送信済みで未処理か
    pub(crate) grep_wake_pending: Arc<AtomicBool>,
    /// ステータスバー左側に出す Grep 進捗(「Grep 中: N 個のファイル、M 件」)
    pub(crate) grep_status: Option<String>,
    /// 結果ウィンドウが追記時に記録した `■`・`◎` 行(タグジャンプで遡るため)
    pub(crate) result_marks: Option<crate::tagjump_ui::ResultMarks>,
    /// Grep パネルの「検索」押下後、検索場所をバックグラウンド検証中の状態
    pub(crate) grep_check: Option<crate::grep_panel::GrepCheck>,
    /// アウトライン解析状態と実行中ジョブ(検索・置換とは別枠)
    pub(crate) outline: OutlineStatus,
    pub(crate) outline_job: Option<OutlineJob>,
    /// アウトラインウィンドウと現在の表示内容。ブックマーク一覧の表示行対応表(一覧行 → 論理行)
    pub(crate) outline_win: Box<dyn OutlineWindow>,
    pub(crate) outline_view: OutlineView,
    /// ファイルツリー状態(ツリー項目表・生成条件・バックグラウンド読込結果受信)
    pub(crate) file_tree: crate::filetree_ui::FileTreeState,
    pub(crate) bookmark_rows: Option<Arc<Vec<usize>>>,
    /// 見出しツリーを名前順で表示中のマッピング(表示インデックス → 元の見出し番号)。出現順なら None
    pub(crate) outline_order: Option<Vec<usize>>,
}

/// 使用テーマのパレット(設定ファイルの上書き適用済み)。`system_dark` は OS のアプリモードがダークか
fn palette_of(prefs: &Prefs, system_dark: bool) -> Palette {
    match prefs.theme.resolve(system_dark) {
        Theme::Light => prefs.palette_light.clone(),
        Theme::Dark => prefs.palette_dark.clone(),
    }
}

/// カーソル位置縦線の桁計算キー(キャレット位置・フリーカーソル桁・境界向き・矩形キャレット桁・横スクロール)
type GuideKey = (usize, Option<u32>, bool, Option<u32>, u32);

/// 行番号桁数の更新方法: 現在値 `current`、要求値 `wanted`。`grow_only` が真なら増加方向のみ変更し縮小しない
pub(crate) fn next_digits(current: usize, wanted: usize, grow_only: bool) -> usize {
    if grow_only {
        wanted.max(current)
    } else {
        wanted
    }
}

/// 上書き保存をスキップできるか: 設定が「無変更なら保存しない」かつ上書き保存対象(パスあり・非ビューモード)で変更がない
fn save_is_skippable(save_unmodified: bool, overwrites: bool, changed: bool) -> bool {
    !save_unmodified && overwrites && !changed
}

/// 閉じる前に保存確認が必要か: 変更あり、または無題の Grep 結果ウィンドウで確認設定がオン
fn close_confirm_needed(changed: bool, unnamed_result: bool, confirm_result: bool) -> bool {
    changed || (unnamed_result && confirm_result)
}

/// 空ウィンドウか(`Win::is_empty_window` の判定)。無題・未変更・文字コード変更フラグなし・非読込中・非保存中・非 Grep 結果ウィンドウ
fn is_empty_state(doc: &Document, loader_idle: bool, not_saving: bool, is_result: bool) -> bool {
    doc.path.is_none()
        && !doc.modified
        && !doc.charset_changed
        && !doc.is_loading()
        && loader_idle
        && not_saving
        && !is_result
}

/// 上余白行数が `old` から `new` に変化した際の先頭行(上余白を含む数え方)。
/// 本文の可視位置は維持し、余白位置を見ていた場合は 0 未満にしない
pub(crate) fn shifted_top(top: usize, old: usize, new: usize) -> usize {
    top.saturating_add(new).saturating_sub(old)
}

/// 設定フォント変更時の適用方針
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FontPlan {
    /// フォントは変更しない(桁計算のみ必要なら再構築)
    Keep,
    /// `size_pt` で変更する。`new_base` があれば拡大縮小の基準サイズをそれに更新する
    Apply { size_pt: f32, new_base: Option<f32> },
}

/// 設定フォントの変更から適用方針を決定する。`old_pt`・`new_pt` は設定サイズ、`families_changed` は
/// フォント名候補の変更有無、`current_pt` は現在サイズ(拡大縮小中は設定と異なる)。
/// サイズ変更時: 新サイズへ変更し基準を更新(拡大縮小リセット)。
/// 名前のみ変更時: 現在サイズを維持して名前のみ変更(拡大縮小と基準を維持)
pub(crate) fn plan_font(
    old_pt: f32,
    new_pt: f32,
    families_changed: bool,
    current_pt: f32,
) -> FontPlan {
    if old_pt != new_pt {
        FontPlan::Apply {
            size_pt: new_pt,
            new_base: Some(new_pt),
        }
    } else if families_changed {
        FontPlan::Apply {
            size_pt: current_pt,
            new_base: None,
        }
    } else {
        FontPlan::Keep
    }
}

/// 具象実装を選択して描画層を生成する(`app` が platform-win に直接依存するのはここだけ)
fn create_gfx(
    window: &Window,
    prefs: &Prefs,
    view: &config::TypeView,
    tab_width: u32,
) -> Result<Gfx, String> {
    let hwnd = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => return Err("HWND を取得できない".into()),
    };
    let inner = window.inner_size();
    let size = PhysicalSize {
        width: inner.width,
        height: inner.height,
    };
    let scale = window.scale_factor();
    let font = config::font_spec_for(prefs, Some(view));
    let measurer = reppuu_platform_win::create_measurer().map_err(|e| e.to_string())?;
    let metrics = measurer.metrics(&font, scale).map_err(|e| e.to_string())?;
    // あいまい幅の文字幅(桁数)はフォント決定時に一度だけ計測する(設定で固定も可)
    let columns = prefs.columns(tab_width, &*measurer, &font);
    let renderer = reppuu_platform_win::create_renderer(NativeWindow(hwnd), size, scale, &font)
        .map_err(|e| e.to_string())?;
    Ok(Gfx {
        renderer,
        measurer,
        font,
        columns,
        metrics,
        size,
        scale,
        spacing: (0, 0),
    })
}

pub(crate) fn native(window: &Window) -> NativeWindow {
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => NativeWindow(h.hwnd.get()),
        _ => NativeWindow(0),
    }
}

/// 新規ウィンドウ作成の元となるプロセス共通データ(起動時に決定。設定変更時はハブが更新する)
pub(crate) struct Common {
    proxy: EventLoopProxy<UserEvent>,
    /// 設定ファイルの値と、そこから生成した値
    pub(crate) settings_values: reppuu_config::Settings,
    pub(crate) prefs: Prefs,
    /// 設定ファイルの配置場所(起動時に未決定なら None で設定不使用)
    config_loc: Option<reppuu_config::Location>,
    /// タイプ別設定(`types.toml`)の配置フォルダー(背景画像の相対パス基準)
    pub(crate) types_dir: Option<PathBuf>,
    /// 履歴(全ウィンドウ共有)
    history: SharedHistory,
    /// 正規表現ライブラリ(外部 DLL)の状態(全ウィンドウ共有)
    pub(crate) regex_lib: crate::extlib::SharedRegexLibrary,
    /// MIGEMO の状態(全ウィンドウ共有)
    pub(crate) migemo: crate::extlib::SharedMigemo,
    /// ウィンドウサイズやアウトラインウィンドウ位置・サイズを記憶・履歴保存するか(履歴不使用時は false)
    pub(crate) remember_geometry: bool,
    /// 起動引数 `-GREPMODE`: 最初のウィンドウ生成後に Grep を開始する要求
    /// (開始後は None。解析失敗時はそのエラー)
    pub(crate) grep_start:
        Option<Result<crate::grep_ui::GrepRequest, crate::grep_ui::RequestError>>,
    /// `grep_start` の結果を最初のウィンドウに出力するか
    pub(crate) grep_in_first_window: bool,
    /// 起動引数 `-DEBUGMODE`: 最初のウィンドウを空のアウトプットウィンドウにする
    pub(crate) debug_mode: bool,
    pub(crate) file_store: Arc<dyn FileStore>,
    /// 外部プログラムを起動して出力を受け取る窓口(外部コマンド実行)
    pub(crate) process_runner: Arc<dyn reppuu_platform::ProcessRunner>,
    /// キーワードヘルプ辞書(パスごとに 1 つ共有。バックグラウンド読込)
    pub(crate) keyword_dicts: crate::keyhelp_ui::SharedDictStore,
    /// 稼働中コンソールの SQL*Plus への送信・前面化窓口
    pub(crate) sqlplus: Arc<dyn reppuu_platform::SqlPlus>,
    /// HTML ヘルプ表示窓口(終了前に開いたヘルプウィンドウを閉じる)
    pub(crate) help_viewer: Arc<dyn reppuu_platform::HelpViewer>,
    /// ファイル関連付け(現在ユーザーの `Software\Classes`)の窓口
    pub(crate) user_classes: Arc<dyn reppuu_platform::UserClasses>,
    /// 復元用データの保存先(設定の配置場所不使用時は None で、書き出しも起動時確認も行わない)
    pub(crate) recovery_dir: Option<PathBuf>,
    /// このプロセスの識別情報(復元用データの所有者)
    pub(crate) proc_self: reppuu_core::ProcessId,
}

/// 起動時の最初のウィンドウにのみ効くオプション(起動引数のファイル・位置とサイズ)。最初のウィンドウ生成時に渡す
pub(crate) struct FirstOpts {
    /// 起動時通知(設定ファイルの読込エラー等)
    notices: DeferredQueue<Notice>,
    initial_path: Option<PathBuf>,
    /// 起動引数の 2 つ目以降のファイル(最初のウィンドウ生成後、ハブがそれぞれ新規ウィンドウで開く)
    initial_rest: Vec<PathBuf>,
    /// 同時オープン上限超過により開かないファイル数(最初のウィンドウのステータスバーへ通知)
    initial_dropped: usize,
    /// 無効な `-PROF` 値の通知(最初のウィンドウのステータスバーに表示)
    profile_notice: Option<String>,
    initial_mode: OpenMode,
    initial_caret: Option<RestoreTarget>,
    /// 起動引数 `-VX`・`-VY`: 1 つ目のファイル読込完了後に適用する画面左端桁・上端行
    initial_scroll: Option<ScrollOrigin>,
    /// 起動引数 `-TYPE`・`-SX`・`-SY`・`-WX`・`-WY`: 一時適用タイプ、および最初のウィンドウの外側矩形
    /// (グループ指定は最初のウィンドウには効かない)
    initial_startup: Startup,
    initial_view: bool,
}

/// 起動引数ファイル(1 つ目と 2 つ目以降)を同時オープン上限 `max` までに切り詰める。
/// 戻り値は(最初のウィンドウで開く 1 件目, 新規ウィンドウで開く残り(指定順), 破棄件数)
fn split_initial_paths(
    first: Option<PathBuf>,
    more: Vec<PathBuf>,
    max: usize,
) -> (Option<PathBuf>, Vec<PathBuf>, usize) {
    let mut paths: Vec<PathBuf> = first.into_iter().chain(more).collect();
    let dropped = limit_open_count(&mut paths, max);
    let mut paths = paths.into_iter();
    (paths.next(), paths.collect(), dropped)
}

impl FirstOpts {
    /// 2 つ目以降のファイルのオープン要求を取り出す(`-R`・`--encoding`・`-TYPE` は全件適用、`-X`・`-Y`・`-VX`・`-VY` は
    /// 1 件目のみのため対象外)。パスは絶対パス化する
    pub(crate) fn take_rest(&mut self) -> Vec<OpenRequest> {
        std::mem::take(&mut self.initial_rest)
            .into_iter()
            .map(|path| OpenRequest {
                path: std::path::absolute(&path).unwrap_or(path),
                mode: self.initial_mode,
                explicit: self.initial_mode != OpenMode::Auto,
                view: self.initial_view.then_some(true),
                caret: None,
                scroll: None,
                type_ext: self.initial_startup.type_ext.clone(),
            })
            .collect()
    }
}

impl Common {
    /// メニュー・ダイアログに表示する最近使ったファイル(新しい順、設定件数まで。お気に入りは除外)
    pub(crate) fn recent_files(&self) -> Vec<reppuu_config::FileRecord> {
        recent::recent_files_of(&self.history, self.prefs.history_max_files)
    }

    /// メニュー・ダイアログに表示する最近使ったフォルダー(新しい順、設定件数まで。お気に入りは除外)
    pub(crate) fn recent_folders(&self) -> Vec<String> {
        recent::recent_folders_of(&self.history, self.prefs.history_max_folders)
    }

    /// お気に入り(履歴の全体から)
    pub(crate) fn favorites(&self) -> reppuu_config::Favorites {
        recent::merged_history_of(&self.history).favorites
    }

    /// ファイル名の簡易表示の設定(今の設定から)
    pub(crate) fn name_style(&self) -> NameStyle {
        NameStyle::new(&self.prefs, self.config_loc.as_ref())
    }

    /// 存在しなかったファイル(`file`)・フォルダー(`folder`)を履歴から削除し、履歴ファイルへ即時書き込む
    /// (ウィンドウを持たないハブ側で使用)
    pub(crate) fn forget_recent(&self, file: Option<&str>, folder: Option<&str>) {
        recent::forget_recent_in(
            &self.history,
            self.config_loc.as_ref(),
            &*self.file_store,
            file,
            folder,
        );
    }

    /// 前回記憶した Grep パネル設定(履歴ファイル読込値。なければ None)
    pub(crate) fn remembered_grep(&self) -> Option<reppuu_config::GrepSettings> {
        self.history.borrow().read.grep.settings.clone()
    }

    /// 前回記憶したファイル比較設定(履歴ファイル読込値。なければ None)
    pub(crate) fn remembered_diff(&self) -> Option<reppuu_config::DiffSettings> {
        self.history.borrow().read.diff.clone()
    }

    /// 起動引数と設定ファイル・履歴ファイルから、プロセス共通データと最初のウィンドウ専用オプションを生成する。
    /// `place` は起動時に 1 回だけ決定した設定配置場所(プロファイル適用済み)および無効だった `-PROF` 値
    pub(crate) fn from_args(
        proxy: EventLoopProxy<UserEvent>,
        args: Args,
        place: crate::profile::Placement,
    ) -> (Self, FirstOpts) {
        let settings = reppuu_platform_win::create_system_settings();
        // 設定ファイルを読み込む(配置場所は起動エントリポイント `profile::resolve_placement` でプロファイルを含めて
        // 1 回だけ決定済み: ポータブル・`%APPDATA%`。ここでは再決定しない)。
        // 読込エラーがあればウィンドウ表示後に 1 回だけ通知する(未知のキーは通知しない)
        let ignored_profile = place.ignored;
        let config_loc = place.location;
        let loaded = config_loc
            .as_ref()
            .map(reppuu_config::load_settings)
            .unwrap_or_default();
        // キー割り当てファイルを読み込み、最初のウィンドウ・メニュー生成前に現在の表へ設定する(配置場所なし時は既定表)
        if let Some(loc) = &config_loc {
            crate::keytable::set_current(crate::keytable::key_tables_at(loc));
            crate::custommenu::set_current(crate::custommenu::menus_at(loc));
            crate::mainmenu::set_current(crate::mainmenu::menu_at(loc));
            crate::toolbarset::set_current(crate::toolbarset::toolbar_at(loc));
        }
        let types_loc = config_loc.clone();
        let types_loaded = types_loc
            .as_ref()
            .map(reppuu_config::load_types)
            .unwrap_or_default();
        let prefs = Prefs::with_types(&loaded.settings, Arc::new(types_loaded.table()));
        reppuu_platform_win::set_classic_dialog(!prefs.vista_dialog);
        // UI 言語と言語ファイル文言は起動時に 1 回だけ決定する(「OS に従う」なら OS の UI 言語を使用)。
        // メニュー・メッセージ等の文字列生成前に確定する
        let language_dir = config_loc
            .as_ref()
            .map(reppuu_config::Location::language_dir);
        let language_report = reppuu_config::load_language(
            language_dir.as_deref(),
            &prefs.language,
            settings.ui_language_is_japanese(),
        )
        .apply();
        // 無効な `-PROF` 値の通知(言語確定後にメッセージ化)
        let profile_notice = ignored_profile
            .map(|value| reppuu_config::trf(reppuu_config::Id::ProfileNameIgnored, &[&value]));
        // 履歴を使用しない(設定の配置場所がない)場合はウィンドウサイズを記憶しない
        let remember_geometry = config_loc.is_some();
        let mut notices = DeferredQueue::default();
        for text in config::language_notices(&language_report) {
            notices.push(Notice::Message(text));
        }
        let problem_path = config_loc
            .as_ref()
            .map(reppuu_config::Location::settings_path);
        if let Some(path) = &problem_path
            && let Some(text) = config::settings_problem_text(path, &loaded.problems)
        {
            notices.push(Notice::Message(text));
        }
        let types_path = config_loc.as_ref().map(reppuu_config::Location::types_path);
        if let Some(path) = &types_path
            && let Some(text) = config::settings_problem_text(path, &types_loaded.problems)
        {
            notices.push(Notice::Message(text));
        }
        let history_read = config_loc
            .as_ref()
            .map(reppuu_config::load_history)
            .unwrap_or_default();
        let history = Rc::new(RefCell::new(HistoryStore {
            read: history_read,
            ..HistoryStore::default()
        }));
        let file_store = reppuu_platform_win::create_file_store();
        // ファイル関連付け窓口
        let user_classes: Arc<dyn reppuu_platform::UserClasses> =
            reppuu_platform_win::create_user_classes();
        // 復元用データの保存先(設定の配置場所不使用時は None)
        let recovery_dir = config_loc
            .as_ref()
            .and_then(|loc| loc.recovery_dir(reppuu_platform_win::data_roots().local.as_deref()));
        let pid = std::process::id();
        let proc_self = reppuu_core::ProcessId {
            pid,
            start: file_store.process_start(pid).unwrap_or(0),
        };
        // 起動引数 Grep の照合器で使用する改行判定モード
        let startup_eol_mode = prefs.eol_mode();
        // 起動引数 `-GREPMODE`・`-GREPDLG`
        let grep_startup = args.grep_startup();
        let launch_grep_args = args.grep_launch.to_grep_args();
        let initial_scroll = args.scroll_origin();
        if grep_startup == GrepStartup::Panel {
            notices.push(Notice::GrepPanel(Box::new(launch_grep_args.clone())));
        }
        let grep_starts = grep_startup == GrepStartup::Start;
        // 起動引数 `-DEBUGMODE`(Grep 開始時および `-NOWIN` 起動時は無効)
        let debug_mode = args.debug_mode && !grep_starts && !args.no_window;
        // 外部 DLL(正規表現ライブラリ)読込窓口(EXE フォルダー取得不可時は空パスで DLL 未検出扱い)
        let external_libs: Arc<dyn reppuu_platform::ExternalLibraries> =
            reppuu_platform_win::create_external_libraries();
        // 外部プログラム起動窓口
        let process_runner: Arc<dyn reppuu_platform::ProcessRunner> =
            reppuu_platform_win::create_process_runner();
        // SQL*Plus・HTML ヘルプ窓口
        let sqlplus: Arc<dyn reppuu_platform::SqlPlus> = reppuu_platform_win::create_sqlplus();
        let help_viewer: Arc<dyn reppuu_platform::HelpViewer> =
            reppuu_platform_win::create_help_viewer();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        // 差し替え画像の探索フォルダーを決定する(実際の読み込みは初回使用時)
        iconfiles::init(
            config_loc.as_ref().map(reppuu_config::Location::dir),
            &exe_dir,
        );
        let migemo = crate::extlib::MigemoState::shared(
            external_libs.clone(),
            exe_dir.clone(),
            &prefs.migemo_dll,
            &prefs.migemo_dict,
        );
        let regex_lib =
            crate::extlib::RegexLibraryState::shared(external_libs, exe_dir, &prefs.regex_library);
        let common = Self {
            proxy,
            settings_values: loaded.settings.clone(),
            prefs,
            config_loc,
            types_dir: types_loc.as_ref().map(|loc| loc.dir().to_path_buf()),
            history,
            regex_lib: regex_lib.clone(),
            migemo,
            remember_geometry,
            grep_start: {
                let from = grep_starts.then_some(&launch_grep_args);
                from.map(|grep| {
                    let library = crate::extlib::regex_library_if(&regex_lib, grep.options.regex);
                    crate::grep_ui::request_from_args_with(
                        grep,
                        std::env::current_dir().ok().as_deref(),
                        startup_eol_mode,
                        library.as_ref(),
                    )
                })
            },
            grep_in_first_window: grep_starts,
            debug_mode,
            file_store,
            process_runner,
            sqlplus,
            help_viewer,
            keyword_dicts: Arc::default(),
            user_classes,
            recovery_dir,
            proc_self,
        };
        // 開くファイル: 指定順に同時オープン上限まで。1 件目は最初のウィンドウ、残りは新規ウィンドウ
        // (起動引数 `-GREPMODE` で Grep を開始する場合はファイルを開かない)
        let (initial_path, initial_rest, initial_dropped) = if grep_starts || debug_mode {
            (None, Vec::new(), 0)
        } else {
            split_initial_paths(args.path, args.more_paths, common.prefs.drop_max)
        };
        let first = FirstOpts {
            notices,
            initial_path,
            initial_rest,
            initial_dropped,
            profile_notice,
            initial_mode: args.encoding.map_or(OpenMode::Auto, OpenMode::Code),
            initial_caret: recent::start_target(args.start_col, args.start_line),
            initial_scroll,
            initial_startup: args.startup,
            initial_view: args.view,
        };
        (common, first)
    }
}

impl Win {
    /// 1 ウィンドウ分の状態を生成する(OS ウィンドウ作成は `create_window`)。
    /// `first` は起動時の最初のウィンドウにのみ渡す
    pub(crate) fn new(key: WinKey, common: &Common, first: Option<FirstOpts>) -> Self {
        let settings = reppuu_platform_win::create_system_settings();
        let FirstOpts {
            notices,
            initial_path,
            initial_mode,
            initial_caret,
            initial_scroll,
            initial_startup,
            initial_view,
            initial_rest: _,
            initial_dropped,
            profile_notice,
        } = first.unwrap_or_else(|| FirstOpts {
            notices: DeferredQueue::default(),
            initial_path: None,
            initial_rest: Vec::new(),
            initial_dropped: 0,
            profile_notice: None,
            initial_mode: OpenMode::Auto,
            initial_caret: None,
            initial_scroll: None,
            initial_startup: Startup::default(),
            initial_view: false,
        });
        let prefs = common.prefs.clone();
        let config_loc = common.config_loc.clone();
        let clipboard: Box<dyn Clipboard> = reppuu_platform_win::create_clipboard();
        let blink_interval = settings
            .caret_blink_ms()
            .map(|ms| Duration::from_millis(u64::from(ms)));
        let search = SearchState::default();
        let system_dark = settings.prefers_dark().unwrap_or(false);
        // 初期タイプは「基本」。起動引数 `-TYPE` の拡張子に該当タイプがあれば一時適用
        // (ファイルを開く場合はオープン経路側でタイプを適用)
        let first_type = initial_startup
            .type_ext
            .as_deref()
            .map_or_else(DocType::default, |ext| {
                crate::filetype::temp_type_for_ext(&prefs.types, ext)
            });
        let first_index = prefs
            .types
            .index_of_id(&first_type.id)
            .unwrap_or_else(|| prefs.types.default_index());
        let app = Self {
            system_dark,
            title_theme: None,
            ui_theme: reppuu_platform_win::create_ui_theme(),
            theme: prefs.theme.resolve(system_dark),
            palette: palette_of(&prefs, system_dark),
            gfx: None,
            window: None,
            key,
            proxy: common.proxy.clone(),
            requests: Vec::new(),
            history: common.history.clone(),
            regex_lib: common.regex_lib.clone(),
            migemo: common.migemo.clone(),
            main_ops: reppuu_platform_win::create_main_window_ops(),
            wake_pending: Arc::new(AtomicBool::new(false)),
            settings,
            message_box: reppuu_platform_win::create_message_box(),
            popup_menu: reppuu_platform_win::create_popup_menu(),
            menu_host: reppuu_platform_win::create_menu_host(),
            menu_commands: Vec::new(),
            menu_rules: Vec::new(),
            menu_generation: Rc::default(),
            menu_synced: None,
            drag_file_synced: None,
            settings_values: common.settings_values.clone(),
            dlg_settings: reppuu_platform_win::create_settings_dialog(),
            dlg_list: reppuu_platform_win::create_list_dialog(),
            dlg_name: reppuu_platform_win::create_name_dialog(),
            dlg_ctrl: reppuu_platform_win::create_control_code_dialog(),
            dlg_pick: reppuu_platform_win::create_pick_list_dialog(),
            dlg_diff: reppuu_platform_win::create_diff_dialog(),
            dlg_exec: reppuu_platform_win::create_exec_dialog(),
            dlg_tag_list: reppuu_platform_win::create_tag_list_dialog(),
            dlg_tag_make: reppuu_platform_win::create_tag_make_dialog(),
            dlg_table_filter: reppuu_platform_win::create_table_filter_dialog(),
            dlg_file_tree: reppuu_platform_win::create_file_tree_dialog(),
            dlg_compare: reppuu_platform_win::create_compare_dialog(),
            date_time: reppuu_platform_win::create_date_time(),
            dlg_font: reppuu_platform_win::create_font_dialog(),
            dlg_history: reppuu_platform_win::create_history_dialog(),
            toolbar: Toolbar::new(&toolbar_ui::toolbar_items(None)),
            search_box: crate::search_box::SearchBox::default(),
            toolbar_commands: toolbar_ui::toolbar_commands(),
            toolbar_synced: None,
            toolbar_built: None,
            tooltip: reppuu_platform_win::create_tooltip(),
            tooltip_for: None,
            mm: crate::minimap_ui::MinimapState::default(),
            bg_bitmap: None,
            bg_key: None,
            bg_dirty: true,
            bg_repaint: false,
            fkeys: FunctionKeys::new(),
            fkey_font_h: 0,
            fkey_synced: None,
            macro_recording: false,
            macro_run: None,
            macro_status: None,
            command_depth: 0,
            fkey_shown_mods: ModifiersState::empty(),
            fkey_press_mods: ModifiersState::empty(),
            fkey_tip_for: None,
            bg_dir: common.types_dir.clone(),
            group_info: crate::groups::GroupInfo::default(),
            create_hidden: false,
            shown_tabs: Vec::new(),
            tabbar: TabBar::new(),
            tab_tip_for: None,
            last_tab_click: None,
            tab_right: None,
            tab_middle: None,
            tab_wheel_rest: 0.0,
            view_mode: false,
            choice_dialog: reppuu_platform_win::create_choice_dialog(),
            update_dialog: reppuu_platform_win::create_update_dialog(),
            text_dialog: reppuu_platform_win::create_text_dialog(),
            watch: crate::watch::WatchRun::default(),
            lock: crate::lock::LockState::default(),
            recovery: crate::recovery::RecoveryRun::new(
                common.recovery_dir.clone(),
                common.proc_self,
            ),
            autosave: crate::autosave::AutosaveRun::default(),
            file_dialog: reppuu_platform_win::create_file_dialog(),
            file_store: common.file_store.clone(),
            user_classes: common.user_classes.clone(),
            sqlplus: common.sqlplus.clone(),
            help_viewer: common.help_viewer.clone(),
            clipboard,
            mouse_capture: reppuu_platform_win::create_mouse_capture(),
            editor: {
                let view = prefs.view(first_index);
                let mut e = Editor::new(view.new_document_with(None, prefs.eol_mode()));
                e.set_indent_options(view.indent.clone());
                e.set_move_options(prefs.move_options());
                e.set_edit_options(prefs.edit_options());
                e
            },
            viewport: Viewport::default(),
            other_viewports: Vec::new(),
            panes: crate::split::PaneState::default(),
            dock: crate::dock_ui::DockState::default(),
            wrap_mode: prefs
                .view(first_index)
                .resolve_wrap(prefs.view(first_index).wrap_mode),
            default_wrap: prefs
                .view(first_index)
                .resolve_wrap(prefs.view(first_index).wrap_mode),
            ruler: prefs.view(first_index).ruler,
            symbols: prefs.view(first_index).symbols,
            guides: prefs.view(first_index).guides,
            guide_key: None,
            doc_type: first_type,
            rows: RowIndex::new(),
            row_job: None,
            row_wake_pending: Arc::new(AtomicBool::new(false)),
            hl_state: None,
            hl_wake_pending: Arc::new(AtomicBool::new(false)),
            hl_provisional: None,
            indent_detect: crate::indentdetect::IndentDetect::default(),
            csv: crate::csvstate::CsvDoc {
                detect_due: true,
                ..Default::default()
            },
            csv_marks: None,
            table: crate::tablestate::TableDoc::new(prefs.view(first_index).csv_header),
            csv_wake_pending: Arc::new(AtomicBool::new(false)),
            csv_provisional: None,
            align_due: true,
            jump_wrap_unit: false,
            base_font_pt: prefs.font_size_pt,
            zoom_remainder: 0.0,
            pad_applied: 0,
            max_cols: 0,
            hang_margin: false,
            digits: gutter_digits(
                0,
                prefs.view(prefs.types.default_index()).line_number_digits,
            ),
            loader: None,
            restore: None,
            enc_check: None,
            menu_recent_rev: None,
            open_paths: Vec::new(),
            other_paths: Vec::new(),
            windows: Vec::new(),
            window_menu_dirty: true,
            topmost: false,
            dropped: Vec::new(),
            initial_path,
            initial_mode,
            initial_caret,
            initial_scroll,
            initial_type_ext: initial_startup.type_ext.clone(),
            launch_geometry: Some(initial_startup.geometry).filter(|g| !g.is_empty()),
            geometry_fixed: false,
            open_type: None,
            initial_view,
            modifiers: ModifiersState::empty(),
            mouse: PhysicalPosition::new(0.0, 0.0),
            cursor_in_window: false,
            bar_drag: None,
            text_drag: None,
            cursor_drag_base: None,
            right_in_text: false,
            last_click: None,
            click_count: 0,
            ignored_press: false,
            scroll_chunk: 1,
            drag_drop: reppuu_platform_win::create_drag_drop(),
            drop_accepting: None,
            dnd_press: None,
            dnd: None,
            drop_pos: None,
            drop_scroll_next: None,
            reconvert_key: None,
            reconvert_text: String::new(),
            reconvert_base: 0,
            completion: None,
            auto_scroll: None,
            last_status_click: None,
            selcount: crate::selcount::SelCount::default(),
            selection_bytes_override: None,
            keyhelp: crate::keyhelp_ui::KeyHelp::default(),
            dict_store: common.keyword_dicts.clone(),
            last_title: std::cell::RefCell::default(),
            window_icon_applied: std::cell::RefCell::default(),
            untitled_no: std::cell::Cell::new(0),
            title_caret_key: None,
            wheel_remainder: (0.0, 0.0),
            wheel_notch_rest: (0.0, 0.0),
            right_stroke: None,
            held_buttons: crate::wheelkeys::HeldButtons::default(),
            smooth_rest: (0, 0),
            smooth_next: None,
            preedit: None,
            last_ime_rect: None,
            caret_visible: true,
            next_blink: None,
            blink_interval,
            focused: true,
            pending: Vec::new(),
            paint_backlog: false,
            last_paint: Instant::now(),
            last_error: None,
            notices,
            saver: None,
            save_wake_pending: Arc::new(AtomicBool::new(false)),
            exit_requested: false,
            remember_geometry: common.remember_geometry,
            arrange_guard: ArrangeGuard::default(),
            search,
            panel: None,
            panel_focus: false,
            panel_composing: false,
            panel_drag: false,
            ime_allowed: true,
            status_notice: profile_notice.or_else(|| {
                (initial_dropped > 0).then(|| strings::drop_others_ignored(initial_dropped))
            }),
            marks: None,
            panel_kind: PanelKind::Find,
            replace: ReplaceState::default(),
            jump_text: String::new(),
            bg: None,
            generation: 0,
            brackets: crate::bracket::BracketState::default(),
            bg_status: None,
            bg_tick: None,
            diff_job: None,
            diff_status: None,
            diff_tick: None,
            filter_job: None,
            filter_status: None,
            filter_tick: None,
            pending_bulk: None,
            pending_big: None,
            pending_table: None,
            carried_bookmarks: None,
            search_start_pending: false,
            isearch: None,
            result_title: None,
            output_window: false,
            exec_running: false,
            exec_status: None,
            tag_job: None,
            tag_status: None,
            tag_make_status: None,
            grep: None,
            grep_wake_pending: Arc::new(AtomicBool::new(false)),
            grep_status: None,
            grep_check: None,
            result_marks: None,
            outline: OutlineStatus::None,
            outline_job: None,
            outline_win: reppuu_platform_win::create_outline_window(),
            outline_view: OutlineView::default(),
            file_tree: crate::filetree_ui::FileTreeState::default(),
            bookmark_rows: None,
            outline_order: None,
            // 後続フィールドが設定値を参照するため最後に move する
            prefs,
            config_loc,
        };
        // 前回記憶したアウトラインウィンドウ位置・サイズを次回オープン用に設定する
        app.seed_outline_placement();
        app
    }

    /// OS ウィンドウ識別子(生成前は None)
    pub(crate) fn window_id(&self) -> Option<WindowId> {
        self.window.as_ref().map(Window::id)
    }

    /// 同一エラーが連続する場合は最初の 1 回のみ出力する
    pub(crate) fn report(&mut self, msg: String) {
        if self.last_error.as_deref() != Some(msg.as_str()) {
            eprintln!("{msg}");
            self.last_error = Some(msg);
        }
    }

    /// 読み込みスレッドが存在しない(非読込中)
    pub(crate) fn loader_idle(&self) -> bool {
        self.loader.is_none()
    }

    /// パネル表示時の先頭上余白行数(パネルが隠す行数。非表示時は 0)
    pub(crate) fn panel_pad(&self, line_height: f32) -> usize {
        let lh = (line_height as i32).max(1);
        self.panel
            .as_ref()
            .map_or(0, |p| ((p.height() + lh - 1) / lh).max(0) as usize)
    }

    /// 上余白行数が変化した(パネル開閉・高さ変更)ため表示位置を調整する。
    /// 本文の可視位置は維持する(開いた瞬間は動かさない)。余白位置を見ていた場合は新しい余白行数内に収める
    /// (閉じたときは先頭行が画面上端に来る)
    pub(crate) fn sync_top_pad(&mut self) {
        // 上余白の高さは本文の行送り(フォント高 + 行間隔)
        let Some(lh) = self.base_geometry().map(|g| g.metrics.line_height) else {
            return;
        };
        let (old, new) = (self.pad_applied, self.panel_pad(lh));
        if old == new {
            return;
        }
        self.pad_applied = new;
        self.viewport.top_line = shifted_top(self.viewport.top_line, old, new);
        if self.viewport.top_line < new {
            // 余白位置を表示しているときは表示行番号なし
            self.viewport.top_row = 0;
        }
        self.clamp_viewport();
    }

    fn drawable(&self) -> bool {
        self.gfx
            .as_ref()
            .is_some_and(|g| g.size.width > 0 && g.size.height > 0)
    }

    pub(crate) fn owner(&self) -> NativeWindow {
        self.window.as_ref().map_or(NativeWindow(0), native)
    }

    /// ウィンドウタイトルを書式(アクティブ/非アクティブ)から再生成する。前回と同一文字列なら更新しない
    pub(crate) fn update_title(&self) {
        if let Some(w) = &self.window {
            let title = self.title_string();
            if *self.last_title.borrow() != title {
                w.set_title(&title);
                *self.last_title.borrow_mut() = title;
            }
        }
        // 文書のパス・タイプ変更に伴いウィンドウアイコン(文書アイコン)も更新する
        self.sync_window_icon();
    }

    /// ウィンドウアイコンを文書アイコン設定・拡張子・配置済みアイコンファイルに合わせる。
    /// 適用済みのものと同一なら何もしない
    pub(crate) fn sync_window_icon(&self) {
        let Some(w) = &self.window else { return };
        let output = self.result_title.is_some();
        let doc_ext = icon::doc_icon_ext(
            self.tview().doc_icon,
            output,
            self.editor.doc.path.as_deref(),
        );
        let want = icon::window_icon(doc_ext, &iconfiles::names(), output);
        if self.window_icon_applied.borrow().as_ref() == Some(&want) {
            return;
        }
        let done = match &want {
            icon::WindowIcon::Document(ext) => self.main_ops.set_window_file_icon(native(w), ext),
            icon::WindowIcon::File(file) => {
                icon::apply(w, &*self.settings, Some(file));
                true
            }
            icon::WindowIcon::Builtin => {
                icon::apply(w, &*self.settings, None);
                true
            }
        };
        if done {
            *self.window_icon_applied.borrow_mut() = Some(want);
        }
    }

    /// ウィンドウにアプリアイコンを適用する(文書アイコン使用時は続けて `sync_window_icon` で差し替える)
    fn apply_app_icon(&self, window: &Window) {
        let output = self.result_title.is_some();
        let icon = icon::window_icon(None, &iconfiles::names(), output);
        let file = match &icon {
            icon::WindowIcon::File(file) => Some(file.as_path()),
            _ => None,
        };
        icon::apply(window, &*self.settings, file);
        *self.window_icon_applied.borrow_mut() = Some(icon);
    }

    /// このウィンドウの IME がオンか(ウィンドウ未生成時は false。状態の読み取りのみ)
    pub(crate) fn ime_on(&self) -> bool {
        self.window.is_some() && self.main_ops.ime_open(self.owner())
    }

    /// 文書タイプの「起動時の IME」設定をこのウィンドウの IME に適用する(ウィンドウ未生成時は何もしない)
    pub(crate) fn apply_doc_ime(&self) {
        if self.window.is_none() {
            return;
        }
        let v = self.tview();
        self.main_ops.apply_ime(
            self.owner(),
            reppuu_platform::ime_plan(v.ime_switch, v.ime_mode),
        );
    }

    // ---- メニュー・ビューモード ----

    /// メニューの有効/無効およびチェック状態の判定材料となる現在状態
    pub(crate) fn menu_facts(&self) -> MenuFacts {
        let e = &self.editor;
        let sel = e.selection();
        // タブバー内の現在タブ位置(タブバー非表示時は左右タブなし扱い)
        let (tabs_left, tabs_right) = if self.tabbar_visible() {
            self.shown_tabs
                .iter()
                .position(|w| w.key == self.key)
                .map_or((0, 0), |i| (i, self.shown_tabs.len() - 1 - i))
        } else {
            (0, 0)
        };
        MenuFacts {
            can_undo: e.history().can_undo(),
            can_redo: e.history().can_redo(),
            // 複数カーソル時は、いずれか 1 つでも選択があれば「選択あり」
            has_selection: e.box_sel().map_or(
                !sel.is_empty() || e.extra_cursors().iter().any(|c| !c.sel.is_empty()),
                |b| !b.is_zero_width(),
            ),
            copy_no_selection: self.prefs.copy_no_selection,
            loading: e.doc.is_loading(),
            busy: e.is_busy(),
            saving: self.saver.is_some(),
            has_path: e.doc.path.is_some(),
            view_mode: self.view_mode,
            edit_locked: self.file_edit_locked(),
            wrap: self.wrap_mode,
            input_eol: e.doc.input_eol,
            code: e.doc.code,
            overwrite: e.is_overwrite(),
            lock: e.lock(),
            panel_focus: self.panel.is_some() && self.panel_focus,
            toolbar: self.prefs.toolbar,
            status_bar: self.prefs.status_bar,
            function_keys: self.prefs.function_keys,
            minimap: self.prefs.minimap,
            tab_bar: self.prefs.tab.show,
            has_bookmarks: !e.bookmarks().is_empty(),
            can_jump_prev: e.jump_history().can_prev(e.caret()),
            can_jump_next: e.jump_history().can_next(),
            windows: self.windows.len().max(1),
            topmost: self.topmost,
            grouping: self.group_info.grouping,
            tab_group: self.prefs.tab.group,
            groups: self.group_info.groups,
            tabs_in_group: self.group_info.tabs_in_group,
            tabs_left,
            tabs_right,
            split_horz: self.panes.split.horz.is_some(),
            split_vert: self.panes.split.vert.is_some(),
            csv: self.csv_menu_facts(),
            table: self.pane_table(self.panes.current).is_some(),
            table_header: self.table.header,
            table_filter_on: self.table.filter.on,
            table_filter_active: !self.table.filter.filters.is_empty(),
            save_skippable: self.save_skippable(),
            access_parentheses: self.prefs.menu_access_key_parentheses,
            header_source: self
                .doc_path()
                .is_some_and(|p| crate::headersrc::source_kind(p).is_some()),
            keyword_help_auto: self.prefs.keyword_help_auto,
            selection_bytes: self.selection_bytes(),
            macro_recording: self.macro_recording,
            macro_recording_elsewhere: self.macro_recording_elsewhere(),
            macro_running: self.macro_running(),
        }
    }

    /// 上書き保存を省けるか(`save_is_skippable` に今の状態を当てる)
    pub(crate) fn save_skippable(&self) -> bool {
        let doc = &self.editor.doc;
        save_is_skippable(
            self.prefs.save_unmodified,
            doc.path.is_some() && !self.view_mode,
            doc.modified || doc.charset_changed,
        )
    }

    /// 状態が変化していたらメニューバーへ有効/無効・チェック状態を再反映する(メニュー展開時の適用用。
    /// 展開通知はメニューループ内から届き app への問い合わせが間に合わないため、事前に反映しておく)
    pub(crate) fn sync_menu(&mut self) {
        if self.menu_commands.is_empty() {
            return;
        }
        // 最近使ったファイル・フォルダー項目(履歴リビジョン変化時)
        self.sync_recent_menu();
        self.sync_window_menu();
        let facts = self.menu_facts();
        if self.menu_synced.as_ref() == Some(&facts) {
            return;
        }
        let mut state = menu::menu_state(&self.menu_commands, &facts);
        crate::mainmenu::apply_rules(
            &mut state,
            &self.menu_rules,
            &self.menu_commands,
            &crate::custommenu::current(),
            &facts,
        );
        // 設定の配置場所がない場合、プロファイル一覧ファイルの保存先もない
        if self.config_loc.is_none() {
            menu::disable_command(
                &mut state,
                &self.menu_commands,
                crate::keymap::AppCommand::ProfileManager,
            );
        }
        self.menu_host.set_state(state);
        self.menu_host.set_mnemonics(!facts.panel_focus);
        self.menu_synced = Some(facts);
    }

    /// タイトルバーアイコンドラッグ用のファイル(現在文書パス)を、変化時のみ OS 側へ更新する。
    /// 無題・Grep 結果などパスのない文書は None(ドラッグ開始不可)
    pub(crate) fn sync_drag_file(&mut self) {
        let path = self.doc_path();
        if self.drag_file_synced.as_deref() == path {
            return;
        }
        let path = path.map(Path::to_path_buf);
        self.menu_host.set_drag_file(path.clone());
        self.drag_file_synced = path;
    }

    /// メニューバー項目選択時の処理。キー入力と同じコマンドを呼び出す。`generation` は選択時のメニュー世代
    pub(crate) fn on_menu_command(&mut self, id: MenuId, generation: u32) {
        // キーマクロ実行中はメニュー入力を受け付けない。
        // 選択後に項目 ID とコマンド対応が変わった古い通知は破棄する
        if self.macro_running() || generation != self.menu_generation.get() {
            return;
        }
        // 最近使ったファイル・フォルダー(コマンド表外の ID)
        if let Some(target) = recent::menu_target(id) {
            self.clear_status_notice();
            self.on_recent_menu(target);
            return;
        }
        // ウィンドウ一覧(同じくコマンド表外の ID): 選択ウィンドウを前面に出す
        if let Some(i) = winlist::window_target(id, self.windows.len()) {
            self.clear_status_notice();
            if let Some(info) = self.windows.get(i) {
                self.requests.push(HubRequest::Activate(info.key));
            }
            return;
        }
        let Some(&cmd) = (id as usize)
            .checked_sub(1)
            .and_then(|i| self.menu_commands.get(i))
        else {
            return;
        };
        self.clear_status_notice();
        self.run_command(cmd);
    }

    /// ビューモードのオン/オフ。本文編集操作を受け付けなくなる(`Editor::set_read_only`)
    pub(crate) fn set_view_mode(&mut self, on: bool) {
        if self.view_mode == on {
            return;
        }
        self.view_mode = on;
        self.sync_read_only();
        // 編集不可となるため変換中文字列を破棄する
        if on && self.preedit.take().is_some() {
            self.repaint_caret_row();
        }
        // ビューモード中はファイルロックを解放し、解除時に再取得する
        if on {
            self.lock.hold = None;
        } else {
            self.lock_refresh();
        }
        self.update_title();
    }

    // ---- 描画 ----

    /// `rects` を順に描画する。強調中の対括弧が変化していれば前後の括弧行も再描画する
    /// (キャレット移動・編集・スクロール・リサイズ・変換開始/終了はすべてここを通る)
    pub(crate) fn paint(&mut self, rects: &[Rect]) {
        // 他ペイン操作中は現在ペインの括弧強調を再計算しない
        let bracket_rows = if self.moving_other_pane() {
            Vec::new()
        } else {
            self.sync_bracket_highlight()
        };
        // カーソル位置縦線を表示中は、キャレット移動時に前の線を消去するため本文全体を再描画する
        let guide_rows = self.sync_cursor_column_mark();
        if bracket_rows.is_empty() && guide_rows.is_empty() {
            self.paint_rects(rects);
        } else {
            let all: Vec<Rect> = rects
                .iter()
                .copied()
                .chain(bracket_rows)
                .chain(guide_rows)
                .collect();
            self.paint_rects(&all);
        }
    }

    /// カーソル位置縦線の桁変化(キャレット位置・フリーカーソル・矩形キャレット桁・境界向き)を検査し、
    /// 変化があれば再描画すべき本文領域を返す。非表示時は空を返す
    fn sync_cursor_column_mark(&mut self) -> Vec<Rect> {
        if !self.guides.cursor_column {
            self.guide_key = None;
            return Vec::new();
        }
        let key = (
            self.editor.selection().caret,
            self.editor.free_col(),
            self.editor.caret_upstream(),
            self.editor.box_sel().map(|b| b.caret.col),
            self.viewport.left_col,
        );
        if self.guide_key == Some(key) {
            return Vec::new();
        }
        self.guide_key = Some(key);
        self.geometry()
            .map(|geo| vec![geo.text_area()])
            .unwrap_or_default()
    }

    /// `rects` を順に描画する。Grep 結果追記中(および再描画残量がある間)は、1 回あたりの時間予算
    /// (`GREP_PAINT_BUDGET`)で行帯に分割して描画し、残りは `pending` へ回して次回に継続する
    /// (4K 全画面再描画で他ウィンドウの入力・描画を 80ms 以上待たせないため。逐次届く結果は上から数回に分けて描いても問題ない)。
    /// それ以外のウィンドウ・状況では即時一括描画する
    fn paint_rects(&mut self, rects: &[Rect]) {
        if !self.defers_paint() {
            self.paint_now(rects);
            return;
        }
        let Some(geo) = self.geometry() else {
            self.paint_now(rects);
            return;
        };
        let lh = geo.line_height().max(1);
        let mut bands: std::collections::VecDeque<Rect> = rects
            .iter()
            .flat_map(|r| layout::split_bands(*r, geo.rows_top(), GREP_PAINT_BAND_ROWS * lh))
            .collect();
        let started = Instant::now();
        while let Some(band) = bands.pop_front() {
            self.paint_now(&[band]);
            if started.elapsed() >= GREP_PAINT_BUDGET {
                break;
            }
        }
        // 残りは次回に回す(既存の保留範囲より後ろに追加)
        for band in bands {
            self.add_pending(band);
        }
        self.paint_backlog = !self.pending.is_empty();
    }

    /// Grep 完了時。保留中の再描画が残っていれば、完了後も同じ時間予算で分割描画する
    /// (完了直後に蓄積分を一括描画してブロックしないため)
    pub(crate) fn keep_deferring_paint(&mut self) {
        self.paint_backlog = !self.pending.is_empty();
    }

    /// 再描画を時間予算で分割する期間か(Grep 結果追記中、またはその再描画残量がある間)
    fn defers_paint(&self) -> bool {
        layout::defers_paint(
            self.grep.is_some(),
            self.paint_backlog,
            self.pending.is_empty(),
        )
    }

    /// `rects` をすべて即時描画する
    fn paint_now(&mut self, rects: &[Rect]) {
        // 非表示ウィンドウ(グループの非アクティブタブ等)は描画しない。表示時に全体描画する
        if !self.drawable() || !self.main_ops.is_visible(self.owner()) {
            return;
        }
        // キーマクロ実行中は描画を抑止する(待機ステップ前と終了・停止時に描画する)
        if self.macro_quiet() {
            return;
        }
        // 検索パネルは現在ペインの本文上端に重ねて表示する
        let Some(panel_geo) = self.pane_geometry(self.panes.current) else {
            return;
        };
        // 背景画像(現在タイプで指定時のみ。設定・テーマ変化時は事前に再決定する)。
        // ビットマップが替わった(表示開始・解除・画像変更)場合は一部のみ更新されないようペイン全体を再描画する
        self.ensure_background();
        let mut extra_rects: Vec<Rect> = Vec::new();
        if std::mem::take(&mut self.bg_repaint) {
            extra_rects.extend(
                self.panes
                    .split
                    .numbers()
                    .into_iter()
                    .filter_map(|n| self.pane_geometry(n))
                    .map(|g| g.pane_rect()),
            );
        }
        // ミニマップ: キャッシュを現在状態へ同期し、再描画範囲を追加する
        extra_rects.extend(self.minimap_prepare());
        let all_rects: Vec<Rect>;
        let rects: &[Rect] = if extra_rects.is_empty() {
            rects
        } else {
            all_rects = rects.iter().copied().chain(extra_rects).collect();
            &all_rects
        };
        let minimap_frame = self.mm.frame;
        let background = self.background_view();
        // 各ペインの描画情報(番号昇順)と、分割バー・分割スイッチ・ドラッグインジケータ
        let draws = self.pane_draws();
        let chrome = self.split_chrome();
        // ツールバー(今回描画する範囲と重なる場合のみ生成)
        let toolbar_layer = self.toolbar_layer(rects);
        // タブバー(同上)
        let tabbar_layer = self.tabbar_layer(rects);
        // ファンクションキーバー(同上)
        let function_keys_layer = self.function_keys_layer(rects);
        // カーソル行表示設定(現在タイプ)と強調対括弧
        let cursor_line = CursorLine {
            underline: self.tview().cursor_line_underline,
            background: self.tview().cursor_line_background,
        };
        let brackets = self.brackets.pair;
        // ステータスバー表示設定と選択文字数(大きい選択はバックグラウンド集計し、完了までは None)
        let status_opts = self.status_options();
        let caret_style = self.prefs.caret_style;
        let sel_count = self.selection_count_for_paint(Instant::now());
        // 色分けルール(現在タイプ)と行頭状態チェックポイント表
        self.sync_hl_state();
        // 列ごとの色分け(現在タイプで有効時のみ)とレコード境界表
        self.sync_csv_state();
        let csv_format = self.tview().csv_column_colors.then(|| self.csv_format());
        // 表形式表示ペインがある場合のフォーマット・列幅・見出し固定・列幅ドラッグ位置
        self.sync_table_state();
        let table_format = self.any_table().then(|| self.csv_format());
        let table_widths = self.table.widths.clone();
        let table_header = self.table.header;
        // 絞り込みオン時、列ヘッダーにボタンを表示する(条件設定済みの列番号)
        let filter_cols = self
            .table
            .filter
            .on
            .then(|| self.table.filter.active_cols());
        let table_resize = match self.table.drag {
            Some(crate::tablestate::TableDrag::Resize { x, .. }) => Some(x),
            _ => None,
        };
        let autoscroll_mark = self
            .auto_scroll
            .map(|a| (a.origin.x as f32, a.origin.y as f32));
        // ドラッグ&ドロップのドロップ位置線
        let drop_line = self.drop_line_rect();
        let provisional = std::cell::Cell::new(None);
        let csv_provisional = std::cell::Cell::new(None);
        let highlighter = self.highlighter();
        let row_numbers = self.row_numbers();
        // IME オン状態(キャレット色選択用。読み取りのみ)
        let ime_on = self.ime_on();
        let mut errors = Vec::new();
        {
            let Win {
                hl_state,
                csv_marks,
                gfx,
                editor,
                max_cols,
                preedit,
                caret_visible,
                saver,
                panel,
                panel_focus,
                search_box,
                status_notice,
                bg_status,
                diff_status,
                filter_status,
                grep_status,
                exec_status,
                tag_status,
                tag_make_status,
                isearch,
                marks,
                search,
                rows,
                base_font_pt,
                symbols,
                guides,
                palette,
                table,
                completion,
                keyhelp,
                mm,
                macro_recording,
                macro_status,
                ..
            } = self;
            let window = search.window;
            // 表形式表示: レコード索引(境界表があればそれを使用、囲み文字なしでは行ベース)と推定列数
            let table_src = BufSource(&editor.doc.buffer);
            let table_scanner = table_format.map(CsvScanner::new);
            let table_index = table_format.map(|fmt| {
                match csv_marks
                    .as_ref()
                    .filter(|m| Some(m.scanner) == table_scanner && fmt.quote != Quote::None)
                {
                    Some(m) => RecordIndex::Table {
                        table: &m.table,
                        scanner: &m.scanner,
                        src: &table_src,
                    },
                    None => RecordIndex::Lines(&editor.doc.buffer),
                }
            });
            let mut table_fields = table.max_fields;
            let wrap = if rows.spec().is_on() {
                WrapView::new(rows.spec(), rows).with_row_numbers(row_numbers)
            } else {
                WrapView::off()
            };
            let Some(gfx) = gfx else { return };
            // 検索パネル: レイアウトを再計算し描画命令を生成(本文上端にオーバーレイ)
            let layer: Option<(Rect, Vec<DrawItem>)> = panel.as_mut().map(|p| {
                let measure = panel_measure(gfx);
                let env = Env {
                    columns: gfx.columns.plain(),
                    metrics: gfx.metrics,
                    scale: gfx.scale,
                    palette,
                    ui: measure.ui(),
                };
                let rows = panel_geo.rows_area();
                p.layout(rows.x, rows.y, rows.w, &env);
                let mut items = Vec::new();
                p.draw(&mut items, &env, *caret_visible && *panel_focus);
                (p.band(), items)
            });
            // 検索マーク: 描画行ごとに範囲内の一致を返す
            let marker = marks.clone().map(|m| {
                let buf = &editor.doc.buffer;
                move |r: Range<usize>, long: bool| -> Vec<Range<usize>> {
                    marks_in(buf, &m, r, long, window)
                }
            });
            // 単語単位で複数語指定時、一致箇所の色番号(どの語に一致したか)を返す
            let mark_color = marks.clone().filter(|m| m.has_mark_colors()).map(|m| {
                let buf = &editor.doc.buffer;
                move |r: Range<usize>| -> usize { m.mark_color(&buf.slice(r)) }
            });
            // 色分け: 描画行ごとにその行(または長行ウィンドウ)の色スパンを返す
            let highlight_ctx = highlighter.as_deref().map(|h| {
                let table = hl_state.as_ref().map(|s| &s.table);
                HighlightCtx::new(&editor.doc, h, palette, table, &provisional)
            });
            // 列ごとの色分け: 列色を下地に、タイプ色分けを上層に重ねる
            let csv_ctx = csv_format.map(|format| {
                let table = csv_marks.as_ref().map(|s| &s.table);
                CsvColors::new(&editor.doc, format, table, palette, &csv_provisional)
            });
            let highlighter_fn = (highlight_ctx.is_some() || csv_ctx.is_some()).then(|| {
                let (hl, csv) = (highlight_ctx.as_ref(), csv_ctx.as_ref());
                move |q: &HighlightQuery| {
                    let top = hl.map_or_else(Vec::new, |c| c.spans(q));
                    match csv {
                        Some(c) => overlay_spans(c.spans(q), &top),
                        None => top,
                    }
                }
            });
            // インクリメンタルサーチ中はステータスバー左側に検索語を表示(読込中・保存中表示の次に優先)
            let isearch_text = isearch.as_ref().map(ISearch::status_text);
            let mut paint_one = |gfx: &mut Gfx, r: Rect, max_cols: &mut u32, fields: &mut usize| {
                // 各ペインの描画命令を順に並べ、続いて分割バーやウィンドウ全体の帯を重ねる
                let mut list = DrawList::new(palette.text.bg);
                let mut current_params: Option<ScreenParams> = None;
                for pd in &draws {
                    let current = pd.current;
                    // キャレット・カーソル行・対括弧強調・変換中文字・パネルは現在ペインのみ。選択範囲は全ペインに表示
                    let params = ScreenParams {
                        doc: &editor.doc,
                        geometry: &pd.geo,
                        columns: &gfx.columns,
                        viewport: &pd.viewport,
                        edit: EditView {
                            selection: pd.sel.sel,
                            // 追加カーソルは現在ペインのみ保持
                            cursors: if current { editor.extra_cursors() } else { &[] },
                            overwrite: editor.is_overwrite(),
                            recording: *macro_recording,
                            // パネル・ツールバー検索ボックスにフォーカスがあるときは本文キャレットを描画しない
                            caret_visible: current
                                && *caret_visible
                                && !*panel_focus
                                && !search_box.focus,
                            caret_style,
                            preedit: preedit.as_ref().filter(|_| current),
                            save_percent: saver.as_ref().map(|j| j.percent),
                            marks: marker.as_ref().map(|f| f as MarkFn),
                            mark_color: mark_color.as_ref().map(|f| f as MarkColorFn),
                            panel: layer
                                .as_ref()
                                .filter(|_| current)
                                .map(|(rect, items)| PanelLayer { rect: *rect, items }),
                            toolbar: toolbar_layer
                                .as_ref()
                                .map(|(rect, items)| PanelLayer { rect: *rect, items }),
                            tabbar: tabbar_layer
                                .as_ref()
                                .map(|(rect, items)| PanelLayer { rect: *rect, items }),
                            function_keys: function_keys_layer
                                .as_ref()
                                .map(|(rect, items)| PanelLayer { rect: *rect, items }),
                            notice: isearch_text
                                .as_deref()
                                .or(bg_status.as_deref())
                                .or(tag_status.as_deref())
                                .or(diff_status.as_deref())
                                .or(filter_status.as_deref())
                                .or(macro_status.as_deref())
                                .or(status_notice.as_deref())
                                .or(exec_status.as_deref())
                                .or(tag_make_status.as_deref()),
                            progress: grep_status.as_deref(),
                            caret_upstream: pd.sel.caret_upstream,
                            symbols: *symbols,
                            zoom_percent: config::zoom_percent(gfx.font.size_pt, *base_font_pt),
                            box_sel: pd.sel.boxsel,
                            lock: pd.sel.lock.filter(|_| current),
                            free_col: pd.sel.free_col,
                            bookmarks: editor.bookmarks().as_slice(),
                            modified_lines: editor.modified_lines(),
                            diff_marks: editor.diff_marks().as_slice(),
                            cursor_line: if current {
                                cursor_line
                            } else {
                                CursorLine::default()
                            },
                            brackets: brackets.filter(|_| current),
                            highlight: highlighter_fn.as_ref().map(|f| f as HighlightFn),
                            // 行番号はレコード番号(絞り込み中は表の表示行番号ではない)
                            table_cell: pd.table.map(|t| {
                                (
                                    record_of_row(table.filter.marks.as_deref(), t.cur.row) + 1,
                                    t.cur.col + 1,
                                )
                            }),
                            status: status_opts,
                            sel_count,
                            guides: *guides,
                            ime_on,
                            background: background.as_ref(),
                        },
                        wrap,
                        palette,
                    };
                    if pd.geo.pane_rect().intersect(&r).is_some() {
                        if let (Some(view), Some(index), Some(format)) =
                            (&pd.table, &table_index, table_format)
                        {
                            // 表ペイン。絞り込み中は表示レコード数のみを用いる
                            let marks = table.filter.marks.as_deref();
                            let all = index.count();
                            let count = match marks {
                                None => all,
                                Some(v) => RecordCount {
                                    value: v.visible_count() as u64,
                                    exact: all.exact,
                                },
                            };
                            let frame = table_frame_for(
                                &pd.geo,
                                all.value as usize,
                                table_header,
                                gfx.scale,
                            );
                            // 絞り込み中は、描画行ごとのレコード番号と開始位置を境界表から取得して渡す
                            let row_records: Option<Vec<RowRecord>> = marks.map(|v| {
                                let top = view.top.max(frame.first_top());
                                (top..top + frame.visible_rows() + 2)
                                    .map(|row| {
                                        let record = record_of_row(marks, row);
                                        let start = (row < v.visible_count())
                                            .then(|| index.start(record as u64))
                                            .flatten();
                                        RowRecord { record, start }
                                    })
                                    .collect()
                            });
                            let tp = TableParams {
                                buf: &editor.doc.buffer,
                                index,
                                format,
                                frame,
                                geometry: &pd.geo,
                                columns: &gfx.columns,
                                palette,
                                view,
                                widths: &table_widths,
                                size: table_size_of(
                                    count,
                                    columns_total(table_widths.len(), *fields),
                                ),
                                resize: table_resize.filter(|_| current),
                                panel: layer
                                    .as_ref()
                                    .filter(|_| current)
                                    .map(|(rect, items)| PanelLayer { rect: *rect, items }),
                                row_records: row_records.as_deref(),
                                filter_cols: filter_cols.as_deref(),
                            };
                            list.items.extend(build_table(&tp, r, fields).items);
                            // セル入力欄(現在ペインのみ。対象セルの上に重ねて描画)
                            if current && let Some(edit) = &table.edit {
                                let measure = panel_measure(gfx);
                                let env = Env {
                                    columns: gfx.columns.plain(),
                                    metrics: gfx.metrics,
                                    scale: gfx.scale,
                                    palette,
                                    ui: measure.ui(),
                                };
                                if let Some(fr) = tp.frame.cell_field(
                                    &table_widths,
                                    view,
                                    tp.size.cols,
                                    view.cur,
                                    edit.field.text_cols(&env),
                                ) {
                                    reppuu_ui::draw_cell_field(
                                        &mut list.items,
                                        &env,
                                        &edit.field,
                                        fr.boxr,
                                        fr.inner,
                                        *caret_visible,
                                    );
                                }
                            }
                        } else {
                            list.items.extend(build_pane(&params, r, max_cols).items);
                        }
                    }
                    if current {
                        current_params = Some(params);
                    }
                }
                push_split_chrome(&mut list, &chrome, palette, r);
                if let Some(p) = &current_params {
                    push_window_bands(&mut list, p, r);
                    // ミニマップ(未生成行のみ作成してキャッシュし、キャッシュから描画)
                    if let Some(frame) = minimap_frame
                        && frame.geom.rect.intersect(&r).is_some()
                    {
                        minimap_fill_missing(&mut mm.cache, p, &frame.geom, frame.total);
                        let marks = MinimapMarks {
                            bookmarks: p.edit.bookmarks,
                            diff: p.edit.diff_marks,
                            modified: p.edit.modified_lines,
                        };
                        push_minimap(&mut list.items, &frame.geom, &mm.cache, palette, &marks, r);
                    }
                }
                // 単語補完の候補ポップアップ(本文上にオーバーレイ)
                if let Some(c) = completion.as_ref() {
                    let measure = panel_measure(gfx);
                    let env = Env {
                        columns: gfx.columns.plain(),
                        metrics: gfx.metrics,
                        scale: gfx.scale,
                        palette,
                        ui: measure.ui(),
                    };
                    draw_completion(&mut list.items, &env, &c.words, &c.geom, c.top, c.selected);
                }
                // キーワードヘルプ説明ポップアップ(補完ポップアップと同様に本文上にオーバーレイ)
                if let Some((layout, top)) = keyhelp.drawn() {
                    let measure = panel_measure(gfx);
                    let env = Env {
                        columns: gfx.columns.plain(),
                        metrics: gfx.metrics,
                        scale: gfx.scale,
                        palette,
                        ui: measure.ui(),
                    };
                    draw_help(&mut list.items, &env, layout, top);
                }
                // ドロップ位置線(キャレット色、キャレットと同等の太さ)
                if let Some(line) = drop_line {
                    list.items.push(DrawItem::FillRect {
                        x: line.x as f32,
                        y: line.y as f32,
                        w: (line.w as f32 / 3.5).round().max(1.0),
                        h: line.h as f32,
                        color: palette.caret.fg,
                    });
                }
                // オートスクロール起点マーク(本文前景色)
                if let Some(origin) = autoscroll_mark {
                    let radius = autoscroll_mark_radius(gfx.metrics.line_height);
                    push_autoscroll_mark(
                        &mut list.items,
                        origin,
                        radius,
                        palette.text.fg,
                        palette.text.bg,
                    );
                }
                gfx.renderer.begin_frame(r);
                if let Err(e) = gfx.renderer.execute(&list) {
                    errors.push(format!("描画エラー: {e}"));
                }
                gfx.renderer.end_frame();
            };
            let before = *max_cols;
            let fields_before = table_fields;
            for r in rects {
                paint_one(gfx, *r, max_cols, &mut table_fields);
            }
            // 横スクロール範囲が広がったら横スクロールバーを再描画(ペイン単位。
            // 表ペインでは推定列数が増えたとき)
            for pd in &draws {
                let hbar = pd.geo.hbar();
                let grown = if pd.table.is_some() {
                    table_fields != fields_before
                } else {
                    *max_cols != before
                };
                if grown && hbar.h > 0 && !rects.iter().any(|r| r.intersect(&hbar).is_some()) {
                    paint_one(gfx, hbar, max_cols, &mut table_fields);
                }
            }
            table.max_fields = table_fields;
        }
        // 暫定状態で描画した箇所があれば、バックグラウンド再計算の進行時に再描画する
        if let Some(need) = provisional.get() {
            self.hl_provisional = Some(self.hl_provisional.map_or(need, |p| p.max(need)));
        }
        if let Some(need) = csv_provisional.get() {
            self.csv_provisional = Some(self.csv_provisional.map_or(need, |p| p.max(need)));
        }
        if let Some(e) = errors.pop() {
            self.report(e);
        } else {
            self.last_error = None;
        }
        self.last_paint = Instant::now();
    }

    pub(crate) fn paint_all(&mut self) {
        self.pending.clear();
        if let Some(geo) = self.geometry() {
            self.paint(&[geo.full()]);
        }
        self.update_ime_area();
    }

    /// 行番号桁数の増加(`old_digits` → 現在値)後の再描画。折り返しなし・横スクロールなしの場合は、
    /// 本文領域を既存画像ごと右へシフトし、行番号欄・ルーラー・スクロールバー・ステータスバーと未描画範囲のみ再描画する
    /// (本文文字は同量だけ右へずれるため全画面再描画と見た目は一致する)。
    /// シフト不可の場合(折り返し・横スクロール中・非表示・全画面再描画保留中・桁数減少)は全体を再描画する。
    /// 再描画を実行したら true、`defer_full` で保留した場合は false
    pub(crate) fn repaint_for_new_digits(&mut self, old_digits: usize, defer_full: bool) -> bool {
        if self.shift_text_for_digits(old_digits) {
            return true;
        }
        if defer_full {
            if let Some(geo) = self.geometry() {
                self.add_pending(geo.full());
                self.flush_pending_if_due();
            }
            return false;
        }
        self.paint_all();
        true
    }

    /// `repaint_for_new_digits` の画面内容シフト経路。シフト描画したら true
    fn shift_text_for_digits(&mut self, old_digits: usize) -> bool {
        // 分割時は他ペインの欄も変わるため全体を再描画する。
        // 背景画像がある場合も、画像位置が本文左端に連動するため全体を再描画する
        self.ensure_background();
        if self.rows.spec().is_on()
            || self.viewport.left_col != 0
            || self.is_split()
            || self.has_background()
        {
            return false;
        }
        let Some(new) = self.geometry() else {
            return false;
        };
        let old = Geometry {
            digits: old_digits,
            ..new
        };
        let rows = new.rows_area();
        let band_bottom = self
            .panel
            .as_ref()
            .map_or(rows.y, |p| p.band().bottom().max(rows.y));
        let Some(plan) = layout::digits_shift(&old, &new, band_bottom) else {
            return false;
        };
        let moved = self
            .gfx
            .as_mut()
            .is_some_and(|g| g.renderer.scroll(plan.area, plan.dx, 0));
        if !moved {
            return false;
        }
        if self.defers_paint() {
            // Grep 結果追記中: 再描画を時間予算で分割する。未描画範囲も内容と合わせてシフトし次回に継続する
            self.pending = layout::shift_pending(&self.pending, plan.area, plan.dx, 0);
            self.paint(&plan.repaint);
        } else {
            // 未描画範囲(読込で追加した行)も新しい配置で描画する
            let mut rects = std::mem::take(&mut self.pending);
            rects.extend(plan.repaint);
            self.paint(&rects);
        }
        self.update_ime_area();
        true
    }

    /// 保留中の再描画があり、前回描画から所定間隔が経過していれば描画する
    pub(crate) fn flush_pending_if_due(&mut self) {
        if !self.pending.is_empty() && self.last_paint.elapsed() >= PROGRESS_INTERVAL {
            self.flush_pending();
        }
    }

    /// 保留中の範囲を描画する
    fn flush_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let rects = std::mem::take(&mut self.pending);
        self.paint(&rects);
    }

    pub(crate) fn add_pending(&mut self, r: Rect) {
        // 重複描画を抑制: 既存範囲に包含されれば追加せず、新範囲に包含される既存範囲は削除する
        let contains = |a: &Rect, b: &Rect| {
            a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h
        };
        if r.w > 0 && r.h > 0 && !self.pending.iter().any(|p| contains(p, &r)) {
            self.pending.retain(|p| !contains(&r, p));
            self.pending.push(r);
        }
    }

    // ---- 文書を開く ----

    /// 超長い行の区間分割設定(UI と同一の桁計算。ただし列の桁そろえは不使用)。描画準備前は None
    pub(crate) fn segment_config(&self) -> Option<SegmentConfig> {
        let gfx = self.gfx.as_ref()?;
        Some(SegmentConfig::new(
            Arc::new(gfx.columns.plain().clone()),
            DEFAULT_SEGMENT_LEN,
        ))
    }

    /// 文書を差し替える(表示位置・選択・変換中文字列などを初期化)。タイプはパスから判定する
    pub(crate) fn replace_document(&mut self, doc: Document) {
        self.replace_document_as(doc, false);
    }

    /// 文書を差し替える。`output` が真なら Grep 結果ウィンドウ(「output」タイプにする)
    pub(crate) fn replace_document_as(&mut self, doc: Document, output: bool) {
        // インクリメンタルサーチとスムーススクロールの残量は現文書のうちに終了する
        self.end_isearch();
        self.smooth_finish();
        // 外部変更監視を新文書向けへ切り替える(同一ファイルの再読込なら監視方式は維持)
        let same_file =
            reppuu_core::keeps_mode(self.editor.doc.path.as_deref(), doc.path.as_deref());
        self.watch_doc_replaced(same_file);
        // 復元用データは前文書分を削除する(再読込・文書切替とも)。自動保存間隔もリセットする
        self.recovery_doc_replaced();
        self.autosave_rebase();
        // ファイルロックは再読込前に解放する(読込スレッドが自身のロックで阻害されないため)
        self.lock_doc_replaced();
        // アウトライン解析は結果を適用せず中止しウィンドウも閉じる(ファイルツリー表示中は文書非依存のため残す)
        self.cancel_outline();
        if !self.file_tree_shown() {
            self.close_outline_window();
        }
        // 差分計算処理も静かに停止する
        self.cancel_diff();
        // バックグラウンド検索・すべて置換を結果を適用せず中止する
        self.abort_background();
        self.on_text_changed();
        // 色分けの境界表は新文書向けに再構築する
        self.drop_hl_state();
        // ミニマップキャッシュは前文書分のため破棄する
        self.minimap_reset();
        // CSV 解釈設定: 別文書ならメニュー指定をリセットして再判定(同一ファイルの再読込なら指定維持)
        self.csv_doc_replaced(same_file);
        let mut doc = doc;
        // 新文書のタイプを決定し、そのタイプの値(桁計算を含む)を適用してから区間を構築する
        self.choose_doc_type(doc.path.as_deref(), output);
        self.sync_type_values();
        // タイプのフォント・文字間隔・行間隔(フォント変更時は通常のフォント切替経路で適用)
        self.apply_type_font();
        self.sync_spacing();
        // 別文書に切り替わった場合のみ、そのタイプの起動時 IME 設定を適用(同一ファイルの再読込時は現状維持)
        if !same_file {
            self.apply_doc_ime();
        }
        // 表形式表示: 別文書なら全ペインをテキスト表示へ戻す(同一ファイルの再読込なら表表示維持)
        self.table_doc_replaced(same_file);
        // 桁そろえ幅は新本文の先頭がそろうまで保留する(読込処理側で決定)
        self.refresh_columns(AlignPlan::Wait);
        // 本文はまだ空(読込はこの後に開始)なので設定コストは低い
        doc.buffer.set_segments(self.segment_config());
        // 分割は維持し、全ペインのキャレット・選択を新文書の先頭へリセットする
        self.forget_other_panes();
        let other_panes = self.editor.other_pane_count();
        self.editor = Editor::new(doc);
        self.editor.reset_other_panes(other_panes);
        // 表示中のパネル入力欄も新文書の改行判定モードへ同期する
        self.sync_panel_eol_mode();
        // ビューモードはウィンドウ状態のため文書切替後も継続する
        self.sync_read_only();
        // 新規文書: 検出結果をクリアし、読込完了後に(設定オンのタイプなら)検出する
        self.indent_detect = crate::indentdetect::IndentDetect::pending();
        self.editor.set_indent_options(self.indent_options());
        self.editor.set_move_options(self.prefs.move_options());
        self.editor.set_edit_options(self.prefs.edit_options());
        // 折り返し方式を設定値へ戻し(手動切替は現文書限り)、行テーブルを再構築する
        self.cancel_row_job();
        self.wrap_mode = self.default_wrap;
        let spec = self.wrap_spec();
        self.reset_rows(spec);
        // パネル表示中なら、先頭本文行が上余白の下に見える位置を起点とする
        self.viewport = Viewport {
            top_line: self.pad_applied,
            ..Viewport::default()
        };
        // 他ペインの表示位置も先頭(パネル表示中は上余白の下)へ戻す
        self.other_viewports = vec![self.viewport; other_panes];
        self.max_cols = 0;
        self.sync_max_cols();
        self.digits = gutter_digits(0, self.tview().line_number_digits);
        self.preedit = None;
        self.text_drag = None;
        self.bar_drag = None;
        self.restore = None;
        self.enc_check = None;
        // ブックマークは文書単位(新 `Editor` は空)。引き継ぎは呼び出し側がオープン後に要求する
        self.carried_bookmarks = None;
        // 結果ウィンドウフラグと実行中 Grep は文書切替で解除される(Grep は中止フラグが立つ)
        self.grep = None;
        self.grep_status = None;
        self.result_title = None;
        self.output_window = false;
        self.result_marks = None;
        self.mouse_capture.release();
        self.reset_blink();
        // 文書タイプが替わったら新タイプが従うドッキング配置を適用する
        // (アウトラインウィンドウは上で閉じてあるため、ドッキング配置なら再表示される)
        if self.gfx.is_some() {
            self.apply_dock();
        }
        // ファイルツリー表示中は、参照項目または `.` の指すフォルダーが変化していれば再構築する(変化なしなら維持)
        self.file_tree_sync(false);
    }

    /// ファイルを開く。存在しないパスはその名前の新規文書とする。読込中の処理があれば中止する。
    /// `mode` は文字コード指定(`Auto` なら自動判定)。`restore` 指定時は対象行の読込完了時点で
    /// キャレットと表示位置を復元する(行・桁が範囲外なら近傍へ)。
    /// `last_code` は履歴の前回文字コード(自動判定オープン時のみ。判定結果と異なれば確認する)
    pub(crate) fn open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        restore: Option<RestoreTarget>,
        last_code: Option<CharCode>,
    ) {
        if let Some(old) = self.loader.take() {
            old.cancel();
        }
        if !path.exists() {
            let doc = self.new_doc_for(Some(path.to_path_buf()), false);
            self.replace_document(doc);
            // 設定オンなら新規文書として開いた旨を通知する
            if self.prefs.warn_missing {
                self.notices.push(Notice::Message(strings::open_missing(
                    &path.display().to_string(),
                )));
            }
        } else {
            self.replace_document(Document::loading_with(
                path.to_path_buf(),
                self.prefs.eol_mode(),
            ));
            // ユーザー操作の有無を判定するため開始時の選択と表示位置を記録する
            self.restore =
                restore.map(|t| PendingRestore::new(t, self.editor.selection(), self.viewport));
            // 設定オフ時は前回文字コードとの差分確認を行わない
            self.enc_check = last_code
                .filter(|_| self.prefs.ask_code_change)
                .map(|c| (c, restore));
            let (proxy, flag, key) = (self.proxy.clone(), self.wake_pending.clone(), self.key);
            let segments = self.segment_config();
            // タイプは文字コード確定前にファイル名から決定済み。
            // 読込オプションは生成済み文書のバッファから取得する(文書と読込処理での不整合防止)
            let options = LoadOptions {
                decode_mime_header: self.prefs.decode_mime_header,
                prefer_cesu8: self.tview().prefer_cesu8,
                eol_mode: self.editor.doc.buffer.eol_mode(),
            };
            self.loader = Some(LoadHandle::start_options(
                path,
                move || {
                    // 未処理の起床通知がなければ UI スレッドを起こす
                    if !flag.swap(true, Ordering::AcqRel) {
                        let _ = proxy.send_event(UserEvent::LoadProgress(key));
                    }
                },
                segments,
                mode,
                options,
            ));
        }
        self.update_title();
        self.paint_all();
    }

    /// 復元用本文 `body`(内部 UTF-8)を `path`(無題なら None)の文書として読み込み開始する。
    /// 文字コードと BOM は元ファイルのものを使用する。退避文字は変換せず読み込み、`restore` があればキャレットを復元する。
    /// 読込完了後の仕上げ(変更フラグ・元ファイル情報・タイトル印)は `recovery_on_loaded` が行う
    pub(crate) fn open_internal(
        &mut self,
        body: &Path,
        path: Option<PathBuf>,
        code: CharCode,
        bom: bool,
        eol_mode: EolMode,
        restore: Option<RestoreTarget>,
    ) {
        if let Some(old) = self.loader.take() {
            old.cancel();
        }
        let mut doc = Document::empty_with(path, eol_mode);
        doc.load = LoadState::Loading {
            file_len: 0,
            read_bytes: 0,
        };
        self.replace_document(doc);
        self.restore =
            restore.map(|t| PendingRestore::new(t, self.editor.selection(), self.viewport));
        self.enc_check = None;
        let (proxy, flag, key) = (self.proxy.clone(), self.wake_pending.clone(), self.key);
        let segments = self.segment_config();
        // 読み込みの指定は、作った文書の本文から取る
        self.loader = Some(LoadHandle::start_internal_eol(
            body,
            move || {
                // 知らせが溜まっていなければ、UI のスレッドを起こす
                if !flag.swap(true, Ordering::AcqRel) {
                    let _ = proxy.send_event(UserEvent::LoadProgress(key));
                }
            },
            segments,
            code,
            bom,
            self.editor.doc.buffer.eol_mode(),
        ));
        self.update_title();
        self.paint_all();
    }

    /// 現在のファイルを指定文字コードで再読み込みする(開き直し)。
    /// 変更があれば確認する(OK・キャンセル)。キャレットは同じ行・桁へ戻し、Undo/Redo 履歴は消去する。
    /// パスのない文書(新規文書)では何もしない。
    /// メッセージボックスを表示するため、イベント処理中からは直接呼ばない(`Notice::Reopen` 経由で呼ぶ)
    pub(crate) fn reopen(&mut self, code: CharCode) {
        let Some(path) = self.editor.doc.path.clone() else {
            return;
        };
        if self.saver.is_some() {
            return;
        }
        if self.editor.doc.modified {
            let answer = self.message_box.show(
                self.owner(),
                MessageKind::Question,
                MessageButtons::OkCancel,
                strings::confirm_title(),
                strings::confirm_reopen(),
            );
            if !matches!(answer, Ok(MessageResult::Ok)) {
                return;
            }
        }
        self.reload_now(&path, code);
    }

    /// コードページ選択ダイアログを開き、選択されたコードページで開き直す(確認処理は `reopen` と同じ)。
    /// パスのない文書・保存中はダイアログを出さない。キャンセル時は何もしない。
    /// メッセージボックスとダイアログを表示するため、イベント処理中からは直接呼ばない(`Notice::ReopenCodePage` 経由で呼ぶ)
    pub(crate) fn reopen_code_page(&mut self) {
        if self.editor.doc.path.is_none() || self.saver.is_some() {
            return;
        }
        let current = self.editor.doc.code;
        if let Some(code) = self.pick_code_page(Some(current)) {
            self.reopen(code);
        }
    }

    /// `path` を文字コード `code` で確認なしに再読み込みする。キャレットは同一の行・文字桁へ戻し、
    /// 表示位置はキャレットが見える位置へ調整するのみ。既存のブックマーク(および未適用の引き継ぎ要求)は引き継ぐ
    pub(crate) fn reload_now(&mut self, path: &Path, code: CharCode) {
        let (line, col) = self.caret_char_pos();
        let target = RestoreTarget {
            line,
            col,
            top_line: None,
        };
        let marks = self.bookmarks_to_carry();
        // 他ペインのキャレット・表示位置も行・桁を保って復元する(読込進行後)
        let others = self.other_pane_targets();
        self.open(path, OpenMode::Code(code), Some(target), None);
        self.remember_other_panes(others);
        self.carry_bookmarks(marks);
    }

    /// キャレットを `target` 付近へ移動する。`top_line` 指定があれば表示位置も復元し、キャレットが見える位置へスクロールする。
    /// 行数が不足すれば最終行、桁数が不足すれば行末へ収める
    fn restore_caret_to(&mut self, target: RestoreTarget) {
        let pos = pos_near_chars(&self.editor.doc.buffer, target.line, target.col);
        self.editor.set_caret(pos, false);
        let before = self.viewport;
        if let Some(top) = target.top_line {
            self.viewport.top_line = top + self.pad_applied;
            self.viewport.top_row = 0;
            self.clamp_current_viewport();
        }
        self.ensure_caret_visible();
        // 表示位置を直接変更したため同期先にも通知する
        self.sync_scroll_after(self.panes.current, before, self.viewport);
    }

    /// 画面左端桁・上端行を `scroll` に設定する(未指定軸は現状維持)。キャレットが画面外に出ても構わない。
    /// 文書端を超える値は現在のスクロール規則で端に収める
    fn apply_scroll_origin(&mut self, scroll: ScrollOrigin) {
        let before = self.viewport;
        if let Some(top) = scroll.top_line {
            self.viewport.top_line = top + self.pad_applied;
            self.viewport.top_row = 0;
            self.clamp_current_viewport();
        }
        if let Some(left) = scroll.left_col {
            // 横スクロール範囲は表示済み行から求めるため、新しい先頭行を一度描画してから適用する
            if scroll.top_line.is_some() {
                self.paint_all();
            }
            self.viewport.left_col = left;
            self.clamp_current_viewport();
        }
        // 表示位置を直接変更したため同期先にも通知する
        self.sync_scroll_after(self.panes.current, before, self.viewport);
    }

    /// ファイルオープン要求後、読込待ちの復元情報に表示位置指定を追加する(復元情報なし時は何もしない)
    pub(crate) fn set_restore_scroll(&mut self, scroll: ScrollOrigin) {
        if let Some(pending) = &mut self.restore {
            pending.scroll = Some(scroll);
        }
    }

    /// 既に開いているこのウィンドウの表示位置を `scroll` にする。読込中なら読込完了時に適用する
    pub(crate) fn scroll_for_open(&mut self, scroll: ScrollOrigin) {
        if self.editor.doc.is_loading() {
            if let Some(pending) = &mut self.restore {
                pending.scroll = Some(scroll);
            } else {
                let (line, col) = self.caret_char_pos();
                let mut pending = PendingRestore::new(
                    RestoreTarget {
                        line,
                        col,
                        top_line: None,
                    },
                    self.editor.selection(),
                    self.viewport,
                );
                pending.scroll = Some(scroll);
                self.restore = Some(pending);
            }
        } else {
            self.apply_scroll_origin(scroll);
            self.paint_all();
        }
    }

    /// 既に開いているこのウィンドウのキャレットを `target` へ移動する(移動前位置を移動履歴へ記録)。
    /// 読込中なら対象行の読込完了時点で移動する
    pub(crate) fn move_caret_for_open(&mut self, target: RestoreTarget) {
        self.record_jump_origin();
        if self.editor.doc.is_loading() {
            self.restore = Some(PendingRestore::new(
                target,
                self.editor.selection(),
                self.viewport,
            ));
        } else {
            self.restore_caret_to(target);
            self.paint_all();
        }
    }

    /// 保留中のキャレット復元を実行可能なら行う(読込スレッドからの通知反映後に呼ぶ)。
    /// ユーザーがキャレット移動やスクロールを行っていた場合は破棄する。
    /// 対象行(キャレット行および画面先頭行)を読み終えた時点で移動し、ファイル全体の読込完了は待たない。
    /// 読込完了時は行数が足りなくても移動する。移動したら true(全体再描画)
    fn try_restore(&mut self, finished: bool) -> bool {
        let Some(pending) = self.restore else {
            return false;
        };
        if pending.disturbed(self.editor.selection(), self.viewport) {
            self.restore = None;
            self.forget_other_panes();
            return false;
        }
        let needed = pending.lines_needed().max(self.other_panes_lines_needed());
        if !finished && (pending.waits_for_load() || self.editor.doc.buffer.len_lines() < needed) {
            return false;
        }
        self.restore = None;
        self.restore_caret_to(pending.target);
        // 表示位置指定(起動引数 `-VX`・`-VY`)はキャレット復元後に、キャレット可視補正を挟まず適用する
        if let Some(scroll) = pending.scroll {
            self.apply_scroll_origin(scroll);
        }
        self.restore_other_panes();
        true
    }

    /// 読込開始ヘッダー(文字コード判定結果)到着時の処理。履歴上の前回文字コードと異なれば確認を予約する
    /// (メッセージボックスはイベント処理を抜けてから表示)
    fn on_load_header(&mut self) {
        // 1 文字が 3 バイト以上または状態付きコードページで開いた場合、非対応機能をステータスバーへ 1 回通知する
        let code = self.editor.doc.code;
        if code.is_unchecked_code_page() {
            self.show_status_notice(strings::unchecked_code_page(&code.status_name()));
        }
        let Some((last, restore)) = self.enc_check.take() else {
            return;
        };
        let doc = &self.editor.doc;
        if doc.code == last {
            return;
        }
        if let Some(path) = doc.path.clone() {
            self.notices.push(Notice::EncodingMismatch {
                path,
                now: doc.code,
                last,
                restore,
            });
        }
    }

    /// 読込中の処理があれば中止して破棄する
    pub(crate) fn drop_loader(&mut self) {
        if let Some(old) = self.loader.take() {
            old.cancel();
        }
    }

    /// 空の文書に戻す(中止・読込失敗時)
    fn reset_to_empty(&mut self) {
        self.loader = None;
        let doc = self.new_doc_for(None, false);
        self.replace_document(doc);
        self.update_title();
        self.paint_all();
    }

    /// 読み込みを中止する(Esc)。空文書へ戻す処理は中止通知到着時に行う
    pub(crate) fn cancel_load(&mut self) -> bool {
        if let Some(l) = &self.loader {
            l.cancel();
            true
        } else {
            false
        }
    }

    /// 読込スレッドからのイベントを反映する(時間上限まで。残りは次回通知で継続)
    pub(crate) fn pump_loader(&mut self) {
        self.pump_loader_events();
        // 読込完了待ちのキーマクロを再開する
        self.macro_resume();
    }

    /// `pump_loader` のうち、読込イベントを文書へ反映する処理
    fn pump_loader_events(&mut self) {
        self.wake_pending.store(false, Ordering::Release);
        let started = Instant::now();
        let old_lines = self.editor.doc.buffer.len_lines();
        let old_loading = self.editor.doc.is_loading();
        let mut finished = false;
        let mut failure = None;
        let mut more = false;
        let mut got_any = false;
        while let Some(loader) = &self.loader {
            if started.elapsed() > PUMP_BUDGET {
                more = true;
                break;
            }
            let Ok(ev) = loader.events.try_recv() else {
                break;
            };
            got_any = true;
            let is_header = matches!(ev, LoadEvent::Header { .. });
            let applied = self.editor.doc.apply(ev);
            if is_header {
                self.on_load_header();
            }
            match applied {
                Applied::Progress => {}
                Applied::Finished => {
                    finished = true;
                    break;
                }
                Applied::Failed(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if more {
            // 残りはあとで再通知してもらう
            if !self.wake_pending.swap(true, Ordering::AcqRel) {
                let _ = self.proxy.send_event(UserEvent::LoadProgress(self.key));
            }
        }
        if let Some(e) = failure {
            let path = self
                .loader
                .take()
                .map(|l| l.path.display().to_string())
                .unwrap_or_default();
            self.reset_to_empty();
            // 読込完了待ちのキーマクロを停止する
            self.macro_fail();
            match e {
                ReadError::Cancelled => {}
                ReadError::Io(reason) => {
                    self.notices
                        .push(Notice::Error(strings::error_open_failed(&path, &reason)));
                }
            }
            return;
        }
        if !got_any {
            return;
        }
        if finished {
            self.loader = None;
            self.macro_load_finished();
            // 復元文書の仕上げ(変更フラグ・元ファイル情報)と自動保存間隔のリセット
            self.recovery_on_loaded();
            self.autosave_rebase();
            // 読込完了につきファイルロックを取得する(上書き禁止もここで確定)。
            // 読込開始時のファイルタイムスタンプを記録済みのため外部変更確認を開始する
            self.acquire_hold();
            self.watch_stamped();
            // 読込完了待ちだったアウトライン解析を開始する
            self.outline_after_load();
        }
        let old_digits = self.digits;
        let digits_changed = self.sync_after_append(old_loading, finished);
        let Some(geo) = self.geometry() else { return };
        let first_paint = old_lines == 1 && self.editor.doc.buffer.len_bytes() > 0;
        // 保留中のキャレット復元は対象行の読込完了時点で実行する(全体再描画)。
        // 読込完了後はファイルとフォルダーを履歴先頭に登録する(復元後の位置で)
        // CSV 区切り文字・囲み文字の判定(判定範囲がそろった時点。解釈が変わったら全体再描画)
        let csv_changed = self.csv_detect_if_due();
        // インデントスタイル検出(本文先頭範囲がそろった時点。画面表示は不変)
        self.indent_detect_if_due();
        // 列の桁そろえ幅も同範囲がそろった時点で決定する(桁計算が変わったら全体再描画)
        let align_changed = self.align_decide_if_due();
        let restored = self.try_restore(finished) | csv_changed | align_changed;
        // 引き継ぎブックマークは読込完了時に適用する(最終行以降は切り捨て)
        let bookmarks_applied = finished && self.apply_carried_bookmarks();
        if finished {
            self.remember_current_doc();
            // 開き直しで保持した表位置を新本文サイズに収める(未カウントならカウント完了後)
            self.table_clamp_all();
        }
        if restored || bookmarks_applied {
            self.paint_all();
            return;
        }
        if digits_changed {
            // 行番号桁数増加: 折り返しなし時は画面内容を右シフトして済ませる(不可なら全体再描画)
            self.queue_appended(&geo, old_lines);
            self.repaint_for_new_digits(old_digits, false);
            return;
        }
        self.paint_appended(&geo, old_lines, finished, first_paint);
    }

    /// 本文末尾への追記後の折り返し表と行番号桁数の同期(読込・Grep 結果で共通)。
    /// `old_loading` は追記前に読込中だったか、`finished` は今回で完了したか。桁数変化時は true
    pub(crate) fn sync_after_append(&mut self, old_loading: bool, finished: bool) -> bool {
        // 折り返し表を伸長後の本文に合わせる(最終行は伸長途中のため再計算する)
        let lines_now = self.editor.doc.buffer.len_lines();
        self.rows.grow_to(lines_now);
        self.kick_row_job();
        // 行番号桁数: 読込中は見込み値で決定し縮小しない。読込完了後は実測行数で決定する
        let digits = self.grown_digits();
        let digits_changed = digits != self.digits;
        self.digits = digits;
        if digits_changed {
            // 行番号欄幅の変化に伴い右端折り返し桁も変わる
            self.sync_wrap();
        }
        if finished || old_loading != self.editor.doc.is_loading() {
            self.update_title();
        }
        digits_changed
    }

    /// 追記分(増加行・伸長した最終行・スクロールバー・ステータスバー)を再描画する(読込・Grep 結果で共通)。
    /// 初回表示(`first_paint`)と完了時は即時、途中は間隔を空けて描画する。描画実行時は true
    pub(crate) fn paint_appended(
        &mut self,
        geo: &Geometry,
        old_lines: usize,
        finished: bool,
        first_paint: bool,
    ) -> bool {
        self.queue_appended(geo, old_lines);
        let flush = finished || first_paint || self.last_paint.elapsed() >= PROGRESS_INTERVAL;
        if flush {
            self.flush_pending();
        }
        flush
    }

    /// 追記分の再描画範囲(増加行・伸長した最終行・スクロールバー・ステータスバー)を保留キューへ積む
    pub(crate) fn queue_appended(&mut self, geo: &Geometry, old_lines: usize) {
        let rows = geo.rows_area();
        let first_changed = old_lines.saturating_sub(1);
        let row = (first_changed + geo.top_pad).saturating_sub(self.viewport.top_line) as i64;
        let mut y0 = (row * i64::from(geo.line_height())).min(i64::from(rows.h)) as i32;
        if self.rows.spec().is_on() {
            // 折り返し有効時は伸長行の表示行数が変化するため画面全体を再描画する
            y0 = 0;
        }
        self.add_pending(Rect::new(rows.x, rows.y + y0, rows.w, rows.h - y0));
        self.add_pending(geo.vbar());
        self.add_pending(geo.status());
        // 他ペインにも追記分が見えている可能性があるため本文とスクロールバーを再描画する
        for n in self.other_numbers() {
            if let Some(g) = self.pane_geometry(n) {
                self.add_pending(g.rows_area());
                self.add_pending(g.vbar());
            }
        }
    }

    // ---- スクロール ----

    /// 表示位置を `top`・`left` へ移動し、変化領域のみ再描画する。
    /// 縦または横の単軸移動時は既存画面内容を OS 機能でシフトし、新たに露出した領域のみ描画する
    pub(crate) fn scroll_to(&mut self, top: usize, left: u32) {
        self.scroll_to_pos(top, 0, left);
    }

    /// 画面シフト後に再描画すべきオートスクロール起点マークの範囲(`moved` だけシフトした先と元の位置。`rows` でクリップ)。
    /// オートスクロール中でなければ空
    fn auto_scroll_mark_repaint(&self, moved: (i32, i32), rows: Rect) -> Vec<Rect> {
        let (Some(a), Some(gfx)) = (self.auto_scroll, self.gfx.as_ref()) else {
            return Vec::new();
        };
        let radius = autoscroll_mark_radius(gfx.metrics.line_height);
        layout::auto_scroll_mark_repaint(
            (a.origin.x as i32, a.origin.y as i32),
            radius,
            moved,
            rows,
        )
    }

    /// `scroll_to` の先頭論理行内表示行番号(折り返し時)指定版
    pub(crate) fn scroll_to_pos(&mut self, top: usize, top_row: u32, left: u32) {
        let Some(geo) = self.geometry() else { return };
        // スクロール時は単語補完ポップアップを閉じる(背後の本文を先に再描画してからシフト)
        self.close_completion();
        // 保留中の再描画を先に消化してからシフトする。ただし Grep 結果追記中(および再描画残量がある間)は
        // 時間予算で分割しているためここでは描かず、保留範囲も内容と一緒にシフトする
        // (他ペイン操作中も保留範囲は先に描画しない)
        if !self.defers_paint() && !self.moving_other_pane() {
            self.flush_pending();
        }
        let lim = self.view_limits(&geo);
        let old = self.viewport;
        self.viewport.set_top_pos(top, top_row, &lim);
        self.viewport.set_left(left, &lim);
        let new = self.viewport;
        let source = self.panes.current;
        // 縦方向の移動表示行数。遠すぎる・不明な場合は None(シフトせず全体再描画)
        let dy: Option<i64> = self.top_distance(&geo, &old, &new, geo.visible_rows() as u64 + 1);
        let dx = i64::from(self.viewport.left_col) - i64::from(old.left_col);
        if new == old {
            return;
        }
        let lh = i64::from(geo.line_height());
        let cw = geo.metrics.cell_width;
        let rows = geo.rows_area();
        let text = geo.text_area();
        let mut rects: Vec<Rect> = Vec::new();
        // 検索パネルが本文上端に重なる場合はパネル下端のみシフトする(パネル自体は不動のため再描画不要)
        // (パネルは現在ペインに付くため他ペイン操作中は考慮しない)
        let band_bottom = self
            .panel
            .as_ref()
            .filter(|_| !self.moving_other_pane())
            .map_or(rows.y, |p| p.band().bottom().max(rows.y));
        let vshift = dy.map(|d| (d * lh) as i32);
        let hshift = (dx as f32 * cw).round() as i32;
        // 背景画像がその向きのスクロールに連動しない(固定)場合は内容をシフト再利用せず、本文領域を再描画する
        self.ensure_background();
        let vblit = (dx == 0 && self.reuse_scroll_ok(true, false))
            .then(|| vshift.and_then(|s| layout::vertical_blit(rows, band_bottom, s)))
            .flatten();
        let hblit = (dy == Some(0)
            && u32::try_from(dx.unsigned_abs()).unwrap_or(u32::MAX) < geo.visible_cols()
            && self.reuse_scroll_ok(false, true))
        .then(|| layout::horizontal_blit(text, band_bottom, hshift))
        .flatten();
        // 画面シフト量(表示内容が移動した方向と大きさ)
        let mut moved = (0, 0);
        let scrolled = if let Some((area, fresh)) = vblit {
            let by = -vshift.unwrap_or_default();
            let ok = self
                .gfx
                .as_mut()
                .is_some_and(|g| g.renderer.scroll(area, 0, by));
            if ok {
                // 未描画範囲も内容と一緒にシフトする
                self.pending = layout::shift_pending(&self.pending, area, 0, by);
                rects.push(fresh);
                moved = (0, by);
            }
            ok
        } else if let Some((area, fresh)) = hblit {
            let ok = self
                .gfx
                .as_mut()
                .is_some_and(|g| g.renderer.scroll(area, -hshift, 0));
            if ok {
                self.pending = layout::shift_pending(&self.pending, area, -hshift, 0);
                rects.push(fresh);
                moved = (-hshift, 0);
            }
            ok
        } else {
            false
        };
        if !scrolled {
            rects.clear();
            rects.push(rows);
        } else {
            // オートスクロール起点マークは画面上固定位置のため、シフトされた古いマークを消して元の位置に再描画する
            rects.extend(self.auto_scroll_mark_repaint(moved, rows));
        }
        if dy != Some(0) {
            rects.push(geo.vbar());
        }
        if dx != 0 {
            rects.push(geo.hbar());
            // ルーラーも横方向に連動する(目盛り位置とキャレット桁マーク)
            if geo.ruler {
                rects.push(geo.ruler_area());
            }
        }
        self.paint(&rects);
        self.update_ime_area();
        // 同期対象ペインを同一位置に揃える
        self.sync_scroll_after(source, old, new);
    }

    /// 縦に `delta` 表示行(折り返しなし時は論理行)スクロールする
    pub(crate) fn scroll_by_rows(&mut self, delta: i64) {
        let (top, row) = self.step_top(delta);
        self.scroll_to_pos(top, row, self.viewport.left_col);
    }

    /// 現在の先頭から `delta` 表示行動いた位置 (上余白を含む行, 行内の表示行番号)。クランプは呼び出し先で行う
    pub(crate) fn step_top(&self, delta: i64) -> (usize, u32) {
        let vp = self.viewport;
        let (Some(geo), Some(gfx)) = (self.geometry(), self.gfx.as_ref()) else {
            return (vp.top_line, vp.top_row);
        };
        let spec = self.rows.spec();
        if !spec.is_on() {
            return ((vp.top_line as i64 + delta).max(0) as usize, 0);
        }
        let pad = geo.top_pad;
        let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        if vp.top_line < pad {
            let v = vp.top_line as i64 + delta;
            if v < pad as i64 {
                return (v.max(0) as usize, 0);
            }
            let r = layout.step(RowRef::default(), v - pad as i64);
            return (r.line + pad, r.row);
        }
        let from = RowRef {
            line: vp.top_line - pad,
            row: vp.top_row,
        };
        let (r, rest) = layout.step_rest(from, delta);
        if rest < 0 {
            // 本文先頭を超えた分は上余白行
            return ((pad as i64 + rest).max(0) as usize, 0);
        }
        (r.line + pad, r.row)
    }

    /// 表示位置 `a` から `b` までの表示行数(`b` が下なら正)。折り返しなし時は行差。
    /// `limit` を超える距離の場合は None
    pub(crate) fn top_distance(
        &self,
        geo: &Geometry,
        a: &Viewport,
        b: &Viewport,
        limit: u64,
    ) -> Option<i64> {
        let spec = self.rows.spec();
        if !spec.is_on() {
            let d = b.top_line as i64 - a.top_line as i64;
            return Some(d);
        }
        let gfx = self.gfx.as_ref()?;
        let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        let pad = geo.top_pad;
        let kind = |v: &Viewport| {
            if v.top_line < pad {
                Err(v.top_line)
            } else {
                Ok(RowRef {
                    line: v.top_line - pad,
                    row: v.top_row,
                })
            }
        };
        match (kind(a), kind(b)) {
            (Err(x), Err(y)) => Some(y as i64 - x as i64),
            (Ok(x), Ok(y)) => layout.distance(x, y, limit),
            (Err(x), Ok(y)) => layout
                .distance(RowRef::default(), y, limit)
                .map(|d| d + (pad - x) as i64),
            (Ok(x), Err(y)) => layout
                .distance(RowRef::default(), x, limit)
                .map(|d| -(d + (pad - y) as i64)),
        }
    }

    /// スクロールバーつまみ位置(上余白を含む通し番号)に対応する先頭 (上余白を含む行, 行内の表示行番号)。
    /// 折り返し有効時はテーブルの見込み値(未計算箇所は行比率)から算出する
    pub(crate) fn top_for_scroll_pos(&self, pos: usize) -> (usize, u32) {
        let (Some(geo), Some(gfx)) = (self.geometry(), self.gfx.as_ref()) else {
            return (pos, 0);
        };
        let spec = self.rows.spec();
        if !spec.is_on() {
            return (pos, 0);
        }
        let pad = geo.top_pad;
        if pos < pad {
            return (pos, 0);
        }
        let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        let body = (pos - pad) as u64;
        let (line, exact) = self.rows.locate_row(body, &layout);
        let start = self.rows.row_of_line(line, &layout).value;
        // 未計算箇所でも長い行内は推定表示行数で移動する(つまみドラッグが行内を滑らかに動くように)
        let within = if exact || layout.is_long_line(line) {
            body.saturating_sub(start)
                .min(u64::from(layout.rows_in_line(line)).saturating_sub(1)) as u32
        } else {
            0
        };
        (line + pad, within)
    }

    pub(crate) fn scroll_by_cols(&mut self, delta: i64) {
        let left =
            u32::try_from((i64::from(self.viewport.left_col) + delta).max(0)).unwrap_or(u32::MAX);
        self.scroll_to(self.viewport.top_line, left);
    }

    // ---- ウィンドウ ----

    /// メニューバーを生成する(ウィンドウ作成時に渡す。失敗時もメニューバーなしで続行)
    fn build_menu(&mut self) -> Option<NativeMenu> {
        let bar =
            menu::build_bar_with(self.prefs.menu_access_key_parentheses, self.prefs.menu_icon);
        match self.menu_host.build(&bar.entries) {
            Ok(native) => {
                self.menu_commands = bar.commands;
                self.menu_rules = bar.rules;
                Some(native)
            }
            Err(e) => {
                self.report(format!("メニューバーを作れない(メニュー無しで続ける): {e}"));
                None
            }
        }
    }

    /// メインメニュー構成変更時の再構築。有効/無効とチェック状態も新 ID で即時再反映する
    pub(crate) fn replace_menu_bar(&mut self) {
        self.rebuild_menu();
        self.sync_menu();
    }

    /// メニューが開いていれば閉じるよう要求する。開いていたら true(閉じ終わってから差し替える)
    pub(crate) fn close_open_menu(&self) -> bool {
        self.menu_host.close_menu()
    }

    /// 表示中ウィンドウのメニューバーを現在の構成と設定文言で再構築する。
    /// メニューバーがない(作成失敗時)場合は何もしない
    fn rebuild_menu(&mut self) {
        let Some(window) = &self.window else { return };
        if self.menu_commands.is_empty() {
            return;
        }
        let bar =
            menu::build_bar_with(self.prefs.menu_access_key_parentheses, self.prefs.menu_icon);
        match self.menu_host.replace_menu(native(window), &bar.entries) {
            Ok(()) => {
                if self.menu_commands != bar.commands {
                    self.menu_generation
                        .set(self.menu_generation.get().wrapping_add(1));
                }
                self.menu_commands = bar.commands;
                self.menu_rules = bar.rules;
                // 有効/無効・チェック・動的文言を新しいメニューへ再適用する
                self.menu_synced = None;
            }
            Err(e) => self.report(format!("メニューバーを作り直せない(今のまま続ける): {e}")),
        }
    }

    /// ウィンドウにドラッグ&ドロップのターゲットを登録する(ドロップイベントは `UserEvent::Drop` で通知)
    fn attach_drag_drop(&mut self, window: &Window) {
        let (proxy, key) = (self.proxy.clone(), self.key);
        let on_event = Box::new(move |ev| {
            let _ = proxy.send_event(UserEvent::Drop(key, ev));
        });
        if let Err(e) = self.drag_drop.attach(native(window), on_event) {
            self.report(format!("ドロップを受けられない: {e}"));
        }
    }

    fn attach_menu(&mut self, window: &Window) {
        if self.menu_commands.is_empty() {
            return;
        }
        let (proxy, key) = (self.proxy.clone(), self.key);
        let generation = Rc::clone(&self.menu_generation);
        let on_command = Box::new(move |id| {
            let _ = proxy.send_event(UserEvent::Menu(key, id, generation.get()));
        });
        if let Err(e) = self.menu_host.attach(native(window), on_command) {
            self.report(format!("メニューの選択を受けられない: {e}"));
            self.menu_commands.clear();
            return;
        }
        // ウィンドウアクティブ化クリックでキャレットを移動しない設定
        self.menu_host
            .set_mark_activate_click(self.prefs.no_move_on_activate);
        self.push_key_tables_to_host();
    }

    /// 現在のキー割り当て表から決まる OS 向け設定を渡す: Alt+文字セット(メニューにアクセスキーがない場合の
    /// OS 警告音を抑制)と、OS が先に捕捉するキー(Alt+F4・Alt+F10)のうち割り当てがあるもの
    /// (OS 既定処理に渡さず割り当てコマンドを実行する)
    fn push_key_tables_to_host(&mut self) {
        self.menu_host
            .set_app_alt_keys(&crate::keytable::app_alt_keys());
        let os_keys: Vec<reppuu_platform::OsKey> =
            crate::keytable::os_key_strokes(&crate::keytable::current())
                .into_iter()
                .filter_map(crate::keyname::KeyStroke::os_key)
                .collect();
        let (proxy, key) = (self.proxy.clone(), self.key);
        self.menu_host.set_os_keys(
            &os_keys,
            Box::new(move |os_key| {
                let _ = proxy.send_event(UserEvent::OsKey(key, os_key));
            }),
        );
    }

    /// キー割り当て表変更時のウィンドウ表示更新: メニューのショートカット表記、OS 向け Alt+文字セットと捕捉キー、
    /// ファンクションキーバー。メニューバーがない(作成失敗時)場合は OS へ渡さない
    pub(crate) fn refresh_keys(&mut self) {
        self.rebuild_menu();
        if !self.menu_commands.is_empty() {
            self.push_key_tables_to_host();
        }
        // 状態・修飾キーが同じでも表示内容が変わるため、キャッシュを破棄して再描画する
        self.fkey_synced = None;
        self.sync_function_keys();
    }

    /// 現在のキー割り当て表を `tables` に差し替え、全ウィンドウの表示を更新する(自ウィンドウは即時、他はハブ経由)
    fn use_key_tables(&mut self, tables: crate::keytable::KeyTables) {
        crate::keytable::set_current(tables);
        self.refresh_keys();
        self.requests.push(HubRequest::KeysChanged);
    }

    /// 設定ダイアログ OK 時にキー割り当て表を `tables` へ変更する。現在と同一なら何もしない。
    /// 配置場所があれば `keys.toml` に既定との差分のみ書き込む(失敗時も通知を出したうえでメモリ上の表は更新する)
    pub(crate) fn apply_key_tables(&mut self, tables: crate::keytable::KeyTables) {
        if *crate::keytable::current() == tables {
            return;
        }
        if let Some(loc) = &self.config_loc {
            let text = reppuu_config::key_file_text(
                &tables.file_entries(crate::keytable::default_tables()),
            );
            if let Err(e) = reppuu_config::save_keys_text(&*self.file_store, loc, &text) {
                self.notices
                    .push(Notice::Error(strings::settings_dialog_save_failed(
                        &loc.keys_path().display().to_string(),
                        &e.to_string(),
                    )));
            }
        }
        self.use_key_tables(tables);
    }

    /// 保存したファイル `saved` がキー割り当てファイルなら再読込して即時適用する。
    /// 不正な行は無視する(通知なし)
    pub(crate) fn reload_keys_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        if !reppuu_config::same_file(saved, &loc.keys_path()) {
            return;
        }
        self.use_key_tables(crate::keytable::key_tables_at(&loc));
    }

    /// 設定ダイアログ OK 時にカスタムメニューを `menus` へ変更する。現在と同一なら何もしない。
    /// 配置場所があれば `menus.toml` に既定との差分のみ書き込む(失敗時も通知を出したうえで更新する)
    pub(crate) fn apply_custom_menus(&mut self, menus: crate::custommenu::CustomMenus) {
        if *crate::custommenu::current() == menus {
            return;
        }
        if let Some(loc) = &self.config_loc {
            let text = reppuu_config::menu_file_text(
                &menus.file_entries(crate::custommenu::default_menus()),
            );
            if let Err(e) = reppuu_config::save_menus_text(&*self.file_store, loc, &text) {
                self.notices
                    .push(Notice::Error(strings::settings_dialog_save_failed(
                        &loc.menus_path().display().to_string(),
                        &e.to_string(),
                    )));
            }
        }
        self.use_custom_menus(menus);
    }

    /// 設定ダイアログ OK 時にメインメニュー構成を `menu` へ変更する。現在と同一なら何もしない。
    /// 配置場所があれば `mainmenu.toml` に書き込む(失敗時も通知を出したうえで更新する)
    pub(crate) fn apply_main_menu(&mut self, menu: crate::mainmenu::MainMenu) {
        if *crate::mainmenu::current() == menu {
            return;
        }
        if let Some(loc) = &self.config_loc {
            let text = reppuu_config::main_menu_file_text(menu.file_items().as_deref());
            if let Err(e) = reppuu_config::save_main_menu_text(&*self.file_store, loc, &text) {
                self.notices
                    .push(Notice::Error(strings::settings_dialog_save_failed(
                        &loc.main_menu_path().display().to_string(),
                        &e.to_string(),
                    )));
            }
        }
        crate::mainmenu::set_current(menu);
        self.requests.push(HubRequest::MenuBarChanged);
    }

    /// 設定ダイアログ OK 時にツールバー構成を `set` へ変更する。現在と同一なら何もしない。
    /// 配置場所があれば `toolbar.toml` に書き込む(失敗時も通知を出したうえで更新する)
    pub(crate) fn apply_toolbar_set(&mut self, set: crate::toolbarset::ToolbarSet) {
        if *crate::toolbarset::current() == set {
            return;
        }
        if let Some(loc) = &self.config_loc {
            let text = reppuu_config::toolbar_file_text(set.file_items().as_deref());
            if let Err(e) = reppuu_config::save_toolbar_text(&*self.file_store, loc, &text) {
                self.notices
                    .push(Notice::Error(strings::settings_dialog_save_failed(
                        &loc.toolbar_path().display().to_string(),
                        &e.to_string(),
                    )));
            }
        }
        crate::toolbarset::set_current(set);
        self.requests.push(HubRequest::ToolbarChanged);
    }

    /// 配置された画像・アイコンファイルを再スキャンし、変更があれば全ウィンドウへ再適用を要求する
    pub(crate) fn reload_icon_files(&mut self) {
        if !iconfiles::rescan() {
            return;
        }
        self.requests.push(HubRequest::IconFilesChanged);
        self.requests.push(HubRequest::ToolbarChanged);
        if self.prefs.menu_icon {
            self.requests.push(HubRequest::MenuBarChanged);
        }
    }

    /// 配置アイコンファイル変更時のウィンドウアイコン再適用
    pub(crate) fn refresh_window_icon(&self) {
        if let Some(window) = &self.window {
            self.apply_app_icon(window);
            self.sync_window_icon();
        }
    }

    /// 現在のカスタムメニュー表を `menus` に更新する。ポップアップ系は表示時に生成するが、
    /// メインメニューやツールバーでカスタムメニューを参照している場合は全ウィンドウで再構築する
    fn use_custom_menus(&mut self, menus: crate::custommenu::CustomMenus) {
        let changed = *crate::custommenu::current() != menus;
        crate::custommenu::set_current(menus);
        if changed && crate::mainmenu::current().uses_custom_menus() {
            self.requests.push(HubRequest::MenuBarChanged);
        }
        if changed && crate::toolbarset::current().uses_custom_menus() {
            self.requests.push(HubRequest::ToolbarChanged);
        }
    }

    /// 保存したファイル `saved` がツールバー設定ファイルなら再読込して即時適用する。
    /// 無効な要素は無視する(通知なし)
    pub(crate) fn reload_toolbar_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        if !reppuu_config::same_file(saved, &loc.toolbar_path()) {
            return;
        }
        let set = crate::toolbarset::toolbar_at(&loc);
        if *crate::toolbarset::current() == set {
            return;
        }
        crate::toolbarset::set_current(set);
        self.requests.push(HubRequest::ToolbarChanged);
    }

    /// 保存したファイル `saved` がメインメニュー設定ファイルなら再読込して即時適用する。
    /// 無効な要素は無視する(通知なし)
    pub(crate) fn reload_main_menu_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        if !reppuu_config::same_file(saved, &loc.main_menu_path()) {
            return;
        }
        let menu = crate::mainmenu::menu_at(&loc);
        if *crate::mainmenu::current() == menu {
            return;
        }
        crate::mainmenu::set_current(menu);
        self.requests.push(HubRequest::MenuBarChanged);
    }

    /// 保存したファイル `saved` がカスタムメニュー設定ファイルなら再読込して即時適用する。
    /// 不正な項目は無視する(通知なし)
    pub(crate) fn reload_menus_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        if !reppuu_config::same_file(saved, &loc.menus_path()) {
            return;
        }
        self.use_custom_menus(crate::custommenu::menus_at(&loc));
    }

    pub(crate) fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        // 設定に従って記憶済みのサイズ(前回最大化時は最大化)・位置で開く。未記憶なら既定サイズ・OS 任せの位置
        let placement = self.open_placement(event_loop);
        let open = placement.size;
        // 外側の大きさ・位置指定(起動引数 `-SX` 等)がある場合は非表示で生成し、適用後に表示する(最大化もしない)
        let launch_geometry = self.launch_geometry.take();
        let sized_by_launch = launch_geometry.is_some() && !self.create_hidden;
        let mut attrs = Window::default_attributes()
            .with_title(self.title_string())
            .with_inner_size(LogicalSize::new(open.width, open.height))
            // ファイルドロップのターゲットは winit に任せず自前登録(`attach_drag_drop`)を用いる
            .with_drag_and_drop(false)
            .with_visible(!self.create_hidden && !sized_by_launch)
            .with_maximized(open.maximized && !self.create_hidden && !sized_by_launch)
            .with_theme(match self.prefs.theme {
                config::ThemeSetting::Auto => None,
                config::ThemeSetting::Light => Some(WinTheme::Light),
                config::ThemeSetting::Dark => Some(WinTheme::Dark),
            });
        if let Some((x, y)) = placement.position {
            attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        // メニューバーはウィンドウ生成時に付与する(クライアント領域が指定サイズどおりになる)
        if let Some(native) = self.build_menu() {
            attrs = attrs.with_menu(native.0);
        }
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("ウィンドウを作れない: {e}"))?;
        // 外側の大きさ・位置を適用して表示する(このウィンドウのジオメトリは記憶しない)
        if let Some(geometry) = launch_geometry.filter(|_| sized_by_launch) {
            let monitors = self.main_ops.monitor_work_areas();
            let current = window.outer_position().ok().map(|p| (p.x, p.y));
            if let Some(rect) = crate::winsize::launch_rect(&geometry, current, &monitors) {
                self.main_ops.set_outer_rect(
                    native(&window),
                    (rect.x, rect.y),
                    (rect.width, rect.height),
                );
            }
            self.geometry_fixed = true;
            window.set_visible(true);
        }
        self.attach_menu(&window);
        self.attach_drag_drop(&window);
        // IME を有効化する(変換中文字列は自前描画。候補ウィンドウ位置はキャレットに合わせる)
        window.set_ime_allowed(true);
        self.apply_app_icon(&window);
        let gfx = create_gfx(&window, &self.prefs, self.tview(), self.tview().tab_width)?;
        // 拡大縮小の基準サイズは実使用フォントサイズ
        self.base_font_pt = gfx.font.size_pt;
        self.gfx = Some(gfx);
        // 本文の文字間隔・行間隔を適用する
        self.sync_spacing();
        // タブフォント(指定あり時)を描画層へ渡す
        self.send_tab_font();
        // キーワードヘルプ説明枠のフォント(指定あり時)を描画層へ渡す
        self.send_keyword_help_font();
        // 上端バンド(ツールバー・上配置のファンクションキーバー/タブバー)の高さを描画層へ伝え、ツールチップを登録する
        // (失敗時もツールチップなしで続行)
        self.sync_function_keys_font();
        self.sync_tabbar();
        self.sync_top_band();
        if let Err(e) = self.tooltip.attach(native(&window)) {
            self.report(format!(
                "ツールチップを作れない(ツールチップ無しで続ける): {e}"
            ));
        }
        // 初期の空文書にも区間分割設定を入れる
        let segments = self.segment_config();
        self.editor.doc.buffer.set_segments(segments);
        self.window = Some(window);
        // 文書タイプに応じたウィンドウアイコンと起動時 IME を適用する
        self.sync_window_icon();
        self.apply_doc_ime();
        // テーマ(OS コントロールとタイトルバー)を適用する。初回描画前のため再描画は不要
        self.refresh_theme();
        // 起動引数 `-R`: ビューモードで起動する(ファイルオープン前に有効化)
        if self.initial_view {
            self.set_view_mode(true);
        }
        if let Some(path) = self.initial_path.take() {
            // 履歴では相対パスを絶対パス化して扱う(履歴不使用時はそのまま)
            let path = if self.history_enabled() {
                std::path::absolute(&path).unwrap_or(path)
            } else {
                path
            };
            self.open_request(OpenRequest {
                path,
                mode: self.initial_mode,
                explicit: self.initial_mode != OpenMode::Auto,
                view: None,
                caret: self.initial_caret,
                scroll: self.initial_scroll,
                type_ext: self.initial_type_ext.clone(),
            });
        } else {
            self.update_title();
            self.paint_all();
        }
        Ok(())
    }

    fn on_resized(&mut self, width: u32, height: u32) {
        let Some(gfx) = &mut self.gfx else { return };
        gfx.size = PhysicalSize { width, height };
        if width > 0 && height > 0 {
            if let Err(e) = gfx.renderer.resize(gfx.size, gfx.scale) {
                self.report(format!("リサイズに失敗: {e}"));
            }
            // 次回起動時用にサイズを記憶する(最小化時はサイズ 0 のため来ない)。
            // 烈風の整列操作によるサイズ変更は記憶しない
            if self.arrange_guard.should_remember((width, height)) {
                self.remember_window_size();
            }
            // 多段タブバーおよび折り返しツールバーは幅によって段数が変化する
            if self.sync_tabbar().0 || self.prefs.toolbar_wrap {
                self.sync_top_band();
            }
            // 右端折り返し時はウィンドウ幅に応じて折り返し桁が変化する
            self.sync_wrap();
            self.clamp_viewport();
            self.relayout_panel();
            self.paint_all();
        }
    }

    /// 全ペインの表示位置を許容範囲内に収める
    pub(crate) fn clamp_viewport(&mut self) {
        self.clamp_current_viewport();
        self.clamp_other_viewports();
        // 表形式表示ペインの先頭レコード・左端列・現在セルもクランプする
        self.table_clamp_all();
    }

    /// 現在操作中ペインの表示位置を許容範囲内に収める
    pub(crate) fn clamp_current_viewport(&mut self) {
        if let Some(geo) = self.geometry() {
            let lim = self.view_limits(&geo);
            self.viewport.clamp(&lim);
            // 先頭行が短くなり行内表示行番号が範囲外となった場合(長い行は再計算完了まで未確認)
            let spec = self.rows.spec();
            if spec.is_on()
                && self.viewport.top_row > 0
                && self.viewport.top_line >= geo.top_pad
                && let Some(gfx) = self.gfx.as_ref()
            {
                let line = self.viewport.top_line - geo.top_pad;
                let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
                    .with_rules(self.rows.rules());
                if !layout.is_long_line(line) {
                    let n = layout.rows_in_line(line);
                    self.viewport.top_row = self.viewport.top_row.min(n - 1);
                }
            }
        }
    }

    // ---- 拡大縮小 ----

    /// Ctrl+ホイールで `steps` 段階(上回転が正)サイズ変更する
    pub(crate) fn zoom_by(&mut self, steps: i32) {
        let Some(gfx) = self.gfx.as_ref() else { return };
        let mut size = gfx.font.size_pt;
        for _ in 0..steps.unsigned_abs() {
            size = config::zoom_step(size, steps > 0);
        }
        self.set_font_size(size);
    }

    /// フォントサイズ(pt)を変更する。1 桁幅を整数ピクセルに再調整し(描画層)、メトリクスとあいまい幅を再計測して
    /// 表示行を再計算する(`rewrap`)。設定には保存せず、失敗時は前回サイズを維持する
    pub(crate) fn set_font_size(&mut self, size_pt: f32) {
        let Some(mut font) = self.gfx.as_ref().map(|g| g.font.clone()) else {
            return;
        };
        font.size_pt = size_pt;
        self.set_font(font);
    }

    /// 現在の文書タイプから決まる本文フォント(タイプ別フォントを優先、なければ共通設定フォント)
    pub(crate) fn wanted_font(&self) -> FontSpec {
        config::font_spec_for(&self.prefs, Some(self.tview()))
    }

    /// 使用すべきフォントが現在と異なる場合(タイプ切替・タイプ別設定変更時)、`set_font` で変更する。
    /// サイズ変更時は新サイズを拡大縮小基準とする。名前のみ変更時は現在サイズ(拡大縮小中ならそのサイズ)を維持する。
    /// 変更時は true(`set_font` が再計算・再描画まで実行)
    pub(crate) fn apply_type_font(&mut self) -> bool {
        let Some(gfx) = self.gfx.as_ref() else {
            return false;
        };
        let wanted = self.wanted_font();
        let families_changed = gfx.font.families != wanted.families;
        let current_pt = gfx.font.size_pt;
        match plan_font(
            self.base_font_pt,
            wanted.size_pt,
            families_changed,
            current_pt,
        ) {
            FontPlan::Apply { size_pt, new_base } => {
                if let Some(base) = new_base {
                    self.base_font_pt = base;
                }
                self.set_font(FontSpec { size_pt, ..wanted });
                true
            }
            FontPlan::Keep => false,
        }
    }

    /// タイプの文字間隔・行間隔(論理ピクセル)を表示スケール倍の物理ピクセルにして本文へ適用する。
    /// 変化時は true(描画層の行間隔を更新。表示行の再計算・再描画は呼び出し側。`sync_wrap` から呼ぶ)
    pub(crate) fn sync_spacing(&mut self) -> bool {
        let view = self.tview();
        let (char_logical, line_logical) = (view.char_spacing, view.line_spacing);
        let Some(gfx) = self.gfx.as_mut() else {
            return false;
        };
        let want = (
            scaled_px(char_logical, gfx.scale),
            scaled_px(line_logical, gfx.scale),
        );
        if gfx.spacing == want {
            return false;
        }
        if let Err(e) = gfx.renderer.set_line_spacing(want.1) {
            self.report(format!("行の間隔を変えられない(前の間隔で続ける): {e}"));
            return false;
        }
        gfx.spacing = want;
        true
    }

    /// フォント(名前候補とサイズ)を変更する。設定変更やフォント設定ダイアログでの選択時に使用。
    /// 処理は `set_font_size` と同様(1 桁幅の整数化、メトリクス・あいまい幅の再計測、表示行再計算)。
    /// 失敗時は前回フォントを維持する
    pub(crate) fn set_font(&mut self, font: FontSpec) {
        // 戻りは、替えたとき true、替えなかったとき false
        let result = (|| -> Result<bool, String> {
            let gfx = self.gfx.as_mut().ok_or("描画層が無い")?;
            if font.families == gfx.font.families && (font.size_pt - gfx.font.size_pt).abs() < 0.001
            {
                return Ok(false);
            }
            let (old_font, scale) = (gfx.font.clone(), gfx.scale);
            gfx.renderer
                .set_font(&font, scale)
                .map_err(|e| e.to_string())?;
            let metrics = match gfx.measurer.metrics(&font, scale) {
                Ok(m) => m,
                Err(e) => {
                    // 描画層を前のフォントに戻す
                    let _ = gfx.renderer.set_font(&old_font, scale);
                    return Err(e.to_string());
                }
            };
            gfx.metrics = metrics;
            gfx.font = font;
            Ok(true)
        })();
        match result {
            Ok(false) => {}
            Ok(true) => {
                // あいまい幅はフォント決定時に再計測する。桁そろえ幅はあいまい幅変化時のみ再決定する。
                // 長い行の区間も桁計算(あいまい幅)変化時のみ再構築する(本文長に比例するコスト)
                let change = self.refresh_columns(AlignPlan::OnWidthChange);
                if change.plain {
                    let cfg = self.segment_config();
                    self.editor.doc.buffer.set_segments(cfg);
                }
                // ツールバー検索ボックス幅は 1 桁幅で決まる
                self.sync_top_band();
                // 桁幅が変わるため表示行(右端折り返し桁を含む)を再計算する
                self.rewrap();
                self.clamp_viewport();
                self.relayout_panel();
                self.paint_all();
            }
            Err(e) => self.report(format!("フォントを変えられない(前のフォントで続ける): {e}")),
        }
    }

    // ---- 設定の読み直し ----

    /// 保存ファイル `saved` が設定ファイルなら再読込して即時適用する(直接編集の即時反映用)。
    /// 読込エラーがあれば起動時と同様の通知を表示する
    pub(crate) fn reload_settings_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        let path = loc.settings_path();
        if !reppuu_config::same_file(saved, &path) {
            return;
        }
        let loaded = reppuu_config::load_settings(&loc);
        if let Some(text) = config::settings_problem_text(&path, &loaded.problems) {
            self.notices.push(Notice::Message(text));
        }
        let prefs = Prefs::with_types(&loaded.settings, self.prefs.types.clone());
        self.settings_values = loaded.settings;
        self.apply_prefs(prefs);
        // ファイルツリー設定は `Prefs` 外にあるため、`apply_prefs` が早期 return しても反映されるようここでも同期確認する
        self.file_tree_sync(false);
        self.settings_changed();
    }

    /// 保存ファイル `saved` がタイプ別設定ファイルなら再読込して即時適用する。
    /// 読込エラーがあれば起動時と同様の通知を表示する
    pub(crate) fn reload_types_if_config(&mut self, saved: &Path) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        if !reppuu_config::same_file(saved, &loc.types_path()) {
            return;
        }
        self.reload_types();
    }

    /// タイプ別設定ファイルを再読込し、自ウィンドウおよび他全ウィンドウへ適用する
    pub(crate) fn reload_types(&mut self) {
        let Some(table) = self.read_types_table() else {
            return;
        };
        let prefs = Prefs::with_types(&self.settings_values, Arc::new(table));
        self.apply_prefs(prefs);
        self.settings_changed();
    }

    /// タイプ別設定ファイルを読み込んだテーブルを返す。読込エラーがあれば起動時と同様の通知を表示する。設定不使用時は None
    pub(crate) fn read_types_table(&mut self) -> Option<reppuu_syntax::TypeTable> {
        let loc = self.config_loc.clone()?;
        let path = loc.types_path();
        let loaded = reppuu_config::load_types(&loc);
        if let Some(text) = config::settings_problem_text(&path, &loaded.problems) {
            self.notices.push(Notice::Message(text));
        }
        Some(loaded.table())
    }

    /// 設定変更を他全ウィンドウへ配信するようハブに要求する(自ウィンドウは変更元で適用済み)
    pub(crate) fn settings_changed(&mut self) {
        self.requests.push(HubRequest::SettingsChanged {
            settings: Box::new(self.settings_values.clone()),
            prefs: Box::new(self.prefs.clone()),
        });
    }

    /// 他ウィンドウで変更された設定を適用する(ハブ経由。設定ファイルへの書き戻しは行わない)
    pub(crate) fn adopt_settings(&mut self, settings: reppuu_config::Settings, prefs: Prefs) {
        self.settings_values = settings;
        self.apply_prefs(prefs);
        // ファイルツリー設定は `Prefs` 外にあるためここで適用する(参照項目変化時に再構築)
        self.file_tree_sync(false);
    }

    /// 新しい設定値を適用する(変更された項目のみ)。
    /// フォント名・サイズも即時適用し、現在の拡大縮小は設定サイズ変更時のみ新サイズ(新基準)へ戻る。
    /// UI 言語は次回起動から反映(ここでは適用しない)
    pub(crate) fn apply_prefs(&mut self, new: Prefs) {
        let old_index = self.type_index();
        let old_type_id = self.doc_type.id.clone();
        let old = std::mem::replace(&mut self.prefs, new);
        if self.prefs == old {
            return;
        }
        if old.vista_dialog != self.prefs.vista_dialog {
            reppuu_platform_win::set_classic_dialog(!self.prefs.vista_dialog);
        }
        let old_view = old.view(old_index).clone();
        let prefs = self.prefs.clone();
        // 共通設定の選択カウント方式変更時はウィンドウ固有の切替を解除し設定値へ戻す
        if old.status.selection_bytes != prefs.status.selection_bytes {
            self.selection_bytes_override = None;
        }
        // 外部変更監視のオン/オフ変更
        if old.watch_updates != prefs.watch_updates {
            self.watch_setting_changed();
        }
        // 排他制御設定の変更: 開いている文書へ再適用(ロック再取得・解放)
        if old.share_mode != prefs.share_mode {
            self.lock_refresh();
        }
        // 上書き禁止時の編集可否設定
        if old.uneditable_if_unwritable != prefs.uneditable_if_unwritable {
            self.sync_read_only();
        }
        // 正規表現ライブラリ設定の変更(共有状態へ適用。他ウィンドウ適用済みなら無変化)
        if old.regex_library != prefs.regex_library {
            self.regex_lib
                .borrow_mut()
                .set_setting(&prefs.regex_library);
        }
        // MIGEMO 設定(DLL・辞書フォルダー)の変更(既開辞書を破棄。他ウィンドウ適用済みなら無変化)
        if (&old.migemo_dll, &old.migemo_dict) != (&prefs.migemo_dll, &prefs.migemo_dict) {
            self.migemo
                .borrow_mut()
                .set_settings(&prefs.migemo_dll, &prefs.migemo_dict);
        }
        // 自動保存設定の変更時は間隔計測をリセットする
        if (old.autosave, old.autosave_minutes) != (prefs.autosave, prefs.autosave_minutes) {
            self.autosave_rebase();
        }
        // アウトラインウィンドウのチェック状態・並び設定の変更: 開いているウィンドウへ反映し、並び・空行設定変更時は再表示
        // (設定ダイアログ・他ウィンドウ・設定ファイル再読込のいずれでも共通)
        let (old_checks, new_checks) = (outline_checks_of(&old), outline_checks_of(&prefs));
        if old_checks != new_checks {
            self.outline_win.set_checks(new_checks);
            if old_checks.sort_by_name != new_checks.sort_by_name {
                self.refresh_outline_window();
            }
            if old_checks.ignore_blank != new_checks.ignore_blank {
                self.refresh_bookmark_list();
            }
        }
        // 復元用データ書き出しをオフにしたら既存データを削除する(オン時は次の編集から書き出し)
        if old.recovery != prefs.recovery {
            self.recovery_setting_changed();
        }
        // 最近使ったファイル・フォルダー表示件数の変更時はメニューを再構築する
        if (old.history_max_files, old.history_max_folders)
            != (prefs.history_max_files, prefs.history_max_folders)
        {
            self.history_changed();
        }
        if old.no_move_on_activate != prefs.no_move_on_activate {
            self.menu_host
                .set_mark_activate_click(prefs.no_move_on_activate);
        }
        // スムーススクロールをオフにしたら残量を即時消化して停止する
        if old.scroll_smooth && !prefs.scroll_smooth {
            self.smooth_finish();
        }
        // アクセスキー表記方式またはアイコン有無が変わったときメニューバーを再構築する
        if (old.menu_access_key_parentheses, old.menu_icon)
            != (prefs.menu_access_key_parentheses, prefs.menu_icon)
        {
            self.rebuild_menu();
        }
        // お気に入りマークがアイコンか「★」か変わるため最近使った項目を再構築する
        if old.menu_icon != prefs.menu_icon {
            self.menu_recent_rev = None;
        }
        self.refresh_theme();
        // タイプ表が変わった可能性があるため現在文書のタイプを再判定し、その設定値を適用する
        self.refresh_doc_type();
        let new_view = self.tview().clone();
        self.sync_type_values();
        // 文書アイコン設定・タイプの変更時
        self.sync_window_icon();
        // 折り返し設定変更時は現文書も設定値へ戻す(Ctrl+Alt+X/S/W の一時切替は設定同一なら維持)
        if old_type_id != self.doc_type.id
            || (old_view.wrap_mode, old_view.wrap_column)
                != (new_view.wrap_mode, new_view.wrap_column)
        {
            self.wrap_mode = self.default_wrap;
        }
        // 見出し行固定はタイプ設定値変更時のみ設定へ合わせる(現文書限りの切替は同一なら維持)
        if old_type_id != self.doc_type.id || old_view.csv_header != new_view.csv_header {
            self.table_type_changed();
        }
        self.indent_redetect();
        self.editor.set_move_options(prefs.move_options());
        self.editor.set_edit_options(prefs.edit_options());
        // ツールバー・ステータスバー表示設定の変更(設定ファイル保存後の再読込時)
        // (折り返し・検索ボックス設定変更時もバー高が変わる)
        if (
            old.toolbar,
            old.status_bar,
            old.toolbar_wrap,
            old.toolbar_search_box,
        ) != (
            prefs.toolbar,
            prefs.status_bar,
            prefs.toolbar_wrap,
            prefs.toolbar_search_box,
        ) {
            self.toolbar_visibility_changed();
        }
        // ファンクションキーバー設定の変更(表示切替・配置・グループボタン数)。
        // 領域の再計算と再描画は後続の共通処理で行う
        if (
            old.function_keys,
            old.function_keys_bottom,
            old.function_keys_group,
        ) != (
            prefs.function_keys,
            prefs.function_keys_bottom,
            prefs.function_keys_group,
        ) {
            self.function_keys_reset();
            self.sync_top_band();
        }
        // ミニマップ設定(表示・幅)の変更。折り返し再計算と再描画は後続の共通処理で行う
        if (old.minimap, old.minimap_width) != (prefs.minimap, prefs.minimap_width) {
            self.minimap_reset();
        }
        // 色・タイプ設定変更の可能性に備えキャッシュ行を再構築する
        self.minimap_invalidate();
        // タブバー設定の変更(表示切替・配置・多段・アイコン・閉じるボタン等)
        if old.tab != prefs.tab {
            self.tabbar_prefs_changed();
        }
        // ファイル名簡易表示設定の変更: 最近使ったファイル・フォルダーとウィンドウ一覧メニューを再構築する
        let names_changed =
            (&old.name_replace, old.path_ellipsis) != (&prefs.name_replace, prefs.path_ellipsis);
        if names_changed {
            self.menu_recent_rev = None;
            self.window_menu_dirty = true;
        }
        // タイトル・タブ文字書式、日時書式の変更時
        let formats_changed = (&old.title_active, &old.title_inactive, &old.tab_title)
            != (&prefs.title_active, &prefs.title_inactive, &prefs.tab_title)
            || (&old.date_format, &old.time_format) != (&prefs.date_format, &prefs.time_format);
        if names_changed || formats_changed {
            self.update_title();
            self.tabs_changed();
        }
        // タブフォント変更時
        if (&old.tab_font_face, old.tab_font_size_pt)
            != (&prefs.tab_font_face, prefs.tab_font_size_pt)
        {
            self.apply_tab_font();
        }
        // キーワードヘルプのフォント変更時(表示中ポップアップはサイズが合わなくなるため閉じる)
        if (&old.keyword_help_font_face, old.keyword_help_font_size_pt)
            != (
                &prefs.keyword_help_font_face,
                prefs.keyword_help_font_size_pt,
            )
        {
            self.send_keyword_help_font();
            self.keyhelp_hide();
        }
        // フォント: 名前候補またはサイズ変更時。名前のみ変更時は現在サイズ(拡大縮小中ならそのサイズ)を維持し、
        // サイズ変更時は新サイズを基準とする。桁計算(タブ幅・あいまい幅)もここで再構築する
        // (タイプ別フォントを含めた実使用フォントは `apply_type_font` が決定する)
        if !self.apply_type_font()
            && (old_view.tab_width != new_view.tab_width
                || old_view.tsv_mode != new_view.tsv_mode
                || old.ambiguous != prefs.ambiguous)
        {
            self.rebuild_columns(AlignPlan::Decide);
        }
        // ルーラー・スクロール境界・折り返し方式の変化に合わせ、表示行と表示位置を更新して再描画する
        self.sync_wrap();
        self.clamp_viewport();
        self.relayout_panel();
        self.ensure_caret_visible();
        // タイプ設定変更時: ファイルツリーが参照する項目が変わっていれば再構築する
        self.file_tree_sync(false);
        self.paint_all();
    }

    // ---- テーマ ----

    /// 使用テーマとパレットを再決定し、ウィンドウ(タイトルバー)と OS コントロールへ適用する。
    /// テーマまたはパレット変化時は true(再描画は呼び出し側)。「OS に従う」時はウィンドウから OS モードを再取得する
    pub(crate) fn refresh_theme(&mut self) -> bool {
        let setting = self.prefs.theme;
        if let Some(window) = &self.window {
            let wanted = match setting {
                config::ThemeSetting::Auto => None,
                config::ThemeSetting::Light => Some(WinTheme::Light),
                config::ThemeSetting::Dark => Some(WinTheme::Dark),
            };
            // タイトルバーは設定種別が変わったときのみ更新する
            if self.title_theme != Some(wanted) {
                window.set_theme(wanted);
                self.title_theme = Some(wanted);
            }
            if setting == config::ThemeSetting::Auto {
                match window.theme() {
                    Some(t) => self.system_dark = t == WinTheme::Dark,
                    None => {
                        if let Some(dark) = self.settings.prefers_dark() {
                            self.system_dark = dark;
                        }
                    }
                }
            }
        }
        let theme = self.prefs.theme.resolve(self.system_dark);
        let palette = palette_of(&self.prefs, self.system_dark);
        let changed = theme != self.theme || palette != self.palette;
        if changed {
            // ミニマップの帯色はパレット由来のため再構築する。背景画像も本文背景色と再合成する
            self.minimap_invalidate();
            self.bg_dirty = true;
        }
        self.theme = theme;
        self.palette = palette;
        self.apply_os_theme();
        // 差し替え画像にダーク用バリエーションがある場合があるためツールバー構成とバー高を再調整する
        if changed && self.toolbar_visible() && !iconfiles::names().is_empty() {
            self.sync_top_band();
        }
        changed
    }

    /// OS コントロール(メニュー・ツールチップ・アウトラインウィンドウ・烈風ダイアログ・ウィンドウ背景)へ現在テーマを適用する
    fn apply_os_theme(&mut self) {
        let dark = self.theme == Theme::Dark;
        self.ui_theme.set_dark(dark.then_some(&self.palette));
        if let Some(window) = &self.window {
            let native = native(window);
            self.ui_theme
                .set_window_background(native, self.palette.text.bg);
            self.menu_host.apply_theme(native);
        }
        self.tooltip.apply_theme();
        self.outline_win.apply_theme();
    }

    /// 現在タイプの値(ルーラー・記号・既定折り返し)をウィンドウ状態へ反映する
    pub(crate) fn sync_type_values(&mut self) {
        // 背景画像は次回描画前に再決定する
        self.bg_dirty = true;
        let view = self.tview().clone();
        self.ruler = view.ruler;
        self.symbols = view.symbols;
        self.guides = view.guides;
        self.default_wrap = view.resolve_wrap(view.wrap_mode);
        // タイプにより行番号最小桁数が変わるため桁数も再調整する(読込中は縮小しない)
        self.digits = self.wanted_digits();
    }

    /// 現在文書(読込中は推定行数)とタイプの最小桁数から算出される行番号桁数。読込中は縮小しない
    /// (表示行単位で番号を出す場合は推定値を含む表示行数から算出する)
    pub(crate) fn wanted_digits(&self) -> usize {
        let min = self.tview().line_number_digits;
        let doc = &self.editor.doc;
        if doc.is_loading() {
            self.digits
                .max(gutter_digits(self.digits_basis(doc.estimated_lines()), min))
        } else {
            gutter_digits(self.digits_basis(doc.buffer.len_lines()), min)
        }
    }

    /// 行番号を表示行ごとに出すか(折り返し有効かつタイプの行番号単位が表示行のとき)
    pub(crate) fn row_numbers(&self) -> bool {
        self.rows.spec().is_on() && self.tview().line_number_unit == config::LineNumberUnit::Row
    }

    /// 行番号桁数の算出基準行数。表示行単位時は表示行数(推定含む)と論理行数の大きい方
    fn digits_basis(&self, logical: usize) -> usize {
        if self.row_numbers() {
            let rows = usize::try_from(self.rows.total_rows().value).unwrap_or(usize::MAX);
            logical.max(rows)
        } else {
            logical
        }
    }

    /// 行数・表示行数変化時の行番号桁数。右端折り返し＋表示行番号時は増加方向のみ変更する
    /// (桁数変化→本文幅・折り返し桁変化→再計算→桁数再変化の振動を防止するため。縮小は `wanted_digits` 再算出時のみ)
    pub(crate) fn grown_digits(&self) -> usize {
        let grow_only = self.row_numbers() && matches!(self.wrap_mode, config::WrapMode::Window);
        next_digits(self.digits, self.wanted_digits(), grow_only)
    }

    // ---- 折り返し ----

    /// 現在の折り返し指定。右端折り返しは本文領域に完全に収まる桁数から改行記号 1 桁を引いた値(最小 10)
    pub(crate) fn wrap_spec(&self) -> WrapSpec {
        match self.wrap_mode {
            config::WrapMode::None => WrapSpec::OFF,
            config::WrapMode::Column(c) => WrapSpec::cols(c),
            // 分割時は本文幅が最も狭いペインに合わせる
            config::WrapMode::Window => {
                let hang_margin = self.tview().hang_margin;
                self.narrowest_pane_cols().map_or(WrapSpec::OFF, |cols| {
                    config::window_wrap_spec_with(cols, hang_margin)
                })
            }
        }
    }

    /// 表示行表・エディタ・横スクロール範囲に適用する折り返しルールを現在タイプの値で更新し、表を再構築する。
    /// ルールの変更箇所をここ(`rewrap` と文書切替時)に一元化することで、計算・描画・キャレット・マウス・編集間で常に整合を保つ
    fn reset_rows(&mut self, spec: WrapSpec) {
        let view = self.tview();
        let (rules, hang_margin) = (view.wrap_rules.clone(), view.hang_margin);
        let lines = self.editor.doc.buffer.len_lines();
        self.editor.set_wrap_rules(rules.clone());
        self.hang_margin = hang_margin;
        self.rows.reset_with(spec, rules, lines);
        // 表示行の再計算になるためミニマップキャッシュも再構築する
        self.minimap_invalidate();
    }

    /// スクロール位置上限。折り返し有効時は長い行を走査せず推定する
    pub(crate) fn view_limits(&self, geo: &Geometry) -> ViewLimits {
        let spec = self.rows.spec();
        match self.gfx.as_ref() {
            Some(g) if spec.is_on() => {
                let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &g.columns, spec)
                    .with_rules(self.rows.rules());
                limits_wrapped(&self.editor.doc, geo, self.max_cols, &layout)
            }
            _ => limits(&self.editor.doc, geo, self.max_cols),
        }
    }

    /// 横スクロール範囲(`max_cols`)を折り返し方式に合わせる。
    /// 指定桁折り返しは折り返し桁 + 1(改行記号分)固定、右端折り返しは横スクロールなし、折り返しなし時は表示行から算出
    fn sync_max_cols(&mut self) {
        self.max_cols =
            config::wrap_scroll_cols_with(self.wrap_mode, self.rows.spec(), self.hang_margin)
                .unwrap_or(0);
    }

    /// 折り返し指定・ルールが現在の表と異なれば(右端折り返しでのリサイズ、タイプ設定変更等)表を再構築する。変化時は true
    pub(crate) fn sync_wrap(&mut self) -> bool {
        // 文字間隔・行間隔変化時は桁幅が変わるため表示行を再計算する
        let spacing_changed = self.sync_spacing();
        let view = self.tview();
        if !spacing_changed
            && self.wrap_spec() == self.rows.spec()
            && view.wrap_rules == *self.rows.rules()
            && view.hang_margin == self.hang_margin
        {
            return false;
        }
        self.rewrap();
        true
    }

    /// 先頭表示行の本文先頭からのバイト位置(上余白位置を表示中は None)
    pub(crate) fn viewport_top_byte(&self) -> Option<usize> {
        let (g, pad) = (self.gfx.as_ref()?, self.pad_applied);
        let vp = self.viewport;
        (vp.top_line >= pad).then(|| {
            RowLayout::new(&self.editor.doc.buffer, &g.columns, self.rows.spec())
                .with_rules(self.rows.rules())
                .row_range(RowRef {
                    line: vp.top_line - pad,
                    row: vp.top_row,
                })
                .start
        })
    }

    /// 先頭表示行を本文位置 `byte` を含む表示行へ設定する(現在の折り返し上で再算出)。再描画は呼び出し側
    pub(crate) fn set_viewport_top_byte(&mut self, byte: usize) {
        let pad = self.pad_applied;
        let Some(g) = self.gfx.as_ref() else { return };
        let (r, _) = RowLayout::new(&self.editor.doc.buffer, &g.columns, self.rows.spec())
            .with_rules(self.rows.rules())
            .locate(byte, false);
        self.viewport.top_line = r.line + pad;
        self.viewport.top_row = r.row;
    }

    /// 折り返し指定(方式・桁・タブ幅・フォント等)の変更に伴い表示行表を再構築する。
    /// 先頭表示行は本文位置を保って新しい折り返し上で再算出する。再描画は呼び出し側
    pub(crate) fn rewrap(&mut self) {
        self.cancel_row_job();
        let new_spec = self.wrap_spec();
        // 先頭表示行の本文位置(上余白表示中は None)を旧折り返し上で取得する
        let top_byte = self.viewport_top_byte();
        // 他ペインの先頭表示行も同様に本文位置を維持する
        let other_bytes: Vec<(usize, Option<usize>)> = self
            .other_numbers()
            .into_iter()
            .map(|n| (n, self.on_pane(n, |w| w.viewport_top_byte()).flatten()))
            .collect();
        self.reset_rows(new_spec);
        self.sync_max_cols();
        if let Some(byte) = top_byte {
            self.set_viewport_top_byte(byte);
        } else {
            self.viewport.top_row = 0;
        }
        for (n, byte) in other_bytes {
            self.on_pane(n, |w| match byte {
                Some(byte) => w.set_viewport_top_byte(byte),
                None => w.viewport.top_row = 0,
            });
        }
        self.clamp_viewport();
        self.kick_row_job();
    }

    /// 折り返し方式を切り替える(Ctrl+Alt+X/S/W)。現在の文書限りの切替で設定には保存しない
    pub(crate) fn set_wrap_mode(&mut self, mode: config::WrapMode) {
        // 指定桁が「設定の折り返し桁を使用」フラグの場合は設定値へ解決する
        let mode = self.tview().resolve_wrap(mode);
        if self.wrap_mode == mode {
            return;
        }
        self.wrap_mode = mode;
        self.rewrap();
        // 表示行単位で行番号を出す場合、折り返し方式変更で行番号桁数が変わる(再算出。右端幅も変化する)
        let digits = self.wanted_digits();
        if digits != self.digits {
            self.digits = digits;
            self.sync_wrap();
        }
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 描画時に渡す折り返し指定とテーブル
    pub(crate) fn wrap_view(&self) -> WrapView<'_> {
        let spec = self.rows.spec();
        if spec.is_on() {
            WrapView::new(spec, &self.rows).with_row_numbers(self.row_numbers())
        } else {
            WrapView::off()
        }
    }

    /// DPI 変更処理(異 DPI モニターへの移動時を含む)。フォントを再生成して再描画する。
    /// あいまい幅テーブルはフォント本来のサイズで計測済みのため再構築しない
    fn on_scale_changed(&mut self, scale: f64) {
        if let Some(w) = &self.window {
            // 新倍率に合うサイズで再読込する。アプリアイコンへ戻るため文書アイコンを再適用する
            self.apply_app_icon(w);
            self.sync_window_icon();
        }
        let Some(gfx) = &mut self.gfx else { return };
        // 再生成失敗時は前回フォントを維持する(メトリクスは描画層成功後にのみ差し替える)
        let result = gfx.measurer.metrics(&gfx.font, scale).and_then(|metrics| {
            if gfx.size.width > 0 && gfx.size.height > 0 {
                gfx.renderer.resize(gfx.size, scale)?;
            }
            Ok(metrics)
        });
        match result {
            Ok(metrics) => {
                gfx.scale = scale;
                gfx.metrics = metrics;
            }
            Err(e) => self.report(format!("スケール変更に失敗(前のフォントで続ける): {e}")),
        }
        // ツールバー・ファンクションキーバー・タブバーの高さは表示スケールで変化する
        self.sync_function_keys_font();
        self.sync_tabbar();
        self.sync_top_band();
        // 桁幅変化に伴い右端折り返し時の折り返し桁も変わる
        self.sync_wrap();
        self.clamp_viewport();
        self.relayout_panel();
        self.paint_all();
    }

    /// 次回の起床予定時刻のうち最も早いもの
    fn next_wakeup(&self) -> Option<Instant> {
        // 再描画残量(時間予算で分割した分)があれば即座に続きを描画する
        let pending = (!self.pending.is_empty()).then(|| {
            if self.paint_backlog {
                Instant::now()
            } else {
                self.last_paint + PROGRESS_INTERVAL
            }
        });
        [
            self.next_blink,
            self.autoscroll_due(),
            self.smooth_due(),
            pending,
            self.bg_tick,
            self.diff_tick,
            self.filter_tick,
            self.grep
                .as_ref()
                .map(crate::grep_ui::GrepRun::next_progress),
            self.watch_next_wakeup(),
            self.recovery_next_wakeup(),
            self.autosave_next_wakeup(),
            self.selcount.next_wakeup(),
            self.keyhelp_next_wakeup(),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

// ---- ハブ(`hub.rs`)から呼ばれるウィンドウ単位イベント処理 ----

impl Win {
    /// ユーザー操作・OS イベント(`WindowEvent`)をこのウィンドウへ適用する
    pub(crate) fn on_window_event(&mut self, event: WindowEvent) {
        // キーマクロ実行中は Esc 以外の入力を無視する(Esc で実行停止)
        if self.macro_blocks_event(&event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.on_window_close_button(),
            WindowEvent::Resized(size) => self.on_resized(size.width, size.height),
            WindowEvent::Moved(pos) => self.remember_window_pos((pos.x, pos.y)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.on_scale_changed(scale_factor);
            }
            // OS からの再描画要求(隠れていた領域の露出等)は範囲不明のため全体を描画する
            WindowEvent::RedrawRequested => {
                self.paint_all();
                // ウィンドウが表示済みとなったため、保留中のエラーや確認を表示してよい
                self.notices.set_ready();
            }
            // ドロップされたパスは winit が 1 件ずつ別イベントで送るため溜め、イベント処理後に一括処理する
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                // ファンクションキーバーは押下中の修飾キーに応じた機能名を表示する
                self.sync_function_keys();
            }
            WindowEvent::Focused(focused) => self.on_focus(focused),
            // OS アプリモードの切替(「OS に従う」時は即座に追従)
            WindowEvent::ThemeChanged(theme) => {
                self.system_dark = theme == WinTheme::Dark;
                if self.refresh_theme() {
                    self.paint_all();
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // 解放キー、フォーカス遷移時に winit が合成したキー、IME 変換中のキーは入力扱いしない
                if !accepts_key(
                    event.state == ElementState::Pressed,
                    is_synthetic,
                    self.preedit.is_some()
                        || self.panel_composing
                        || self.search_box_composing()
                        || self.isearch_composing()
                        || self.cell_composing(),
                ) {
                    return;
                }
                // タブドラッグ中の Esc はドラッグをキャンセルする(解放時も何もしない)
                if self.tabbar.dragging()
                    && matches!(
                        event.logical_key,
                        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    )
                {
                    self.tabbar.cancel_drag();
                    self.mouse_capture.release();
                    self.repaint_tabbar();
                    return;
                }
                // ドラッグ&ドロップ中の Esc はキャンセル
                if matches!(
                    event.logical_key,
                    winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                ) && self.dnd_cancel()
                {
                    return;
                }
                // オートスクロール中のキー入力はオートスクロールを終了する(Esc は終了のみ)。
                // オートスクロール割り当てキーはコマンド側で終了する(終了直後の再開始を防止)
                if !self.key_is_auto_scroll(&event)
                    && self.end_auto_scroll()
                    && matches!(
                        event.logical_key,
                        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    )
                {
                    return;
                }
                self.on_keyboard(&event);
            }
            WindowEvent::Ime(ime) => self.on_ime(ime),
            WindowEvent::MouseWheel { delta, .. } => self.on_wheel(delta),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_in_window = true;
                self.on_mouse_move(position);
            }
            WindowEvent::CursorEntered { .. } => self.cursor_in_window = true,
            WindowEvent::CursorLeft { .. } => {
                self.cursor_in_window = false;
                self.toolbar_cursor_left();
                self.tabbar_cursor_left();
                self.function_keys_cursor_left();
                self.minimap_cursor_left();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                // オートスクロール中のクリックはオートスクロール終了のみ
                ElementState::Pressed => {
                    // ウィンドウアクティブ化押下フラグはいずれの押下でも消費して消す(次回押下に残さない)
                    let activating = self.menu_host.take_activate_click();
                    self.ignored_press = false;
                    if !self.end_auto_scroll() {
                        if ignores_activating_press(activating, self.mouse_in_text_area()) {
                            // 設定「アクティブ化のクリックではカーソルを移動しない」: 解放まで無視する
                            self.ignored_press = true;
                        } else {
                            self.on_mouse_press();
                        }
                    }
                }
                ElementState::Released => {
                    if !std::mem::take(&mut self.ignored_press) {
                        self.on_mouse_release();
                    }
                }
            },
            // 中ボタン: オートスクロール(本文上で開始、動作中の再押下で終了)
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } => {
                self.record_button(MouseButton::Middle, true);
                self.on_middle_press();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Middle,
                ..
            } => {
                self.record_button(MouseButton::Middle, false);
                self.on_middle_release();
            }
            // サイドボタンはホイール組み合わせ判定用に押下状態を保持する。割り当てがあれば押下時に実行
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Back | MouseButton::Forward),
                ..
            } => {
                self.record_button(button, state == ElementState::Pressed);
                if state == ElementState::Pressed {
                    self.on_side_press(button);
                }
            }
            // 右ボタンは押下時に本文キャレットを合わせ、解放時にメニューを表示する(Windows の慣習)
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                if !self.end_auto_scroll() {
                    self.on_right_press();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } => self.on_right_release(),
            _ => {}
        }
    }

    /// これまでに積んだ通知の累計数(表示しても減らない)
    pub(crate) fn notices_pushed(&self) -> u64 {
        self.notices.pushed()
    }

    /// 通知(エラー・確認・メニュー・ダイアログ)が表示可能か(ウィンドウ初回表示前は不可)
    pub(crate) fn has_notices(&self) -> bool {
        self.notices.has_ready() && !self.windows.is_empty()
    }

    /// 未処理通知が溜まっているのに初回再描画未受信(`ready` でない)のため表示できない状態か。
    /// 非表示ウィンドウは再描画通知を受け取らないため、表示させるまで永久に表示できない。ハブが表示トリガーに使う
    pub(crate) fn notices_wait_for_show(&self) -> bool {
        self.notices.is_pending() && !self.notices.has_ready() && !self.windows.is_empty()
    }

    /// タイトルバーの閉じるボタン・Alt+F4。グループ化時は設定 `close_one` がオフならグループ全体、
    /// オンなら現在タブのみを閉じる(ハブへ要求)。非グループ化時はこのウィンドウを閉じる
    fn on_window_close_button(&mut self) {
        // キーマクロ実行中に閉じる操作を行ったら実行を停止する
        self.macro_stop_on_close();
        // セル入力欄が開いていれば閉じる前に確定する(確定失敗時は閉じない)
        if !self.table_commit() {
            return;
        }
        if self.group_info.grouping {
            let scope = crate::groups::window_close_scope(self.prefs.tab.close_one);
            self.requests.push(HubRequest::CloseScope {
                scope,
                subject: self.key,
            });
        } else {
            self.on_close_requested();
        }
    }

    /// 閉じる前に保存確認が必要か(本文変更、または文字コードのみ変更フラグあり)
    pub(crate) fn needs_save_confirm(&self) -> bool {
        let doc = &self.editor.doc;
        doc.modified || doc.charset_changed
    }

    /// 未保存の入力があるか(`needs_save_confirm` に加え、表のセル入力欄が開いている場合を含む)。
    /// 外部変更通知・Grep 置換への「変更あり」判定・Grep 置換後の再読込判定に使用
    pub(crate) fn has_unsaved_input(&self) -> bool {
        self.needs_save_confirm() || self.table.edit.is_some()
    }

    /// 閉じる・無題化前に保存確認を出すか(`needs_save_confirm` に加え、設定「Grep の結果を閉じるとき確認」がオンで
    /// 無題の Grep 結果ウィンドウの場合を含む)
    pub(crate) fn needs_close_confirm(&self) -> bool {
        let doc = &self.editor.doc;
        close_confirm_needed(
            doc.modified || doc.charset_changed,
            self.is_result_window() && doc.path.is_none(),
            self.prefs.grep_confirm_on_close,
        )
    }

    /// クローズ処理中か(確認通知待ち・保存完了待ち・クローズ確定済み)。
    /// クローズ要求後にこれが false なら確認でキャンセルされたことを示す
    pub(crate) fn close_pending(&self) -> bool {
        self.notices.is_pending() || self.saver.is_some() || self.exit_requested
    }

    /// イベント処理後の定例処理(メニュー/ツールバー同期・点滅・自動スクロール・バックグラウンド進捗・保留再描画・
    /// アウトラインウィンドウ継続処理)。次回起床予定に応じた `ControlFlow` を返す
    pub(crate) fn tick(&mut self, now: Instant) -> ControlFlow {
        // 整列操作によるサイズ変更通知の配信が終わったためガードフラグを解除する
        self.arrange_guard.end_turn();
        // イベント処理後のメニュー状態変化を反映する
        self.sync_menu();
        self.sync_drag_file();
        self.sync_toolbar();
        self.sync_function_keys();
        // IME 再変換: 確定範囲があれば選択し、渡す文字列を現在の選択に同期する
        self.poll_reconvert_target();
        self.sync_reconvert_text();
        self.drop_stale_next_match();
        self.sync_drop_accepting();
        self.blink_tick(now);
        self.autoscroll_tick(now);
        self.smooth_tick(now);
        self.bg_progress_tick(now);
        self.diff_progress_tick(now);
        self.filter_progress_tick(now);
        self.grep_progress_tick(now);
        self.watch_tick(now);
        self.recovery_tick(now);
        self.autosave_tick(now);
        self.selcount_tick(now);
        self.keyhelp_tick(now);
        self.sync_title_caret();
        // 残量がなくなっていたら(他の再描画が消化済み)フラグを下ろす
        if self.paint_backlog && self.pending.is_empty() {
            self.paint_backlog = false;
        }
        if !self.pending.is_empty()
            && (self.paint_backlog || now >= self.last_paint + PROGRESS_INTERVAL)
        {
            self.flush_pending();
        }
        // アウトラインウィンドウで大きなツリーを分割投入・削除する継続処理を 1 回分進める。
        // 残量がある間はイベントループを待機させない(OS タイマーを使わずここで進めることで入力処理と交互に進む)
        let outline_more = self.outline_win.work();
        // 他ウィンドウで変更されたドッキング配置を適用し、アウトラインウィンドウへ配置先・ドッキング可能範囲を渡す
        self.dock_poll();
        // 継続処理がある間はポーリングし、何もないときは CPU を消費せず次の予定時刻(点滅・自動スクロール・保留再描画)まで待機する
        match self.next_wakeup() {
            _ if outline_more => ControlFlow::Poll,
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        }
    }

    /// クローズ前の後始末。現在文書の位置を履歴へ書き込み、アウトラインウィンドウをクローズ処理へ移行する
    /// (オーナーウィンドウ破棄で待機が発生しないよう先にオーナーから切り離す)。
    /// バックグラウンドの読込・保存・検索等は、この後 `Win` をドロップすると停止する
    pub(crate) fn finish_close(&mut self) {
        // キーマクロ記録中ウィンドウを閉じたら記録を終了する(ファイル保存)。実行中なら停止する
        let _ = self.end_macro_recording();
        self.macro_stop_on_close();
        self.recovery_close();
        self.leave_document();
        self.close_outline_window();
    }

    /// アウトラインウィンドウを取り出す(オーナー破棄後もクローズ継続処理を進めるため)。
    /// 残りのリソースは描画層 → ウィンドウの順でドロップされる
    pub(crate) fn into_outline_window(self) -> Box<dyn OutlineWindow> {
        self.outline_win
    }

    /// 前面に出して入力フォーカスを移す
    pub(crate) fn bring_to_front(&self) {
        self.main_ops.bring_to_front(self.owner());
    }

    /// モーダルダイアログに入る前に、表示中なら現在状態を描画し OS の無効領域と内部再描画フラグをクリアする。
    /// 再描画通知が残ったままモーダルループに入るとダイアログが表示されない恐れがあるため。描画実行時は true
    pub(crate) fn settle_for_modal(&mut self) -> bool {
        let owner = self.owner();
        let painted = self.main_ops.is_visible(owner);
        if painted {
            self.paint_all();
        }
        self.main_ops.validate_window(owner);
        painted
    }

    /// モーダルダイアログから復帰: 入る前にクリアした再描画を復旧する
    pub(crate) fn restore_after_modal(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// 他ウィンドウがダイアログを表示中、このウィンドウ(とアウトラインウィンドウ)の操作を抑止・解除する
    pub(crate) fn set_blocked(&mut self, blocked: bool) {
        self.main_ops.set_enabled(self.owner(), !blocked);
        self.outline_win.set_enabled(!blocked);
    }

    /// この文書のパス(無題・名前のない文書は None。読込中も保持)
    pub(crate) fn doc_path(&self) -> Option<&Path> {
        self.editor.doc.path.as_deref()
    }

    /// 空のウィンドウか(無題・未変更・文字コードのみ変更フラグなし・非読込中・非保存中。
    /// 表のセル入力欄が開いていれば空ではない。Grep 結果ウィンドウも空とはみなさない)
    pub(crate) fn is_empty_window(&self) -> bool {
        self.table.edit.is_none()
            && is_empty_state(
                &self.editor.doc,
                self.loader_idle(),
                self.saver.is_none(),
                self.result_title.is_some(),
            )
    }

    /// このウィンドウの情報(ウィンドウ一覧表示用)
    pub(crate) fn info(&self) -> WinInfo {
        WinInfo {
            key: self.key,
            path: self.doc_path().map(|p| p.to_string_lossy().into_owned()),
            modified: self.editor.doc.modified,
            result_title: self.result_title.clone(),
            output_window: self.output_window,
            view_mode: self.view_mode,
            read_only: self.lock.forbidden_for_title(),
            group: None,
            type_name: self.type_display_name(),
            untitled_no: self.untitled_number(),
            recovered: self.recovery.recovered,
            stamp: self.editor.doc.disk.as_ref().and_then(|d| d.modified),
            macro_recording: self.macro_recording,
        }
    }

    /// 全ウィンドウ情報を受け取る(変化があればメニューバーのウィンドウ一覧と最近使ったファイルの印を再構築する)
    pub(crate) fn set_windows(&mut self, infos: &[WinInfo]) {
        if self.windows == infos {
            return;
        }
        self.windows = infos.to_vec();
        self.window_menu_dirty = true;
        let paths: Vec<String> = infos.iter().filter_map(|i| i.path.clone()).collect();
        if self.open_paths != paths {
            self.open_paths = paths;
            self.menu_recent_rev = None;
        }
        // タブバーを更新する(他ウィンドウの文書変更時も自ウィンドウのタブバーを再描画する)
        self.tabs_changed();
    }

    /// メニューバーのウィンドウ一覧を変化時のみ再反映する(展開時の再構築は platform-win が行う)
    pub(crate) fn sync_window_menu(&mut self) {
        if !std::mem::take(&mut self.window_menu_dirty) {
            return;
        }
        let items = winlist::window_items(&self.windows, self.key, &self.name_style());
        self.menu_host.set_dynamic(winlist::SLOT_WINDOWS, items);
    }

    /// 「常に手前に表示」を切り替える(このウィンドウのみ。非永続)
    pub(crate) fn toggle_topmost(&mut self) {
        self.topmost = !self.topmost;
        self.main_ops.set_topmost(self.owner(), self.topmost);
    }

    /// `path` がいずれかのウィンドウで開いているファイルか(絶対パスの文字列比較。最近使ったファイルの印用)
    pub(crate) fn is_open_path(&self, path: &str) -> bool {
        self.open_paths
            .iter()
            .any(|p| reppuu_config::same_path(p, path))
    }

    /// ハブへの要求を取り出す
    pub(crate) fn take_requests(&mut self) -> Vec<HubRequest> {
        std::mem::take(&mut self.requests)
    }

    /// 通知(エラーメッセージボックス)を予約する(次回のイベント処理後に表示)
    pub(crate) fn push_error(&mut self, text: String) {
        self.notices.push(Notice::Error(text));
    }

    /// 通知を予約する(`push_error` の種別指定版)
    pub(crate) fn push_notice(&mut self, notice: Notice) {
        self.notices.push(notice);
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/app/tests.rs"]
mod tests;
