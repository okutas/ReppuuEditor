//! CSV・TSV の解析(レコード・フィールド・値)、区切り文字・囲み文字の判定、レコード区切り表、
//! および列の桁揃え幅算出。OS にも画面にも依存しない。

mod align;
mod cell;
mod detect;
mod edit;
mod edited;
mod filter;
mod format;
mod reader;
mod scanner;
mod sortkey;
mod span;
mod spans;
mod table;
mod tabtext;
mod value;
mod visible;

pub use align::{COLUMN_GAP, COLUMN_WIDTH_MAX, COLUMNS_MAX, column_starts, next_stop};
pub use cell::{
    CellSymbol, CellSymbolKind, CellText, TABLE_COLUMN_PAD, TABLE_COLUMN_WIDTH_DEFAULT,
    TABLE_COLUMN_WIDTH_MIN, TABLE_COLUMNS_MAX, cell_text, cell_text_with, column_width,
    column_widths, column_widths_with, field_cell_text, fitted_column_widths,
    fitted_column_widths_marked,
};
pub use detect::{
    SAMPLE_BYTES, SAMPLE_LINES, Sample, candidate_order, detect, detect_delimiter, detect_quote,
    sample,
};
pub use edit::{
    Control, EditCtx, EditError, PasteSource, PieceList, PieceSink, clear_cells, delete_columns,
    delete_rows, edit_cell, insert_columns, insert_rows, paste, record_eol, record_field_count,
};
pub use edited::{EditSpan, edit_span};
pub use filter::{
    CollectedValue, ColumnCondition, ColumnFilter, CompareOp, CompareSpec, DISTINCT_VALUES_MAX,
    VALUE_KEY_BYTES, ValueCollection, ValueSet, apply_filters, collect_values, record_matches,
    shift_filters_for_delete, shift_filters_for_insert, value_key,
};
pub use format::{Delimiter, Format, Quote};
pub use reader::{Field, Record, Records, read_record, records};
pub use scanner::{CsvScanner, CsvState, Mode};
pub use sortkey::{SortKey, compare_keys, record_sort_key, sort_key, sort_order, sort_records};
pub use span::{BufRecords, RecordIndex, column_at, field_start};
pub use spans::{ColumnSpan, column_spans};
pub use table::{
    CsvTable, LOOKUP_LIMIT, RecordCount, build_table, edit_table, record_count, record_of,
    record_start, settle_table, state_at,
};
pub use tabtext::{parse_tab_text, range_tab_text};
pub use value::{
    buffer_field_value, encode_field, field_value, raw_field_value, record_column_value,
};
pub use visible::{Visibility, VisibilityBuilder};
