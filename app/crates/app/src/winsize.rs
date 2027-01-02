//! ウィンドウの大きさ・位置の記憶。覚える値の作り方と、開くときの大きさ・位置の決め方。OS に依らない純粋な関数。
//!
//! 大きさは、内側(メニューバー・枠・タイトルを除く、中身を出す範囲)の論理ピクセル(物理ピクセル ÷ 表示スケール)で持つ。
//! ウィンドウを作るときの指定(`config::INITIAL_WIDTH`・`INITIAL_HEIGHT`)と同じ意味の値なので、
//! 戻したとき、表示スケールが違っても見た目が同じ大きさになる。位置は、外側の左上の画面の座標(物理ピクセル)で持つ。

use reppuu_config::WindowSize;
use reppuu_platform::Rect;

use crate::config::{PlaceMode, StartState, WindowPrefs};
use crate::startup::WindowGeometry;

/// ウィンドウを開くときの指定
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OpenSize {
    /// 内側の大きさ(論理ピクセル)。最大化して開くときは、元に戻したときの大きさ
    pub width: f64,
    pub height: f64,
    /// 最大化して開く
    pub maximized: bool,
}

/// 大きさを覚える・使うか。履歴を使えて(`history_enabled`)、大きさを指定して作ったウィンドウ(`fixed_by_option`)でないときだけ
pub(crate) fn should_remember(history_enabled: bool, fixed_by_option: bool) -> bool {
    history_enabled && !fixed_by_option
}

/// 烈風の並べる操作(重ねて表示・並べて表示・縦横の最大化)で起きた大きさの変化を、覚えないために見分ける印。
///
/// 並べる操作の中で OS が出す大きさの変化(`Resized`)は、winit がその場では渡さず、あとでまとめて渡す。
/// そこで、操作を終えた直後の内側の大きさ(物理ピクセル)を覚えておき、その大きさの `Resized` が来るまでの変化
/// (最大化を戻したときの途中の大きさを含む)を覚えないことにする。来なかったとき・来たあとに、利用者が手で変えた
/// 大きさは覚える。印は、イベントを処理し終えるたび(`end_turn`)に消す(まとめて渡されるのは、その前なので)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ArrangeGuard {
    expected: Option<(u32, u32)>,
    /// 並べる操作のあと、イベントの処理を終えるまで(位置の変化を覚えない)
    arranged: bool,
}

impl ArrangeGuard {
    /// 並べる操作を終えた。`size` はそのときの内側の大きさ(物理ピクセル)
    pub(crate) fn begin(&mut self, size: (u32, u32)) {
        self.expected = Some(size);
        self.arranged = true;
    }

    /// イベントを処理し終えた(印を消す)
    pub(crate) fn end_turn(&mut self) {
        self.expected = None;
        self.arranged = false;
    }

    /// 位置変更通知を記録してよいか。並べる操作の後の同一処理内は偽
    pub(crate) fn should_remember_move(&self) -> bool {
        !self.arranged
    }

    /// 内側サイズが `size` に変わった通知を記録してよいか。並べる操作の分は偽(整列後のサイズが届いたら印を解除する)
    pub(crate) fn should_remember(&mut self, size: (u32, u32)) -> bool {
        match self.expected {
            None => true,
            Some(arranged) => {
                if size == arranged {
                    self.expected = None;
                }
                false
            }
        }
    }
}

/// 物理ピクセルの長さ `physical` を、表示スケール `scale` の論理ピクセルに(四捨五入)。
/// スケールが 0 以下なら 1.0 として扱う
pub(crate) fn to_logical(physical: u32, scale: f64) -> u32 {
    (f64::from(physical) / sane_scale(scale)).round() as u32
}

fn sane_scale(scale: f64) -> f64 {
    if scale > 0.0 { scale } else { 1.0 }
}

/// 覚える値。`physical` は内側の大きさ(物理ピクセル。最大化していれば元に戻したときの大きさ)、
/// `scale` は表示スケール、`maximized` は最大化しているか。大きさが覚えてよい範囲に無ければ None
pub(crate) fn to_remember(physical: (u32, u32), scale: f64, maximized: bool) -> Option<WindowSize> {
    Some(WindowSize {
        width: to_logical(physical.0, scale),
        height: to_logical(physical.1, scale),
        maximized,
    })
    .filter(WindowSize::is_valid)
}

/// 大きさ `size`(論理ピクセル。幅・高さ)を、`limit`(作業領域に収まる内側の大きさの上限。論理ピクセル)に収める。
/// 上限が分からなければ、そのまま
pub(crate) fn fit_to_limit(size: (f64, f64), limit: Option<(f64, f64)>) -> (f64, f64) {
    match limit {
        Some((w, h)) => (size.0.min(w), size.1.min(h)),
        None => size,
    }
}

/// 開くときの大きさ。覚えた値 `saved` があれば、それを `limit` に収めて使い(最大化していたなら最大化で開く)、
/// 無ければ `default`(論理ピクセル。幅・高さ)で、最大化せずに開く
pub(crate) fn open_size(
    saved: Option<WindowSize>,
    default: (f64, f64),
    limit: Option<(f64, f64)>,
) -> OpenSize {
    match saved.filter(WindowSize::is_valid) {
        Some(s) => {
            let (width, height) = fit_to_limit((f64::from(s.width), f64::from(s.height)), limit);
            OpenSize {
                width,
                height,
                maximized: s.maximized,
            }
        }
        None => OpenSize {
            width: default.0,
            height: default.1,
            maximized: false,
        },
    }
}

/// 今の位置を覚えてよいか。最大化・最小化の間の位置は、元の位置ではないので覚えない
pub(crate) fn position_to_remember(maximized: bool, minimized: bool) -> bool {
    !maximized && !minimized
}

/// 起動時に位置が画面に入っているか判定するためのウィンドウ左上領域のサイズ(物理ピクセル)
const POSITION_PROBE: (i32, i32) = (100, 30);
/// 画面の端の外にある、OS の見えない枠の分(物理ピクセル)。これだけ広げた作業領域で照らす
const POSITION_SLACK: i32 = 16;

/// 開くときの大きさと、置く位置
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OpenPlacement {
    pub size: OpenSize,
    /// 左上の位置(画面の座標。物理ピクセル)。None は OS に任せる
    pub position: Option<(i32, i32)>,
}

/// 位置 `pos`(ウィンドウの左上)が、どれかのモニターの作業領域に入っていればそれを返す。
/// 左上の `POSITION_PROBE` の四角が入らなければ None(画面の外に出ないため)。
/// モニターの情報が無い(`monitors` が空)ときは、そのまま返す
pub(crate) fn fit_position(pos: (i32, i32), monitors: &[Rect]) -> Option<(i32, i32)> {
    if monitors.is_empty() {
        return Some(pos);
    }
    let inside = monitors.iter().any(|m| {
        pos.0 >= m.x - POSITION_SLACK
            && pos.1 >= m.y - POSITION_SLACK
            && pos.0 + POSITION_PROBE.0 <= m.right() + POSITION_SLACK
            && pos.1 + POSITION_PROBE.1 <= m.bottom() + POSITION_SLACK
    });
    inside.then_some(pos)
}

/// 起動引数で指定した、ウィンドウの外側の位置と大きさ(画面の座標、物理ピクセル)。None は今のまま
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OuterRect {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// 起動引数の指定 `geometry` から、作成ウィンドウに適用する外側の位置とサイズを決める。
/// `current` は現在の外側の左上(取得できなければ None)、`monitors` は各モニターの作業領域。
/// 位置は画面外なら適用しない(現在位置のまま)。片方だけの指定(`-WX` だけ・`-SX` だけ)はその値だけを使い、
/// 位置の片方だけ指定された場合はもう片方の現在値で画面内判定する。適用対象が無ければ None
pub(crate) fn launch_rect(
    geometry: &WindowGeometry,
    current: Option<(i32, i32)>,
    monitors: &[Rect],
) -> Option<OuterRect> {
    let width = geometry.width.filter(|&n| n >= 1);
    let height = geometry.height.filter(|&n| n >= 1);
    let (x, y) = match (geometry.x, geometry.y) {
        (Some(x), Some(y)) => {
            fit_position((x, y), monitors).map_or((None, None), |(x, y)| (Some(x), Some(y)))
        }
        (Some(x), None) => match current {
            Some((_, cy)) => {
                fit_position((x, cy), monitors).map_or((None, None), |_| (Some(x), None))
            }
            None => (Some(x), None),
        },
        (None, Some(y)) => match current {
            Some((cx, _)) => {
                fit_position((cx, y), monitors).map_or((None, None), |_| (None, Some(y)))
            }
            None => (None, Some(y)),
        },
        (None, None) => (None, None),
    };
    let rect = OuterRect {
        x,
        y,
        width,
        height,
    };
    (rect != OuterRect::default()).then_some(rect)
}

/// 設定(`prefs`)と、覚えた大きさ・位置から、開くときの大きさと位置を決める。
/// 大きさ: `Default` = 決まった大きさ(`default`)、`Last` = 覚えた値(無ければ決まった大きさ。今の動き)、
/// `Custom` = 設定の幅・高さ。どれも `limit`(作業領域に収まる上限)に収める。
/// 最大化: `Last` は覚えた値、それ以外は設定の状態。
/// 位置: `Default` = OS 任せ、`Last` = 覚えた位置、`Custom` = 設定の位置。どれも画面に入らなければ OS 任せ
pub(crate) fn open_placement(
    prefs: &WindowPrefs,
    saved: Option<WindowSize>,
    saved_position: Option<(i32, i32)>,
    default: (f64, f64),
    limit: Option<(f64, f64)>,
    monitors: &[Rect],
) -> OpenPlacement {
    let maximized_by_setting = prefs.state == StartState::Maximized;
    let size = match prefs.size_mode {
        PlaceMode::Last => open_size(saved, default, limit),
        PlaceMode::Default => OpenSize {
            maximized: maximized_by_setting,
            ..open_size(None, default, limit)
        },
        PlaceMode::Custom => {
            let (width, height) =
                fit_to_limit((f64::from(prefs.width), f64::from(prefs.height)), limit);
            OpenSize {
                width,
                height,
                maximized: maximized_by_setting,
            }
        }
    };
    let position = match prefs.position_mode {
        PlaceMode::Default => None,
        PlaceMode::Last => saved_position,
        PlaceMode::Custom => Some((prefs.x, prefs.y)),
    }
    .and_then(|p| fit_position(p, monitors));
    OpenPlacement { size, position }
}

#[cfg(test)]
#[path = "../../../test/app/unit/winsize/tests.rs"]
mod tests;
