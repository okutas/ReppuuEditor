//! ウィンドウ間で共有する状態。
//!
//! - 履歴ストア(`HistoryStore`): 全ウィンドウで 1 つを共有借用する。借用したまま他ウィンドウやハブを
//!   呼ばない(実行時の二重借用はパニックになる)。
//! - 検索語/条件・置換後文字列/条件・行ジャンプの前回値(`Conds`): ウィンドウごとに保持し、あるウィンドウで
//!   変更されたらハブが他ウィンドウへ配布する。一致位置・検索マーク・検索開始位置は本文位置のためウィンドウ固有。

use std::cell::RefCell;
use std::rc::Rc;

use reppuu_config::{
    DiffSettings, DockSettings, GrepSettings, History, HistoryEdit, OutlineRect, WindowSize,
};
use reppuu_search::SearchOptions;

use crate::app::Win;
use crate::find::SearchState;
use crate::replace_ui::ReplaceState;

/// 履歴ストア。全ウィンドウで 1 インスタンスを共有する
#[derive(Default)]
pub(crate) struct HistoryStore {
    /// このプロセスの記録(新しい順)
    pub mine: History,
    /// 履歴ファイルを最後に読み込み/書き込みした結果
    pub read: History,
    /// 履歴ファイルへ未書き込みの記録があるか
    pub dirty: bool,
    /// 履歴表示が変わるたびに増加するリビジョン(各ウィンドウがメニュー同期済み番号と比較)
    pub rev: u64,
    /// 他ウィンドウへも適用すべきドッキング配置変更のたびに増加するリビジョン
    pub dock_rev: u64,
    /// 管理ダイアログ操作のうち履歴ファイルへ未書き込みの差分(書き込み完了後に空にする)。
    /// 保存時、再読み込みした記録にも適用する
    pub pending: Vec<HistoryEdit>,
}

impl HistoryStore {
    /// 記憶しているウィンドウサイズ(このプロセスの変更値、無ければ履歴ファイルの値)
    pub(crate) fn window(&self) -> Option<WindowSize> {
        self.mine.window.or(self.read.window)
    }

    /// 記憶しているウィンドウ位置(このプロセスの変更値、無ければ履歴ファイルの値)
    pub(crate) fn window_pos(&self) -> Option<(i32, i32)> {
        self.mine.window_pos.or(self.read.window_pos)
    }

    /// 記憶しているアウトラインウィンドウの位置とサイズ(このプロセスの変更値、無ければ履歴ファイルの値)
    pub(crate) fn outline(&self) -> Option<OutlineRect> {
        self.mine.outline.or(self.read.outline)
    }

    /// アウトラインウィンドウのドッキング配置(このプロセスの変更値、無ければ履歴ファイルの値、さらに無ければ既定値)
    pub(crate) fn dock(&self) -> DockSettings {
        self.mine
            .dock
            .clone()
            .or_else(|| self.read.dock.clone())
            .unwrap_or_default()
    }

    /// インポート・エクスポートで前回使用したフォルダ(このプロセスの変更値、無ければ履歴ファイルの値。
    /// 空文字列は設定フォルダ)
    pub(crate) fn import_folder(&self) -> Option<&str> {
        self.mine
            .import_folder
            .as_deref()
            .or(self.read.import_folder.as_deref())
    }

    /// インポート・エクスポートで前回使用したフォルダを記録し、dirty フラグを立てる
    pub(crate) fn set_import_folder(&mut self, folder: String) {
        self.mine.import_folder = Some(folder);
        self.dirty = true;
    }

    /// ドッキング配置を記録する。現在値と異なれば dirty フラグを立てて true。
    /// `notify` が true なら他ウィンドウへ適用させる(`dock_rev` を進める)
    pub(crate) fn set_dock(&mut self, dock: DockSettings, notify: bool) -> bool {
        if self.dock() == dock {
            return false;
        }
        self.mine.dock = Some(dock);
        self.dirty = true;
        if notify {
            self.dock_rev += 1;
        }
        true
    }

    /// ウィンドウサイズを記録する。現在値と異なれば dirty フラグを立てて true
    pub(crate) fn set_window(&mut self, size: WindowSize) -> bool {
        if self.window() == Some(size) {
            return false;
        }
        self.mine.window = Some(size);
        self.dirty = true;
        true
    }

    /// ウィンドウ位置を記録する。現在値と異なれば dirty フラグを立てて true
    pub(crate) fn set_window_pos(&mut self, pos: (i32, i32)) -> bool {
        if self.window_pos() == Some(pos) {
            return false;
        }
        self.mine.window_pos = Some(pos);
        self.dirty = true;
        true
    }

    /// アウトラインウィンドウの位置とサイズを記録する。現在値と異なれば dirty フラグを立てて true
    pub(crate) fn set_outline(&mut self, rect: OutlineRect) -> bool {
        if self.outline() == Some(rect) {
            return false;
        }
        self.mine.outline = Some(rect);
        self.dirty = true;
        true
    }
}

pub(crate) type SharedHistory = Rc<RefCell<HistoryStore>>;

/// ウィンドウ間で共有する検索・置換・行ジャンプ条件
#[derive(Clone, PartialEq)]
pub(crate) struct Conds {
    pub query: String,
    pub opts: SearchOptions,
    /// 見つからないときにメッセージを表示
    pub show_message: bool,
    /// 検索パネルを自動的に閉じる
    pub auto_close: bool,
    /// 先頭(末尾)から再検索する
    pub wrap: bool,
    /// Grep のパネルの選択
    pub grep: GrepSettings,
    /// ファイルの比較のダイアログの選択
    pub diff: DiffSettings,
    /// 置換後の文字列と、置換パネルの条件
    pub replace_with: String,
    pub replace_paste_clipboard: bool,
    pub replace_auto_close: bool,
    pub replace_target: usize,
    pub replace_iterative: bool,
    /// 行ジャンプの前回の値と、行番号の単位
    pub jump_text: String,
    pub jump_wrap_unit: bool,
}

impl Conds {
    /// 起動時の初期値
    pub(crate) fn initial() -> Self {
        Self::of(&SearchState::default(), &ReplaceState::default(), "", false)
    }

    /// 検索・置換・行ジャンプの現在値のスナップショット
    pub(crate) fn of(
        s: &SearchState,
        r: &ReplaceState,
        jump_text: &str,
        jump_wrap_unit: bool,
    ) -> Self {
        Self {
            query: s.query.clone(),
            opts: s.opts,
            show_message: s.show_message,
            auto_close: s.auto_close,
            wrap: s.wrap,
            grep: s.grep.clone(),
            diff: s.diff.clone(),
            replace_with: r.with.clone(),
            replace_paste_clipboard: r.paste_clipboard,
            replace_auto_close: r.auto_close,
            replace_target: r.target,
            replace_iterative: r.iterative,
            jump_text: jump_text.to_string(),
            jump_wrap_unit,
        }
    }

    /// 現在値がこの条件と異なるか(コピーせず比較。イベントごとに呼ばれる)
    pub(crate) fn differs(
        &self,
        s: &SearchState,
        r: &ReplaceState,
        jump_text: &str,
        jump_wrap_unit: bool,
    ) -> bool {
        self.search_differs(s) || self.others_differ(s, r, jump_text, jump_wrap_unit)
    }

    /// 検索条件部分のみ異なるか
    pub(crate) fn search_differs(&self, s: &SearchState) -> bool {
        s.query != self.query
            || s.opts != self.opts
            || s.show_message != self.show_message
            || s.auto_close != self.auto_close
            || s.wrap != self.wrap
    }

    /// 検索条件以外(Grep・比較・置換・行ジャンプ)が異なるか
    pub(crate) fn others_differ(
        &self,
        s: &SearchState,
        r: &ReplaceState,
        jump_text: &str,
        jump_wrap_unit: bool,
    ) -> bool {
        s.grep != self.grep
            || s.diff != self.diff
            || r.with != self.replace_with
            || r.paste_clipboard != self.replace_paste_clipboard
            || r.auto_close != self.replace_auto_close
            || r.target != self.replace_target
            || r.iterative != self.replace_iterative
            || jump_text != self.jump_text
            || jump_wrap_unit != self.jump_wrap_unit
    }

    /// この条件を適用する(一致位置・マッチャーのキャッシュ等は触らない)
    pub(crate) fn apply(
        &self,
        s: &mut SearchState,
        r: &mut ReplaceState,
        jump_text: &mut String,
        jump_wrap_unit: &mut bool,
    ) {
        self.apply_search(s);
        self.apply_others(s, r, jump_text, jump_wrap_unit);
    }

    /// 検索条件部分のみ適用する
    pub(crate) fn apply_search(&self, s: &mut SearchState) {
        s.query.clone_from(&self.query);
        s.opts = self.opts;
        s.show_message = self.show_message;
        s.auto_close = self.auto_close;
        s.wrap = self.wrap;
    }

    /// 検索条件以外(Grep・比較・置換・行ジャンプ)を適用する
    pub(crate) fn apply_others(
        &self,
        s: &mut SearchState,
        r: &mut ReplaceState,
        jump_text: &mut String,
        jump_wrap_unit: &mut bool,
    ) {
        s.grep.clone_from(&self.grep);
        s.diff.clone_from(&self.diff);
        r.with.clone_from(&self.replace_with);
        r.paste_clipboard = self.replace_paste_clipboard;
        r.auto_close = self.replace_auto_close;
        r.target = self.replace_target;
        r.iterative = self.replace_iterative;
        jump_text.clone_from(&self.jump_text);
        *jump_wrap_unit = self.jump_wrap_unit;
    }
}

impl Win {
    /// このウィンドウの条件が `c` と異なるか。`share_search` が false(検索条件非共有設定)なら検索部分は比較しない
    pub(crate) fn conds_differ(&self, c: &Conds, share_search: bool) -> bool {
        if share_search {
            c.differs(
                &self.search,
                &self.replace,
                &self.jump_text,
                self.jump_wrap_unit,
            )
        } else {
            c.others_differ(
                &self.search,
                &self.replace,
                &self.jump_text,
                self.jump_wrap_unit,
            )
        }
    }

    /// このウィンドウの条件のスナップショット
    pub(crate) fn export_conds(&self) -> Conds {
        Conds::of(
            &self.search,
            &self.replace,
            &self.jump_text,
            self.jump_wrap_unit,
        )
    }

    /// 他ウィンドウで変更された条件をこのウィンドウへ適用する。`share_search` が false なら検索部分は適用しない
    pub(crate) fn import_conds(&mut self, c: &Conds, share_search: bool) {
        if share_search {
            c.apply(
                &mut self.search,
                &mut self.replace,
                &mut self.jump_text,
                &mut self.jump_wrap_unit,
            );
        } else {
            c.apply_others(
                &mut self.search,
                &mut self.replace,
                &mut self.jump_text,
                &mut self.jump_wrap_unit,
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/shared/tests.rs"]
mod tests;
