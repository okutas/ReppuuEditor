//! 寸法。色は `reppuu_platform::Palette` から取得する。
//! 寸法は表示スケールに比例させ、整数の物理ピクセルにそろえる。

use crate::input::Env;

#[cfg(test)]
#[path = "../../../test/ui/unit/theme/light.rs"]
pub(crate) mod light;

/// ツールバーの寸法(DIP。表示スケールをかけて使う)
pub const TOOLBAR_HEIGHT_DIP: f64 = 34.0;
pub const TOOLBAR_BUTTON_DIP: f64 = 28.0;
/// 左端の余白と、ボタン同士の間隔
pub const TOOLBAR_MARGIN_DIP: f64 = 6.0;
pub const TOOLBAR_GAP_DIP: f64 = 2.0;
/// アイコンのフォントサイズ(アイコン枠の一辺)
pub const TOOLBAR_ICON_DIP: f64 = 16.0;
/// 強調の角の丸み
pub const TOOLBAR_RADIUS_DIP: f64 = 4.0;
/// 区切り線の幅・高さと前後の余白
pub const TOOLBAR_SEPARATOR_W_DIP: f64 = 1.0;
pub const TOOLBAR_SEPARATOR_H_DIP: f64 = 16.0;
pub const TOOLBAR_SEPARATOR_GAP_DIP: f64 = 6.0;
/// バー下端の境界線の太さ
pub const TOOLBAR_BORDER_DIP: f64 = 1.0;
/// 立体ボタンの縁取り線の太さ
pub const TOOLBAR_BEVEL_DIP: f64 = 1.0;
/// テキストボタンの左右余白と幅の上限
pub const TOOLBAR_TEXT_PAD_DIP: f64 = 8.0;
pub const TOOLBAR_TEXT_MAX_DIP: f64 = 160.0;
/// 「開く」の▼部分(分割ボタン)の幅と、▼アイコンのフォントサイズ
pub const TOOLBAR_ARROW_W_DIP: f64 = 12.0;
pub const TOOLBAR_ARROW_ICON_DIP: f64 = 10.0;
/// ▼アイコンのコードポイント(Segoe Fluent Icons の ChevronDown。Segoe MDL2 Assets にも同じ符号がある)
pub const TOOLBAR_ARROW_ICON: char = '\u{E70D}';

/// タブバーの寸法(DIP。表示スケールをかけて使う)
/// 1 段の高さ
pub const TAB_ROW_HEIGHT_DIP: f64 = 28.0;
/// タブの文字の左右の余白
pub const TAB_PAD_DIP: f64 = 10.0;
/// タブのフォントが 1 段の高さに収まらないとき、フォントの高さの上下に追加する余白
pub const TAB_FONT_PAD_DIP: f64 = 3.0;
/// タブの幅の下限・上限
pub const TAB_MIN_W_DIP: f64 = 48.0;
pub const TAB_MAX_W_DIP: f64 = 220.0;
/// 右端の一覧・閉じるボタンの幅
pub const TAB_BUTTON_W_DIP: f64 = 24.0;
/// タブのアイコン・閉じるボタン枠の一辺と、文字との間隔
pub const TAB_ICON_DIP: f64 = 16.0;
pub const TAB_GAP_DIP: f64 = 4.0;
/// スクロールボタンの幅
pub const TAB_SCROLL_W_DIP: f64 = 16.0;
/// ボタンアイコン(×・▼・スクロール)のフォントサイズ
pub const TAB_GLYPH_DIP: f64 = 10.0;
/// ボタンにホバーしたときの強調背景の角丸半径
pub const TAB_RADIUS_DIP: f64 = 4.0;
/// タブ間の区切り線の上下インセット
pub const TAB_SEPARATOR_INSET_DIP: f64 = 7.0;
/// バーの本文側境界線の太さ
pub const TAB_BORDER_DIP: f64 = 1.0;
/// 閉じるボタンの×アイコンのコードポイント(Segoe Fluent Icons の Cancel。Segoe MDL2 Assets にも同じ符号がある)
pub const TAB_CLOSE_ICON: char = '\u{E711}';
/// 一覧ボタンの▼アイコンのコードポイント(ChevronDown)
pub const TAB_LIST_ICON: char = '\u{E70D}';
/// スクロールボタンのアイコンのコードポイント(ChevronLeft・ChevronRight)
pub const TAB_SCROLL_PREV_ICON: char = '\u{E76B}';
pub const TAB_SCROLL_NEXT_ICON: char = '\u{E76C}';
/// 縦タブバーのスクロールボタンのアイコンのコードポイント(ChevronUp・ChevronDown)
pub const TAB_SCROLL_UP_ICON: char = '\u{E70E}';
pub const TAB_SCROLL_DOWN_ICON: char = '\u{E70D}';
/// 縦に並ぶタブバーの幅
pub const TAB_VERTICAL_W_DIP: f64 = 160.0;

/// ファンクションキーバーの寸法(DIP。表示スケールを掛けて使う。高さはタブバーの 1 段と同じ算出方法)
/// グループとグループの間の余白
pub const FKEY_GROUP_GAP_DIP: f64 = 8.0;
/// ボタンの中の左右の余白
pub const FKEY_PAD_DIP: f64 = 6.0;
/// キー名と機能名の間隔
pub const FKEY_NAME_GAP_DIP: f64 = 4.0;
/// ホバー・押下時の背景をボタン四方から内側へ縮める量
pub const FKEY_INSET_DIP: f64 = 2.0;
/// 機能名を表示できる最小幅を測る見本(全角 2 文字分)
pub const FKEY_MIN_NAME_SAMPLE: &str = "ああ";

/// 表示スケールをかけて整数にした寸法(物理ピクセル)
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dims {
    /// 半角1桁の幅
    pub cw: i32,
    /// 行の高さ
    pub lh: i32,
    /// 線の太さ
    pub line: i32,
    /// バー外側の余白
    pub margin: i32,
    /// 入力欄の内側の左右・上下の余白(線の内側)
    pub pad_x: i32,
    pub pad_y: i32,
    /// コントロール 1 つの高さ(行の高さ)
    pub row_h: i32,
    /// 行の間隔
    pub row_gap: i32,
    /// コントロール間の間隔
    pub item_gap: i32,
    /// ラベルとボックスの間隔
    pub label_gap: i32,
    /// 入力欄に付随する小さなコントロールやボタン同士の間隔
    pub part_gap: i32,
    /// チェックボックス・ラジオボタンの記号サイズ
    pub box_size: i32,
    /// ボタンの文字の左右の余白
    pub btn_pad: i32,
    /// キャレットの縦線の太さ
    pub caret_w: i32,
}

impl Dims {
    pub fn new(env: &Env) -> Dims {
        let s = env.scale.max(0.1);
        let px = |v: f64| ((v * s).round() as i32).max(1);
        let cw = (env.metrics.cell_width.round() as i32).max(1);
        let lh = (env.metrics.line_height.round() as i32).max(1);
        let line = px(1.0);
        let pad_y = px(3.0);
        Dims {
            cw,
            lh,
            line,
            margin: px(6.0),
            pad_x: px(4.0),
            pad_y,
            row_h: lh + 2 * (pad_y + line),
            row_gap: px(4.0),
            item_gap: cw * 2,
            label_gap: (cw / 2).max(px(3.0)),
            part_gap: cw.max(px(4.0)),
            box_size: (lh * 3 / 4).max(px(10.0)),
            btn_pad: cw,
            // view のキャレット幅と同じ算出方法
            caret_w: ((cw as f32 / 3.5).round() as i32).max(1),
        }
    }
}
