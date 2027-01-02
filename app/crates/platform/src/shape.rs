//! 図形計算(OS 非依存)。角丸矩形の角を滑らかに描画するためのピクセル被覆率を算出する

/// 1 画素を縦横に分けて調べる数(多いほど正確。角の画素だけなので軽い)
const SAMPLES: i32 = 8;

/// 幅 `w`・高さ `h`・角丸半径 `radius` の角丸矩形がピクセル (`px`, `py`) を覆う割合(0.0〜1.0)。
/// 矩形左上が原点で、ピクセルは左上の整数座標で指定する。矩形外は 0。
/// 半径は幅・高さの半分までにクランプする。角領域以外の内側は計算せず 1 を返す
pub fn round_rect_coverage(w: i32, h: i32, radius: f32, px: i32, py: i32) -> f32 {
    if px < 0 || py < 0 || px >= w || py >= h {
        return 0.0;
    }
    let r = radius.max(0.0).min(w as f32 / 2.0).min(h as f32 / 2.0);
    // 角の領域(丸みを含む整数の幅)の外は、まるごと内側
    let reach = r.ceil() as i32;
    let in_x_band = px >= reach && px < w - reach;
    let in_y_band = py >= reach && py < h - reach;
    if in_x_band || in_y_band {
        return 1.0;
    }
    let (wf, hf) = (w as f32, h as f32);
    let mut inside = 0;
    for j in 0..SAMPLES {
        for i in 0..SAMPLES {
            let x = px as f32 + (i as f32 + 0.5) / SAMPLES as f32;
            let y = py as f32 + (j as f32 + 0.5) / SAMPLES as f32;
            // 角の円の中心に最も近い点までの距離で、内側か判定する
            let cx = x.clamp(r, wf - r);
            let cy = y.clamp(r, hf - r);
            let (dx, dy) = (x - cx, y - cy);
            if dx * dx + dy * dy <= r * r {
                inside += 1;
            }
        }
    }
    inside as f32 / (SAMPLES * SAMPLES) as f32
}

#[cfg(test)]
#[path = "../../../test/platform/unit/shape/tests.rs"]
mod tests;
