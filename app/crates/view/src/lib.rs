//! 桁の計算、画面の構成(行番号・スクロールバー・ステータスバー)、描画命令リストの生成(OS に依存しない)。

mod ambiguous;
mod background;
mod columns;
mod geometry;
mod guides;
mod highlight;
mod minimap;
mod names;
mod panes;
mod rowindex;
mod ruler;
mod screen;
mod scroll;
mod smooth;
mod status;
pub mod strings;
mod table;
mod tablenav;
mod tablepaint;
mod titlefmt;
mod visible;
mod wrapscreen;

pub use crate::ambiguous::AmbiguousWidths;
pub use crate::background::{Background, BgPosition, can_reuse_scroll, image_layer, image_origin};
pub use crate::columns::{AlignKind, Columns};
pub use crate::geometry::{
    Geometry, Separator, ViewLimits, Viewport, gutter_digits, ruler_height_px, scaled_px,
};
pub use crate::guides::{Guides, VERTICAL_LINES_MAX, VerticalCols, caret_color};
pub use crate::highlight::{HighlightFn, HighlightQuery, StyleSpan};
pub use crate::minimap::{
    BORDER_PX as MINIMAP_BORDER_PX, Dirty as MinimapDirty, EditRebuild as MinimapEditRebuild,
    MarkKind as MinimapMarkKind, MarkSources as MinimapMarks, MinimapCache, MinimapGeom, MmRow,
    RUNS_MAX as MINIMAP_RUNS_MAX, Run as MinimapRun, TIP_CHARS as MINIMAP_TIP_CHARS,
    TIP_LINES as MINIMAP_TIP_LINES, build_rows as minimap_build_rows,
    dirty_rects as minimap_dirty_rects, edit_rebuild as minimap_edit_rebuild,
    fill_missing as minimap_fill_missing, first_row as minimap_first_row,
    mark_color as minimap_mark_color, mark_of as minimap_mark_of,
    marks_signature as minimap_marks_signature, mix as minimap_mix, push_minimap,
    row_runs as minimap_row_runs, tip_range as minimap_tip_range,
    tooltip_text as minimap_tooltip_text, view_units as minimap_view_units,
};
pub use crate::names::{display_name, shorten_path, text_width};
pub use crate::panes::{
    CENTER, DragResult, PaneLayout, PaneSource, PaneStep, Split, SplitBarHit, SplitChrome,
    SplitEdit, SplitMenu, Transition, bar_px, col_of, drag_bar, drag_marker, follow_top, layout,
    menu_edits, number_of, pane_min_size, push_split_chrome, ratio_of, row_of, step_pane,
    switch_panes, sync_partners, transition,
};
pub use crate::rowindex::{
    BLOCK_LINES, BlockCount, Estimate, RowIndex, Work, count_block, count_block_with,
};
pub use crate::ruler::{Symbols, TAB_TEXT_MAX, TabMark, TabText, eol_glyph};
pub use crate::screen::{
    BracketPair, CaretStyle, CursorLine, EditView, MarkColorFn, MarkFn, PanelLayer, Preedit,
    ScreenParams, autoscroll_mark_radius, build_pane, build_screen, caret_for, caret_rect,
    caret_rect_at, eol_name, horizontal_scroll, limits, push_autoscroll_mark, push_window_bands,
    status_encoding_rect, status_eol_rect, status_mode_rect, status_rec_rect, vertical_scroll,
    visible_max_cols, window_title, window_title_full, window_title_in_mode, window_title_marked,
    window_title_named,
};
pub use crate::scroll::{BarHit, Scroll};
pub use crate::smooth::smooth_step;
pub use crate::status::{
    CaretUnder, CodeValueOptions, CountUnit, SELECTION_SYNC_BYTES, StatusOptions, caret_code_text,
    caret_under, chars_in_line_before, count_is_sync, count_selection, selection_lines,
};
pub use crate::table::{
    CellFieldRect, CellPos, CellRange, ColumnSpot, HitParams, SelSpan, TableFrame, TableHit,
    TableSize, TableView, clamp_left, clamp_top, columns_total,
    horizontal_scroll as table_horizontal_scroll, reveal, top_from_scroll,
    vertical_scroll as table_vertical_scroll, width_of,
};
pub use crate::tablenav::{
    Move, Pages, Select, apply_move, apply_select, click_cell, select_all, select_columns,
    select_rows,
};
pub use crate::tablepaint::{RowRecord, TableParams, build_table};
pub use crate::titlefmt::{FormatUse, FormatVars, expand_format, format_uses};
pub use crate::visible::{visible_cell, visible_text_range};
pub use crate::wrapscreen::{WrapView, caret_row, limits_wrapped, vertical_scroll_wrapped};
