//! 表形式表示の描画: ヘッダー帯・罫線・セル値・見出し行・選択範囲・カレントセル枠・列幅ドラッグ線・スクロールバー。
//!
//! 先頭レコード位置を 1 回だけ検索し、以降のレコードを連続して読み込む(レコード毎の検索を避ける)。
//! 未計測領域のレコードは空セルとして描画する。文字幅は本文以外の UI と同様、桁揃えしない方式で計測する。

use reppuu_core::TextBuffer;
use reppuu_csv::{
    BufRecords, CellSymbolKind, Format, Record, RecordIndex, TABLE_COLUMNS_MAX, field_cell_text,
};
use reppuu_platform::{Cell, Color, DrawItem, DrawList, GlyphKind, Palette, Rect};

use crate::columns::Columns;
use crate::geometry::Geometry;
use crate::screen::{PanelLayer, bar_items, fill};
use crate::table::{
    ColumnSpot, TableFrame, TableSize, TableView, horizontal_scroll, vertical_scroll,
};

/// セルの左の空き(桁)
const CELL_PAD_COLS: u32 = 1;
/// 罫線の太さ(物理ピクセル)
const GRID_PX: i32 = 1;
/// 列幅のドラッグの印の太さ(物理ピクセル)
const MARK_PX: i32 = 2;

/// 絞り込みボタンのアイコンフォントサイズ(表示スケール 1 時の物理ピクセル)
const FILTER_ICON_PX: f32 = 10.0;
/// 未フィルタ列のボタンアイコン(下向き山型)とフィルタ適用列のボタンアイコン(漏斗)
const FILTER_ICON_NONE: char = '\u{E70D}';
const FILTER_ICON_ACTIVE: char = '\u{E71C}';

/// 表の行 1 つが指すレコード(絞り込み中に描くペインの行ごと)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowRecord {
    /// レコードの番号(0 から。行番号の帯に出す本当の番号。空の行はレコードの数)
    pub record: usize,
    /// レコードの始まりの本文の位置。空の行・引けない行は None
    pub start: Option<usize>,
}

/// 表を描くための材料
pub struct TableParams<'a> {
    pub buf: &'a TextBuffer,
    pub index: &'a RecordIndex<'a>,
    pub format: Format,
    pub frame: TableFrame,
    pub geometry: &'a Geometry,
    pub columns: &'a Columns,
    pub palette: &'a Palette,
    pub view: &'a TableView,
    pub widths: &'a [u32],
    pub size: TableSize,
    /// 列幅のドラッグの印の画面の x(ドラッグの間だけ)
    pub resize: Option<i32>,
    /// 本文の上端に重ねるパネル(今のペインだけ)
    pub panel: Option<PanelLayer<'a>>,
    /// 絞り込み中に使う、ペインに描く表の行ごとのレコード(先頭の行(見出し行を固定していれば 2 番目の行)から順に、
    /// 描く行の分)。無いときは、先頭の行のレコードの位置から続けて読み、行の番号をレコードの番号とする
    pub row_records: Option<&'a [RowRecord]>,
    /// 絞り込みのボタンを出すときの、条件のある列の番号(出さないときは None)
    pub filter_cols: Option<&'a [usize]>,
}

/// 色つきの文字の命令。空なら None
fn label(columns: &Columns, x: f32, y: f32, text: &str, color: Color) -> Option<DrawItem> {
    let cells = columns.plain().layout(text, u32::MAX);
    (!cells.is_empty()).then(|| DrawItem::TextRun {
        x,
        y,
        text: text.to_string(),
        cells,
        color,
        spans: Vec::new(),
    })
}

/// 罫線(縦)
fn vline(items: &mut Vec<DrawItem>, x: i32, y: i32, h: i32, color: Color) {
    if h > 0 {
        items.push(fill(Rect::new(x, y, GRID_PX, h), color));
    }
}

/// 罫線(横)
fn hline(items: &mut Vec<DrawItem>, x: i32, y: i32, w: i32, color: Color) {
    if w > 0 {
        items.push(fill(Rect::new(x, y, w, GRID_PX), color));
    }
}

/// 今のセルを囲む枠(内側に `t` ピクセル)
fn frame_items(items: &mut Vec<DrawItem>, r: Rect, t: i32, color: Color) {
    let t = t.min(r.w / 2).min(r.h / 2).max(1);
    items.push(fill(Rect::new(r.x, r.y, r.w, t), color));
    items.push(fill(Rect::new(r.x, r.bottom() - t, r.w, t), color));
    items.push(fill(Rect::new(r.x, r.y + t, t, r.h - 2 * t), color));
    items.push(fill(
        Rect::new(r.right() - t, r.y + t, t, r.h - 2 * t),
        color,
    ));
}

/// 値の中の改行とタブの記号を、セルの文字の上に重ねる
fn symbol_items(
    items: &mut Vec<DrawItem>,
    pal: &Palette,
    cells: &[Cell],
    symbols: &[reppuu_csv::CellSymbol],
    x: f32,
    y: f32,
    cw: f32,
) {
    for s in symbols {
        let Some(c) = cells.iter().find(|c| c.start == s.at) else {
            continue;
        };
        let sx = x + c.col as f32 * cw;
        // 本文の改行・タブの記号と同じ見た目と色
        let (kind, color) = match s.kind {
            CellSymbolKind::CrLf => (GlyphKind::LineEnd, pal.eol.fg),
            CellSymbolKind::Lf => (GlyphKind::LineEndLf, pal.eol.fg),
            CellSymbolKind::Cr => (GlyphKind::LineEndCr, pal.eol.fg),
            CellSymbolKind::Tab => (GlyphKind::Tab, pal.tab.fg),
        };
        items.push(DrawItem::Glyph {
            kind,
            x: sx,
            y,
            cols: 1,
            color,
        });
    }
}

/// 1 つの行(レコード)のセルを描く
struct RowPaint<'a, 'b> {
    p: &'a TableParams<'b>,
    spots: &'a [ColumnSpot],
    /// 見出し行か
    header: bool,
    /// 範囲の矩形
    range: crate::table::CellRange,
}

impl RowPaint<'_, '_> {
    fn paint(&self, items: &mut Vec<DrawItem>, row: usize, y: i32, rec: Option<&Record>) {
        let (p, f, pal) = (self.p, &self.p.frame, self.p.palette);
        let cw = f.cw;
        let text_color = if self.header {
            pal.table_header.fg
        } else {
            pal.text.fg
        };
        // 背景: 見出し行は行全体、範囲は選択の色(今のセルは枠だけ)
        if self.header {
            items.push(fill(
                Rect::new(f.cells_x(), y, f.area.right() - f.cells_x(), f.lh),
                pal.table_header.bg,
            ));
        }
        for s in self.spots {
            let cell = crate::table::CellPos::new(row, s.col);
            if self.range.contains(cell) && cell != p.view.cur {
                items.push(fill(Rect::new(s.x, y, s.w, f.lh), pal.selection.bg));
            }
        }
        let Some(rec) = rec else { return };
        let metric = p.columns.plain();
        for s in self.spots {
            let Some(field) = rec.fields.get(s.col) else {
                continue;
            };
            let avail = (p.widths_of(s.col)).saturating_sub(CELL_PAD_COLS);
            if avail == 0 {
                continue;
            }
            let ct = field_cell_text(p.buf, field, p.format, avail, metric);
            let x = (s.x as f32 + CELL_PAD_COLS as f32 * cw).round();
            let cell = crate::table::CellPos::new(row, s.col);
            let color = if self.range.contains(cell) && cell != p.view.cur && !self.header {
                pal.selection.fg
            } else {
                text_color
            };
            let cells = metric.layout(&ct.text, u32::MAX);
            if cells.is_empty() {
                continue;
            }
            symbol_items(items, pal, &cells, &ct.symbols, x, y as f32, cw);
            items.push(DrawItem::TextRun {
                x,
                y: y as f32,
                text: ct.text,
                cells,
                color,
                spans: Vec::new(),
            });
        }
    }
}

impl TableParams<'_> {
    /// 列 `col` の幅(桁)
    fn widths_of(&self, col: usize) -> u32 {
        crate::table::width_of(self.widths, col)
    }
}

/// 表ペインを描画する。読み込んだレコードの最大フィールド数を `max_fields` に反映する(列数見込みを拡張)
pub fn build_table(p: &TableParams, dirty: Rect, max_fields: &mut usize) -> DrawList {
    let pal = p.palette;
    let mut list = DrawList::new(pal.text.bg);
    let f = &p.frame;
    let geo = p.geometry;
    if f.cw <= 0.0 || f.lh <= 0 {
        return list;
    }
    let pane = geo.pane_rect();
    if dirty.intersect(&pane).is_none() {
        return list;
    }
    let items = &mut list.items;
    items.push(fill(f.area, pal.text.bg));

    let size = p.size;
    let range = p.view.range(size);
    let spots = f.columns(p.widths, p.view.left, size.cols);
    let first_top = f.first_top();
    let top = p.view.top.max(first_top);

    // 描く行: (レコードの番号, 上端)。見出し行を固定していれば先頭に置く
    let mut rows: Vec<(usize, i32)> = Vec::new();
    if f.frozen {
        rows.push((0, f.header_y()));
    }
    let mut r = top;
    // レコードの数が見込みの間は、見込みより先も、見えている所まで描く(今のセルが見込みより先にあることがある)
    while r <= size.records || !size.exact {
        let y = f.body_y() + i32::try_from(r - top).unwrap_or(i32::MAX) * f.lh;
        if y >= f.area.bottom() {
            break;
        }
        rows.push((r, y));
        r += 1;
    }

    // レコードを読む(先頭の位置を 1 回だけ引き、続けて読む)
    let mut header_rec: Option<Record> = None;
    if f.frozen && size.records > 0 {
        header_rec = p
            .index
            .start(0)
            .and_then(|s| BufRecords::new(p.buf, p.format, s).next());
    }
    let mut body = (p.row_records.is_none() && (top < size.records || !size.exact))
        .then(|| p.index.start(top as u64))
        .flatten()
        .map(|s| BufRecords::new(p.buf, p.format, s));

    // セル(罫線・今のセルの枠を含む)は、セルの領域に切り取る
    items.push(DrawItem::PushClip(f.cells()));
    let mut grid_bottom = f.header_y();
    for &(row, y) in &rows {
        let header = f.frozen && row == 0;
        let rec = if header {
            header_rec.take()
        } else if let Some(rr) = p.row_records {
            // 絞り込み中は、行ごとにレコードの始まりから読む
            rr.get(row - top)
                .and_then(|e| e.start)
                .and_then(|s| BufRecords::new(p.buf, p.format, s).next())
        } else if row < size.records || !size.exact {
            body.as_mut().and_then(Iterator::next)
        } else {
            None
        };
        if let Some(rec) = &rec {
            *max_fields = (*max_fields).max(rec.fields.len().min(TABLE_COLUMNS_MAX));
        }
        RowPaint {
            p,
            spots: &spots,
            header,
            range,
        }
        .paint(items, row, y, rec.as_ref());
        // 行の下の罫線
        hline(
            items,
            f.cells_x(),
            y + f.lh - GRID_PX,
            f.area.right() - f.cells_x(),
            pal.table_grid.fg,
        );
        grid_bottom = grid_bottom.max(y + f.lh);
    }
    // 列の右の罫線(最後の行の下まで)
    for s in &spots {
        vline(
            items,
            s.x + s.w - GRID_PX,
            f.header_y(),
            grid_bottom.min(f.area.bottom()) - f.header_y(),
            pal.table_grid.fg,
        );
    }
    // 今のセルの枠
    if let Some(y) = f.row_y(p.view.cur.row, top)
        && let Some(s) = spots.iter().find(|s| s.col == p.view.cur.col)
    {
        frame_items(
            items,
            Rect::new(s.x, y, s.w, f.lh),
            f.cursor_thickness(),
            pal.table_cursor.fg,
        );
    }
    items.push(DrawItem::PopClip);

    paint_bands(items, p, &spots, &rows, top, range);

    // 列幅のドラッグの印
    let mark_x = p.resize;
    if let Some(x) = mark_x {
        items.push(fill(
            Rect::new(x - MARK_PX / 2, f.area.y, MARK_PX, f.area.h),
            pal.table_cursor.fg,
        ));
    }

    // スクロールバー
    let vbar = geo.vbar();
    bar_items(
        items,
        pal,
        vbar,
        &vertical_scroll(f, size.records, p.view.top),
        true,
    );
    // 水平スクロールバーを出さないときは、横バーも隅も空
    let hbar = geo.hbar();
    if hbar.h > 0 {
        bar_items(
            items,
            pal,
            hbar,
            &horizontal_scroll(f, p.widths, p.view.left, size.cols),
            false,
        );
    }
    for corner in geo.corners().into_iter().filter(|r| r.h > 0) {
        items.push(fill(corner, pal.scroll_bar.bg));
    }
    // パネル領域
    if let Some(panel) = p.panel {
        items.extend(panel.items.iter().cloned());
    }
    list
}

/// 列番号の帯・行番号の帯・左上の隅
fn paint_bands(
    items: &mut Vec<DrawItem>,
    p: &TableParams,
    spots: &[ColumnSpot],
    rows: &[(usize, i32)],
    top: usize,
    range: crate::table::CellRange,
) {
    let (f, pal) = (&p.frame, p.palette);
    let cw = f.cw;
    let band = pal.table_band;
    let cur = p.view.cur;
    let size = p.size;

    // 隅
    let corner = f.corner();
    let all = range.first.row == 0
        && range.first.col == 0
        && range.last.col >= size.last_col()
        && range.last.row >= size.last_record()
        && size.records > 0;
    items.push(fill(corner, if all { pal.selection.bg } else { band.bg }));

    // 列番号の帯
    let col_band = f.col_band();
    items.push(fill(col_band, band.bg));
    items.push(DrawItem::PushClip(col_band));
    for s in spots {
        let hot = (range.first.col..=range.last.col).contains(&s.col) || s.col == cur.col;
        let (fg, bg) = if hot {
            (pal.selection.fg, pal.selection.bg)
        } else {
            (band.fg, band.bg)
        };
        if hot {
            items.push(fill(Rect::new(s.x, f.area.y, s.w, f.lh), bg));
        }
        // 絞り込みのボタンを出す列は、列番号の数字をボタンを除いた幅の真ん中に置く
        let button = p.filter_cols.and_then(|_| f.filter_button(s));
        let text = (s.col + 1).to_string();
        let cols = p.columns.plain().total_cols(&text) as f32;
        let text_w = s.w - button.map_or(0, |b| b.w);
        let x = s.x as f32 + ((text_w as f32 - cols * cw) / 2.0).max(0.0);
        items.extend(label(p.columns, x.round(), f.area.y as f32, &text, fg));
        if let (Some(b), Some(active)) = (button, p.filter_cols) {
            let size = (FILTER_ICON_PX * f.scale).round().max(1.0);
            let (ch, color) = if active.contains(&s.col) {
                (FILTER_ICON_ACTIVE, pal.table_cursor.fg)
            } else {
                (FILTER_ICON_NONE, fg)
            };
            items.push(DrawItem::Icon {
                ch,
                x: b.x as f32 + (b.w as f32 - size) / 2.0,
                y: b.y as f32 + (b.h as f32 - size) / 2.0,
                size,
                color,
            });
        }
        vline(
            items,
            s.x + s.w - GRID_PX,
            f.area.y,
            f.lh,
            pal.table_grid.fg,
        );
    }
    items.push(DrawItem::PopClip);

    // 行番号の帯
    let row_band = f.row_band();
    items.push(fill(row_band, band.bg));
    items.push(DrawItem::PushClip(row_band));
    for &(row, y) in rows {
        let empty = size.exact && row >= size.records;
        let hot = (range.first.row..=range.last.row).contains(&row) || row == cur.row;
        let (fg, bg) = if hot {
            (pal.selection.fg, Some(pal.selection.bg))
        } else if empty {
            (pal.line_number.fg, None)
        } else {
            (band.fg, None)
        };
        if let Some(bg) = bg {
            items.push(fill(Rect::new(f.area.x, y, f.band_w, f.lh), bg));
        }
        // 絞り込み中は、その行のレコードの本当の番号(見出し行は先頭のレコード)
        let record = match p.row_records {
            Some(_) if f.frozen && row == 0 => 0,
            Some(rr) => row
                .checked_sub(top)
                .and_then(|k| rr.get(k))
                .map_or(row, |e| e.record),
            None => row,
        };
        let text = (record + 1).to_string();
        let cols = p.columns.plain().total_cols(&text) as f32;
        // 右寄せ(右に 1 桁の空き)
        let x = f.area.x as f32 + f.band_w as f32 - (cols + 1.0) * cw;
        items.extend(label(p.columns, x.round().max(0.0), y as f32, &text, fg));
        hline(
            items,
            f.area.x,
            y + f.lh - GRID_PX,
            f.band_w,
            pal.table_grid.fg,
        );
    }
    items.push(DrawItem::PopClip);

    // 帯の境の線
    hline(
        items,
        f.area.x,
        f.header_y() - GRID_PX,
        f.area.w,
        pal.table_grid.fg,
    );
    vline(
        items,
        f.cells_x() - GRID_PX,
        f.area.y,
        f.area.h,
        pal.table_grid.fg,
    );
}
