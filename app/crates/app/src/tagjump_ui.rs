//! タグジャンプ・タグジャンプバック。
//!
//! タグジャンプは、キャレット行を `reppuu_search::grep::parse_tag_line` で解析し、ジャンプ先(ファイル・行・桁・文字コード)を
//! ハブのオープン経路(`HubRequest::TagJump`)へ要求する。開いていればそのウィンドウを前面に出してキャレットを移し、
//! 開いていなければ現在のウィンドウが空ならそこに、そうでなければ新しいウィンドウに開く。
//! ジャンプ元位置(ウィンドウと行・桁)はハブのスタック(`TagStack`)に積み、タグジャンプバックで戻る。
//! 結果ウィンドウは追記時に `■`・`◎` 行を記録する(`ResultMarks`)ので、100 万行の結果でも
//! タグジャンプで上へ遡る走査は二分探索で済む。

use std::collections::VecDeque;
use std::path::Path;

use reppuu_config::{Id, tr};
use reppuu_core::OpenMode;
use reppuu_search::grep::{
    BufferContext, TAG_LINE_MAX_CHARS, TagMarks, TagTarget, parse_tag_line_with,
};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::app::{HubRequest, Win, WinKey};
use crate::recent::RestoreTarget;
use crate::save::OpenRequest;
use crate::tagfile::{TagJumpSource, falls_back_to_direct};
use crate::tagfile_ui::DirectFlavor;

/// タグジャンプの元を積んでおく数の上限(超えたら古いものから捨てる)
pub(crate) const TAG_STACK_MAX: usize = 100;

/// タグジャンプの元の位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TagOrigin {
    pub key: WinKey,
    /// 行(0 から)
    pub line: usize,
    /// 桁: 行の先頭からの文字の数(0 から)
    pub col: u32,
}

/// タグジャンプ元スタック(ハブが保持。新しいものが末尾)
#[derive(Debug, Default)]
pub(crate) struct TagStack {
    items: VecDeque<TagOrigin>,
}

impl TagStack {
    /// 積む。`TAG_STACK_MAX` を超えたら、いちばん古いものを捨てる
    pub(crate) fn push(&mut self, origin: TagOrigin) {
        self.items.push_back(origin);
        while self.items.len() > TAG_STACK_MAX {
            self.items.pop_front();
        }
    }

    /// 一番新しい元を取り出す。`alive` が偽のウィンドウ(閉じた)の記録は、捨てて次を取り出す。無ければ None
    pub(crate) fn pop_alive(&mut self, alive: impl Fn(WinKey) -> bool) -> Option<TagOrigin> {
        while let Some(origin) = self.items.pop_back() {
            if alive(origin.key) {
                return Some(origin);
            }
        }
        None
    }

    /// そのウィンドウの記録を消す(ウィンドウを閉じたとき)
    pub(crate) fn forget(&mut self, key: WinKey) {
        self.items.retain(|o| o.key != key);
    }
}

/// 結果のウィンドウが覚えた `■`・`◎` の行と、覚えたときの本文の世代(本文が書き換わったら使わない)
pub(crate) struct ResultMarks {
    pub marks: TagMarks,
    pub generation: u64,
}

/// タグジャンプの開く先から、開く依頼と「行・桁があるか」を作る。
/// 行・桁は 1 から数えた値(0 は 1 とみなす)。桁だけ無ければ行頭。
/// 行も無ければファイル先頭(開いているファイルへ移る場合はハブが戻し先を外して現在キャレットを維持する)
pub(crate) fn open_request_for(target: &TagTarget) -> (OpenRequest, bool) {
    let has_line = target.line.is_some();
    let caret = RestoreTarget {
        line: target.line.map_or(0, |n| n.saturating_sub(1)),
        col: u32::try_from(target.col.unwrap_or(1).saturating_sub(1)).unwrap_or(u32::MAX),
        top_line: None,
    };
    let request = OpenRequest {
        path: target.path.clone(),
        mode: target.charset.map_or(OpenMode::Auto, OpenMode::Code),
        // 行に書かれた文字コードは利用者が明示した指定ではない(開いているファイルなら、違っても通知しない)
        explicit: false,
        view: None,
        caret: Some(caret),
        scroll: None,
        type_ext: None,
    };
    (request, has_line)
}

impl Win {
    /// Grep の結果のウィンドウか(結果の文書を別のファイルや新しい文書にするまで続く)
    pub(crate) fn is_result_window(&self) -> bool {
        self.result_title.is_some()
    }

    /// 覚えた `■`・`◎` の行(本文が書き換わっていなければ)
    fn usable_marks(&self) -> Option<&TagMarks> {
        self.result_marks
            .as_ref()
            .filter(|m| m.generation == self.generation)
            .map(|m| &m.marks)
    }

    /// 本文の位置 `pos` のある行を読んだ、タグジャンプの開き先(読めない・ファイルが無ければ None)
    pub(crate) fn tag_target_at(&self, pos: usize) -> Option<TagTarget> {
        let buf = &self.editor.doc.buffer;
        let line = buf.line_of(pos);
        let text = buf.line_text(line, TAG_LINE_MAX_CHARS * 4);
        let doc_dir = self.doc_folder();
        let mut ctx = BufferContext::new(buf, line, self.usable_marks());
        parse_tag_line_with(
            &text,
            doc_dir.as_deref(),
            &mut ctx,
            &|p: &Path| p.is_file(),
            buf.eol_mode(),
        )
    }

    /// タグジャンプ(F12・Ctrl+T): キャレットのある行を読んで、そのファイルのその位置を開く。
    /// 読めない・ファイルが無いときは、ステータスバーに通知して警告音を鳴らす(新しい文書は作らない)
    pub(crate) fn tag_jump(&mut self) {
        self.tag_jump_with(false, TagJumpSource::Command);
    }

    /// 結果のウィンドウの Enter・ダブルクリックのタグジャンプ(読めない行は、ダイレクトタグジャンプに移らず失敗にする)
    pub(crate) fn tag_jump_from_result(&mut self) {
        self.tag_jump_with(false, TagJumpSource::ResultClick);
    }

    /// 閉じてタグジャンプ: タグジャンプと同様にジャンプ先を解釈し(解釈できなければダイレクトタグジャンプへ移り、
    /// それもできなければ同じ失敗通知を出して閉じない)、先を開いたあとでこのウィンドウを閉じる(先がこのウィンドウなら閉じない)
    pub(crate) fn tag_jump_and_close(&mut self) {
        self.tag_jump_with(true, TagJumpSource::Command);
    }

    /// タグジャンプ。`close_origin` ならジャンプ先を開いた後にこのウィンドウを閉じるようハブに要求する。
    /// 行を解釈できないとき、条件を満たせば(`falls_back_to_direct`)ダイレクトタグジャンプへ移行する
    fn tag_jump_with(&mut self, close_origin: bool, source: TagJumpSource) {
        // 再度タグジャンプを実行したら前の検索処理は停止する
        self.stop_tag_job();
        // 結果のウィンドウの Enter は、コマンドを通らずにここへ来る
        self.collapse_to_primary_cursor();
        let Some(target) = self.tag_target_at(self.editor.caret()) else {
            if falls_back_to_direct(source, self.doc_path().is_some(), self.macro_running()) {
                self.start_direct_tag_jump(DirectFlavor {
                    close_origin,
                    from_tag_jump: true,
                });
            } else {
                self.tag_jump_failed(false);
            }
            return;
        };
        self.request_tag_open(&target, close_origin);
    }

    /// ジャンプ先 `target` のオープンをハブに要求する。元位置をこのウィンドウの移動履歴(Alt+P で戻れる)と、
    /// ハブのスタック(タグジャンプバック用)に残す
    pub(crate) fn request_tag_open(&mut self, target: &TagTarget, close_origin: bool) {
        let (from_line, from_col) = self.caret_char_pos();
        self.record_jump_origin();
        let (request, has_line) = open_request_for(target);
        self.requests.push(HubRequest::TagJump {
            request,
            has_line,
            from: (from_line, from_col),
            close_origin,
        });
    }

    /// タグジャンプ・タグジャンプバックができなかった: ステータスバーに通知して警告音を鳴らす
    pub(crate) fn tag_jump_failed(&mut self, back: bool) {
        let id = if back {
            Id::TagJumpBackFailed
        } else {
            Id::TagJumpFailed
        };
        self.status_notice = Some(tr(id).to_string());
        self.message_box.beep();
        self.repaint_status();
    }

    /// タグジャンプバックで、元の位置(行・桁は 0 から)へ戻る。移る前の位置は移動履歴に記録する。
    /// 読み込み中なら、目的の行を読み終えたときに移る
    pub(crate) fn tag_back_to(&mut self, line: usize, col: u32) {
        self.move_caret_for_open(RestoreTarget {
            line,
            col,
            top_line: None,
        });
    }

    /// Enter を、結果のウィンドウではタグジャンプにするか。設定がオンで、結果のウィンドウで、修飾キーなしの Enter のとき
    pub(crate) fn enter_is_tag_jump(&self, key: &Key) -> bool {
        is_tag_enter(
            self.is_result_window() && self.prefs.grep_tagjump_enter,
            key,
            self.modifiers,
        )
    }

    /// 本文のダブルクリックを、タグジャンプにするか(結果のウィンドウで、設定がオンのとき)
    pub(crate) fn double_click_is_tag_jump(&self) -> bool {
        self.is_result_window() && self.prefs.grep_tagjump_dblclick
    }
}

/// タグジャンプの Enter が有効(`enabled`。結果のウィンドウで設定がオン)で、修飾キーなしの Enter か
fn is_tag_enter(enabled: bool, key: &Key, mods: ModifiersState) -> bool {
    enabled && matches!(key, Key::Named(NamedKey::Enter)) && mods.is_empty()
}

#[cfg(test)]
#[path = "../../../test/app/unit/tagjump_ui/tests.rs"]
mod tests;
