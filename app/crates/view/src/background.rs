//! 背景画像: 本文領域内の配置(9 箇所の基準位置・オフセット・スクロール追従)と、
//! スクロール時の画面内容の再利用可否の判定。画像の読み込み・合成・描画は `platform` が担当する。
//! 位置計算はウィンドウ無しで検証可能な純粋関数。

use std::sync::Arc;

use reppuu_platform::{BgBitmap, ImageLayer, Rect};

use crate::screen::ScreenParams;

/// 配置基準(本文領域と画像のどの端・中央を合わせるか)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BgPosition {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// 横・縦の合わせ方
#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Start,
    Middle,
    End,
}

impl BgPosition {
    /// 設定の値(`top_left` など)から。知らない値は左上
    pub fn from_setting(text: &str) -> Self {
        match text {
            "top" => Self::Top,
            "top_right" => Self::TopRight,
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "bottom_left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            "bottom_right" => Self::BottomRight,
            _ => Self::TopLeft,
        }
    }

    /// (横, 縦)の合わせ方
    fn aligns(self) -> (Align, Align) {
        use Align::{End, Middle, Start};
        match self {
            Self::TopLeft => (Start, Start),
            Self::Top => (Middle, Start),
            Self::TopRight => (End, Start),
            Self::Left => (Start, Middle),
            Self::Center => (Middle, Middle),
            Self::Right => (End, Middle),
            Self::BottomLeft => (Start, End),
            Self::Bottom => (Middle, End),
            Self::BottomRight => (End, End),
        }
    }
}

/// ペインの背景画像(現在のタイプ設定と合成済みビットマップ)。寸法は物理ピクセル
#[derive(Clone, Debug)]
pub struct Background {
    pub bitmap: Arc<BgBitmap>,
    pub position: BgPosition,
    /// 基準位置から右・下へのオフセット(表示スケール適用済み)
    pub offset: (i32, i32),
    /// 横・縦に繰り返すか
    pub repeat: (bool, bool),
    /// 横・縦のスクロールに合わせて動かすか(偽は固定)
    pub scroll: (bool, bool),
}

/// 1 軸方向の画像開始位置。領域は `[start, start + len)`、画像長は `size`。
/// `align` に従って端または中央に合わせ、`offset` を足し、スクロール追従時は `scrolled` を引く
fn axis_origin(start: i32, len: i32, size: i32, align: Align, offset: i32, scrolled: i32) -> i32 {
    let base = match align {
        Align::Start => start,
        Align::Middle => start + (len - size).div_euclid(2),
        Align::End => start + len - size,
    };
    base + offset - scrolled
}

/// 画像の左上の位置。`area` は本文の領域、`size` は画像の大きさ、`scrolled` は今のスクロールの量(画素。右・下へスクロールした分が正)。
/// 向きごとに、`bg.scroll` が真のときだけスクロールの分だけ左・上へ動かす
pub fn image_origin(
    area: Rect,
    size: (i32, i32),
    bg: &Background,
    scrolled: (i32, i32),
) -> (i32, i32) {
    let (ax, ay) = bg.position.aligns();
    (
        axis_origin(
            area.x,
            area.w,
            size.0,
            ax,
            bg.offset.0,
            if bg.scroll.0 { scrolled.0 } else { 0 },
        ),
        axis_origin(
            area.y,
            area.h,
            size.1,
            ay,
            bg.offset.1,
            if bg.scroll.1 { scrolled.1 } else { 0 },
        ),
    )
}

/// 描画命令用の背景画像レイヤー(本文領域 `area` でクリッピング)
pub fn image_layer(area: Rect, bg: &Background, scrolled: (i32, i32)) -> ImageLayer {
    let size = (bg.bitmap.width() as i32, bg.bitmap.height() as i32);
    let (x, y) = image_origin(area, size, bg, scrolled);
    ImageLayer {
        bitmap: bg.bitmap.clone(),
        clip: area,
        x,
        y,
        repeat_x: bg.repeat.0,
        repeat_y: bg.repeat.1,
    }
}

/// スクロール時に既存の画面内容をシフトして再利用できるか。背景画像が無ければ常に可能。
/// ある場合は、スクロール方向(`vertical`・`horizontal`)が追従設定のときだけ再利用可能
/// (固定方向にスクロールすると画像が動かず表示がずれる)。`scroll` は (横, 縦) の追従設定(画像なしは None)
pub fn can_reuse_scroll(scroll: Option<(bool, bool)>, vertical: bool, horizontal: bool) -> bool {
    scroll.is_none_or(|(sx, sy)| (!vertical || sy) && (!horizontal || sx))
}

/// ペイン `p` の今のスクロール量(画素): (横, 縦)。横は 桁 × 本文の桁幅、縦は 先頭までの表示行数 × 行の送り。
/// 先頭の空き行(パネルを開いている間)は、先頭までの行に数える(本文と一緒に動くため)
pub(crate) fn scrolled_px(p: &ScreenParams) -> (i32, i32) {
    let geo = p.geometry;
    let vp = p.viewport;
    let x = (vp.left_col as f32 * geo.metrics.cell_width).round() as i32;
    let rows = match (p.wrap.spec.is_on(), p.wrap.index) {
        (true, Some(index)) => match vp.top_line.checked_sub(geo.top_pad) {
            Some(body) => {
                let layout = p.wrap.layout_estimate(&p.doc.buffer, p.columns);
                let before =
                    usize::try_from(index.row_of_line(body, &layout).value).unwrap_or(usize::MAX);
                geo.top_pad.saturating_add(before) + vp.top_row as usize
            }
            None => vp.top_line,
        },
        _ => vp.top_line,
    };
    let y = (rows as i64 * i64::from(geo.line_height())).min(i64::from(i32::MAX)) as i32;
    (x, y)
}

#[cfg(test)]
#[path = "../../../test/view/unit/background/tests.rs"]
mod tests;
