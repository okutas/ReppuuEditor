//! 本文の保持(チャンク列)、読み込み、文書管理、編集(キャレット・選択・Undo)を提供する OS 非依存クレート。

mod backup;
mod bookmarks;
mod boxplan;
mod boxsel;
mod buffer;
mod bulk;
mod charconv;
mod chunk;
mod columns;
mod compare;
mod complete;
mod diff;
mod diffmarks;
mod document;
mod editor;
mod eol;
mod history;
mod indentstyle;
mod jumps;
mod lineplan;
mod loader;
mod modlines;
mod multicursor;
mod multiedit;
mod multiplan;
mod nav;
mod outline;
mod para;
mod reader;
mod recovery;
mod saver;
mod segments;
mod smartindent;
mod textfile;
mod textops;
mod track;
mod watch;
mod wrap;
mod wraprules;
#[cfg(test)]
#[path = "../../../test/core/unit/wraprules_tests.rs"]
mod wraprules_tests;

pub use crate::backup::{
    BackupKind, BackupNameError, BackupOptions, BackupPlan, CopyFailure, DateBase, DateParts,
    GENERATIONS_MAX, GENERATIONS_MIN, backup_folder, backup_path, generation_path, plan_backup,
    write_backup,
};
pub use crate::bookmarks::{Bookmarks, LineMove, LineWalker};
pub use crate::boxplan::{BIG_BYTES, BIG_ROWS, BigDone, BigEdit, BigJob, BigOp, BoxAfter};
pub use crate::boxsel::{BoxJob, BoxPos, BoxSel, IndentOptions, SmartIndent};
pub use crate::buffer::{Line, TextBuffer};
pub use crate::bulk::{BulkBuilder, BulkEdit, Pieces};
pub use crate::charconv::{CharConv, convert_chars};
pub use crate::chunk::{CHUNK_MAX, CHUNK_MIN, CHUNK_TARGET, Chunk};
pub use crate::columns::{
    ColumnMetric, char_col_at, col_at, pos_at_char_col, pos_at_col, pos_at_x, pos_near,
    pos_near_chars, total_cols,
};
pub use crate::compare::compare_from;
pub use crate::complete::{CANDIDATES_MAX, Candidates, word_before};
pub use crate::diff::{Canceled, DEFAULT_DIFF_BUDGET, DiffOptions, DiffResult, Hunk, diff_buffers};
pub use crate::diffmarks::{DiffMark, DiffMarks, DiffRange, MarkColor, MarkGlyph};
pub use crate::document::{Applied, Document, LoadState};
pub use crate::editor::{
    Command, EditOptions, Editor, EolConvert, ExecCtx, MoveKind, MoveOptions, Outcome, PaneSel,
    PendingOp, SelLock, clipboard_chars, normalize_eol, normalize_eol_with, to_clipboard_eol,
    to_clipboard_eol_with,
};
pub use crate::eol::{
    EolCounts, EolKind, EolMode, Tally as EolTally, UNICODE_EOL_LEADS, eol_ends_with,
    eol_len_at_with, eol_len_before_with, eols_before_with, find_eol, find_eol_with,
    first_line_with, is_eol_char_with, is_eol_with, kind_at_with, normalize_with, rfind_eol_with,
    tally_with,
};
pub use crate::history::{
    Edit, EditKind, EolRewrite, History, Rewrite, SaveMark, Selection, UNDO_LIMIT_BYTES,
};
pub use crate::indentstyle::{IndentStyle, detect_indent_style, detect_indent_style_in};
pub use crate::jumps::{JUMP_HISTORY_MAX, JumpHistory, TrackedPositions};
pub use crate::lineplan::{LineOp, LinePrefix, RangeKind, SelectedSegment, reorder_pieces};
pub use crate::loader::{LoadEvent, LoadHandle, LoadOptions};
pub use crate::multicursor::{
    CursorChange, CursorSnapshot, MAX_CURSORS, TextCursor, moves_every_cursor,
};
pub use crate::nav::{
    CharClass, char_class, char_class_with, next_boundary, prev_boundary, word_left, word_range_at,
    word_right,
};
pub use crate::outline::{
    HEADING_TEXT_MAX_CHARS, Heading, Hierarchy, OUTLINE_MAX_HEADINGS, Outline, ParenKind, Shape,
    collect_outline, heading_shape, heading_text,
};
pub use crate::reader::{
    OpenMode, ReadError, ReadSummary, read_chunks, read_chunks_as, read_chunks_full_eol,
    read_chunks_internal, read_chunks_internal_eol,
};
pub use crate::recovery::{
    AUTOSAVE_MINUTES_MAX, AUTOSAVE_MINUTES_MIN, AutosaveBasis, AutosaveStep, BODY_EXT, Found,
    IDLE_WAIT, INFO_EXT, LARGE_INTERVAL, LARGE_LEN, ProcessId, RecoveryInfo, Scan, TEMP_EXT,
    WriteBasis, autosave_step, body_path, info_path, next_write_at, remove_pair, rewrite_info,
    scan as scan_recovery, slot_name, unix_now, write_due, write_pair,
};
pub use crate::saver::{
    BackupIo, BackupReply, ExternalCheck, HoldOutcome, LossInfo, SaveAnswer, SaveError,
    SaveErrorKind, SaveEvent, SaveFailure, SaveHandle, SaveHold, SaveParams, write_file,
    write_file_backed, write_file_checked, write_file_released, write_file_with,
};
pub use crate::segments::{
    DEFAULT_SEGMENT_LEN, LongIndex, LongLine, MIN_SEGMENT_LEN, Seg, SegmentBuilder, SegmentConfig,
    segment_text,
};
pub use crate::smartindent::LineHead;
pub use crate::textfile::{
    NON_TEXT_PROBE_BYTES, TextRead, is_non_text, read_text_file, read_text_file_eol,
};
pub use crate::textops::{
    head_blank_len, is_blank, spaces_to_tabs, spaces_to_tabs_with, tabs_to_spaces,
    tabs_to_spaces_with, tail_blank_len,
};
pub use crate::track::{clamp_positions, shift_position, shift_positions};
pub use crate::watch::{
    Change, Chosen, Gate, OnChange, POLL_INTERVAL, SETTLE_WAIT, Seen, Verdict, WatchMode, Watcher,
    chosen, classify, keeps_mode, may_check, next_due, on_change,
};
pub use crate::wrap::{
    LineChange, LongWrap, Placed, RowLayout, RowRef, RowSpan, SegState, WRAP_MAX_COLS,
    WRAP_MIN_COLS, Walker, WrapSpec, count_rows, count_rows_with, extend_long_wrap,
    extend_long_wrap_with, line_rows, line_rows_with,
};
pub use crate::wraprules::{CURRENT_RULES, WrapIndent, WrapRules};
/// 文字コード(`app` と `view` が `encoding` crate を直接参照しなくて済むよう再エクスポートする)
pub use reppuu_encoding::{
    CharCode, CodePageItem, Conversion, ConvertError, Decoder, Encoder, base_char,
    code_page_exists, code_page_list, decode_base64, decode_uu, detect, is_escaped,
    system_ansi_code_page, system_oem_code_page,
};
