//! OS ごとに差し替える機能のトレイトと、描画命令リストの型。
//! OS に依存するコードは持たない。実装は platform-win などが行う。

mod cfhtml;
mod dock;
mod dragdrop;
mod drawlist;
mod extlib;
/// ファイルツリーのツリー操作(挿入・更新・削除・並べ替え・深さ調整・一括置換)関数群
pub mod filetree;
mod help;
mod history_parts;
mod image;
mod ime;
mod import_export;
mod instance;
mod outline;
mod palette;
mod process;
mod services;
mod settings_keys;
mod settings_mainmenu;
mod settings_menus;
mod settings_parts;
mod settings_search;
mod settings_toolbar;
mod shape;
mod sqlplus;
mod table_filter;
mod tag_dialogs;
mod tray;
mod types;

#[cfg(feature = "testkit")]
#[path = "../../../test/platform/testkit.rs"]
pub mod testkit;

pub use crate::cfhtml::cf_html;
pub use crate::dock::{
    DOCK_BAND_DIP, DOCK_BOUNDARY_DIP, DOCK_BUTTON_DIP, DOCK_BUTTON_GAP_DIP, DOCK_DEFAULT_ROW_DIP,
    DOCK_DEFAULT_SIDE_DIP, DOCK_DROP_RATIO, DOCK_MAX_DIP, DOCK_MIN_DIP, DOCK_PREVIEW_ALPHA,
    DockPlace, DockPlan, DockRanges, DockSide, DockedLayout, clamp_dock_size, dock_plan,
    dock_size_at, docked_layout, drop_side, float_menu_button_rect, float_rect_at,
};
pub use crate::dragdrop::{DragDrop, DragResult, DropEvent, DropKeys, DropPayload};
pub use crate::drawlist::{
    Caret, CaretShape, Cell, DrawItem, DrawList, GlyphKind, ImageLayer, TextSpan, UiFont,
};
pub use crate::extlib::{
    ExternalLibraries, LibraryError, MIGEMO_OP_NEST_IN, MIGEMO_OP_NEST_OUT, MIGEMO_OP_NEWLINE,
    MIGEMO_OP_OR, MIGEMO_OP_SELECT_IN, MIGEMO_OP_SELECT_OUT, MigemoDict, MigemoLibrary,
    MigemoOpenError, PatternId, RegexLibrary,
};
pub use crate::filetree::{
    FILE_TREE_ALL_FILES, FILE_TREE_CURRENT, FILE_TREE_FILE_MAX, FILE_TREE_FOLDER_MAX,
    FILE_TREE_SETTINGS_MAX, FileAttrs, FileTreeDialog, FileTreeDialogLabels, FileTreeDialogSpec,
    FileTreeDialogValues, FileTreeEditError, FileTreeHandlers, FileTreeImport, FileTreeItem,
    FileTreeKind, items_from_lines, items_to_lines, normalize_depths,
};
pub use crate::help::HelpViewer;
pub use crate::history_parts::{
    FAVORITE_MARK, HISTORY_TAB_COUNT, HistoryCommand, HistoryData, HistoryDialog, HistoryHandlers,
    HistoryReply, HistoryRow, HistoryTab, HistoryTexts, fill_tab_name, filter_cells, filter_rows,
    has_pattern_chars, missing_texts, picked_texts, source_row,
};
pub use crate::image::{
    BgBitmap, ICON_DISABLED_OPACITY, ICON_FULL_OPACITY, IMAGE_SIDE_MAX, ImageBuf, OPACITY_MAX,
    TILE_MIN_SIDE, Tile, blend_image, fit_image, fit_size, image_tiles,
};
pub use crate::ime::{
    IME_CMODE_ALPHANUMERIC, IME_CMODE_FULLSHAPE, IME_CMODE_KATAKANA, IME_CMODE_NATIVE, ImeMode,
    ImePlan, ImeSwitch, MetaEnv, ime_plan,
};
pub use crate::import_export::{
    ALL_FILES_PATTERN, ExchangeButtons, FixedFolder, ImportExportFiles, ImportReply, PartExchange,
    choose_export_file, choose_import_file,
};
pub use crate::instance::{
    Claim, INSTANCE_MESSAGE_MAX, InstanceChannel, InstanceListener, instance_pipe_name,
};
pub use crate::outline::{
    DockCommand, DockLabels, DockMenuState, FileTreeLayout, FileTreeNode, FileTreeNodeKind,
    OUTLINE_HEIGHT_RATIO, OUTLINE_MIN_HEIGHT_DIP, OUTLINE_MIN_WIDTH_DIP, OUTLINE_WIDTH_DIP,
    OutlineCell, OutlineChecks, OutlineContent, OutlineEvent, OutlineItem, OutlineLabels,
    OutlineLayout, OutlineOptions, OutlinePlacement, OutlineTab, OutlineWindow,
    TREE_SYNC_MAX_ITEMS, TabStrip, TreePlace, clamp_into_work, file_tree_layout,
    list_text_column_width, outline_initial_rect, outline_layout, place_in_work, remember_on_close,
    remembered_for_open, tab_strip, tree_delete_order, tree_in_one_go, tree_places,
};
pub use crate::palette::{COLOR_NAMES, ColorItem, ColorNames, Palette, SEARCH_COLORS, Theme, hex};
pub use crate::process::{
    ProcessControl, ProcessRun, ProcessRunner, ProcessSpec, program_candidates,
};
pub use crate::services::{
    COLUMN_FULL, COLUMN_LEFT, COLUMN_RIGHT, EXEC_CHARSET_COUNT, EnableCond, EnableRule, ExecDialog,
    ExecDialogSpec, ExecDialogValues, enabled_flags,
};
pub use crate::services::{
    CheckLink, CheckRule, ChoiceDialog, ChoiceDialogOutcome, ChoiceDialogSpec, Clipboard,
    CompareDialog, CompareDialogSpec, CompareDialogValues, ControlCodeDialog,
    ControlCodeDialogSpec, ControlCodeRow, DateTimeFormat, DateTimeText, DialogExtra,
    DialogOutcome, DialogOutcomes, DialogSpec, DiffDialog, DiffDialogSpec, DiffDialogValues,
    DiskStamp, DynamicItem, DynamicSlot, ExtraValue, FileDialog, FileFilter, FileHold, FileId,
    FileInfo, FileStore, FontChoice, FontDialog, FontReset, IconSource, LaunchFailure, LaunchSpec,
    ListAction, ListActionButton, ListCheck, ListDialog, ListDialogOutcome, ListDialogSpec,
    ListHandlers, ListRowCheck, ListRowControls, ListRowHandlers, ListRowState, ListUpdate,
    LocalTime, MainWindowOps, MenuEntry, MenuHost, MenuIcon, MenuId, MenuImage, MenuItem,
    MenuItemState, MenuMark, MenuState, MessageBox, MessageButtons, MessageKind, MessageResult,
    MouseCapture, NameDialog, NameDialogSpec, OsKey, OsKeyBase, PathKind, PickListButton,
    PickListDialog, PickListDialogSpec, PickListHandlers, PickListOutcome, PickListUpdate,
    PopupItem, PopupMenu, ReconvertText, SettingsAction, SettingsButtonHandler, SettingsChecks,
    SettingsDialog, SettingsDialogSpec, SettingsField, SettingsFooterButton, SettingsGroup,
    SettingsInvalid, SettingsOutcome, SettingsPage, SettingsPreview, SettingsSubValidator,
    SettingsValidator, SettingsValue, ShareMode, SystemSettings, TextDialog, TextDialogResult,
    TextDialogSpec, Tooltip, UiTheme, UpdateChoice, UpdateDialog, UpdateDialogSpec, UserClasses,
    popup_flatten,
};
pub use crate::settings_keys::{
    KEY_TARGET_TABLE, KEY_TARGET_TEXT, KeyBindingsModel, KeyBindingsTexts, KeyPageMods, KeyPress,
    PressedKey, SettingsFileTexts, find_key_row, key_base_name, mods_prefix,
};
pub use crate::settings_mainmenu::{
    MainMenuButton, MainMenuPageModel, MainMenuPageTexts, MainMenuRow,
};
pub use crate::settings_menus::{CustomMenusModel, CustomMenusTexts, MenuButton};
pub use crate::settings_parts::{
    ColorRow, ColorSide, ColorUnifyDialog, ColorUnifyOutcome, ColorUnifyRow, ColorUnifySpec,
    ColorUnifyTexts, ColorsEdit, ColorsTexts, KEYWORD_PICK_COUNT, KeywordError, KeywordLimits,
    KeywordPickDialog, KeywordTexts, LIST_BROWSE_MAX, ListButton, ListButtons, ListColumn,
    ListEdit, ListInput, SetEdit, SettingsListCheck, SettingsRowCheck, TextInputDialog,
    TextInputSpec, add_set, can_add_set, can_add_word, check_set_name, color_hex,
    keyword_pick_names, keyword_pick_spec, list_button_flags, list_display, names_to_slots,
    pack_names, remove_set, rename_set, set_first_name,
};
pub use crate::settings_search::{
    ScrollRequest, SettingsHit, area_height, clamp_scroll, field_label, scroll_by,
    scroll_into_view, search_hits, strip_accelerator, wheel_scroll,
};
pub use crate::settings_toolbar::{ToolbarButton, ToolbarPageModel, ToolbarPageTexts, ToolbarRow};
pub use crate::shape::round_rect_coverage;
pub use crate::sqlplus::{SqlPlus, SqlPlusProcess};
pub use crate::table_filter::{
    FilterRow, TABLE_FILTER_OPS, TABLE_FILTER_POLL_MS, TableFilterClosed, TableFilterDialog,
    TableFilterHandlers, TableFilterList, TableFilterMode, TableFilterSpec, TableFilterValues,
};
pub use crate::tag_dialogs::{
    TAG_LIST_COLUMNS, TAG_LIST_POLL_MS, TAG_LIST_RESTART_WAIT_MS, TagListClosed, TagListDialog,
    TagListDialogSpec, TagListHandlers, TagListQuery, TagListUpdate, TagMakeDialog,
    TagMakeDialogSpec, TagMakeValues,
};
pub use crate::tray::{HOTKEY_DEFAULT, HotKey, HotKeyKey, TrayEvent, TrayHost};
pub use crate::types::{
    Color, FontMetrics, FontSpec, NativeMenu, NativeWindow, PhysicalSize, PlatformError, Rect,
    Renderer, Result, TextMeasurer,
};
