//! タブバー。タブの並び・文字幅・表示スケールから位置を算出し、当たり判定、ホバー・押下状態、描画命令を生成する。
//! OS には依存しない(windows crate・winit は使わない)。文字幅は呼び出し側が計測して渡す。
//!
//! 位置はすべてウィンドウ座標(物理ピクセル)。バー上端の y は呼び出し側が渡す(上配置か下配置かで変わる)。
//! タブ番号は先頭を 0 とした通し番号(スクロールで隠れているタブも含める)。

use reppuu_platform::{Color, DrawItem, Palette, Rect, UiFont};

use crate::theme;

/// 表示スケールをかけた寸法(物理ピクセル。0 にならないよう 1 以上)
fn px(dip: f64, scale: f64) -> i32 {
    ((dip * scale.max(0.1)).round() as i32).max(1)
}

/// タブバーの 1 段の高さ(物理ピクセル)
pub fn tab_row_height(scale: f64) -> i32 {
    px(theme::TAB_ROW_HEIGHT_DIP, scale)
}

/// フォントの高さ `font_h`(物理ピクセル。0 は未指定)を考慮した 1 段の高さ。基準高さに収まらないときは、
/// フォントの高さ + 上下余白(`TAB_FONT_PAD_DIP` 論理ピクセルずつ)にする
pub fn tab_row_height_for(scale: f64, font_h: i32) -> i32 {
    let base = tab_row_height(scale);
    if font_h <= 0 {
        return base;
    }
    base.max(font_h + 2 * px(theme::TAB_FONT_PAD_DIP, scale))
}

/// タブの閉じるボタンの出し方
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseButton {
    /// 出さない
    #[default]
    None,
    /// すべてのタブに出す
    Always,
    /// マウスホバー中のタブにだけ出す
    Auto,
}

/// 縦に並ぶタブバーの幅(物理ピクセル)
pub fn tab_vertical_width(scale: f64) -> i32 {
    px(theme::TAB_VERTICAL_W_DIP, scale)
}

/// タブバーを置く場所
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabBarSide {
    /// 上(ツールバーの下)
    #[default]
    Top,
    /// 下(横スクロールバーの下)
    Bottom,
    /// 右(ウィンドウの右端。縦に並べる)
    Right,
    /// 左(ウィンドウの左端。縦に並べる)
    Left,
}

impl TabBarSide {
    /// 縦に並べる置き場所か(右・左)
    pub fn is_vertical(self) -> bool {
        matches!(self, TabBarSide::Right | TabBarSide::Left)
    }
}

/// 右端のボタンの種類(▼の右)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndButton {
    /// ×を 2 つ重ねたアイコン: 編集の全終了
    #[default]
    QuitAll,
    /// ×: 今のタブを閉じる
    CloseTab,
}

/// タブバーの設定
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabBarOptions {
    /// タブにアイコンを出す
    pub icon: bool,
    /// すべてのタブを同じ幅にする
    pub same_width: bool,
    pub close_button: CloseButton,
    /// 収まらないタブを次段へ折り返す(無効時はスクロールボタンで表示範囲を移動する)
    /// (縦配置時は使わない)
    pub multi_line: bool,
    pub side: TabBarSide,
    pub end_button: EndButton,
}

/// タブのアイコン
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabIcon {
    /// 拡張子(ドットなし)に OS が当てているアイコン
    File(String),
    /// アイコン用フォントの 1 文字
    Glyph(char),
}

/// タブ 1 つ分の中身
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabItem {
    /// タブに表示する文字列(変更マーク・ビューモードマークを含む)
    pub text: String,
    pub icon: TabIcon,
}

/// 点が当たる所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabHit {
    /// タブの本体
    Tab(usize),
    /// タブの閉じるボタン
    TabClose(usize),
    /// 右端の一覧のボタン(▼)
    List,
    /// 右端の閉じるボタン(× または ××)
    End,
    /// スクロールボタン(前・次)
    ScrollPrev,
    ScrollNext,
    /// 帯の中の、何も無い所
    Blank,
}

/// マウスのボタンを押したときの結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabPress {
    /// バーの外(タブバーでは扱わない)
    Outside,
    /// バー内の空白(続けて押すとダブルクリック)
    Blank,
    /// バー内だが押せないボタン(無効なスクロールボタン)。何もしない
    Dead,
    /// ボタン・タブを押下した(離したときに同じ箇所なら実行する。マウスをキャプチャする)
    Press(TabHit),
}

/// 置いたタブ 1 つ
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PlacedTab {
    index: usize,
    rect: Rect,
    /// 幅に収まるよう、必要なら末尾を「…」で略した文字
    label: String,
    label_x: i32,
    icon: Option<Rect>,
    close: Option<Rect>,
}

/// 配置した結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Placed {
    band: Rect,
    rows: usize,
    tabs: Vec<PlacedTab>,
    list: Rect,
    end: Rect,
    prev: Option<Rect>,
    next: Option<Rect>,
    /// スクロールで先頭に見えているタブ
    first: usize,
    /// 先頭より前・末尾より後ろに隠れたタブがあるか
    can_prev: bool,
    can_next: bool,
}

/// 配置の入力
struct PlaceInput<'a> {
    opts: &'a TabBarOptions,
    tabs: &'a [TabItem],
    text_w: &'a [i32],
    /// 帯の領域。横に並べるときは x = 0・幅 = ウィンドウの幅・上端の y だけを使い(高さは段の数で決まる)、
    /// 縦に並べるときは四角のすべてを使う
    area: Rect,
    scale: f64,
    /// 1 段の高さ(物理ピクセル)
    row_h: i32,
    first: usize,
    /// 見える範囲に入れるタブ(今のタブが替わったとき)
    snap_to: Option<usize>,
}

/// 文字列 `text` を、幅 `max_w` に収まるよう、末尾を「…」で略す(収まるなら、そのまま)
pub fn fit_text(text: &str, max_w: i32, measure: &dyn Fn(&str) -> i32) -> String {
    if measure(text) <= max_w {
        return text.to_string();
    }
    const ELLIPSIS: &str = "…";
    let chars: Vec<char> = text.chars().collect();
    // 「先頭から n 文字 + …」が収まる最大の n を二分探索で求める
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push_str(ELLIPSIS);
        if measure(&candidate) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push_str(ELLIPSIS);
    out
}

/// タブの番号 `current` から、前(`forward` が偽)・次のタブの番号。端で止まる(回らない)。タブが無い・端なら None
pub fn step_tab(current: usize, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    if forward {
        (current + 1 < count).then_some(current + 1)
    } else {
        current.checked_sub(1)
    }
}

/// 矩形 `rect` に置くタブ `index` の中身(アイコン・閉じるボタン・略した文字)の位置
fn place_tab(
    inp: &PlaceInput,
    measure: &dyn Fn(&str) -> i32,
    index: usize,
    rect: Rect,
) -> PlacedTab {
    let s = inp.scale;
    let pad = px(theme::TAB_PAD_DIP, s);
    let icon = px(theme::TAB_ICON_DIP, s);
    let gap = px(theme::TAB_GAP_DIP, s);
    let icon_part = if inp.opts.icon { icon + gap } else { 0 };
    let close_part = if inp.opts.close_button == CloseButton::None {
        0
    } else {
        gap + icon
    };
    let icon_rect = inp
        .opts
        .icon
        .then(|| Rect::new(rect.x + pad, rect.y + (rect.h - icon) / 2, icon, icon));
    let close = (inp.opts.close_button != CloseButton::None).then(|| {
        Rect::new(
            rect.right() - pad - icon,
            rect.y + (rect.h - icon) / 2,
            icon,
            icon,
        )
    });
    let label_w = (rect.w - 2 * pad - icon_part - close_part).max(0);
    PlacedTab {
        index,
        rect,
        label: fit_text(&inp.tabs[index].text, label_w, measure),
        label_x: rect.x + pad + icon_part,
        icon: icon_rect,
        close,
    }
}

/// 縦配置のレイアウトを算出する。最上段右端に一覧・閉じるボタン、その下に 1 タブ 1 行、
/// 収まらない場合は最下段にスクロールボタン(上・下)を配置する
fn place_vertical(inp: &PlaceInput, measure: &dyn Fn(&str) -> i32) -> Placed {
    let s = inp.scale;
    let row_h = inp.row_h;
    let btn_w = px(theme::TAB_BUTTON_W_DIP, s);
    let area = inp.area;
    let n = inp.tabs.len();
    let right = area.right();

    let end = Rect::new((right - btn_w).max(area.x), area.y, btn_w, row_h);
    let list = Rect::new((right - 2 * btn_w).max(area.x), area.y, btn_w, row_h);

    // 最上段のボタン行を除いた表示可能行数。収まらない場合は最下段 1 行をスクロールボタンに使う
    let rows_free = ((area.h - row_h).max(0) / row_h.max(1)) as usize;
    let scrolling = n > rows_free;
    let cap = if scrolling {
        rows_free.saturating_sub(1).max(rows_free.min(1))
    } else {
        n
    };

    let mut first = if scrolling {
        inp.first.min(n.saturating_sub(cap))
    } else {
        0
    };
    if scrolling && let Some(c) = inp.snap_to.filter(|&c| c < n) {
        if c < first {
            first = c;
        } else if c >= first + cap {
            first = c + 1 - cap;
        }
    }

    let mut placed = Placed {
        band: area,
        rows: 1,
        list,
        end,
        first,
        ..Placed::default()
    };
    let last = (first + cap).min(n);
    for (slot, index) in (first..last).enumerate() {
        let rect = Rect::new(area.x, area.y + (1 + slot as i32) * row_h, area.w, row_h);
        placed.tabs.push(place_tab(inp, measure, index, rect));
    }
    if scrolling {
        let y = (area.bottom() - row_h).max(area.y);
        placed.prev = Some(Rect::new((right - 2 * btn_w).max(area.x), y, btn_w, row_h));
        placed.next = Some(Rect::new((right - btn_w).max(area.x), y, btn_w, row_h));
        placed.can_prev = first > 0;
        placed.can_next = last < n;
    }
    placed
}

/// 位置を求める
fn place(inp: &PlaceInput, measure: &dyn Fn(&str) -> i32) -> Placed {
    if inp.opts.side.is_vertical() {
        return place_vertical(inp, measure);
    }
    let s = inp.scale;
    let row_h = inp.row_h;
    let pad = px(theme::TAB_PAD_DIP, s);
    let min_w = px(theme::TAB_MIN_W_DIP, s);
    let max_w = px(theme::TAB_MAX_W_DIP, s).max(min_w);
    let btn_w = px(theme::TAB_BUTTON_W_DIP, s);
    let icon = px(theme::TAB_ICON_DIP, s);
    let gap = px(theme::TAB_GAP_DIP, s);
    let scroll_w = px(theme::TAB_SCROLL_W_DIP, s);
    let n = inp.tabs.len();

    let icon_part = if inp.opts.icon { icon + gap } else { 0 };
    let close_part = if inp.opts.close_button == CloseButton::None {
        0
    } else {
        gap + icon
    };
    let mut widths: Vec<i32> = (0..n)
        .map(|i| (2 * pad + icon_part + close_part + inp.text_w[i]).clamp(min_w, max_w))
        .collect();
    if inp.opts.same_width {
        let widest = widths.iter().copied().max().unwrap_or(0);
        widths.iter_mut().for_each(|w| *w = widest);
    }

    // 右端のボタン(1 段目の右端)
    let width = inp.area.w.max(0);
    let origin_y = inp.area.y;
    let end = Rect::new((width - btn_w).max(0), origin_y, btn_w, row_h);
    let list = Rect::new((width - 2 * btn_w).max(0), origin_y, btn_w, row_h);
    let area_w = (width - 2 * btn_w).max(0);

    // 1 段に収まるか。収まらない場合、多段なら折り返し、単段ならスクロールボタンを表示する
    let total: i32 = widths.iter().sum();
    let scrolling = !inp.opts.multi_line && total > area_w;
    let tabs_w = if scrolling {
        (area_w - 2 * scroll_w).max(0)
    } else {
        area_w
    };

    // 先頭に見えるタブ(送りのとき)
    let mut first = if scrolling {
        inp.first.min(n.saturating_sub(1))
    } else {
        0
    };
    // 先頭 `from` から並べたとき、最後に見えるタブの番号(先頭だけは、広すぎても入れる)
    let last_visible = |from: usize| -> usize {
        let mut x = 0;
        let mut last = from;
        for (i, w) in widths.iter().enumerate().skip(from) {
            if i > from && x + w > tabs_w {
                break;
            }
            x += (*w).min(tabs_w.max(1));
            last = i;
        }
        last
    };
    if scrolling && let Some(c) = inp.snap_to.filter(|&c| c < n) {
        if c < first {
            first = c;
        } else {
            while first < c && last_visible(first) < c {
                first += 1;
            }
        }
    }

    let mut placed = Placed {
        band: Rect::new(0, origin_y, width, row_h),
        rows: 1,
        list,
        end,
        first,
        ..Placed::default()
    };
    let make = |index: usize, x: i32, row: usize, w: i32| -> PlacedTab {
        let y = origin_y + i32::try_from(row).unwrap_or(i32::MAX) * row_h;
        place_tab(inp, measure, index, Rect::new(x, y, w, row_h))
    };

    if inp.opts.multi_line {
        let (mut x, mut row) = (0, 0usize);
        for (i, w) in widths.iter().enumerate() {
            let w = (*w).min(area_w.max(1));
            if x > 0 && x + w > area_w {
                row += 1;
                x = 0;
            }
            placed.tabs.push(make(i, x, row, w));
            x += w;
        }
        placed.rows = row + 1;
        placed.band.h = i32::try_from(placed.rows).unwrap_or(i32::MAX) * row_h;
    } else {
        let mut x = 0;
        let last = if scrolling {
            last_visible(first)
        } else {
            n.saturating_sub(1)
        };
        if n > 0 {
            for (i, w) in widths.iter().enumerate().take(last + 1).skip(first) {
                let w = (*w).min(tabs_w.max(1));
                placed.tabs.push(make(i, x, 0, w));
                x += w;
            }
        }
        if scrolling {
            placed.prev = Some(Rect::new(tabs_w, origin_y, scroll_w, row_h));
            placed.next = Some(Rect::new(tabs_w + scroll_w, origin_y, scroll_w, row_h));
            placed.can_prev = first > 0;
            placed.can_next = last + 1 < n;
        }
    }
    placed
}

/// タブバーの状態
#[derive(Clone, Debug)]
pub struct TabBar {
    opts: TabBarOptions,
    tabs: Vec<TabItem>,
    current: Option<usize>,
    /// タブごとの文字の幅(`text_scale` の表示スケールで測ったもの)
    text_w: Vec<i32>,
    text_scale: f64,
    text_stale: bool,
    /// 前に置いたときの帯の領域(`PlaceInput::area` と同じ)
    area: Rect,
    scale: f64,
    /// タブのフォントの高さ(物理ピクセル。0 は未指定で、OS の UI フォント高さに収まる 1 段の高さ)
    font_h: i32,
    /// スクロールで先頭に見せるタブ
    first: usize,
    /// 次に置くとき、今のタブを見える範囲に入れる
    snap: bool,
    placed: Placed,
    /// `placed` が今の入力に合っている
    laid: bool,
    hover: Option<TabHit>,
    pressed: Option<TabHit>,
    /// タブを押してから離すまでのドラッグの状態(距離を超えるまでは、ただの押下)
    drag: Option<TabDrag>,
}

/// タブのドラッグの状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TabDrag {
    /// つかんだタブ
    tab: usize,
    /// 押した点
    start: (i32, i32),
    /// つかんだ所(タブの左上から)
    grab: (i32, i32),
    /// ドラッグを始める距離を超えたか
    active: bool,
    /// このタブバー上のドロップ挿入位置(タブの前の番号 0..=タブ数)
    slot: Option<usize>,
}

/// ドラッグを終えた(ボタンを離した)結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DragEnd {
    /// つかんだタブ
    pub tab: usize,
    /// ドラッグを始める距離を超えて動かしたか(偽なら、ただのクリック)
    pub moved: bool,
    /// 離した点がこのタブバーの上のとき、入る位置(タブの前の番号 0..=タブの数)
    pub slot: Option<usize>,
    /// つかんだ所(タブの左上から)
    pub grab: (i32, i32),
    /// 先頭タブの左上(つかんだ所を、新しいタブバーの先頭タブの上に置くときの基準。タブが無ければ帯の左上)
    pub first_tab: (i32, i32),
}

impl Default for TabBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TabBar {
    pub fn new() -> Self {
        Self {
            opts: TabBarOptions::default(),
            tabs: Vec::new(),
            current: None,
            text_w: Vec::new(),
            text_scale: 0.0,
            text_stale: true,
            area: Rect::new(0, 0, 0, 0),
            scale: 1.0,
            font_h: 0,
            first: 0,
            snap: false,
            placed: Placed::default(),
            laid: false,
            hover: None,
            pressed: None,
            drag: None,
        }
    }

    pub fn options(&self) -> &TabBarOptions {
        &self.opts
    }

    /// 設定を替える。変わったら true
    pub fn set_options(&mut self, opts: TabBarOptions) -> bool {
        if self.opts == opts {
            return false;
        }
        self.opts = opts;
        self.laid = false;
        true
    }

    /// タブのフォントの高さ(物理ピクセル。0 は未指定)を設定する。1 段の高さが変わるなら true(再配置が必要)
    pub fn set_font_height(&mut self, font_h: i32) -> bool {
        let font_h = font_h.max(0);
        if self.font_h == font_h {
            return false;
        }
        let before = self.row_h();
        self.font_h = font_h;
        self.laid = false;
        before != self.row_h()
    }

    /// 文字幅を再計測する(タブのフォントが変わったとき)。次の再配置で計測する
    pub fn invalidate_text(&mut self) {
        self.text_stale = true;
        self.laid = false;
    }

    /// 1 段の高さ(物理ピクセル)
    fn row_h(&self) -> i32 {
        tab_row_height_for(self.scale, self.font_h)
    }

    /// タブの並びと今のタブを替える。変わったら true(置き直しが要る)
    pub fn set_tabs(&mut self, tabs: &[TabItem], current: Option<usize>) -> bool {
        if self.tabs == tabs && self.current == current {
            return false;
        }
        let same_texts = self.tabs.len() == tabs.len()
            && self.tabs.iter().zip(tabs).all(|(a, b)| a.text == b.text);
        if !same_texts {
            self.text_stale = true;
        }
        if self.current != current || self.tabs.len() != tabs.len() {
            self.snap = true;
        }
        self.tabs = tabs.to_vec();
        self.current = current;
        self.laid = false;
        // 無くなったタブの状態は捨てる
        if self.hover.is_some_and(|h| !self.hit_exists(h)) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|h| !self.hit_exists(h)) {
            self.pressed = None;
        }
        true
    }

    /// その番号のタブがあるか(ボタンは常にある)
    fn hit_exists(&self, hit: TabHit) -> bool {
        match hit {
            TabHit::Tab(i) | TabHit::TabClose(i) => i < self.tabs.len(),
            _ => true,
        }
    }

    pub fn count(&self) -> usize {
        self.tabs.len()
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// 幅・表示スケール・帯の上端の y が変わっていたら、置き直す。`measure` は文字列の幅(物理ピクセル)。
    /// 置き直したら true
    pub fn layout(
        &mut self,
        width: i32,
        scale: f64,
        origin_y: i32,
        measure: &dyn Fn(&str) -> i32,
    ) -> bool {
        self.layout_in(Rect::new(0, origin_y, width, 0), scale, measure)
    }

    /// `layout` の、帯の領域を四角で渡す版。縦に並べるときは、この四角いっぱいに置く
    /// (横に並べるときは、x・高さは使わない)。置き直したら true
    pub fn layout_in(&mut self, area: Rect, scale: f64, measure: &dyn Fn(&str) -> i32) -> bool {
        if self.laid && self.area == area && self.scale == scale && !self.text_stale {
            return false;
        }
        if self.text_stale || self.text_scale != scale {
            self.text_w = self.tabs.iter().map(|t| measure(&t.text)).collect();
            self.text_scale = scale;
            self.text_stale = false;
        }
        self.area = area;
        self.scale = scale;
        let snap_to = std::mem::take(&mut self.snap)
            .then_some(self.current)
            .flatten();
        self.placed = place(
            &PlaceInput {
                opts: &self.opts,
                tabs: &self.tabs,
                text_w: &self.text_w,
                area,
                scale,
                row_h: self.row_h(),
                first: self.first,
                snap_to,
            },
            measure,
        );
        self.first = self.placed.first;
        self.laid = true;
        // 置き直しで消えた・動いたタブの状態は、位置で決め直すまで捨てる
        if self
            .hover
            .is_some_and(|h| self.rect_of(h).is_none() && h != TabHit::Blank)
        {
            self.hover = None;
        }
        true
    }

    /// 帯の高さ(物理ピクセル。段の数だけ増える)。まだ置いていなければ 1 段
    pub fn height(&self) -> i32 {
        if self.laid {
            self.placed.band.h
        } else {
            self.row_h()
        }
    }

    /// 帯の矩形
    pub fn band(&self) -> Rect {
        self.placed.band
    }

    /// 段の数
    pub fn rows(&self) -> usize {
        self.placed.rows
    }

    /// スクロールボタンを表示しているか
    pub fn scrolling(&self) -> bool {
        self.placed.prev.is_some()
    }

    /// 前・次へスクロールできるか
    pub fn can_scroll(&self) -> (bool, bool) {
        (self.placed.can_prev, self.placed.can_next)
    }

    /// 表示範囲を 1 タブずつスクロールする(`forward` なら次へ)。動いたら true(再配置が必要)
    pub fn scroll(&mut self, forward: bool) -> bool {
        let (can_prev, can_next) = self.can_scroll();
        if forward && can_next {
            self.first += 1;
        } else if !forward && can_prev {
            self.first -= 1;
        } else {
            return false;
        }
        self.laid = false;
        true
    }

    /// 表示中のタブの矩形(スクロールで隠れているタブは None)
    pub fn tab_rect(&self, index: usize) -> Option<Rect> {
        self.placed
            .tabs
            .iter()
            .find(|t| t.index == index)
            .map(|t| t.rect)
    }

    /// 当たる所の矩形(ツールチップの範囲)。出していない所は None
    pub fn rect_of(&self, hit: TabHit) -> Option<Rect> {
        match hit {
            TabHit::Tab(i) => self.tab_rect(i),
            TabHit::TabClose(i) => self
                .placed
                .tabs
                .iter()
                .find(|t| t.index == i)
                .and_then(|t| t.close),
            TabHit::List => Some(self.placed.list),
            TabHit::End => Some(self.placed.end),
            TabHit::ScrollPrev => self.placed.prev,
            TabHit::ScrollNext => self.placed.next,
            TabHit::Blank => None,
        }
    }

    /// そのタブの閉じるボタンを今出しているか
    fn close_visible(&self, index: usize) -> bool {
        match self.opts.close_button {
            CloseButton::None => false,
            CloseButton::Always => true,
            CloseButton::Auto => matches!(
                self.hover,
                Some(TabHit::Tab(i) | TabHit::TabClose(i)) if i == index
            ),
        }
    }

    /// 点が帯の中か
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.placed.band.contains_point(x, y)
    }

    /// 点 (x, y) に当たる所。帯の外は None
    pub fn hit(&self, x: i32, y: i32) -> Option<TabHit> {
        if !self.contains(x, y) {
            return None;
        }
        let p = &self.placed;
        if p.prev.is_some_and(|r| r.contains_point(x, y)) {
            return Some(TabHit::ScrollPrev);
        }
        if p.next.is_some_and(|r| r.contains_point(x, y)) {
            return Some(TabHit::ScrollNext);
        }
        if p.list.contains_point(x, y) {
            return Some(TabHit::List);
        }
        if p.end.contains_point(x, y) {
            return Some(TabHit::End);
        }
        for t in &p.tabs {
            if !t.rect.contains_point(x, y) {
                continue;
            }
            if t.close.is_some_and(|c| c.contains_point(x, y)) && self.close_visible(t.index) {
                return Some(TabHit::TabClose(t.index));
            }
            return Some(TabHit::Tab(t.index));
        }
        Some(TabHit::Blank)
    }

    pub fn hover(&self) -> Option<TabHit> {
        self.hover
    }

    pub fn pressed(&self) -> Option<TabHit> {
        self.pressed
    }

    /// ホバー中の箇所を直接指定する。変わったら true
    pub fn set_hover(&mut self, hover: Option<TabHit>) -> bool {
        let hover = hover.filter(|h| *h != TabHit::Blank);
        let changed = self.hover != hover;
        self.hover = hover;
        changed
    }

    /// マウスが (x, y) へ移動した。ホバー箇所が変わったら true(再描画が必要)
    pub fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        let hit = self.hit(x, y);
        self.set_hover(hit)
    }

    /// マウスがウィンドウ外へ出た。押下中は押下状態を維持する
    pub fn mouse_leave(&mut self) -> bool {
        if self.pressed.is_some() {
            return false;
        }
        self.set_hover(None)
    }

    /// 左ボタンを (x, y) で押した
    pub fn mouse_down(&mut self, x: i32, y: i32) -> TabPress {
        let Some(hit) = self.hit(x, y) else {
            return TabPress::Outside;
        };
        // 無効なスクロールボタンは押下不可
        let dead_scroll = match hit {
            TabHit::ScrollPrev => !self.placed.can_prev,
            TabHit::ScrollNext => !self.placed.can_next,
            _ => false,
        };
        if dead_scroll {
            return TabPress::Dead;
        }
        if hit == TabHit::Blank {
            return TabPress::Blank;
        }
        self.pressed = Some(hit);
        self.hover = Some(hit);
        // タブの本体を押したら、ドラッグの候補にする
        self.drag = match hit {
            TabHit::Tab(i) => self.tab_rect(i).map(|r| TabDrag {
                tab: i,
                start: (x, y),
                grab: (x - r.x, y - r.y),
                active: false,
                slot: None,
            }),
            _ => None,
        };
        TabPress::Press(hit)
    }

    /// 点 (x, y) にタブを入れるときの位置(タブの前の番号 0..=タブ数。段があれば、その段のタブの中点で決める)。
    /// 帯の外・右端と送りのボタンの上は None
    pub fn drop_slot(&self, x: i32, y: i32) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        let p = &self.placed;
        let on_button = [Some(p.list), Some(p.end), p.prev, p.next]
            .into_iter()
            .flatten()
            .any(|r| r.contains_point(x, y));
        if on_button {
            return None;
        }
        if p.tabs.is_empty() {
            return Some(0);
        }
        // 縦に並べるときは、タブの中点(縦)で決める。最後のタブより下は、その後ろ
        if self.opts.side.is_vertical() {
            return p
                .tabs
                .iter()
                .find(|t| y < t.rect.y + t.rect.h / 2)
                .map(|t| t.index)
                .or_else(|| p.tabs.last().map(|t| t.index + 1));
        }
        let row_h = self.row_h().max(1);
        let rows = i32::try_from(p.rows.max(1)).unwrap_or(i32::MAX);
        let row = ((y - p.band.y) / row_h).clamp(0, rows - 1);
        let in_row: Vec<&PlacedTab> = p
            .tabs
            .iter()
            .filter(|t| (t.rect.y - p.band.y) / row_h == row)
            .collect();
        let Some(last) = in_row.last() else {
            return p.tabs.last().map(|t| t.index + 1);
        };
        for t in &in_row {
            if x < t.rect.x + t.rect.w / 2 {
                return Some(t.index);
            }
        }
        Some(last.index + 1)
    }

    /// ドラッグの途中か(始める距離を超えている)
    pub fn dragging(&self) -> bool {
        self.drag.is_some_and(|d| d.active)
    }

    /// マウスが (x, y) へ移動した。開始閾値 `threshold`(幅・高さ)を超えたらドラッグを開始し、挿入位置を更新する。
    /// 挿入位置が変わったかドラッグが開始されたら true(再描画が必要)
    pub fn drag_move(&mut self, x: i32, y: i32, threshold: (i32, i32)) -> bool {
        let Some(mut d) = self.drag else {
            return false;
        };
        if !d.active {
            let (dx, dy) = ((x - d.start.0).abs(), (y - d.start.1).abs());
            if dx < threshold.0.max(1) && dy < threshold.1.max(1) {
                return false;
            }
            d.active = true;
        }
        let slot = self.drop_slot(x, y);
        let changed = !self.drag.is_some_and(|old| old.active) || d.slot != slot;
        d.slot = slot;
        self.drag = Some(d);
        changed
    }

    /// ドラッグを終える(ボタンを離した)。離した点 (x, y) がこのタブバーの上なら、入る位置を返す。つかんでいなければ None
    pub fn end_drag(&mut self, x: i32, y: i32) -> Option<DragEnd> {
        let d = self.drag.take()?;
        Some(DragEnd {
            tab: d.tab,
            moved: d.active,
            slot: self.drop_slot(x, y),
            grab: d.grab,
            first_tab: self
                .placed
                .tabs
                .first()
                .map_or((self.placed.band.x, self.placed.band.y), |t| {
                    (t.rect.x, t.rect.y)
                }),
        })
    }

    /// ドラッグをやめる(Esc など)。ドラッグの途中だったら true
    pub fn cancel_drag(&mut self) -> bool {
        self.pressed = None;
        self.drag.take().is_some_and(|d| d.active)
    }

    /// 左ボタンを (x, y) で離した。押下時と同じ箇所ならそれを返す(外なら None)。
    /// 押下状態は解除し、ホバー箇所は離した位置で再判定する
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Option<TabHit> {
        let pressed = self.pressed.take()?;
        let over = self.hit(x, y);
        self.hover = over.filter(|h| *h != TabHit::Blank);
        (over == Some(pressed)).then_some(pressed)
    }

    /// 押下状態を解除する(マウスキャプチャが外れたとき)
    pub fn cancel_press(&mut self) -> bool {
        self.drag = None;
        self.pressed.take().is_some()
    }

    /// 帯の描画命令
    pub fn draw(&self, items: &mut Vec<DrawItem>, pal: &Palette) {
        let p = &self.placed;
        let band = p.band;
        if band.w <= 0 || band.h <= 0 {
            return;
        }
        let s = self.scale;
        let line = px(theme::TAB_BORDER_DIP, s).min(band.h);
        let row_h = self.row_h();
        let side = self.opts.side;
        let vertical = side.is_vertical();
        fill(items, band, pal.tab_bar.bg);
        // 本文側の線
        let edge = match side {
            TabBarSide::Bottom => Rect::new(band.x, band.y, band.w, line),
            TabBarSide::Top => Rect::new(band.x, band.bottom() - line, band.w, line),
            TabBarSide::Left => Rect::new(band.right() - line, band.y, line, band.h),
            TabBarSide::Right => Rect::new(band.x, band.y, line, band.h),
        };
        fill(items, edge, pal.tab_separator.fg);

        let radius = (theme::TAB_RADIUS_DIP * s.max(0.1)) as f32;
        let glyph = px(theme::TAB_GLYPH_DIP, s);
        let inset = px(theme::TAB_SEPARATOR_INSET_DIP, s);
        let hovered_tab = match self.hover {
            Some(TabHit::Tab(i) | TabHit::TabClose(i)) => Some(i),
            _ => None,
        };
        // 本文側の線を避けた、タブの塗りの矩形
        let body = |r: Rect| -> Rect {
            match side {
                TabBarSide::Bottom => Rect::new(r.x, r.y + line, r.w, r.h - line),
                TabBarSide::Top => Rect::new(r.x, r.y, r.w, r.h - line),
                TabBarSide::Left => Rect::new(r.x, r.y, r.w - line, r.h),
                TabBarSide::Right => Rect::new(r.x + line, r.y, r.w - line, r.h),
            }
        };
        for (pos, t) in p.tabs.iter().enumerate() {
            let is_current = self.current == Some(t.index);
            let is_hover = hovered_tab == Some(t.index);
            let text_color = if is_current {
                fill(items, t.rect, pal.text.bg);
                pal.tab_current.fg
            } else if is_hover {
                fill(items, body(t.rect), pal.tab_hover.bg);
                pal.tab_hover.fg
            } else {
                pal.tab_bar.fg
            };
            // 区切りの線(次のタブとの間。今のタブの隣は引かない)
            let next_current = p.tabs.get(pos + 1).is_some_and(|n| {
                (vertical || n.rect.y == t.rect.y) && self.current == Some(n.index)
            });
            if !is_current && !next_current && !is_hover {
                let sep = if vertical {
                    // 縦のときは、タブの下の横線
                    Rect::new(
                        t.rect.x + inset,
                        t.rect.bottom() - 1,
                        (t.rect.w - 2 * inset).max(1),
                        1,
                    )
                } else {
                    Rect::new(
                        t.rect.right() - 1,
                        t.rect.y + inset,
                        1,
                        (row_h - 2 * inset).max(1),
                    )
                };
                fill(items, sep, pal.tab_separator.fg);
            }
            if let Some(r) = t.icon {
                match &self.tabs[t.index].icon {
                    TabIcon::File(ext) => items.push(DrawItem::FileIcon {
                        ext: ext.clone(),
                        x: r.x as f32,
                        y: r.y as f32,
                        size: r.w as f32,
                    }),
                    TabIcon::Glyph(ch) => items.push(DrawItem::Icon {
                        ch: *ch,
                        x: r.x as f32,
                        y: r.y as f32,
                        size: r.w as f32,
                        color: text_color,
                    }),
                }
            }
            if !t.label.is_empty() {
                items.push(DrawItem::UiText {
                    font: UiFont::Tabs,
                    x: t.label_x as f32,
                    y: t.rect.y as f32,
                    h: t.rect.h as f32,
                    text: t.label.clone(),
                    color: text_color,
                });
            }
            if let Some(c) = t.close.filter(|_| self.close_visible(t.index)) {
                if self.hover == Some(TabHit::TabClose(t.index)) {
                    push_back(items, c, radius, pal.tab_close_hover.bg);
                }
                push_glyph(items, c, theme::TAB_CLOSE_ICON, glyph, text_color, 0);
            }
        }

        // ドロップ挿入位置の印(タブ前の線)
        if let Some(d) = self.drag.filter(|d| d.active)
            && let Some(slot) = d.slot
        {
            let at = p
                .tabs
                .iter()
                .find(|t| t.index == slot)
                .map(|t| (t.rect.x, t.rect.y, t.rect))
                .or_else(|| {
                    p.tabs.iter().rev().find(|t| t.index + 1 == slot).map(|t| {
                        if vertical {
                            (t.rect.x, t.rect.bottom(), t.rect)
                        } else {
                            (t.rect.right(), t.rect.y, t.rect)
                        }
                    })
                });
            if let Some((mx, my, r)) = at {
                let w = px(2.0, s);
                let mark = if vertical {
                    // 縦のときは、タブの間の横線
                    Rect::new(mx, (my - w / 2).max(band.y), r.w, w)
                } else {
                    Rect::new((mx - w / 2).max(0), my, w, row_h)
                };
                fill(items, mark, pal.tab_drop_mark.fg);
            }
        }

        // 右端のボタン
        let button_color = pal.tab_bar.fg;
        for (hit, r) in [(TabHit::List, p.list), (TabHit::End, p.end)] {
            if self.hover == Some(hit) {
                push_back(
                    items,
                    inset_rect(r, px(3.0, s)),
                    radius,
                    pal.tab_close_hover.bg,
                );
            }
            match hit {
                TabHit::List => push_glyph(items, r, theme::TAB_LIST_ICON, glyph, button_color, 0),
                _ => match self.opts.end_button {
                    EndButton::CloseTab => {
                        push_glyph(items, r, theme::TAB_CLOSE_ICON, glyph, button_color, 0);
                    }
                    // × を 2 つ、左右にずらして重ねる
                    EndButton::QuitAll => {
                        let shift = px(3.0, s);
                        push_glyph(items, r, theme::TAB_CLOSE_ICON, glyph, button_color, -shift);
                        push_glyph(items, r, theme::TAB_CLOSE_ICON, glyph, button_color, shift);
                    }
                },
            }
        }
        // スクロールボタン(縦配置時は上・下)
        let (prev_icon, next_icon) = if vertical {
            (theme::TAB_SCROLL_UP_ICON, theme::TAB_SCROLL_DOWN_ICON)
        } else {
            (theme::TAB_SCROLL_PREV_ICON, theme::TAB_SCROLL_NEXT_ICON)
        };
        for (hit, rect, icon, enabled) in [
            (TabHit::ScrollPrev, p.prev, prev_icon, p.can_prev),
            (TabHit::ScrollNext, p.next, next_icon, p.can_next),
        ] {
            let Some(r) = rect else { continue };
            if enabled && self.hover == Some(hit) {
                push_back(
                    items,
                    inset_rect(r, px(3.0, s)),
                    radius,
                    pal.tab_close_hover.bg,
                );
            }
            let color = if enabled {
                button_color
            } else {
                pal.toolbar_icon_disabled.fg
            };
            push_glyph(items, r, icon, glyph, color, 0);
        }
    }
}

/// 矩形を四方から `by` だけ縮める
fn inset_rect(r: Rect, by: i32) -> Rect {
    Rect::new(
        r.x + by,
        r.y + by,
        (r.w - 2 * by).max(0),
        (r.h - 2 * by).max(0),
    )
}

/// 枠 `r` の中央(横は `shift` だけずらす)にアイコン用フォントの字形を描画する
fn push_glyph(items: &mut Vec<DrawItem>, r: Rect, ch: char, size: i32, color: Color, shift: i32) {
    items.push(DrawItem::Icon {
        ch,
        x: (r.x + (r.w - size) / 2 + shift) as f32,
        y: (r.y + (r.h - size) / 2) as f32,
        size: size as f32,
        color,
    });
}

fn push_back(items: &mut Vec<DrawItem>, r: Rect, radius: f32, color: Color) {
    items.push(DrawItem::RoundRect {
        x: r.x as f32,
        y: r.y as f32,
        w: r.w as f32,
        h: r.h as f32,
        radius,
        color,
    });
}

fn fill(items: &mut Vec<DrawItem>, r: Rect, color: Color) {
    if r.w > 0 && r.h > 0 {
        items.push(DrawItem::FillRect {
            x: r.x as f32,
            y: r.y as f32,
            w: r.w as f32,
            h: r.h as f32,
            color,
        });
    }
}

#[cfg(test)]
#[path = "../../../test/ui/unit/tabbar/tests.rs"]
mod tests;
