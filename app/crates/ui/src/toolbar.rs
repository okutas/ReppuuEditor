//! ツールバー。ボタン・区切り線の並びと表示スケールから位置を算出し、当たり判定、
//! ホバー・押下・チェック状態、描画命令を生成する。OS には依存しない(windows crate・winit は使わない)。
//!
//! ボタン番号は、ボタン(アイコンボタン・画像ボタン・テキストボタン)だけを左から 0 始まりで数えたもの
//! (区切り線・折り返し・入力欄は数えない)。
//! 実行するコマンド・名前・アイコンのコードポイント表は app が持ち、ここは番号とアイコン文字・表示文字列のみを扱う。
//!
//! 並びには 1 行入力欄(検索ボックス)も配置できる。中身(`TextField`)は app が持ち、
//! ここでは位置・当たり判定・描画命令のみを担当する。

use std::sync::Arc;

use reppuu_platform::{
    Color, DrawItem, ICON_DISABLED_OPACITY, ICON_FULL_OPACITY, ImageBuf, Palette, Rect, UiFont,
};

use crate::draw::{FieldLook, field_box};
use crate::field::TextField;
use crate::input::Env;
use crate::tabbar::fit_text;
use crate::theme::{self, Dims};

/// 並びの 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolbarItem {
    /// ボタン。アイコン用フォントの 1 文字
    Button(char),
    /// 画像ボタン。アイコン枠(`toolbar_icon_px` 四方)に収まる画像(透過付き)
    Image(Arc<ImageBuf>),
    /// テキストボタン。`label` は表示文字、`width` は幅(物理ピクセル。`toolbar_text_button` で算出)
    Text { label: String, width: i32 },
    /// ここで次の段に移る(折り返しの設定によらない)
    Break,
    /// 直前ボタンの右隣に付く▼部分(分割ボタン)。ボタン番号は増えない。
    /// 押下時は本体とは別動作(メニュー表示)を行う。直前がボタンでなければ無視する
    DropdownArrow,
    /// 区切りの縦線
    Separator,
    /// 1 行入力欄(右端に履歴▼付き)。`width` は▼を含む全体幅(物理ピクセル。`toolbar_field_width` で算出)。
    /// ボタン番号は増えない。並びの中に置けるのは 1 つ
    Field { width: i32 },
}

impl ToolbarItem {
    /// ボタンとして番号を持つか
    fn is_button(&self) -> bool {
        matches!(
            self,
            ToolbarItem::Button(_) | ToolbarItem::Image(_) | ToolbarItem::Text { .. }
        )
    }
}

/// 並びの中のボタンの数
fn button_count(items: &[ToolbarItem]) -> usize {
    items.iter().filter(|i| i.is_button()).count()
}

/// 名前 `name` のテキストボタン。幅は文字幅に左右余白を加え、上限を超える場合は末尾を「…」で省略する。
/// `measure` はボタン用フォント(`UiFont::Tabs`)で文字幅を計測する関数
pub fn toolbar_text_button(name: &str, scale: f64, measure: &dyn Fn(&str) -> i32) -> ToolbarItem {
    let pad = px(theme::TOOLBAR_TEXT_PAD_DIP, scale);
    let max = px(theme::TOOLBAR_TEXT_MAX_DIP, scale) - 2 * pad;
    let label = fit_text(name, max, measure);
    let width = measure(&label).min(max) + 2 * pad;
    ToolbarItem::Text { label, width }
}

/// 入力欄の中の、位置の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldHit {
    /// 文字を入れる部分
    Text,
    /// 右端の▼の部分(履歴の一覧を出す)
    Arrow,
}

/// 入力欄(▼を含む全体)の幅(物理ピクセル): 半角 `cols` 桁分の幅 + 枠・余白 + ▼部分の幅
pub fn toolbar_field_width(cols: u32, env: &Env) -> i32 {
    let d = Dims::new(env);
    i32::try_from(cols).unwrap_or(i32::MAX) * d.cw
        + 2 * (d.line + d.pad_x)
        + px(theme::TOOLBAR_ARROW_W_DIP, env.scale)
}

/// 表示スケールをかけた寸法(物理ピクセル。0 にならないよう 1 以上)
fn px(dip: f64, scale: f64) -> i32 {
    ((dip * scale.max(0.1)).round() as i32).max(1)
}

/// 立体ボタンの縁取り色(明るい線, 暗い線)。新規カラー項目は追加せず既存色から算出する:
/// 暗い線は `toolbar_border`、明るい線はライトでは白、ダークでは `toolbar` 背景を約 24% 明るくした色。
/// `dark` は背景が暗いテーマか
pub fn bevel_colors(pal: &Palette, dark: bool) -> (Color, Color) {
    let shade = pal.toolbar_border.fg;
    let light = if dark {
        let lift = |c: u8| (u16::from(c) + (255 - u16::from(c)) * 24 / 100) as u8;
        let bg = pal.toolbar.bg;
        Color::rgb(lift(bg.r), lift(bg.g), lift(bg.b))
    } else {
        Color::rgb(255, 255, 255)
    };
    (light, shade)
}

/// ボタンのアイコン枠の一辺(物理ピクセル)
pub fn toolbar_icon_px(scale: f64) -> i32 {
    px(theme::TOOLBAR_ICON_DIP, scale)
}

/// ツールバーの帯の高さ(物理ピクセル)
pub fn toolbar_height(scale: f64) -> i32 {
    px(theme::TOOLBAR_HEIGHT_DIP, scale)
}

/// 配置した結果
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Placed {
    /// ボタンごとの矩形(右端に収まらないボタンは None。▼の部分は含まない)
    buttons: Vec<Option<Rect>>,
    /// ボタンごとの▼の部分の矩形(▼を持たないボタン、右端に収まらないボタンは None)
    arrows: Vec<Option<Rect>>,
    /// 入力欄の矩形(▼を含む全体。無い・右端に収まらないときは None)
    field: Option<Rect>,
    /// 区切りの線の矩形(出すものだけ)
    separators: Vec<Rect>,
    /// 段の数(置く前は 0。置いたあとは 1 以上)
    rows: i32,
}

/// 並び `items` を、幅 `width`・表示スケール `scale` の帯に置く。
/// 右端に収まらないボタン(▼の部分が収まらなければボタンごと)・入力欄は、`wrap` が偽なら出さない。
/// 真なら次の段の左端から並べる(各段の高さは 1 段分)。
/// 折り返しは `wrap` によらず働く。ただし先頭・末尾と、続いた 2 つ目からは働かない。
/// 区切りは、段の先頭と終わりに来るものと、続いた 2 つ目からを出さない
fn place(items: &[ToolbarItem], width: i32, scale: f64, wrap: bool) -> Placed {
    let band = toolbar_height(scale);
    let button = px(theme::TOOLBAR_BUTTON_DIP, scale);
    let arrow_w = px(theme::TOOLBAR_ARROW_W_DIP, scale);
    let gap = px(theme::TOOLBAR_GAP_DIP, scale);
    let sep_gap = px(theme::TOOLBAR_SEPARATOR_GAP_DIP, scale);
    let sep_w = px(theme::TOOLBAR_SEPARATOR_W_DIP, scale);
    let sep_h = px(theme::TOOLBAR_SEPARATOR_H_DIP, scale);
    let margin = px(theme::TOOLBAR_MARGIN_DIP, scale);
    let mut x = margin;
    let mut row = 0;
    // 今の段に、置けた部品(ボタン・入力欄)があるか
    let mut row_has_button = false;
    // 今の段に、部品(収まらなかったものを含む)があったか
    let mut row_has_item = false;
    // 次の部品の前で、段を移る
    let mut pending_break = false;
    let mut after_button = false;
    let mut placed = Placed::default();
    // 区切りは、後ろの部品が見えると分かってから確定する
    let mut pending_sep: Option<Rect> = None;
    for (index, item) in items.iter().enumerate() {
        match item {
            ToolbarItem::Button(_)
            | ToolbarItem::Image(_)
            | ToolbarItem::Text { .. }
            | ToolbarItem::Field { .. } => {
                if pending_break {
                    pending_break = false;
                    row += 1;
                    x = margin;
                    row_has_button = false;
                    pending_sep = None;
                    after_button = false;
                }
                if after_button {
                    x += gap;
                }
                // 本体の幅と、すぐ後ろに▼の部分が続くか(ボタンだけ。ボタンの右隣に隙間なく置く)
                let body_w = match item {
                    ToolbarItem::Field { width } | ToolbarItem::Text { width, .. } => {
                        (*width).max(1)
                    }
                    _ => button,
                };
                let has_arrow =
                    item.is_button() && items.get(index + 1) == Some(&ToolbarItem::DropdownArrow);
                let total_w = body_w + if has_arrow { arrow_w } else { 0 };
                // 収まらない部品は、折り返すときは次の段の左端へ(段の先頭でも収まらないなら、出さない)
                if wrap && row_has_button && x + total_w > width {
                    row += 1;
                    x = margin;
                    row_has_button = false;
                    pending_sep = None;
                }
                let body = Rect::new(x, row * band + (band - button) / 2, body_w, button);
                let arrow = has_arrow.then(|| Rect::new(body.right(), body.y, arrow_w, body.h));
                let fits = x + total_w <= width;
                if fits && let Some(sep) = pending_sep.take() {
                    placed.separators.push(sep);
                }
                pending_sep = None;
                if matches!(item, ToolbarItem::Field { .. }) {
                    placed.field = fits.then_some(body);
                } else {
                    placed.buttons.push(fits.then_some(body));
                    placed.arrows.push(arrow.filter(|_| fits));
                }
                row_has_button |= fits;
                row_has_item = true;
                x += total_w;
                after_button = true;
            }
            // ▼の部分は、直前のボタンの位置を決めるときに置いた
            ToolbarItem::DropdownArrow => {}
            // 部品を置いた後ろの折り返しだけが働く(続いた折り返しは 1 回)
            ToolbarItem::Break => pending_break = row_has_item,
            ToolbarItem::Separator => {
                // 段の先頭の区切りと、続いた区切りの 2 つ目からは出さない
                if !row_has_button || pending_break || pending_sep.is_some() {
                    continue;
                }
                x += sep_gap;
                pending_sep = Some(Rect::new(x, row * band + (band - sep_h) / 2, sep_w, sep_h));
                x += sep_w + sep_gap;
                after_button = false;
            }
        }
    }
    placed.rows = row + 1;
    placed
}

/// ツールバーの帯の高さ(物理ピクセル)。段の数 × 1 段の高さ。段の数は、幅・表示スケール・折り返しで決まる
/// (置く前でも、ジオメトリが同じ値を使えるように)
pub fn toolbar_band_height(items: &[ToolbarItem], width: i32, scale: f64, wrap: bool) -> i32 {
    if !wrap && !items.contains(&ToolbarItem::Break) {
        return toolbar_height(scale);
    }
    place(items, width, scale, wrap).rows.max(1) * toolbar_height(scale)
}

/// ツールバーの状態
#[derive(Clone, Debug)]
pub struct Toolbar {
    items: Vec<ToolbarItem>,
    scale: f64,
    width: i32,
    /// 収まらないボタンを次の段へ送るか
    wrap: bool,
    /// ボタンを平らに描くか(偽は立体)
    flat: bool,
    placed: Placed,
    /// 各ボタンの有効状態(グレーアウトでないか)
    enabled: Vec<bool>,
    /// 各ボタンのチェック状態(押下時と同じ見た目にする)
    checked: Vec<bool>,
    /// ホバー中のボタン(無効化されたボタンも含む)
    hover: Option<usize>,
    /// 乗っているのが、`hover` のボタンの▼の部分か(false なら本体)
    hover_arrow: bool,
    /// 左ボタンを押下中のボタン(有効なボタンの本体の部分のみ)
    pressed: Option<usize>,
    /// ▼の部分を押して、メニューを出している間のボタン
    arrow_open: Option<usize>,
    /// ホバー中の入力欄の部位
    hover_field: Option<FieldHit>,
}

/// マウスのボタンを押したときの結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarPress {
    /// バーの外(ツールバーでは扱わない)
    Outside,
    /// バー内だが押せるボタンではない(隙間・区切り線・無効ボタン)。何もしない
    Dead,
    /// ボタンを押下した(離したときに同じボタン上ならコマンドを実行する。マウスをキャプチャする)
    Button(usize),
    /// ボタンの▼部分を押下した(メニューを表示する。マウスはキャプチャしない。メニュー閉鎖時に `close_arrow` を呼ぶ)
    Arrow(usize),
    /// 入力欄の中を押した(ボタンの押した状態にはならない。欄の扱いは呼び出し側)
    Field(FieldHit),
}

impl Toolbar {
    pub fn new(items: &[ToolbarItem]) -> Self {
        let buttons = button_count(items);
        Self {
            items: items.to_vec(),
            scale: 1.0,
            width: 0,
            wrap: false,
            flat: true,
            placed: Placed::default(),
            enabled: vec![true; buttons],
            checked: vec![false; buttons],
            hover: None,
            hover_arrow: false,
            pressed: None,
            arrow_open: None,
            hover_field: None,
        }
    }

    /// 項目並びを入れ替える(変更なしなら何もしない。変更したら true)。ボタン数が同じなら
    /// 無効状態とホバー・押下状態は維持する。再配置は次の `layout` で行う
    pub fn set_items(&mut self, items: &[ToolbarItem]) -> bool {
        if self.items == items {
            return false;
        }
        let buttons = button_count(items);
        self.items = items.to_vec();
        self.enabled.resize(buttons, true);
        self.checked.resize(buttons, false);
        self.placed = Placed::default();
        true
    }

    /// 帯の高さ(物理ピクセル。段の数 × 1 段の高さ)
    pub fn height(&self) -> i32 {
        self.placed.rows.max(1) * toolbar_height(self.scale)
    }

    /// 並びを、幅 `width`・表示スケール `scale`・折り返し `wrap` で置いたときの帯の高さ(置く前でも求まる)
    pub fn band_height(&self, width: i32, scale: f64, wrap: bool) -> i32 {
        toolbar_band_height(&self.items, width, scale, wrap)
    }

    /// ボタンをフラット描画にするかを設定する。変わったら true(再描画が必要)
    pub fn set_flat(&mut self, flat: bool) -> bool {
        let changed = self.flat != flat;
        self.flat = flat;
        changed
    }

    /// 帯の矩形(ウィンドウの上端、横いっぱい)
    pub fn band(&self) -> Rect {
        Rect::new(0, 0, self.width.max(0), self.height())
    }

    /// 幅・表示スケール・折り返しが変わったら置き直す。変わったら true
    pub fn layout(&mut self, width: i32, scale: f64, wrap: bool) -> bool {
        // `rows` が 0 なのは、置く前(ボタンの無い並びは、ボタンの数では見分けられない)
        if self.placed.rows > 0
            && self.placed.buttons.len() == self.enabled.len()
            && self.width == width
            && self.scale == scale
            && self.wrap == wrap
        {
            return false;
        }
        self.width = width;
        self.scale = scale;
        self.wrap = wrap;
        self.placed = place(&self.items, width, scale, wrap);
        // 見えなくなったボタンの状態は捨てる
        if self.hover.is_some_and(|i| self.button_rect(i).is_none()) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|i| self.button_rect(i).is_none()) {
            self.pressed = None;
        }
        if self
            .arrow_open
            .is_some_and(|i| self.arrow_rect(i).is_none())
        {
            self.arrow_open = None;
        }
        if self.placed.field.is_none() {
            self.hover_field = None;
        }
        true
    }

    // ---- 入力欄 ----

    /// 入力欄の矩形(▼を含む全体。無い・右端に収まらないときは None)
    pub fn field_rect(&self) -> Option<Rect> {
        self.placed.field
    }

    /// 入力欄の右端の▼の部分の矩形
    pub fn field_arrow_rect(&self) -> Option<Rect> {
        let whole = self.placed.field?;
        let w = px(theme::TOOLBAR_ARROW_W_DIP, self.scale).min(whole.w);
        Some(Rect::new(whole.right() - w, whole.y, w, whole.h))
    }

    /// 点 (x, y) にある入力欄の部分
    pub fn hit_field(&self, x: i32, y: i32) -> Option<FieldHit> {
        self.placed.field.filter(|r| r.contains_point(x, y))?;
        let on_arrow = self
            .field_arrow_rect()
            .is_some_and(|a| a.contains_point(x, y));
        Some(if on_arrow {
            FieldHit::Arrow
        } else {
            FieldHit::Text
        })
    }

    /// ホバー中の入力欄の部位
    pub fn hover_field(&self) -> Option<FieldHit> {
        self.hover_field
    }

    /// 入力欄の文字を置く範囲(枠の内側。▼部分を含まない。行の高さは `env` が持つ行の高さで、欄の上下中央)
    pub fn field_inner(&self, env: &Env) -> Option<Rect> {
        let whole = self.placed.field?;
        let arrow = self.field_arrow_rect()?;
        let d = Dims::new(env);
        let inset = d.line + d.pad_x;
        Some(Rect::new(
            whole.x + inset,
            whole.y + (whole.h - d.lh) / 2,
            (arrow.x - whole.x - 2 * inset).max(1),
            d.lh,
        ))
    }

    /// 入力欄のキャレット矩形(物理ピクセル。IME 候補ウィンドウの位置決めに使う)。未配置なら None
    pub fn field_caret_rect(&self, env: &Env, field: &TextField) -> Option<Rect> {
        let inner = self.field_inner(env)?;
        let d = Dims::new(env);
        Some(Rect::new(
            inner.x + field.caret_x(env, inner.w),
            inner.y,
            d.caret_w,
            d.lh,
        ))
    }

    /// 入力欄内の x(ウィンドウ座標)に近い文字境界へキャレットを置く(`extend` なら選択を広げる)。置いたら true
    pub fn click_field(&self, env: &Env, field: &mut TextField, x: i32, extend: bool) -> bool {
        let Some(inner) = self.field_inner(env) else {
            return false;
        };
        field.click_at(env, x - inner.x, inner.w, extend);
        true
    }

    /// キャレットが見えるよう横スクロール位置を調整する(欄の内容・サイズ・位置が変わったとき)
    pub fn sync_field_scroll(&self, env: &Env, field: &mut TextField) {
        if let Some(inner) = self.field_inner(env) {
            field.sync_scroll(env, inner.w);
        }
    }

    /// 乗っている入力欄の部分を決める。変わったら true
    fn set_hover_field(&mut self, part: Option<FieldHit>) -> bool {
        let changed = self.hover_field != part;
        self.hover_field = part;
        changed
    }

    /// ボタン `index` の矩形(右端に収まらず出さないボタンは None。▼の部分は含まない)
    pub fn button_rect(&self, index: usize) -> Option<Rect> {
        self.placed.buttons.get(index).copied().flatten()
    }

    /// ボタン `index` の▼の部分の矩形(▼を持たない・出していないボタンは None)
    pub fn arrow_rect(&self, index: usize) -> Option<Rect> {
        self.placed.arrows.get(index).copied().flatten()
    }

    /// ボタン `index` の全体の矩形(▼の部分があれば、それを含む。ツールチップの範囲に使う)
    pub fn full_rect(&self, index: usize) -> Option<Rect> {
        let body = self.button_rect(index)?;
        Some(match self.arrow_rect(index) {
            Some(a) => Rect::new(body.x, body.y, a.right() - body.x, body.h),
            None => body,
        })
    }

    /// 点 (x, y) にあるボタンの番号(帯の中の、見えているボタンの本体の部分)
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.placed
            .buttons
            .iter()
            .position(|r| r.is_some_and(|r| r.contains_point(x, y)))
    }

    /// 点 (x, y) にあるボタンの▼の部分のボタンの番号
    pub fn hit_arrow(&self, x: i32, y: i32) -> Option<usize> {
        self.placed
            .arrows
            .iter()
            .position(|r| r.is_some_and(|r| r.contains_point(x, y)))
    }

    /// 点 (x, y) にあるボタンの番号と、▼の部分か(false なら本体)
    fn hit_part(&self, x: i32, y: i32) -> Option<(usize, bool)> {
        self.hit(x, y)
            .map(|i| (i, false))
            .or_else(|| self.hit_arrow(x, y).map(|i| (i, true)))
    }

    /// 点 (x, y) が帯の中か
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.band().contains_point(x, y)
    }

    /// 各ボタンの有効/無効(グレーアウト)を一括変更する。`enabled[i]` がボタン i。変わったら true
    pub fn set_enabled(&mut self, enabled: &[bool]) -> bool {
        let mut next = self.enabled.clone();
        for (slot, &v) in next.iter_mut().zip(enabled) {
            *slot = v;
        }
        if next == self.enabled {
            return false;
        }
        self.enabled = next;
        // 灰色になったボタンは押せない
        if self.pressed.is_some_and(|i| !self.is_enabled(i)) {
            self.pressed = None;
        }
        true
    }

    /// 各ボタンのチェック状態を一括変更する。`checked[i]` がボタン i。変わったら true
    pub fn set_checked(&mut self, checked: &[bool]) -> bool {
        let mut next = self.checked.clone();
        for (slot, &v) in next.iter_mut().zip(checked) {
            *slot = v;
        }
        let changed = next != self.checked;
        self.checked = next;
        changed
    }

    pub fn is_enabled(&self, index: usize) -> bool {
        self.enabled.get(index).copied().unwrap_or(false)
    }

    /// マウスが乗っているボタン
    pub fn hover(&self) -> Option<usize> {
        self.hover
    }

    /// 左ボタンを押しているボタン
    pub fn pressed(&self) -> Option<usize> {
        self.pressed
    }

    /// 乗っているボタン(本体の部分)を直接決める。変わったら true
    pub fn set_hover(&mut self, hover: Option<usize>) -> bool {
        self.set_hover_part(hover.map(|i| (i, false)))
    }

    /// 乗っているボタンと、▼の部分かを決める。変わったら true
    fn set_hover_part(&mut self, part: Option<(usize, bool)>) -> bool {
        let part = part.filter(|&(i, _)| self.button_rect(i).is_some());
        let (hover, arrow) = part.map_or((None, false), |(i, a)| (Some(i), a));
        let changed = self.hover != hover || self.hover_arrow != arrow;
        self.hover = hover;
        self.hover_arrow = arrow;
        changed
    }

    /// マウスが (x, y) へ移動した。ホバー中のボタンまたは部位が変わったら true(再描画が必要)
    pub fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        let part = if self.contains(x, y) || self.pressed.is_some() {
            self.hit_part(x, y)
        } else {
            None
        };
        // 乗せたボタンと欄の部分の、どちらが変わっても描き直す(| は両方を決めるため)
        self.set_hover_part(part) | self.set_hover_field(self.hit_field(x, y))
    }

    /// マウスがウィンドウ外へ出た。押下中は押下状態を維持する(マウスキャプチャ中のため離した位置で確定する)
    pub fn mouse_leave(&mut self) -> bool {
        if self.pressed.is_some() {
            return false;
        }
        self.set_hover(None) | self.set_hover_field(None)
    }

    /// 左ボタンを (x, y) で押した
    pub fn mouse_down(&mut self, x: i32, y: i32) -> ToolbarPress {
        if !self.contains(x, y) {
            return ToolbarPress::Outside;
        }
        // ▼の部分: 押した時点でメニューを出す(離すのを待たない。OS のドロップダウンのボタンと同じ)
        if let Some(i) = self.hit_arrow(x, y) {
            if !self.is_enabled(i) {
                return ToolbarPress::Dead;
            }
            self.arrow_open = Some(i);
            self.hover = Some(i);
            self.hover_arrow = true;
            return ToolbarPress::Arrow(i);
        }
        // 入力欄: ボタンの押した・乗せた状態にはしない
        if let Some(part) = self.hit_field(x, y) {
            return ToolbarPress::Field(part);
        }
        match self.hit(x, y).filter(|&i| self.is_enabled(i)) {
            Some(i) => {
                self.pressed = Some(i);
                self.hover = Some(i);
                self.hover_arrow = false;
                ToolbarPress::Button(i)
            }
            None => ToolbarPress::Dead,
        }
    }

    /// 左ボタンを (x, y) で離した。押下時と同じボタン上ならその番号を返す(外なら None)。
    /// 押下状態は解除し、ホバー中のボタンは離した位置で再判定する
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Option<usize> {
        let pressed = self.pressed.take()?;
        let over = self.hit(x, y);
        self.hover_arrow = false;
        self.hover = over.filter(|_| self.contains(x, y));
        (over == Some(pressed) && self.is_enabled(pressed)).then_some(pressed)
    }

    /// 押下状態を解除する(マウスキャプチャが外れたとき)
    pub fn cancel_press(&mut self) -> bool {
        self.pressed.take().is_some()
    }

    /// ▼部分のメニューが閉じた。押下色を消し、ホバー中のボタンを (x, y) で再判定する。変わったら true
    pub fn close_arrow(&mut self, x: i32, y: i32) -> bool {
        let was_open = self.arrow_open.take().is_some();
        let part = self.contains(x, y).then(|| self.hit_part(x, y)).flatten();
        self.set_hover_part(part) | self.set_hover_field(self.hit_field(x, y)) || was_open
    }

    /// ▼の部分のメニューを出している間のボタン
    pub fn arrow_open(&self) -> Option<usize> {
        self.arrow_open
    }

    /// 押した色で描くか(押しているボタンの本体の上にマウスがあるとき)
    fn is_pressed_look(&self, index: usize) -> bool {
        self.pressed == Some(index) && self.hover == Some(index) && !self.hover_arrow
    }

    /// 帯の描画命令。`dark` は、背景が暗いテーマか(立体のボタンの明るい線の色を決める)
    pub fn draw(&self, items: &mut Vec<DrawItem>, pal: &Palette, dark: bool) {
        let scale = self.scale;
        let band = self.band();
        if band.w <= 0 || band.h <= 0 {
            return;
        }
        fill(items, band, pal.toolbar.bg);
        let line = px(theme::TOOLBAR_BORDER_DIP, scale).min(band.h);
        fill(
            items,
            Rect::new(band.x, band.bottom() - line, band.w, line),
            pal.toolbar_border.fg,
        );
        for sep in &self.placed.separators {
            fill(items, *sep, pal.toolbar_separator.fg);
        }
        let icon = toolbar_icon_px(scale);
        let arrow_icon = px(theme::TOOLBAR_ARROW_ICON_DIP, scale);
        let radius = (theme::TOOLBAR_RADIUS_DIP * scale.max(0.1)) as f32;
        let bevel = px(theme::TOOLBAR_BEVEL_DIP, scale);
        let colors = bevel_colors(pal, dark);
        let text_pad = px(theme::TOOLBAR_TEXT_PAD_DIP, scale);
        for (i, item) in self.items.iter().filter(|i| i.is_button()).enumerate() {
            let Some(r) = self.button_rect(i) else {
                continue;
            };
            let enabled = self.is_enabled(i);
            let icon_color = if enabled {
                pal.toolbar.fg
            } else {
                pal.toolbar_icon_disabled.fg
            };
            // 灰色のボタンは、乗せても押しても色を変えない。強調は乗っている部分(本体か▼)だけ
            let on_body = self.hover == Some(i) && !self.hover_arrow;
            // 印のあるボタンは、使えなくても、押しているときと同じ見た目
            let checked = self.checked.get(i).copied().unwrap_or(false);
            let down = checked || self.is_pressed_look(i);
            let back = match (enabled, self.is_pressed_look(i), on_body) {
                _ if checked => Some(pal.toolbar_pressed.bg),
                (true, true, _) => Some(pal.toolbar_pressed.bg),
                (true, false, true) if self.pressed.is_none() => Some(pal.toolbar_hover.bg),
                _ => None,
            };
            let arrow = self.arrow_rect(i);
            let on_arrow = self.hover == Some(i) && self.hover_arrow;
            let arrow_back = match (enabled, self.arrow_open == Some(i), on_arrow) {
                (true, true, _) => Some(pal.toolbar_pressed.bg),
                (true, false, true) if self.pressed.is_none() => Some(pal.toolbar_hover.bg),
                _ => None,
            };
            // 立体: 沈んで見えるのは、本体を押している間と▼のメニューを開いている間。絵は 1 ピクセルずれる
            let sunk = down || self.arrow_open == Some(i);
            let (mut body_shift, mut arrow_shift) = (0, 0);
            if self.flat {
                push_back(items, r, radius, back);
            } else {
                // 乗せたときだけ四角い背景。押している間は縁を逆にする(背景は変えない)
                let hover_body = back.filter(|_| !down);
                let hover_arrow = arrow_back.filter(|_| self.arrow_open != Some(i));
                if let Some(c) = hover_body {
                    fill(items, r, c);
                }
                if let (Some(a), Some(c)) = (arrow, hover_arrow) {
                    fill(items, a, c);
                }
                if enabled || checked {
                    let whole = arrow.map_or(r, |a| Rect::new(r.x, r.y, a.right() - r.x, r.h));
                    push_bevel(items, whole, bevel, sunk, colors);
                }
                if down {
                    body_shift = bevel;
                }
                if self.arrow_open == Some(i) {
                    arrow_shift = bevel;
                }
            }
            if let ToolbarItem::Button(ch) = item {
                items.push(icon_item(*ch, r, icon, body_shift, icon_color));
            } else if let ToolbarItem::Image(image) = item {
                // 画像は色を変えず、使えないボタンは薄くする
                items.push(DrawItem::IconImage {
                    x: (r.x + (r.w - image.width as i32) / 2 + body_shift) as f32,
                    y: (r.y + (r.h - image.height as i32) / 2 + body_shift) as f32,
                    image: Arc::clone(image),
                    opacity: if enabled {
                        ICON_FULL_OPACITY
                    } else {
                        ICON_DISABLED_OPACITY
                    },
                });
            } else if let ToolbarItem::Text { label, .. } = item {
                items.push(DrawItem::UiText {
                    font: UiFont::Tabs,
                    x: (r.x + text_pad + body_shift) as f32,
                    y: (r.y + body_shift) as f32,
                    h: r.h as f32,
                    text: label.clone(),
                    color: icon_color,
                });
            }
            // ▼の部分(割れたボタン)
            if let Some(a) = arrow {
                if self.flat {
                    push_back(items, a, radius, arrow_back);
                }
                items.push(icon_item(
                    theme::TOOLBAR_ARROW_ICON,
                    a,
                    arrow_icon,
                    arrow_shift,
                    icon_color,
                ));
            }
        }
    }

    /// 入力欄(枠・背景・選択・文字・変換中の下線・キャレット・▼)の描画命令。`draw` のあとに足す。
    /// 色はツールバーの色の表に合わせる(枠は、入力が行くときだけフォーカスの色)。
    /// `focused` は入力が欄へ行くか、`caret_visible` はキャレットの点滅の表示側か
    pub fn draw_field(
        &self,
        items: &mut Vec<DrawItem>,
        env: &Env,
        field: &TextField,
        focused: bool,
        caret_visible: bool,
    ) {
        let (Some(whole), Some(inner), Some(arrow)) = (
            self.placed.field,
            self.field_inner(env),
            self.field_arrow_rect(),
        ) else {
            return;
        };
        let pal = env.palette;
        let look = FieldLook {
            border: if focused {
                pal.focus_border.fg
            } else {
                pal.control_border.fg
            },
            background: pal.field.bg,
            text: pal.toolbar.fg,
            active: focused,
            caret_visible,
        };
        field_box(items, env, field, whole, inner, &look);
        // ▼の部分: 乗せたときは、ボタンと同じ強調の背景(枠の内側)
        if self.hover_field == Some(FieldHit::Arrow) {
            let line = Dims::new(env).line;
            let back = Rect::new(
                arrow.x,
                arrow.y + line,
                (arrow.w - line).max(1),
                (arrow.h - 2 * line).max(1),
            );
            let radius = (theme::TOOLBAR_RADIUS_DIP * self.scale.max(0.1)) as f32;
            push_back(items, back, radius, Some(pal.toolbar_hover.bg));
        }
        items.push(icon_item(
            theme::TOOLBAR_ARROW_ICON,
            arrow,
            px(theme::TOOLBAR_ARROW_ICON_DIP, self.scale),
            0,
            pal.toolbar.fg,
        ));
    }
}

/// 立体ボタンの縁取り(外側から `t` ピクセル幅)。上・左が明線、下・右が暗線(沈み時は逆)
fn push_bevel(
    items: &mut Vec<DrawItem>,
    b: Rect,
    t: i32,
    sunk: bool,
    (light, shade): (Color, Color),
) {
    let t = t.min(b.w / 2).min(b.h / 2);
    let (top_left, bottom_right) = if sunk { (shade, light) } else { (light, shade) };
    fill(items, Rect::new(b.x, b.y, b.w, t), top_left);
    fill(items, Rect::new(b.x, b.y, t, b.h), top_left);
    fill(items, Rect::new(b.x, b.bottom() - t, b.w, t), bottom_right);
    fill(items, Rect::new(b.right() - t, b.y, t, b.h), bottom_right);
}

/// 矩形 `r` の中央にフォントサイズ `size` のアイコンを配置する(`shift` は右下へのずらし量)
fn icon_item(ch: char, r: Rect, size: i32, shift: i32, color: Color) -> DrawItem {
    DrawItem::Icon {
        ch,
        x: (r.x + (r.w - size) / 2 + shift) as f32,
        y: (r.y + (r.h - size) / 2 + shift) as f32,
        size: size as f32,
        color,
    }
}

/// 強調の背景(角の丸い塗り)を足す
fn push_back(items: &mut Vec<DrawItem>, r: Rect, radius: f32, color: Option<Color>) {
    if let Some(color) = color {
        items.push(DrawItem::RoundRect {
            x: r.x as f32,
            y: r.y as f32,
            w: r.w as f32,
            h: r.h as f32,
            radius,
            color,
        });
    }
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
#[path = "../../../test/ui/unit/toolbar/tests.rs"]
mod tests;
