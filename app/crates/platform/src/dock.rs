//! アウトラインウィンドウを主ウィンドウの編集領域の左・右・上・下にドッキングするときの OS 非依存の仕様
//! (ドッキング可能範囲の判定・プレビュー矩形・サイズのクランプ・タイトルバーの配置)。OS に依存するコードは持たない。

use crate::types::Rect;

/// ドッキングウィンドウと編集領域の境界線の太さ(DIP)
pub const DOCK_BOUNDARY_DIP: f64 = 6.0;
/// ドッキングウィンドウのタイトルバーの高さ(DIP)
pub const DOCK_BAND_DIP: f64 = 22.0;
/// タイトルバーのボタン一辺の長さ(DIP)とボタン間隔(DIP)
pub const DOCK_BUTTON_DIP: f64 = 18.0;
pub const DOCK_BUTTON_GAP_DIP: f64 = 2.0;
/// ドッキングウィンドウの最小サイズ(DIP。幅・高さとも)
pub const DOCK_MIN_DIP: i32 = 120;
/// ドッキングウィンドウの初期サイズ(DIP): 左・右は幅、上・下は高さ
pub const DOCK_DEFAULT_SIDE_DIP: u32 = 320;
pub const DOCK_DEFAULT_ROW_DIP: u32 = 200;
/// 履歴ファイルで許容するドッキングウィンドウのサイズ上限(DIP)
pub const DOCK_MAX_DIP: u32 = 10_000;
/// ドッキング可能範囲: 編集領域の端から幅(高さ)に対するこの割合以内
pub const DOCK_DROP_RATIO: f64 = 0.25;
/// ドッキング時のプレビュー矩形の不透明度(0〜255)
pub const DOCK_PREVIEW_ALPHA: u8 = 90;

/// ドッキングする辺
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockSide {
    pub const ALL: [DockSide; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    /// `DockRanges::sizes` のインデックス
    pub fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Top => 2,
            Self::Bottom => 3,
        }
    }

    /// 左右の辺か(ウィンドウサイズが幅になるか)
    pub fn is_column(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// アウトラインウィンドウの配置方法
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockPlace {
    /// フローティングウィンドウ。ドラッグでドッキング可能
    #[default]
    Float,
    /// フローティングウィンドウ。ドラッグしてもドッキングしない
    NoDock,
    Left,
    Right,
    Top,
    Bottom,
}

impl DockPlace {
    /// ドッキングする辺(フローティング配置は None)
    pub fn side(self) -> Option<DockSide> {
        match self {
            Self::Left => Some(DockSide::Left),
            Self::Right => Some(DockSide::Right),
            Self::Top => Some(DockSide::Top),
            Self::Bottom => Some(DockSide::Bottom),
            Self::Float | Self::NoDock => None,
        }
    }

    pub fn of_side(side: DockSide) -> Self {
        match side {
            DockSide::Left => Self::Left,
            DockSide::Right => Self::Right,
            DockSide::Top => Self::Top,
            DockSide::Bottom => Self::Bottom,
        }
    }
}

/// ドッキングウィンドウ・境界線・残りの編集領域の配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockPlan {
    /// ドッキングウィンドウの矩形
    pub window: Rect,
    /// ウィンドウと編集領域の境界線
    pub boundary: Rect,
    /// 残りの編集領域
    pub edit: Rect,
    /// 実際に使用するウィンドウサイズ(左右は幅、上下は高さ。物理ピクセル)
    pub size: i32,
}

/// 編集領域の外側寸法と最小保持サイズから、ウィンドウサイズの上限を算出する
fn max_size(area: Rect, side: DockSide, bar: i32, edit_min: (i32, i32)) -> i32 {
    let (extent, keep) = if side.is_column() {
        (area.w, edit_min.0)
    } else {
        (area.h, edit_min.1)
    };
    (extent - bar - keep).max(0)
}

/// 領域 `area`(上下のバーを除いたウィンドウ内部)の `side` にサイズ `size`(物理ピクセル)でドッキングしたときの配置。
/// 編集領域に最小サイズ `edit_min`(幅, 高さ)が残る範囲まで `size` を縮小して使用する(記憶しているサイズは変えない)
pub fn dock_plan(
    area: Rect,
    side: DockSide,
    size: i32,
    bar: i32,
    edit_min: (i32, i32),
) -> DockPlan {
    let size = size.clamp(0, max_size(area, side, bar, edit_min));
    let (window, boundary, edit) = match side {
        DockSide::Left => (
            Rect::new(area.x, area.y, size, area.h),
            Rect::new(area.x + size, area.y, bar, area.h),
            Rect::new(area.x + size + bar, area.y, area.w - size - bar, area.h),
        ),
        DockSide::Right => (
            Rect::new(area.right() - size, area.y, size, area.h),
            Rect::new(area.right() - size - bar, area.y, bar, area.h),
            Rect::new(area.x, area.y, area.w - size - bar, area.h),
        ),
        DockSide::Top => (
            Rect::new(area.x, area.y, area.w, size),
            Rect::new(area.x, area.y + size, area.w, bar),
            Rect::new(area.x, area.y + size + bar, area.w, area.h - size - bar),
        ),
        DockSide::Bottom => (
            Rect::new(area.x, area.bottom() - size, area.w, size),
            Rect::new(area.x, area.bottom() - size - bar, area.w, bar),
            Rect::new(area.x, area.y, area.w, area.h - size - bar),
        ),
    };
    DockPlan {
        window,
        boundary,
        edit,
        size,
    }
}

/// 境界線のドラッグやサイズ入力で指定された `size` を、最小 `min` と編集領域の最小保持サイズから決まる上限の間に収める
/// (上限が最小値未満の場合は上限を返す)
pub fn clamp_dock_size(
    area: Rect,
    side: DockSide,
    size: i32,
    bar: i32,
    min: i32,
    edit_min: (i32, i32),
) -> i32 {
    let max = max_size(area, side, bar, edit_min);
    size.clamp(min.min(max), max)
}

/// 境界線の中央をポインター `pt` に置いたときのウィンドウサイズ(`clamp_dock_size` でクランプする)
pub fn dock_size_at(
    area: Rect,
    side: DockSide,
    pt: (i32, i32),
    bar: i32,
    min: i32,
    edit_min: (i32, i32),
) -> i32 {
    let size = match side {
        DockSide::Left => pt.0 - area.x - bar / 2,
        DockSide::Right => area.right() - pt.0 - (bar - bar / 2),
        DockSide::Top => pt.1 - area.y - bar / 2,
        DockSide::Bottom => area.bottom() - pt.1 - (bar - bar / 2),
    };
    clamp_dock_size(area, side, size, bar, min, edit_min)
}

/// 点 `pt` に対応するドッキング辺。領域内で端から幅(高さ)の 25% 以内にある辺のうち最も近いものを返す
/// (同距離なら左・右・上・下の順)。領域外またはどの端からも遠い中央は None
pub fn drop_side(area: Rect, pt: (i32, i32)) -> Option<DockSide> {
    if !area.contains_point(pt.0, pt.1) {
        return None;
    }
    let reach_w = (f64::from(area.w) * DOCK_DROP_RATIO).round() as i32;
    let reach_h = (f64::from(area.h) * DOCK_DROP_RATIO).round() as i32;
    let dist = [
        (DockSide::Left, pt.0 - area.x, reach_w),
        (DockSide::Right, area.right() - 1 - pt.0, reach_w),
        (DockSide::Top, pt.1 - area.y, reach_h),
        (DockSide::Bottom, area.bottom() - 1 - pt.1, reach_h),
    ];
    dist.into_iter()
        .filter(|(_, d, reach)| d <= reach)
        .min_by_key(|(_, d, _)| *d)
        .map(|(side, _, _)| side)
}

/// ドラッグ中にウィンドウ側だけで判定するために事前に渡しておくドッキング可能範囲(座標は主ウィンドウ内側。物理ピクセル)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockRanges {
    /// 編集領域(上下のバーを除いたウィンドウ内側。ドッキングウィンドウを含む)
    pub area: Rect,
    /// 各辺にドッキングしたときのウィンドウサイズ(左・右・上・下の順。物理ピクセル)
    pub sizes: [i32; 4],
    /// 境界線の太さ
    pub bar: i32,
    /// 編集領域に残す最小サイズ(幅, 高さ)
    pub edit_min: (i32, i32),
    /// フローティング表示時のウィンドウサイズ(物理ピクセル。幅, 高さ)
    pub float_size: (i32, i32),
    /// ドッキング可能か(ドッキング禁止時は false)
    pub enabled: bool,
}

impl DockRanges {
    /// 辺 `side` にドッキングしたときのウィンドウ矩形
    pub fn window_of(&self, side: DockSide) -> Rect {
        dock_plan(
            self.area,
            side,
            self.sizes[side.index()],
            self.bar,
            self.edit_min,
        )
        .window
    }

    /// 点 `pt` でドロップしたときのドッキング辺とプレビュー矩形(ドッキング不可なら None)
    pub fn target(&self, pt: (i32, i32)) -> Option<(DockSide, Rect)> {
        if !self.enabled {
            return None;
        }
        let side = drop_side(self.area, pt)?;
        Some((side, self.window_of(side)))
    }
}

/// ドッキング解除してフローティング表示に戻す際、ポインター `pt` にタイトルバーが来るウィンドウ矩形(サイズは `size` の幅・高さ)
pub fn float_rect_at(pt: (i32, i32), size: (i32, i32), band: i32) -> Rect {
    Rect::new(pt.0 - size.0 / 2, pt.1 - band / 2, size.0, size.1)
}

/// ドッキング表示時のウィンドウ内レイアウト(ウィンドウ内側座標。物理ピクセル)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockedLayout {
    /// タイトルバー(ウィンドウ上端、幅いっぱい)
    pub band: Rect,
    /// タイトルバー右端のボタン(左から 更新・[▼]・[×])
    pub buttons: [Rect; 3],
    /// ツリー・一覧・メッセージの表示範囲(タイトルバー下の残り全体)
    pub content: Rect,
}

/// ウィンドウ内寸 `width`×`height` に対するドッキング表示のレイアウト。ボタンはタイトルバー右端から間隔を空けて並べ、上下中央揃えにする
pub fn docked_layout(width: i32, height: i32, scale: f64) -> DockedLayout {
    let px = |dip: f64| (dip * scale).round() as i32;
    let (band_h, button, gap) = (
        px(DOCK_BAND_DIP),
        px(DOCK_BUTTON_DIP),
        px(DOCK_BUTTON_GAP_DIP),
    );
    let band_h = band_h.min(height.max(0));
    let top = (band_h - button) / 2;
    let right = width - gap;
    let at = |n: i32| Rect::new(right - (n + 1) * button - n * gap, top, button, button);
    DockedLayout {
        band: Rect::new(0, 0, width.max(0), band_h),
        buttons: [at(2), at(1), at(0)],
        content: Rect::new(0, band_h, width.max(0), (height - band_h).max(0)),
    }
}

/// フローティング表示の下段ボタン並びの左端に置く [▼] ボタンの矩形。`copy` は「コピー」ボタンの矩形、`margin` はウィンドウ左余白
pub fn float_menu_button_rect(copy: Rect, margin: i32) -> Rect {
    Rect::new(margin, copy.y, copy.h * 3 / 2, copy.h)
}

#[cfg(test)]
#[path = "../../../test/platform/unit/dock/tests.rs"]
mod tests;
