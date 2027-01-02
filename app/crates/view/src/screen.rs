//! 画面全体の描画命令リストの生成。
//! 変更領域(`dirty`)と重なる命令だけを生成する。重ね順は 本文 → 行番号 → スクロールバー → ステータスバー。
//! 本文は横スクロールで行番号やスクロールバーの下まで伸びるが、後から描画するコンポーネントが覆う。

use std::ops::Range;

use reppuu_core::{
    DiffMark, DiffRange, Document, EolKind, Line, MarkColor, MarkGlyph, Selection, TextCursor,
    col_at,
};
use reppuu_platform::{
    Caret, CaretShape, Cell, Color, ColorItem, DrawItem, DrawList, Palette, Rect, TextSpan,
};

use crate::background::{Background, image_layer, scrolled_px};
use crate::columns::Columns;
use crate::geometry::{Geometry, Separator, ViewLimits, Viewport};
use crate::guides::{Guides, caret_color, even_line_background, is_even_line, push_guides};
use crate::highlight::{
    Decor, Emphasis, HighlightFn, HighlightQuery, StyleSpan, push_decor, push_underline,
    style_spans,
};
use crate::ruler::{EndMark, Symbols, eol_kind_at, hide_control_glyphs, push_ruler, push_symbols};
use crate::scroll::Scroll;
use crate::status::StatusOptions;
use crate::strings;
use crate::wrapscreen::{self, WrapView};

/// 変換中の下線の太さと、行の下端からの距離
pub(crate) const UNDERLINE_WIDTH: f32 = 1.0;
pub(crate) const UNDERLINE_OFFSET: f32 = 2.0;

/// スクロールバーのつまみの内側の余白
const THUMB_INSET: i32 = 2;
/// 1行から読む最小のバイト数(行の最大の桁数を見積もるため、見える範囲より多めに読む)
const LINE_BYTES_MIN: usize = 4096;
/// 1桁あたりに読むバイト数の上限
const BYTES_PER_COL: usize = 4;
/// ステータスバーの左右の余白と、項目の間(半角1桁の幅が単位)
const STATUS_MARGIN_CELLS: f32 = 1.0;
const STATUS_GAP: &str = "   ";

pub struct ScreenParams<'a> {
    pub doc: &'a Document,
    pub geometry: &'a Geometry,
    pub columns: &'a Columns,
    pub viewport: &'a Viewport,
    pub edit: EditView<'a>,
    /// 折り返し(折り返さないときは `WrapView::off()`)
    pub wrap: WrapView<'a>,
    /// 文書を描く色の表(テーマの表から、文書ごとに引いたもの)
    pub palette: &'a Palette,
}

fn hits(a: &Rect, b: &Rect) -> bool {
    a.intersect(b).is_some()
}

pub(crate) fn fill(r: Rect, color: Color) -> DrawItem {
    DrawItem::FillRect {
        x: r.x as f32,
        y: r.y as f32,
        w: r.w as f32,
        h: r.h as f32,
        color,
    }
}

/// 1行の文字(桁0 の左端が x)。空なら None。本文以外の文字なので、桁そろえはしない
pub(crate) fn text_run(
    columns: &Columns,
    x: f32,
    y: f32,
    text: &str,
    color: Color,
) -> Option<DrawItem> {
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

/// 本文の 1 行分の文字を描画命令にする(桁 0 の左端が `x`)。
/// U+100000 以上の文字(UTF-8 で F4 始まり)は個別に扱う:
/// - 退避した文字: 行番号と同じ灰色の「?」(1 桁)を別命令で描画する
/// - 往復変換しない SJIS コードを表す文字: 本来の文字に置換して描画する(桁は `Columns` が本来の文字と同じに算出)
///
/// `spans` は `cells` のインデックスで表した色・太字変更範囲(昇順・非重複)。通常文字の命令へ引き継ぐ
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_runs(
    items: &mut Vec<DrawItem>,
    pal: &Palette,
    x: f32,
    y: f32,
    cw: f32,
    text: String,
    cells: Vec<Cell>,
    spans: Vec<TextSpan>,
) {
    let text_color = pal.text.fg;
    if !text.as_bytes().contains(&0xF4) {
        items.push(DrawItem::TextRun {
            x,
            y,
            text,
            cells,
            color: text_color,
            spans,
        });
        return;
    }
    /// ふつうの文字が続く間の命令を出す
    fn flush(
        items: &mut Vec<DrawItem>,
        color: Color,
        x: f32,
        y: f32,
        text: &mut String,
        cells: &mut Vec<Cell>,
        spans: &mut Vec<TextSpan>,
    ) {
        if !cells.is_empty() {
            items.push(DrawItem::TextRun {
                x,
                y,
                text: std::mem::take(text),
                cells: std::mem::take(cells),
                color,
                spans: std::mem::take(spans),
            });
        }
        spans.clear();
    }
    let (mut run_text, mut run_cells, mut run_spans) = (String::new(), Vec::new(), Vec::new());
    let (mut run_x, mut run_col0) = (x, 0u32);
    let mut at = 0;
    for (idx, c) in cells.into_iter().enumerate() {
        let g = &text[c.start..c.end];
        let Some(first) = g.chars().next() else {
            continue;
        };
        if reppuu_encoding::is_escaped(first) {
            flush(
                items,
                text_color,
                run_x,
                y,
                &mut run_text,
                &mut run_cells,
                &mut run_spans,
            );
            items.push(DrawItem::TextRun {
                x: x + c.col as f32 * cw,
                y,
                text: "?".to_string(),
                cells: vec![Cell {
                    start: 0,
                    end: 1,
                    col: 0,
                    cols: 1,
                    is_tab: false,
                }],
                color: pal.line_number.fg,
                spans: Vec::new(),
            });
            continue;
        }
        if run_cells.is_empty() {
            run_col0 = c.col;
            run_x = x + c.col as f32 * cw;
        }
        // この書記素の色と太さ(ふつうの文字の命令の中の番号に直して引き継ぐ)
        while at < spans.len() && spans[at].end <= idx {
            at += 1;
        }
        if let Some(s) = spans.get(at).filter(|s| s.first <= idx) {
            let local = run_cells.len();
            match run_spans.last_mut() {
                Some(last) if last.end == local && last.color == s.color && last.bold == s.bold => {
                    last.end = local + 1;
                }
                _ => run_spans.push(TextSpan {
                    first: local,
                    end: local + 1,
                    color: s.color,
                    bold: s.bold,
                }),
            }
        }
        let start = run_text.len();
        let base = reppuu_encoding::base_char(first);
        if base != first {
            run_text.push(base);
            run_text.push_str(&g[first.len_utf8()..]);
        } else {
            run_text.push_str(g);
        }
        run_cells.push(Cell {
            start,
            end: run_text.len(),
            col: c.col - run_col0,
            cols: c.cols,
            is_tab: c.is_tab,
        });
    }
    flush(
        items,
        text_color,
        run_x,
        y,
        &mut run_text,
        &mut run_cells,
        &mut run_spans,
    );
}

/// 論理行 `line` が、変更した行の範囲(昇順で重ならない、両端を含む)のどれかに入るか
pub(crate) fn is_modified_line(ranges: &[(usize, usize)], line: usize) -> bool {
    let i = ranges.partition_point(|r| r.1 < line);
    ranges.get(i).is_some_and(|r| r.0 <= line)
}

/// 論理行 `line` の差分の印(印が無ければ None)
pub(crate) fn diff_mark_at(ranges: &[DiffRange], line: usize) -> Option<DiffMark> {
    let i = ranges.partition_point(|r| r.last < line);
    ranges.get(i).filter(|r| r.first <= line).map(|r| r.mark)
}

/// 差分の印の字
fn glyph_text(glyph: MarkGlyph) -> &'static str {
    match glyph {
        MarkGlyph::Plus => "＋",
        MarkGlyph::Bang => "！",
        MarkGlyph::Minus => "－",
        MarkGlyph::Up => "↑",
        MarkGlyph::Down => "↓",
    }
}

/// 差分の印の色(字と、印の欄・行番号の背景)
pub fn diff_color(pal: &Palette, color: MarkColor) -> ColorItem {
    match color {
        MarkColor::Add => pal.diff_add,
        MarkColor::Change => pal.diff_change,
        MarkColor::Delete => pal.diff_delete,
    }
}

/// 論理行 `line` の行番号欄の描画命令を `numbers` に追加する。差分マークがある行は背景帯・マーク文字と該当色の行番号、
/// ブックマーク行は背景帯(差分帯の上)と濃い色の行番号にする。
/// 行番号非表示の設定では帯とマーク文字のみ追加する(本文左余白に縦帯として表示)
pub(crate) fn push_line_number(
    p: &ScreenParams,
    numbers: &mut Vec<DrawItem>,
    line: usize,
    y: f32,
    lh: f32,
) {
    push_line_number_as(p, numbers, line, line as u64 + 1, true, y, lh);
}

/// `push_line_number` の、出す番号 `number`(1 から)を指す版。`marks` が false のときは、ブックマーク・差分・変更行の印を
/// 付けず、番号だけを普通の色で出す(表示行ごとに番号を出すときの、2 つ目以降の表示行)
pub(crate) fn push_line_number_as(
    p: &ScreenParams,
    numbers: &mut Vec<DrawItem>,
    line: usize,
    number: u64,
    marks: bool,
    y: f32,
    lh: f32,
) {
    let geo = p.geometry;
    let marked = marks && p.edit.bookmarks.binary_search(&line).is_ok();
    let diff = if marks {
        diff_mark_at(p.edit.diff_marks, line)
    } else {
        None
    };
    let band_width = if geo.line_numbers {
        geo.separator_x()
    } else {
        geo.text_x()
    };
    if let Some(mark) = diff {
        let left = geo.gutter_area().x;
        numbers.push(DrawItem::FillRect {
            x: left as f32,
            y,
            w: (band_width - left) as f32,
            h: lh,
            color: diff_color(p.palette, mark.color).bg,
        });
    }
    if marked {
        let width = band_width;
        let left = geo.gutter_area().x;
        numbers.push(DrawItem::FillRect {
            x: left as f32,
            y,
            w: (width - left) as f32,
            h: lh,
            color: p.palette.bookmark.bg,
        });
    }
    // 差分の印の字(印の欄の左端。種類の色のまま)
    if let Some(mark) = diff {
        numbers.extend(text_run(
            p.columns,
            geo.mark_left() as f32,
            y,
            glyph_text(mark.glyph),
            diff_color(p.palette, mark.color).fg,
        ));
    }
    // 行番号(1から。右そろえ)
    let number = number.to_string();
    // 行番号の数字の桁の幅はフォントのまま(文字の間隔を足さない)
    let nx = geo.number_right() as f32 - number.len() as f32 * geo.font.cell_width;
    // 太字・下線は、ブックマーク・差分の色でない、行番号・行番号(変更行)の色の項目のときだけ効く
    let mut plain_item = None;
    let color = if marked {
        p.palette.bookmark.fg
    } else if let Some(mark) = diff {
        diff_color(p.palette, mark.color).fg
    } else if marks && is_modified_line(p.edit.modified_lines, line) {
        plain_item = Some(&p.palette.line_number_modified);
        p.palette.line_number_modified.fg
    } else {
        plain_item = Some(&p.palette.line_number);
        p.palette.line_number.fg
    };
    let mut run = text_run(p.columns, nx, y, &number, color);
    if let Some(item) = plain_item {
        if item.bold
            && let Some(DrawItem::TextRun { cells, spans, .. }) = &mut run
        {
            *spans = vec![TextSpan {
                first: 0,
                end: cells.len(),
                color,
                bold: true,
            }];
        }
        if item.underline {
            let uy = y + geo.font.line_height - UNDERLINE_OFFSET;
            numbers.push(DrawItem::Line {
                x1: nx,
                y1: uy,
                x2: nx + number.len() as f32 * geo.font.cell_width,
                y2: uy,
                width: UNDERLINE_WIDTH,
                color,
            });
        }
    }
    numbers.extend(run);
    // 区切りの文字(行番号の右、半角 1 桁の欄)
    if let Separator::Char(c) = geo.separator {
        numbers.extend(text_run(
            p.columns,
            geo.number_right() as f32,
            y,
            &c.to_string(),
            p.palette.line_number_border.fg,
        ));
    }
}

/// 縦スクロールの状態。読み込み中は、全体の行数を見込みで決める(つまみが読み込みで動きすぎないように)
pub fn vertical_scroll(doc: &Document, geo: &Geometry, vp: &Viewport) -> Scroll {
    let page = geo.full_rows();
    Scroll {
        pos: vp.top_line,
        // パネルが空き行を足しているときは、その分も範囲に入れる(`ViewLimits::max_top` と同じ)
        max: (doc.estimated_lines() + geo.top_pad)
            .saturating_sub(if geo.scroll_past_end { 1 } else { page })
            .max(geo.top_pad),
        page,
    }
}

/// 横スクロールの状態。範囲は、これまでに表示した行の最大の桁数
pub fn horizontal_scroll(geo: &Geometry, vp: &Viewport, max_cols: u32) -> Scroll {
    let page = geo.visible_cols() as usize;
    let content = (max_cols as usize).max(vp.left_col as usize + page);
    Scroll {
        pos: vp.left_col as usize,
        max: content - page,
        page,
    }
}

/// スクロール位置の上限(実際に読み込んだ行数で決まる)
pub fn limits(doc: &Document, geo: &Geometry, max_cols: u32) -> ViewLimits {
    ViewLimits {
        total_lines: doc.buffer.len_lines(),
        full_rows: geo.full_rows(),
        max_cols,
        visible_cols: geo.visible_cols(),
        scroll_past_end: geo.scroll_past_end,
        top_pad: geo.top_pad,
        wrap_max: None,
    }
}

/// 画面に見えている行の、桁数(`total_cols`)の最大。行を短くする編集のあと、横スクロールの範囲を置き直すのに使う
/// (折り返さないとき)。画面の外の長い行は含まない
pub fn visible_max_cols(p: &ScreenParams) -> u32 {
    let geo = p.geometry;
    let vp = p.viewport;
    let rows = geo.visible_rows();
    let blank = geo.top_pad.saturating_sub(vp.top_line).min(rows);
    let first_line = vp.top_line.saturating_sub(geo.top_pad);
    let stop_col = vp.left_col + geo.visible_cols() + 1;
    p.doc
        .buffer
        .lines_from(first_line, rows - blank, line_bytes_cap(p))
        .into_iter()
        .map(|line| line_view(p, line, vp.left_col, stop_col).total_cols)
        .max()
        .unwrap_or(0)
}

/// 縦または横のバーを描く
pub(crate) fn bar_items(
    items: &mut Vec<DrawItem>,
    pal: &Palette,
    area: Rect,
    scroll: &Scroll,
    vertical: bool,
) {
    items.push(fill(area, pal.scroll_bar.bg));
    if !scroll.scrollable() {
        return;
    }
    let track = if vertical { area.h } else { area.w };
    let (start, len) = scroll.thumb(track);
    let thumb = if vertical {
        Rect::new(
            area.x + THUMB_INSET,
            area.y + start,
            area.w - 2 * THUMB_INSET,
            len,
        )
    } else {
        Rect::new(
            area.x + start,
            area.y + THUMB_INSET,
            len,
            area.h - 2 * THUMB_INSET,
        )
    };
    items.push(fill(thumb, pal.scroll_bar.fg));
}

/// 改行コードの名前(ステータスバーと右クリックのメニュー)
pub fn eol_name(kind: EolKind) -> &'static str {
    match kind {
        EolKind::Crlf => strings::EOL_CRLF,
        EolKind::Lf => strings::EOL_LF,
        EolKind::Cr => strings::EOL_CR,
        EolKind::Nel => strings::EOL_NEL,
        EolKind::Ls => strings::EOL_LS,
        EolKind::Ps => strings::EOL_PS,
    }
}

/// ステータスバーの右側の項目(行,桁・選択・文字コード値・文字コード・改行コード・ロック・入力モード・倍率)を並べた文字列と、
/// 文字コード・改行コード・入力モードの欄の位置(文字列の中の桁)
struct StatusFields {
    text: String,
    /// 文字コードの欄の、先頭の桁と桁数
    enc_col: u32,
    enc_cols: u32,
    /// 改行コードの欄の、先頭の桁と桁数
    eol_col: u32,
    eol_cols: u32,
    /// 挿入/上書きの欄の、先頭の桁と桁数
    mode_col: u32,
    mode_cols: u32,
    /// キーマクロの記録中の欄の、先頭の桁と桁数(記録していないときは欄が無く、桁数は 0)
    rec_col: u32,
    rec_cols: u32,
}

/// 欄の位置を求める欄の種類
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Encoding,
    Eol,
    Mode,
    Rec,
    Other,
}

/// 選択の欄の文字。矩形選択、通常の選択(行数と、文字数・バイト数。数え終わるまでは「…」)の順に調べる。選択が無ければ None
fn selection_field(p: &ScreenParams) -> Option<String> {
    if let Some(b) = p.edit.box_sel {
        if b.is_zero_width() {
            return None;
        }
        let lines = b.bottom().line - b.top().line + 1;
        return Some(strings::box_selection_size(lines, b.right() - b.left()));
    }
    // カーソルが 2 つ以上のときは、行数と文字数の代わりにカーソルの数を出す
    if !p.edit.cursors.is_empty() {
        return Some(strings::cursor_count(p.edit.cursors.len() + 1));
    }
    let sel = p.edit.selection;
    if sel.is_empty() {
        return None;
    }
    let lines = crate::status::selection_lines(&p.doc.buffer, sel.start(), sel.end());
    let count = p
        .edit
        .sel_count
        .map_or_else(|| "…".to_string(), |n| n.to_string());
    Some(strings::selection_size(
        lines,
        &count,
        p.edit.status.selection_bytes,
    ))
}

/// キャレットの位置の文字コード値の欄の文字。出せないとき(行の終わりより右のフリーカーソル・表形式表示・読み込み中)は None
fn code_field(p: &ScreenParams) -> Option<String> {
    if p.edit.free_col.is_some() || p.edit.table_cell.is_some() || p.doc.is_loading() {
        return None;
    }
    let under = crate::status::caret_under(&p.doc.buffer, p.edit.selection.caret);
    Some(crate::status::caret_code_text(
        under,
        p.doc.code,
        &p.edit.status.code,
    ))
}

/// ステータスバーの右側の項目。
/// 改行コードの欄は入力改行コード。文書に2種類以上の改行があれば「(混在)」を付ける
fn status_fields(p: &ScreenParams) -> StatusFields {
    let doc = p.doc;
    // 文字コードの名前。BOM 付きは「 BOM付」(英語では「 BOM」)を付ける
    let encoding = if doc.bom && doc.code.bom_allowed() {
        format!("{}{}", doc.code.status_name(), strings::bom_suffix())
    } else {
        doc.code.status_name().to_string()
    };
    let encoding = encoding.as_str();
    let mixed = if doc.eol_counts().is_mixed() {
        strings::eol_mixed_suffix()
    } else {
        ""
    };
    let eol = format!("{}{mixed}", eol_name(doc.input_eol));
    // キャレットの位置(1から。桁は表示の桁。設定によっては文字の数)
    let caret = p.edit.selection.caret;
    let line = doc.buffer.line_of(caret);
    // フリーカーソルのときは、行の終わりより右の桁を数える
    let col =
        match p.edit.free_col {
            Some(free) => free,
            None if p.edit.status.column_by_char => u32::try_from(
                crate::status::chars_in_line_before(&doc.buffer, line, caret),
            )
            .unwrap_or(u32::MAX),
            None => col_at(&doc.buffer, p.columns, line, caret),
        };
    let mode = if p.edit.overwrite {
        strings::mode_overwrite()
    } else {
        strings::mode_insert()
    };
    let caret_text = match p.edit.table_cell {
        Some((row, col)) => strings::table_position(row, col),
        None => strings::caret_position(line + 1, col + 1),
    };
    // 拡大縮小しているときだけ、倍率を右端に出す
    let zoom = p.edit.zoom_percent.map(|z| format!("{z}%"));
    let mut parts: Vec<(Spot, String)> = vec![(Spot::Other, caret_text)];
    parts.extend(selection_field(p).map(|s| (Spot::Other, s)));
    parts.extend(code_field(p).map(|s| (Spot::Other, s)));
    parts.push((Spot::Encoding, encoding.to_string()));
    parts.push((Spot::Eol, eol));
    // 選択のロックの間は、挿入/上書きの欄の左に出す
    if let Some(lock) = p.edit.lock {
        parts.push((
            Spot::Other,
            strings::lock_name(lock == reppuu_core::SelLock::Box).to_string(),
        ));
    }
    // キーマクロを記録しているウィンドウだけ、挿入/上書きの欄の左に「REC」の欄を出す
    if p.edit.recording {
        parts.push((Spot::Rec, strings::status_macro_rec().to_string()));
    }
    parts.push((Spot::Mode, mode.to_string()));
    parts.extend(zoom.map(|z| (Spot::Other, z)));
    // ステータスバーの文字は、本文の桁そろえをしない。欄の位置は、前の欄までを並べた文字列から求める
    let plain = p.columns.plain();
    let mut fields = StatusFields {
        text: String::new(),
        enc_col: 0,
        enc_cols: 0,
        eol_col: 0,
        eol_cols: 0,
        mode_col: 0,
        mode_cols: 0,
        rec_col: 0,
        rec_cols: 0,
    };
    for (i, (spot, part)) in parts.iter().enumerate() {
        if i > 0 {
            fields.text.push_str(STATUS_GAP);
        }
        let at = (plain.total_cols(&fields.text), plain.total_cols(part));
        match spot {
            Spot::Encoding => (fields.enc_col, fields.enc_cols) = at,
            Spot::Eol => (fields.eol_col, fields.eol_cols) = at,
            Spot::Mode => (fields.mode_col, fields.mode_cols) = at,
            Spot::Rec => (fields.rec_col, fields.rec_cols) = at,
            Spot::Other => {}
        }
        fields.text.push_str(part);
    }
    fields
}

/// ステータスバーの余白(物理ピクセル)
fn status_margin(cw: f32) -> f32 {
    (cw * STATUS_MARGIN_CELLS).round()
}

/// 右側の項目を並べた文字列の左端の x。バーの右端にそろえる
fn status_fields_x(status: &Rect, margin: f32, cw: f32, p: &ScreenParams, f: &StatusFields) -> f32 {
    let width = p.columns.plain().total_cols(&f.text) as f32 * cw;
    (status.right() as f32 - margin - width).max(margin)
}

/// ステータスバーの改行コードの欄の矩形(物理ピクセル。右クリックの判定に使う)。
/// ウィンドウが小さくて欄が見えないときも、描くときと同じ位置を返す
pub fn status_eol_rect(p: &ScreenParams) -> Rect {
    status_field_rect(p, |f| (f.eol_col, f.eol_cols))
}

/// ステータスバーの文字コードの欄の矩形(物理ピクセル。ダブルクリックの判定に使う)
pub fn status_encoding_rect(p: &ScreenParams) -> Rect {
    status_field_rect(p, |f| (f.enc_col, f.enc_cols))
}

/// ステータスバーの挿入/上書きの欄の矩形(物理ピクセル。ダブルクリックの判定に使う)
pub fn status_mode_rect(p: &ScreenParams) -> Rect {
    status_field_rect(p, |f| (f.mode_col, f.mode_cols))
}

/// ステータスバーのキーマクロの記録中の欄の矩形(物理ピクセル。ダブルクリックの判定に使う)。
/// 記録していないときは欄が無く、幅が 0 の矩形
pub fn status_rec_rect(p: &ScreenParams) -> Rect {
    status_field_rect(p, |f| (f.rec_col, f.rec_cols))
}

fn status_field_rect(p: &ScreenParams, pick: impl Fn(&StatusFields) -> (u32, u32)) -> Rect {
    let status = p.geometry.status();
    let cw = p.geometry.font.cell_width;
    let f = status_fields(p);
    let fx = status_fields_x(&status, status_margin(cw), cw, p, &f);
    let (col, cols) = pick(&f);
    let x = fx + col as f32 * cw;
    let right = x + cols as f32 * cw;
    Rect::new(
        x.round() as i32,
        status.y,
        (right.round() as i32 - x.round() as i32).max(0),
        status.h,
    )
}

/// ウィンドウのタイトル: 「ファイル名 - 烈風エディタ」。新規は「(無題)」、変更があれば名前の前に「*」
pub fn window_title(doc: &Document) -> String {
    window_title_in_mode(doc, false)
}

/// `window_title` の、ビューモードのときは後ろに「 (ビューモード)」を付ける版
pub fn window_title_in_mode(doc: &Document, view_mode: bool) -> String {
    window_title_named(doc, view_mode, None)
}

/// `window_title_in_mode` の、文書にパスが無いときの名前(「(無題)」の代わり)を渡せる版。
/// Grep の結果のウィンドウの題に使う。パスがあれば、ファイル名が優先
pub fn window_title_named(doc: &Document, view_mode: bool, untitled_name: Option<&str>) -> String {
    window_title_full(doc, view_mode, false, untitled_name)
}

/// `window_title_named` の、上書き禁止(`read_only`)のときは後ろに「 (上書き禁止)」を付ける版。
/// ビューモードのときは「 (ビューモード)」だけを付ける
pub fn window_title_full(
    doc: &Document,
    view_mode: bool,
    read_only: bool,
    untitled_name: Option<&str>,
) -> String {
    window_title_marked(doc, view_mode, read_only, false, untitled_name)
}

/// `window_title_full` の、復元した文書(`recovered`)のときは「 (復元)」を、ビューモード・上書き禁止の印の前に付ける版
pub fn window_title_marked(
    doc: &Document,
    view_mode: bool,
    read_only: bool,
    recovered: bool,
    untitled_name: Option<&str>,
) -> String {
    let name = doc.path.as_ref().and_then(|p| p.file_name()).map_or_else(
        || untitled_name.map_or_else(|| strings::untitled().to_string(), str::to_string),
        |n| n.to_string_lossy().into_owned(),
    );
    let star = if doc.modified { "*" } else { "" };
    let suffix = if view_mode {
        strings::view_mode_suffix()
    } else if read_only {
        strings::read_only_suffix()
    } else {
        ""
    };
    let recovered = if recovered {
        strings::recovered_suffix()
    } else {
        ""
    };
    format!("{star}{name} - {}{recovered}{suffix}", strings::app_name())
}

/// 変換中の文字列(IME)。本文には入れず、キャレットの位置に下線付きで描く
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    /// 変換中の文字列の中のカーソル(バイト位置の範囲)
    pub cursor: Option<(usize, usize)>,
}

/// 検索マークのコールバック: 本文範囲(および超長い行の区間か)を受け取り、一致範囲を返す
/// (`view` が `search` に依存しないよう、呼び出し側が照合する)
pub type MarkFn<'a> = &'a dyn Fn(Range<usize>, bool) -> Vec<Range<usize>>;

/// 検索マークの色番号コールバック: `MarkFn` が返した一致範囲を受け取り、色番号(0 から。
/// 0 は「検索文字列」、1 は「検索文字列2」…)を返す
pub type MarkColorFn<'a> = &'a dyn Fn(Range<usize>) -> usize;

/// 本文の上に重ねるパネル領域(`ui` が生成した描画命令。`view` は `ui` に依存しない)
#[derive(Clone, Copy)]
pub struct PanelLayer<'a> {
    pub rect: Rect,
    pub items: &'a [DrawItem],
}

/// カーソル行の見せ方(タイプごとの設定)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorLine {
    /// 表示行の下端に線を引く
    pub underline: bool,
    /// 表示行の背景を塗る
    pub background: bool,
}

/// 強調する対括弧の 2 つの字: それぞれ本文の位置の範囲 (始まり, 終わり)
pub type BracketPair = [(usize, usize); 2];

/// 編集中の見た目に関わる状態
#[derive(Clone, Copy)]
pub struct EditView<'a> {
    pub selection: Selection,
    /// 主なカーソル(`selection`)のほかのカーソル(位置の順で、重ならない)。キャレットと選択を同じ見た目で描く
    pub cursors: &'a [TextCursor],
    /// 上書きモード(キャレットが箱になる)
    pub overwrite: bool,
    /// 点滅の表示側か
    pub caret_visible: bool,
    /// キャレットの形(挿入モードの見た目)
    pub caret_style: CaretStyle,
    pub preedit: Option<&'a Preedit>,
    /// 保存中の進捗(0〜100)。保存中でなければ None
    pub save_percent: Option<u32>,
    /// 検索マーク(一致の背景を塗る)。無ければ None
    pub marks: Option<MarkFn<'a>>,
    /// 検索マークの色の番号を決める関数。無ければ、どの一致も 0 番(「検索文字列」の 1 色)
    pub mark_color: Option<MarkColorFn<'a>>,
    /// 本文の上端に重ねるパネル。無ければ None
    pub panel: Option<PanelLayer<'a>>,
    /// ウィンドウ上端のツールバー(`ui` が生成した描画命令。`Geometry::toolbar_height` が 0 でなければ渡す)。
    /// 無ければ None
    pub toolbar: Option<PanelLayer<'a>>,
    /// タブバー(`ui` が生成した描画命令。`Geometry::tabbar_height` が 0 でなければ渡す)。無ければ None
    pub tabbar: Option<PanelLayer<'a>>,
    /// ファンクションキーバー(`ui` が生成した描画命令。`Geometry::function_keys_height` が 0 でなければ渡す)。無ければ None
    pub function_keys: Option<PanelLayer<'a>>,
    /// ステータスバー左側の通知(読み込み・保存の進捗があれば、そちらを優先する)
    pub notice: Option<&'a str>,
    /// ステータスバーの左側に、読み込みの進捗と同じ位置・同じ優先で出す進み具合の文(あれば読み込みの進捗より先に出す)。
    /// 読み込みと同じ扱いで書き足している文書(Grep の結果)が使う
    pub progress: Option<&'a str>,
    /// 折り返しているとき、キャレットが表示行の境目にあれば前の表示行の終わりに描く
    pub caret_upstream: bool,
    /// 出す記号(空白・タブ・全角空白・改行・EOF)。既定は何も出さない
    pub symbols: Symbols,
    /// 拡大縮小の倍率(%)。設定の大きさと違うときだけ Some(ステータスバーに出す)
    pub zoom_percent: Option<u32>,
    /// 矩形選択(あれば、背景を行の終わりより右も含めて四角く塗り、キャレットは矩形のキャレットの角に描く)
    pub box_sel: Option<reppuu_core::BoxSel>,
    /// 選択のロック(ステータスバーに「範囲選択」「矩形選択」と出す)
    pub lock: Option<reppuu_core::SelLock>,
    /// キーマクロを記録している(ステータスバーに「REC」の欄を出す)
    pub recording: bool,
    /// フリーカーソル: キャレットが行の終わりより右にあるときの、表示行の中の桁
    pub free_col: Option<u32>,
    /// ブックマークのある論理行(昇順。行番号の欄の印)。無ければ空
    pub bookmarks: &'a [usize],
    /// 変更した論理行の範囲(昇順で重ならない。両端を含む。行番号の色)。無ければ空
    pub modified_lines: &'a [(usize, usize)],
    /// 差分の印(昇順で重ならない範囲。印の欄・行番号の色)。無ければ空。印の欄を出すかは区画の `mark_cols`
    pub diff_marks: &'a [DiffRange],
    /// カーソル行(キャレットのある表示行)の見せ方。既定は何も出さない
    pub cursor_line: CursorLine,
    /// 強調する対括弧(呼び出し側が、見えている範囲で求めたもの)。無ければ None。変換中は塗らない
    pub brackets: Option<BracketPair>,
    /// 色分け(コメント・文字列・キーワードなどの文字の色)。無ければ None で、文字は本文の色だけ。変換中の行は付けない
    pub highlight: Option<HighlightFn<'a>>,
    /// 表形式表示の今のセル(レコードの番号, 列の番号。どちらも 1 から)。あればステータスバーの「行,桁」の欄に出す
    pub table_cell: Option<(usize, usize)>,
    /// ステータスバーの表示の設定(文字コード値の見せ方・選択のバイト数・桁の数え方)
    pub status: StatusOptions,
    /// 選択の文字数(バイト数)。数え終わっていなければ None(ステータスバーに「…」を出す)
    pub sel_count: Option<u64>,
    /// 本文の線と偶数行の背景色(指定桁縦線・カーソル位置縦線・ノート線・偶数行)。既定は何も描かない
    pub guides: Guides,
    /// ウィンドウの IME が開いているか(キャレット色の選択用。描画時に取得した値)
    pub ime_on: bool,
    /// 背景画像(今のタイプが指定しているとき)。本文の領域の、背景色の上・ほかの塗りの下に描く。無ければ None
    pub background: Option<&'a Background>,
}

impl EditView<'_> {
    /// キャレットも選択も無い状態(先頭にキャレット、点滅は表示側)
    pub fn plain() -> EditView<'static> {
        EditView {
            selection: Selection::at(0),
            cursors: &[],
            overwrite: false,
            caret_visible: true,
            caret_style: CaretStyle::default(),
            preedit: None,
            save_percent: None,
            marks: None,
            mark_color: None,
            panel: None,
            toolbar: None,
            tabbar: None,
            function_keys: None,
            notice: None,
            progress: None,
            caret_upstream: false,
            symbols: Symbols::default(),
            zoom_percent: None,
            box_sel: None,
            lock: None,
            recording: false,
            free_col: None,
            bookmarks: &[],
            modified_lines: &[],
            diff_marks: &[],
            cursor_line: CursorLine::default(),
            brackets: None,
            highlight: None,
            table_cell: None,
            status: StatusOptions::default(),
            sel_count: None,
            guides: Guides::default(),
            ime_on: false,
            background: None,
        }
    }
}

/// オートスクロールの起点の印の丸の半径(物理ピクセル)。行の高さ `line_height` の 0.9 倍
pub fn autoscroll_mark_radius(line_height: f32) -> f32 {
    (line_height * 0.9).round()
}

/// オートスクロールの起点の印: 丸(縁取り)と、その中の上下左右の三角。`(cx, cy)` が中心、`r` が半径(物理ピクセル)。
/// 縁と三角は `fg`(本文の字の色)、丸の中は `bg`(本文の背景)
pub fn push_autoscroll_mark(
    items: &mut Vec<DrawItem>,
    (cx, cy): (f32, f32),
    r: f32,
    fg: Color,
    bg: Color,
) {
    let ring = (r / 8.0).round().max(1.0);
    let disc = |radius: f32, color: Color| DrawItem::RoundRect {
        x: cx - radius,
        y: cy - radius,
        w: radius * 2.0,
        h: radius * 2.0,
        radius,
        color,
    };
    items.push(disc(r, fg));
    items.push(disc(r - ring, bg));
    // 三角: 中心から `reach` の所に頂点、`len` の長さで広がる。1 ピクセルの段で描く
    let reach = (r * 0.7).round();
    let len = (r * 0.35).round().max(2.0) as i32;
    let half = (r * 0.25).max(1.0);
    for i in 0..len {
        let w = (half * (i as f32 + 1.0) / len as f32).max(0.5) * 2.0;
        let d = reach - i as f32;
        let h = 1.0;
        // 上・下
        items.push(fill_f(cx - w / 2.0, cy - d, w, h, fg));
        items.push(fill_f(cx - w / 2.0, cy + d - h, w, h, fg));
        // 左・右
        items.push(fill_f(cx - d, cy - w / 2.0, h, w, fg));
        items.push(fill_f(cx + d - h, cy - w / 2.0, h, w, fg));
    }
}

fn fill_f(x: f32, y: f32, w: f32, h: f32, color: Color) -> DrawItem {
    DrawItem::FillRect { x, y, w, h, color }
}

/// カーソル行の線と背景を引く横の範囲: 行番号の欄の右から、本文の領域の右端まで
/// (横スクロールしていても、欄の端から端まで)
pub(crate) fn cursor_line_span(geo: &Geometry) -> (f32, f32) {
    let left = geo.gutter_area().right() as f32;
    (left, geo.rows_area().right() as f32 - left)
}

/// カーソル行の背景(表示行 1 つぶん。`y` は表示行の上端)
pub(crate) fn cursor_line_background(p: &ScreenParams, y: f32, lh: f32) -> DrawItem {
    let (x, w) = cursor_line_span(p.geometry);
    DrawItem::FillRect {
        x,
        y,
        w,
        h: lh,
        color: p.palette.cursor_line_background.bg,
    }
}

/// カーソル行の下線(表示行の下端の 1 本。太さは変換中の下線と同じ)
pub(crate) fn cursor_line_underline(p: &ScreenParams, y: f32) -> DrawItem {
    let (x, w) = cursor_line_span(p.geometry);
    let uy = y + p.geometry.line_height() as f32 - UNDERLINE_WIDTH;
    DrawItem::Line {
        x1: x,
        y1: uy,
        x2: x + w,
        y2: uy,
        width: UNDERLINE_WIDTH,
        color: p.palette.cursor_line_underline.fg,
    }
}

/// 変換中の文字列があるか
pub(crate) fn is_composing(p: &ScreenParams) -> bool {
    p.edit.preedit.is_some_and(|pre| !pre.text.is_empty())
}

/// 検索マークの一致 `m` の、検索文字列の色の番号(色を決める関数が無ければ 0)
pub(crate) fn mark_color_of(p: &ScreenParams, m: &Range<usize>) -> usize {
    p.edit.mark_color.map_or(0, |f| f(m.clone()))
}

/// 強調する対括弧のうち、本文の位置 `start..end` の中にある字の、(始まり, 終わり)。変換中は無し
pub(crate) fn brackets_in(p: &ScreenParams, start: usize, end: usize) -> Vec<(usize, usize)> {
    match p.edit.brackets {
        Some(pair) if !is_composing(p) => pair
            .into_iter()
            .filter(|&(a, b)| a >= start && b <= end)
            .collect(),
        _ => Vec::new(),
    }
}

/// 1行を描くときの、キャレットまわりの情報
struct CaretSpot {
    /// 変換中の文字列を差し込んだ、表示用の行の文字列
    text: String,
    /// キャレットの桁
    col: u32,
    /// キャレットの位置の書記素の桁数(上書きモードの箱の幅。行末では1)
    cols: u32,
    /// 変換中の文字列の桁の範囲(下線)
    underline: Option<(u32, u32)>,
}

pub(crate) fn floor_char_boundary(s: &str, mut at: usize) -> usize {
    at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// 行の終わりに出す記号(改行の形、文書の最後の「[EOF]」)。内容を `cap` で切った行は終わりが分からないので出さない
fn line_end_mark(p: &ScreenParams, view: &LineView, total_lines: usize) -> EndMark {
    let line = &view.line;
    if line.truncated && view.whole.is_none() {
        return EndMark::default();
    }
    let end = view.whole.map_or(line.start + line.text.len(), |(_, e)| e);
    let eol = eol_kind_at(p.doc, end);
    EndMark {
        col: view.total_cols,
        eol,
        eof: eol.is_none() && line.number + 1 == total_lines && !p.doc.is_loading(),
        wrapped: false,
    }
}

/// 描く1行。普通の行は行全体。区間に分けた長い行(`segments.rs`)は、見える桁にかかる区間だけの文字列
struct LineView {
    line: Line,
    /// `line.text` の先頭桁(長い行ではウィンドウ区間先頭の開始桁。通常行は 0)
    col0: u32,
    /// 区間に分けた行: (行頭の位置, 行の内容の終わりの位置)
    whole: Option<(usize, usize)>,
    /// 行全体の桁数(横スクロールの範囲)
    total_cols: u32,
}

/// 行を描くための形にする。長い行は、桁 `left_col` から `stop_col` にかかる区間だけを読む
fn line_view(p: &ScreenParams, line: Line, left_col: u32, stop_col: u32) -> LineView {
    if line.long
        && let Some(ll) = p.doc.buffer.long_line(line.start)
    {
        let (rel, col0, text) = ll.window(&p.doc.buffer, left_col, stop_col);
        return LineView {
            line: Line {
                number: line.number,
                start: line.start + rel,
                text,
                truncated: false,
                long: true,
            },
            col0,
            whole: Some((line.start, line.start + ll.len())),
            total_cols: ll.total_cols(),
        };
    }
    let total_cols = p.columns.total_cols(&line.text);
    LineView {
        line,
        col0: 0,
        whole: None,
        total_cols,
    }
}

/// 行を測る桁の数え方。区間に分けた長い行(`long`)は、桁そろえをしない(区間の情報と同じ数え方)
pub(crate) fn line_columns(columns: &Columns, long: bool) -> &Columns {
    if long { columns.plain() } else { columns }
}

/// 桁 `col` の画面上の x(桁 0 の左端は `origin`、横スクロールは `left_col`)。
/// 超長い行の桁は 1000 万を超えるので、f32 のまま引き算せず、整数で引いてから掛ける
pub(crate) fn col_x(origin: f32, left_col: u32, col: u32, cw: f32) -> f32 {
    origin + (i64::from(col) - i64::from(left_col)) as f32 * cw
}

/// カーソル位置縦線を引く桁(キャレットの桁。矩形選択中は矩形のキャレットの桁、フリーカーソルは行の終わりより右の桁)
fn caret_guide_col(p: &ScreenParams) -> u32 {
    if let Some(bs) = p.edit.box_sel {
        return bs.caret.col;
    }
    let buf = &p.doc.buffer;
    let caret = p.edit.selection.caret;
    p.edit
        .free_col
        .unwrap_or_else(|| reppuu_core::col_at(buf, p.columns, buf.line_of(caret), caret))
}

/// 行にキャレットがあれば、その情報を作る。キャレットが(切り詰めた)行の文字列の外にあれば None
fn caret_spot(p: &ScreenParams, view: &LineView) -> Option<CaretSpot> {
    let line = &view.line;
    let off = p.edit.selection.caret.checked_sub(line.start)?;
    if off > line.text.len() || !line.text.is_char_boundary(off) {
        return None;
    }
    let col0 = view.col0;
    let columns = line_columns(p.columns, view.whole.is_some());
    let mut text = line.text.clone();
    let mut underline = None;
    let mut caret_off = off;
    if let Some(pre) = p.edit.preedit
        && !pre.text.is_empty()
    {
        text.insert_str(off, &pre.text);
        let cursor = pre
            .cursor
            .map_or(pre.text.len(), |c| floor_char_boundary(&pre.text, c.0));
        caret_off = off + cursor;
        underline = Some((
            columns.col_at_byte_from(&text, col0, off),
            columns.col_at_byte_from(&text, col0, off + pre.text.len()),
        ));
    }
    let mut col = columns.col_at_byte_from(&text, col0, caret_off);
    // 矩形選択のキャレットは、行の終わりより右の桁にも置ける
    if let Some(bs) = p.edit.box_sel
        && underline.is_none()
        && bs.caret.row.line == line.number
    {
        col = bs.caret.col;
    }
    // フリーカーソルのキャレットは、行の終わりより右の桁に描く
    if let Some(fc) = p.edit.free_col
        && underline.is_none()
    {
        col = fc;
    }
    let cols = caret_cols(columns, &text[caret_off..], col);
    Some(CaretSpot {
        text,
        col,
        cols,
        underline,
    })
}

/// キャレットの下の書記素の桁数(上書きモードの箱の幅。行末では 1)。`rest` はキャレットから後ろの文字列
pub(crate) fn caret_cols(columns: &Columns, rest: &str, col: u32) -> u32 {
    columns
        .cells_from(rest, col)
        .next()
        .map_or(1, |c| c.cols.max(1))
}

/// ほかのカーソル(主なカーソルを除く)の、位置 `caret` のキャレットの (桁, 下の字の桁数)。
/// キャレットが(切り詰めた)行の文字列の外にあれば None
fn extra_caret(p: &ScreenParams, view: &LineView, caret: usize) -> Option<(u32, u32)> {
    let line = &view.line;
    let off = caret.checked_sub(line.start)?;
    if off > line.text.len() || !line.text.is_char_boundary(off) {
        return None;
    }
    let columns = line_columns(p.columns, view.whole.is_some());
    let col = columns.col_at_byte_from(&line.text, view.col0, off);
    Some((col, caret_cols(columns, &line.text[off..], col)))
}

/// 位置の順で重ならないカーソルの並びのうち、本文の位置 `start` から `end` まで(両端を含む)にかかるもの
fn cursors_in(cursors: &[TextCursor], start: usize, end: usize) -> &[TextCursor] {
    let from = cursors.partition_point(|c| c.sel.end() < start);
    let rest = &cursors[from..];
    &rest[..rest.partition_point(|c| c.sel.start() <= end)]
}

/// 論理行 `line` の `start` から `end` までに描く、ほかのカーソル。
/// 変換中は、主なカーソルのある論理行には描かない(変換中の文字列で桁がずれるため)
pub(crate) fn cursors_on_line<'a>(
    p: &ScreenParams<'a>,
    line: usize,
    start: usize,
    end: usize,
) -> &'a [TextCursor] {
    if p.edit.cursors.is_empty()
        || (is_composing(p) && line == p.doc.buffer.line_of(p.edit.selection.caret))
    {
        return &[];
    }
    cursors_in(p.edit.cursors, start, end)
}

/// 行の文字列の中で選択されている桁の範囲(主なカーソルの選択か、矩形選択)
fn selection_cols(p: &ScreenParams, view: &LineView, total_lines: usize) -> Option<(u32, u32)> {
    // 矩形選択: 矩形のかかる行の [左, 右) を、行の終わりより右も含めて塗る
    if let Some(bs) = p.edit.box_sel {
        let n = view.line.number;
        let hit = n >= bs.top().line && n <= bs.bottom().line && bs.left() < bs.right();
        return hit.then_some((bs.left(), bs.right()));
    }
    if is_composing(p) {
        return None;
    }
    range_cols(p, view, total_lines, p.edit.selection)
}

/// 行の文字列の中で、選択 `sel` がかかる桁の範囲(改行まで選択していれば、1桁ぶん広げる)
fn range_cols(
    p: &ScreenParams,
    view: &LineView,
    total_lines: usize,
    sel: Selection,
) -> Option<(u32, u32)> {
    if sel.is_empty() {
        return None;
    }
    let line = &view.line;
    let (s, e) = (sel.start(), sel.end());
    // 区間に分けた行は、窓ではなく行全体の範囲で調べ、桁は区間の情報から求める
    let (ls, le) = view
        .whole
        .unwrap_or((line.start, line.start + line.text.len()));
    if e <= ls || s > le {
        return None;
    }
    let (a, b) = (s.max(ls), e.min(le));
    let covers_eol = e > le && line.number + 1 < total_lines && !line.truncated;
    let (col_a, col_b) = if view.whole.is_some() {
        (
            col_at(&p.doc.buffer, p.columns, line.number, a),
            col_at(&p.doc.buffer, p.columns, line.number, b),
        )
    } else {
        (
            p.columns.col_at_byte(&line.text, a - ls),
            p.columns.col_at_byte(&line.text, b - ls),
        )
    };
    let col_b = col_b + u32::from(covers_eol);
    (col_a < col_b).then_some((col_a, col_b))
}

/// キャレットの幅(挿入モードの縦線の太さ)
fn caret_bar_width(cw: f32) -> f32 {
    (cw / 3.5).round().max(1.0)
}

/// キャレットの形
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaretStyle {
    /// 挿入は細い縦線、上書きは 1 文字大の箱
    #[default]
    Windows,
    /// 挿入は 1 文字幅で行の高さの約半分の四角(行の下端にそろえる)、上書きは 1 文字大の箱
    Dos,
}

/// キャレットの描画命令。`(x, y)` は行の左上、`(cell_w, line_h)` は半角 1 桁の幅と行の高さ、
/// `cols` はキャレットの下の文字の桁数(行の終わりは 1)
pub fn caret_for(
    style: CaretStyle,
    overwrite: bool,
    (x, y): (f32, f32),
    (cell_w, line_h): (f32, f32),
    cols: u32,
    color: Color,
) -> Caret {
    let box_w = cols.max(1) as f32 * cell_w;
    if overwrite {
        return Caret {
            x,
            y,
            w: box_w,
            h: line_h,
            shape: CaretShape::Box,
            color,
        };
    }
    match style {
        CaretStyle::Windows => Caret {
            x,
            y,
            w: caret_bar_width(cell_w),
            h: line_h,
            shape: CaretShape::Bar,
            color,
        },
        CaretStyle::Dos => {
            let h = (line_h / 2.0).round().max(2.0).min(line_h);
            Caret {
                x,
                y: y + line_h - h,
                w: box_w,
                h,
                shape: CaretShape::Bar,
                color,
            }
        }
    }
}

/// 1行から読む最大のバイト数(見える桁と、行の最大の桁数の見積もりのため)
pub(crate) fn line_bytes_cap(p: &ScreenParams) -> usize {
    let need_cols = p.viewport.left_col as usize + p.geometry.visible_cols() as usize + 2;
    (need_cols * BYTES_PER_COL).max(LINE_BYTES_MIN)
}

/// キャレットの画面上の矩形(物理ピクセル。IME 候補ウィンドウの位置決めに使う)。画面外なら None
pub fn caret_rect(p: &ScreenParams) -> Option<Rect> {
    if p.wrap.spec.is_on() {
        return wrapscreen::caret_rect(p);
    }
    let geo = p.geometry;
    let buf = &p.doc.buffer;
    let line_no = buf.line_of(p.edit.selection.caret);
    let row = (line_no + geo.top_pad).checked_sub(p.viewport.top_line)?;
    if row >= geo.visible_rows() {
        return None;
    }
    let cw = geo.metrics.cell_width;
    let line = buf.lines_from(line_no, 1, line_bytes_cap(p)).pop()?;
    let left_col = p.viewport.left_col;
    let view = line_view(p, line, left_col, left_col + geo.visible_cols() + 1);
    let spot = caret_spot(p, &view)?;
    let x = col_x(geo.text_x() as f32, left_col, spot.col, cw);
    Some(Rect::new(
        x.round() as i32,
        geo.row_y(row),
        cw.round() as i32,
        geo.line_height(),
    ))
}

/// 本文位置 `pos` の画面上の矩形(物理ピクセル。ドラッグ&ドロップのドロップ位置インジケータに使う)。画面外なら None
pub fn caret_rect_at(p: &ScreenParams, pos: usize) -> Option<Rect> {
    let edit = EditView {
        selection: Selection::at(pos),
        preedit: None,
        box_sel: None,
        free_col: None,
        ..p.edit
    };
    let q = ScreenParams {
        doc: p.doc,
        geometry: p.geometry,
        columns: p.columns,
        viewport: p.viewport,
        edit,
        wrap: p.wrap,
        palette: p.palette,
    };
    caret_rect(&q)
}

/// `dirty`(物理ピクセル)に重なる部分の描画命令リストを作る。
/// `max_cols` は、表示した行の最大の桁数(横スクロールの範囲)。行を読むたびに増える
pub fn build_screen(p: &ScreenParams, dirty: Rect, max_cols: &mut u32) -> DrawList {
    let mut list = build_pane(p, dirty, max_cols);
    push_window_bands(&mut list, p, dirty);
    list
}

/// ペインの中(本文・ルーラー・行番号の欄・パネル・スクロールバー)の描画命令リストを作る。
/// 重ね順は、本文 → ルーラー → 行番号の欄 → パネル → スクロールバー・隅。ペインの外は描かない
pub fn build_pane(p: &ScreenParams, dirty: Rect, max_cols: &mut u32) -> DrawList {
    let pal = p.palette;
    let mut list = DrawList::new(pal.text.bg);
    let geo = p.geometry;
    let (cw, lh) = (geo.metrics.cell_width, geo.metrics.line_height);
    if cw <= 0.0 || lh <= 0.0 {
        return list;
    }
    // 背景画像は、命令の先頭(背景色の上、ほかの塗りの下)。描き直す範囲が本文の領域に掛かるときだけ
    if let Some(bg) = p.edit.background {
        let text = geo.text_area();
        if hits(&dirty, &text) {
            list.items
                .push(DrawItem::Image(image_layer(text, bg, scrolled_px(p))));
        }
    }
    let rows_area = geo.rows_area();
    let vp = p.viewport;
    let lh_px = geo.line_height().max(1);
    let total_lines = p.doc.buffer.len_lines();
    let caret_line = p.doc.buffer.line_of(p.edit.selection.caret);
    // カーソル行の論理行(矩形選択中は矩形のキャレットの行)
    let cursor_line_no = p.edit.box_sel.map_or(caret_line, |bs| bs.caret.row.line);

    // 本文(行番号の領域も含めて行ごとに処理する)
    let dirty_rows = dirty.intersect(&rows_area);
    let mut numbers: Vec<DrawItem> = Vec::new();
    // 本文の文字・記号の桁の幅に足す、文字の間隔(0 なら何も足さない)
    let char_extra = geo.metrics.cell_width - geo.font.cell_width;
    if char_extra > 0.0 && dirty_rows.is_some() {
        list.items.push(DrawItem::CellSpacing(char_extra));
    }
    if let Some(d) = dirty_rows
        && p.wrap.spec.is_on()
    {
        // 折り返しているとき(表示行ごとに描く)
        wrapscreen::body(p, d, &mut list.items, &mut numbers);
    } else if let Some(d) = dirty_rows {
        // 画面の行の番号は、本文の領域(ルーラーの下)の上端から数える
        let top = geo.rows_top();
        let first_row = ((d.y - top) / lh_px) as usize;
        let last_row = ((d.bottom() - 1 - top) / lh_px) as usize;
        let rows = last_row - first_row + 1;
        // 表示位置は、先頭に `top_pad` 行の空き行(本文の無い行)を足した行の数え方。空き行は背景だけで、行番号も出さない
        let virtual_first = vp.top_line + first_row;
        let blank = geo.top_pad.saturating_sub(virtual_first).min(rows);
        let first_line = virtual_first.saturating_sub(geo.top_pad);
        let origin = geo.text_x() as f32;
        let stop_col = vp.left_col + geo.visible_cols() + 1;
        let body_rows = rows - blank;
        let body = if body_rows == 0 {
            Vec::new()
        } else {
            p.doc
                .buffer
                .lines_from(first_line, body_rows, line_bytes_cap(p))
        };
        // 描き直す範囲が行番号の欄(と本文との間の余白)だけで、本文の領域に掛からないときは、本文の文字を作らない
        // (横スクロールしていなければ、本文の文字は本文の左端より左には出ない。桁が変わったときの、行番号の欄だけの描き直しが軽くなる)
        let gutter_only = vp.left_col == 0 && d.intersect(&geo.text_area()).is_none();
        // カーソル位置縦線を引く桁
        let guide_caret_col = p.edit.guides.cursor_column.then(|| caret_guide_col(p));
        let drawn = body.len();
        for (i, line) in body.into_iter().enumerate() {
            let y = geo.row_y(first_row + blank + i) as f32;
            if gutter_only {
                push_line_number(p, &mut numbers, line.number, y, lh);
                continue;
            }
            // 区間に分けた長い行は、見える桁にかかる区間だけを読む
            let view = line_view(p, line, vp.left_col, stop_col);
            let line = &view.line;
            let columns = line_columns(p.columns, view.whole.is_some());
            *max_cols = (*max_cols).max(view.total_cols);
            // キャレットの行は、変換中の文字列を差し込んだ文字列で描く
            let spot = (line.number == caret_line)
                .then(|| caret_spot(p, &view))
                .flatten();
            let text = spot
                .as_ref()
                .map_or(line.text.as_str(), |s| s.text.as_str());
            // カーソル行の背景(いちばん下)
            let on_cursor_line = line.number == cursor_line_no;
            // 偶数行の背景(カーソル行の背景より下)
            if p.edit.guides.even_lines && is_even_line(line.number) {
                list.items.push(even_line_background(p, y, lh));
            }
            if on_cursor_line && p.edit.cursor_line.background {
                list.items.push(cursor_line_background(p, y, lh));
            }
            // 色分け(変換中の行は桁がずれるので付けない)。背景が本文と違う範囲は、検索マークの下に塗る
            let styled: Vec<StyleSpan> = match p.edit.highlight {
                Some(highlight) if !spot.as_ref().is_some_and(|s| s.underline.is_some()) => {
                    highlight(&HighlightQuery {
                        line: line.number,
                        line_start: view.whole.map_or(line.start, |(start, _)| start),
                        start: line.start,
                        text: &line.text,
                        partial: view.whole.is_some() || line.truncated,
                    })
                }
                _ => Vec::new(),
            };
            let style_col = |byte: usize| {
                columns.col_at_byte_from(&line.text, view.col0, byte.min(line.text.len()))
            };
            push_decor(
                &mut list.items,
                p,
                &styled,
                Decor::Background,
                y,
                &style_col,
            );
            // 検索文字列・対括弧の太字と下線(色の項目に入っているとき)
            let mut emph = Emphasis::default();
            // 検索マーク(一致の背景。選択より下。変換中の行は桁がずれるので塗らない)
            if let Some(marks) = p.edit.marks
                && !spot.as_ref().is_some_and(|s| s.underline.is_some())
            {
                let start = line.start;
                let end = start + line.text.len();
                for m in marks(start..end, view.whole.is_some()) {
                    let (a, b) = (m.start.max(start), m.end.min(end));
                    if a >= b {
                        continue;
                    }
                    let ca = columns.col_at_byte_from(&line.text, view.col0, a - start);
                    let cb = columns.col_at_byte_from(&line.text, view.col0, b - start);
                    if cb > ca && cb > vp.left_col && ca < stop_col {
                        let item = pal.search_item(mark_color_of(p, &m));
                        list.items.push(DrawItem::FillRect {
                            x: col_x(origin, vp.left_col, ca, cw),
                            y,
                            w: (cb - ca) as f32 * cw,
                            h: lh,
                            color: item.bg,
                        });
                        emph.add(*item, (a - start)..(b - start), (ca, cb));
                    }
                }
            }
            // 対括弧の強調(検索マークの上、選択の下)
            let line_end = line.start + line.text.len();
            for (a, b) in brackets_in(p, line.start, line_end) {
                let ca = columns.col_at_byte_from(&line.text, view.col0, a - line.start);
                let cb = columns.col_at_byte_from(&line.text, view.col0, b - line.start);
                if cb > ca && cb > vp.left_col && ca < stop_col {
                    list.items.push(DrawItem::FillRect {
                        x: col_x(origin, vp.left_col, ca, cw),
                        y,
                        w: (cb - ca) as f32 * cw,
                        h: lh,
                        color: pal.bracket.bg,
                    });
                    emph.add(pal.bracket, (a - line.start)..(b - line.start), (ca, cb));
                }
            }
            // ほかのカーソルのうち、この行にかかるもの(長い行は、読んだ窓にかかるもの)
            let extras = cursors_on_line(p, line.number, line.start, line_end);
            // 選択範囲の背景(文字の下)。ほかのカーソルの選択も同じ色で塗る
            let selected = selection_cols(p, &view, total_lines).into_iter().chain(
                extras
                    .iter()
                    .filter_map(|c| range_cols(p, &view, total_lines, c.sel)),
            );
            for (a, b) in selected {
                list.items.push(DrawItem::FillRect {
                    x: col_x(origin, vp.left_col, a, cw),
                    y,
                    w: (b - a) as f32 * cw,
                    h: lh,
                    color: pal.selection.bg,
                });
            }
            // カーソル行の下線(背景・選択の上、文字の下)
            if on_cursor_line && p.edit.cursor_line.underline {
                list.items.push(cursor_line_underline(p, y));
            }
            // 指定桁縦線・カーソル位置縦線・ノート線(背景の上、文字の下)
            push_guides(&mut list.items, p, y, lh, guide_caret_col);
            let mut cells = columns.layout_from(text, view.col0, stop_col);
            // 空白などの記号(変換中の行は桁がずれるので出さない)。選択・検索マークの背景の上に描く
            if !spot.as_ref().is_some_and(|s| s.underline.is_some()) {
                let end = line_end_mark(p, &view, total_lines);
                push_symbols(&mut list.items, p, y, origin, text, &cells, end);
            }
            // 左に隠れる書記素は捨てて、残りを先頭から数え直す(桁は、描く文字列の先頭の書記素から)
            let skip = cells
                .iter()
                .take_while(|c| c.col + c.cols <= vp.left_col)
                .count();
            if skip < cells.len() {
                let base = cells[skip].start;
                let first_col = cells[skip].col;
                let end = cells.last().map_or(base, |c| c.end);
                let last_col = cells.last().map_or(first_col, |c| c.col + c.cols);
                let slice =
                    hide_control_glyphs(text[base..end].to_string(), p.edit.symbols.control_codes);
                let rebased: Vec<Cell> = cells
                    .drain(skip..)
                    .map(|c| Cell {
                        start: c.start - base,
                        end: c.end - base,
                        col: c.col - first_col,
                        ..c
                    })
                    .collect();
                let spans = style_spans(&rebased, &styled, base, pal.text);
                let spans = emph.apply_bold(spans, &rebased, base, pal.text.fg);
                push_runs(
                    &mut list.items,
                    pal,
                    col_x(origin, vp.left_col, first_col, cw),
                    y,
                    cw,
                    slice,
                    rebased,
                    spans,
                );
                // 本文の下線(本文の色の項目に入っているとき)
                if pal.text.underline {
                    push_underline(&mut list.items, p, y, first_col, last_col, pal.text.fg);
                }
            }
            // 色分けの下線(文字の上に引く)
            push_decor(&mut list.items, p, &styled, Decor::Underline, y, &style_col);
            emph.push_underlines(&mut list.items, p, y);
            if let Some(spot) = &spot {
                // 変換中の文字列の下線
                if let Some((a, b)) = spot.underline {
                    let uy = y + geo.font.line_height - UNDERLINE_OFFSET;
                    list.items.push(DrawItem::Line {
                        x1: col_x(origin, vp.left_col, a, cw),
                        y1: uy,
                        x2: col_x(origin, vp.left_col, b, cw),
                        y2: uy,
                        width: UNDERLINE_WIDTH,
                        color: pal.text.fg,
                    });
                }
                // キャレット(点滅の消えている間は描かない)
                if p.edit.caret_visible {
                    let x = col_x(origin, vp.left_col, spot.col, cw);
                    list.items.push(DrawItem::Caret(caret_for(
                        p.edit.caret_style,
                        p.edit.overwrite,
                        (x, y),
                        (cw, lh),
                        spot.cols,
                        caret_color(pal, p.edit.ime_on),
                    )));
                }
            }
            // ほかのカーソルのキャレット(主なカーソルと同じ形・色で、一緒に点滅する)
            if p.edit.caret_visible {
                for (col, cols) in extras
                    .iter()
                    .filter_map(|c| extra_caret(p, &view, c.sel.caret))
                {
                    list.items.push(DrawItem::Caret(caret_for(
                        p.edit.caret_style,
                        p.edit.overwrite,
                        (col_x(origin, vp.left_col, col, cw), y),
                        (cw, lh),
                        cols,
                        caret_color(pal, p.edit.ime_on),
                    )));
                }
            }
            push_line_number(p, &mut numbers, line.number, y, lh);
        }
        // 文書の終わりより下の行にも、線を引く(紙のノートのように)
        if !gutter_only && p.edit.guides != Guides::default() {
            for row in first_row + blank + drawn..=last_row {
                let y = geo.row_y(row) as f32;
                push_guides(&mut list.items, p, y, lh, guide_caret_col);
            }
        }
    }
    if char_extra > 0.0 && dirty_rows.is_some() {
        list.items.push(DrawItem::CellSpacing(0.0));
    }

    // ルーラー(本文の上。折り返し桁の線とキャレットの桁の印を含む)
    if geo.ruler && hits(&dirty, &geo.ruler_area()) {
        push_ruler(&mut list.items, p);
    }

    // 行番号の欄(本文の上に重ねる)
    let gutter = geo.gutter_area();
    if let Some(g) = dirty.intersect(&gutter) {
        if geo.line_numbers {
            list.items.push(fill(g, pal.line_number.bg));
            list.items.extend(numbers);
            if geo.separator == Separator::Line {
                let sx = geo.separator_x() as f32;
                list.items.push(DrawItem::Line {
                    x1: sx,
                    y1: g.y as f32,
                    x2: sx,
                    y2: g.bottom() as f32,
                    width: 1.0,
                    color: pal.line_number_border.fg,
                });
            }
        } else {
            // 行番号を出さないときは、余白を本文の背景で塗る(行番号の欄と同じく、本文の上に重ねる)。
            // 数字は出さず、ブックマークの帯だけを重ねる
            list.items.push(fill(g, pal.text.bg));
            list.items.extend(
                numbers
                    .into_iter()
                    // 行番号の字は出さない。帯と、差分の印の字(印の欄にある)は出す
                    .filter(|i| match i {
                        DrawItem::FillRect { .. } => true,
                        DrawItem::TextRun { x, .. } => *x < geo.number_left() as f32,
                        _ => false,
                    }),
            );
        }
    }

    // パネルの帯(本文と行番号の上に重ねる)
    if let Some(panel) = p.edit.panel
        && hits(&dirty, &panel.rect)
    {
        list.items.extend(panel.items.iter().cloned());
    }

    // スクロールバー
    let vbar = geo.vbar();
    if hits(&dirty, &vbar) {
        bar_items(
            &mut list.items,
            pal,
            vbar,
            &wrapscreen::vertical_scroll_for(p),
            true,
        );
    }
    let hbar = geo.hbar();
    if hits(&dirty, &hbar) {
        bar_items(
            &mut list.items,
            pal,
            hbar,
            &horizontal_scroll(geo, vp, *max_cols),
            false,
        );
    }
    for corner in geo.corners() {
        if hits(&dirty, &corner) {
            list.items.push(fill(corner, pal.scroll_bar.bg));
        }
    }
    list
}

/// ウィンドウの各バー(ツールバー・ファンクションキーバー・タブバー・ステータスバー)の描画命令を `list` 末尾に追加する
/// (ペイン内容描画後に追加し、後から描画するバーで本文のはみ出しを覆う)
pub fn push_window_bands(list: &mut DrawList, p: &ScreenParams, dirty: Rect) {
    let pal = p.palette;
    let geo = p.geometry;
    // ステータスバーなどの帯は、フォントの桁の幅・行の高さ(本文の間隔を足さない)
    let (cw, lh) = (geo.font.cell_width, geo.font.line_height);
    if cw <= 0.0 || lh <= 0.0 {
        return;
    }

    // ツールバーの帯(ウィンドウの上端)
    if let Some(toolbar) = p.edit.toolbar
        && hits(&dirty, &toolbar.rect)
    {
        list.items.extend(toolbar.items.iter().cloned());
    }

    // タブバーの帯(ツールバーの下、または横スクロールバーの下)
    if let Some(tabbar) = p.edit.tabbar
        && hits(&dirty, &tabbar.rect)
    {
        list.items.extend(tabbar.items.iter().cloned());
    }

    // ファンクションキーの帯(ツールバーの下、または下に置いたタブバーの下)
    if let Some(function_keys) = p.edit.function_keys
        && hits(&dirty, &function_keys.rect)
    {
        list.items.extend(function_keys.items.iter().cloned());
    }

    // ステータスバー
    let status = geo.status();
    if hits(&dirty, &status) {
        list.items.push(fill(status, pal.status_bar.bg));
        list.items.push(DrawItem::Line {
            x1: status.x as f32,
            y1: status.y as f32,
            x2: status.right() as f32,
            y2: status.y as f32,
            width: 1.0,
            color: pal.status_bar_border.fg,
        });
        let margin = status_margin(cw);
        // 文字は、バーの高さの中で上下中央に置く(行の高さの文字を、余白の半分だけ下げる)
        let ty = status.y as f32 + ((status.h as f32 - lh) / 2.0).round();
        let progress = p
            .edit
            .progress
            .map(str::to_string)
            .or_else(|| p.doc.load_percent().map(strings::loading_progress))
            .or_else(|| p.edit.save_percent.map(strings::saving_progress))
            .or_else(|| p.edit.notice.map(str::to_string));
        if let Some(text) = progress {
            list.items
                .extend(text_run(p.columns, margin, ty, &text, pal.status_bar.fg));
        }
        let fields = status_fields(p);
        let fx = status_fields_x(&status, margin, cw, p, &fields);
        list.items
            .extend(text_run(p.columns, fx, ty, &fields.text, pal.status_bar.fg));
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/screen/test_colors.rs"]
pub(crate) mod test_colors;

#[cfg(test)]
#[path = "../../../test/view/unit/screen/tests.rs"]
mod tests;
