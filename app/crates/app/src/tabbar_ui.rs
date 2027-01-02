//! タブバーの app 側: 再配置、描画層、マウス(クリック・ダブルクリック・ホイール・ツールチップ)、
//! 右端の▼一覧、タブバーの表示切り替え(設定ファイルの該当行のみを書き換える)。
//!
//! コンポーネント(位置、当たり判定、ホバー・押下状態、描画命令)は `reppuu_ui::TabBar`。タブ文字列・一覧項目の決め方は
//! `tabs.rs`。どのウィンドウのタブバーにも、開いているすべてのウィンドウを開いた順に並べ、そのウィンドウ自身を現在のタブとして示す。

use std::time::{Duration, Instant};

use reppuu_config::{Id, Key, Value, tr};
use reppuu_platform::{DrawItem, Rect, UiFont};
use reppuu_ui::{EndButton, TabHit, TabPress, UiMeasure, step_tab, tab_vertical_width};
use reppuu_view::strings;
use winit::dpi::PhysicalPosition;
use winit::event::MouseScrollDelta;

use crate::app::{Gfx, HubRequest, Win};
use crate::config::Prefs;
use crate::edit::{DOUBLE_CLICK_SLOP, Notice};
use crate::groups::CloseScope;
use crate::keymap::AppCommand;
use crate::tabs::{TabListAction, middle_click_close, tab_items, tab_list, tab_options};
use crate::winlist::WinInfo;

/// 文字の幅を測れない描画層のときの見積もり(DIP。半角と、それ以外)
const ESTIMATE_NARROW_DIP: f32 = 7.0;
const ESTIMATE_WIDE_DIP: f32 = 14.0;
/// タブの上のホイールで、1 つ切り替える目盛りの数。タッチパッドの細かい動き(ピクセル)の換算にも使う
const WHEEL_PIXELS_PER_NOTCH: f64 = 120.0;

/// 文字の高さを測れない描画層で使う、パネル UI フォントの高さ見積もり(DIP。9pt フォントの高さ)
const ESTIMATE_PANEL_HEIGHT_DIP: f32 = 15.0;

/// 描画層の UI フォント(種類は `font`)で文字幅(物理ピクセル)を計測する関数。計測できない描画層では見積もる
pub(crate) fn measure_with(gfx: &Gfx, font: UiFont) -> impl Fn(&str) -> i32 + '_ {
    let scale = gfx.scale as f32;
    move |text: &str| {
        gfx.renderer
            .ui_text_width(font, text)
            .unwrap_or_else(|| {
                text.chars()
                    .map(|c| {
                        if c.is_ascii() {
                            ESTIMATE_NARROW_DIP
                        } else {
                            ESTIMATE_WIDE_DIP
                        }
                    })
                    .sum::<f32>()
                    * scale
            })
            .ceil() as i32
    }
}

/// パネル UI フォント計測オブジェクトの所有者(`Env::ui` に `ui()` を渡す。所有者が生存している間だけ有効)
pub(crate) struct PanelMeasure<F: Fn(&str) -> i32> {
    width: F,
    height: i32,
}

impl<F: Fn(&str) -> i32> PanelMeasure<F> {
    pub(crate) fn ui(&self) -> UiMeasure<'_> {
        UiMeasure {
            width: &self.width,
            height: self.height,
        }
    }
}

/// パネル UI フォント(`UiFont::Panel`)の計測オブジェクトを作る。高さが計測できない描画層では見積もる
pub(crate) fn panel_measure(gfx: &Gfx) -> PanelMeasure<impl Fn(&str) -> i32 + '_> {
    let height = gfx
        .renderer
        .ui_font_height(UiFont::Panel)
        .unwrap_or_else(|| (ESTIMATE_PANEL_HEIGHT_DIP * gfx.scale as f32).ceil() as i32);
    PanelMeasure {
        width: measure_with(gfx, UiFont::Panel),
        height,
    }
}

/// バー(タブバー・ファンクションキーバー)の 1 段の高さに渡す UI フォントの高さ(物理ピクセル)。
/// タブフォントの指定(名前または大きさ)があるときだけ計測する。指定が無いときは 0(OS の UI フォントに収まる高さ)
pub(crate) fn band_font_height(prefs: &Prefs, gfx: &Gfx) -> i32 {
    let custom_font = !prefs.tab_font_face.is_empty() || prefs.tab_font_size_pt > 0.0;
    if custom_font {
        gfx.renderer.ui_font_height(UiFont::Tabs).unwrap_or(0)
    } else {
        0
    }
}

impl Win {
    /// タブバーを出しているか(設定による)
    pub(crate) fn tabbar_visible(&self) -> bool {
        self.prefs.tab.show
    }

    /// タブバーを縦に並べて(右・左に置いて)出しているか
    pub(crate) fn tabbar_vertical(&self) -> bool {
        self.tabbar_visible() && self.prefs.tab.position.is_vertical()
    }

    /// 上・下に置いたタブバーの帯の高さ(物理ピクセル。出さないとき・縦に並べるときは 0。多段のときは段の数だけ高い)
    pub(crate) fn tabbar_px(&self) -> i32 {
        if self.tabbar_visible() && !self.tabbar_vertical() {
            self.tabbar.height()
        } else {
            0
        }
    }

    /// 縦に並べたタブバーの幅(物理ピクセル。縦に並べないときは 0)
    pub(crate) fn tabbar_side_px(&self, scale: f64) -> i32 {
        if self.tabbar_vertical() {
            tab_vertical_width(scale)
        } else {
            0
        }
    }

    /// タブの並び・現在のタブ・設定をコンポーネントに渡して再配置する。戻り値は (バーの高さが変わったか, 再描画が必要か)
    pub(crate) fn sync_tabbar(&mut self) -> (bool, bool) {
        let before = self.tabbar_px();
        let mut redraw = false;
        if self.tabbar_visible() {
            // 右端のボタン: グループ化で、閉じるボタンが今のタブだけを閉じる設定のとき以外は、今のタブを閉じる[×]。
            // それ以外は、編集の全終了[XX]
            let end =
                crate::tabs::end_button_for(self.group_info.grouping, self.prefs.tab.close_one);
            redraw |= self.tabbar.set_options(tab_options(&self.prefs.tab, end));
            self.shown_tabs =
                crate::tabs::tabs_to_show(&self.windows, self.key, self.group_info.grouping);
            let current = self.shown_tabs.iter().position(|w| w.key == self.key);
            let items = self.with_tab_ctx(|ctx| tab_items(&self.shown_tabs, ctx));
            redraw |= self.tabbar.set_tabs(&items, current);
            redraw |= self.layout_tabbar();
        }
        (before != self.tabbar_px(), redraw)
    }

    /// 現在の幅・表示スケールで再配置する(変化が無ければ何もしない)。再配置したら true。
    /// 下配置では段数が決まってからバー上端の y を決める。縦配置では区画領域(ツールバー下端〜ステータスバー上端)
    /// いっぱいに配置する
    pub(crate) fn layout_tabbar(&mut self) -> bool {
        let Some((width, scale)) = self.gfx.as_ref().map(|g| (g.size.width as i32, g.scale)) else {
            return false;
        };
        let mut relaid = false;
        for _ in 0..2 {
            let Some(band) = self.geometry().map(|g| g.tabbar_area()) else {
                return relaid;
            };
            let area = if self.tabbar_vertical() {
                band
            } else {
                Rect::new(0, band.y, width, 0)
            };
            let Win {
                gfx, tabbar, prefs, ..
            } = self;
            let Some(gfx) = gfx else { return relaid };
            // タブフォントの高さ(指定があるときだけ。表示スケール変更で高さも変わるため、再配置のたびに伝える)
            relaid |= tabbar.set_font_height(band_font_height(prefs, gfx));
            let measure = measure_with(gfx, UiFont::Tabs);
            relaid |= tabbar.layout_in(area, scale, &measure);
        }
        relaid
    }

    /// タブフォント設定(名前・大きさ)を描画層に渡す(ウィンドウ作成直後。再配置と再描画は呼び出し側)
    pub(crate) fn send_tab_font(&mut self) {
        let (face, size) = (
            self.prefs.tab_font_face.clone(),
            self.prefs.tab_font_size_pt,
        );
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer.set_ui_font(&face, size);
        }
    }

    /// タブフォント設定が変更された: 描画層に渡し、文字幅と 1 段の高さを再計測して本文を再配置する(即時反映)
    pub(crate) fn apply_tab_font(&mut self) {
        self.send_tab_font();
        self.tabbar.invalidate_text();
        // ツールバーのテキストボタンも同じフォントなので幅を再計測する
        self.toolbar_built = None;
        self.sync_top_band();
        // ファンクションキーバーの高さも同じ UI フォントで決まる(タブバー位置がその高さに依存するため先に再計測する)
        let keys_height_changed = self.sync_function_keys_font();
        if self.gfx.is_some() {
            let tabs_height_changed = self.tabbar_visible() && self.sync_tabbar().0;
            if tabs_height_changed || keys_height_changed {
                self.apply_tabbar_layout();
                return;
            }
        }
        self.paint_all();
    }

    /// タブバー領域のみ再描画する(ホバー・押下・タブ変更時)
    pub(crate) fn repaint_tabbar(&mut self) {
        let band = self.tabbar.band();
        if self.tabbar_visible() && band.w > 0 && band.h > 0 {
            self.paint(&[band]);
        }
    }

    /// `rects` を描くときに重ねるタブバーの帯の描画命令。出さないとき・帯に重ならないときは None
    pub(crate) fn tabbar_layer(&mut self, rects: &[Rect]) -> Option<(Rect, Vec<DrawItem>)> {
        if !self.tabbar_visible() {
            return None;
        }
        self.layout_tabbar();
        let band = self.tabbar.band();
        if !rects.iter().any(|r| r.intersect(&band).is_some()) {
            return None;
        }
        let mut items = Vec::new();
        self.tabbar.draw(&mut items, &self.palette);
        Some((band, items))
    }

    /// 開いているウィンドウ情報が変化した(ハブから)。タブを再構築し、バーの高さが変わったら本文を再配置する
    pub(crate) fn tabs_changed(&mut self) {
        if !self.tabbar_visible() || self.gfx.is_none() {
            return;
        }
        let (height_changed, redraw) = self.sync_tabbar();
        if height_changed {
            self.apply_tabbar_layout();
        } else if redraw {
            self.repaint_tabbar();
        }
    }

    /// バーの高さが変わったため、本文領域に合わせてパネル・表示位置・キャレットを調整して全体を再描画する
    fn apply_tabbar_layout(&mut self) {
        self.sync_top_band();
        // 縦のタブバーの出し入れでペインの幅が変わるので、右端で折り返しているときは折り返し桁を合わせる
        self.sync_wrap();
        self.relayout_panel();
        self.clamp_viewport();
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// タブバー設定(表示/非表示・配置位置など)が変更された。コンポーネントの状態を破棄して再配置し、上端バーの高さを描画層に伝える
    /// (本文の再配置と再描画は呼び出し側)
    pub(crate) fn tabbar_prefs_changed(&mut self) {
        if self.tabbar.cancel_press() {
            self.mouse_capture.release();
        }
        self.tabbar.set_hover(None);
        self.tab_right = None;
        self.hide_tab_tip();
        self.sync_tabbar();
        self.sync_top_band();
    }

    /// 表示(V) の「タブバー」: 出す・隠す。設定ファイルのその行だけを書き換える
    pub(crate) fn toggle_tab_bar(&mut self) {
        let on = !self.prefs.tab.show;
        self.prefs.tab.show = on;
        self.settings_values.set(Key::TabBarShow, &Value::Bool(on));
        self.settings_changed();
        let loc = self.config_loc.clone();
        if let Err((path, reason)) = crate::settings_ui::write_changes(
            &*self.file_store,
            loc.as_ref(),
            &[(Key::TabBarShow, Value::Bool(on))],
        ) {
            self.notices
                .push(Notice::Error(strings::settings_write_failed(
                    &path, &reason,
                )));
        }
        self.tabbar_prefs_changed();
        self.apply_tabbar_layout();
    }

    /// ウィンドウ(W) ▸ タブ の「グループ化」: 入・切。設定ファイルのその行だけを書き換える
    pub(crate) fn toggle_tab_group(&mut self) {
        let on = !self.prefs.tab.group;
        self.prefs.tab.group = on;
        self.settings_values.set(Key::TabBarGroup, &Value::Bool(on));
        self.settings_changed();
        let loc = self.config_loc.clone();
        if let Err((path, reason)) = crate::settings_ui::write_changes(
            &*self.file_store,
            loc.as_ref(),
            &[(Key::TabBarGroup, Value::Bool(on))],
        ) {
            self.notices
                .push(Notice::Error(strings::settings_write_failed(
                    &path, &reason,
                )));
        }
    }

    /// 現在の文書のファイル名(`full` ならフルパス)をクリップボードへコピーする。ファイルが無い文書では何もしない
    pub(crate) fn copy_file_text(&mut self, full: bool) {
        let Some(text) = self.doc_path().map(|p| crate::tabs::file_text(p, full)) else {
            return;
        };
        if let Err(e) = self.clipboard.set_text(self.owner(), &text) {
            self.notices
                .push(Notice::Error(strings::copy_failed(&e.to_string())));
        }
    }

    /// 今の文書のファイルのあるフォルダーをエクスプローラーで開き、そのファイルを選ぶ。開けなければ警告音
    pub(crate) fn open_file_folder(&mut self) {
        let path = self.doc_path().map(std::path::Path::to_path_buf);
        if path.is_some() && !crate::tabs::reveal_in_folder(&*self.file_store, path.as_deref()) {
            self.message_box.beep();
        }
    }

    // ---- マウス ----

    /// 左ボタンを押した。タブバーの帯の中なら true(タブバーが扱う。本文・パネルのフォーカスはそのまま)。
    /// タブ・ボタンなら、マウスを捕まえる。何も無い所を続けて押したら、新規作成
    pub(crate) fn tabbar_mouse_down(&mut self, x: i32, y: i32) -> bool {
        if !self.tabbar_visible() {
            return false;
        }
        self.layout_tabbar();
        match self.tabbar.mouse_down(x, y) {
            TabPress::Outside => false,
            TabPress::Blank => {
                self.tab_blank_click();
                true
            }
            TabPress::Dead => {
                self.last_tab_click = None;
                true
            }
            TabPress::Press(_) => {
                self.hide_tab_tip();
                self.mouse_capture.capture(self.owner());
                self.repaint_tabbar();
                true
            }
        }
    }

    /// 帯の何も無い所を押した。ダブルクリックなら、新規作成(Ctrl+N と同じ)
    fn tab_blank_click(&mut self) {
        let now = Instant::now();
        let dbl = Duration::from_millis(u64::from(self.settings.double_click_ms()));
        let is_double = self.last_tab_click.is_some_and(|(t, p)| {
            now.duration_since(t) <= dbl
                && (p.x - self.mouse.x).abs() <= DOUBLE_CLICK_SLOP
                && (p.y - self.mouse.y).abs() <= DOUBLE_CLICK_SLOP
        });
        if is_double {
            self.last_tab_click = None;
            self.clear_status_notice();
            self.run_command(AppCommand::New);
        } else {
            self.last_tab_click = Some((now, self.mouse));
        }
    }

    /// マウスが動いた。タブバーが受けるなら true(ボタンを押している間、または、帯の上でどの操作も始めていないとき)
    pub(crate) fn tabbar_mouse_move(&mut self, pos: PhysicalPosition<f64>) -> bool {
        if !self.tabbar_visible() {
            return false;
        }
        let (x, y) = (pos.x as i32, pos.y as i32);
        // 押している間は、外へ出ても動きを受ける(タブをつかんでいれば、距離を超えたところからドラッグ)
        if self.tabbar.pressed().is_some() {
            let scale = self.gfx.as_ref().map_or(1.0, |g| g.scale);
            let (tw, th) = self.settings.drag_threshold(scale);
            let dragged = self.tabbar.drag_move(x, y, (tw as i32, th as i32));
            if self.tabbar.mouse_move(x, y) || dragged {
                self.repaint_tabbar();
            }
            return true;
        }
        // 本文・スクロールバー・パネルで始めたドラッグが帯の上に来ても、タブバーは反応しない
        if self.text_drag.is_some() || self.bar_drag.is_some() || self.panel_drag {
            return false;
        }
        self.layout_tabbar();
        if self.tabbar.mouse_move(x, y) {
            self.repaint_tabbar();
            self.sync_tab_tooltip();
        }
        let inside = self.tabbar.contains(x, y);
        if inside && let Some(w) = &self.window {
            // 帯の上のマウスの形は矢印
            w.set_cursor(winit::window::CursorIcon::Default);
        }
        inside
    }

    /// 左ボタンを離した。タブ・ボタンを押していたなら true。同じ所の上で離したら、その操作をする
    pub(crate) fn tabbar_mouse_up(&mut self) -> bool {
        if self.tabbar.pressed().is_none() {
            return false;
        }
        self.mouse_capture.release();
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        // ドラッグを終了した(しきい値を超えて動かした)場合はクリック操作を行わず、ドロップ位置の判定をハブに要求する
        if let Some(end) = self.tabbar.end_drag(x, y)
            && end.moved
        {
            let _ = self.tabbar.mouse_up(x, y);
            self.repaint_tabbar();
            self.sync_tab_tooltip();
            self.clear_status_notice();
            if let Some(info) = self.shown_tabs.get(end.tab) {
                let drop = crate::groups::TabDrop {
                    key: info.key,
                    from: end.tab,
                    slot: end.slot,
                    on_bar: self.tabbar.contains(x, y),
                    at: self.main_ops.client_to_screen(self.owner(), x, y),
                    grab_client: (end.first_tab.0 + end.grab.0, end.first_tab.1 + end.grab.1),
                };
                self.requests.push(HubRequest::TabDrop(drop));
            }
            return true;
        }
        let hit = self.tabbar.mouse_up(x, y);
        self.repaint_tabbar();
        self.sync_tab_tooltip();
        if let Some(hit) = hit {
            self.clear_status_notice();
            self.tab_operate(hit);
        }
        true
    }

    /// マウスがウィンドウの外へ出た
    pub(crate) fn tabbar_cursor_left(&mut self) {
        if self.tabbar.mouse_leave() {
            self.repaint_tabbar();
        }
        self.sync_tab_tooltip();
    }

    /// つかんだままの操作を終わらせる(ウィンドウがフォーカスを失ったとき)。押していたなら true
    pub(crate) fn tabbar_cancel_press(&mut self) -> bool {
        let was = self.tabbar.cancel_press();
        if was {
            self.repaint_tabbar();
        }
        self.tab_right = None;
        was
    }

    /// 左クリックで決まった操作
    fn tab_operate(&mut self, hit: TabHit) {
        match hit {
            // そのウィンドウを前に出す
            TabHit::Tab(i) => {
                if let Some(info) = self.shown_tabs.get(i) {
                    self.requests.push(HubRequest::Activate(info.key));
                }
            }
            // そのタブ(ウィンドウ)を閉じる
            TabHit::TabClose(i) => {
                if let Some(info) = self.shown_tabs.get(i) {
                    self.requests.push(HubRequest::CloseScope {
                        scope: CloseScope::Tab,
                        subject: info.key,
                    });
                }
            }
            TabHit::List => self.push_tab_list(false),
            TabHit::End => match self.tabbar.options().end_button {
                EndButton::QuitAll => self.run_command(AppCommand::QuitAll),
                EndButton::CloseTab => self.requests.push(HubRequest::CloseScope {
                    scope: CloseScope::Tab,
                    subject: self.key,
                }),
            },
            TabHit::ScrollPrev => self.tab_scroll(false),
            TabHit::ScrollNext => self.tab_scroll(true),
            TabHit::Blank => {}
        }
    }

    /// 見える範囲を 1 タブずつ送る
    fn tab_scroll(&mut self, forward: bool) {
        if self.tabbar.scroll(forward) {
            self.layout_tabbar();
            self.repaint_tabbar();
        }
    }

    /// 中ボタンを押した。タブバーの帯の中なら true(押した所を覚える。オートスクロールは始めない)
    pub(crate) fn tabbar_middle_down(&mut self, x: i32, y: i32) -> bool {
        self.tab_middle = None;
        if !self.tabbar_visible() {
            return false;
        }
        self.layout_tabbar();
        let Some(hit) = self.tabbar.hit(x, y) else {
            return false;
        };
        self.tab_middle = Some(hit);
        true
    }

    /// 中ボタンを離した。タブバーの帯の中で押していたなら true。押したタブと同じタブの上で離したなら、
    /// そのタブを閉じる(タブの右クリックのメニューの「閉じる」と同じ道。変更があれば確認する)
    pub(crate) fn tabbar_middle_up(&mut self) -> bool {
        let Some(pressed) = self.tab_middle.take() else {
            return false;
        };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        self.layout_tabbar();
        let released = self.tabbar.hit(x, y);
        if let Some(index) = middle_click_close(Some(pressed), released)
            && let Some(subject) = self.shown_tabs.get(index).map(|info| info.key)
        {
            self.clear_status_notice();
            self.requests.push(HubRequest::CloseScope {
                scope: CloseScope::Tab,
                subject,
            });
        }
        true
    }

    /// 右ボタンを押した。タブバーの帯の中なら true。タブならそのウィンドウを前に出す。
    /// 一覧のボタンなら、離したときにパス名の一覧を出す
    pub(crate) fn tabbar_right_down(&mut self, x: i32, y: i32) -> bool {
        self.tab_right = None;
        if !self.tabbar_visible() {
            return false;
        }
        self.layout_tabbar();
        let Some(hit) = self.tabbar.hit(x, y) else {
            return false;
        };
        match hit {
            // そのタブに切り替えて、離したらタブメニューを出す(切り替えたあとのウィンドウが出す)
            TabHit::Tab(i) | TabHit::TabClose(i) => {
                if let Some(info) = self.shown_tabs.get(i) {
                    if info.key == self.key {
                        self.arm_tab_menu(i);
                    } else {
                        self.requests.push(HubRequest::ActivateForMenu {
                            key: info.key,
                            index: i,
                            x,
                            y,
                        });
                    }
                }
            }
            TabHit::List => self.tab_right = Some(hit),
            _ => {}
        }
        true
    }

    /// 右ボタンを離したときに、`index` 番目のタブの上ならタブメニューを出す印を付ける
    pub(crate) fn arm_tab_menu(&mut self, index: usize) {
        self.tab_right = Some(TabHit::Tab(index));
    }

    /// `arm_tab_menu` に加えて、マウスの位置を (`x`, `y`) とする(切り替わって見えたばかりで、まだ動きを受けていないため)
    pub(crate) fn arm_tab_menu_at(&mut self, index: usize, x: i32, y: i32) {
        self.mouse = PhysicalPosition::new(f64::from(x), f64::from(y));
        self.arm_tab_menu(index);
    }

    /// 右ボタンを離した。一覧のボタンを押していて、そのボタンの上で離したなら true(パス名の一覧を予約する)。
    /// タブを押していて、そのタブの上で離したなら true(タブメニューを予約する)
    pub(crate) fn tabbar_right_up(&mut self) -> bool {
        let Some(pending) = self.tab_right.take() else {
            return false;
        };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        self.layout_tabbar();
        match (pending, self.tabbar.hit(x, y)) {
            (TabHit::List, Some(TabHit::List)) => self.push_tab_list(true),
            (TabHit::Tab(a), Some(TabHit::Tab(b) | TabHit::TabClose(b))) if a == b => {
                self.notices.push(Notice::CustomMenu {
                    menu: crate::custommenu::MENU_TAB,
                    x,
                    y,
                });
            }
            _ => {}
        }
        true
    }

    /// キーからタブメニューを出す位置: タブバーを出していれば、今のタブの下。出していなければ None
    pub(crate) fn tab_menu_key_pos(&mut self) -> Option<(i32, i32)> {
        if !self.tabbar_visible() {
            return None;
        }
        self.layout_tabbar();
        let current = self.tabbar.current()?;
        let r = self.tabbar.rect_of(TabHit::Tab(current))?;
        Some((r.x, r.bottom()))
    }

    /// 点 (x, y) にタブをドロップする位置(別ウィンドウのタブバーへ移すときのハブからの問い合わせ)
    pub(crate) fn tab_drop_slot(&mut self, x: i32, y: i32) -> Option<usize> {
        if !self.tabbar_visible() {
            return None;
        }
        self.layout_tabbar();
        self.tabbar.drop_slot(x, y)
    }

    /// タブの上のホイール。設定がオンで、帯の上なら true(上で前のタブ、下で次のタブ。端で止まる)
    pub(crate) fn tabbar_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        if !self.tabbar_visible() || !self.prefs.tab.wheel || self.modifiers.control_key() {
            return false;
        }
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if !self.tabbar.contains(x, y) {
            return false;
        }
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, dy) => f64::from(dy),
            MouseScrollDelta::PixelDelta(p) => p.y / WHEEL_PIXELS_PER_NOTCH,
        };
        self.tab_wheel_rest += notches;
        let steps = self.tab_wheel_rest.trunc();
        self.tab_wheel_rest -= steps;
        let Some(start) = self.tabbar.current() else {
            return true;
        };
        let forward = steps < 0.0;
        let mut target = start;
        for _ in 0..steps.abs() as usize {
            match step_tab(target, self.tabbar.count(), forward) {
                Some(next) => target = next,
                None => break,
            }
        }
        if target != start
            && let Some(info) = self.shown_tabs.get(target)
        {
            self.requests.push(HubRequest::Activate(info.key));
        }
        true
    }

    // ---- ツールチップ ----

    /// 乗っている所のツールチップの文字
    fn tab_tip_text(&self, hit: TabHit) -> Option<String> {
        match hit {
            TabHit::Tab(i) => self.shown_tabs.get(i).map(WinInfo::full_name),
            TabHit::TabClose(_) => Some(tr(Id::TabTipClose).to_string()),
            TabHit::List => Some(tr(Id::TabTipList).to_string()),
            TabHit::End => Some(
                tr(match self.tabbar.options().end_button {
                    EndButton::QuitAll => Id::TabTipQuitAll,
                    EndButton::CloseTab => Id::TabTipClose,
                })
                .to_string(),
            ),
            TabHit::ScrollPrev => Some(tr(Id::TabTipScrollPrev).to_string()),
            TabHit::ScrollNext => Some(tr(Id::TabTipScrollNext).to_string()),
            TabHit::Blank => None,
        }
    }

    /// 乗っている所に合わせて、ツールチップを出す・消す
    pub(crate) fn sync_tab_tooltip(&mut self) {
        let hover = self.tabbar.hover();
        if hover == self.tab_tip_for {
            return;
        }
        let had = self.tab_tip_for.is_some();
        self.tab_tip_for = hover;
        let target = hover.and_then(|h| Some((self.tab_tip_text(h)?, self.tabbar.rect_of(h)?)));
        match target {
            Some((text, rect)) => self.tooltip.show(&text, rect),
            None if had => self.tooltip.hide(),
            None => {}
        }
    }

    /// ツールチップを出していれば消す
    pub(crate) fn hide_tab_tip(&mut self) {
        if self.tab_tip_for.take().is_some() {
            self.tooltip.hide();
        }
    }

    // ---- 右端の▼の一覧 ----

    /// 一覧のボタンの左下に、一覧を出すよう予約する(ポップアップは、イベントの処理を抜けてから出す)
    fn push_tab_list(&mut self, paths: bool) {
        if let Some(r) = self.tabbar.rect_of(TabHit::List) {
            self.notices.push(Notice::TabList {
                x: r.x,
                y: r.bottom(),
                paths,
            });
        }
    }

    /// 右端の▼一覧を表示する。選択されたウィンドウを前面に出す。先頭の切り替え項目を選んだら、もう一方の一覧を同じ位置に再表示する
    pub(crate) fn tab_list_popup(&mut self, x: i32, y: i32, paths: bool) {
        // 押した色で見せる間は、ツールチップを出さない
        self.hide_tab_tip();
        let mut paths = paths;
        // グループ化時は現在のグループのタブのみ表示。「すべて表示」で全グループを区切って再表示する
        let mut show_all = false;
        loop {
            let grouping = self.group_info.grouping;
            let sections = if grouping && show_all {
                crate::tabs::group_sections(&self.windows)
            } else {
                vec![self.shown_tabs.clone()]
            };
            let list = self.with_tab_ctx(|ctx| {
                tab_list(
                    &sections,
                    self.key,
                    paths,
                    self.prefs.tab.sort_list,
                    grouping && !show_all,
                    ctx,
                )
            });
            match self.popup_menu.show(self.owner(), &list.items, x, y) {
                Ok(Some(i)) => match list.actions.get(i).copied().flatten() {
                    Some(TabListAction::SwitchList) => {
                        paths = !paths;
                        continue;
                    }
                    Some(TabListAction::ShowAll) => {
                        show_all = true;
                        continue;
                    }
                    Some(TabListAction::Activate(key)) => {
                        self.requests.push(HubRequest::Activate(key));
                    }
                    None => {}
                },
                Ok(None) => {}
                Err(e) => self
                    .notices
                    .push(Notice::Error(strings::menu_failed(&e.to_string()))),
            }
            break;
        }
        // 閉じたら、現在のマウス位置でホバー状態を再判定する
        let (mx, my) = (self.mouse.x as i32, self.mouse.y as i32);
        if self.tabbar.mouse_move(mx, my) {
            self.repaint_tabbar();
        }
    }
}
