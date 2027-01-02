//! 描画層・測定のトレイトと、共通の小さな型

use std::fmt;

use crate::drawlist::{DrawList, UiFont};

/// OS の機能が返したエラー(原因を日本語の文字列で持つ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformError(pub String);

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlatformError {}

impl From<String> for PlatformError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

pub type Result<T> = std::result::Result<T, PlatformError>;

/// OS のウィンドウを指す値(Windows では HWND)。生成は app が行い、中身を解釈するのは platform-* だけ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeWindow(pub isize);

/// OS のメニューバーを指す値(Windows では HMENU)。`MenuHost::build` が作り、ウィンドウを作るときに渡す。
/// 中身を解釈するのは platform-* だけ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeMenu(pub isize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalSize {
    pub width: u32,
    pub height: u32,
}

/// 物理ピクセルの矩形(左上と大きさ)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    /// 点 (x, y) が矩形の中か(左上の辺は含み、右下の辺は含まない)
    pub const fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// 2つの矩形の重なり。重ならなければ None
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let (l, t) = (self.x.max(other.x), self.y.max(other.y));
        let (r, b) = (
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        (r > l && b > t).then(|| Rect::new(l, t, r - l, b - t))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Windows の COLORREF と同じ並び(0x00BBGGRR)
    pub const fn to_bgr(self) -> u32 {
        self.r as u32 | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }
}

/// フォントの指定。候補を先頭から試し、最初に存在したものを使う
#[derive(Clone, Debug, PartialEq)]
pub struct FontSpec {
    pub families: Vec<String>,
    pub size_pt: f32,
}

/// フォントの基本メトリクス(物理ピクセル。1桁の幅は整数にそろえてある)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    /// 半角1桁の幅
    pub cell_width: f32,
    pub line_height: f32,
    /// 行の上端からベースラインまで
    pub baseline: f32,
}

/// 描画層。座標はすべて物理ピクセル
pub trait Renderer {
    /// 描き直す範囲を決めて、1フレームの描画を始める。範囲の外は変えない
    fn begin_frame(&mut self, dirty: Rect);
    /// 描画命令リストを実行する。リストの命令は `dirty` の範囲だけ画面に反映される
    fn execute(&mut self, list: &DrawList) -> Result<()>;
    /// 画面への反映を終える
    fn end_frame(&mut self);
    /// ウィンドウサイズまたは DPI スケール変更を通知する。フォントも再作成する。
    /// 失敗時は前の状態を維持して継続する
    fn resize(&mut self, size: PhysicalSize, scale: f64) -> Result<()>;
    /// 表示中の内容をずらす(スクロール)。ずらせない描画層は false を返し、
    /// 呼び出し側が全体を描き直す
    fn scroll(&mut self, area: Rect, dx: i32, dy: i32) -> bool;
    /// フォントの大きさ(pt)を変える(Ctrl+ホイールの拡大縮小)。メトリクスは `TextMeasurer::metrics` で
    /// 同じ大きさ・スケールを渡して得る。失敗したときは前の大きさのまま続ける
    fn set_font_size(&mut self, size_pt: f32, scale: f64) -> Result<()>;
    /// フォントの名前(候補の並び)と大きさを替える(設定・フォント設定での変更)。
    /// 1 桁の幅は整数ピクセルにそろえる。メトリクスは `TextMeasurer::metrics` で同じ指定を渡して得る。
    /// 失敗したときは前のフォントのまま続ける
    fn set_font(&mut self, font: &FontSpec, scale: f64) -> Result<()>;
    /// ウィンドウの上端にある帯(ツールバー)の高さ(物理ピクセル。無ければ 0)を伝える。
    /// 帯より下の本文は行の高さごとの帯で描くので、その区切りを帯の下端から始める(行と区切りをそろえて、
    /// 二重に描かないため)。帯の高さが行の高さより大きくても描けるよう、内部のビットマップも合わせる。
    /// 失敗したときは前の状態のまま続ける
    fn set_top_band_height(&mut self, height: i32) -> Result<()>;
    /// 本文の行間隔(物理ピクセル。行高に加算。0 以上)を設定する。本文の帯は「行高 + 間隔」ごとに区切る
    /// (画面の行送りと同一)。間隔非対応の描画層は何もしない。失敗時は前の状態を維持して継続する
    fn set_line_spacing(&mut self, px: i32) -> Result<()> {
        let _ = px;
        Ok(())
    }
    /// OS の UI フォント(`DrawItem::UiText` で使う `font`)で測定した 1 行の文字列幅(物理ピクセル)。
    /// 測定非対応の描画層は None(呼び出し側で見積もる)
    fn ui_text_width(&self, font: UiFont, text: &str) -> Option<f32> {
        let _ = (font, text);
        None
    }
    /// タブバーフォント(`UiFont::Tabs`)の名前とサイズ(ポイント)を変更する。
    /// 名前が空・サイズ 0 の項目は OS の UI フォントのまま。非対応の描画層は何もしない
    fn set_ui_font(&mut self, face: &str, size_pt: f32) {
        let _ = (face, size_pt);
    }
    /// キーワードヘルプフォント(`UiFont::Help`・`UiFont::HelpBold`)の名前とサイズ(ポイント)を変更する。
    /// 名前が空・サイズ 0 の項目はパネルフォントのまま。非対応の描画層は何もしない
    fn set_help_font(&mut self, face: &str, size_pt: f32) {
        let _ = (face, size_pt);
    }
    /// OS の UI フォント(`font`)の高さ(物理ピクセル)。測定非対応の描画層は None
    fn ui_font_height(&self, font: UiFont) -> Option<i32> {
        let _ = font;
        None
    }
    /// 描画層が保持する再生成可能なキャッシュ(描画キャッシュ・拡張子アイコン等)を破棄する。
    /// キャッシュを持たない描画層は何もしない
    fn discard_caches(&mut self) {}
}

/// フォントの測定。`metrics` と `measure` はスケールを受ける
pub trait TextMeasurer {
    /// フォントの基本メトリクス。`scale` は表示スケール(1.0 = 100%)
    fn metrics(&self, font: &FontSpec, scale: f64) -> Result<FontMetrics>;
    /// 文字列の表示幅(フォールバックのフォントを含む。フォント本来の幅で、物理ピクセル)
    fn measure(&self, font: &FontSpec, scale: f64, text: &str) -> Result<f32>;
    /// 幅があいまいな文字が、このフォントで全角の幅(2桁)で描かれるか。
    /// フォント本来の大きさで測るので、表示スケールによらない。
    /// 1桁の幅の 1.5倍以上なら true。測れなかったときは false
    fn is_ambiguous_wide(&self, font: &FontSpec, c: char) -> bool;
}
