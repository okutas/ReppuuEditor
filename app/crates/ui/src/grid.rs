//! パネルのレイアウト。コントロールを「行」単位で格子状に配置し、各コントロールの当たり判定・文字位置とパネル高さを返す。
//! 画面に依存しない純粋関数(`plan_grid`)で、幅・文字幅計測関数・行構成から位置を決定する。
//!
//! 行の種類は `PanelRow`。幅が足りない場合は、次の順にレイアウトを切り替える(どの段階でも列揃えは維持する)。
//! 1. 入力欄を縮小する(下限 `FIELD_MIN_COLS` 桁)
//! 2. 右側のボタン列を、入力欄行の下のボタン専用行へ折り返す
//! 3. 入力欄グループが 2 つ並んだ行を、1 グループずつの行に分割する
//! 4. チェックボックス格子の列数を減らす(グループを崩して左上から詰める)。ラジオの選択肢は収まらなければ次行へ折り返す

use reppuu_platform::Rect;

use crate::input::{ControlId, Env};
use crate::theme::Dims;

/// 入力欄の幅の上限(本文フォントの半角桁数)の既定値
pub const FIELD_MAX_COLS: u32 = 60;
/// 入力欄の幅の下限(本文フォントの半角桁数)
pub const FIELD_MIN_COLS: u32 = 12;

/// コントロール内の 1 当たり判定・描画単位(ラジオは選択肢ごと、その他は 1 つ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// クリックを受ける範囲(ラベルと箱を含む)
    pub hit: Rect,
    /// ラベルの文字の左端
    pub label_x: i32,
    /// ラベルを置く枠の上端と高さ(文字は枠の縦の真ん中に置く)
    pub label_y: i32,
    pub label_h: i32,
    /// 入力欄の枠、チェックボックス、ラジオボタンの丸、またはボタン全体の矩形
    pub boxr: Rect,
}

/// 入力欄グループ: ラベル付き入力欄 1 つと、それに付随する小さなコントロール(履歴の▼・参照「...」・関連チェック等)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldGroup {
    pub field: ControlId,
    /// 欄の右に、この順で並べる
    pub parts: Vec<ControlId>,
}

impl FieldGroup {
    pub fn new(field: ControlId, parts: &[ControlId]) -> Self {
        Self {
            field,
            parts: parts.to_vec(),
        }
    }
}

/// 入力欄行の右端ボタン。`span` はボタン列何列分の幅か(列間の余白を含む)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowButton {
    pub id: ControlId,
    pub span: usize,
}

impl RowButton {
    pub fn new(id: ControlId) -> Self {
        Self { id, span: 1 }
    }

    pub fn wide(id: ControlId, span: usize) -> Self {
        Self {
            id,
            span: span.max(1),
        }
    }
}

/// パネルの 1 行
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelRow {
    /// 入力欄の行。グループ 1〜2 個(3 つ目以降は無視)と右側のボタン列
    Fields {
        groups: Vec<FieldGroup>,
        buttons: Vec<RowButton>,
    },
    /// 横いっぱいの細い線
    Separator,
    /// チェックボックス群(原則 1 グループ = 1 行。列位置は全グループで揃える)
    Checks(Vec<ControlId>),
    /// ラジオボタン行。見出し(`ControlId` は `add_label` のコントロール。省略可)とラジオグループ 1 つ
    Radio {
        head: Option<ControlId>,
        radio: ControlId,
    },
}

impl PanelRow {
    /// グループ 1 つ、右ボタン各 1 列幅の入力欄行
    pub fn field(field: ControlId, parts: &[ControlId], buttons: &[ControlId]) -> Self {
        Self::Fields {
            groups: vec![FieldGroup::new(field, parts)],
            buttons: buttons.iter().map(|&id| RowButton::new(id)).collect(),
        }
    }

    /// グループ 1 つ、右ボタン幅を指定する入力欄行
    pub fn field_with(field: ControlId, parts: &[ControlId], buttons: Vec<RowButton>) -> Self {
        Self::Fields {
            groups: vec![FieldGroup::new(field, parts)],
            buttons,
        }
    }

    /// グループ 2 つ、右ボタン無しの入力欄行
    pub fn field_pair(first: FieldGroup, second: FieldGroup) -> Self {
        Self::Fields {
            groups: vec![first, second],
            buttons: Vec::new(),
        }
    }

    pub fn checks(ids: &[ControlId]) -> Self {
        Self::Checks(ids.to_vec())
    }

    pub fn radio(head: Option<ControlId>, radio: ControlId) -> Self {
        Self::Radio { head, radio }
    }
}

/// パネルの並びの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelLayout {
    pub rows: Vec<PanelRow>,
    /// ボタン列の 1 行あたり列数(右側ボタン列の幅を決める)
    pub buttons_per_row: usize,
    /// チェックボックス格子の列数上限(各グループの最大要素数)を外し、幅に収まるだけ並べる
    pub check_columns_unlimited: bool,
    /// 入力欄の幅の上限(本文フォントの半角桁数)
    pub field_max_cols: u32,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self::new(1)
    }
}

impl PanelLayout {
    pub fn new(buttons_per_row: usize) -> Self {
        Self {
            rows: Vec::new(),
            buttons_per_row,
            check_columns_unlimited: false,
            field_max_cols: FIELD_MAX_COLS,
        }
    }

    /// 入力欄の幅の上限(本文フォントの半角桁数)を変更する
    pub fn with_field_max_cols(mut self, cols: u32) -> Self {
        self.field_max_cols = cols;
        self
    }

    /// 行を追加する
    pub fn row(mut self, row: PanelRow) -> Self {
        self.rows.push(row);
        self
    }
}

/// コントロールの種類(レイアウト計算に必要なもののみ)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridKind {
    Field,
    Check,
    Radio,
    Button,
    Label,
}

/// 配置対象のコントロール 1 つ。`labels` はラジオなら選択肢ごと、その他は 1 要素
#[derive(Clone, Copy, Debug)]
pub struct GridItem<'a> {
    pub id: ControlId,
    pub kind: GridKind,
    pub labels: &'a [String],
}

/// レイアウト計算の結果
#[derive(Clone, Debug, Default)]
pub struct GridPlan {
    /// コントロールごとの配置スロット(`items` と同じ順序。行に含まれないものは空)
    pub slots: Vec<Vec<Slot>>,
    /// 区切りの線の範囲
    pub rules: Vec<Rect>,
    /// パネル高さ(下端の境界線を含む)
    pub height: i32,
    /// 右側ボタン列を入力欄行の下へ折り返したか
    pub buttons_below: bool,
    /// 2 グループ並んだ入力欄行を 1 グループずつ分割したか
    pub split_groups: bool,
    /// チェックボックス格子の列数(チェックが無い場合は 0)
    pub check_columns: usize,
}

/// 並べ方の段階(欄の行)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// ボタンの列を欄の右に置く
    Beside,
    /// ボタンだけの行を欄の行の下に置く
    Below,
    /// ボタンだけの行を下に置き、2 組の行を 1 組ずつに分ける
    Split,
}

/// 行に現れるコントロールを `items` のインデックスに変換したもの
struct RGroup {
    field: usize,
    parts: Vec<usize>,
    /// 小さい部品の幅(それぞれの前の空きを含む)
    parts_w: i32,
}

/// 欄の行の右のボタン(部品の番号, 幅の数)
type ButtonSpec = (usize, usize);

enum Resolved {
    Fields {
        groups: Vec<RGroup>,
        buttons: Vec<ButtonSpec>,
    },
    Separator,
    Checks(Vec<usize>),
    Radio {
        head: Option<usize>,
        radio: usize,
    },
}

/// チェックの格子
struct CheckGrid {
    rows: Vec<Vec<usize>>,
    col_w: Vec<i32>,
    /// 組のまま(1 組 = 1 行)か
    by_group: bool,
}

struct Planner<'a> {
    d: Dims,
    ui: &'a dyn Fn(&str) -> i32,
    items: &'a [GridItem<'a>],
    slots: Vec<Vec<Slot>>,
    /// 行の高さ
    rh: i32,
    /// 次の行の上端
    cy: i32,
}

impl<'a> Planner<'a> {
    fn find(&self, id: ControlId) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }

    fn text_w(&self, item: usize, label: usize) -> i32 {
        self.items[item]
            .labels
            .get(label)
            .map_or(0, |s| (self.ui)(s))
    }

    /// 入力欄枠の幅(`cols` は本文フォントの半角桁数)
    fn box_w(&self, cols: u32) -> i32 {
        i32::try_from(cols).unwrap_or(i32::MAX) * self.d.cw + 2 * (self.d.line + self.d.pad_x)
    }

    /// ボタンの文字がちょうど入る幅
    fn button_natural(&self, item: usize) -> i32 {
        self.text_w(item, 0) + 2 * (self.d.btn_pad + self.d.line)
    }

    /// チェック・ラジオの選択肢 1 つの幅
    fn option_w(&self, item: usize, label: usize) -> i32 {
        self.d.box_size + self.d.label_gap + self.text_w(item, label)
    }

    /// 欄の組に付く小さい部品の幅
    fn part_w(&self, item: usize) -> i32 {
        match self.items[item].kind {
            GridKind::Button => self.button_natural(item),
            GridKind::Check => self.option_w(item, 0),
            _ => 0,
        }
    }

    /// 次の行(高さ `h`)の上端を返し、その分だけ進める
    fn begin_row(&mut self, h: i32) -> i32 {
        let top = self.cy;
        self.cy += h + self.d.row_gap;
        top
    }

    fn push_slot(&mut self, item: usize, slot: Slot) {
        self.slots[item].push(slot);
    }

    fn put_label(&mut self, item: usize, x: i32, y: i32) -> i32 {
        let w = self.text_w(item, 0);
        let hit = Rect::new(x, y, w, self.rh);
        self.push_slot(
            item,
            Slot {
                hit,
                label_x: x,
                label_y: y,
                label_h: self.rh,
                boxr: hit,
            },
        );
        w
    }

    /// 入力欄: 見出しの左端 `label_x`、枠の左端 `field_x`・幅 `fw`
    fn put_field(&mut self, item: usize, label_x: i32, field_x: i32, fw: i32, y: i32) {
        self.push_slot(
            item,
            Slot {
                hit: Rect::new(label_x, y, field_x + fw - label_x, self.rh),
                label_x,
                label_y: y,
                label_h: self.rh,
                boxr: Rect::new(field_x, y, fw, self.rh),
            },
        );
    }

    /// ボタン(幅 `w`)
    fn put_button(&mut self, item: usize, x: i32, y: i32, w: i32) {
        let hit = Rect::new(x, y, w, self.rh);
        let tw = self.text_w(item, 0);
        self.push_slot(
            item,
            Slot {
                hit,
                label_x: x + (w - tw).max(0) / 2,
                label_y: y,
                label_h: self.rh,
                boxr: hit,
            },
        );
    }

    /// チェック・ラジオの選択肢 `label`
    fn put_option(&mut self, item: usize, label: usize, x: i32, y: i32) -> i32 {
        let w = self.option_w(item, label);
        let size = self.d.box_size;
        self.push_slot(
            item,
            Slot {
                hit: Rect::new(x, y, w, self.rh),
                label_x: x + size + self.d.label_gap,
                label_y: y,
                label_h: self.rh,
                boxr: Rect::new(x, y + (self.rh - size) / 2, size, size),
            },
        );
        w
    }

    /// 付随する小さなコントロールを `x` から並べる(それぞれの前に余白を置く)。配置後の右端を返す
    fn put_parts(&mut self, parts: &[usize], mut x: i32, y: i32) -> i32 {
        for &part in parts {
            x += self.d.part_gap;
            match self.items[part].kind {
                GridKind::Button => {
                    let w = self.button_natural(part);
                    self.put_button(part, x, y, w);
                    x += w;
                }
                GridKind::Check => x += self.put_option(part, 0, x, y),
                _ => {}
            }
        }
        x
    }

    /// ボタン専用行(収まらなければ次行へ)。`unit` はボタン 1 列分の幅
    fn put_button_rows(&mut self, buttons: &[(usize, usize)], unit: i32, start: i32, right: i32) {
        let gap = self.d.part_gap;
        let mut y = self.begin_row(self.rh);
        let mut x = start;
        for &(item, span) in buttons {
            let span = i32::try_from(span).unwrap_or(i32::MAX);
            let w = span * unit + (span - 1) * gap;
            if x > start && x + w > right {
                y = self.begin_row(self.rh);
                x = start;
            }
            self.put_button(item, x, y, w);
            x += w + gap;
        }
    }

    /// チェックボックス格子を決定する。`groups` はグループごとの要素インデックス、`avail` は利用可能幅
    fn check_grid(&self, groups: &[Vec<usize>], avail: i32, unlimited: bool) -> CheckGrid {
        let max_group = groups.iter().map(Vec::len).max().unwrap_or(0);
        let flat: Vec<usize> = groups.iter().flatten().copied().collect();
        let top = if unlimited { flat.len() } else { max_group };
        let build = |n: usize| -> CheckGrid {
            let by_group = !unlimited && n == top;
            let rows: Vec<Vec<usize>> = if by_group {
                groups.to_vec()
            } else {
                flat.chunks(n.max(1)).map(<[usize]>::to_vec).collect()
            };
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            let col_w = (0..cols)
                .map(|c| {
                    rows.iter()
                        .filter_map(|r| r.get(c))
                        .map(|&i| self.option_w(i, 0))
                        .max()
                        .unwrap_or(0)
                })
                .collect();
            CheckGrid {
                rows,
                col_w,
                by_group,
            }
        };
        let width_of = |g: &CheckGrid| -> i32 {
            let n = i32::try_from(g.col_w.len()).unwrap_or(i32::MAX);
            g.col_w.iter().sum::<i32>() + (n - 1).max(0) * self.d.item_gap
        };
        for n in (2..=top).rev() {
            let g = build(n);
            if width_of(&g) <= avail {
                return g;
            }
        }
        build(1.min(top))
    }
}

fn ceil_div(a: i32, b: i32) -> i32 {
    (a + b - 1) / b.max(1)
}

/// パネルの並びを、幅 `width`・左上 (x, y) の帯に並べる。文字の幅は `env.ui.width` で測る
pub fn plan_grid(
    layout: &PanelLayout,
    items: &[GridItem],
    x: i32,
    y: i32,
    width: i32,
    env: &Env,
) -> GridPlan {
    let d = Dims::new(env);
    let rh = d.row_h.max(env.ui.height + 2 * (d.pad_y + d.line));
    let mut p = Planner {
        d,
        ui: env.ui.width,
        items,
        slots: vec![Vec::new(); items.len()],
        rh,
        cy: y + d.margin,
    };
    let left = x + d.margin;
    let right = (x + width - d.margin).max(left);
    let avail = right - left;
    let mut plan = GridPlan::default();

    // 行に現れるコントロールをインデックス化する(`items` に無いものはスキップ)
    let resolved: Vec<Resolved> = layout
        .rows
        .iter()
        .filter_map(|row| resolve_row(&p, row))
        .collect();

    // ---- 欄の行の寸法 ----
    let lg = d.label_gap;
    let col_gap = d.item_gap;
    let rows_f: Vec<(&Vec<RGroup>, &Vec<ButtonSpec>)> = resolved
        .iter()
        .filter_map(|r| match r {
            Resolved::Fields { groups, buttons } => Some((groups, buttons)),
            _ => None,
        })
        .collect();
    let head_w = rows_f
        .iter()
        .map(|(g, _)| p.text_w(g[0].field, 0))
        .max()
        .unwrap_or(0);
    let head2_w = rows_f
        .iter()
        .filter(|(g, _)| g.len() >= 2)
        .map(|(g, _)| p.text_w(g[1].field, 0))
        .max()
        .unwrap_or(0);
    let single_smalls = rows_f
        .iter()
        .filter(|(g, _)| g.len() == 1)
        .map(|(g, _)| g[0].parts_w)
        .max()
        .unwrap_or(0);
    let all_smalls = rows_f
        .iter()
        .flat_map(|(g, _)| g.iter().take(2).map(|g| g.parts_w))
        .max()
        .unwrap_or(0);
    // 入力欄グループが 2 つの行: 両方の入力欄枠を同じ幅にして行幅に収める残り幅
    let pair_field = |row_groups: &Vec<RGroup>| -> i32 {
        let fixed =
            head_w + lg + row_groups[0].parts_w + col_gap + head2_w + lg + row_groups[1].parts_w;
        (avail - fixed) / 2
    };
    let pair_w = rows_f
        .iter()
        .filter(|(g, _)| g.len() >= 2)
        .map(|(g, _)| pair_field(g))
        .min();
    let min_box = p.box_w(FIELD_MIN_COLS);
    let max_box = p.box_w(layout.field_max_cols.max(FIELD_MIN_COLS));
    // ボタン列: 1 列分の幅は全ボタンの最大値(span が 2 以上のボタンはその列数で割る)
    let unit = rows_f
        .iter()
        .flat_map(|(_, b)| b.iter())
        .map(|&(i, span)| {
            let span = i32::try_from(span).unwrap_or(i32::MAX);
            ceil_div(p.button_natural(i) - (span - 1) * d.part_gap, span)
        })
        .max()
        .unwrap_or(0);
    let per_row = rows_f
        .iter()
        .map(|(_, b)| b.iter().map(|&(_, s)| s).sum::<usize>())
        .max()
        .unwrap_or(0)
        .max(if unit > 0 { layout.buttons_per_row } else { 0 });
    let btn_col = if per_row > 0 {
        let per_row = i32::try_from(per_row).unwrap_or(i32::MAX);
        per_row * unit + (per_row - 1) * d.part_gap
    } else {
        0
    };
    let fixed_a = head_w + lg + single_smalls + if btn_col > 0 { col_gap + btn_col } else { 0 };
    let beside_w = avail - fixed_a;
    let pairs_fit = pair_w.is_none_or(|w| w >= min_box);
    let stage = if !pairs_fit {
        Stage::Split
    } else if beside_w >= min_box {
        Stage::Beside
    } else {
        Stage::Below
    };
    let head_col = if stage == Stage::Split {
        head_w.max(head2_w)
    } else {
        head_w
    };
    let smalls = if stage == Stage::Split {
        all_smalls
    } else {
        single_smalls
    };
    let field_left = left + head_col + lg;
    let field_w = match stage {
        Stage::Beside => beside_w.min(max_box),
        _ => (avail - head_col - lg - smalls).max(min_box).min(max_box),
    };
    let pair_box = pair_w.unwrap_or(min_box).clamp(min_box, max_box);
    let btn_x = field_left + field_w + smalls + col_gap;
    plan.buttons_below = stage != Stage::Beside && btn_col > 0;
    plan.split_groups = stage == Stage::Split;

    // ---- チェックの格子 ----
    let check_groups: Vec<Vec<usize>> = resolved
        .iter()
        .filter_map(|r| match r {
            Resolved::Checks(ids) => Some(ids.clone()),
            _ => None,
        })
        .collect();
    let grid = p.check_grid(&check_groups, avail, layout.check_columns_unlimited);
    plan.check_columns = grid.col_w.len();
    let mut col_x = Vec::with_capacity(grid.col_w.len());
    let mut cx = left;
    for w in &grid.col_w {
        col_x.push(cx);
        cx += w + col_gap;
    }

    // ---- ラジオの行の寸法 ----
    let radio_head_w = resolved
        .iter()
        .filter_map(|r| match r {
            Resolved::Radio { head: Some(h), .. } => Some(p.text_w(*h, 0)),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let option_x = left
        + if radio_head_w > 0 {
            radio_head_w + d.part_gap
        } else {
            0
        };

    // ---- 行を置く ----
    let mut check_row = 0usize;
    let mut flat_done = false;
    for r in &resolved {
        match r {
            Resolved::Fields { groups, buttons } => {
                let pair = groups.len() >= 2;
                if pair && stage != Stage::Split {
                    let ry = p.begin_row(rh);
                    let (g0, g1) = (&groups[0], &groups[1]);
                    p.put_field(g0.field, left, field_left, pair_box, ry);
                    let after = p.put_parts(&g0.parts, field_left + pair_box, ry);
                    let label2 = after + col_gap;
                    let field2 = label2 + head2_w + lg;
                    p.put_field(g1.field, label2, field2, pair_box, ry);
                    p.put_parts(&g1.parts, field2 + pair_box, ry);
                } else {
                    for g in groups.iter().take(2) {
                        let ry = p.begin_row(rh);
                        p.put_field(g.field, left, field_left, field_w, ry);
                        p.put_parts(&g.parts, field_left + field_w, ry);
                        if !pair && stage == Stage::Beside {
                            let mut bx = btn_x;
                            for &(item, span) in buttons {
                                let span = i32::try_from(span).unwrap_or(i32::MAX);
                                let w = span * unit + (span - 1) * d.part_gap;
                                p.put_button(item, bx, ry, w);
                                bx += w + d.part_gap;
                            }
                        }
                    }
                }
                let beside_done = !pair && stage == Stage::Beside;
                if !beside_done && !buttons.is_empty() {
                    p.put_button_rows(buttons, unit, field_left, right);
                }
            }
            Resolved::Separator => {
                let ry = p.begin_row(d.line);
                plan.rules.push(Rect::new(x, ry, width, d.line));
            }
            Resolved::Checks(_) => {
                let rows: Vec<&Vec<usize>> = if grid.by_group {
                    grid.rows.get(check_row).into_iter().collect()
                } else if flat_done {
                    Vec::new()
                } else {
                    flat_done = true;
                    grid.rows.iter().collect()
                };
                check_row += 1;
                for row in rows {
                    let ry = p.begin_row(rh);
                    for (c, &item) in row.iter().enumerate() {
                        p.put_option(item, 0, col_x[c], ry);
                    }
                }
            }
            Resolved::Radio { head, radio } => {
                let mut ry = p.begin_row(rh);
                if let Some(h) = head {
                    p.put_label(*h, left, ry);
                }
                let mut ox = option_x;
                for label in 0..p.items[*radio].labels.len() {
                    let w = p.option_w(*radio, label);
                    if ox > option_x && ox + w > right {
                        ry = p.begin_row(rh);
                        ox = option_x;
                    }
                    p.put_option(*radio, label, ox, ry);
                    ox += w + col_gap;
                }
            }
        }
    }

    plan.height = if resolved.is_empty() {
        2 * d.margin + d.line
    } else {
        (p.cy - d.row_gap) - y + d.margin + d.line
    };
    plan.slots = p.slots;
    plan
}

/// 行内のコントロール ID を `items` のインデックスに変換する。空になった入力欄グループ・行は破棄する
fn resolve_row(p: &Planner, row: &PanelRow) -> Option<Resolved> {
    match row {
        PanelRow::Fields { groups, buttons } => {
            let groups: Vec<RGroup> = groups
                .iter()
                .filter_map(|g| {
                    let field = p.find(g.field)?;
                    let parts: Vec<usize> = g.parts.iter().filter_map(|&id| p.find(id)).collect();
                    let parts_w = parts
                        .iter()
                        .map(|&i| p.part_w(i) + p.d.part_gap)
                        .sum::<i32>();
                    Some(RGroup {
                        field,
                        parts,
                        parts_w,
                    })
                })
                .collect();
            if groups.is_empty() {
                return None;
            }
            let buttons = buttons
                .iter()
                .filter_map(|b| Some((p.find(b.id)?, b.span.max(1))))
                .collect();
            Some(Resolved::Fields { groups, buttons })
        }
        PanelRow::Separator => Some(Resolved::Separator),
        PanelRow::Checks(ids) => {
            let ids: Vec<usize> = ids.iter().filter_map(|&id| p.find(id)).collect();
            (!ids.is_empty()).then_some(Resolved::Checks(ids))
        }
        PanelRow::Radio { head, radio } => Some(Resolved::Radio {
            head: head.and_then(|h| p.find(h)),
            radio: p.find(*radio)?,
        }),
    }
}
