//! ウィンドウ分割: 1 つの文書を上下・左右・縦横の最大 4 ペインで表示する。
//!
//! 現在のペインのキャレット・選択・表示位置は通常の格納先(`Editor` の選択、`Win::viewport`)にあり、
//! 他ペイン分は `Editor` の他ペイン選択と `Win::other_viewports` に退避している(現在ペインを除く番号昇順)。
//! 現在ペイン切り替え時は両者を入れ替える。分割方式・ペイン配列・当たり判定は
//! `reppuu_view` の純粋関数で、ここはそれらを `Win` の状態へ接続する。

use std::time::Instant;

use reppuu_core::{LineChange, PaneSel, Selection, char_col_at, pos_near_chars};
use reppuu_platform::{DockSide, Rect};
use reppuu_view::{
    CENTER, DragResult, Geometry, PaneLayout, PaneSource, PaneStep, Split, SplitBarHit,
    SplitChrome, SplitEdit, SplitMenu, TableView, Viewport, bar_px, col_of, drag_bar, drag_marker,
    follow_top, layout, menu_edits, pane_min_size, row_of, ruler_height_px, scaled_px, step_pane,
    switch_panes, sync_partners, transition,
};
use winit::dpi::PhysicalPosition;
use winit::window::CursorIcon;

use crate::app::{HubRequest, Win, shifted_top};
use crate::config::TabPosition;
use crate::edit::DOUBLE_CLICK_SLOP;
use crate::recent::RestoreTarget;
use crate::tablestate::remap_tables;

/// 他ペインを現在ペインへ切り替えずに一時操作している間の状態(`Win::on_pane`)
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scratch {
    /// 操作中ペインの番号
    pane: usize,
    /// `other_viewports` 上の入れ替え対象スロット
    slot: usize,
    /// 現在ペインの先頭余白行数(一時操作中は 0 にしているため復元用に保持)
    saved_pad: usize,
}

/// ペイン最大数(番号は 0 始まり)
pub(crate) const PANES_MAX: usize = 4;

/// 差分表示中に行番号左側へ追加するマーク欄の桁数(↑・↓ 等は全角幅)
pub(crate) const DIFF_MARK_COLS: usize = 2;

/// ドラッグ対象の分割要素種別
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DragKind {
    /// 既存の分割バー(交点は 2 本同時)
    Bar(SplitBarHit),
    /// ドッキング中のアウトラインウィンドウと編集領域の境界(リサイズ用)
    DockEdge,
    /// 分割スイッチから横分割バーを追加
    NewHorz,
    /// 分割スイッチから縦分割バーを追加
    NewVert,
}

/// 分割バー・分割スイッチのドラッグ
#[derive(Clone, Debug)]
pub(crate) struct SplitDrag {
    kind: DragKind,
    /// 押下位置
    start: PhysicalPosition<f64>,
    /// 表示中のガイド矩形(移動開始までは空)
    marks: Vec<Rect>,
}

/// ウィンドウ分割に関する `Win` の状態
#[derive(Default)]
pub(crate) struct PaneState {
    /// 分割構成
    pub split: Split,
    /// 現在ペイン番号
    pub current: usize,
    /// 他ペイン一時操作中のみ Some
    scratch: Option<Scratch>,
    drag: Option<SplitDrag>,
    /// スクロール同期相手の更新中(連鎖防止)
    syncing: bool,
    /// 直前クリックの時刻・位置・対象(ダブルクリック判定用)
    last_click: Option<(Instant, PhysicalPosition<f64>, DragKind)>,
    /// 再読み込み後に復元する他ペインのキャレット・表示位置(他ペイン配列順)
    reload: Option<Vec<(RestoreTarget, u32)>>,
    /// ペインごとの表形式表示状態(ペイン番号で索引。None はテキスト表示)
    pub tables: [Option<TableView>; PANES_MAX],
}

/// 1 ペイン分の描画データ
pub(crate) struct PaneDraw {
    pub geo: Geometry,
    pub viewport: Viewport,
    pub sel: PaneSel,
    pub current: bool,
    /// 表形式表示の状態(テキストペインは None)
    pub table: Option<TableView>,
}

/// ペイン状態のスナップショット(番号, キャレット/選択, 表示位置。余白行は含めない)
type PaneCopy = (usize, PaneSel, Viewport);

/// 分割スイッチのダブルクリックやドラッグ結果から分割解除の `SplitEdit` を生成する
fn drop_edit(horizontal: bool, keep_first: bool) -> SplitEdit {
    let keep = usize::from(!keep_first);
    if horizontal {
        SplitEdit::DropHorz { keep_row: keep }
    } else {
        SplitEdit::DropVert { keep_col: keep }
    }
}

impl Win {
    // ---- ペインレイアウト ----

    /// 未分割時の基本ジオメトリ(余白行は 0)
    pub(crate) fn base_geometry(&self) -> Option<Geometry> {
        self.gfx.as_ref().map(|g| {
            Geometry::new(g.metrics, g.size, self.digits)
                .with_spacing(g.spacing.0, g.spacing.1)
                .with_scroll_past_end(self.prefs.scroll_past_end)
                .with_line_numbers(self.tview().line_numbers)
                .with_separator(self.tview().line_number_separator)
                .with_marks(if self.editor.diff_shown() {
                    DIFF_MARK_COLS
                } else {
                    0
                })
                .with_ruler(self.ruler)
                .with_ruler_metrics(
                    ruler_height_px(self.prefs.ruler_height, g.scale),
                    scaled_px(self.prefs.ruler_gap, g.scale),
                )
                .with_number_gap(scaled_px(self.prefs.line_number_gap, g.scale))
                .with_hscrollbar(self.prefs.hscrollbar)
                .with_toolbar(self.toolbar_px(g.size.width as i32, g.scale))
                .with_function_keys(self.function_keys_px(), self.prefs.function_keys_bottom)
                .with_tabbar(
                    self.tabbar_px(),
                    self.prefs.tab.position == TabPosition::Bottom,
                )
                .with_tabbar_side(
                    self.tabbar_side_px(g.scale),
                    self.prefs.tab.position == TabPosition::Left,
                )
                .with_status_bar(self.prefs.status_bar)
        })
    }

    /// ドッキング中アウトラインウィンドウと境界を除いた内側領域(ミニマップ控除前)
    fn edit_area_with_minimap(&self, base: &Geometry) -> Rect {
        self.dock_plan(base)
            .map_or_else(|| base.pane_rect(), |p| p.edit)
    }

    /// ミニマップ矩形: 編集領域右端から設定幅(表示スケール適用後)を確保する。
    /// 非表示時(設定オフ、または編集領域幅がミニマップ幅と最小ペイン幅の和未満)は None
    pub(crate) fn minimap_rect(&self) -> Option<Rect> {
        if !self.minimap_enabled() {
            return None;
        }
        let scale = self.gfx.as_ref()?.scale;
        let base = self.base_geometry()?;
        let full = self.edit_area_with_minimap(&base);
        let width = scaled_px(self.prefs.minimap_width, scale);
        let (min_w, _) = pane_min_size(&base);
        (full.w >= width + min_w).then(|| Rect::new(full.right() - width, full.y, width, full.h))
    }

    /// 編集領域(ペイン配置矩形)。クライアント領域から上下バー・ドッキングウィンドウ・ミニマップを除いたもの
    fn edit_area(&self, base: &Geometry) -> Rect {
        let full = self.edit_area_with_minimap(base);
        match self.minimap_rect() {
            Some(m) => Rect::new(full.x, full.y, full.w - m.w, full.h),
            None => full,
        }
    }

    /// ペイン配置と分割バー位置
    pub(crate) fn pane_layout(&self) -> Option<PaneLayout> {
        let base = self.base_geometry()?;
        let scale = self.gfx.as_ref()?.scale;
        Some(layout(
            self.edit_area(&base),
            &self.panes.split,
            bar_px(scale),
            pane_min_size(&base),
        ))
    }

    /// 現在操作対象となっているペイン番号(他ペイン一時操作中はそのペイン)
    pub(crate) fn focus_pane(&self) -> usize {
        self.panes.scratch.map_or(self.panes.current, |s| s.pane)
    }

    /// ペイン `number` の先頭余白行数
    fn pad_of(&self, number: usize) -> usize {
        if number == self.focus_pane() {
            self.pad_applied
        } else if let Some(s) = self.panes.scratch
            && number == self.panes.current
        {
            s.saved_pad
        } else {
            0
        }
    }

    /// ペイン `number` のジオメトリ
    pub(crate) fn pane_geometry(&self, number: usize) -> Option<Geometry> {
        // 分割スイッチ表示ペインでは、スイッチ分だけスクロールバーを短くする
        let scale = self.gfx.as_ref()?.scale;
        let (h_pane, v_pane) = switch_panes(self.panes.split);
        let bar = bar_px(scale);
        let mut base = self
            .base_geometry()?
            .with_top_pad(self.pad_of(number))
            .with_switches(
                if h_pane == Some(number) { bar } else { 0 },
                if v_pane == Some(number) { bar } else { 0 },
            );
        // 表ペインではルーラーと行番号欄を非表示にする(設定は保持され、テキスト表示復帰時に戻る)
        if self.panes.tables.get(number).is_some_and(Option::is_some) {
            base = base
                .with_ruler(false)
                .with_line_numbers(false)
                .with_marks(0)
                .with_spacing(0, 0);
        }
        // 未分割時でもドッキングウィンドウまたはミニマップがあれば編集領域をペイン矩形とする
        if !self.panes.split.is_split() && self.dock.side.is_none() && self.minimap_rect().is_none()
        {
            return Some(base);
        }
        let rect = self.pane_layout()?.rect_of(number)?;
        Some(base.with_pane(rect))
    }

    /// 現在ペインのジオメトリ
    pub(crate) fn geometry(&self) -> Option<Geometry> {
        self.pane_geometry(self.focus_pane())
    }

    /// 現在ペイン以外のペイン番号一覧(`Editor` の他ペイン順序に対応)
    pub(crate) fn other_numbers(&self) -> Vec<usize> {
        let cur = self.panes.current;
        self.panes
            .split
            .numbers()
            .into_iter()
            .filter(|&n| n != cur)
            .collect()
    }

    /// 他ペイン配列内でのペイン `number` のインデックス
    fn other_index(&self, number: usize) -> Option<usize> {
        self.other_numbers().iter().position(|&n| n == number)
    }

    /// ペイン `number` の表示位置(余白行を含む)
    pub(crate) fn viewport_of(&self, number: usize) -> Viewport {
        let slot = |n: usize| {
            self.other_index(n)
                .and_then(|i| self.other_viewports.get(i))
        };
        match self.panes.scratch {
            Some(s) if number == s.pane => self.viewport,
            Some(s) if number == self.panes.current => self
                .other_viewports
                .get(s.slot)
                .copied()
                .unwrap_or_default(),
            None if number == self.panes.current => self.viewport,
            _ => slot(number).copied().unwrap_or_default(),
        }
    }

    /// ペイン `number` のキャレット・選択状態
    pub(crate) fn sel_of(&self, number: usize) -> PaneSel {
        if number == self.panes.current {
            return self.editor.pane_sel();
        }
        self.other_index(number)
            .and_then(|i| self.editor.other_panes().get(i).copied())
            .unwrap_or_else(|| self.editor.pane_sel())
    }

    /// 分割中か(2 ペイン以上)
    pub(crate) fn is_split(&self) -> bool {
        self.panes.split.is_split()
    }

    /// 描画対象ペイン一覧(番号昇順)
    pub(crate) fn pane_draws(&self) -> Vec<PaneDraw> {
        self.panes
            .split
            .numbers()
            .into_iter()
            .filter_map(|n| {
                Some(PaneDraw {
                    geo: self.pane_geometry(n)?,
                    viewport: self.viewport_of(n),
                    sel: self.sel_of(n),
                    current: n == self.panes.current,
                    table: self.pane_table(n),
                })
            })
            .collect()
    }

    /// 分割スイッチ矩形 (横分割用, 縦分割用)
    fn switches(&self) -> (Option<Rect>, Option<Rect>) {
        let (h_pane, v_pane) = switch_panes(self.panes.split);
        (
            h_pane
                .and_then(|n| self.pane_geometry(n))
                .map(|g| g.switch_v_rect()),
            v_pane
                .and_then(|n| self.pane_geometry(n))
                .map(|g| g.switch_h_rect()),
        )
    }

    /// 分割バー・分割スイッチ・ドラッグガイド描画用の矩形群
    pub(crate) fn split_chrome(&self) -> SplitChrome {
        let mut chrome = SplitChrome::default();
        if let Some(l) = self.pane_layout() {
            chrome.bars.extend(l.horz_bar);
            chrome.bars.extend(l.vert_bar);
        }
        // ドッキングウィンドウと編集領域の境界
        chrome.bars.extend(self.dock_boundary_rect());
        let (h, v) = self.switches();
        chrome.switches.extend(h);
        chrome.switches.extend(v);
        if let Some(d) = &self.panes.drag {
            chrome.marks.clone_from(&d.marks);
        }
        chrome
    }

    /// 右端折り返し幅に用いる本文桁数(左右分割時は狭い方のペイン幅)
    pub(crate) fn narrowest_pane_cols(&self) -> Option<u32> {
        self.panes
            .split
            .numbers()
            .into_iter()
            .filter_map(|n| self.pane_geometry(n))
            .map(|g| g.visible_cols())
            .min()
    }

    // ---- 他ペイン一時操作 ----

    /// ペイン `number` を一時的に現在ペイン扱いとして `f` を実行する(既存スクロール関数を流用するため)。
    /// 現在ペイン番号と選択は変更せず、実行中は余白行を 0 とする(パネルは現在ペインに付随)。
    /// 既に一時操作中(再入)または該当ペイン不在時は None
    pub(crate) fn on_pane<R>(
        &mut self,
        number: usize,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        if self.panes.scratch.is_some() {
            return None;
        }
        if number == self.panes.current {
            return Some(f(self));
        }
        let slot = self.other_index(number)?;
        std::mem::swap(&mut self.viewport, &mut self.other_viewports[slot]);
        let saved_pad = std::mem::replace(&mut self.pad_applied, 0);
        self.panes.scratch = Some(Scratch {
            pane: number,
            slot,
            saved_pad,
        });
        let out = f(self);
        if let Some(s) = self.panes.scratch.take() {
            std::mem::swap(&mut self.viewport, &mut self.other_viewports[s.slot]);
            self.pad_applied = s.saved_pad;
        }
        Some(out)
    }

    /// 他ペイン一時操作中か(IME 位置や対応括弧強調などは現在ペインのみ対象とするため)
    pub(crate) fn moving_other_pane(&self) -> bool {
        self.panes.scratch.is_some()
    }

    /// 全他ペインの表示位置を有効範囲内へ収める
    pub(crate) fn clamp_other_viewports(&mut self) {
        for n in self.other_numbers() {
            self.on_pane(n, Self::clamp_current_viewport);
        }
    }

    /// 編集で論理行が増減した際、他ペインの表示位置を見えている文字基準で追従させる
    pub(crate) fn follow_other_panes(&mut self, change: LineChange) {
        if !self.is_split() {
            return;
        }
        if let LineChange::Span { first, old, new } = change {
            for vp in &mut self.other_viewports {
                let top = follow_top(vp.top_line, first, old, new);
                if top != vp.top_line {
                    vp.top_line = top;
                    vp.top_row = 0;
                }
            }
        }
        self.clamp_other_viewports();
    }

    /// 編集後に再描画が必要な他ペイン矩形一覧。論理行 `first..=last`(None は末尾まで)が可視範囲と重なる場合のみ。
    /// 行数変化時(`to_end`)は縦スクロールバーも含める
    pub(crate) fn other_pane_rects(
        &mut self,
        first: usize,
        last: Option<usize>,
        to_end: bool,
    ) -> Vec<Rect> {
        let mut out = Vec::new();
        for n in self.other_numbers() {
            let Some(geo) = self.pane_geometry(n) else {
                continue;
            };
            let found = self.on_pane(n, |w| {
                let top = w.viewport.top_line;
                // 可視論理行範囲(折り返し時でも論理行数は表示行数以下)
                let bottom = top + geo.visible_rows() + 1;
                let seen = match last {
                    Some(l) => first <= bottom && l >= top,
                    None => bottom >= first,
                };
                seen.then(|| w.lines_rect(&geo, first, last)).flatten()
            });
            if let Some(Some(r)) = found {
                out.push(r);
                if to_end {
                    out.push(geo.vbar());
                }
            }
        }
        out
    }

    // ---- スクロール同期 ----

    /// ペイン `source` の表示位置が `old` から `new` へ変わった際、設定に従って同期相手ペインを同じ位置へ合わせる
    /// (縦は同じ段、横は同じ列のペイン。キャレットと選択は同期しない)
    pub(crate) fn sync_scroll_after(&mut self, source: usize, old: Viewport, new: Viewport) {
        if self.panes.syncing || self.panes.scratch.is_some() || !self.is_split() {
            return;
        }
        let v_moved = (old.top_line, old.top_row) != (new.top_line, new.top_row);
        let h_moved = old.left_col != new.left_col;
        let partners = sync_partners(
            self.panes.split,
            source,
            v_moved && self.prefs.sync_vscroll,
            h_moved && self.prefs.sync_hscroll,
        );
        if partners.is_empty() {
            return;
        }
        // 本文上端に見えている表示行(余白行を除いた基準)
        let pad = self.pad_of(source);
        let (body_top, body_row) = if new.top_line < pad {
            (0, 0)
        } else {
            (new.top_line - pad, new.top_row)
        };
        self.panes.syncing = true;
        for (n, v, h) in partners {
            self.on_pane(n, |w| {
                let vp = w.viewport;
                let (top, row) = if v {
                    (body_top + w.pad_applied, body_row)
                } else {
                    (vp.top_line, vp.top_row)
                };
                let left = if h { new.left_col } else { vp.left_col };
                w.scroll_to_pos(top, row, left);
            });
        }
        self.panes.syncing = false;
    }

    /// ホイール操作でポインタ下のペイン `number` を `dy` 行・`dx` 桁スクロールする(現在ペインは変えない)
    pub(crate) fn wheel_scroll_pane(&mut self, number: usize, dy: i64, dx: i64) {
        let before = self.viewport_of(number);
        self.on_pane(number, |w| {
            if dy != 0 {
                w.scroll_by_rows(dy);
            }
            if dx != 0 {
                w.scroll_by_cols(dx);
            }
        });
        // 現在ペインは `scroll_to_pos` 側で同期するため、他ペインのみここで同期する
        if number != self.panes.current {
            let after = self.viewport_of(number);
            self.sync_scroll_after(number, before, after);
        }
    }

    /// マウスポインタ直下のペイン番号
    pub(crate) fn pane_at_mouse(&self) -> Option<usize> {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if !self.is_split() {
            return None;
        }
        self.pane_layout()?.pane_at(x, y)
    }

    // ---- 分割構成の変更 ----

    /// 全ペイン状態のスナップショット。現在ペインの表示位置からはパネル余白行を除く
    fn snapshot_panes(&self) -> Vec<PaneCopy> {
        let cur = self.panes.current;
        let mut out = Vec::new();
        for n in self.panes.split.numbers() {
            if n == cur {
                let mut vp = self.viewport;
                vp.top_line = shifted_top(vp.top_line, self.pad_applied, 0);
                out.push((n, self.editor.pane_sel(), vp));
            } else if let Some(i) = self.other_index(n)
                && let (Some(sel), Some(vp)) = (
                    self.editor.other_panes().get(i),
                    self.other_viewports.get(i),
                )
            {
                out.push((n, *sel, *vp));
            }
        }
        out
    }

    /// スナップショットから分割構成・現在ペイン・各ペイン状態を再構築する。現在ペインにはパネル余白行を加算する
    fn install_panes(&mut self, split: Split, current: usize, mut states: Vec<PaneCopy>) {
        states.sort_by_key(|s| s.0);
        let Some(cur) = states.iter().find(|s| s.0 == current).copied() else {
            return;
        };
        let others: Vec<&PaneCopy> = states.iter().filter(|s| s.0 != current).collect();
        self.panes.split = split;
        self.panes.current = current;
        self.editor
            .set_panes(cur.1, others.iter().map(|s| s.1).collect());
        self.other_viewports = others.iter().map(|s| s.2).collect();
        let pad = self
            .base_geometry()
            .map_or(0, |g| self.panel_pad(g.metrics.line_height));
        let mut vp = cur.2;
        vp.top_line = shifted_top(vp.top_line, 0, pad);
        if vp.top_line < pad {
            vp.top_row = 0;
        }
        self.viewport = vp;
        self.pad_applied = pad;
    }

    /// 分割変更 `edits` を順に適用する。追加ペインは現在ペインのコピーとして初期化する
    pub(crate) fn apply_split_edits(&mut self, edits: &[SplitEdit]) {
        if self.panes.scratch.is_some() {
            return;
        }
        self.end_isearch();
        let mut changed = false;
        for &edit in edits {
            let current = self.panes.current;
            let Some(t) = transition(self.panes.split, edit, current) else {
                continue;
            };
            let old = self.snapshot_panes();
            let cur_state = old.iter().find(|s| s.0 == current).copied();
            let states: Vec<PaneCopy> = t
                .panes
                .iter()
                .filter_map(|(new_n, src)| {
                    let s = match src {
                        PaneSource::Old(o) => old.iter().find(|s| s.0 == *o)?,
                        PaneSource::CopyCurrent => cur_state.as_ref()?,
                    };
                    Some((*new_n, s.1, s.2))
                })
                .collect();
            // 表形式表示状態も新ペイン番号へ再マッピングする(追加ペインは現在ペイン状態を継承)
            self.panes.tables = remap_tables(&self.panes.tables, &t.panes, current);
            self.install_panes(t.split, t.current, states);
            changed = true;
        }
        if changed {
            self.after_split_changed();
        }
    }

    /// メニュー・キーからの分割コマンド実行
    pub(crate) fn split_menu_command(&mut self, menu: SplitMenu) {
        let edits = menu_edits(self.panes.split, menu, self.panes.current);
        self.apply_split_edits(&edits);
    }

    /// 分割バー位置・ペイン数変更後の後処理: 折り返し幅同期、表示範囲クランプ、パネル再配置、再描画
    pub(crate) fn after_split_changed(&mut self) {
        self.sync_wrap();
        self.clamp_viewport();
        self.relayout_panel();
        self.reset_blink();
        self.paint_all();
        self.sync_menu();
    }

    /// 現在ペインを `number` へ切り替える(キャレット表示ペインが移動する)
    pub(crate) fn set_current_pane(&mut self, number: usize) {
        if self.panes.scratch.is_some()
            || number == self.panes.current
            || !self.panes.split.numbers().contains(&number)
        {
            return;
        }
        // ペイン移動前にセル入力欄を確定する(確定不可時は移動しない)
        if !self.table_commit() {
            return;
        }
        self.end_isearch();
        let old = self.panes.current;
        // 他ペインへ移る際は選択ロックを解除する(選択範囲は維持)。追加カーソルは下の再構成で解除される
        self.stop_cursor_drag();
        self.editor.release_lock();
        self.end_auto_scroll();
        self.close_completion();
        let states = self.snapshot_panes();
        self.install_panes(self.panes.split, number, states);
        self.relayout_panel();
        self.reset_blink();
        let mut rects: Vec<Rect> = [old, number]
            .into_iter()
            .filter_map(|n| self.pane_geometry(n).map(|g| g.pane_rect()))
            .collect();
        if let Some(geo) = self.geometry() {
            rects.push(geo.status());
        }
        self.paint(&rects);
        self.update_ime_area();
        self.sync_menu();
    }

    /// Ctrl+Tab・Shift+Ctrl+Tab: 次(前)のペインへ移動する。端ペインからは次(前)のウィンドウへ移る
    pub(crate) fn step_window_or_pane(&mut self, forward: bool) {
        let others = if self.group_info.grouping {
            self.group_info.tabs_in_group > 1
        } else {
            self.windows.len() > 1
        };
        match step_pane(self.panes.split, self.panes.current, forward, others) {
            PaneStep::Pane(n) => self.set_current_pane(n),
            PaneStep::OtherWindow => self.requests.push(HubRequest::StepWindow { forward }),
        }
    }

    // ---- 分割バー・分割スイッチ ----

    /// 点 (x, y) にある分割バー・分割スイッチの種別
    pub(crate) fn split_target_at(&self, x: i32, y: i32) -> Option<DragKind> {
        let (h, v) = self.switches();
        if h.is_some_and(|r| r.contains_point(x, y)) {
            return Some(DragKind::NewHorz);
        }
        if v.is_some_and(|r| r.contains_point(x, y)) {
            return Some(DragKind::NewVert);
        }
        // ドッキングウィンドウと編集領域の境界
        if self
            .dock_boundary_rect()
            .is_some_and(|b| b.contains_point(x, y))
        {
            return Some(DragKind::DockEdge);
        }
        self.pane_layout()?.bar_at(x, y).map(DragKind::Bar)
    }

    /// マウスカーソル形状(分割バー・スイッチ上またはドラッグ中)。それ以外は None
    pub(crate) fn split_cursor(&self, x: i32, y: i32) -> Option<CursorIcon> {
        let kind = self
            .panes
            .drag
            .as_ref()
            .map(|d| d.kind)
            .or_else(|| self.split_target_at(x, y))?;
        Some(match kind {
            DragKind::Bar(SplitBarHit::Horz) | DragKind::NewHorz => CursorIcon::NsResize,
            DragKind::Bar(SplitBarHit::Vert) | DragKind::NewVert => CursorIcon::EwResize,
            DragKind::Bar(SplitBarHit::Cross) => CursorIcon::Move,
            DragKind::DockEdge => {
                if self.dock.side.is_some_and(DockSide::is_column) {
                    CursorIcon::EwResize
                } else {
                    CursorIcon::NsResize
                }
            }
        })
    }

    /// 押下位置が分割バーまたはスイッチなら、ダブルクリック処理(解除・中央分割)またはドラッグ開始して true
    pub(crate) fn split_mouse_down(&mut self, x: i32, y: i32) -> bool {
        let Some(kind) = self.split_target_at(x, y) else {
            return false;
        };
        let now = Instant::now();
        let limit = std::time::Duration::from_millis(u64::from(self.settings.double_click_ms()));
        let at = PhysicalPosition::new(f64::from(x), f64::from(y));
        let double = self.panes.last_click.is_some_and(|(t, p, k)| {
            k == kind
                && kind != DragKind::DockEdge
                && now.duration_since(t) <= limit
                && (p.x - at.x).abs() <= DOUBLE_CLICK_SLOP
                && (p.y - at.y).abs() <= DOUBLE_CLICK_SLOP
        });
        if double {
            self.panes.last_click = None;
            self.cancel_split_drag();
            let cur = self.panes.current;
            let edits: Vec<SplitEdit> = match kind {
                DragKind::Bar(SplitBarHit::Horz) => vec![drop_edit(true, row_of(cur) == 0)],
                DragKind::Bar(SplitBarHit::Vert) => vec![drop_edit(false, col_of(cur) == 0)],
                DragKind::Bar(SplitBarHit::Cross) => vec![
                    drop_edit(true, row_of(cur) == 0),
                    drop_edit(false, col_of(cur) == 0),
                ],
                DragKind::NewHorz => vec![SplitEdit::AddHorz { ratio: CENTER }],
                DragKind::NewVert => vec![SplitEdit::AddVert { ratio: CENTER }],
                // 境界ダブルクリックはないためここへは到達しない
                DragKind::DockEdge => Vec::new(),
            };
            self.apply_split_edits(&edits);
            return true;
        }
        self.panes.last_click = Some((now, at, kind));
        self.panes.drag = Some(SplitDrag {
            kind,
            start: at,
            marks: Vec::new(),
        });
        self.mouse_capture.capture(self.owner());
        true
    }

    /// 分割バーをドラッグ中か
    pub(crate) fn split_dragging(&self) -> bool {
        self.panes.drag.is_some()
    }

    /// ドラッグ中: ガイド矩形を更新する。押下位置からしきい値以上離れた後に表示開始する
    pub(crate) fn split_mouse_move(&mut self) {
        let Some(layout) = self.pane_layout() else {
            return;
        };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        // ドラッグ開始距離は OS 設定値を使用(タブドラッグと同じ)
        let scale = self.gfx.as_ref().map_or(1.0, |g| g.scale);
        let (drag_w, drag_h) = self.settings.drag_threshold(scale);
        let (dock_area, dock_bar) = (self.dock_drag_area(), self.dock_boundary_px());
        let Some(d) = &mut self.panes.drag else {
            return;
        };
        let far = (self.mouse.x - d.start.x).abs() >= f64::from(drag_w)
            || (self.mouse.y - d.start.y).abs() >= f64::from(drag_h);
        if d.marks.is_empty() && !far {
            return;
        }
        let (area, bar) = (layout.area, layout.bar);
        let marks = match d.kind {
            DragKind::Bar(SplitBarHit::Horz) | DragKind::NewHorz => {
                vec![drag_marker(area, bar, true, y)]
            }
            DragKind::Bar(SplitBarHit::Vert) | DragKind::NewVert => {
                vec![drag_marker(area, bar, false, x)]
            }
            DragKind::Bar(SplitBarHit::Cross) => vec![
                drag_marker(area, bar, true, y),
                drag_marker(area, bar, false, x),
            ],
            // ドッキングウィンドウ境界: 左右配置なら縦ガイド、上下配置なら横ガイド
            DragKind::DockEdge => dock_area.map_or_else(Vec::new, |(side, a)| {
                vec![if side.is_column() {
                    drag_marker(a, dock_bar, false, x)
                } else {
                    drag_marker(a, dock_bar, true, y)
                }]
            }),
        };
        let mut rects = std::mem::replace(&mut d.marks, marks.clone());
        rects.extend(marks);
        self.paint(&rects);
    }

    /// ドラッグをキャンセルする(Esc・フォーカス喪失時)。ドラッグ中だった場合は true
    pub(crate) fn cancel_split_drag(&mut self) -> bool {
        if !self.split_dragging() {
            return false;
        }
        let Some(d) = self.panes.drag.take() else {
            return false;
        };
        self.mouse_capture.release();
        if !d.marks.is_empty() {
            self.paint(&d.marks);
        }
        true
    }

    /// マウスボタン解放: 移動済みならその位置で再分割する(端まで移動時は分割解除)。ドラッグ中だった場合は true
    pub(crate) fn split_mouse_up(&mut self) -> bool {
        if !self.split_dragging() {
            return false;
        }
        let Some(d) = self.panes.drag.take() else {
            return false;
        };
        self.mouse_capture.release();
        if d.marks.is_empty() {
            return true;
        }
        // ドッキングウィンドウ境界: 離した位置でリサイズする(ガイド消去のため再描画)
        if d.kind == DragKind::DockEdge {
            self.paint(&d.marks);
            self.dock_resize_to((self.mouse.x as i32, self.mouse.y as i32));
            return true;
        }
        let Some(l) = self.pane_layout() else {
            return true;
        };
        let Some(base) = self.base_geometry() else {
            return true;
        };
        let (min_w, min_h) = pane_min_size(&base);
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        let (a, bar) = (l.area, l.bar);
        let horz = drag_bar(a.y, a.h, bar, min_h, y);
        let vert = drag_bar(a.x, a.w, bar, min_w, x);
        let mut edits: Vec<SplitEdit> = Vec::new();
        let mut moved = self.panes.split;
        match d.kind {
            DragKind::NewHorz => {
                if let DragResult::Move(ratio) = horz {
                    edits.push(SplitEdit::AddHorz { ratio });
                }
            }
            DragKind::NewVert => {
                if let DragResult::Move(ratio) = vert {
                    edits.push(SplitEdit::AddVert { ratio });
                }
            }
            // 上の分岐で処理済み
            DragKind::DockEdge => {}
            DragKind::Bar(hit) => {
                if matches!(hit, SplitBarHit::Horz | SplitBarHit::Cross) {
                    match horz {
                        DragResult::Move(r) => moved.horz = Some(r),
                        DragResult::Crush { keep_first } => {
                            edits.push(drop_edit(true, keep_first));
                        }
                    }
                }
                if matches!(hit, SplitBarHit::Vert | SplitBarHit::Cross) {
                    match vert {
                        DragResult::Move(r) => moved.vert = Some(r),
                        DragResult::Crush { keep_first } => {
                            edits.push(drop_edit(false, keep_first));
                        }
                    }
                }
            }
        }
        // ガイドを消し、位置変更と分割解除を適用する(解除は位置比率更新の後に適用)
        self.panes.split = moved;
        if edits.is_empty() {
            self.after_split_changed();
        } else {
            self.apply_split_edits(&edits);
        }
        true
    }

    // ---- 再読み込み後復元 ----

    /// 再読み込みで先頭へ戻る前に、他ペインのキャレット(行・桁)と表示位置(先頭行・左端桁)を退避する
    pub(crate) fn other_pane_targets(&self) -> Vec<(RestoreTarget, u32)> {
        let mut out = Vec::new();
        for (i, sel) in self.editor.other_panes().iter().enumerate() {
            let buf = &self.editor.doc.buffer;
            let line = buf.line_of(sel.sel.caret);
            let col = char_col_at(buf, line, sel.sel.caret);
            let vp = self.other_viewports.get(i).copied().unwrap_or_default();
            out.push((
                RestoreTarget {
                    line,
                    col,
                    top_line: Some(vp.top_line),
                },
                vp.left_col,
            ));
        }
        out
    }

    /// 再読み込み完了まで他ペインの復元先を保持する(空なら保持しない)
    pub(crate) fn remember_other_panes(&mut self, targets: Vec<(RestoreTarget, u32)>) {
        self.panes.reload = (!targets.is_empty()).then_some(targets);
    }

    /// 保持した他ペイン復元先を適用するのに必要な本文行数(読み込み中はその行まで到達してから復元する)
    pub(crate) fn other_panes_lines_needed(&self) -> usize {
        self.panes.reload.as_ref().map_or(0, |v| {
            v.iter()
                .map(|(t, _)| t.line.max(t.top_line.unwrap_or(0)) + 2)
                .max()
                .unwrap_or(0)
        })
    }

    /// 文書切り替え時に保持していた他ペイン位置を破棄する
    pub(crate) fn forget_other_panes(&mut self) {
        self.panes.reload = None;
    }

    /// 再読み込み完了時: 保持していた他ペインのキャレットと表示位置を行・桁ベースで復元する
    pub(crate) fn restore_other_panes(&mut self) {
        let Some(saved) = self.panes.reload.take() else {
            return;
        };
        if saved.len() != self.editor.other_pane_count() {
            return;
        }
        let buf = &self.editor.doc.buffer;
        let others: Vec<PaneSel> = saved
            .iter()
            .map(|(t, _)| PaneSel {
                sel: Selection::at(pos_near_chars(buf, t.line, t.col)),
                desired_col: None,
                caret_upstream: false,
                boxsel: None,
                lock: None,
                free_col: None,
            })
            .collect();
        self.editor.set_panes(self.editor.pane_sel(), others);
        for (vp, (t, left)) in self.other_viewports.iter_mut().zip(&saved) {
            vp.top_line = t.top_line.unwrap_or(0);
            vp.top_row = 0;
            vp.left_col = *left;
        }
        self.clamp_other_viewports();
    }
}
