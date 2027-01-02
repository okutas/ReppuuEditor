//! 背景画像: 読み込んだピクセル配列、背景色と合成した不透明ビットマップ、描画範囲に掛かるタイルの配置計算。
//! OS 非依存(画像のデコードは実装側で行う)。

use std::any::Any;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::types::{Color, Rect};

/// 読み込み可能な画像の一辺の上限(ピクセル)。これを超える画像は表示しない
pub const IMAGE_SIDE_MAX: u32 = 8192;

/// 不透明度の上限(%)
pub const OPACITY_MAX: u32 = 100;

/// 読み込んだ画像: 32 ビット BGRA(1 画素 4 バイト、パディングなしで上から下へ。非乗算アルファ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageBuf {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 生成順に付与する ID(ピクセル比較を行わず同一ビットマップか判定するため)
static NEXT_BITMAP_ID: AtomicU64 = AtomicU64::new(1);

/// 一辺がこの値未満の方向は、この値以上になる整数倍までタイル状に展開して保持する
/// (繰り返し描画時の転送回数を抑えるため)
pub const TILE_MIN_SIDE: u32 = 256;

/// 背景色と合成した不透明ビットマップ(32 ビット BGRA。描画時は転送のみ)。
/// 比較は ID のみで行う(画素内容が同じでも別に生成したインスタンスは別扱い)。
///
/// サイズは 2 種類保持する: 元画像のサイズ(`width`・`height`。配置計算に使用)と、保持している画素バッファのサイズ
/// (`period_width`・`period_height`。一辺が `TILE_MIN_SIDE` 未満の方向は整数倍に並べたサイズ。繰り返し描画時の周期)。
///
/// 画素バッファは描画層が OS ビットマップ(`native`)へ転送した後に解放する。メモリは画像 1 枚分に抑えられ、
/// 転送済みビットマップはこのオブジェクトの生存中のみ保持される(ウィンドウ間で共有)
pub struct BgBitmap {
    id: u64,
    /// 保持している画素バッファのサイズ(タイル展開後の周期)
    period: (u32, u32),
    /// 元画像のサイズ
    source: (u32, u32),
    /// 画素配列(BGRA、アルファは 255)。OS ビットマップへ転送後は None
    pixels: Mutex<Option<Vec<u8>>>,
    /// 描画層が生成した OS ビットマップ(中身は描画層のみが解釈)
    native: Mutex<Option<Box<dyn Any + Send>>>,
}

/// 他スレッドのパニックでポイズン状態になった Mutex でも中身をそのまま利用する
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BgBitmap {
    /// 画素の並び `bgra`(`width` × `height` × 4 バイト)から作る。並べていない(元の大きさと同じ)
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Self {
        Self::with_source(width, height, bgra, (width, height))
    }

    /// 並べた画素の並び `bgra`(`period_width` × `period_height` × 4 バイト)と、元の画像の大きさ `source` から作る
    pub fn with_source(
        period_width: u32,
        period_height: u32,
        bgra: Vec<u8>,
        source: (u32, u32),
    ) -> Self {
        Self {
            id: NEXT_BITMAP_ID.fetch_add(1, Ordering::Relaxed),
            period: (period_width, period_height),
            source,
            pixels: Mutex::new(Some(bgra)),
            native: Mutex::new(None),
        }
    }

    /// 作ったときに付いた番号
    pub fn id(&self) -> u64 {
        self.id
    }

    /// 元の画像の大きさ(画像の置き方・繰り返さない向きに写す大きさ)
    pub fn width(&self) -> u32 {
        self.source.0
    }

    pub fn height(&self) -> u32 {
        self.source.1
    }

    /// 持っている画素の大きさ(繰り返す向きの周期)
    pub fn period_width(&self) -> u32 {
        self.period.0
    }

    pub fn period_height(&self) -> u32 {
        self.period.1
    }

    /// 画素データが残っていれば `f` に渡す(BGRA、アルファは 255)。解放済みなら None
    pub fn with_pixels<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        lock(&self.pixels).as_deref().map(f)
    }

    /// 画素データが残っていればそのコピーを返す(テスト・確認用)
    pub fn pixels(&self) -> Option<Vec<u8>> {
        lock(&self.pixels).clone()
    }

    /// 画素データを解放する(OS ビットマップへ転送後)。解放したら true
    pub fn release_pixels(&self) -> bool {
        lock(&self.pixels).take().is_some()
    }

    /// 描画層が生成した OS ビットマップを保持する(このオブジェクトの破棄時に一緒に解放される)
    pub fn set_native(&self, native: Box<dyn Any + Send>) {
        *lock(&self.native) = Some(native);
    }

    /// OS ビットマップがあれば `f` に渡す
    pub fn with_native<R>(&self, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        lock(&self.native).as_deref().map(|n| f(n))
    }

    /// OS ビットマップを保持しているか
    pub fn has_native(&self) -> bool {
        lock(&self.native).is_some()
    }
}

impl PartialEq for BgBitmap {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for BgBitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BgBitmap")
            .field("id", &self.id)
            .field("source", &self.source)
            .field("period", &self.period)
            .finish()
    }
}

/// 画像 `img` を、不透明度 `opacity`(0〜100 %)と画像の透けを掛けて、背景色 `bg` と混ぜた不透明のビットマップにする。
/// 色 = 画像 × a + 背景色 × (1 − a)、a = 画像の透け × 不透明度 ÷ 100(各チャンネルは四捨五入)。
/// 一辺が `TILE_MIN_SIDE` に満たない向きは、`TILE_MIN_SIDE` 以上になる整数倍まで並べた画素にする
/// (元の大きさは `BgBitmap::width`・`height` で残る)
pub fn blend_image(img: &ImageBuf, opacity: u32, bg: Color) -> BgBitmap {
    let opacity = opacity.min(OPACITY_MAX);
    let full = 255 * OPACITY_MAX;
    let mut base = Vec::with_capacity(img.bgra.len());
    for px in img.bgra.as_chunks::<4>().0 {
        let alpha = u32::from(px[3]) * opacity;
        let mix = |front: u8, back: u8| -> u8 {
            ((u32::from(front) * alpha + u32::from(back) * (full - alpha) + full / 2) / full) as u8
        };
        base.extend_from_slice(&[mix(px[0], bg.b), mix(px[1], bg.g), mix(px[2], bg.r), 255]);
    }
    let (w, h) = (img.width as usize, img.height as usize);
    let (kx, ky) = (tile_count(img.width), tile_count(img.height));
    if w == 0 || h == 0 || (kx == 1 && ky == 1) {
        return BgBitmap::new(img.width, img.height, base);
    }
    let row_bytes = w * 4;
    let mut out = Vec::with_capacity(base.len() * kx as usize * ky as usize);
    for y in 0..h * ky as usize {
        let row = &base[(y % h) * row_bytes..][..row_bytes];
        for _ in 0..kx {
            out.extend_from_slice(row);
        }
    }
    BgBitmap::with_source(
        img.width * kx,
        img.height * ky,
        out,
        (img.width, img.height),
    )
}

/// 一辺 `len` の画像を並べる数: `TILE_MIN_SIDE` 以上になる最小の整数倍(`len` が 0 なら 1)
fn tile_count(len: u32) -> u32 {
    if len == 0 {
        1
    } else {
        TILE_MIN_SIDE.div_ceil(len).max(1)
    }
}

/// 差し替えアイコンを通常表示するときの不透明度(%)
pub const ICON_FULL_OPACITY: u32 = 100;
/// 差し替えアイコンを無効状態のボタン・項目に描画するときの不透明度(%)
pub const ICON_DISABLED_OPACITY: u32 = 40;

/// `width`×`height` の画像を、縦横の比を保って一辺 `side` の正方形の枠に収めたときの大きさ
/// (長い辺が `side`。短い辺は四捨五入し、1 以上)。どれかが 0 なら (0, 0)
pub fn fit_size(width: u32, height: u32, side: u32) -> (u32, u32) {
    if width == 0 || height == 0 || side == 0 {
        return (0, 0);
    }
    let long = u64::from(width.max(height));
    let fit = |len: u32| ((u64::from(len) * u64::from(side) + long / 2) / long).max(1) as u32;
    (fit(width), fit(height))
}

/// 1 方向の重み: 出力の画素ごとに、(読み始める入力の位置, そこから続く入力の画素の重み)。重みの合計は 1
fn axis_weights(src: u32, dst: u32) -> Vec<(usize, Vec<f32>)> {
    let step = src as f32 / dst as f32;
    let last_index = src.saturating_sub(1) as usize;
    (0..dst)
        .map(|i| {
            if dst < src {
                // 縮める: 出力の 1 画素が覆う入力の範囲を、覆う長さで平均する
                let lo = i as f32 * step;
                let hi = (lo + step).min(src as f32);
                let first = (lo as usize).min(last_index);
                let end = (hi.ceil() as usize).clamp(first + 1, src as usize);
                let weights = (first..end)
                    .map(|s| (hi.min((s + 1) as f32) - lo.max(s as f32)).max(0.0) / step)
                    .collect();
                (first, weights)
            } else {
                // 広げる(同じ大きさを含む): 画素の中心どうしの位置で、隣の 2 画素を混ぜる
                let at = ((i as f32 + 0.5) * step - 0.5).clamp(0.0, last_index as f32);
                let first = at as usize;
                let t = at - first as f32;
                if first < last_index {
                    (first, vec![1.0 - t, t])
                } else {
                    (first, vec![1.0])
                }
            }
        })
        .collect()
}

/// 画像を縦横比を保って一辺 `side` の枠に収まるサイズ(`fit_size`)へ滑らかにリサイズする。
/// 戻り値の画素は乗算済みアルファ形式(B・G・R にアルファ値を乗じたもの)で、透明画素の色が周囲に滲まない
pub fn fit_image(img: &ImageBuf, side: u32) -> ImageBuf {
    let (width, height) = fit_size(img.width, img.height, side);
    let (src_w, src_h) = (img.width as usize, img.height as usize);
    let source: Vec<[f32; 4]> = img
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| {
            let a = f32::from(px[3]) / 255.0;
            [
                f32::from(px[0]) * a,
                f32::from(px[1]) * a,
                f32::from(px[2]) * a,
                f32::from(px[3]),
            ]
        })
        .collect();
    if width == 0 || height == 0 || source.len() < src_w * src_h {
        return ImageBuf {
            width: 0,
            height: 0,
            bgra: Vec::new(),
        };
    }
    let mix = |weights: &[f32], pick: &dyn Fn(usize) -> [f32; 4]| {
        weights
            .iter()
            .enumerate()
            .fold([0.0f32; 4], |mut sum, (k, w)| {
                let px = pick(k);
                for (s, v) in sum.iter_mut().zip(px) {
                    *s += v * w;
                }
                sum
            })
    };
    // 横、縦の順にかける
    let columns = axis_weights(img.width, width);
    let mut middle = Vec::with_capacity(width as usize * src_h);
    for y in 0..src_h {
        for (first, weights) in &columns {
            middle.push(mix(weights, &|k| source[y * src_w + first + k]));
        }
    }
    let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
    for (first, weights) in axis_weights(img.height, height) {
        for x in 0..width as usize {
            let px = mix(&weights, &|k| middle[(first + k) * width as usize + x]);
            bgra.extend(px.map(|v| v.round().clamp(0.0, 255.0) as u8));
        }
    }
    ImageBuf {
        width,
        height,
        bgra,
    }
}

/// 転送 1 回分: 画像の矩形 `src` を描画先 (`x`, `y`) へコピーする
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub src: Rect,
    pub x: i32,
    pub y: i32,
}

/// 横(縦)方向で、画像の並びの先頭位置。`lo`〜`hi` の範囲に掛かる、長さ `len` の画像の左端(上端)。
/// 繰り返さないときは、置いた位置 `origin` の 1 つだけ(範囲に掛かるとき)
fn starts(lo: i32, hi: i32, origin: i32, len: i32, repeat: bool) -> Vec<i32> {
    if !repeat {
        return if origin < hi && origin + len > lo {
            vec![origin]
        } else {
            Vec::new()
        };
    }
    let first = origin + (lo - origin).div_euclid(len) * len;
    let mut out = Vec::new();
    let mut at = first;
    while at < hi {
        out.push(at);
        at += len;
    }
    out
}

/// 画像を、左上を `origin` に置いたとき、描く範囲 `area` に掛かる分の並べ方。`period` は持っている画素の大きさ、
/// `source` は元の画像の大きさ。繰り返す向き(`repeat` の横・縦)は、持っている大きさ(周期)で、置いた位置を基準に、
/// その向きの前後の両方へ、範囲を埋めるまで並べる。繰り返さない向きは、元の大きさの分だけ(1 つ)写す。
/// 範囲の外へ出る分は切る。画像が空・範囲が空なら無い
pub fn image_tiles(
    area: Rect,
    origin: (i32, i32),
    period: (i32, i32),
    source: (i32, i32),
    repeat: (bool, bool),
) -> Vec<Tile> {
    let w = if repeat.0 { period.0 } else { source.0 };
    let h = if repeat.1 { period.1 } else { source.1 };
    if w <= 0 || h <= 0 || area.w <= 0 || area.h <= 0 {
        return Vec::new();
    }
    let xs = starts(area.x, area.right(), origin.0, w, repeat.0);
    let ys = starts(area.y, area.bottom(), origin.1, h, repeat.1);
    let mut out = Vec::with_capacity(xs.len() * ys.len());
    for &y0 in &ys {
        for &x0 in &xs {
            if let Some(dst) = Rect::new(x0, y0, w, h).intersect(&area) {
                out.push(Tile {
                    src: Rect::new(dst.x - x0, dst.y - y0, dst.w, dst.h),
                    x: dst.x,
                    y: dst.y,
                });
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../test/platform/unit/image/tests.rs"]
mod tests;
