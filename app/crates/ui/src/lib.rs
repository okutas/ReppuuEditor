//! パネルのコントロール(入力欄・チェック・ラジオ・ボタン)と、それらを並べるパネル。
//! 描画命令(`DrawItem`)を生成するだけで、OS には依存しない(windows crate・winit は使わない)。
//!
//! - `field`: 入力欄(内部実装は `core` の `Editor`)
//! - `panel`: コントロールのコンテナ(フォーカス、Tab、アクセスキー、入力の振り分け)
//! - `grid`: コントロールを格子に配置する関数(`plan_grid`。画面を持たない)と配置指定(`PanelLayout`)
//! - `draw`: 再レイアウト(`Panel::layout`)と描画(`Panel::draw`)
//! - `input`: 入力と結果の型
//! - `theme`: 色と寸法(固定)
//! - `toolbar`: ツールバー(ボタン位置、当たり判定、ホバー・押下状態、描画命令)
//! - `fkeybar`: ファンクションキーバー(12 個のボタン位置、文字の配置、当たり判定、ホバー・押下状態、描画命令)

mod completion;
mod draw;
mod field;
mod fkeybar;
mod grid;
mod input;
mod keyhelp;
mod panel;
mod tabbar;
#[cfg(test)]
#[path = "../../../test/ui/unit/testenv.rs"]
mod testenv;
mod theme;
mod toolbar;

pub use crate::completion::{
    CompletionGeom, CompletionHit, ROWS_MAX as COMPLETION_ROWS_MAX, completion_geom,
    completion_hit, draw_completion,
};
pub use crate::draw::draw_cell_field;
pub use crate::field::{FieldKey, TextField};
pub use crate::fkeybar::{
    CellText, FUNCTION_KEY_COUNT, FunctionKeyCell, FunctionKeyPress, FunctionKeys, button_spans,
    function_key_name, function_keys_height, place_cell_text,
};
pub use crate::grid::{
    FIELD_MAX_COLS, FIELD_MIN_COLS, FieldGroup, GridItem, GridKind, GridPlan, PanelLayout,
    PanelRow, RowButton, Slot, plan_grid,
};
pub use crate::input::{
    ControlId, Env, FieldHistory, Input, Key, Mods, NamedKey, PanelEvent, Response, UiMeasure,
};
pub use crate::keyhelp::{
    HelpGeom, HelpLayout, HelpLine, HelpLineKind, HelpMeasure, HelpPlace, HelpRow,
    ROWS_MAX as KEYHELP_ROWS_MAX, draw_help, help_contains, help_layout, help_max_top,
    help_scrolled, wrap_text,
};
pub use crate::panel::{Panel, history_key};
pub use crate::tabbar::{
    CloseButton, DragEnd, EndButton, TabBar, TabBarOptions, TabBarSide, TabHit, TabIcon, TabItem,
    TabPress, fit_text, step_tab, tab_row_height, tab_vertical_width,
};
pub use crate::toolbar::{
    FieldHit, Toolbar, ToolbarItem, ToolbarPress, bevel_colors, toolbar_band_height,
    toolbar_field_width, toolbar_height, toolbar_icon_px, toolbar_text_button,
};
