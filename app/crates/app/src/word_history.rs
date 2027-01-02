//! 検索・置換入力欄の履歴: 語の記録、欄の右にある ▼ とキー(↑ ↓ Alt+↓)の動き、一覧メニュー。
//! データ構造・マージ処理・ファイル入出力は `config`。ここは記録の入口と UI との連携。
//! 一覧文字列の作り方と、↑ ↓ で選ぶ語の決め方は非 UI の純粋な関数。

use reppuu_config::{Id, push_word, tr};
use reppuu_platform::PopupItem;
use reppuu_ui::{ControlId, FieldHistory};
use reppuu_view::strings;

use crate::app::Win;
use crate::edit::Notice;
use crate::grep_panel::{
    G_DIRS, G_EXCLUDE_DIRS, G_EXCLUDE_FILES, G_FILES, G_QUERY, G_REPLACE_WITH,
};
use crate::recent::{LABEL_MAX_CHARS, shorten_path};
use crate::replace_ui::{R_FIND, R_WITH};
use crate::search_box::ID_TOOLBAR_SEARCH;
use crate::search_ui::ID_QUERY;

/// 入力欄の右の、履歴の一覧を出すボタンの文字(アクセスキーは持たない)
pub(crate) const HISTORY_ARROW: &str = "▼";
/// 一覧の項目に出す語の長さの上限(文字数)。超えたら、ここで切って「...」を付ける
const MENU_WORD_MAX_CHARS: usize = 60;
const ELLIPSIS: &str = "...";

/// 一覧の項目の文字列: 60 文字を超える語はそこで切って「...」を付け、`&` は `&&` にする(アクセスキーにならないように)
pub(crate) fn word_menu_label(word: &str) -> String {
    let text = match word.char_indices().nth(MENU_WORD_MAX_CHARS) {
        Some((end, _)) => format!("{}{ELLIPSIS}", &word[..end]),
        None => word.to_string(),
    };
    text.replace('&', "&&")
}

/// 検索場所の一覧の項目の文字列: 長いパスは、途中を縮めて終わりを残す(最近使ったファイルのメニューと同じ縮め方)
pub(crate) fn place_menu_label(word: &str) -> String {
    word_menu_label(&shorten_path(word, LABEL_MAX_CHARS))
}

/// 履歴の一覧のメニューの項目(新しい順)。履歴が空なら、灰色の「(なし)」を 1 つ
pub(crate) fn word_menu(words: &[String]) -> Vec<PopupItem> {
    menu_items(words, word_menu_label)
}

/// 検索場所の履歴の一覧のメニューの項目(`word_menu` と同じで、長いパスは縮める)
pub(crate) fn place_menu(words: &[String]) -> Vec<PopupItem> {
    menu_items(words, place_menu_label)
}

fn menu_items(words: &[String], label: fn(&str) -> String) -> Vec<PopupItem> {
    if words.is_empty() {
        return vec![PopupItem::new(tr(Id::MenuRecentNone).to_string(), false).enabled(false)];
    }
    words
        .iter()
        .map(|w| PopupItem::new(label(w), false))
        .collect()
}

/// ↑ ↓ で欄に入れる語の、履歴の中の番号(新しい順)。欄の今の文字 `current` が履歴の i 番目とまったく同じなら、
/// ↓ で i+1 番目、↑ で i-1 番目(端では None)。どれとも同じでなければ、↓ で 0 番目、↑ では None。
/// 一覧(`FieldHistory::List`)は選ぶ語ではないので None
pub(crate) fn step_word(words: &[String], current: &str, step: FieldHistory) -> Option<usize> {
    match (words.iter().position(|w| w == current), step) {
        (Some(i), FieldHistory::Down) => (i + 1 < words.len()).then_some(i + 1),
        (Some(i), FieldHistory::Up) => i.checked_sub(1),
        (None, FieldHistory::Down) => (!words.is_empty()).then_some(0),
        _ => None,
    }
}

/// 置換後の履歴に入れる語。「クリップボードから貼り付ける」(`paste_clipboard`)のときは、
/// 置換に使うのがクリップボードの文字で、欄の文字ではないので、入れない
pub(crate) fn replace_word_to_remember(paste_clipboard: bool, with: &str) -> Option<&str> {
    (!paste_clipboard).then_some(with)
}

impl Win {
    /// 検索の履歴に語を入れる(上検索・下検索・F3・置換・すべて置換・該当行マーク・インクリメンタルサーチ)。
    /// 空の語と長すぎる語は入れない。変わったら、履歴ファイルを書く必要がある印を立てる
    pub(crate) fn remember_find_word(&mut self, word: &str) {
        let mut h = self.history.borrow_mut();
        if push_word(&mut h.mine.find, word) {
            h.dirty = true;
        }
    }

    /// 置換後の履歴に語を入れる(置換・すべて置換)。空の語と長すぎる語は入れない
    pub(crate) fn remember_replace_word(&mut self, word: &str) {
        let mut h = self.history.borrow_mut();
        if push_word(&mut h.mine.replace, word) {
            h.dirty = true;
        }
    }

    /// 「今の検索」の語を、検索の履歴に入れる
    pub(crate) fn remember_search_query(&mut self) {
        let query = self.search.query.clone();
        self.remember_find_word(&query);
    }

    /// 入力欄 `id` の履歴(新しい順。このウィンドウの記録を前に、読んだ履歴を後ろに合わせたもの)。
    /// 履歴を持たない欄は空
    fn word_list(&self, id: ControlId) -> Vec<String> {
        let merged = self.merged_history();
        if id == ID_QUERY || id == R_FIND || id == G_QUERY || id == ID_TOOLBAR_SEARCH {
            merged.find
        } else if id == R_WITH || id == G_REPLACE_WITH {
            merged.replace
        } else if id == G_DIRS {
            merged.grep.folders
        } else if id == G_FILES {
            merged.grep.files
        } else if id == G_EXCLUDE_FILES {
            merged.grep.exclude_files
        } else if id == G_EXCLUDE_DIRS {
            merged.grep.exclude_folders
        } else {
            Vec::new()
        }
    }

    /// 入力欄 `id` の今の文字列(ツールバーの検索ボックスを含む)
    fn field_text(&self, id: ControlId) -> Option<String> {
        if id == ID_TOOLBAR_SEARCH {
            return Some(self.search_box.field.text());
        }
        self.panel.as_ref().and_then(|p| p.text(id))
    }

    /// 入力欄 `id` に語を入れて全体を選ぶ。`focus` なら、欄にフォーカスを置く
    fn put_word(&mut self, id: ControlId, word: &str, focus: bool) {
        if id == ID_TOOLBAR_SEARCH {
            self.put_search_box_word(word, focus);
            return;
        }
        if let Some(p) = &mut self.panel {
            p.set_text(id, word, true);
            if focus {
                p.focus_control(id, true);
            }
        }
        if focus {
            self.set_panel_focus(true);
        }
        self.reset_blink();
        self.sync_ime_allowed();
        self.update_ime_area();
        if let Some(r) = self.panel_rect() {
            self.paint(&[r]);
        }
    }

    /// 履歴を持つ入力欄のキー(↑ ↓ Alt+↓)。↑ ↓ は履歴の語を欄に入れ、Alt+↓ は一覧を出す
    pub(crate) fn field_history_event(&mut self, id: ControlId, step: FieldHistory) {
        if step == FieldHistory::List {
            self.notices.push(Notice::WordHistory(id));
            return;
        }
        let Some(current) = self.field_text(id) else {
            return;
        };
        let words = self.word_list(id);
        if let Some(word) = step_word(&words, &current, step).and_then(|i| words.get(i)) {
            self.put_word(id, word, false);
        }
    }

    /// 入力欄 `id` の履歴一覧を欄の左下にメニュー表示する。選んだ語を欄に入れ、フォーカスを移す
    /// (イベント処理を抜けてから呼ぶ)
    pub(crate) fn show_word_history(&mut self, id: ControlId) {
        let rect = if id == ID_TOOLBAR_SEARCH {
            self.toolbar.field_rect()
        } else {
            self.panel.as_ref().and_then(|p| p.field_rect(id))
        };
        let Some(rect) = rect else {
            return;
        };
        let words = self.word_list(id);
        // 検索場所の一覧だけ、長いパスを縮める(同じ先頭のフォルダーが見分けられるように)
        let items = if id == G_DIRS {
            place_menu(&words)
        } else {
            word_menu(&words)
        };
        let picked = self
            .popup_menu
            .show(self.owner(), &items, rect.x, rect.bottom());
        match picked {
            Ok(Some(i)) => {
                if let Some(word) = words.get(i) {
                    self.put_word(id, word, true);
                }
            }
            Ok(None) => {}
            Err(e) => self
                .notices
                .push(Notice::Error(strings::menu_failed(&e.to_string()))),
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/word_history/tests.rs"]
mod tests;
