//! ファンクションキーバー。F1〜F12 の 12 ボタンの位置、キー名と機能名の配置、当たり判定、
//! ホバー・押下状態、描画命令を生成する。OS には依存しない(windows crate・winit は使わない)。
//!
//! 機能名や有効・無効(グレーアウト)は、app が `FunctionKeyCell` で渡す(修飾キーごとの割り当ては app 側で引く)。
//! 位置と文字配置は、ウィンドウ無しで検証可能な純粋関数(`button_spans`・`place_cell_text`)に分離している。

use reppuu_platform::{Color, DrawItem, Palette, Rect, UiFont};

use crate::tabbar::{fit_text, tab_row_height_for};
use crate::theme;

/// ファンクションキーの数
pub const FUNCTION_KEY_COUNT: usize = 12;

/// 表示スケールをかけた寸法(物理ピクセル。0 にならないよう 1 以上)
fn px(dip: f64, scale: f64) -> i32 {
    ((dip * scale.max(0.1)).round() as i32).max(1)
}

/// バーの高さ(物理ピクセル)。タブバー 1 段と同じ算出方法(`font_h` は UI フォントの高さ。0 は未指定)
pub fn function_keys_height(scale: f64, font_h: i32) -> i32 {
    tab_row_height_for(scale, font_h)
}

/// キー `index`(0 から)の名前: 「F1」〜「F12」
pub fn function_key_name(index: usize) -> String {
    format!("F{}", index + 1)
}

/// 12 個のボタンの横の位置 (左端, 幅)。`group` 個(1〜12 に収める)ごとのグループの間に、8 論理ピクセルの余白を空け、
/// 残りの幅を 12 等分する(端数は左から順に 1 ピクセルずつ割り振り、右端はちょうど `width` になる)。
/// 余白はグループの間だけで、左端・右端には空けない。幅が余白に足りないときは、幅 0 のボタンになる
pub fn button_spans(width: i32, scale: f64, group: usize) -> Vec<(i32, i32)> {
    let group = group.clamp(1, FUNCTION_KEY_COUNT);
    let gap = i64::from(px(theme::FKEY_GROUP_GAP_DIP, scale));
    let boundaries = ((FUNCTION_KEY_COUNT - 1) / group) as i64;
    let usable = (i64::from(width.max(0)) - boundaries * gap).max(0);
    let count = FUNCTION_KEY_COUNT as i64;
    (0..FUNCTION_KEY_COUNT)
        .map(|i| {
            let before = (i / group) as i64 * gap;
            let left = before + usable * i as i64 / count;
            let right = before + usable * (i as i64 + 1) / count;
            (left as i32, (right - left) as i32)
        })
        .collect()
}

/// ボタン内の文字配置
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellText {
    /// キーの名前の左端
    pub key_x: i32,
    /// 機能名 (左端, 省略後テキスト)。表示しないとき(空・幅不足)は None
    pub name: Option<(i32, String)>,
}

/// ボタン `rect` 内の文字配置。キー名 `key` を左に、その右に機能名 `name` を配置する。
/// 機能名が収まらない場合は末尾を「…」で省略する。全角 2 文字分に満たない場合はキー名のみ表示する。
/// `measure` は文字列幅(物理ピクセル)を返す関数
pub fn place_cell_text(
    rect: Rect,
    key: &str,
    name: &str,
    scale: f64,
    measure: &dyn Fn(&str) -> i32,
) -> CellText {
    let pad = px(theme::FKEY_PAD_DIP, scale);
    let gap = px(theme::FKEY_NAME_GAP_DIP, scale);
    let key_x = rect.x + pad;
    let key_w = measure(key);
    let name_x = key_x + key_w + gap;
    let avail = rect.right() - pad - name_x;
    let shown = !name.is_empty() && avail >= measure(theme::FKEY_MIN_NAME_SAMPLE);
    CellText {
        key_x,
        name: shown.then(|| (name_x, fit_text(name, avail, measure))),
    }
}

/// ボタン 1 つ分の表示内容(app が現在の修飾キーで検索して渡す)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FunctionKeyCell {
    /// 機能の名前(割り当ての無いキーは空)
    pub name: String,
    /// 有効か。未割り当て・現在実行不可(グレーアウト)のときは false
    pub enabled: bool,
}

/// マウスのボタンを押したときの結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionKeyPress {
    /// バーの外(ファンクションキーバーでは扱わない)
    Outside,
    /// バー内だが押せるボタンではない(隙間・未割り当て・グレーアウト)。何もしない
    Dead,
    /// ボタンを押下した(離したときに同じボタン上ならコマンドを発火する。マウスをキャプチャする)
    Button(usize),
}

/// ファンクションキーバーの状態
#[derive(Clone, Debug)]
pub struct FunctionKeys {
    /// バーの矩形(幅いっぱい。高さ 0 なら非表示)
    band: Rect,
    scale: f64,
    group: usize,
    /// 本文側の境界線をバー上端に引く(下配置時)。false は下端
    bottom: bool,
    /// ボタンごとの矩形(12 個。線を除いた帯の高さ)
    rects: Vec<Rect>,
    cells: Vec<FunctionKeyCell>,
    /// マウスがホバー中のボタン
    hover: Option<usize>,
    /// 左ボタンを押下中のボタン(有効なボタンのみ)
    pressed: Option<usize>,
}

impl Default for FunctionKeys {
    fn default() -> Self {
        Self::new()
    }
}

impl FunctionKeys {
    pub fn new() -> Self {
        Self {
            band: Rect::new(0, 0, 0, 0),
            scale: 1.0,
            group: 1,
            bottom: false,
            rects: vec![Rect::new(0, 0, 0, 0); FUNCTION_KEY_COUNT],
            cells: vec![FunctionKeyCell::default(); FUNCTION_KEY_COUNT],
            hover: None,
            pressed: None,
        }
    }

    /// 帯の矩形
    pub fn band(&self) -> Rect {
        self.band
    }

    /// バーの領域 `band`・表示スケール・グループあたりのボタン数・配置位置(`bottom` が true なら下)が変わっていれば再配置する。
    /// 変わったら true
    pub fn layout(&mut self, band: Rect, scale: f64, group: usize, bottom: bool) -> bool {
        let group = group.clamp(1, FUNCTION_KEY_COUNT);
        if self.band == band && self.scale == scale && self.group == group && self.bottom == bottom
        {
            return false;
        }
        self.band = band;
        self.scale = scale;
        self.group = group;
        self.bottom = bottom;
        let line = self.line_px().min(band.h.max(0));
        // 本文側の線を避けた、ボタンの高さ
        let y = if bottom { band.y + line } else { band.y };
        let h = (band.h - line).max(0);
        self.rects = button_spans(band.w, scale, group)
            .into_iter()
            .map(|(left, w)| Rect::new(band.x + left, y, w, h))
            .collect();
        // 見えなくなったボタンの状態は捨てる
        if self.hover.is_some_and(|i| self.rects[i].w == 0) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|i| self.rects[i].w == 0) {
            self.pressed = None;
        }
        true
    }

    /// 本文側の線の太さ(物理ピクセル)
    fn line_px(&self) -> i32 {
        px(theme::TOOLBAR_BORDER_DIP, self.scale)
    }

    /// ボタン `index` の矩形(幅 0 のときも返す)
    pub fn button_rect(&self, index: usize) -> Option<Rect> {
        self.rects.get(index).copied()
    }

    /// ボタン `index` の中身
    pub fn cell(&self, index: usize) -> Option<&FunctionKeyCell> {
        self.cells.get(index)
    }

    /// 12 個のボタンの内容を一括更新する(足りない分は空)。変わったら true(再描画が必要)
    pub fn set_cells(&mut self, cells: &[FunctionKeyCell]) -> bool {
        let mut next: Vec<FunctionKeyCell> = cells.to_vec();
        next.resize(FUNCTION_KEY_COUNT, FunctionKeyCell::default());
        if next == self.cells {
            return false;
        }
        self.cells = next;
        // 押せなくなったボタンは押せない
        if self
            .pressed
            .is_some_and(|i| !self.cells.get(i).is_some_and(|c| c.enabled))
        {
            self.pressed = None;
        }
        true
    }

    /// 点 (x, y) にあるボタンの番号(幅のあるボタンだけ)
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.rects
            .iter()
            .position(|r| r.w > 0 && r.contains_point(x, y))
    }

    /// 点 (x, y) が帯の中か
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.band.w > 0 && self.band.h > 0 && self.band.contains_point(x, y)
    }

    /// ホバー中のボタン
    pub fn hover(&self) -> Option<usize> {
        self.hover
    }

    /// 左ボタンを押下中のボタン
    pub fn pressed(&self) -> Option<usize> {
        self.pressed
    }

    /// ホバー中のボタンを直接指定する。変わったら true
    pub fn set_hover(&mut self, hover: Option<usize>) -> bool {
        let hover = hover.filter(|&i| self.rects.get(i).is_some_and(|r| r.w > 0));
        let changed = self.hover != hover;
        self.hover = hover;
        changed
    }

    /// マウスが (x, y) へ移動した。ホバー中のボタンが変わったら true(再描画が必要)。
    /// 押下中はバーの外でも位置で再判定する(押下色は同じボタン上にいる間だけ表示する)
    pub fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        let over = if self.contains(x, y) || self.pressed.is_some() {
            self.hit(x, y)
        } else {
            None
        };
        self.set_hover(over)
    }

    /// マウスがウィンドウ外へ出た。押下中は押下状態を維持する(離した位置で確定する)
    pub fn mouse_leave(&mut self) -> bool {
        if self.pressed.is_some() {
            return false;
        }
        self.set_hover(None)
    }

    /// 左ボタンを (x, y) で押した
    pub fn mouse_down(&mut self, x: i32, y: i32) -> FunctionKeyPress {
        if !self.contains(x, y) {
            return FunctionKeyPress::Outside;
        }
        match self
            .hit(x, y)
            .filter(|&i| self.cells.get(i).is_some_and(|c| c.enabled))
        {
            Some(i) => {
                self.pressed = Some(i);
                self.hover = Some(i);
                FunctionKeyPress::Button(i)
            }
            None => FunctionKeyPress::Dead,
        }
    }

    /// 左ボタンを (x, y) で離した。押下時と同じボタン上ならその番号を返す(外なら None)。
    /// 押下状態は解除し、ホバー中のボタンは離した位置で再判定する
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Option<usize> {
        let pressed = self.pressed.take()?;
        let over = self.hit(x, y);
        self.hover = over.filter(|_| self.contains(x, y));
        (over == Some(pressed) && self.cells.get(pressed).is_some_and(|c| c.enabled))
            .then_some(pressed)
    }

    /// 押下状態を解除する(マウスキャプチャが外れたとき)。押下中だったなら true
    pub fn cancel_press(&mut self) -> bool {
        self.pressed.take().is_some()
    }

    /// 押下色で描画するか(押下中のボタン上にマウスがあるとき)
    fn is_pressed_look(&self, index: usize) -> bool {
        self.pressed == Some(index) && self.hover == Some(index)
    }

    /// バーの描画命令を生成する。`measure` は UI フォントでの文字列幅(物理ピクセル)
    pub fn draw(&self, items: &mut Vec<DrawItem>, pal: &Palette, measure: &dyn Fn(&str) -> i32) {
        let band = self.band;
        if band.w <= 0 || band.h <= 0 {
            return;
        }
        fill(items, band, pal.toolbar.bg);
        // 本文側の線
        let line = self.line_px().min(band.h);
        let edge_y = if self.bottom {
            band.y
        } else {
            band.bottom() - line
        };
        fill(
            items,
            Rect::new(band.x, edge_y, band.w, line),
            pal.toolbar_border.fg,
        );
        let radius = (theme::TOOLBAR_RADIUS_DIP * self.scale.max(0.1)) as f32;
        let inset = px(theme::FKEY_INSET_DIP, self.scale);
        // キーの名前は薄い色(使えない機能の名前と同じ色)
        let faint = pal.toolbar_icon_disabled.fg;
        for (i, (r, cell)) in self.rects.iter().zip(&self.cells).enumerate() {
            if r.w <= 0 || r.h <= 0 {
                continue;
            }
            // 無効化(グレーアウト)されたボタンはホバー・押下で色を変えない
            let back = match (cell.enabled, self.is_pressed_look(i), self.hover == Some(i)) {
                (true, true, _) => Some(pal.toolbar_pressed.bg),
                (true, false, true) if self.pressed.is_none() => Some(pal.toolbar_hover.bg),
                _ => None,
            };
            if let Some(color) = back {
                items.push(round_item(shrink(*r, inset), radius, color));
            }
            let text = place_cell_text(*r, &function_key_name(i), &cell.name, self.scale, measure);
            items.push(text_item(function_key_name(i), text.key_x, *r, faint));
            if let Some((x, name)) = text.name {
                let color = if cell.enabled { pal.toolbar.fg } else { faint };
                items.push(text_item(name, x, *r, color));
            }
        }
    }
}

/// 矩形を四方から `by` だけ縮める
fn shrink(r: Rect, by: i32) -> Rect {
    Rect::new(
        r.x + by,
        r.y + by,
        (r.w - 2 * by).max(0),
        (r.h - 2 * by).max(0),
    )
}

/// 枠 `r` の縦中央に左端 `x` から 1 行テキストを配置する
fn text_item(text: String, x: i32, r: Rect, color: Color) -> DrawItem {
    DrawItem::UiText {
        font: UiFont::Tabs,
        x: x as f32,
        y: r.y as f32,
        h: r.h as f32,
        text,
        color,
    }
}

/// 強調の背景(角の丸い塗り)
fn round_item(r: Rect, radius: f32, color: Color) -> DrawItem {
    DrawItem::RoundRect {
        x: r.x as f32,
        y: r.y as f32,
        w: r.w as f32,
        h: r.h as f32,
        radius,
        color,
    }
}

fn fill(items: &mut Vec<DrawItem>, r: Rect, color: Color) {
    if r.w > 0 && r.h > 0 {
        items.push(DrawItem::FillRect {
            x: r.x as f32,
            y: r.y as f32,
            w: r.w as f32,
            h: r.h as f32,
            color,
        });
    }
}

#[cfg(test)]
#[path = "../../../test/ui/unit/fkeybar/tests.rs"]
mod tests;
