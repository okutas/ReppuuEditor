//! アウトラインウィンドウのドッキングと `Win` の連携: 編集領域からドッキング分を除外する処理、配置の記憶・継承・同期・統一、
//! 「ウィンドウの位置」メニューやドラッグによるドッキング・フローティング化・リサイズ、ウィンドウへ渡すドッキング可能範囲の算出。
//! ウィンドウ本体(タイトルバー・メニュー・ドラッグ表示)は `platform` のトレイトと `platform-win` が担う。
//! 配置の保持と解決は `reppuu_config` の `DockSettings`(OS 非依存)、配置矩形の計算は `reppuu_platform` の `dock_plan`。

use reppuu_config::{DockLayout, DockSettings, Id, tr};
use reppuu_platform::{
    DOCK_BOUNDARY_DIP, DOCK_MIN_DIP, DockCommand, DockMenuState, DockPlace, DockPlan, DockRanges,
    DockSide, MessageButtons, MessageKind, MessageResult, Rect, dock_plan, dock_size_at,
    remembered_for_open,
};
use reppuu_view::{Geometry, pane_min_size, strings};

use crate::app::Win;

/// ドッキングに関する `Win` 側の状態
pub(crate) struct DockState {
    /// ドッキング中の辺(非ドッキング時は None)
    pub side: Option<DockSide>,
    /// このウィンドウに適用している配置(記憶から解決したもの)
    pub layout: DockLayout,
    /// 適用済みの記憶リビジョン(初回は必ず不一致にして、起動時に履歴ファイルの配置を適用する)
    pub rev: u64,
    /// ウィンドウに最後に渡した (ウィンドウ矩形, ドッキング可能範囲, メニュー状態)。同じなら再送信しない
    synced: Option<(Option<Rect>, DockRanges, DockMenuState)>,
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            side: None,
            layout: DockLayout::default(),
            rev: u64::MAX,
            synced: None,
        }
    }
}

impl Win {
    fn dock_scale(&self) -> f64 {
        self.gfx.as_ref().map_or(1.0, |g| g.scale)
    }

    /// 境界線の太さ(物理ピクセル)
    pub(crate) fn dock_boundary_px(&self) -> i32 {
        ((DOCK_BOUNDARY_DIP * self.dock_scale()).round() as i32).max(1)
    }

    /// 辺 `side` にドッキングしたときのサイズ(物理ピクセル)
    fn dock_size_px(&self, side: DockSide) -> i32 {
        (f64::from(self.dock.layout.size_of(side)) * self.dock_scale()).round() as i32
    }

    /// ドッキングウィンドウの配置計算(非ドッキング時は None)。`base` はペイン分割前の領域
    pub(crate) fn dock_plan(&self, base: &Geometry) -> Option<DockPlan> {
        let side = self.dock.side?;
        Some(dock_plan(
            base.pane_rect(),
            side,
            self.dock_size_px(side),
            self.dock_boundary_px(),
            pane_min_size(base),
        ))
    }

    /// ドッキングウィンドウと編集領域の境界矩形(非ドッキング時は None)
    pub(crate) fn dock_boundary_rect(&self) -> Option<Rect> {
        let base = self.base_geometry()?;
        self.dock_plan(&base).map(|p| p.boundary)
    }

    // ---- 記憶(共通の配置・タイプごとの配置・同期) ----

    fn dock_type_id(&self) -> String {
        self.doc_type.id.clone()
    }

    /// 記憶している配置(知らないタイプのタイプごとの配置は除く)
    pub(crate) fn dock_settings(&self) -> DockSettings {
        let mut s = self.history.borrow().dock();
        s.retain_known(|id| self.prefs.types.index_of_id(id).is_some());
        s
    }

    /// 今の文書のタイプが従う配置
    pub(crate) fn effective_dock(&self) -> DockLayout {
        self.dock_settings().effective(&self.dock_type_id())
    }

    /// 配置を記憶に入れる。`force` か、同期がオンなら、ほかのウィンドウにも当てさせる
    fn commit_dock(&mut self, settings: DockSettings, force: bool) {
        let notify = force || settings.sync;
        let rev = {
            let mut h = self.history.borrow_mut();
            h.set_dock(settings, notify);
            h.dock_rev
        };
        self.dock.rev = rev;
    }

    /// 今のタイプが従う配置を `l` にして記憶に入れる(従う先が共通かタイプごとかは変えない)
    fn write_dock_layout(&mut self, l: DockLayout) {
        let id = self.dock_type_id();
        let mut s = self.dock_settings();
        s.set_effective(&id, l);
        self.commit_dock(s, false);
        self.dock.layout = l;
    }

    // ---- ウィンドウの状態を配置に合わせる ----

    /// 現在の配置からドッキングウィンドウの初期矩形を決定する(ドッキング表示なら Some)。
    /// 辺も記憶する(ウィンドウを開けなかった場合は `ensure_outline_window` が巻き戻す)
    pub(crate) fn dock_open_rect(&mut self) -> Option<Rect> {
        let l = self.effective_dock();
        self.dock.layout = l;
        let side = l.place.side().filter(|_| l.shown)?;
        let base = self.base_geometry()?;
        self.dock.side = Some(side);
        self.dock_plan(&base).map(|p| p.window)
    }

    /// アウトライン解析呼び出し時(F11・Alt+F2): ドッキング配置なら表示中フラグを立てる
    pub(crate) fn dock_note_open(&mut self) {
        let mut l = self.effective_dock();
        if l.place.side().is_some() && !l.shown {
            l.shown = true;
            self.write_dock_layout(l);
        }
    }

    /// 配置に合わせてアウトラインウィンドウの状態(ドッキング・フローティング化・開く・閉じる)を同期する
    pub(crate) fn apply_dock(&mut self) {
        let l = self.effective_dock();
        self.dock.layout = l;
        let want = l.place.side().filter(|_| l.shown);
        let open = self.outline_win.is_open();
        match (open, want) {
            (true, Some(side)) => {
                let Some(base) = self.base_geometry() else {
                    return;
                };
                let was = self.dock.side.replace(side);
                if let Some(plan) = self.dock_plan(&base) {
                    if was.is_none() {
                        self.outline_win.dock(plan.window);
                    } else {
                        self.outline_win.set_dock_rect(plan.window);
                    }
                }
                self.after_dock_changed();
            }
            (true, None) => {
                if self.dock.side.take().is_some() {
                    self.outline_win.undock(None);
                    self.after_dock_changed();
                }
            }
            // ウィンドウが閉じていてドッキング表示設定の場合: フォーカスを奪わずに開く
            (false, Some(_)) => self.show_outline_quiet(),
            (false, None) => {}
        }
        self.sync_dock_window();
    }

    /// ドッキングの有無・辺・サイズが変化した後の後処理(編集領域を再計算)
    pub(crate) fn after_dock_changed(&mut self) {
        self.dock.synced = None;
        self.after_split_changed();
    }

    /// ウィンドウへ配置矩形・ドッキング可能範囲・メニュー状態を同期する(前回と同一なら省略)。イベント処理完了ごとに呼ぶ
    pub(crate) fn sync_dock_window(&mut self) {
        if !self.outline_win.is_open() {
            self.dock.synced = None;
            return;
        }
        let (Some(base), Some(scale)) = (self.base_geometry(), self.gfx.as_ref().map(|g| g.scale))
        else {
            return;
        };
        let l = self.dock.layout;
        // 覚えない設定のときは、覚えている大きさを浮かせる大きさに使わない
        let remembered = remembered_for_open(
            self.prefs.outline_remember_geometry,
            self.outline_win.remembered(),
        );
        let float_size = remembered.map_or(
            (
                (320.0 * scale).round() as i32,
                (f64::from(base.pane_rect().h) * 0.8).round() as i32,
            ),
            |p| {
                (
                    (f64::from(p.width) * scale).round() as i32,
                    (f64::from(p.height) * scale).round() as i32,
                )
            },
        );
        let ranges = DockRanges {
            area: base.pane_rect(),
            sizes: DockSide::ALL.map(|s| self.dock_size_px(s)),
            bar: self.dock_boundary_px(),
            edit_min: pane_min_size(&base),
            float_size,
            enabled: l.place != DockPlace::NoDock,
        };
        let settings = self.history.borrow().dock();
        let state = DockMenuState {
            place: l.place,
            sync: settings.sync,
            type_level: settings.is_type_level(&self.dock_type_id()),
            remember_geometry: self.prefs.outline_remember_geometry,
        };
        let rect = self.dock_plan(&base).map(|p| p.window);
        let key = (rect, ranges, state);
        if self.dock.synced == Some(key) {
            return;
        }
        self.outline_win.set_dock_ranges(Some(ranges));
        self.outline_win.set_dock_menu_state(state);
        if let Some(r) = rect {
            self.outline_win.set_dock_rect(r);
        }
        self.dock.synced = Some(key);
    }

    /// イベント処理完了時の同期: 他ウィンドウによる配置変更を反映し(同期有効時・統一時)、ウィンドウへ状態を渡す
    pub(crate) fn dock_poll(&mut self) {
        let rev = self.history.borrow().dock_rev;
        if rev != self.dock.rev {
            self.dock.rev = rev;
            self.apply_dock();
        } else {
            self.sync_dock_window();
        }
    }

    // ---- ウィンドウからの通知 ----

    /// 「ウィンドウの位置」メニューでの選択、またはドッキング可能領域へのドロップ
    pub(crate) fn dock_command(&mut self, cmd: DockCommand) {
        match cmd {
            DockCommand::Place(p) => {
                let mut l = self.effective_dock();
                l.place = p;
                if p.side().is_some() {
                    l.shown = true;
                }
                self.write_dock_layout(l);
                self.apply_dock();
            }
            DockCommand::Sync => {
                let mut s = self.dock_settings();
                s.sync = !s.sync;
                self.commit_dock(s, false);
            }
            DockCommand::InheritCommon => {
                let (id, l) = (self.dock_type_id(), self.effective_dock());
                let mut s = self.dock_settings();
                s.inherit_common(&id, l);
                self.commit_dock(s, false);
            }
            DockCommand::InheritType => {
                let (id, l) = (self.dock_type_id(), self.effective_dock());
                let mut s = self.dock_settings();
                s.inherit_type(&id, l);
                self.commit_dock(s, false);
            }
            DockCommand::Unify => self.notices.push(crate::edit::Notice::DockUnify),
            DockCommand::RememberGeometry => self.outline_toggle_remember_geometry(),
        }
        self.sync_dock_window();
    }

    /// 「継承情報を統一」(確認後): 現在の配置を共通設定および全タイプ別設定にコピーし、全ウィンドウに適用する
    pub(crate) fn dock_unify(&mut self) {
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::OkCancel,
            strings::confirm_title(),
            tr(Id::DockUnifyConfirm),
        );
        if !matches!(answer, Ok(MessageResult::Ok)) {
            return;
        }
        let l = self.effective_dock();
        let mut s = self.dock_settings();
        s.unify(l);
        self.commit_dock(s, true);
        self.apply_dock();
    }

    /// ドッキングウィンドウをドッキング対象外へドロップした: フローティング化し、画面座標矩形 `rect` に配置する
    pub(crate) fn dock_float_at(&mut self, rect: Rect) {
        let mut l = self.effective_dock();
        l.place = DockPlace::Float;
        self.write_dock_layout(l);
        self.dock.layout = l;
        if self.dock.side.take().is_some() {
            self.outline_win.undock(Some(rect));
            self.after_dock_changed();
        }
        self.sync_dock_window();
    }

    /// ドッキングウィンドウの [×]: 表示中フラグを落として閉じる
    pub(crate) fn dock_close_by_user(&mut self) {
        let mut l = self.effective_dock();
        l.shown = false;
        self.write_dock_layout(l);
        self.close_outline_window();
        self.after_dock_changed();
        self.focus_main_window();
    }

    /// ドッキング状態か(「自動的に閉じる」はドッキング中は無効)
    pub(crate) fn outline_docked(&self) -> bool {
        self.dock.side.is_some()
    }

    // ---- 境界線のドラッグ ----

    /// 境界線のドロップ位置 `pt`(クライアント座標)からサイズを計算し、DIP 単位で記憶する
    pub(crate) fn dock_resize_to(&mut self, pt: (i32, i32)) {
        let (Some(side), Some(base)) = (self.dock.side, self.base_geometry()) else {
            return;
        };
        let scale = self.dock_scale();
        let min = (f64::from(DOCK_MIN_DIP) * scale).round() as i32;
        let px = dock_size_at(
            base.pane_rect(),
            side,
            pt,
            self.dock_boundary_px(),
            min,
            pane_min_size(&base),
        );
        let dip = (f64::from(px) / scale).round().max(f64::from(DOCK_MIN_DIP)) as u32;
        let mut l = self.effective_dock();
        if l.size_of(side) == dip {
            return;
        }
        l = l.with_size(side, dip);
        self.write_dock_layout(l);
        self.apply_dock();
    }

    /// 境界線ドラッグ中のガイド表示に使う方向と領域(ペイン配置前のウィンドウ内側領域)
    pub(crate) fn dock_drag_area(&self) -> Option<(DockSide, Rect)> {
        let side = self.dock.side?;
        Some((side, self.base_geometry()?.pane_rect()))
    }
}
