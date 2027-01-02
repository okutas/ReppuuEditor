//! 描画命令リスト。`view` が作り、描画層が実行する

use std::sync::Arc;

use crate::image::{BgBitmap, ImageBuf};
use crate::types::{Color, Rect};

/// 書記素1つ分の桁の割り当て
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// text 内のバイト範囲
    pub start: usize,
    pub end: usize,
    /// 開始桁(TextRun の x を 0 桁目とする)
    pub col: u32,
    /// 占める桁数
    pub cols: u32,
    /// 幅が開始桁で決まる字(タブと、桁をそろえるために広げた区切りの字)
    pub is_tab: bool,
}

/// 1 行の文字のうち、色と太さを変える範囲(書記素の番号 `first..end`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSpan {
    pub first: usize,
    pub end: usize,
    pub color: Color,
    pub bold: bool,
}

/// 空白・タブ・改行などの記号
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphKind {
    Space,
    FullWidthSpace,
    Tab,
    /// 改行 CRLF: 左下へ折れた矢印(↵)
    LineEnd,
    /// 改行 LF: 下向きの矢印(↓)
    LineEndLf,
    /// 改行 CR: 左向きの矢印(←)
    LineEndCr,
    /// 折り返し: 右上から下へ下りて左へ折れる点線と、左向きの矢じり(改行の記号と見分けるため線は点線)
    WrapMark,
    /// TAB の短い矢印: 右向きの矢印(1 桁)
    TabShortArrow,
    /// TAB の長い矢印: 右向きの矢印(占める桁の全体。矢じりは最後の桁)
    TabLongArrow,
    /// コントロールコード: 1 桁の四角の枠
    ControlCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretShape {
    /// 挿入モード: 縦線
    Bar,
    /// 上書きモード: 後ろの文字1つ分の箱
    Box,
}

/// `DrawItem::UiText` を描画する OS UI フォントの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiFont {
    /// タブバー・ファンクションキーバーのフォント(OS のメッセージフォントに表示スケールを掛けたもの。タブバーのフォント設定に従う)
    Tabs,
    /// パネルのフォント(OS のメッセージフォントに表示スケールを掛けたもの。設定では変わらない)
    Panel,
    /// キーワードヘルプ説明枠のフォント(名前・サイズの設定に従う。空・0 の項目はパネルフォントのまま)
    Help,
    /// `Help` の太字
    HelpBold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: f32,
    pub y: f32,
    /// Bar のときは線の太さ、Box のときは箱の幅
    pub w: f32,
    pub h: f32,
    pub shape: CaretShape,
    pub color: Color,
}

/// 背景画像 1 レイヤー分の配置: 背景色と合成した不透明ビットマップを左上 (`x`, `y`) に置き、
/// `clip` の範囲へ転送する。`repeat_x`・`repeat_y` が有効な方向は、配置位置を基準に前後へ並べて範囲を埋める
#[derive(Clone, Debug, PartialEq)]
pub struct ImageLayer {
    pub bitmap: Arc<BgBitmap>,
    pub clip: Rect,
    pub x: i32,
    pub y: i32,
    pub repeat_x: bool,
    pub repeat_y: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawItem {
    /// 背景画像。帯の背景色を塗った直後に、保持しているビットマップから範囲に掛かる分を転送する
    /// (ペインの命令の先頭に置き、後続の命令がその上に描画する)
    Image(ImageLayer),
    FillRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: Color,
    },
    /// 1行分の文字。x は桁0 の左端、y は行の上端。
    /// text は表示する部分だけ(改行を含まない)。描画層は cells に従い、文字を桁のマス目に置く。
    /// 文字は `color` で描き、`spans` の範囲だけ、その色と太さで描く(範囲は重ならず、`first` の昇順。空なら全体が `color`)
    TextRun {
        x: f32,
        y: f32,
        text: String,
        cells: Vec<Cell>,
        color: Color,
        spans: Vec<TextSpan>,
    },
    /// 本文より小さい字の1行(ルーラーの数字)。x は左端、y は行(ルーラー)の上端。
    /// text は半角の英数字だけ。1文字を小さい字の1桁として並べる。描画層が持つ小さい字のフォントで描く
    SmallText {
        x: f32,
        y: f32,
        text: String,
        color: Color,
    },
    /// 空白・タブ・改行などの記号。x は記号を置く桁の左端、y は行の上端、cols は占める桁数
    Glyph {
        kind: GlyphKind,
        x: f32,
        y: f32,
        cols: u32,
        color: Color,
    },
    /// アイコン(ツールバーのボタン)。OS のアイコン用フォントの 1 文字 `ch` を、左上 (x, y)・一辺 `size` の枠の中央に
    /// フォントサイズ `size` で描画する(グレースケールでアンチエイリアス)。フォントやグリフが無い場合は描画しない
    Icon {
        ch: char,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
    },
    /// アイコン画像(利用者による差し替え)。左上は (x, y)。`image` は描画サイズに縮小済みの乗算済みアルファ形式で、
    /// `opacity`(%)を不透明度に乗じて描画する
    IconImage {
        image: Arc<ImageBuf>,
        x: f32,
        y: f32,
        opacity: u32,
    },
    /// 角丸矩形の塗りつぶし(ツールバーボタンの強調)。角の画素は被覆率に応じて背景色と混色する
    /// (`shape::round_rect_coverage`)。`radius` は角丸半径(物理ピクセル)
    RoundRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Color,
    },
    /// OS の UI フォントで描画する 1 行の文字(タブバー・パネル)。フォントは `font` の種類で選ぶ。
    /// x は左端、y は枠の上端、h は枠の高さ(文字は枠の縦中央に配置)。折り返さない
    UiText {
        font: UiFont,
        x: f32,
        y: f32,
        h: f32,
        text: String,
        color: Color,
    },
    /// 拡張子 `ext`(ドットなし。空は拡張子なし)に OS が当てている小さいアイコン。左上が (x, y)・一辺が `size` の枠に描く
    FileIcon {
        ext: String,
        x: f32,
        y: f32,
        size: f32,
    },
    Caret(Caret),
    /// 以降の `TextRun` と `Glyph` の桁幅に加算する間隔(物理ピクセル。文字間隔)。0 で解除する。
    /// 命令列を先頭から処理する間だけ有効(帯ごとに 0 から開始)
    CellSpacing(f32),
    /// 以降の描画を `Rect` の範囲に制限する。PopClip で戻す
    PushClip(Rect),
    PopClip,
}

/// 1フレーム分の描画命令の一覧
#[derive(Clone, Debug, PartialEq)]
pub struct DrawList {
    /// 再描画範囲を塗りつぶす背景色
    pub background: Color,
    pub items: Vec<DrawItem>,
}

impl DrawList {
    pub fn new(background: Color) -> Self {
        Self {
            background,
            items: Vec::new(),
        }
    }
}
