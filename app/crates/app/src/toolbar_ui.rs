//! ツールバーの app 側: 既定の並び定義、状態(有効/無効・チェック)の渡し方、マウス処理、ツールチップ、
//! ツールバー・ステータスバーの表示切り替え(設定ファイルの該当行のみ書き換える)。
//!
//! コンポーネント(位置、当たり判定、ホバー・押下状態、描画命令)は `reppuu_ui::Toolbar`、現在の並びは `toolbarset`。
//! ボタンアイコンはメニューと共通の `icons.rs`。アイコンの無いコマンドはテキストボタンにする。
//! 呼び出すコマンドはメニューの同項目と同じ `run_command`。有効/無効とチェックの規則も同じ `menu::command_state`。

use reppuu_config::{Id, Key, Location, Value, tr};
use reppuu_platform::{DrawItem, FileStore, MenuMark, Rect, UiFont};
use reppuu_ui::{
    Env, FieldHit, ToolbarItem, ToolbarPress, toolbar_field_width, toolbar_icon_px,
    toolbar_text_button,
};
use reppuu_view::strings;
use winit::dpi::PhysicalPosition;

use crate::app::Win;
use crate::custommenu::{self, base_label, menu_of_command};
use crate::edit::Notice;
use crate::iconfiles;
use crate::icons::command_icon;
use crate::keymap::AppCommand;
use crate::keytable::shortcut_label;
use crate::menu::{MenuFacts, command_label, command_state, tooltip_name};
use crate::search_box::SEARCH_BOX_COLS;
use crate::tabbar_ui::{measure_with, panel_measure};
use crate::toolbarset::{self, ToolbarEntry};

use ToolbarEntry::{Command as Button, SearchBox, Separator};

/// ツールチップの対象が検索ボックスのときの印(ボタンの番号とは重ならない値)
const SEARCH_BOX_TIP: usize = usize::MAX;

/// 既定の並び
pub(crate) const ENTRIES: &[ToolbarEntry] = &[
    Button(AppCommand::New),
    Button(AppCommand::Open),
    Button(AppCommand::Save),
    Button(AppCommand::SaveAs),
    Separator,
    Button(AppCommand::Edit(reppuu_core::Command::Undo)),
    Button(AppCommand::Edit(reppuu_core::Command::Redo)),
    Separator,
    Button(AppCommand::JumpHistoryPrev),
    Button(AppCommand::JumpHistoryNext),
    Separator,
    Button(AppCommand::FindPanel),
    SearchBox,
    Button(AppCommand::FindNext),
    Button(AppCommand::FindPrev),
    Button(AppCommand::ReplacePanel),
    Button(AppCommand::MarkToggle),
    Button(AppCommand::GrepPanel),
    Button(AppCommand::Outline),
    Separator,
    Button(AppCommand::CommonSettings),
];

/// 今の並びから、ツールバー部品に渡す並びを作る。「開く」のボタンには▼の部分を付ける。
/// `search_box_width` は検索ボックスの欄の幅(▼を含む。物理ピクセル)。`None`(検索ボックスを出さない)なら、欄は並びに入れない。
/// 名前の文字のボタンは、幅を測る前のもの(`toolbar_text_button` で置き換える)
pub(crate) fn toolbar_items(search_box_width: Option<i32>) -> Vec<ToolbarItem> {
    let mut items = Vec::new();
    for entry in toolbarset::current().entries() {
        match *entry {
            Button(cmd) => {
                items.push(match command_icon(cmd) {
                    Some(icon) => ToolbarItem::Button(icon),
                    None => ToolbarItem::Text {
                        label: command_name(cmd),
                        width: 0,
                    },
                });
                if cmd == AppCommand::Open {
                    items.push(ToolbarItem::DropdownArrow);
                }
            }
            Separator => items.push(ToolbarItem::Separator),
            ToolbarEntry::Break => items.push(ToolbarItem::Break),
            SearchBox => {
                items.extend(search_box_width.map(|width| ToolbarItem::Field { width }));
            }
        }
    }
    items
}

/// 差し替え画像があるコマンドのボタンを画像ボタンにする(読み込めない画像は元のアイコングリフまたはテキストのまま)。
/// `commands` はボタン番号順のコマンド
fn use_images(items: &mut [ToolbarItem], commands: &[AppCommand], side: i32, dark: bool) {
    let buttons = items
        .iter_mut()
        .filter(|i| matches!(i, ToolbarItem::Button(_) | ToolbarItem::Text { .. }));
    for (item, &cmd) in buttons.zip(commands) {
        if let Some(image) = iconfiles::command_image(cmd, side.unsigned_abs(), dark) {
            *item = ToolbarItem::Image(image);
        }
    }
}

/// ボタンの番号(左から 0 から。区切りと▼の部分・入力欄は数えない)に対応するコマンド
pub(crate) fn toolbar_commands() -> Vec<AppCommand> {
    toolbarset::current().commands().collect()
}

/// ボタンの名前: 既定のメインメニューの項目の文言からアクセスキーと「...」を除いたもの。
/// メインメニューに無いコマンドは表示名(カスタムメニューを出すコマンドは、メニューの名前)
fn command_name(cmd: AppCommand) -> String {
    match command_label(cmd) {
        Some(label) => tooltip_name(label),
        None => base_label(&custommenu::current(), cmd, None),
    }
}

/// ツールチップの文字列: 「上書き保存 (Ctrl+S)」。名前は `command_name`、
/// キーは `shortcut_label`(無ければ名前だけ)。名前の無いコマンドは None
fn tooltip_text(cmd: AppCommand) -> Option<String> {
    let name = Some(command_name(cmd)).filter(|n| !n.is_empty())?;
    Some(match shortcut_label(cmd) {
        Some(key) => format!("{name} ({key})"),
        None => name,
    })
}

/// ボタンを有効にできるか。メニューの有効/無効規則(`command_state`)に、移動履歴の「遷移不可時は無効」を加える
/// (メニュー項目は遷移不可でも無効にしない)
fn button_enabled(cmd: AppCommand, facts: &MenuFacts) -> bool {
    match cmd {
        AppCommand::JumpHistoryPrev => facts.can_jump_prev,
        AppCommand::JumpHistoryNext => facts.can_jump_next,
        _ => command_state(cmd, facts).enabled,
    }
}

/// 設定ファイルの `[view]` の `key` の行だけを `on` に書き換える(無ければ足す。ファイルが無ければ作る)。
/// 置き場所が無い(設定を使わない)ときは何もしない。書けなかったときは (設定ファイルのパス, 原因)
fn write_view_flag(
    store: &dyn FileStore,
    loc: Option<&Location>,
    key: Key,
    on: bool,
) -> Result<(), (String, String)> {
    crate::settings_ui::write_changes(store, loc, &[(key, Value::Bool(on))])
}

impl Win {
    /// ツールバーを出しているか(設定による)
    pub(crate) fn toolbar_visible(&self) -> bool {
        self.prefs.toolbar
    }

    /// ツールバーの帯の高さ(物理ピクセル。出さないときは 0)。折り返すときは、ウィンドウの幅 `width` で段の数が決まる
    pub(crate) fn toolbar_px(&self, width: i32, scale: f64) -> i32 {
        if self.toolbar_visible() {
            self.toolbar
                .band_height(width, scale, self.prefs.toolbar_wrap)
        } else {
            0
        }
    }

    /// 描画層に、上端の帯(ツールバーと、上に置いたファンクションキーの帯・タブバー)の高さを伝える
    /// (帯の高さが変わったとき。表示スケールが変わったときを含む)
    pub(crate) fn sync_top_band(&mut self) {
        // 検索ボックスの出し入れ・幅は、帯の高さ(折り返すとき)を決める前に当てる
        self.sync_toolbar_items();
        // ファンクションキーバーの高さは UI フォントで決まるため、レイアウト計算前に再計測する
        self.sync_function_keys_font();
        let height = self.geometry().map_or(0, |g| g.top_band_height());
        let result = self
            .gfx
            .as_mut()
            .map(|g| g.renderer.set_top_band_height(height));
        if let Some(Err(e)) = result {
            self.report(format!("ツールバーの帯の高さを描画層に伝えられない: {e}"));
        }
    }

    /// 検索ボックスの欄の幅(▼を含む。物理ピクセル)。出さないとき・描画層が無いときは None
    fn search_box_width(&self) -> Option<i32> {
        if !self.search_box_shown() {
            return None;
        }
        let gfx = self.gfx.as_ref()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        Some(toolbar_field_width(SEARCH_BOX_COLS, &env))
    }

    /// ツールバーのコンポーネント配列を、現在の並び・検索ボックス表示(設定・ツールバー表示)・
    /// 欄幅(1 桁幅)・表示スケール・差し替え画像(バー表示中のみ適用。テーマの明暗で変化)に合わせる。
    /// テキストボタンの幅は再構築時のみ計測する(並び・名前・フォント変更時は `toolbar_built` を None にする)。
    /// 検索ボックス非表示時、フォーカスが欄にあれば本文へ戻す(再描画は呼び出し側)。配列が変わったら true
    pub(crate) fn sync_toolbar_items(&mut self) -> bool {
        let width = self.search_box_width();
        if width.is_none() {
            self.drop_search_box_focus();
        }
        // 差し替えの画像を当てるときの明暗。帯を出していないとき・画像が置かれていないときは None
        let dark = (self.toolbar_visible() && !iconfiles::names().is_empty())
            .then_some(self.theme == reppuu_platform::Theme::Dark);
        let Some(gfx) = self.gfx.as_ref() else {
            return false;
        };
        let built = Some((width, gfx.scale.to_bits(), dark));
        if self.toolbar_built == built {
            return false;
        }
        let mut items = toolbar_items(width);
        let commands = toolbar_commands();
        if let Some(dark) = dark {
            use_images(&mut items, &commands, toolbar_icon_px(gfx.scale), dark);
        }
        let measure = measure_with(gfx, UiFont::Tabs);
        for item in &mut items {
            if let ToolbarItem::Text { label, .. } = item {
                *item = toolbar_text_button(label, gfx.scale, &measure);
            }
        }
        self.toolbar_built = built;
        self.toolbar_commands = commands;
        // ボタン番号とコマンドの対応が変わるため、有効/無効とチェック状態を再送する
        self.toolbar_synced = None;
        self.toolbar.set_items(&items)
    }

    /// 並びかボタン名が変更された: 再構築し、表示切り替え時と同様に再調整する
    pub(crate) fn toolbar_layout_changed(&mut self) {
        self.toolbar_built = None;
        self.apply_view_layout();
    }

    /// ボタン位置を現在の幅と表示スケールで再配置する
    pub(crate) fn layout_toolbar(&mut self) {
        let Some((width, scale)) = self.gfx.as_ref().map(|g| (g.size.width as i32, g.scale)) else {
            return;
        };
        self.sync_toolbar_items();
        self.toolbar.set_flat(self.prefs.toolbar_flat);
        if self.toolbar.layout(width, scale, self.prefs.toolbar_wrap) {
            // 狭くて欄が置けなくなったら、入力を本文へ戻す。置けるときは、欄の横のずらしを直す
            if self.toolbar.field_rect().is_none() {
                self.drop_search_box_focus();
            } else {
                self.sync_search_box_scroll();
            }
        }
    }

    /// ボタンの有効/無効とチェック状態を現在の状態から決めてコンポーネントに渡す。前回と同じなら何もしない。
    /// 変化したら true(再描画が必要)
    fn apply_toolbar_state(&mut self) -> bool {
        let facts = self.menu_facts();
        if self.toolbar_synced.as_ref() == Some(&facts) {
            return false;
        }
        let enabled: Vec<bool> = self
            .toolbar_commands
            .iter()
            .map(|&cmd| button_enabled(cmd, &facts))
            .collect();
        let checked: Vec<bool> = self
            .toolbar_commands
            .iter()
            .map(|&cmd| command_state(cmd, &facts).mark != MenuMark::None)
            .collect();
        self.toolbar_synced = Some(facts);
        self.toolbar.set_enabled(&enabled) | self.toolbar.set_checked(&checked)
    }

    /// イベントを処理し終えたとき(`about_to_wait`)に呼ぶ。メニューと同じく、状態が変わったときだけ渡す
    pub(crate) fn sync_toolbar(&mut self) {
        if self.toolbar_visible() && self.apply_toolbar_state() {
            self.repaint_toolbar();
        }
    }

    /// バー領域のみ再描画する(ホバー・押下・有効/無効の変化時)
    pub(crate) fn repaint_toolbar(&mut self) {
        let band = self.toolbar.band();
        if self.toolbar_visible() && band.w > 0 && band.h > 0 {
            self.paint(&[band]);
        }
    }

    /// `rects` を描くときに重ねるツールバーの帯の描画命令。出さないとき・帯に重ならないときは None
    pub(crate) fn toolbar_layer(&mut self, rects: &[Rect]) -> Option<(Rect, Vec<DrawItem>)> {
        if !self.toolbar_visible() {
            return None;
        }
        self.layout_toolbar();
        let band = self.toolbar.band();
        if !rects.iter().any(|r| r.intersect(&band).is_some()) {
            return None;
        }
        // 初回描画でも有効/無効状態が反映されるようにする
        self.apply_toolbar_state();
        let mut items = Vec::new();
        let dark = self.theme == reppuu_platform::Theme::Dark;
        self.toolbar.draw(&mut items, &self.palette, dark);
        // 検索ボックスの入力欄(帯の上に重ねる)
        if let Some(gfx) = self.gfx.as_ref() {
            let measure = panel_measure(gfx);
            let env = Env {
                columns: gfx.columns.plain(),
                metrics: gfx.metrics,
                scale: gfx.scale,
                palette: &self.palette,
                ui: measure.ui(),
            };
            let focused = self.search_box.focus;
            self.toolbar.draw_field(
                &mut items,
                &env,
                &self.search_box.field,
                focused,
                focused && self.caret_visible,
            );
        }
        Some((band, items))
    }

    // ---- マウス ----

    /// 左ボタンを押した。ツールバーの帯の中なら true(ツールバーが扱う。本文・パネルのフォーカスはそのまま)。
    /// 押せるボタンなら、マウスを捕まえる
    pub(crate) fn toolbar_mouse_down(&mut self, x: i32, y: i32) -> bool {
        if !self.toolbar_visible() {
            return false;
        }
        self.layout_toolbar();
        match self.toolbar.mouse_down(x, y) {
            ToolbarPress::Outside => false,
            ToolbarPress::Dead => true,
            // 入力欄: 入力を欄へ移す(ボタンの押した状態にはならない)
            ToolbarPress::Field(part) => {
                self.search_box_press(part, x);
                true
            }
            ToolbarPress::Button(_) => {
                self.mouse_capture.capture(self.owner());
                self.repaint_toolbar();
                true
            }
            // ▼の部分: 押した時点でメニューを出す(ボタンの左下。イベントの処理を抜けてから)。マウスは捕まえない
            ToolbarPress::Arrow(i) => {
                if let Some(r) = self.toolbar.full_rect(i) {
                    self.notices.push(Notice::ToolbarDropdown {
                        x: r.x,
                        y: r.bottom(),
                    });
                }
                self.repaint_toolbar();
                true
            }
        }
    }

    /// マウスが動いた。ツールバーが受けるなら true(ボタンを押している間、または、帯の上でどの操作も始めていないとき)
    pub(crate) fn toolbar_mouse_move(&mut self, pos: PhysicalPosition<f64>) -> bool {
        if !self.toolbar_visible() {
            return false;
        }
        let (x, y) = (pos.x as i32, pos.y as i32);
        // 欄の中で押している間は、外へ出ても動きを欄が受ける(押した所から動かした先まで選ぶ)
        if self.search_box.drag {
            self.search_box_drag_to(x);
            return true;
        }
        // 押している間は、外へ出ても動きを受ける(押した色は、同じボタンの上にいる間だけ付く)
        if self.toolbar.pressed().is_some() {
            if self.toolbar.mouse_move(x, y) {
                self.repaint_toolbar();
            }
            return true;
        }
        // 本文・スクロールバー・パネルで始めたドラッグがツールバーの上に来ても、ツールバーは反応しない
        if self.text_drag.is_some() || self.bar_drag.is_some() || self.panel_drag {
            return false;
        }
        self.layout_toolbar();
        if self.toolbar.mouse_move(x, y) {
            self.repaint_toolbar();
            self.sync_tooltip();
        }
        let inside = self.toolbar.contains(x, y);
        if inside && let Some(w) = &self.window {
            // ツールバーの上のマウスの形は矢印(入力欄の文字の部分の上は I ビーム)
            w.set_cursor(if self.toolbar.hover_field() == Some(FieldHit::Text) {
                winit::window::CursorIcon::Text
            } else {
                winit::window::CursorIcon::Default
            });
        }
        inside
    }

    /// 左ボタンを離した。ボタンを押していたなら true。同じボタンの上で離したら、メニューの同じ項目と同じコマンドを呼ぶ。
    /// 入力欄の中で押していたなら、欄が受ける
    pub(crate) fn toolbar_mouse_up(&mut self) -> bool {
        if self.search_box.drag {
            self.search_box_release();
            return true;
        }
        if self.toolbar.pressed().is_none() {
            return false;
        }
        self.mouse_capture.release();
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        let hit = self.toolbar.mouse_up(x, y);
        self.repaint_toolbar();
        self.sync_tooltip();
        let picked = hit.and_then(|i| {
            let cmd = *self.toolbar_commands.get(i)?;
            Some((cmd, self.toolbar.button_rect(i)?))
        });
        if let Some((cmd, rect)) = picked {
            self.clear_status_notice();
            match menu_of_command(cmd) {
                // メニューを出すコマンドは、ボタンの左下にそのメニューを出す
                Some(menu) => {
                    if self.tooltip_for.take().is_some() {
                        self.tooltip.hide();
                    }
                    self.request_menu_at(menu, rect.x, rect.bottom());
                }
                None => self.run_command(cmd),
            }
        }
        true
    }

    /// マウスがウィンドウの外へ出た
    pub(crate) fn toolbar_cursor_left(&mut self) {
        if self.toolbar.mouse_leave() {
            self.repaint_toolbar();
        }
        self.sync_tooltip();
    }

    /// つかんだままの操作を終わらせる(ウィンドウがフォーカスを失ったとき)。押していたなら true
    pub(crate) fn toolbar_cancel_press(&mut self) -> bool {
        let was = self.toolbar.cancel_press();
        if was {
            self.repaint_toolbar();
        }
        // 欄の中のドラッグも終わる
        let dragging = std::mem::take(&mut self.search_box.drag);
        was || dragging
    }

    /// ホバー中のボタン・入力欄に合わせてツールチップを表示・非表示にする。無効なボタンにも表示する
    fn sync_tooltip(&mut self) {
        let hover = if self.toolbar.hover_field().is_some() {
            Some(SEARCH_BOX_TIP)
        } else {
            self.toolbar.hover()
        };
        if hover == self.tooltip_for {
            return;
        }
        self.tooltip_for = hover;
        let target = hover.and_then(|i| {
            // 入力欄: 名前だけ(範囲は▼の部分も含めた欄の全体)
            if i == SEARCH_BOX_TIP {
                return Some((tr(Id::SearchBoxTip).to_string(), self.toolbar.field_rect()?));
            }
            let cmd = *self.toolbar_commands.get(i)?;
            // 範囲は、▼の部分も含めた全体(▼の上でも同じツールチップ)
            Some((tooltip_text(cmd)?, self.toolbar.full_rect(i)?))
        });
        match target {
            Some((text, rect)) => self.tooltip.show(&text, rect),
            None => self.tooltip.hide(),
        }
    }

    // ---- 表示の切り替え(表示(V)の「ツールバー」「ステータスバー」) ----

    pub(crate) fn toggle_toolbar(&mut self) {
        let on = !self.prefs.toolbar;
        self.prefs.toolbar = on;
        self.settings_values.set(Key::ViewToolbar, &Value::Bool(on));
        self.settings_changed();
        self.save_view_flag(Key::ViewToolbar, on);
        self.apply_view_layout();
    }

    pub(crate) fn toggle_status_bar(&mut self) {
        let on = !self.prefs.status_bar;
        self.prefs.status_bar = on;
        self.settings_values
            .set(Key::ViewStatusBar, &Value::Bool(on));
        self.settings_changed();
        self.save_view_flag(Key::ViewStatusBar, on);
        self.apply_view_layout();
    }

    /// 設定ファイルの `[view]` の `key` の行だけを書き換える(無ければ追加する。ファイルが無ければ作成する)。
    /// 設定を使わないときは書かない。書けなければ通知する(表示はそのまま切り替わっている)
    pub(crate) fn save_view_flag(&mut self, key: Key, on: bool) {
        let loc = self.config_loc.clone();
        if let Err((path, reason)) = write_view_flag(&*self.file_store, loc.as_ref(), key, on) {
            self.notices
                .push(Notice::Error(strings::settings_write_failed(
                    &path, &reason,
                )));
        }
    }

    /// ツールバー・ステータスバーの表示切り替えに伴い、バー高さとホバー状態を調整する(再描画は呼び出し側)
    pub(crate) fn toolbar_visibility_changed(&mut self) {
        self.sync_top_band();
        self.toolbar_synced = None;
        if self.toolbar.cancel_press() {
            self.mouse_capture.release();
        }
        // 乗せた状態(ボタン・入力欄)を消す。検索ボックスを出さなくなったときは、入力を本文へ戻す(`sync_top_band` が行う)
        self.toolbar.mouse_leave();
        if self.tooltip_for.take().is_some() {
            self.tooltip.hide();
        }
    }

    /// 表示の切り替えを画面に反映する: 本文の領域が変わるので、パネル・表示位置・キャレットを合わせて全体を描き直す
    pub(crate) fn apply_view_layout(&mut self) {
        self.toolbar_visibility_changed();
        self.relayout_panel();
        self.clamp_viewport();
        self.ensure_caret_visible();
        self.paint_all();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/toolbar_ui/tests.rs"]
mod tests;
