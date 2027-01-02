//! ウィンドウサイズ・アウトラインウィンドウの位置とサイズの記憶(履歴コンテナとのやり取り)。
//!
//! 記憶する値は履歴コンテナ(全ウィンドウで共有)へ格納し、次に開くウィンドウが即座に使う。
//! 履歴ファイルへは履歴と同じタイミングで書く(コンテナに未保存フラグが付くため、次回の履歴保存時に一緒に書かれる)。
//! 記憶・使用しない場合(`Win::remember_geometry` が偽)は何もしない。

use reppuu_config::OutlineRect;
use reppuu_platform::{OutlinePlacement, remembered_for_open};
use winit::event_loop::ActiveEventLoop;

use crate::app::Win;
use crate::config::{INITIAL_HEIGHT, INITIAL_WIDTH};
use crate::winsize::{self, OpenPlacement, OpenSize};

impl Win {
    /// このウィンドウを開くときの大きさと位置。設定(`[window]`)の決め方に従い、覚えた大きさ・位置も使う
    /// (大きさは主な画面の作業領域に収め、位置は画面に入らなければ OS 任せに戻す)。
    /// 覚えない・使わないときは、決まった大きさで、位置は OS 任せで開く
    pub(crate) fn open_placement(&self, event_loop: &ActiveEventLoop) -> OpenPlacement {
        let default = (INITIAL_WIDTH, INITIAL_HEIGHT);
        if !self.remember_geometry {
            return OpenPlacement {
                size: OpenSize {
                    width: default.0,
                    height: default.1,
                    maximized: false,
                },
                position: None,
            };
        }
        let (saved, saved_pos) = {
            let history = self.history.borrow();
            (history.window(), history.window_pos())
        };
        let scale = event_loop
            .primary_monitor()
            .map_or(1.0, |m| m.scale_factor());
        let limit = self
            .main_ops
            .primary_inner_limit(scale)
            .map(|(w, h)| (f64::from(w) / scale, f64::from(h) / scale));
        // 位置が画面に入っているかは、モニターの作業領域(タスクバーなどを除く)で確かめる
        let monitors = self.main_ops.monitor_work_areas();
        winsize::open_placement(
            &self.prefs.window,
            saved,
            saved_pos,
            default,
            limit,
            &monitors,
        )
    }

    /// このウィンドウの大きさ・位置を、覚えるか。覚えない・使わないとき(`remember_geometry` が偽)と、
    /// 外側の大きさ・位置を指定して作ったウィンドウ(`geometry_fixed`。起動引数 `-SX` ほか)は覚えない
    fn window_geometry_remembered(&self) -> bool {
        winsize::should_remember(self.remember_geometry, self.geometry_fixed)
    }

    /// ウィンドウが動いた(`pos` は外側の左上。画面の座標)。位置を覚える。最大化・最小化の間、
    /// 並べる操作による動き、覚えない・使わないときは覚えない
    pub(crate) fn remember_window_pos(&mut self, pos: (i32, i32)) {
        if !self.window_geometry_remembered() || !self.arrange_guard.should_remember_move() {
            return;
        }
        let Some(window) = &self.window else { return };
        if window.is_minimized() == Some(true) || window.is_maximized() {
            return;
        }
        self.history.borrow_mut().set_window_pos(pos);
    }

    /// 烈風の並べる操作(重ねて表示・並べて表示・縦横の最大化)を、このウィンドウに行った。
    /// そのあとに来る大きさの変化を、覚えないようにする(最小化しているときは、並べられないので何もしない)
    pub(crate) fn note_arranged(&mut self) {
        let Some(window) = &self.window else { return };
        if window.is_minimized() == Some(true) {
            return;
        }
        let size = window.inner_size();
        self.arrange_guard.begin((size.width, size.height));
    }

    /// いまの大きさを覚える(大きさが変わったとき・最大化や元に戻すとき)。最大化していれば、元に戻したときの大きさと
    /// 「最大化していた」を覚える。最小化しているときは覚えない。位置は `remember_window_pos`
    pub(crate) fn remember_window_size(&mut self) {
        if !self.window_geometry_remembered() {
            return;
        }
        let Some(window) = &self.window else { return };
        if window.is_minimized() == Some(true) {
            return;
        }
        let maximized = window.is_maximized();
        let physical = if maximized {
            self.main_ops.restored_inner_size(self.owner())
        } else {
            let size = window.inner_size();
            Some((size.width, size.height))
        };
        let Some(size) =
            physical.and_then(|p| winsize::to_remember(p, window.scale_factor(), maximized))
        else {
            return;
        };
        self.history.borrow_mut().set_window(size);
        // 位置はウィンドウ移動通知(`Moved`)でも記録するが、一度も動かさないウィンドウには通知が来ない。
        // 作成直後のサイズ変更通知でも現在位置を記録する
        if winsize::position_to_remember(maximized, false)
            && let Ok(pos) = window.outer_position()
        {
            self.history.borrow_mut().set_window_pos((pos.x, pos.y));
        }
    }

    /// 履歴にあるアウトラインウィンドウの位置とサイズを、次回表示時に使えるようウィンドウ側へ渡す(起動時)
    pub(crate) fn seed_outline_placement(&self) {
        if !self.remember_geometry {
            return;
        }
        if let Some(r) = self.history.borrow().outline() {
            self.outline_win.seed_remembered(OutlinePlacement {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
            });
        }
    }

    /// アウトラインウィンドウが記憶している位置とサイズ(表示中なら現在値)を履歴コンテナへ格納する。
    /// ウィンドウの位置とサイズを記憶しない設定のときも格納しない
    pub(crate) fn sync_outline_placement(&mut self) {
        if !self.remember_geometry {
            return;
        }
        if let Some(rect) = placement_for_history(
            self.prefs.outline_remember_geometry,
            self.outline_win.remembered(),
        ) {
            self.history.borrow_mut().set_outline(rect);
        }
    }
}

/// 履歴に書くアウトラインウィンドウの位置とサイズ。記憶しない設定・未記録・不正値のときは None
pub(crate) fn placement_for_history(
    remember_geometry: bool,
    remembered: Option<OutlinePlacement>,
) -> Option<OutlineRect> {
    let p = remembered_for_open(remember_geometry, remembered)?;
    let rect = OutlineRect {
        x: p.x,
        y: p.y,
        width: p.width,
        height: p.height,
    };
    rect.is_valid().then_some(rect)
}

#[cfg(test)]
#[path = "../../../test/app/unit/winmemory/tests.rs"]
mod tests;
