//! 画面座標計算のうち、ウィンドウなしで単体検証できるもの
//! (再描画範囲の算出、キャレットの可視範囲への追従、ドラッグ中の自動スクロール)。

use reppuu_core::{RowLayout, RowRef};
use reppuu_platform::Rect;
use reppuu_view::{Geometry, Viewport};
use winit::dpi::PhysicalPosition;

/// 自動スクロールの速さの上限(1回あたりの行数・桁数)
const AUTOSCROLL_MAX_STEP: i64 = 8;
/// オートスクロール起点マーカーの外周に追加する余白(ピクセル。縁や丸め誤差の取りこぼしを防ぐ)
const MARK_MARGIN: i32 = 2;

/// 行 `first` から `last`(None なら画面の下端まで)の画面矩形(行番号欄と本文)。画面外なら None
pub fn lines_rect(geo: &Geometry, top: usize, first: usize, last: Option<usize>) -> Option<Rect> {
    // 表示位置 `top` はパネルが足す空き行を含むため、本文行にも空き行分を加算する
    let (first, last) = (first + geo.top_pad, last.map(|l| l + geo.top_pad));
    let rows = geo.rows_area();
    let lh = geo.line_height().max(1) as usize;
    let y0 = if first <= top {
        0
    } else {
        (first - top).saturating_mul(lh).min(rows.h as usize) as i32
    };
    let y1 = match last {
        Some(l) if l < top => return None,
        Some(l) => (l + 1 - top).saturating_mul(lh).min(rows.h as usize) as i32,
        None => rows.h,
    };
    (y0 < y1).then(|| Rect::new(rows.x, rows.y + y0, rows.w, y1 - y0))
}

/// キャレット (行, 桁) が見えるように表示位置を動かす。すでに見えていれば動かさない。
/// 上端の `hidden_rows` 行がパネルで隠れている場合は、隠れていない範囲に収める
/// (パネル表示中は `Geometry::top_pad` の空き行があるため、先頭行も帯のすぐ下へ出せる。
/// `line` は本文行番号、`vp.top_line` は空き行を含む行番号)
pub fn follow_caret_below(
    vp: Viewport,
    geo: &Geometry,
    line: usize,
    col: u32,
    hidden_rows: usize,
) -> Viewport {
    let mut vp = vp;
    let rows = geo.full_rows();
    let hidden = hidden_rows.min(rows.saturating_sub(1));
    let line = line + geo.top_pad;
    if line < vp.top_line + hidden {
        vp.top_line = line.saturating_sub(hidden);
    } else if line >= vp.top_line + rows {
        vp.top_line = line + 1 - rows;
    }
    let cols = geo.visible_cols();
    if col < vp.left_col {
        vp.left_col = col;
    } else if col + 1 > vp.left_col + cols {
        vp.left_col = col + 1 - cols;
    }
    vp
}

/// 画面先頭の表示行: (先頭手前の空き行数, 本文先頭の表示行)。
/// 表示位置は空き行(パネルが足す)を先頭に足した数え方。空き行の所を見ているときは、本文の先頭から
pub fn body_top(geo: &Geometry, vp: &Viewport) -> (usize, RowRef) {
    if vp.top_line >= geo.top_pad {
        (
            0,
            RowRef {
                line: vp.top_line - geo.top_pad,
                row: vp.top_row,
            },
        )
    } else {
        (geo.top_pad - vp.top_line, RowRef::default())
    }
}

/// `follow_caret_below` の、折り返しているとき(表示行の単位)の版。
/// キャレットは表示行 `target` の桁 `col`。`layout` は正確に数える版にする
pub fn follow_caret_rows(
    vp: Viewport,
    geo: &Geometry,
    layout: &RowLayout,
    target: RowRef,
    col: u32,
    hidden_rows: usize,
) -> Viewport {
    let mut vp = vp;
    let rows = geo.full_rows();
    let hidden = hidden_rows.min(rows.saturating_sub(1));
    let pad = geo.top_pad;
    let (pad_left, base) = body_top(geo, &vp);
    // キャレットを画面の `k` 行目に置く先頭
    let place_at = |k: usize| -> (usize, u32) {
        let (r, rest) = layout.step_rest(target, -(k as i64));
        if rest < 0 {
            // 本文の先頭を越えたぶんは空き行
            (pad - (-rest as usize).min(pad), 0)
        } else {
            (r.line + pad, r.row)
        }
    };
    // 画面の何行目にあるか(上にはみ出していれば None、下に遠ければ rows 以上)
    let at: Option<usize> = if target < base {
        None
    } else {
        match layout.distance(base, target, rows as u64 + 1) {
            Some(d) => Some((pad_left as i64 + d).max(0) as usize),
            None => Some(usize::MAX),
        }
    };
    match at {
        None => {
            let (l, r) = place_at(hidden);
            vp.top_line = l;
            vp.top_row = r;
        }
        Some(a) if a < hidden => {
            let (l, r) = place_at(hidden);
            vp.top_line = l;
            vp.top_row = r;
        }
        Some(a) if a >= rows => {
            let (l, r) = place_at(rows - 1);
            vp.top_line = l;
            vp.top_row = r;
        }
        _ => {}
    }
    let cols = geo.visible_cols();
    if col < vp.left_col {
        vp.left_col = col;
    } else if col + 1 > vp.left_col + cols {
        vp.left_col = col + 1 - cols;
    }
    vp
}

/// `lines_rect` の折り返し時(表示行単位)版。論理行 `first` から `last`(None なら画面の下端まで)の画面矩形
/// (行番号欄と本文)。画面外なら None。`layout` は推定版でよい
pub fn rows_rect(
    geo: &Geometry,
    layout: &RowLayout,
    vp: &Viewport,
    first: usize,
    last: Option<usize>,
) -> Option<Rect> {
    let first_ref = RowRef {
        line: first,
        row: 0,
    };
    rows_rect_from(geo, layout, vp, first_ref, last)
}

/// `rows_rect` の開始位置を論理行の先頭表示行ではなく表示行 `first_ref` にした版
/// (編集開始位置のある表示行から再描画する。同一論理行のそれより上の表示行は変わらない)
pub fn rows_rect_from(
    geo: &Geometry,
    layout: &RowLayout,
    vp: &Viewport,
    first_ref: RowRef,
    last: Option<usize>,
) -> Option<Rect> {
    let rows = geo.rows_area();
    let lh = i64::from(geo.line_height().max(1));
    let visible = geo.visible_rows() as u64;
    let (pad_left, base) = body_top(geo, vp);
    let y0 = if first_ref < base {
        0
    } else {
        let d = layout.distance(base, first_ref, visible + 1)?;
        (pad_left as i64 + d) * lh
    };
    if y0 >= i64::from(rows.h) {
        return None;
    }
    let y1 = match last {
        None => i64::from(rows.h),
        Some(l) => {
            let end = RowRef {
                line: l,
                row: layout.rows_in_line(l) - 1,
            };
            if end < base {
                return None;
            }
            match layout.distance(base, end, visible + 1) {
                Some(d) => ((pad_left as i64 + d + 1) * lh).min(i64::from(rows.h)),
                None => i64::from(rows.h),
            }
        }
    };
    (y0 < y1).then(|| Rect::new(rows.x, rows.y + y0 as i32, rows.w, (y1 - y0) as i32))
}

/// 折り返し時に再描画を始める本文バイト位置: 編集開始位置・編集前の選択開始・現在の選択開始の最小値から
/// 1 バイト手前(表示行先頭のとき、前の表示行末の改行記号まで含めるため。
/// 改行種別が変わる編集では前行の改行記号が変化する)。文字境界でない場合は呼び出し側が補正する
pub fn repaint_start_byte(
    before_sel_start: usize,
    edit_start: Option<usize>,
    sel_start: usize,
) -> usize {
    before_sel_start
        .min(edit_start.unwrap_or(usize::MAX))
        .min(sel_start)
        .saturating_sub(1)
}

/// 折り返し時に再描画する論理行の末尾: 編集前の選択・現在の選択・編集行・論理行変更範囲
/// (`LineChange::Span`。前後 1 行ずつを含む)の末尾のうち最大値
pub fn repaint_last_line(
    before_last: usize,
    sel_end_line: usize,
    edit_line: Option<usize>,
    change: reppuu_core::LineChange,
) -> usize {
    let span_last = match change {
        reppuu_core::LineChange::Span { first, new, .. } => Some(first + new.saturating_sub(1)),
        _ => None,
    };
    [Some(before_last), Some(sel_end_line), edit_line, span_last]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0)
}

/// 検索パネルの帯(下端が `band_bottom`)より下の部分
fn below_band(r: Rect, band_bottom: i32) -> Rect {
    let top = band_bottom.max(r.y);
    Rect::new(r.x, top, r.w, (r.bottom() - top).max(0))
}

/// 縦にスクロールするとき、表示中の内容をずらす範囲と、新しく現れる範囲。
/// `shift` は内容が上へ動く量(下へスクロールで正)。パネルの帯があれば、その下だけをずらす
/// (帯は動かさないので描き直さない)。ずらす量が範囲の高さ以上なら None(全体を描き直す)
pub fn vertical_blit(rows: Rect, band_bottom: i32, shift: i32) -> Option<(Rect, Rect)> {
    let area = below_band(rows, band_bottom);
    if area.h <= 0 || shift.abs() >= area.h {
        return None;
    }
    // 上へ送ったら下の端に、下へ送ったら帯のすぐ下(帯が無ければ上端)に、新しい行が現れる
    let fresh = if shift > 0 {
        Rect::new(area.x, area.bottom() - shift, area.w, shift)
    } else {
        Rect::new(area.x, area.y, area.w, -shift)
    };
    Some((area, fresh))
}

/// 横にスクロールするときの、表示中の内容をずらす範囲と、新しく現れる範囲(`shift` は内容が左へ動く量)
pub fn horizontal_blit(text: Rect, band_bottom: i32, shift: i32) -> Option<(Rect, Rect)> {
    let area = below_band(text, band_bottom);
    if area.h <= 0 || shift.abs() >= area.w {
        return None;
    }
    let fresh = if shift > 0 {
        Rect::new(area.right() - shift, area.y, shift, area.h)
    } else {
        Rect::new(area.x, area.y, -shift, area.h)
    };
    Some((area, fresh))
}

/// 矩形 `r` を上から高さ `step` 以下の帯に分割する。区切り位置は `grid_top` から `step` 刻みにそろえる
/// (本文行の境界にそろえ、同じ行を複数の帯に分けて描画しないため)。分割不要または空矩形なら 1 要素のまま返す
pub fn split_bands(r: Rect, grid_top: i32, step: i32) -> Vec<Rect> {
    if r.w <= 0 || r.h <= step || step <= 0 {
        return vec![r];
    }
    let mut out = Vec::new();
    let mut y = r.y;
    while y < r.bottom() {
        let next = grid_top + ((y - grid_top).div_euclid(step) + 1) * step;
        let end = next.min(r.bottom());
        out.push(Rect::new(r.x, y, r.w, end - y));
        y = end;
    }
    out
}

/// 再描画を時間予算で分割する期間か。Grep 結果の追記中、またはその未描画残余(マークがあり保留矩形も非空)があるとき真。
/// Grep 以外のウィンドウや残余解消後は偽(従来どおり一括で描画する)
pub fn defers_paint(grep_running: bool, backlog_mark: bool, pending_is_empty: bool) -> bool {
    grep_running || (backlog_mark && !pending_is_empty)
}

/// `r` から、その中の `inner` を除いた残り(上・下・左・右の帯。`inner` は `r` に含まれること)
fn rect_minus(r: &Rect, inner: &Rect) -> Vec<Rect> {
    let mut out = Vec::new();
    if inner.y > r.y {
        out.push(Rect::new(r.x, r.y, r.w, inner.y - r.y));
    }
    if inner.bottom() < r.bottom() {
        out.push(Rect::new(
            r.x,
            inner.bottom(),
            r.w,
            r.bottom() - inner.bottom(),
        ));
    }
    if inner.x > r.x {
        out.push(Rect::new(r.x, inner.y, inner.x - r.x, inner.h));
    }
    if inner.right() < r.right() {
        out.push(Rect::new(
            inner.right(),
            inner.y,
            r.right() - inner.right(),
            inner.h,
        ));
    }
    out
}

/// 画面の `area` を (`dx`, `dy`) だけスクロールした後の未描画領域リスト `pending` を更新する。
/// 未描画領域も内容と一緒に移動するため、`area` 内の分は同じ量だけずらし、はみ出した分は破棄する
/// (スクロールで新たに現れる帯は呼び出し側が別途描画する)。`area` 外の領域は動かさない
pub fn shift_pending(pending: &[Rect], area: Rect, dx: i32, dy: i32) -> Vec<Rect> {
    let mut out = Vec::new();
    for r in pending {
        let Some(inside) = r.intersect(&area) else {
            out.push(*r);
            continue;
        };
        out.extend(rect_minus(r, &inside));
        let moved = Rect::new(inside.x + dx, inside.y + dy, inside.w, inside.h);
        out.extend(moved.intersect(&area));
    }
    out
}

/// スクロール後に再描画する、オートスクロール起点マーカーの領域。マーカーは画面上の固定位置(中心 `origin`、半径 `radius`)に
/// 留まるため、スクロールで `moved` だけずれた古い描画を消去し、元の位置に再描画する。
/// 縁と丸めの余白を加え、本文領域 `rows` でクリップする(重ならない領域は含めない)
pub fn auto_scroll_mark_repaint(
    origin: (i32, i32),
    radius: f32,
    moved: (i32, i32),
    rows: Rect,
) -> Vec<Rect> {
    let r = radius.round() as i32 + MARK_MARGIN;
    let mark = Rect::new(origin.0 - r, origin.1 - r, 2 * r, 2 * r);
    let shifted = Rect::new(mark.x + moved.0, mark.y + moved.1, mark.w, mark.h);
    [mark, shifted]
        .iter()
        .filter_map(|m| m.intersect(&rows))
        .collect()
}

/// 行番号欄の桁数が増えて本文が右へずれる際、全体再描画を避ける転送計画。
/// 折り返しなし・横スクロールなしなら本文は一律に右へずれるため、表示中の本文領域をそのまま右へ転送する
/// (右端からはみ出す分は切り捨て)。実際に描き直すのは行番号欄・ルーラー・スクロールバー・ステータスバーのみ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigitsShift {
    /// 画面の内容をずらす範囲(桁が増える前の本文の領域のうち、パネルの帯より下)
    pub area: Rect,
    /// 右へずらす量(ピクセル)
    pub dx: i32,
    /// ずらしたあとに描き直す範囲(`area` の外へ追い出された分と、桁の幅で変わる部分)
    pub repaint: Vec<Rect>,
}

/// `old`(桁が増える前)から `new`(増えたあと)への `DigitsShift`。本文が右へずれない・ずらせないときは None。
/// `band_bottom` は検索パネルの帯の下端(帯が無ければ本文の領域の上端)。`old` と `new` は桁数だけが違うこと
pub fn digits_shift(old: &Geometry, new: &Geometry, band_bottom: i32) -> Option<DigitsShift> {
    let dx = new.text_x() - old.text_x();
    if dx <= 0 {
        return None;
    }
    // 内容が右へ動く量は、スクロールの向きでは負
    let (area, _) = horizontal_blit(old.text_area(), band_bottom, -dx)?;
    let rows = new.rows_area();
    // 行番号の欄と、本文との間の余白(ずらして空いた帯を含む)
    let mut repaint = vec![Rect::new(rows.x, rows.y, new.text_x() - rows.x, rows.h)];
    if new.ruler {
        repaint.push(new.ruler_area());
    }
    repaint.push(new.vbar());
    repaint.push(new.hbar());
    repaint.extend(new.corners());
    repaint.push(new.status());
    repaint.retain(|r| r.w > 0 && r.h > 0);
    Some(DigitsShift { area, dx, repaint })
}

/// 枠 `t`(本文の領域、表のセルの領域)の外へドラッグしているときの、1回で動かす (行, 桁)。枠の中なら (0, 0)。
/// 枠から離れるほど速く、最低1・上限あり
pub fn autoscroll_step(geo: &Geometry, t: Rect, mouse: PhysicalPosition<f64>) -> (i64, i64) {
    let lh = f64::from(geo.metrics.line_height);
    let cw = f64::from(geo.metrics.cell_width);
    let step = |dist: f64, unit: f64| ((dist / unit).ceil() as i64).clamp(1, AUTOSCROLL_MAX_STEP);
    let top = f64::from(t.y);
    let dy = if mouse.y < top {
        -step(top - mouse.y, lh)
    } else if mouse.y > f64::from(t.bottom()) {
        step(mouse.y - f64::from(t.bottom()), lh)
    } else {
        0
    };
    let dx = if mouse.x < f64::from(t.x) {
        -step(f64::from(t.x) - mouse.x, cw)
    } else if mouse.x > f64::from(t.right()) {
        step(mouse.x - f64::from(t.right()), cw)
    } else {
        0
    };
    (dy, dx)
}

/// オートスクロールの、起点の近くで止まる幅(表示スケール 100% のときの物理ピクセル)
pub const AUTO_SCROLL_STOP_PX: f64 = 8.0;
/// オートスクロールの速さ: 止まる幅を引いた距離 1 ピクセルにつき、1 秒に動く行数(横は桁数)
const AUTO_SCROLL_RATE: f64 = 0.5;
/// オートスクロールの速さの上限(1 秒に動く行数・桁数)
const AUTO_SCROLL_MAX: f64 = 200.0;

/// オートスクロールの速さ(1 秒に動く行数・桁数。向きは `offset_px` の符号)。
/// `offset_px` は起点からマウスまでの距離(物理ピクセル)、`scale` は表示スケール
pub fn auto_scroll_speed(offset_px: f64, scale: f64) -> f64 {
    let beyond = (offset_px.abs() - AUTO_SCROLL_STOP_PX * scale).max(0.0);
    (beyond * AUTO_SCROLL_RATE).min(AUTO_SCROLL_MAX) * offset_px.signum()
}

#[cfg(test)]
#[path = "../../../test/app/unit/layout/tests.rs"]
mod tests;
