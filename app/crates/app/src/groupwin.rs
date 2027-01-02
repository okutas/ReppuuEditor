//! ウィンドウ(`Win`)側のグループ関連ヘルパー操作。グループテーブル本体はハブが所有する(`groups.rs`)。

use crate::app::Win;
use crate::edit::Notice;
use crate::groups::{CloseScope, GroupInfo, LastTab, last_tab_action};
use crate::save::Action;

impl Win {
    /// このウィンドウを閉じるとき、グループの最後のタブとして、どう扱うか
    pub(crate) fn last_tab_for(&self, scope: CloseScope) -> LastTab {
        last_tab_action(
            self.group_info.grouping,
            self.prefs.tab.retain_empty,
            scope,
            self.group_info.tabs_in_group,
            self.is_empty_window(),
        )
    }

    /// 自グループの概要情報を受け取る(変化があればタブバーを再構築する)
    pub(crate) fn set_group_info(&mut self, info: GroupInfo) {
        if self.group_info == info {
            return;
        }
        self.group_info = info;
        self.tabs_changed();
    }

    /// 閉じる要求のうち、グループの最後のタブを(無題)の文書にする形。変更があれば保存の確認をする
    /// (既に変更の無い(無題)の文書なら何もしない)
    pub(crate) fn close_to_untitled(&mut self) {
        if self.is_empty_window() {
            return;
        }
        self.abort_background();
        self.notices.push(Notice::Guarded(Action::New));
    }

    /// 見せたあとの描き直し(隠れている間は描かないので、全体を描く)。タブバーも置き直す
    pub(crate) fn repaint_after_show(&mut self) {
        self.sync_tabbar();
        self.sync_top_band();
        self.paint_all();
    }

    /// 隠したまま作る(グループの新しいタブ)。ウィンドウを作る前に呼ぶ
    pub(crate) fn set_create_hidden(&mut self, hidden: bool) {
        self.create_hidden = hidden;
    }

    /// ウィンドウ枠の位置をコピーされた際、そのサイズ変更を記憶しない(保存用ウィンドウサイズを変更しない)
    pub(crate) fn note_frame_copied(&mut self) {
        self.note_arranged();
    }
}
