//! ファンクションキーバーの app 側実装: キーと修飾キーからコマンドを引く関数、ボタン内容(機能名・有効状態)の構築、
//! 修飾キー変化への追従、マウス処理、ツールチップ、表示切り替え。
//!
//! コンポーネント(配置、文字位置、当たり判定、ホバー・押下状態、描画命令)は `reppuu_ui::FunctionKeys`。
//! コマンドはキー押下時に参照する本文テーブル(`keytable`)と同じ表で引く(別テーブルを持たない)。
//! 機能名と有効状態の規則はメニュー表(`menu::command_label`・`menu::command_state`)を参照する。
//! 押下時はメニューやツールバーと同じ `run_command` を呼ぶ。

use reppuu_config::{Key, Value};
use reppuu_platform::{DrawItem, Rect, UiFont};
use reppuu_ui::{FunctionKeyCell, FunctionKeyPress, function_keys_height};
use winit::dpi::PhysicalPosition;
use winit::keyboard::ModifiersState;

use crate::app::Win;
use crate::keymap::AppCommand;
use crate::keytable::{function_key_label, function_key_stroke, lookup_text};
use crate::menu::{MenuFacts, command_full_name, command_label, command_state, tooltip_name};
use crate::tabbar_ui::{band_font_height, measure_with};

/// 帯が見る修飾キー(Shift・Ctrl・Alt)
const BAND_MODS: ModifiersState = ModifiersState::SHIFT
    .union(ModifiersState::CONTROL)
    .union(ModifiersState::ALT);

/// ファンクションキー `index`(0 から)と修飾キー `mods` に当たるコマンド。キーを押したときと同じ、本文の表で引く
/// (帯は、表のペインのキーを見ない)。割り当てが無ければ None
pub(crate) fn function_key_command(index: usize, mods: ModifiersState) -> Option<AppCommand> {
    lookup_text(function_key_stroke(index, mods.intersection(BAND_MODS))?)
}

/// ボタン 1 つ分の表示内容。機能名はコマンドのメニュー文言からアクセスキー括弧・`&`・末尾の「...」を除いたもの
/// (未割り当て・文言なしの場合は空)。押下可能なのは、割り当てがあり、かつメニューで有効なとき
pub(crate) fn function_key_cell(
    index: usize,
    mods: ModifiersState,
    facts: &MenuFacts,
) -> FunctionKeyCell {
    match function_key_command(index, mods) {
        Some(cmd) => FunctionKeyCell {
            name: command_label(cmd).map(tooltip_name).unwrap_or_default(),
            enabled: command_state(cmd, facts).enabled,
        },
        None => FunctionKeyCell::default(),
    }
}

/// ツールチップの文字列: 「機能の名前 (キー)」。下の階層の項目は「見出し ▸ 項目 (キー)」。
/// 割り当てが無い・メニューに文言が無いキーには出さない(None)
pub(crate) fn function_key_tip(index: usize, mods: ModifiersState) -> Option<String> {
    let cmd = function_key_command(index, mods)?;
    let name = command_full_name(cmd)?;
    Some(format!("{name} ({})", function_key_label(index, mods)))
}

impl Win {
    /// 帯を出しているか(設定による)
    pub(crate) fn function_keys_visible(&self) -> bool {
        self.prefs.function_keys
    }

    /// バーの高さ(物理ピクセル。非表示時は 0)。UI フォント高は `sync_function_keys_font` で計測したもの
    pub(crate) fn function_keys_px(&self) -> i32 {
        if !self.function_keys_visible() {
            return 0;
        }
        self.gfx
            .as_ref()
            .map_or(0, |g| function_keys_height(g.scale, self.fkey_font_h))
    }

    /// バーの高さを決める UI フォント高を再計測する(表示時のみ)。高さが変わったら true
    pub(crate) fn sync_function_keys_font(&mut self) -> bool {
        if !self.function_keys_visible() {
            return false;
        }
        let Some(font_h) = self.gfx.as_ref().map(|g| band_font_height(&self.prefs, g)) else {
            return false;
        };
        let before = self.function_keys_px();
        self.fkey_font_h = font_h;
        before != self.function_keys_px()
    }

    /// 表示に使う修飾キー: ウィンドウがフォーカスを持っているときの今の値(Shift・Ctrl・Alt だけ)。
    /// フォーカスが無いときは、修飾キーなしの表示に戻す
    pub(crate) fn function_keys_display_mods(&self) -> ModifiersState {
        if self.focused {
            self.modifiers.intersection(BAND_MODS)
        } else {
            ModifiersState::empty()
        }
    }

    /// バーを現在の区画で再配置する(変わっていなければ何もしない)
    pub(crate) fn layout_function_keys(&mut self) {
        let Some(scale) = self.gfx.as_ref().map(|g| g.scale) else {
            return;
        };
        let Some(geo) = self.base_geometry() else {
            return;
        };
        self.fkeys.layout(
            geo.function_keys_area(),
            scale,
            self.prefs.function_keys_group,
            self.prefs.function_keys_bottom,
        );
    }

    /// 12 個のボタン内容を現在の修飾キーと状態から再取得し、コンポーネントに渡す。変わったら true(再描画が必要)
    fn refresh_function_key_cells(&mut self) -> bool {
        let mods = self.function_keys_display_mods();
        let facts = self.menu_facts();
        self.apply_function_key_cells(mods, facts)
    }

    /// 修飾キー `mods`・状態 `facts` に対応する表示内容をコンポーネントに渡し、渡した状態を記憶する。変わったら true
    fn apply_function_key_cells(&mut self, mods: ModifiersState, facts: MenuFacts) -> bool {
        let cells: Vec<FunctionKeyCell> = (0..reppuu_ui::FUNCTION_KEY_COUNT)
            .map(|i| function_key_cell(i, mods, &facts))
            .collect();
        self.fkey_synced = Some(facts);
        self.fkey_shown_mods = mods;
        self.fkeys.set_cells(&cells)
    }

    /// イベント処理完了時(`about_to_wait`)と修飾キー変化時に呼ぶ。
    /// 状態または修飾キーが前回と変わっていたら内容を再取得し、変化があった場合のみバーを再描画する。
    /// 非表示時は何もしない
    pub(crate) fn sync_function_keys(&mut self) {
        if !self.function_keys_visible() {
            return;
        }
        let mods = self.function_keys_display_mods();
        let facts = self.menu_facts();
        if self.fkey_synced.as_ref() == Some(&facts) && self.fkey_shown_mods == mods {
            return;
        }
        if self.apply_function_key_cells(mods, facts) {
            self.repaint_function_keys();
        }
        // 修飾キーが変わると、ホバー中ボタンのツールチップも変わる
        self.sync_function_keys_tooltip();
    }

    /// バーのみを再描画する(ホバー・押下・内容変更時)
    pub(crate) fn repaint_function_keys(&mut self) {
        if !self.function_keys_visible() {
            return;
        }
        self.layout_function_keys();
        let band = self.fkeys.band();
        if band.w > 0 && band.h > 0 {
            self.paint(&[band]);
        }
    }

    /// `rects` を描くときに重ねる帯の描画命令。出さないとき・帯に重ならないときは None
    pub(crate) fn function_keys_layer(&mut self, rects: &[Rect]) -> Option<(Rect, Vec<DrawItem>)> {
        if !self.function_keys_visible() {
            return None;
        }
        self.layout_function_keys();
        let band = self.fkeys.band();
        if !rects.iter().any(|r| r.intersect(&band).is_some()) {
            return None;
        }
        // 初回描画でも表示内容(機能名・有効状態)が適用済みの状態にする
        self.refresh_function_key_cells();
        let gfx = self.gfx.as_ref()?;
        let measure = measure_with(gfx, UiFont::Tabs);
        let mut items = Vec::new();
        self.fkeys.draw(&mut items, &self.palette, &measure);
        Some((band, items))
    }

    // ---- マウス ----

    /// 左ボタンを押した。帯の中なら true(帯が扱う。本文・パネルのフォーカスはそのまま)。押せるボタンなら、マウスを捕まえる
    pub(crate) fn function_keys_mouse_down(&mut self, x: i32, y: i32) -> bool {
        if !self.function_keys_visible() {
            return false;
        }
        self.layout_function_keys();
        // 押下時点の修飾キーの組み合わせでコマンドを実行するため、内容を最新にしておく
        self.refresh_function_key_cells();
        match self.fkeys.mouse_down(x, y) {
            FunctionKeyPress::Outside => false,
            FunctionKeyPress::Dead => true,
            FunctionKeyPress::Button(_) => {
                self.fkey_press_mods = self.function_keys_display_mods();
                self.mouse_capture.capture(self.owner());
                self.repaint_function_keys();
                true
            }
        }
    }

    /// マウス移動。バーが処理するなら true(ボタン押下中、またはバー上で別操作を開始していないとき)
    pub(crate) fn function_keys_mouse_move(&mut self, pos: PhysicalPosition<f64>) -> bool {
        if !self.function_keys_visible() {
            return false;
        }
        let (x, y) = (pos.x as i32, pos.y as i32);
        // 押下中は領域外へ出ても移動を追跡する(押下色の表示は同じボタン上にある間だけ維持)
        if self.fkeys.pressed().is_some() {
            if self.fkeys.mouse_move(x, y) {
                self.repaint_function_keys();
            }
            return true;
        }
        // 本文・スクロールバー・パネルで始めたドラッグが帯の上に来ても、帯は反応しない
        if self.text_drag.is_some() || self.bar_drag.is_some() || self.panel_drag {
            return false;
        }
        self.layout_function_keys();
        if self.fkeys.mouse_move(x, y) {
            self.repaint_function_keys();
        }
        self.sync_function_keys_tooltip();
        let inside = self.fkeys.contains(x, y);
        if inside && let Some(w) = &self.window {
            // 帯の上のマウスの形は矢印
            w.set_cursor(winit::window::CursorIcon::Default);
        }
        inside
    }

    /// 左ボタンを離した。ボタン押下中だったなら true。同じボタン上で離した場合は、押下時の修飾キーに対応する
    /// コマンドをメニュー・ツールバーと同じ経路で実行する
    pub(crate) fn function_keys_mouse_up(&mut self) -> bool {
        if self.fkeys.pressed().is_none() {
            return false;
        }
        self.mouse_capture.release();
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        let hit = self.fkeys.mouse_up(x, y);
        self.repaint_function_keys();
        self.sync_function_keys_tooltip();
        let cmd = hit.and_then(|i| function_key_command(i, self.fkey_press_mods));
        if let Some(cmd) = cmd {
            self.clear_status_notice();
            self.run_command(cmd);
        }
        true
    }

    /// マウスがウィンドウの外へ出た
    pub(crate) fn function_keys_cursor_left(&mut self) {
        if self.fkeys.mouse_leave() {
            self.repaint_function_keys();
        }
        self.sync_function_keys_tooltip();
    }

    /// 押下状態を解除する(ウィンドウがフォーカスを失ったとき)。押下中だったなら true
    pub(crate) fn function_keys_cancel_press(&mut self) -> bool {
        let was = self.fkeys.cancel_press();
        if was {
            self.repaint_function_keys();
        }
        was
    }

    /// バーの状態をリセットする(表示・非表示・配置変更時): 押下・ホバー状態とツールチップ
    pub(crate) fn function_keys_reset(&mut self) {
        if self.fkeys.cancel_press() {
            self.mouse_capture.release();
        }
        self.fkeys.set_hover(None);
        if self.fkey_tip_for.take().is_some() {
            self.tooltip.hide();
        }
        self.fkey_synced = None;
    }

    // ---- ツールチップ ----

    /// ホバー中ボタンと修飾キーに合わせてツールチップを表示・更新・非表示にする。
    /// ツールバー・タブバーも同じツールチップを共有するため、他が表示していない場合のみ消去する
    fn sync_function_keys_tooltip(&mut self) {
        let mods = self.function_keys_display_mods();
        let target = self.fkeys.hover().map(|i| (i, mods));
        if target == self.fkey_tip_for {
            return;
        }
        let had = self.fkey_tip_for.is_some();
        self.fkey_tip_for = target;
        let shown = target.and_then(|(i, m)| {
            let text = function_key_tip(i, m)?;
            Some((text, self.fkeys.button_rect(i)?))
        });
        match shown {
            Some((text, rect)) => self.tooltip.show(&text, rect),
            None if had && self.tooltip_for.is_none() && self.tab_tip_for.is_none() => {
                self.tooltip.hide();
            }
            None => {}
        }
    }

    // ---- 表示の切り替え(表示(V)の「ファンクションキー」) ----

    /// バーの表示・非表示を切り替える。設定ファイルの `[view]` の該当行のみを書き換え、レイアウトを再適用する
    pub(crate) fn toggle_function_keys(&mut self) {
        let on = !self.prefs.function_keys;
        self.prefs.function_keys = on;
        self.settings_values
            .set(Key::ViewFunctionKeys, &Value::Bool(on));
        self.settings_changed();
        self.save_view_flag(Key::ViewFunctionKeys, on);
        self.function_keys_reset();
        self.apply_view_layout();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/fkey_ui/tests.rs"]
mod tests;
