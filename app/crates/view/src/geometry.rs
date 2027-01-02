//! 画面の構成: 左から行番号・本文・縦スクロールバー、本文の下に横スクロールバー、
//! いちばん下にステータスバー。大きさはすべて物理ピクセル。

use reppuu_platform::{FontMetrics, PhysicalSize, Rect};

/// 区切りが文字のとき、行番号と本文の間に取る幅(半角の桁数)
const GUTTER_RIGHT_CELLS_CHAR: f32 = 1.0;
/// 行番号の左の余白、行番号と縦線の間、縦線と本文の間(いずれも半角1桁の幅が単位)
const GUTTER_LEFT_CELLS: f32 = 0.5;
const GUTTER_RIGHT_CELLS: f32 = 0.5;
const TEXT_LEFT_CELLS: f32 = 1.0;
/// ステータスバーの高さ(行の高さに対する倍率)
const STATUS_HEIGHT_RATIO: f32 = 1.3;

/// 行数 `lines` を表示するのに要る行番号の桁数(最小は `min` 桁)
pub fn gutter_digits(lines: usize, min: usize) -> usize {
    (lines.max(1).ilog10() as usize + 1).max(min)
}

/// 行番号と本文の区切り
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Separator {
    /// 何も描かない(欄の幅は縦線のときと同じ)
    None,
    /// 縦線
    #[default]
    Line,
    /// 半角 1 文字(欄は半角 0.5 桁広がる)
    Char(char),
}

/// 画面の区画。ウィンドウの大きさ・フォントのメトリクス・行番号の桁数で決まる
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// 本文の行の送り(`line_height`)と桁の幅(`cell_width`)。フォントの値に、文字間隔・行間隔を足したもの
    /// (間隔が 0 ならフォントの値と同じ)。本文の行・桁の位置、キャレット、選択、マウス、スクロール、
    /// 描画層に渡す行の高さと桁の幅は、この値を使う
    pub metrics: FontMetrics,
    /// フォントの行の高さと桁の幅(間隔を足さない)。ルーラーの帯の高さ・ステータスバーの高さ・
    /// スクロールバーの太さ・行番号の欄の幅は、この値を使う
    pub font: FontMetrics,
    pub window: PhysicalSize,
    pub digits: usize,
    /// 縦スクロールの止まり方: false は最後の行が画面のいちばん下で止まる(既定)、
    /// true は最後の行がいちばん上に来るまでスクロールできる
    pub scroll_past_end: bool,
    /// 先頭の行の上に足す空き行(本文の無い行)の数。パネルが本文の上端を隠している間だけ 0 より大きい。
    /// 表示位置(`Viewport::top_line`)は、この空き行を先頭に足した行の数え方になる
    /// (本文の行 n は、表示位置の数え方で n + top_pad 行目。閉じているときは 0 なので今までと同じ)
    pub top_pad: usize,
    /// 本文の上にルーラーを出すか(既定は出さない。アプリが設定の値を渡す)。
    /// 高さは `ruler_px`(決めていなければ行の高さ)
    pub ruler: bool,
    /// 行番号の欄(桁数+縦線)を出すか(既定は出す)。出さないときは、本文の左に半角 1 桁の余白だけを置く
    pub line_numbers: bool,
    /// 行番号と本文の区切り(既定は縦線)
    pub separator: Separator,
    /// 行番号の左に足す、差分の印の欄の桁数(半角の桁。出さないときは 0)
    pub mark_cols: usize,
    /// ウィンドウ上端のツールバーの高さ(物理ピクセル。非表示時は 0)。
    /// ルーラー・パネル領域・本文・スクロールバーはその分だけ下へずれる
    pub toolbar_height: i32,
    /// タブバーの高さ(物理ピクセル。非表示時は 0。多段時は段数分)。
    /// 上配置時はツールバーの下(ルーラーの上)、下配置時は横スクロールバーの下(ステータスバーの上)
    pub tabbar_height: i32,
    /// タブバーを下に置く
    pub tabbar_bottom: bool,
    /// 縦に並べたタブバーの幅(物理ピクセル。縦に並べないときは 0)。ツールバーの下からステータスバーの上までの高さで、
    /// ウィンドウの左端か右端に置く。縦に並べるときは `tabbar_height` は 0
    pub tabbar_side_w: i32,
    /// 縦のタブバーを左に置く(偽は右)
    pub tabbar_left: bool,
    /// ファンクションキーバーの高さ(物理ピクセル。非表示時は 0)。横幅いっぱいの 1 行。
    /// 上配置時はツールバーの下(上タブバーの上)、下配置時は下タブバーの下(ステータスバーの上)。
    /// 縦タブバーはこのバーと重ならない高さに収まる
    pub function_keys_height: i32,
    /// ファンクションキーバーを下配置にする(false は上)
    pub function_keys_bottom: bool,
    /// ステータスバーを出すか(既定は出す)。出さないときは高さ 0 で、その分だけ本文が下へ伸びる
    pub status_bar: bool,
    /// このペインの矩形(ウィンドウ内の位置・サイズ。ルーラー・行番号欄・本文・スクロールバーを含む)。
    /// None の場合は、上下のバー(ツールバー・タブバー・ステータスバー)と縦タブバーを除いたウィンドウ全体
    pub pane: Option<Rect>,
    /// 縦スクロールバーの上端に置く分割スイッチの高さ(物理ピクセル。0 なら置かない)。縦スクロールバーはその下から始まる
    pub switch_v: i32,
    /// 横スクロールバーの左端に置く分割スイッチの幅(物理ピクセル。0 なら置かない)。横スクロールバーはその右から始まる
    pub switch_h: i32,
    /// ルーラーの高さ(物理ピクセル)。None は行の高さ。ルーラーを出さないときは使わない
    pub ruler_px: Option<i32>,
    /// ルーラー(出さないときはペインの上端)と本文の領域の上端の隙間(物理ピクセル)
    pub ruler_gap_px: i32,
    /// 行番号の右側(縦線の位置)に足す隙間(物理ピクセル)
    pub number_gap_px: i32,
    /// 水平スクロールバーを出すか(既定は出す)。出さないときは、本文・縦スクロールバーがその分だけ下へ伸びる
    pub hscrollbar: bool,
}

/// ルーラーの高さの最小(論理ピクセル。これより低いと目盛りが描けない)
const RULER_MIN_LOGICAL: u32 = 8;

/// 設定の長さ(論理ピクセル)を表示スケールで物理ピクセルにする
pub fn scaled_px(logical: u32, scale: f64) -> i32 {
    (f64::from(logical) * scale).round() as i32
}

/// ルーラーの高さの設定(論理ピクセル。0 は行の高さ)を物理ピクセルにする。
/// 1〜7 は 8 として扱う。0 のときは None(行の高さ)
pub fn ruler_height_px(logical: u32, scale: f64) -> Option<i32> {
    (logical > 0).then(|| scaled_px(logical.max(RULER_MIN_LOGICAL), scale))
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(x, y, w.max(0), h.max(0))
}

impl Geometry {
    pub fn new(metrics: FontMetrics, window: PhysicalSize, digits: usize) -> Self {
        Self {
            metrics,
            font: metrics,
            window,
            digits,
            scroll_past_end: false,
            top_pad: 0,
            ruler: false,
            line_numbers: true,
            separator: Separator::Line,
            mark_cols: 0,
            toolbar_height: 0,
            tabbar_height: 0,
            tabbar_bottom: false,
            tabbar_side_w: 0,
            tabbar_left: false,
            function_keys_height: 0,
            function_keys_bottom: false,
            status_bar: true,
            pane: None,
            switch_v: 0,
            switch_h: 0,
            ruler_px: None,
            ruler_gap_px: 0,
            number_gap_px: 0,
            hscrollbar: true,
        }
    }

    /// 文字の間隔・行の間隔(物理ピクセル。0 以上)を決める。本文の桁の幅・行の送りは、フォントの値にこれを足した値になる
    /// (行の間隔は行の下に空く)。0 なら、フォントの値と同じ
    pub fn with_spacing(mut self, char_px: i32, line_px: i32) -> Self {
        self.metrics = FontMetrics {
            cell_width: self.font.cell_width + char_px.max(0) as f32,
            line_height: self.font.line_height + line_px.max(0) as f32,
            baseline: self.font.baseline,
        };
        self
    }

    /// ルーラーの高さ(物理ピクセル。None は行の高さ)と、ルーラーとテキストの隙間(物理ピクセル)を決める
    pub fn with_ruler_metrics(mut self, height: Option<i32>, gap: i32) -> Self {
        self.ruler_px = height.map(|h| h.max(1));
        self.ruler_gap_px = gap.max(0);
        self
    }

    /// 行番号とテキストの隙間(物理ピクセル)を決める
    pub fn with_number_gap(mut self, gap: i32) -> Self {
        self.number_gap_px = gap.max(0);
        self
    }

    /// 水平スクロールバーを出すかを決める
    pub fn with_hscrollbar(mut self, hscrollbar: bool) -> Self {
        self.hscrollbar = hscrollbar;
        self
    }

    /// 水平スクロールバーの高さ(出さないときは 0)
    pub fn hbar_height(&self) -> i32 {
        if self.hscrollbar { self.bar() } else { 0 }
    }

    /// 分割スイッチの大きさ(縦スクロールバーの上端の高さ, 横スクロールバーの左端の幅)を決める
    pub fn with_switches(mut self, v: i32, h: i32) -> Self {
        self.switch_v = v.max(0);
        self.switch_h = h.max(0);
        self
    }

    /// ペインの四角を決める(ルーラー・行番号の欄・本文・スクロールバーは、この中に置く)
    pub fn with_pane(mut self, pane: Rect) -> Self {
        self.pane = Some(pane);
        self
    }

    /// ペインの四角。決めていなければ、上下の帯と縦のタブバーを除いたウィンドウ全体
    pub fn pane_rect(&self) -> Rect {
        self.pane.unwrap_or_else(|| {
            let top = self.top_band_height();
            let left = if self.tabbar_left {
                self.tabbar_side_w
            } else {
                0
            };
            rect(
                left,
                top,
                self.width() - self.tabbar_side_w,
                self.height()
                    - self.status_height()
                    - self.function_keys_bottom_height()
                    - self.tabbar_bottom_height()
                    - top,
            )
        })
    }

    /// ツールバーの帯の高さ(物理ピクセル。出さないときは 0)を決める
    pub fn with_toolbar(mut self, height: i32) -> Self {
        self.toolbar_height = height.max(0);
        self
    }

    /// タブバーの帯の高さ(物理ピクセル。出さないときは 0)と、下に置くかを決める
    pub fn with_tabbar(mut self, height: i32, bottom: bool) -> Self {
        self.tabbar_height = height.max(0);
        self.tabbar_bottom = bottom;
        self
    }

    /// 縦に並べるタブバーの幅(物理ピクセル。0 なら縦に並べない)と、左に置くかを決める。
    /// 縦に並べるときの高さは、ツールバーの下からステータスバーの上まで
    pub fn with_tabbar_side(mut self, width: i32, left: bool) -> Self {
        self.tabbar_side_w = width.max(0);
        self.tabbar_left = left;
        self
    }

    /// ファンクションキーの帯の高さ(物理ピクセル。出さないときは 0)と、下に置くかを決める
    pub fn with_function_keys(mut self, height: i32, bottom: bool) -> Self {
        self.function_keys_height = height.max(0);
        self.function_keys_bottom = bottom;
        self
    }

    /// 上に置いたファンクションキーの帯の高さ(下に置いているときは 0)
    fn function_keys_top_height(&self) -> i32 {
        if self.function_keys_bottom {
            0
        } else {
            self.function_keys_height
        }
    }

    /// 下に置いたファンクションキーの帯の高さ(上に置いているときは 0)
    fn function_keys_bottom_height(&self) -> i32 {
        if self.function_keys_bottom {
            self.function_keys_height
        } else {
            0
        }
    }

    /// 上に置いたタブバーの高さ(下に置いているときは 0)
    fn tabbar_top_height(&self) -> i32 {
        if self.tabbar_bottom {
            0
        } else {
            self.tabbar_height
        }
    }

    /// 下に置いたタブバーの高さ(上に置いているときは 0)
    fn tabbar_bottom_height(&self) -> i32 {
        if self.tabbar_bottom {
            self.tabbar_height
        } else {
            0
        }
    }

    /// ウィンドウ上端のバー(ツールバーと上配置のファンクションキーバー・タブバー)の合計高さ。
    /// 描画層の上端バー高さに使う
    pub fn top_band_height(&self) -> i32 {
        self.toolbar_height + self.function_keys_top_height() + self.tabbar_top_height()
    }

    /// タブバーの領域(上下配置時は横幅いっぱい。縦配置時は、ツールバー(および上配置ファンクションキーバー)の下端から
    /// ステータスバー(および下配置ファンクションキーバー)の上端まで。非表示時は空)
    pub fn tabbar_area(&self) -> Rect {
        if self.tabbar_side_w > 0 {
            let x = if self.tabbar_left {
                0
            } else {
                self.width() - self.tabbar_side_w
            };
            let top = self.toolbar_height + self.function_keys_top_height();
            return rect(
                x,
                top,
                self.tabbar_side_w,
                self.height() - self.status_height() - self.function_keys_bottom_height() - top,
            );
        }
        let y = if self.tabbar_bottom {
            self.height()
                - self.status_height()
                - self.function_keys_bottom_height()
                - self.tabbar_height
        } else {
            self.toolbar_height + self.function_keys_top_height()
        };
        rect(0, y, self.width(), self.tabbar_height)
    }

    /// ファンクションキーバーの領域(横幅いっぱい。上配置時はツールバー下、下配置時は
    /// 下タブバー下・ステータスバー上。非表示時は高さ 0)
    pub fn function_keys_area(&self) -> Rect {
        let y = if self.function_keys_bottom {
            self.height() - self.status_height() - self.function_keys_height
        } else {
            self.toolbar_height
        };
        rect(0, y, self.width(), self.function_keys_height)
    }

    /// ステータスバーを出すかを決める
    pub fn with_status_bar(mut self, status_bar: bool) -> Self {
        self.status_bar = status_bar;
        self
    }

    /// ルーラー(出さないときはルーラーの高さ 0)の下端に隙間を足した位置。行番号・本文の領域の上端
    pub fn rows_top(&self) -> i32 {
        self.pane_rect().y + self.rows_offset()
    }

    /// ペインの上端から本文の領域の上端までの距離(ルーラーの高さ + 隙間)
    pub fn rows_offset(&self) -> i32 {
        self.ruler_height() + self.ruler_gap_px
    }

    /// 行番号の欄を出すかを決める
    pub fn with_line_numbers(mut self, line_numbers: bool) -> Self {
        self.line_numbers = line_numbers;
        self
    }

    /// 行番号と本文の区切りを決める
    pub fn with_separator(mut self, separator: Separator) -> Self {
        self.separator = separator;
        self
    }

    /// 差分の印の欄の桁数を決める(0 なら出さない)
    pub fn with_marks(mut self, mark_cols: usize) -> Self {
        self.mark_cols = mark_cols;
        self
    }

    /// 印の欄の幅(出さないときは 0)
    pub fn marks_width(&self) -> i32 {
        (self.mark_cols as f32 * self.cw()).round() as i32
    }

    /// 印の欄の左端(行番号の左の余白の次)
    pub fn mark_left(&self) -> i32 {
        self.pane_rect().x + (self.cw() * GUTTER_LEFT_CELLS).round() as i32
    }

    /// ルーラーを出すかを決める
    pub fn with_ruler(mut self, ruler: bool) -> Self {
        self.ruler = ruler;
        self
    }

    /// ルーラーの高さ(出さないときは 0。決めていなければ行の高さ)
    pub fn ruler_height(&self) -> i32 {
        if self.ruler {
            self.ruler_px.unwrap_or_else(|| self.font_line_height())
        } else {
            0
        }
    }

    /// ルーラーの領域(ペインの上端、ペインの幅いっぱい。ペインの四角が無ければ、ツールバー・上に置いたタブバーの下で
    /// ウィンドウの横いっぱい。出さないときは空)
    pub fn ruler_area(&self) -> Rect {
        let p = self.pane_rect();
        rect(p.x, p.y, p.w, self.ruler_height())
    }

    /// 縦スクロールの止まり方を変える
    pub fn with_scroll_past_end(mut self, scroll_past_end: bool) -> Self {
        self.scroll_past_end = scroll_past_end;
        self
    }

    /// 先頭行の上に追加する空き行数(パネル表示中)
    pub fn with_top_pad(mut self, top_pad: usize) -> Self {
        self.top_pad = top_pad;
        self
    }

    /// フォントの桁の幅(行番号の欄・余白の幅の単位。間隔を足さない)
    fn cw(&self) -> f32 {
        self.font.cell_width
    }

    /// 本文の行の送り(フォントの行の高さ + 行の間隔)
    pub fn line_height(&self) -> i32 {
        self.metrics.line_height as i32
    }

    /// フォントの行の高さ(間隔を足さない)
    pub fn font_line_height(&self) -> i32 {
        self.font.line_height as i32
    }

    /// 行番号の右端の位置(数字の右端)
    pub fn number_right(&self) -> i32 {
        (self.number_left() as f32 + self.digits as f32 * self.cw()).round() as i32
    }

    /// 行番号の左端
    pub fn number_left(&self) -> i32 {
        self.mark_left() + self.marks_width()
    }

    /// 行番号と本文を分ける縦線の x(区切りが文字のときは、文字の欄の右端)
    pub fn separator_x(&self) -> i32 {
        let cells = match self.separator {
            Separator::Char(_) => GUTTER_RIGHT_CELLS_CHAR,
            _ => GUTTER_RIGHT_CELLS,
        };
        (self.number_right() as f32 + self.cw() * cells).round() as i32 + self.number_gap_px
    }

    /// 本文の左端(桁0 の左端。横スクロール 0 のとき)
    pub fn text_x(&self) -> i32 {
        if !self.line_numbers {
            return self.pane_rect().x
                + (self.cw() * TEXT_LEFT_CELLS).round() as i32
                + self.marks_width();
        }
        (self.separator_x() as f32 + self.cw() * TEXT_LEFT_CELLS).round() as i32
    }

    /// スクロールバーの太さ
    pub fn bar(&self) -> i32 {
        self.font_line_height()
    }

    /// ステータスバーの高さ(出さないときは 0)
    pub fn status_height(&self) -> i32 {
        if !self.status_bar {
            return 0;
        }
        (self.font.line_height * STATUS_HEIGHT_RATIO).round() as i32
    }

    fn width(&self) -> i32 {
        self.window.width as i32
    }

    fn height(&self) -> i32 {
        self.window.height as i32
    }

    /// 行番号と本文を合わせた領域(縦にスクロールする)。ツールバー・ルーラーを出していれば、その下
    pub fn rows_area(&self) -> Rect {
        let p = self.pane_rect();
        let top = self.rows_top();
        rect(
            p.x,
            top,
            p.w - self.bar(),
            p.y + p.h - self.hbar_height() - top,
        )
    }

    /// 本文の領域(横にスクロールする)
    pub fn text_area(&self) -> Rect {
        let r = self.rows_area();
        rect(self.text_x(), r.y, r.right() - self.text_x(), r.h)
    }

    /// 行番号の欄を非表示にする場合は、本文の左余白(横スクロールで食い込んだ文字をクリップする領域)
    pub fn gutter_area(&self) -> Rect {
        let r = self.rows_area();
        let w = if self.line_numbers {
            self.separator_x() + 1
        } else {
            self.text_x()
        };
        rect(r.x, r.y, w - r.x, r.h)
    }

    /// 縦スクロールバー(分割スイッチの下から)
    pub fn vbar(&self) -> Rect {
        let r = self.rows_area();
        let s = self.switch_v.min(r.h);
        rect(r.right(), r.y + s, self.bar(), r.h - s)
    }

    /// 縦スクロールバーの上端の分割スイッチ(置かないときは高さ 0)
    pub fn switch_v_rect(&self) -> Rect {
        let r = self.rows_area();
        rect(r.right(), r.y, self.bar(), self.switch_v.min(r.h))
    }

    /// 横スクロールバー(本文の下。分割スイッチの右から)。出さないときは空
    pub fn hbar(&self) -> Rect {
        let t = self.text_area();
        if !self.hscrollbar {
            return rect(t.x, t.bottom(), 0, 0);
        }
        let s = self.switch_h.min(t.w);
        rect(t.x + s, t.bottom(), t.w - s, self.hbar_height())
    }

    /// 横スクロールバーの左端の分割スイッチ(置かないとき・横スクロールバーを出さないときは幅 0)
    pub fn switch_h_rect(&self) -> Rect {
        let t = self.text_area();
        let w = if self.hscrollbar {
            self.switch_h.min(t.w)
        } else {
            0
        };
        rect(t.x, t.bottom(), w, self.hbar_height())
    }

    /// 横スクロールバーの左(行番号の下)と右(縦バーの下)の空き。横スクロールバーを出さないときは空
    pub fn corners(&self) -> [Rect; 2] {
        let r = self.rows_area();
        [
            rect(r.x, r.bottom(), self.text_x() - r.x, self.hbar_height()),
            rect(r.right(), r.bottom(), self.bar(), self.hbar_height()),
        ]
    }

    /// 画面の行 `row`(0から。本文の領域の上端から数える)の上端の y
    pub fn row_y(&self, row: usize) -> i32 {
        self.rows_top() + i32::try_from(row).unwrap_or(i32::MAX) * self.line_height()
    }

    pub fn status(&self) -> Rect {
        let h = self.status_height();
        rect(0, self.height() - h, self.width(), h)
    }

    /// 全体(ウィンドウ全部)
    pub fn full(&self) -> Rect {
        rect(0, 0, self.width(), self.height())
    }

    /// 一部でも見える行の数(下が切れている行を含む)
    pub fn visible_rows(&self) -> usize {
        let lh = self.line_height().max(1);
        usize::try_from(self.rows_area().h + lh - 1).unwrap_or(0) / lh as usize
    }

    /// 完全に見える行の数(最低1。ページ送りの単位)
    pub fn full_rows(&self) -> usize {
        (self.rows_area().h / self.line_height().max(1)).max(1) as usize
    }

    /// 本文の領域に完全に入る桁数(最低1)
    pub fn visible_cols(&self) -> u32 {
        (self.text_area().w as f32 / self.metrics.cell_width)
            .floor()
            .max(1.0) as u32
    }
}

/// 表示位置の範囲を決める値(スクロールの上限の計算に使う)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewLimits {
    pub total_lines: usize,
    pub full_rows: usize,
    /// これまでに表示した行の最大の桁数
    pub max_cols: u32,
    pub visible_cols: u32,
    /// 最後の行がいちばん上に来るまでスクロールできるか(Geometry::scroll_past_end と同じ)
    pub scroll_past_end: bool,
    /// 先頭の行の上の空き行の数(`Geometry::top_pad` と同じ)
    pub top_pad: usize,
    /// 折り返しているとき、縦の先頭の最大 (空き行を含む行, その中の表示行の番号)。折り返さないときは None
    pub wrap_max: Option<(usize, u32)>,
}

impl ViewLimits {
    /// 折り返しているとき、先頭の表示行の最大 (行, 行の中の表示行の番号)。折り返さないときは (`max_top()`, 0)
    pub fn max_top_pos(&self) -> (usize, u32) {
        self.wrap_max.unwrap_or((self.max_top(), 0))
    }

    /// 縦の先頭行の最大。既定は最後の行が画面の下端に見える位置、
    /// `scroll_past_end` なら最後の行が上端に来る位置。先頭の行は空き行を含めて数える。
    /// 本文が短くても、先頭の本文の行が空き行の下に見える位置(`top_pad`)までは動かせる。
    /// 折り返しているときは、最大の位置の行(その中の表示行の番号は `max_top_pos`)
    pub fn max_top(&self) -> usize {
        if let Some((line, _)) = self.wrap_max {
            return line;
        }
        let total = self.total_lines + self.top_pad;
        let max = if self.scroll_past_end {
            total.saturating_sub(1)
        } else {
            total.saturating_sub(self.full_rows)
        };
        max.max(self.top_pad)
    }

    /// 横の先頭桁の最大
    pub fn max_left(&self) -> u32 {
        self.max_cols.saturating_sub(self.visible_cols)
    }
}

/// 表示位置: 先頭の行と、その行の中の表示行の番号(折り返さないときは常に 0)と、先頭の桁(横スクロール)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewport {
    pub top_line: usize,
    /// 先頭の行の中の、何番目の表示行から見せるか(空き行のときは 0)
    pub top_row: u32,
    pub left_col: u32,
}

impl Viewport {
    pub fn clamp(&mut self, lim: &ViewLimits) {
        let (line, row) = lim.max_top_pos();
        if (self.top_line, self.top_row) > (line, row) {
            self.top_line = line;
            self.top_row = row;
        }
        self.left_col = self.left_col.min(lim.max_left());
    }

    /// 先頭を (行, 行の中の表示行の番号) にする。最大を超えたら最大にする。動いたら true
    pub fn set_top_pos(&mut self, line: usize, row: u32, lim: &ViewLimits) -> bool {
        let before = *self;
        let max = lim.max_top_pos();
        let (line, row) = if (line, row) > max { max } else { (line, row) };
        self.top_line = line;
        self.top_row = row;
        *self != before
    }

    pub fn set_left(&mut self, left: u32, lim: &ViewLimits) -> bool {
        let before = self.left_col;
        self.left_col = left.min(lim.max_left());
        self.left_col != before
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/geometry/tests.rs"]
mod tests;
