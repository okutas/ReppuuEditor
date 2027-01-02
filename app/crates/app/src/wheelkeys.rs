//! ホイールと組み合わせるキー・ボタンの決め方と、滑らかなスクロールの進め方。
//! 決め方は純粋な関数で、`Win` の部分は、それを本文のスクロールにつなぐだけ。

use std::time::{Duration, Instant};

use reppuu_view::smooth_step;
use winit::event::{MouseButton, MouseScrollDelta};

use crate::app::Win;
use crate::config::WheelKey;
use crate::keyname::KeyBase;

/// 滑らかなスクロールの 1 コマの間隔
pub(crate) const SMOOTH_INTERVAL: Duration = Duration::from_millis(16);

/// 押している間のマウスのボタン(中・サイドの 2 つ。左・右は組み合わせに使わない)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HeldButtons {
    pub middle: bool,
    pub side1: bool,
    pub side2: bool,
}

impl HeldButtons {
    /// ボタン `button` を押した・離した印を付ける。組み合わせに使うボタンなら true
    pub(crate) fn set(&mut self, button: MouseButton, down: bool) -> bool {
        match button {
            MouseButton::Middle => self.middle = down,
            MouseButton::Back => self.side1 = down,
            MouseButton::Forward => self.side2 = down,
            _ => return false,
        }
        true
    }

    /// 押下の記録を消す(フォーカスを失ったとき)
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// ホイールを回したときの動き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WheelAction {
    /// フォントの拡大縮小
    Zoom,
    /// 横にスクロール
    Horizontal,
    /// 1 目盛りで 1 ページ縦にスクロール
    Page,
    /// 縦にスクロール(組み合わせなし)
    Vertical,
}

/// `key` の組み合わせを、今押しているか
fn key_down(key: WheelKey, held: HeldButtons, ctrl: bool, shift: bool) -> bool {
    match key {
        WheelKey::None => false,
        WheelKey::Middle => held.middle,
        WheelKey::Side1 => held.side1,
        WheelKey::Side2 => held.side2,
        WheelKey::Ctrl => ctrl,
        WheelKey::Shift => shift,
    }
}

/// 押しているキー・ボタンから、ホイールの動きを決める。
/// Ctrl を組み合わせのどちらにも使っていないときだけ、Ctrl+ホイールは拡大縮小(いつも先に決める)。
/// そのほかは、横スクロール、ページスクロールの順(同じキーなら横スクロールが勝つ)
pub(crate) fn wheel_action(
    page: WheelKey,
    hscroll: WheelKey,
    held: HeldButtons,
    ctrl: bool,
    shift: bool,
) -> WheelAction {
    let ctrl_free = page != WheelKey::Ctrl && hscroll != WheelKey::Ctrl;
    if ctrl && ctrl_free {
        WheelAction::Zoom
    } else if key_down(hscroll, held, ctrl, shift) {
        WheelAction::Horizontal
    } else if key_down(page, held, ctrl, shift) {
        WheelAction::Page
    } else {
        WheelAction::Vertical
    }
}

/// 動きに合わせて、ホイールの動き `(横の桁, 縦の行)`(下・右が正)を直す。
/// `per_notch` は 1 目盛りの行数、`full_rows` は 1 ページの行数。
/// 横スクロールは縦の動きも横へ回し、ページスクロールは縦の動きを 1 目盛り = 1 ページに換える
pub(crate) fn wheel_move(
    action: WheelAction,
    (dx, dy): (f64, f64),
    per_notch: f64,
    full_rows: f64,
) -> (f64, f64) {
    match action {
        WheelAction::Horizontal => (dx + dy, 0.0),
        WheelAction::Page => (dx, dy / per_notch.max(1.0) * full_rows),
        WheelAction::Zoom | WheelAction::Vertical => (dx, dy),
    }
}

/// ホイールの 1 目盛りに数える画素の、行の高さ・桁の幅に対する倍率(画素で届くホイール)
const PIXELS_PER_NOTCH: f64 = 3.0;

/// ホイールの動きを、軸ごとの目盛りの数 `(横, 縦)`(右・下が正)にする。
/// 行で届くときは 1 で 1 目盛り、画素で届くときは、縦は行の高さ × 3、横は桁の幅 × 3 で 1 目盛り
pub(crate) fn wheel_notches(
    delta: MouseScrollDelta,
    line_height: f64,
    cell_width: f64,
) -> (f64, f64) {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => (-f64::from(x), -f64::from(y)),
        MouseScrollDelta::PixelDelta(p) => (
            -p.x / (PIXELS_PER_NOTCH * cell_width),
            -p.y / (PIXELS_PER_NOTCH * line_height),
        ),
    }
}

/// 軸の目盛りの数 `add`(右・下が正)の向きのキー。縦は `vertical`。動きが無ければ None
pub(crate) fn wheel_key_base(vertical: bool, add: f64) -> Option<KeyBase> {
    if add > 0.0 {
        Some(if vertical {
            KeyBase::WheelDown
        } else {
            KeyBase::WheelRight
        })
    } else if add < 0.0 {
        Some(if vertical {
            KeyBase::WheelUp
        } else {
            KeyBase::WheelLeft
        })
    } else {
        None
    }
}

/// 軸の端数 `rest` に目盛りの数 `add` を足し、整数になった分(符号つき)を返す。端数は `rest` に残る。
/// 向きが変わったら、それまでの端数は捨てる
pub(crate) fn take_notches(rest: &mut f64, add: f64) -> i64 {
    if add == 0.0 {
        return 0;
    }
    if *rest * add < 0.0 {
        *rest = 0.0;
    }
    *rest += add;
    let whole = rest.trunc();
    *rest -= whole;
    whole as i64
}

/// 滑らかなスクロールに回すか。設定が入で、動かす量が 2 以上のとき。
/// 残りがあるときは、1 でも残りに足す(順番を保つため)
pub(crate) fn takes_smooth_path(enabled: bool, rest: (i64, i64), add: (i64, i64)) -> bool {
    enabled && (rest != (0, 0) || add.0.abs() >= 2 || add.1.abs() >= 2)
}

/// 残り `rest`(行, 桁)の、次の 1 コマで進める量
pub(crate) fn smooth_frame(rest: (i64, i64)) -> (i64, i64) {
    (smooth_step(rest.0), smooth_step(rest.1))
}

impl Win {
    /// ボタンの押下の記録を更新する。ホイールの組み合わせに使うボタンなら true
    pub(crate) fn record_button(&mut self, button: MouseButton, down: bool) -> bool {
        self.held_buttons.set(button, down)
    }

    /// 縦 `rows` 行・横 `cols` 桁のスクロールを要求する(ホイール・スクロールバークリック)。
    /// 滑らかな設定のときは、残りに加算して時間で進める
    pub(crate) fn scroll_request(&mut self, rows: i64, cols: i64) {
        if takes_smooth_path(self.prefs.scroll_smooth, self.smooth_rest, (rows, cols)) {
            self.smooth_rest.0 += rows;
            self.smooth_rest.1 += cols;
            // 最初の 1 コマはすぐ進める
            self.smooth_advance(Instant::now());
            return;
        }
        if rows != 0 {
            self.scroll_by_rows(rows);
        }
        if cols != 0 {
            self.scroll_by_cols(cols);
        }
    }

    /// 1 コマ進める。端に着いた向きの残りは捨てる。残りがあれば次のコマを予約する
    fn smooth_advance(&mut self, now: Instant) {
        let (rows, cols) = smooth_frame(self.smooth_rest);
        self.smooth_rest.0 -= rows;
        self.smooth_rest.1 -= cols;
        if rows != 0 {
            let before = (self.viewport.top_line, self.viewport.top_row);
            self.scroll_by_rows(rows);
            if (self.viewport.top_line, self.viewport.top_row) == before {
                self.smooth_rest.0 = 0;
            }
        }
        if cols != 0 {
            let before = self.viewport.left_col;
            self.scroll_by_cols(cols);
            if self.viewport.left_col == before {
                self.smooth_rest.1 = 0;
            }
        }
        self.smooth_next = (self.smooth_rest != (0, 0)).then_some(now + SMOOTH_INTERVAL);
    }

    /// 時間が来たら 1 コマ進める
    pub(crate) fn smooth_tick(&mut self, now: Instant) {
        if self.smooth_next.is_some_and(|due| now >= due) {
            self.smooth_advance(now);
        }
    }

    /// 次のコマの時刻(無ければ None)
    pub(crate) fn smooth_due(&self) -> Option<Instant> {
        self.smooth_next
    }

    /// 残りを一度に進めて止める(キー入力・クリック・文書の入れ替え・フォーカスを失ったとき)
    pub(crate) fn smooth_finish(&mut self) {
        if self.smooth_rest == (0, 0) {
            self.smooth_next = None;
            return;
        }
        let (rows, cols) = std::mem::take(&mut self.smooth_rest);
        self.smooth_next = None;
        if rows != 0 {
            self.scroll_by_rows(rows);
        }
        if cols != 0 {
            self.scroll_by_cols(cols);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/wheelkeys/tests.rs"]
mod tests;
