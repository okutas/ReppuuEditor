//! ミニマップの app 側: 表示有無・単位行の数と位置、キャッシュの前提と再構築、再描画範囲、マウス、ツールチップ、
//! 表示の切り替え(設定ファイルの該当行のみを書き換える)。
//!
//! 縮尺・ミニマップ領域の矩形・キャッシュ構造・描画命令は `reppuu_view` の純粋な型・関数。ここはそれらを `Win` の状態へ橋渡しする。
//! キャッシュは毎フレーム描画開始時(`minimap_prepare`)に、現在の状態から決まる先頭行・表示範囲・各種マークに合わせ、
//! 再描画範囲を算出して描画対象に追加する。行内容の生成は描画時に行う(色分けのコールバックが必要なため)。
//! 単位行は、折り返さないときは論理行、折り返しているときは表示行(文書の先頭からの通し番号)。

use std::hash::{Hash, Hasher};

use reppuu_config::{Key, Value};
use reppuu_core::{LineChange, Outcome, RowLayout, RowRef};
use reppuu_platform::Rect;
use reppuu_view::{
    MINIMAP_TIP_CHARS, MinimapCache, MinimapGeom, MinimapMarks, minimap_dirty_rects,
    minimap_edit_rebuild, minimap_first_row, minimap_tip_range, minimap_tooltip_text,
    minimap_view_units,
};
use winit::dpi::PhysicalPosition;

use crate::app::Win;

/// 描画時の前提情報(矩形・表示スケール・全体の単位行数)
#[derive(Clone, Copy, Debug)]
pub(crate) struct MinimapFrame {
    pub geom: MinimapGeom,
    pub total: usize,
}

/// ミニマップをドラッグしている間の状態
#[derive(Clone, Copy, Debug)]
struct MinimapDrag {
    /// 選択を伸ばし続けるか(Shift を押して始めた)
    extend: bool,
    /// 最後に移った単位行
    last: usize,
}

/// ウィンドウごとのミニマップの状態
#[derive(Default)]
pub(crate) struct MinimapState {
    /// キャッシュ済みの行
    pub cache: MinimapCache,
    /// 前回マークを描画したときのマーク状態の署名
    marks_sig: u64,
    /// 現在の描画前提情報(非表示時は None)
    pub frame: Option<MinimapFrame>,
    drag: Option<MinimapDrag>,
    /// ツールチップを表示している論理行
    tip: Option<usize>,
}

impl Win {
    /// ミニマップを表示する設定か
    pub(crate) fn minimap_enabled(&self) -> bool {
        self.prefs.minimap
    }

    /// 現在のペインにおける (全体の単位行数, 本文先頭の単位行, 1 ページの単位行数)。
    /// 折り返し有効時の総数は、計測完了までは推定値
    fn minimap_units(&self) -> Option<(usize, usize, usize)> {
        let gfx = self.gfx.as_ref()?;
        let current = self.panes.current;
        let geo = self.pane_geometry(current)?;
        let vp = self.viewport_of(current);
        let body_line = vp.top_line.checked_sub(geo.top_pad);
        let page = geo.full_rows();
        let spec = self.rows.spec();
        if !spec.is_on() {
            let n = self.editor.doc.buffer.len_lines();
            return Some((n, body_line.unwrap_or(0), page));
        }
        let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        let n = usize::try_from(self.rows.total_rows().value).unwrap_or(usize::MAX);
        let top = body_line.map_or(0, |l| {
            let rows = self.rows.row_of_line(l, &layout).value;
            usize::try_from(rows).unwrap_or(usize::MAX) + vp.top_row as usize
        });
        Some((n, top, page))
    }

    /// キャッシュ前提キーを算出する: 本文の桁計算・表示倍率・折り返し設定が変わったらキャッシュを破棄する
    fn minimap_key(&self, geom: &MinimapGeom) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        geom.cols().hash(&mut h);
        geom.scale.to_bits().hash(&mut h);
        self.rows.spec().width().hash(&mut h);
        self.doc_type.id.hash(&mut h);
        self.tview().tab_width.hash(&mut h);
        if let Some(g) = self.gfx.as_ref() {
            g.metrics.cell_width.to_bits().hash(&mut h);
        }
        h.finish()
    }

    /// 描画前に呼ぶ。キャッシュを現在の状態(先頭行・表示範囲・マーク・前提キー)に合わせ、再描画範囲を返す
    /// (呼び出し側が描画対象に追加する)。描画前提 `mm.frame` も更新する。非表示時はキャッシュを持たない
    pub(crate) fn minimap_prepare(&mut self) -> Vec<Rect> {
        self.mm.frame = None;
        let Some(rect) = self.minimap_rect() else {
            if !self.mm.cache.is_empty() {
                self.mm.cache = MinimapCache::new();
            }
            return Vec::new();
        };
        let Some(scale) = self.gfx.as_ref().map(|g| g.scale) else {
            return Vec::new();
        };
        let Some((n, top, page)) = self.minimap_units() else {
            return Vec::new();
        };
        let geom = MinimapGeom { rect, scale };
        self.mm.cache.set_key(self.minimap_key(&geom));
        // 読み込み中は本文が増えるため毎回再構築する
        if self.editor.doc.is_loading() {
            self.mm.cache.invalidate_all();
        }
        // マーク状態が変わったら、キャッシュ行は保持したまま全体を再描画する
        let sig = MinimapMarks {
            bookmarks: self.editor.bookmarks().as_slice(),
            diff: self.editor.diff_marks().as_slice(),
            modified: self.editor.modified_lines(),
        }
        .signature();
        if sig != self.mm.marks_sig {
            self.mm.marks_sig = sig;
            self.mm.cache.repaint_all();
        }
        let first = minimap_first_row(n, geom.capacity(), page, top);
        self.mm
            .cache
            .set_window(first, geom.capacity().min(n.saturating_sub(first)));
        // 表ペインでは表示範囲を強調表示しない
        let view = (self.tview().show_minimap_view && !self.table_active())
            .then(|| minimap_view_units(top, page, n))
            .flatten();
        self.mm.cache.set_view(view);
        let dirty = self.mm.cache.take_dirty();
        self.mm.frame = Some(MinimapFrame { geom, total: n });
        minimap_dirty_rects(&dirty, &geom, first)
    }

    /// キャッシュを全破棄する(次回描画時に再構築する)
    pub(crate) fn minimap_invalidate(&mut self) {
        self.mm.cache.invalidate_all();
    }

    /// 本文が変更された(`change`)。キャッシュ行のうち再構築が必要な範囲を決める。`down` は変更行より下にも影響するか
    /// (折り返し時に下側の表示行位置がずれる・色分けの終了状態が変わった)
    pub(crate) fn minimap_edited(&mut self, change: LineChange, down: bool) {
        if !self.minimap_enabled() {
            return;
        }
        let (first_line, new_lines) = match change {
            LineChange::Span { first, new, .. } => (first, new.max(1)),
            _ => (0, 0),
        };
        let (first_unit, new_units) = match self.gfx.as_ref() {
            Some(gfx) if self.rows.spec().is_on() => {
                let layout = RowLayout::with_estimate(
                    &self.editor.doc.buffer,
                    &gfx.columns,
                    self.rows.spec(),
                )
                .with_rules(self.rows.rules());
                let first = self.rows.row_of_line(first_line, &layout).value;
                let count: usize = (first_line..first_line + new_lines)
                    .map(|l| layout.rows_in_line(l) as usize)
                    .sum();
                (usize::try_from(first).unwrap_or(usize::MAX), count)
            }
            _ => (first_line, new_lines),
        };
        let rebuild = minimap_edit_rebuild(change, first_unit, new_units, down);
        self.mm.cache.apply(&rebuild);
    }

    /// ミニマップの矩形と表示スケール(非表示時は None)
    fn minimap_geom(&self) -> Option<MinimapGeom> {
        let rect = self.minimap_rect()?;
        Some(MinimapGeom {
            rect,
            scale: self.gfx.as_ref()?.scale,
        })
    }

    /// 単位行 `unit` の先頭の本文位置(折り返し時はその表示行の先頭)
    fn minimap_unit_pos(&self, unit: usize) -> Option<usize> {
        let buf = &self.editor.doc.buffer;
        let spec = self.rows.spec();
        if !spec.is_on() {
            return Some(buf.line_start(unit));
        }
        let gfx = self.gfx.as_ref()?;
        let layout =
            RowLayout::with_estimate(buf, &gfx.columns, spec).with_rules(self.rows.rules());
        let (line, _) = self.rows.locate_row(unit as u64, &layout);
        let base = usize::try_from(self.rows.row_of_line(line, &layout).value).unwrap_or(0);
        let row = u32::try_from(unit.saturating_sub(base))
            .unwrap_or(u32::MAX)
            .min(layout.rows_in_line(line).saturating_sub(1));
        Some(layout.row_range(RowRef { line, row }).start)
    }

    /// 単位行 `unit` がある論理行
    fn minimap_unit_line(&self, unit: usize) -> Option<usize> {
        let spec = self.rows.spec();
        if !spec.is_on() {
            return Some(unit);
        }
        let gfx = self.gfx.as_ref()?;
        let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
            .with_rules(self.rows.rules());
        Some(self.rows.locate_row(unit as u64, &layout).0)
    }

    /// 単位行 `unit` の先頭へキャレットを移動し(`extend` なら選択を拡張)、その行が本文中央付近に来るようにスクロールする
    fn minimap_goto(&mut self, unit: usize, extend: bool) {
        let Some(pos) = self.minimap_unit_pos(unit) else {
            return;
        };
        let before = self.begin_snapshot();
        self.editor.set_caret_at(pos, extend, false);
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
        self.center_caret_line();
    }

    /// 点 (x, y) がミニマップ内なら (矩形と表示スケール, 先頭の単位行, 全体の単位行数) を返す
    fn minimap_at(&self, x: i32, y: i32) -> Option<(MinimapGeom, usize, usize)> {
        let geom = self.minimap_geom()?;
        if !geom.rect.contains_point(x, y) {
            return None;
        }
        let (n, _, _) = self.minimap_units()?;
        Some((geom, self.mm.cache.first(), n))
    }

    // ---- マウス ----

    /// 左ボタン押下。ミニマップ内なら true を返して処理する。押下位置の行へ移動し、ドラッグを開始する
    /// (マウスキャプチャを取得する)。移動履歴には押下時の 1 回だけ記録する。表ペイン時は何もしない
    pub(crate) fn minimap_mouse_down(&mut self, x: i32, y: i32) -> bool {
        let Some((geom, first, total)) = self.minimap_at(x, y) else {
            return false;
        };
        if self.table_active() {
            return true;
        }
        let Some(unit) = geom.unit_at(y, first, total) else {
            return true;
        };
        self.record_jump_origin();
        let extend = self.modifiers.shift_key();
        self.mm.drag = Some(MinimapDrag { extend, last: unit });
        self.mouse_capture.capture(self.owner());
        self.minimap_goto(unit, extend);
        true
    }

    /// ミニマップをドラッグ中か
    pub(crate) fn minimap_dragging(&self) -> bool {
        self.mm.drag.is_some()
    }

    /// マウス移動。ミニマップで処理する場合は true(ドラッグ中、または他操作未開始でミニマップ上にある場合)
    pub(crate) fn minimap_mouse_move(&mut self, pos: PhysicalPosition<f64>) -> bool {
        let (x, y) = (pos.x as i32, pos.y as i32);
        if let Some(drag) = self.mm.drag {
            let (Some(geom), (total, _, _)) = (
                self.minimap_geom(),
                self.minimap_units().unwrap_or_default(),
            ) else {
                return true;
            };
            if let Some(unit) = geom.unit_at(y, self.mm.cache.first(), total)
                && unit != drag.last
            {
                self.mm.drag = Some(MinimapDrag { last: unit, ..drag });
                self.minimap_goto(unit, drag.extend);
            }
            return true;
        }
        // ほかの操作(本文・スクロールバー・パネルのドラッグ)の最中は、ミニマップは反応しない
        if self.text_drag.is_some() || self.bar_drag.is_some() || self.panel_drag {
            return false;
        }
        let inside = self.minimap_at(x, y);
        self.sync_minimap_tooltip(inside.map(|(g, first, total)| (g, first, total, y)));
        if inside.is_some()
            && let Some(w) = &self.window
        {
            // ミニマップ上のカーソル形状は矢印
            w.set_cursor(winit::window::CursorIcon::Default);
        }
        inside.is_some()
    }

    /// 左ボタン解放。ドラッグ中だった場合は true
    pub(crate) fn minimap_mouse_up(&mut self) -> bool {
        if self.mm.drag.take().is_none() {
            return false;
        }
        self.mouse_capture.release();
        true
    }

    /// マウスがウィンドウ外へ出た
    pub(crate) fn minimap_cursor_left(&mut self) {
        self.sync_minimap_tooltip(None);
    }

    /// ドラッグ操作を中断する(ウィンドウがフォーカスを失ったとき)。ドラッグ中だった場合は true
    pub(crate) fn minimap_cancel_drag(&mut self) -> bool {
        self.mm.drag.take().is_some()
    }

    // ---- ツールチップ ----

    /// ミニマップ上のマウス位置に合わせてツールチップの表示・切り替え・非表示を行う。`at` は
    /// (矩形と表示スケール, 先頭の単位行, 全体の単位行数, マウスの y)。ミニマップ外は None。
    /// ツールバー・タブバー・ファンクションキーバーも同じツールチップを共有するため、非表示にするのは他の要素が表示していないときのみ
    fn sync_minimap_tooltip(&mut self, at: Option<(MinimapGeom, usize, usize, i32)>) {
        let target = at.and_then(|(geom, first, total, y)| {
            let unit = geom.unit_at(y, first, total)?;
            let line = self.minimap_unit_line(unit)?;
            Some((line, geom.row_y(unit, first), geom))
        });
        let line = target.map(|(line, _, _)| line);
        if line == self.mm.tip {
            return;
        }
        let had = self.mm.tip.is_some();
        self.mm.tip = line;
        match target {
            Some((line, y, geom)) => {
                let text = self.minimap_tip_text(line);
                let rect = Rect::new(geom.rect.x, y, geom.rect.w, geom.pitch());
                self.tooltip.show(&text, rect);
            }
            None if had
                && self.tooltip_for.is_none()
                && self.tab_tip_for.is_none()
                && self.fkey_tip_for.is_none() =>
            {
                self.tooltip.hide();
            }
            None => {}
        }
    }

    /// 論理行 `line` から 3 行分のツールチップ文字列を返す
    fn minimap_tip_text(&self, line: usize) -> String {
        let buf = &self.editor.doc.buffer;
        let range = minimap_tip_range(line, buf.len_lines());
        let lines: Vec<String> = buf
            .lines_from(range.start, range.len(), MINIMAP_TIP_CHARS * 4)
            .into_iter()
            .map(|l| match l.long.then(|| buf.long_line(l.start)).flatten() {
                Some(ll) => ll.window(buf, 0, MINIMAP_TIP_CHARS as u32).2,
                None => l.text,
            })
            .collect();
        minimap_tooltip_text(&lines)
    }

    /// ツールチップを非表示にする(表示切り替え・文書入れ替え時)
    fn hide_minimap_tip(&mut self) {
        if self.mm.tip.take().is_some() {
            self.tooltip.hide();
        }
    }

    // ---- 表示の切り替え(表示(V)の「ミニマップ」) ----

    /// キャッシュ・ドラッグ状態・ツールチップを破棄する(表示切り替え・幅変更時)
    pub(crate) fn minimap_reset(&mut self) {
        self.mm.cache = MinimapCache::new();
        self.mm.frame = None;
        if self.mm.drag.take().is_some() {
            self.mouse_capture.release();
        }
        self.hide_minimap_tip();
    }

    /// ミニマップの表示・非表示を切り替える。設定ファイルの該当行だけを更新し、レイアウトを再適用する
    /// (右端折り返し時は本文幅が変わるため、折り返しも再計算する)
    pub(crate) fn toggle_minimap(&mut self) {
        let on = !self.prefs.minimap;
        self.prefs.minimap = on;
        self.settings_values.set(Key::ViewMinimap, &Value::Bool(on));
        self.settings_changed();
        self.save_view_flag(Key::ViewMinimap, on);
        self.minimap_reset();
        self.sync_wrap();
        self.apply_view_layout();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/minimap_ui/tests.rs"]
mod tests;
