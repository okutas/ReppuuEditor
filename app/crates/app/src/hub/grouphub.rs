//! ハブにおけるグループ関連操作: タブ切り替え(表示・非表示・枠位置のコピー)、閉鎖後の次タブ表示、
//! グループ化有効・無効切り替え時の統合・分離。グループテーブル自体の操作は `groups.rs`(純粋関数)。
//!
//! タブ 1 つは 1 ウィンドウ。各グループのアクティブタブのみ表示し、他のタブは非表示にする。
//! 切り替え手順: (1) 表示中ウィンドウの枠位置を新ウィンドウへコピーする、(2) 新ウィンドウを表示して前面に出す、
//! (3) その後で前ウィンドウを隠す(先に隠すと一瞬デスクトップが見えるため)。
//! 非表示ウィンドウは描画をスキップする(`paint_now` 入口で停止)ため、再表示時に全体を描画する。

use super::*;

impl Hub {
    /// グループ化するべきか: タブバーを出していて、グループ化の設定がオン
    pub(super) fn grouping_wanted(&self) -> bool {
        let tab = &self.common.prefs.tab;
        tab.show && tab.group
    }

    /// タブ・ウィンドウ一覧・次と前のウィンドウ・左右を閉じるが使う、グループ化しないときのウィンドウの並び:
    /// タブバーを出しているときは、並べ替えられるタブの並び。出していないときは開いた順
    pub(super) fn listing_order(&self) -> Vec<WinKey> {
        listing_of(
            self.grouping,
            self.common.prefs.tab.show,
            &self.tab_order,
            &self.order,
        )
    }

    /// 新しいグループを、元のウィンドウの内側の位置から、この距離(物理ピクセル)だけずらして置く(メニューの「新しいグループに分ける」)
    const SEPARATE_OFFSET: i32 = 40;

    /// タブの操作(メニューから)
    pub(super) fn tab_op(&mut self, op: TabOp, subject: WinKey) {
        match op {
            TabOp::MoveRight | TabOp::MoveLeft => {
                let forward = op == TabOp::MoveRight;
                if self.grouping {
                    self.groups.move_tab(subject, forward);
                } else if self.common.prefs.tab.show {
                    move_key(&mut self.tab_order, subject, forward);
                }
            }
            TabOp::NextGroup | TabOp::PrevGroup => {
                if self.grouping
                    && let Some(key) = self.groups.step_group(subject, op == TabOp::NextGroup)
                {
                    self.activate(key);
                }
            }
            TabOp::Separate => self.separate_tab(subject, None),
            TabOp::JoinNext | TabOp::JoinPrev => {
                let Some(from) = self.groups.group_of(subject).filter(|_| self.grouping) else {
                    return;
                };
                let n = self.groups.len();
                if n < 2 {
                    return;
                }
                let to = if op == TabOp::JoinNext {
                    (from + 1) % n
                } else {
                    (from + n - 1) % n
                };
                // 移す先のグループの末尾へ
                self.join_tab(subject, to, None);
            }
        }
    }

    /// タブのドラッグを離した。離した所を判定して、並び替え・移す・分けるのどれかを行う
    pub(super) fn tab_drop(&mut self, origin: WinKey, drop: TabDrop) {
        let Some(win) = self.wins.get(&origin) else {
            return;
        };
        let point = if let Some(slot) = drop.slot {
            DropPoint::OwnBar { slot }
        } else if drop.on_bar {
            // 自分のタブバーの上でも、ボタンの上など入る位置が無い所は、何もしない
            return;
        } else {
            // 離した点の下にある、このプロセスのウィンドウとそのタブバー
            let target = win
                .main_ops
                .window_at(drop.at.0, drop.at.1)
                .and_then(|(native, x, y)| {
                    self.wins
                        .iter()
                        .find(|(k, w)| **k != origin && w.owner() == native)
                        .map(|(k, _)| (*k, x, y))
                });
            let other = target.and_then(|(key, x, y)| {
                let group = self.groups.group_of(key)?;
                let slot = self.wins.get_mut(&key)?.tab_drop_slot(x, y)?;
                Some(DropPoint::OtherBar { group, slot })
            });
            other.unwrap_or(DropPoint::Outside)
        };
        let tabs_in_group = if self.grouping {
            self.groups.tabs_of(drop.key).len()
        } else {
            self.tab_order.len()
        };
        match decide_drop(self.grouping, tabs_in_group, drop.from, point) {
            DropAction::Nothing => {}
            DropAction::Reorder { to } => {
                if self.grouping {
                    self.groups.reorder(drop.key, to);
                } else if self.common.prefs.tab.show {
                    reorder_keys(&mut self.tab_order, drop.key, to);
                }
            }
            DropAction::Join { group, pos } => {
                if self.groups.group_of(drop.key) != Some(group) {
                    self.join_tab(drop.key, group, Some(pos));
                }
            }
            DropAction::Separate => {
                // つかんだ所が離した点に来るように、内側の左上の位置を決める
                let at = (
                    drop.at.0 - drop.grab_client.0,
                    drop.at.1 - drop.grab_client.1,
                );
                self.separate_tab(drop.key, Some(at));
            }
        }
    }

    /// タブ `key` を、グループ `to_group` の `pos`(None は末尾)へ移す。移したタブが、そのグループの今のタブになる。
    /// 元のグループは、次のタブを出す(タブが無くなったら、そのグループは無くなる)
    fn join_tab(&mut self, key: WinKey, to_group: usize, pos: Option<usize>) {
        let Some(from_group) = self.groups.group_of(key) else {
            return;
        };
        if from_group == to_group {
            return;
        }
        let Some(target_current) = self.groups.current_of(to_group) else {
            return;
        };
        let was_current = self.groups.is_current(key);
        let Some((_, removed)) = self.groups.join(key, to_group, pos) else {
            return;
        };
        // 元のグループで見えていたなら、次のタブを元の場所に見せる(移すタブの枠の位置を、移す前に写す)
        if was_current && let Some(next) = removed.and_then(|r| r.now_current) {
            self.show_in_place_of(key, next);
        }
        // 移した先の今のタブの場所に、移したタブを見せてから、先の今のタブを隠す
        self.show_in_place_of(target_current, key);
        if let Some(from) = self.wins.get_mut(&target_current) {
            from.main_ops.hide(from.owner());
            from.outline_win.set_visible(false);
        }
    }

    /// タブ `key` を今のグループから外して、新しいグループにする(タブが 1 つのグループでは何もしない)。
    /// `client_at` は新しいウィンドウの内側の左上の位置(画面の座標)。None なら、元のウィンドウから少しずらす
    pub(super) fn separate_tab(&mut self, key: WinKey, client_at: Option<(i32, i32)>) {
        let Some(group) = self.groups.group_of(key).filter(|_| self.grouping) else {
            return;
        };
        if self.groups.tabs_of(key).len() < 2 {
            return;
        }
        let Some(source) = self.groups.current_of(group) else {
            return;
        };
        // 元のグループが見えている場所(置く位置を決めるのと、隠れたタブへ枠を写すのに使う)
        let Some(source_native) = self.wins.get(&source).map(Win::owner) else {
            return;
        };
        let at = client_at.or_else(|| {
            self.wins.get(&source).map(|w| {
                let (x, y) = w.main_ops.client_to_screen(source_native, 0, 0);
                (x + Self::SEPARATE_OFFSET, y + Self::SEPARATE_OFFSET)
            })
        });
        let was_current = source == key;
        let Some((_, removed)) = self.groups.separate(key) else {
            return;
        };
        if was_current {
            // 見えていたタブを動かす前に、次のタブを元の場所に見せる
            if let Some(next) = removed.now_current {
                self.show_in_place_of(key, next);
            }
        } else if let Some(win) = self.wins.get(&key) {
            // 隠れていたタブには、元の枠の大きさを写す
            win.main_ops.copy_frame(source_native, win.owner());
        }
        let Some(win) = self.wins.get_mut(&key) else {
            return;
        };
        if let Some((x, y)) = at {
            win.main_ops.place_client_at(win.owner(), x, y);
        } else {
            win.main_ops.show_inactive(win.owner());
        }
        // 新しいグループは「常に手前に表示」にしない
        win.topmost = false;
        win.main_ops.set_topmost(win.owner(), false);
        win.note_frame_copied();
        win.outline_win.set_visible(true);
        win.repaint_after_show();
        win.bring_to_front();
    }

    /// そのウィンドウが見えているか(隠していない)
    fn is_shown(&self, key: WinKey) -> bool {
        self.wins
            .get(&key)
            .is_some_and(|w| w.main_ops.is_visible(w.owner()))
    }

    /// グループのタブ `key` を前に出す。グループ化のときは、そのタブに切り替える(隠れていれば見せる)。
    /// グループ化しないときは、そのウィンドウを前に出す
    pub(super) fn activate(&mut self, key: WinKey) {
        if self.grouping && self.groups.group_of(key).is_some() {
            self.switch_to(key);
        } else if let Some(win) = self.wins.get(&key) {
            win.bring_to_front();
        }
    }

    /// 通知ダイアログ表示前に、対象タブを表示可能な状態にする(非表示タブなら切り替え、
    /// 最小化グループなら復元する)
    pub(super) fn reveal(&mut self, key: WinKey) {
        if !self.grouping {
            return;
        }
        let minimized = self
            .wins
            .get(&key)
            .is_some_and(|w| w.main_ops.is_minimized(w.owner()));
        if !self.is_shown(key) || minimized {
            self.switch_to(key);
        }
    }

    /// グループの今のタブを `key` に切り替える。前に出して、フォーカスを渡す
    pub(super) fn switch_to(&mut self, key: WinKey) {
        let Some(group) = self.groups.group_of(key) else {
            if let Some(win) = self.wins.get(&key) {
                win.bring_to_front();
            }
            return;
        };
        let Some(cur) = self.groups.current_of(group) else {
            return;
        };
        if cur == key {
            // すでに今のタブ。最小化していれば元に戻して、前に出す
            if let Some(win) = self.wins.get(&key) {
                win.bring_to_front();
            }
            return;
        }
        // 最小化しているグループは、元に戻してから(最小化したままでは、見えている枠の位置が写せない)
        if let Some(from) = self.wins.get(&cur)
            && from.main_ops.is_minimized(from.owner())
        {
            from.bring_to_front();
        }
        self.show_in_place_of(cur, key);
        self.groups.set_current(key);
        // 前のウィンドウは、新しいほうを見せたあとで隠す
        if let Some(from) = self.wins.get_mut(&cur) {
            from.main_ops.hide(from.owner());
            from.outline_win.set_visible(false);
        }
    }

    /// `from` ウィンドウの位置に非表示の `to` を表示する: 枠位置をコピーし、表示して前面に出す。
    /// 「常に手前に表示」はグループ単位で共有するため `to` にも揃える
    fn show_in_place_of(&mut self, from: WinKey, to: WinKey) {
        let (from_native, topmost) = match self.wins.get(&from) {
            Some(w) => (w.owner(), w.topmost),
            None => return,
        };
        let Some(win) = self.wins.get_mut(&to) else {
            return;
        };
        let ops = &win.main_ops;
        // (1) 隠したまま枠の位置を写す(最大化の形に変えるときだけ、写すと同時に見える)
        ops.copy_frame(from_native, win.owner());
        win.note_frame_copied();
        // (2) 見せて前に出す
        win.topmost = topmost;
        win.main_ops.set_topmost(win.owner(), topmost);
        win.main_ops.show_inactive(win.owner());
        win.outline_win.set_visible(true);
        win.repaint_after_show();
        let Some(win) = self.wins.get(&to) else {
            return;
        };
        win.bring_to_front();
    }

    /// ウィンドウ `key` を閉じる前に、グループから外す。今のタブを外したときは、右のタブ(無ければ左)を
    /// 閉じるウィンドウの場所に見せる。タブが無くなったグループは消える
    pub(super) fn leave_group(&mut self, key: WinKey) {
        if !self.grouping {
            return;
        }
        let was_current = self.groups.is_current(key);
        let Some(removed) = self.groups.remove(key) else {
            return;
        };
        if was_current && let Some(next) = removed.now_current {
            self.show_in_place_of(key, next);
        }
    }

    /// グループ化設定が変更されていれば統合・分離する。有効化時: 全ウィンドウを現在ウィンドウ(最後にフォーカスを得たウィンドウ)の
    /// 1 グループにまとめる(タブ順は開いた順)。無効化時: 非表示ウィンドウをすべて表示する(位置は各グループの枠位置)
    pub(super) fn sync_grouping(&mut self) {
        let want = self.grouping_wanted();
        if want == self.grouping {
            return;
        }
        if want {
            self.enable_grouping();
        } else {
            self.disable_grouping();
        }
    }

    fn enable_grouping(&mut self) {
        self.grouping = true;
        let current = self
            .active
            .filter(|k| self.wins.contains_key(k))
            .or_else(|| self.order.first().copied());
        let Some(current) = current else {
            return;
        };
        self.groups.merge_all(&self.order, current);
        for key in self.order.clone() {
            let Some(win) = self.wins.get_mut(&key) else {
                continue;
            };
            // OS のウィンドウの開く・閉じる・最小化のアニメーションを止める(切り替えで出ないように)
            win.main_ops.set_transitions_disabled(win.owner(), true);
            if key != current {
                win.main_ops.hide(win.owner());
                win.outline_win.set_visible(false);
            }
        }
        // 今のウィンドウは、見えているまま。タブバーは、次の配り直しでグループのタブになる
    }

    fn disable_grouping(&mut self) {
        self.grouping = false;
        let groups = std::mem::take(&mut self.groups);
        let mut front: Option<WinKey> = None;
        for group in groups.groups() {
            let Some(&cur) = group.tabs.get(group.current) else {
                continue;
            };
            for &key in group.tabs.iter().filter(|k| **k != cur) {
                self.show_in_place_of(cur, key);
                // 見せたあとは、今のタブだったウィンドウを前に出す
            }
            if front.is_none() || self.active == Some(cur) {
                front = Some(cur);
            }
        }
        for key in self.order.clone() {
            if let Some(win) = self.wins.get(&key) {
                win.main_ops.set_transitions_disabled(win.owner(), false);
            }
        }
        if let Some(win) = front.and_then(|k| self.wins.get(&k)) {
            win.bring_to_front();
        }
    }
}
