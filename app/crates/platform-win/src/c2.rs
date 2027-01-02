//! GDI + DirectWrite 描画層: 1 行分のビットマップ(GDI 互換)へ DirectWrite で描画し、BitBlt でウィンドウへ転送する。
//! ウィンドウ全体サイズのビットマップは作らない(メモリ消費を抑えるため)。

use reppuu_platform::{
    BgBitmap, Caret, CaretShape, Color, DrawItem, DrawList, FontMetrics, FontSpec, GlyphKind,
    NativeWindow, PhysicalSize, PlatformError, Rect, Renderer, Result, UiFont, image_tiles,
    round_rect_coverage,
};
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_GLYPH_RUN, DWRITE_MEASURING_MODE, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, IDWriteBitmapRenderTarget,
    IDWriteRenderingParams,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DC_BRUSH,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FillRect, GdiFlush, GetDC, GetPixel, GetStockObject,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject, SetDCBrushColor, SetPixelV,
};
use windows::Win32::UI::WindowsAndMessaging::{SCROLL_WINDOW_FLAGS, ScrollWindowEx};

use crate::color::{ColorCtx, LayerColor, to_byte};
use crate::font::{FontSet, FontSource, SMALL_FONT_RATIO, win_err};
use crate::glyph::GlyphSink;
use crate::grid::{self, MARK_THICKNESS};
use crate::iconfont::IconFont;
use crate::line::{LineDrawer, LinePlace, PreparedLine};
use crate::uifont::UiGdi;

/// ビットマップの描画で使う pixels-per-DIP(座標は物理ピクセルのまま使う)
const PIXELS_PER_DIP: f32 = 1.0;
/// `GetPixel` が失敗したときの値(CLR_INVALID)
const PIXEL_INVALID: u32 = 0xFFFF_FFFF;
/// グレースケールで描くときの ClearType の強さ(0 でにじみなし)
const GRAYSCALE_LEVEL: f32 = 0.0;

/// ウィンドウ DC のラッパー(ReleaseDC 漏れを防ぐ)
struct WindowDc {
    hwnd: HWND,
    hdc: HDC,
}

impl WindowDc {
    fn new(hwnd: HWND) -> std::result::Result<Self, String> {
        // SAFETY: hwnd は自分のウィンドウ。ReleaseDC は Drop で必ず呼ぶ
        let hdc = unsafe { GetDC(Some(hwnd)) };
        if hdc.is_invalid() {
            return Err("GetDC に失敗".into());
        }
        Ok(Self { hwnd, hdc })
    }
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        // SAFETY: new で GetDC した DC を、同じウィンドウで解放する
        unsafe { ReleaseDC(Some(self.hwnd), self.hdc) };
    }
}

/// 背景画像ビットマップのキャッシュ(GDI のメモリ DC に選択した DIB)。帯ビットマップへ `BitBlt` で転送するために保持する。
/// `BgBitmap` に保持させる(`set_native`)ことで、同一ビットマップを使うウィンドウ間で 1 つを共有し、
/// ビットマップ破棄時にまとめて解放される。描画を行う UI スレッド専用
struct ImageDib {
    dc: HDC,
    bitmap: HBITMAP,
    /// DC に初期選択されていたオブジェクト(復元用)
    old: HGDIOBJ,
}

// SAFETY: GDI ハンドルはプロセス内で有効な数値であり、所有者(`BgBitmap`)がどのスレッドで破棄(drop)されても解放できる。
// 描画(ピクセル転送)は UI スレッドでのみ行う
unsafe impl Send for ImageDib {}

impl ImageDib {
    /// ピクセルデータ `pixels`(`width` × `height` × 4 バイトの BGRA)をコピーした DIB を作成し、メモリ DC に選択(SelectObject)する
    fn new(width: i32, height: i32, pixels: &[u8]) -> std::result::Result<Self, String> {
        if width <= 0 || height <= 0 || pixels.len() != width as usize * height as usize * 4 {
            return Err("背景画像の画素の大きさが合わない".into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // 負の高さはトップダウン DIB (上の行から順に並ぶ)
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: info は有効な構造体で、bits はこの呼び出しの間だけ有効な出力先
        let dib = unsafe {
            CreateDIBSection(
                None,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                None,
                0,
            )
        }
        .map_err(win_err("CreateDIBSection"))?;
        if bits.is_null() {
            // SAFETY: dib は直前に生成した有効なオブジェクト
            let _ = unsafe { DeleteObject(dib.into()) };
            return Err("CreateDIBSection が画素の置き場を返さない".into());
        }
        // SAFETY: bits は幅 × 高さ × 4 バイトの領域(DIB サイズ)で、pixels も同サイズ。両者は重ならない
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len()) };
        // SAFETY: 引数なしで、画面と互換のメモリ DC を作る
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            // SAFETY: dib は直前に生成した有効なオブジェクト
            let _ = unsafe { DeleteObject(dib.into()) };
            return Err("CreateCompatibleDC に失敗".into());
        }
        // SAFETY: dc と dib は直前に生成した有効なオブジェクト
        let old = unsafe { SelectObject(dc, dib.into()) };
        Ok(Self {
            dc,
            bitmap: dib,
            old,
        })
    }

    /// `bitmap` にネイティブビットマップが無ければ、ピクセルデータから生成して保持させ、元のピクセル配列を解放する(メモリは画像 1 枚分に抑える)。
    /// ピクセルデータもキャッシュも無い場合はエラー(キャッシュ保持中はピクセルを解放しないため、通常は発生しない)
    fn ensure(bitmap: &BgBitmap) -> std::result::Result<(), String> {
        if bitmap.has_native() {
            return Ok(());
        }
        let (w, h) = (bitmap.period_width() as i32, bitmap.period_height() as i32);
        let dib = bitmap
            .with_pixels(|pixels| Self::new(w, h, pixels))
            .ok_or_else(|| "背景画像の画素も写しも無い".to_string())??;
        bitmap.set_native(Box::new(dib));
        bitmap.release_pixels();
        Ok(())
    }
}

impl Drop for ImageDib {
    fn drop(&mut self) {
        // SAFETY: new で生成した DC とビットマップを、元のオブジェクトを選択し直してから解放する
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// BitmapRenderTarget へグリフ列を描く(色は COLORREF で指定)
struct BitmapSink<'a> {
    target: &'a IDWriteBitmapRenderTarget,
    params: &'a IDWriteRenderingParams,
    color: COLORREF,
    /// カラー絵文字用コンテキスト。None の場合は単色描画
    colors: Option<&'a ColorCtx>,
}

impl BitmapSink<'_> {
    fn draw_plain(
        &self,
        origin_x: f32,
        baseline_y: f32,
        run: &DWRITE_GLYPH_RUN,
        mode: DWRITE_MEASURING_MODE,
        color: COLORREF,
    ) -> windows::core::Result<()> {
        // SAFETY: run は DirectWrite が渡した有効なグリフ列
        unsafe {
            self.target
                .DrawGlyphRun(origin_x, baseline_y, mode, run, self.params, color, None)
        }
    }
}

impl GlyphSink for BitmapSink<'_> {
    fn draw_glyph_run(
        &self,
        origin_x: f32,
        baseline_y: f32,
        run: &DWRITE_GLYPH_RUN,
        mode: DWRITE_MEASURING_MODE,
        monochrome: bool,
        color: Option<u32>,
    ) -> windows::core::Result<()> {
        // 範囲に色の指定があれば、それが本文の文字の色
        let text_color = color.map_or(self.color, COLORREF);
        // 色の層があれば、層ごとにその色で描く。層の色が前景色のときは、本文の文字色。
        // 白黒の指定(U+FE0E)のときは、色の層を使わない
        if let Some(colors) = self.colors.filter(|_| !monochrome) {
            let drawn = colors.draw_layers(
                origin_x,
                baseline_y,
                run,
                mode,
                &mut |layer, x, y, color: LayerColor| {
                    let c = color.map_or(text_color, |(r, g, b)| {
                        COLORREF(
                            u32::from(to_byte(r))
                                | (u32::from(to_byte(g)) << 8)
                                | (u32::from(to_byte(b)) << 16),
                        )
                    });
                    self.draw_plain(x, y, layer, mode, c)
                },
            )?;
            if drawn {
                return Ok(());
            }
        }
        self.draw_plain(origin_x, baseline_y, run, mode, text_color)
    }
}

pub struct C2Renderer {
    hwnd: HWND,
    target: IDWriteBitmapRenderTarget,
    params: IDWriteRenderingParams,
    /// ClearType を使わないグレースケールの描画パラメータ(ツールバーのアイコン用)
    gray_params: IDWriteRenderingParams,
    /// ツールバーのアイコンフォント。None の場合はアイコンを描画しない
    icons: Option<IconFont>,
    /// ウィンドウの上端の帯(ツールバー)の高さ。無ければ 0
    top_band: i32,
    /// 本文の行間(物理ピクセル。本文の帯の高さに加算する)
    line_extra: i32,
    /// タブバーの文字(OS の UI フォント)と拡張子アイコン
    ui: UiGdi,
    /// パネルの文字(OS の UI フォントのまま。タブバーのフォント設定では変更しない。アイコンは保持しない)
    panel_ui: UiGdi,
    /// キーワードヘルプ説明欄の文字(フォント名・サイズの設定に従う)と、その太字
    help_ui: UiGdi,
    help_bold_ui: UiGdi,
    drawer: LineDrawer,
    font: FontSet,
    /// 小さい字(ルーラーの数字)
    small: FontSet,
    /// カラー絵文字用コンテキスト
    colors: Option<ColorCtx>,
    source: FontSource,
    size_pt: f32,
    scale: f64,
    /// ウィンドウの大きさ
    window_size: PhysicalSize,
    /// ビットマップの幅と高さ(高さは行の高さ)
    bitmap_size: (u32, u32),
    /// begin_frame で設定した再描画範囲
    dirty: Rect,
}

/// 1本の帯のビットマップ高さ。行の高さ(+ 行の間隔 `line_extra`)と、上端の帯(ツールバー)の高さを比べて大きいほう
fn bitmap_height(metrics: &FontMetrics, top_band: i32, line_extra: i32) -> u32 {
    (metrics.line_height as u32 + line_extra.max(0) as u32)
        .max(top_band.max(0) as u32)
        .max(1)
}

/// 本文の帯の高さ(行の高さ + 行の間隔 `line_extra`。画面の行の送りと同じ)
fn body_band_height(metrics: &FontMetrics, line_extra: i32) -> i32 {
    (metrics.line_height as i32 + line_extra.max(0)).max(1)
}

fn full_rect(size: PhysicalSize) -> Rect {
    Rect::new(0, 0, size.width as i32, size.height as i32)
}

pub fn create(
    window: NativeWindow,
    size: PhysicalSize,
    scale: f64,
    spec: &FontSpec,
) -> Result<C2Renderer> {
    create_inner(window, size, scale, spec).map_err(PlatformError)
}

fn create_inner(
    window: NativeWindow,
    size: PhysicalSize,
    scale: f64,
    spec: &FontSpec,
) -> std::result::Result<C2Renderer, String> {
    let hwnd = HWND(window.0 as *mut std::ffi::c_void);
    let factory = crate::create_factory()?;
    let source = FontSource::find(&factory, &spec.families)?;
    let font = source.build(spec.size_pt, scale)?;
    let small = source.build(spec.size_pt * SMALL_FONT_RATIO, scale)?;
    // SAFETY: factory は直前に生成した有効な DirectWrite ファクトリ。引数なしの呼び出し
    let interop = unsafe { factory.GetGdiInterop() }.map_err(win_err("GetGdiInterop"))?;
    let bitmap_size = (size.width.max(1), bitmap_height(&font.metrics, 0, 0));
    let dc = WindowDc::new(hwnd)?;
    // 1行分(ウィンドウ幅 × 行の高さ)のビットマップだけを作り、使い回す
    // SAFETY: dc.hdc は、WindowDc が持つ有効な DC(この関数の終わりまで生きる)。大きさは 1 以上
    let target =
        unsafe { interop.CreateBitmapRenderTarget(Some(dc.hdc), bitmap_size.0, bitmap_size.1) }
            .map_err(win_err("CreateBitmapRenderTarget"))?;
    // SAFETY: target は直前に生成した有効なレンダーターゲット
    unsafe { target.SetPixelsPerDip(PIXELS_PER_DIP) }.map_err(win_err("SetPixelsPerDip"))?;
    // 既定の描画パラメータ(ClearType などはシステムの設定に従う)
    // SAFETY: factory は有効なファクトリ。引数なしの呼び出し
    let params =
        unsafe { factory.CreateRenderingParams() }.map_err(win_err("CreateRenderingParams"))?;
    // アイコンはにじまないグレースケールで描画する(ガンマ・コントラストは既定のまま、ClearType の強さのみ 0)
    // SAFETY: factory と params は有効なオブジェクトで、渡すのは値だけ
    let gray_params = unsafe {
        factory.CreateCustomRenderingParams(
            params.GetGamma(),
            params.GetEnhancedContrast(),
            GRAYSCALE_LEVEL,
            DWRITE_PIXEL_GEOMETRY_FLAT,
            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
        )
    }
    .map_err(win_err("CreateCustomRenderingParams"))?;
    Ok(C2Renderer {
        hwnd,
        target,
        params,
        gray_params,
        icons: IconFont::load(&factory),
        top_band: 0,
        line_extra: 0,
        ui: UiGdi::new(scale),
        panel_ui: UiGdi::new(scale),
        help_ui: UiGdi::new(scale),
        help_bold_ui: UiGdi::new_bold(scale),
        drawer: LineDrawer::new(&factory),
        font,
        small,
        colors: ColorCtx::new(&factory),
        source,
        size_pt: spec.size_pt,
        scale,
        window_size: size,
        bitmap_size,
        dirty: full_rect(size),
    })
}

fn fill_rect(hdc: HDC, brush: HBRUSH, rect: (i32, i32, i32, i32), color: Color) {
    let rect = RECT {
        left: rect.0,
        top: rect.1,
        right: rect.2,
        bottom: rect.3,
    };
    // SAFETY: DC_BRUSH は色を SetDCBrushColor で指定するストックのブラシ(削除不要)
    unsafe {
        SetDCBrushColor(hdc, COLORREF(color.to_bgr()));
        FillRect(hdc, &raw const rect, brush);
    }
}

/// 1 本の帯(ウィンドウ座標 y = `top` から始まる、行の高さぶん)を描画するヘルパー
struct Band {
    mem_dc: HDC,
    brush: HBRUSH,
    top: i32,
    height: i32,
}

impl Band {
    /// ウィンドウの座標の矩形 (left, top, right, bottom) を、クリップと帯で切って塗る
    fn fill(&self, clip: Option<Rect>, (l, t, r, b): (i32, i32, i32, i32), color: Color) {
        let (mut l, mut t, mut r, mut b) = (l, t, r, b);
        if let Some(c) = clip {
            (l, t, r, b) = (l.max(c.x), t.max(c.y), r.min(c.right()), b.min(c.bottom()));
        }
        // 帯の座標にする
        let (t, b) = ((t - self.top).max(0), (b - self.top).min(self.height));
        if r > l && b > t {
            fill_rect(self.mem_dc, self.brush, (l, t, r, b), color);
        }
    }

    fn fill_f(&self, clip: Option<Rect>, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.fill(
            clip,
            (
                x.round() as i32,
                y.round() as i32,
                (x + w).round() as i32,
                (y + h).round() as i32,
            ),
            color,
        );
    }

    /// 枠線(太さ 1px)
    fn outline(&self, clip: Option<Rect>, (l, t, r, b): (i32, i32, i32, i32), color: Color) {
        let k = MARK_THICKNESS;
        self.fill(clip, (l, t, r, t + k), color);
        self.fill(clip, (l, b - k, r, b), color);
        self.fill(clip, (l, t, l + k, b), color);
        self.fill(clip, (r - k, t, r, b), color);
    }

    /// ウィンドウ座標の 1 画素 (x, y) を、現在の画素色と `color` を `coverage` でアルファブレンドして塗る
    fn blend(&self, clip: Option<Rect>, x: i32, y: i32, color: Color, coverage: f32) {
        if coverage <= 0.0 {
            return;
        }
        if coverage >= 1.0 {
            self.fill(clip, (x, y, x + 1, y + 1), color);
            return;
        }
        if let Some(c) = clip
            && (x < c.x || x >= c.right() || y < c.y || y >= c.bottom())
        {
            return;
        }
        let by = y - self.top;
        if x < 0 || by < 0 || by >= self.height {
            return;
        }
        // SAFETY: mem_dc は有効なメモリ DC。範囲の外の座標は GetPixel が失敗として返す
        unsafe {
            let bg = GetPixel(self.mem_dc, x, by).0;
            if bg == PIXEL_INVALID {
                return;
            }
            let mix = |back: u32, front: u8| -> u32 {
                (back as f32 * (1.0 - coverage) + f32::from(front) * coverage).round() as u32
            };
            let (r, g, b) = (
                mix(bg & 0xFF, color.r),
                mix((bg >> 8) & 0xFF, color.g),
                mix((bg >> 16) & 0xFF, color.b),
            );
            let _ = SetPixelV(self.mem_dc, x, by, COLORREF(r | (g << 8) | (b << 16)));
        }
    }

    /// 角の丸い矩形の塗りつぶし。内側は矩形で塗り、角の画素だけ覆う割合で背景と混ぜる
    fn round_rect(
        &self,
        clip: Option<Rect>,
        (x, y, w, h): (f32, f32, f32, f32),
        radius: f32,
        color: Color,
    ) {
        let (x0, y0) = (x.round() as i32, y.round() as i32);
        let (w, h) = ((x + w).round() as i32 - x0, (y + h).round() as i32 - y0);
        if w <= 0 || h <= 0 {
            return;
        }
        let r = radius.max(0.0).min(w as f32 / 2.0).min(h as f32 / 2.0);
        let reach = r.ceil() as i32;
        // 角の行を除いた、幅いっぱいの部分
        self.fill(clip, (x0, y0 + reach, x0 + w, y0 + h - reach), color);
        // 角の画素のうち、描画対象の帯とクリップに掛かる行・列のみカバレッジを算出する(範囲外は `blend` が捨てるため)
        let (mut lo, mut hi) = (self.top, self.top + self.height);
        let (mut left, mut right) = (i32::MIN, i32::MAX);
        if let Some(c) = clip {
            (lo, hi) = (lo.max(c.y), hi.min(c.bottom()));
            (left, right) = (c.x, c.right());
        }
        for dy in 0..reach.min(h) {
            let rows = [dy, h - 1 - dy];
            for (i, &py) in rows.iter().enumerate() {
                if i == 1 && py == rows[0] {
                    continue;
                }
                if y0 + py < lo || y0 + py >= hi {
                    continue;
                }
                // 角の間は全部覆う
                self.fill(
                    clip,
                    (x0 + reach, y0 + py, x0 + w - reach, y0 + py + 1),
                    color,
                );
                for dx in 0..reach.min(w) {
                    let cols = [dx, w - 1 - dx];
                    for (j, &px) in cols.iter().enumerate() {
                        if j == 1 && px == cols[0] {
                            continue;
                        }
                        if x0 + px < left || x0 + px >= right {
                            continue;
                        }
                        let coverage = round_rect_coverage(w, h, r, px, py);
                        self.blend(clip, x0 + px, y0 + py, color, coverage);
                    }
                }
            }
        }
    }

    fn caret(&self, clip: Option<Rect>, c: &Caret) {
        let (l, t) = (c.x.round() as i32, c.y.round() as i32);
        let (r, b) = ((c.x + c.w).round() as i32, (c.y + c.h).round() as i32);
        match c.shape {
            CaretShape::Bar => self.fill(clip, (l, t, r.max(l + 1), b), c.color),
            CaretShape::Box => self.outline(clip, (l, t, r.max(l + 1), b), c.color),
        }
    }

    /// 空白・タブ・改行の記号。1 桁の幅 `cw`、行の高さ `lh`。形状は `grid::mark_rects` に従う
    fn mark(
        &self,
        clip: Option<Rect>,
        kind: GlyphKind,
        (x, y, cols): (f32, f32, u32),
        (cw, lh): (f32, f32),
        color: Color,
    ) {
        for r in grid::mark_rects(kind, x, y, cols, cw, lh) {
            self.fill(clip, r, color);
        }
    }
}

impl C2Renderer {
    /// 種類 `font` に対応する UI フォント
    fn ui_gdi(&self, font: UiFont) -> &UiGdi {
        match font {
            UiFont::Tabs => &self.ui,
            UiFont::Panel => &self.panel_ui,
            UiFont::Help => &self.help_ui,
            UiFont::HelpBold => &self.help_bold_ui,
        }
    }

    /// 表示スケール変更に伴い、UI フォント(タブバー・パネル・ヘルプ用)を再構築する
    fn rebuild_ui_fonts(&mut self, scale: f64) {
        self.ui.rebuild(scale);
        self.panel_ui.rebuild(scale);
        self.help_ui.rebuild(scale);
        self.help_bold_ui.rebuild(scale);
    }

    /// 本文と小さい字(ルーラーの数字)のフォントを、指定の大きさ(pt)とスケールで作る
    fn build_fonts(&self, size_pt: f32, scale: f64) -> Result<(FontSet, FontSet)> {
        let font = self.source.build(size_pt, scale).map_err(PlatformError)?;
        let small = self
            .source
            .build(size_pt * SMALL_FONT_RATIO, scale)
            .map_err(PlatformError)?;
        Ok((font, small))
    }

    /// ビットマップの大きさを `size` に合わせる(すでに同じなら何もしない)
    fn fit_bitmap(&mut self, size: (u32, u32)) -> std::result::Result<(), String> {
        if self.bitmap_size != size {
            // SAFETY: target は有効なレンダーターゲットで、&mut self により描画中ではない
            unsafe { self.target.Resize(size.0, size.1) }.map_err(win_err("Resize"))?;
            self.bitmap_size = size;
        }
        Ok(())
    }

    /// 帯 `band` に、リストの命令のうち重なるものを描く
    fn draw_band(
        &self,
        list: &DrawList,
        prepared: &[Option<PreparedLine>],
        band: &Band,
        first_error: &mut Option<String>,
    ) {
        let FontMetrics {
            cell_width,
            line_height,
            baseline,
        } = self.font.metrics;
        // 文字の間隔(`CellSpacing`)。命令の列を先頭から読む間だけ有効
        let mut spacing = 0.0f32;
        let band_top = band.top as f32;
        let band_bottom = band_top + band.height as f32;
        let mut clips: Vec<Rect> = Vec::new();
        for (index, item) in list.items.iter().enumerate() {
            let clip = clips.last().copied();
            match item {
                DrawItem::Image(layer) => {
                    // 描いてよい範囲: 命令の範囲と今のクリップ、帯の重なり
                    let whole = Rect::new(0, band.top, i32::MAX / 2, band.height);
                    let area = layer
                        .clip
                        .intersect(&whole)
                        .and_then(|a| clip.map_or(Some(a), |c| a.intersect(&c)));
                    let Some(area) = area else {
                        continue;
                    };
                    let bm = &layer.bitmap;
                    // 繰り返す軸は周期サイズで、繰り返さない軸は元サイズ分だけ転送する
                    let tiles = image_tiles(
                        area,
                        (layer.x, layer.y),
                        (bm.period_width() as i32, bm.period_height() as i32),
                        (bm.width() as i32, bm.height() as i32),
                        (layer.repeat_x, layer.repeat_y),
                    );
                    bm.with_native(|native| {
                        let Some(img) = native.downcast_ref::<ImageDib>() else {
                            return;
                        };
                        for t in tiles {
                            // SAFETY: どちらの DC も有効で、転送範囲は帯と画像の内側
                            if let Err(e) = unsafe {
                                BitBlt(
                                    band.mem_dc,
                                    t.x,
                                    t.y - band.top,
                                    t.src.w,
                                    t.src.h,
                                    Some(img.dc),
                                    t.src.x,
                                    t.src.y,
                                    SRCCOPY,
                                )
                            } {
                                first_error.get_or_insert(format!("BitBlt(背景画像): {e}"));
                            }
                        }
                    });
                }
                DrawItem::FillRect { x, y, w, h, color } => {
                    band.fill_f(clip, *x, *y, *w, *h, *color);
                }
                DrawItem::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width,
                    color,
                } => {
                    band.fill(clip, grid::line_rect(*x1, *y1, *x2, *y2, *width), *color);
                }
                DrawItem::TextRun {
                    x, y, cells, color, ..
                } => {
                    let Some(line) = prepared[index].as_ref() else {
                        continue;
                    };
                    // 行の高さからはみ出すグリフは、隣の帯にも描く
                    if *y - line.above >= band_bottom || *y + line_height + line.below <= band_top {
                        continue;
                    }
                    // クリップとの交差で判定する(部分的なクリップは未対応)
                    let end_cols = cells.last().map_or(0, |c| c.col + c.cols);
                    let run_rect = Rect::new(
                        x.floor() as i32,
                        y.floor() as i32,
                        (end_cols as f32 * (cell_width + spacing)).ceil() as i32,
                        line_height as i32,
                    );
                    if clip.is_some_and(|c| c.intersect(&run_rect).is_none()) {
                        continue;
                    }
                    let sink = BitmapSink {
                        target: &self.target,
                        params: &self.params,
                        color: COLORREF(color.to_bgr()),
                        colors: self.colors.as_ref(),
                    };
                    let place = LinePlace {
                        x: *x,
                        y: y - band_top,
                        baseline,
                        cell_width: cell_width + spacing,
                    };
                    if let Err(e) = self.drawer.draw(line, &sink, &place, cells) {
                        first_error.get_or_insert(e);
                    }
                }
                DrawItem::SmallText { x, y, text, color } => {
                    let Some(line) = prepared[index].as_ref() else {
                        continue;
                    };
                    let small = self.small.metrics;
                    if *y - line.above >= band_bottom
                        || *y + small.line_height + line.below <= band_top
                    {
                        continue;
                    }
                    let sink = BitmapSink {
                        target: &self.target,
                        params: &self.params,
                        color: COLORREF(color.to_bgr()),
                        colors: None,
                    };
                    let place = LinePlace {
                        x: *x,
                        y: y - band_top,
                        baseline: small.baseline,
                        cell_width: small.cell_width,
                    };
                    if let Err(e) = self
                        .drawer
                        .draw(line, &sink, &place, &grid::ascii_cells(text))
                    {
                        first_error.get_or_insert(e);
                    }
                }
                DrawItem::Glyph {
                    kind,
                    x,
                    y,
                    cols,
                    color,
                } => {
                    band.mark(
                        clip,
                        *kind,
                        (*x, *y, *cols),
                        (cell_width + spacing, line_height),
                        *color,
                    );
                }
                DrawItem::RoundRect {
                    x,
                    y,
                    w,
                    h,
                    radius,
                    color,
                } => band.round_rect(clip, (*x, *y, *w, *h), *radius, *color),
                DrawItem::Icon {
                    ch,
                    x,
                    y,
                    size,
                    color,
                } => {
                    let Some(icons) = self.icons.as_ref() else {
                        continue;
                    };
                    if *y >= band_bottom || *y + *size <= band_top {
                        continue;
                    }
                    let side = size.ceil() as i32;
                    let boxed = Rect::new(x.floor() as i32, y.floor() as i32, side, side);
                    if clip.is_some_and(|c| c.intersect(&boxed).is_none()) {
                        continue;
                    }
                    // 枠の中央に配置(帯のローカル座標へ変換)。フォントにグリフが無ければ描画しない
                    let Some(placed) = icons.place(*ch, *x, *y - band_top, *size) else {
                        continue;
                    };
                    // SAFETY: run は place が生成した有効なグリフ列(placed の生存中のみ有効)
                    let drawn = unsafe {
                        self.target.DrawGlyphRun(
                            placed.origin_x,
                            placed.baseline_y,
                            DWRITE_MEASURING_MODE_NATURAL,
                            &raw const placed.run,
                            &self.gray_params,
                            COLORREF(color.to_bgr()),
                            None,
                        )
                    };
                    if let Err(e) = drawn {
                        first_error.get_or_insert(format!("DrawGlyphRun(絵): {e}"));
                    }
                }
                DrawItem::IconImage {
                    image,
                    x,
                    y,
                    opacity,
                } => {
                    let (w, h) = (image.width as i32, image.height as i32);
                    if *y >= band_bottom || *y + h as f32 <= band_top {
                        continue;
                    }
                    let boxed = Rect::new(x.floor() as i32, y.floor() as i32, w, h);
                    if clip.is_some_and(|c| c.intersect(&boxed).is_none()) {
                        continue;
                    }
                    crate::menuicon::draw_image(
                        band.mem_dc,
                        image,
                        x.round() as i32,
                        y.round() as i32 - band.top,
                        *opacity,
                    );
                }
                DrawItem::UiText {
                    font,
                    x,
                    y,
                    h,
                    text,
                    color,
                } => {
                    let ui = self.ui_gdi(*font);
                    if !ui.has_font() || *y >= band_bottom || *y + *h <= band_top {
                        continue;
                    }
                    // 描いてよい範囲: 帯の中で、クリップがあればその中(帯の座標にする)
                    let whole = Rect::new(0, band.top, i32::MAX / 2, band.height);
                    let Some(area) = clip.map_or(Some(whole), |c| c.intersect(&whole)) else {
                        continue;
                    };
                    let area = RECT {
                        left: area.x,
                        top: area.y - band.top,
                        right: area.right(),
                        bottom: area.bottom() - band.top,
                    };
                    ui.draw_text(
                        band.mem_dc,
                        (
                            x.round() as i32,
                            y.round() as i32 - band.top,
                            h.round() as i32,
                        ),
                        text,
                        *color,
                        area,
                    );
                }
                DrawItem::FileIcon { ext, x, y, size } => {
                    if *y >= band_bottom || *y + *size <= band_top {
                        continue;
                    }
                    let side = size.round() as i32;
                    let boxed = Rect::new(x.floor() as i32, y.floor() as i32, side, side);
                    if clip.is_some_and(|c| c.intersect(&boxed).is_none()) {
                        continue;
                    }
                    self.ui.draw_file_icon(
                        band.mem_dc,
                        ext,
                        (x.round() as i32, y.round() as i32 - band.top),
                        side,
                    );
                }
                DrawItem::Caret(c) => band.caret(clip, c),
                DrawItem::CellSpacing(extra) => spacing = *extra,
                DrawItem::PushClip(r) => {
                    // 入れ子のときは重なりだけにする。重ならなければ空の矩形にして何も描かない
                    let next = clips
                        .last()
                        .map_or(Some(*r), |c| c.intersect(r))
                        .unwrap_or(Rect::new(0, 0, 0, 0));
                    clips.push(next);
                }
                DrawItem::PopClip => {
                    clips.pop();
                }
            }
        }
    }
}

impl Renderer for C2Renderer {
    fn begin_frame(&mut self, dirty: Rect) {
        self.dirty = full_rect(self.window_size)
            .intersect(&dirty)
            .unwrap_or(Rect::new(0, 0, 0, 0));
    }

    fn execute(&mut self, list: &DrawList) -> Result<()> {
        let dirty = self.dirty;
        if dirty.w <= 0 || dirty.h <= 0 {
            return Ok(());
        }
        // 帯の幅はウィンドウ幅。resize が失敗していた場合もここでサイズを再調整する
        self.fit_bitmap((
            self.window_size.width.max(1),
            bitmap_height(&self.font.metrics, self.top_band, self.line_extra),
        ))
        .map_err(PlatformError)?;

        // 項目ごとのエラーは最初の1件を覚え、残りは描き続ける
        let mut first_error: Option<String> = None;
        // 先にすべての行をレイアウトして、行の外へはみ出す量を調べる
        let prepared: Vec<Option<PreparedLine>> = list
            .items
            .iter()
            .map(|item| match item {
                DrawItem::TextRun {
                    text, cells, spans, ..
                } => match self.drawer.prepare_styled(&self.font, text, cells, spans) {
                    Ok(line) => line,
                    Err(e) => {
                        first_error.get_or_insert(e);
                        None
                    }
                },
                DrawItem::SmallText { text, .. } => {
                    match self
                        .drawer
                        .prepare(&self.small, text, &grid::ascii_cells(text))
                    {
                        Ok(line) => line,
                        Err(e) => {
                            first_error.get_or_insert(e);
                            None
                        }
                    }
                }
                _ => None,
            })
            .collect();

        let window_dc = WindowDc::new(self.hwnd).map_err(PlatformError)?;
        // 背景画像命令があれば、キャッシュ(DIB)を未作成時に生成する(生成後に元のピクセル配列は解放される)
        for item in &list.items {
            if let DrawItem::Image(layer) = item
                && let Err(e) = ImageDib::ensure(&layer.bitmap)
            {
                first_error.get_or_insert(e);
            }
        }
        // SAFETY: GetMemoryDC はビットマップが生きている間有効。DC_BRUSH はストックオブジェクト
        let (mem_dc, brush) = unsafe {
            (
                self.target.GetMemoryDC(),
                HBRUSH(GetStockObject(DC_BRUSH).0),
            )
        };
        let width = self.bitmap_size.0 as i32;
        let blit_x = dirty.x.min(width);
        let blit_w = (dirty.right().min(width) - blit_x).max(0);
        // 帯を 1 本描いて、dirty に入る部分だけをウィンドウへ転送する
        let mut paint_band = |top: i32, height: i32| {
            fill_rect(mem_dc, brush, (0, 0, width, height), list.background);
            let band = Band {
                mem_dc,
                brush,
                top,
                height,
            };
            self.draw_band(list, &prepared, &band, &mut first_error);
            let (y0, y1) = (top.max(dirty.y), (top + height).min(dirty.bottom()));
            if y1 <= y0 {
                return;
            }
            // SAFETY: どちらの DC も有効で、転送範囲はビットマップの内側
            if let Err(e) = unsafe {
                BitBlt(
                    window_dc.hdc,
                    blit_x,
                    y0,
                    blit_w,
                    y1 - y0,
                    Some(mem_dc),
                    blit_x,
                    y0 - top,
                    SRCCOPY,
                )
            } {
                first_error.get_or_insert(format!("BitBlt: {e}"));
            }
        };

        // 上端の帯(ツールバー)は 1 本で描く
        let top_h = self.top_band.max(0);
        if top_h > 0 && dirty.y < top_h {
            paint_band(0, top_h);
        }
        // 本文の帯は、上端の帯の下から行の高さごとに区切る(行と帯の境目をそろえる)
        let band_h = body_band_height(&self.font.metrics, self.line_extra);
        let start = dirty.y.max(top_h);
        let mut top = top_h + (start - top_h) / band_h * band_h;
        while top < dirty.bottom() {
            paint_band(top, band_h);
            top += band_h;
        }
        first_error.map_or(Ok(()), |e| Err(PlatformError(e)))
    }

    fn end_frame(&mut self) {
        // GDI は描画をまとめて処理するので、画面への反映までを待つ
        // SAFETY: 引数なし
        unsafe {
            let _ = GdiFlush();
        }
    }

    fn resize(&mut self, size: PhysicalSize, scale: f64) -> Result<()> {
        // 再構築に失敗したときは、前のフォントのまま継続する
        let fonts = if scale == self.scale {
            None
        } else {
            Some(self.build_fonts(self.size_pt, scale)?)
        };
        let height = fonts.as_ref().map_or(self.bitmap_size.1, |(f, _)| {
            bitmap_height(&f.metrics, self.top_band, self.line_extra)
        });
        self.fit_bitmap((size.width.max(1), height))
            .map_err(PlatformError)?;
        if let Some((font, small)) = fonts {
            self.font = font;
            self.small = small;
            self.scale = scale;
            self.rebuild_ui_fonts(scale);
        }
        self.window_size = size;
        Ok(())
    }

    fn set_font_size(&mut self, size_pt: f32, scale: f64) -> Result<()> {
        // 再構築に失敗したときは、前のフォントサイズのまま継続する
        let (font, small) = self.build_fonts(size_pt, scale)?;
        let height = bitmap_height(&font.metrics, self.top_band, self.line_extra);
        self.fit_bitmap((self.window_size.width.max(1), height))
            .map_err(PlatformError)?;
        self.font = font;
        self.small = small;
        self.size_pt = size_pt;
        if self.scale != scale {
            self.rebuild_ui_fonts(scale);
        }
        self.scale = scale;
        Ok(())
    }

    fn set_font(&mut self, font: &FontSpec, scale: f64) -> Result<()> {
        // 再構築に失敗したときは、前のフォントのまま継続する(すべて作成できてから差し替える)
        let factory = crate::create_factory().map_err(PlatformError)?;
        let source = FontSource::find(&factory, &font.families).map_err(PlatformError)?;
        let main = source.build(font.size_pt, scale).map_err(PlatformError)?;
        let small = source
            .build(font.size_pt * SMALL_FONT_RATIO, scale)
            .map_err(PlatformError)?;
        let height = bitmap_height(&main.metrics, self.top_band, self.line_extra);
        self.fit_bitmap((self.window_size.width.max(1), height))
            .map_err(PlatformError)?;
        self.font = main;
        self.small = small;
        self.source = source;
        self.size_pt = font.size_pt;
        if self.scale != scale {
            self.rebuild_ui_fonts(scale);
        }
        self.scale = scale;
        Ok(())
    }

    fn set_top_band_height(&mut self, height: i32) -> Result<()> {
        let height = height.max(0);
        self.fit_bitmap((
            self.window_size.width.max(1),
            bitmap_height(&self.font.metrics, height, self.line_extra),
        ))
        .map_err(PlatformError)?;
        self.top_band = height;
        Ok(())
    }

    fn set_line_spacing(&mut self, px: i32) -> Result<()> {
        let px = px.max(0);
        self.fit_bitmap((
            self.window_size.width.max(1),
            bitmap_height(&self.font.metrics, self.top_band, px),
        ))
        .map_err(PlatformError)?;
        self.line_extra = px;
        Ok(())
    }

    fn ui_text_width(&self, font: UiFont, text: &str) -> Option<f32> {
        // SAFETY: GetMemoryDC はビットマップが生きている間有効
        let hdc = unsafe { self.target.GetMemoryDC() };
        self.ui_gdi(font).text_width(hdc, text)
    }

    fn set_ui_font(&mut self, face: &str, size_pt: f32) {
        self.ui.set_face(face, size_pt);
    }

    fn set_help_font(&mut self, face: &str, size_pt: f32) {
        self.help_ui.set_face(face, size_pt);
        self.help_bold_ui.set_face(face, size_pt);
    }

    fn discard_caches(&mut self) {
        self.drawer.clear_effect_cache();
        self.ui.discard_icons();
    }

    fn ui_font_height(&self, font: UiFont) -> Option<i32> {
        // SAFETY: GetMemoryDC はビットマップが生きている間有効
        let hdc = unsafe { self.target.GetMemoryDC() };
        self.ui_gdi(font).font_height(hdc)
    }

    fn scroll(&mut self, area: Rect, dx: i32, dy: i32) -> bool {
        let rect = RECT {
            left: area.x,
            top: area.y,
            right: area.right(),
            bottom: area.bottom(),
        };
        // 再描画の要求は出さない(新しく見えた部分は呼び出し側が描く)
        // SAFETY: rect はこの呼び出しの間だけ有効。hwnd は自分のウィンドウ
        let result = unsafe {
            ScrollWindowEx(
                self.hwnd,
                dx,
                dy,
                Some(&raw const rect),
                Some(&raw const rect),
                None,
                None,
                SCROLL_WINDOW_FLAGS(0),
            )
        };
        result != 0
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/c2/tests.rs"]
mod tests;
