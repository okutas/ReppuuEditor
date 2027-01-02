//! マス目配置の計算(DirectWrite などの型に依存しない)。
//! 描画層は、レイアウトで得たグリフ列(run)の送り幅を、この関数で桁のマス目に合わせて作り直す。
//! マス目より狭い・広い文字は、マス目の中央に寄せる(幅が桁の位置で決まる字は、左端の 1 桁の中央)。

use reppuu_platform::Cell;

/// run 1つ分の入力
pub struct RunInput<'a> {
    /// グリフごとの自然な送り幅
    pub advances: &'a [f32],
    /// run の文字列の各 UTF-16 位置 → その位置が属するクラスタの先頭グリフ番号(run 内)
    pub cluster_map: &'a [u16],
    /// この run の文字列が行の text の何番目(UTF-16)から始まるか
    pub text_pos: usize,
    /// 行の text の各 UTF-16 位置 → Cell 番号
    pub utf16_to_cell: &'a [u32],
    pub cells: &'a [Cell],
    /// 行の x(桁0 の左端)
    pub x: f32,
    pub cell_width: f32,
    /// 直前の run の最後に置いた (Cell 番号, 右端の x)。フォールバックのフォントで run が分かれた
    /// 結合文字(送り幅0)を、前の文字の後ろに置くために使う
    pub after: Option<(usize, f32)>,
}

/// 作り直した run
pub struct PlacedRun {
    /// 先頭グリフの原点 x
    pub origin_x: f32,
    /// 最後に置いた (Cell 番号, 右端の x)
    pub end: (usize, f32),
    /// グリフごとの新しい送り幅
    pub advances: Vec<f32>,
}

/// グリフごとに、属する Cell の番号を求める。
/// クラスタの先頭グリフは cluster_map の最初の UTF-16 位置から、
/// それ以外(複数グリフのクラスタの続き)は直前のグリフと同じ Cell とする
fn glyph_owners(inp: &RunInput) -> Vec<usize> {
    let n = inp.advances.len();
    let last_cell = inp.cells.len().saturating_sub(1);
    let cell_at = |utf16_pos: usize| -> usize {
        inp.utf16_to_cell
            .get(utf16_pos)
            .map_or(last_cell, |&c| (c as usize).min(last_cell))
    };
    let mut first_char: Vec<Option<usize>> = vec![None; n];
    for (i, &g) in inp.cluster_map.iter().enumerate() {
        if let Some(slot) = first_char.get_mut(g as usize)
            && slot.is_none()
        {
            *slot = Some(i);
        }
    }
    let mut current = cell_at(inp.text_pos);
    first_char
        .iter()
        .map(|fc| {
            if let Some(i) = fc {
                current = cell_at(inp.text_pos + i);
            }
            current
        })
        .collect()
}

/// run のグリフを、属する Cell のマス目の中央に並べ直す
pub fn place_run(inp: &RunInput) -> PlacedRun {
    let n = inp.advances.len();
    if n == 0 || inp.cells.is_empty() {
        return PlacedRun {
            origin_x: inp.x,
            end: inp.after.unwrap_or((usize::MAX, inp.x)),
            advances: inp.advances.to_vec(),
        };
    }
    let owners = glyph_owners(inp);

    // 自然な並びでの各グリフの原点(run の先頭が 0)
    let mut natural = Vec::with_capacity(n);
    let mut sum = 0.0f32;
    for &a in inp.advances {
        natural.push(sum);
        sum += a;
    }

    // 同じ Cell に属するグリフの連続を1組として、組をマス目の中央に置く。
    // ただし送り幅0の組(別のフォントに分かれた結合文字)が、直前に置いた同じ Cell の続きなら、
    // 前の文字の右端に置く(フォントは、結合文字をそこに重ねる前提でグリフを作っている)
    let mut origins = vec![0.0f32; n];
    let mut end = inp.after.unwrap_or((usize::MAX, 0.0));
    let mut i = 0;
    while i < n {
        let cell_index = owners[i];
        let mut j = i;
        while j < n && owners[j] == cell_index {
            j += 1;
        }
        let width = natural[j - 1] + inp.advances[j - 1] - natural[i];
        let cell = &inp.cells[cell_index];
        // 幅が桁の位置で決まる字(タブと、桁をそろえるために広げた区切りの字)は、幅の左端の 1 桁に置く
        let slot = if cell.is_tab {
            inp.cell_width
        } else {
            cell.cols as f32 * inp.cell_width
        };
        let left = if width == 0.0 && end.0 == cell_index {
            end.1
        } else {
            inp.x + cell.col as f32 * inp.cell_width + (slot - width) / 2.0
        };
        for g in i..j {
            origins[g] = left + natural[g] - natural[i];
        }
        end = (cell_index, left + width);
        i = j;
    }

    let mut advances: Vec<f32> = origins.windows(2).map(|w| w[1] - w[0]).collect();
    advances.push(inp.advances[n - 1]);
    PlacedRun {
        origin_x: origins[0],
        end,
        advances,
    }
}

/// 半角1桁の幅がちょうど整数ピクセルになるよう、フォントサイズを合わせる。
/// 整数に丸めただけだと、全角グリフ(約2桁分)とマス目の差が隙間になるため。
/// `requested_size` は要求サイズ(px)、`advance_px` はそのサイズでの半角1桁(基準文字)の送り幅。
/// 戻り値は (実際のサイズ(px), 1桁の幅(整数ピクセル))
pub fn fit_size_to_cell(requested_size: f32, advance_px: f32) -> (f32, f32) {
    if advance_px <= 0.0 {
        return (requested_size, 1.0);
    }
    let cell_width = advance_px.round().max(1.0);
    (requested_size * cell_width / advance_px, cell_width)
}

/// 縦線・横線を細い矩形 (left, top, right, bottom) にする(GDI の FillRect で線を描く用)。
/// 太さは四捨五入して最低 1px、始点は切り下げる
pub fn line_rect(x1: f32, y1: f32, x2: f32, y2: f32, width: f32) -> (i32, i32, i32, i32) {
    let thickness = (width.round() as i32).max(1);
    let (left, top) = (x1.min(x2).floor() as i32, y1.min(y2).floor() as i32);
    if x1 == x2 {
        (left, top, left + thickness, y1.max(y2).ceil() as i32)
    } else {
        (left, top, x1.max(x2).ceil() as i32, top + thickness)
    }
}

/// 記号の線の太さ(ピクセル)
pub const MARK_THICKNESS: i32 = 1;

/// 枠線(太さ `MARK_THICKNESS`)を4つの矩形にする
fn outline_rects(l: i32, t: i32, r: i32, b: i32) -> [(i32, i32, i32, i32); 4] {
    let k = MARK_THICKNESS;
    [
        (l, t, r, t + k),
        (l, b - k, r, b),
        (l, t, l + k, b),
        (r - k, t, r, b),
    ]
}

/// 記号の形状を、塗りつぶし矩形 (left, top, right, bottom) の配列にする(斜め線も矩形の組み合わせ)。
/// `x`・`y` は記号を置く桁の左端と行の上端、`cols` は占有桁数、`cw`・`lh` は 1 桁の幅と行の高さ
pub fn mark_rects(
    kind: reppuu_platform::GlyphKind,
    x: f32,
    y: f32,
    cols: u32,
    cw: f32,
    lh: f32,
) -> Vec<(i32, i32, i32, i32)> {
    use reppuu_platform::GlyphKind;
    let (l, t) = (x.round() as i32, y.round() as i32);
    let w = (cols as f32 * cw).round() as i32;
    let mid = t + (lh / 2.0).round() as i32;
    let k = MARK_THICKNESS;
    let cx = l + w / 2;
    // 矢印の、横の半分の長さと縦の半分の長さ
    let a = ((w as f32 / 2.0).round() as i32 - 1).max(2);
    let b = ((lh / 4.0).round() as i32).max(3);
    // 左向きの矢じり(先が左端 cx - a)
    let head_left = [
        (cx - a + 1, mid - 1, cx - a + 2, mid + 2),
        (cx - a + 2, mid - 2, cx - a + 3, mid + 3),
    ];
    match kind {
        GlyphKind::Space => vec![(cx - k, mid, cx + k, mid + 2 * k)],
        GlyphKind::FullWidthSpace => {
            let q = (lh / 4.0).round() as i32;
            outline_rects(l + 2, t + q, l + w - 2, t + (lh.round() as i32) - q).to_vec()
        }
        GlyphKind::Tab => vec![
            (l + 2, mid, l + w - 2, mid + k),
            (l + w - 2 - k, mid - 3, l + w - 2, mid + 4),
        ],
        // 改行 CRLF: 左下へ折れた矢印(↵)
        GlyphKind::LineEnd => {
            let mut v = vec![
                (cx + a, mid - b, cx + a + k, mid + k),
                (cx - a, mid, cx + a + k, mid + k),
            ];
            v.extend(head_left);
            v
        }
        // 改行 LF: 下向きの矢印(↓)
        GlyphKind::LineEndLf => vec![
            (cx, mid - b, cx + k, mid + b),
            (cx - 1, mid + b - 2, cx + k + 1, mid + b - 1),
            (cx - 2, mid + b - 3, cx + k + 2, mid + b - 2),
        ],
        // 改行 CR: 左向きの矢印(←)
        GlyphKind::LineEndCr => {
            let mut v = vec![(cx - a, mid, cx + a + k, mid + k)];
            v.extend(head_left);
            v
        }
        // TAB の矢印: 左右に 2 画素あけた横線と、右端の右向きの矢じり(短い矢印は 1 桁、長い矢印は占める桁の全体)
        GlyphKind::TabShortArrow | GlyphKind::TabLongArrow => {
            let right = l + w - 2;
            vec![
                (l + 2, mid, right, mid + k),
                (right - 2, mid - 1, right - 1, mid + 2),
                (right - 3, mid - 2, right - 2, mid + 3),
            ]
        }
        // コントロールコード: 1 桁の四角の枠
        GlyphKind::ControlCode => {
            outline_rects(l + 1, t + 2, l + w - 1, t + (lh.round() as i32) - 2).to_vec()
        }
        // 折り返し: 右上から下へ下りて左へ折れる点線(1 画素ずつ、1 画素あけて並べる)と、左向きの矢じり(実線)
        GlyphKind::WrapMark => {
            let step = 2 * k;
            let mut v = Vec::new();
            // 縦の点線(右端。上から、折れ目の mid まで)
            let mut y0 = mid - b;
            while y0 <= mid {
                v.push((cx + a, y0, cx + a + k, y0 + k));
                y0 += step;
            }
            // 横の点線(右から左へ、矢じりの手前まで)
            let mut x0 = cx + a - step;
            while x0 > cx - a + 3 {
                v.push((x0, mid, x0 + k, mid + k));
                x0 -= step;
            }
            v.extend(head_left);
            v
        }
    }
}

/// 半角の英数字だけの文字列に、1文字1桁の Cell を割り当てる(小さい字のルーラーの数字)
pub fn ascii_cells(text: &str) -> Vec<Cell> {
    (0..text.len())
        .map(|i| Cell {
            start: i,
            end: i + 1,
            col: i as u32,
            cols: 1,
            is_tab: false,
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/grid/tests.rs"]
mod tests;
