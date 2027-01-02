//! 移動履歴(前へ・次へ・現在位置を登録)と、検索開始位置へ戻る。
//! 位置の保持と編集に合わせた追従は `core`(`JumpHistory`・`TrackedPositions`)が担う。
//! 本モジュールはジャンプ前の位置を記録する入口と、キー・メニュー・ツールバーから呼ばれる操作を提供する。
//! 本文を書き換えないため、ビューモードや読み込み中・すべて置換中にも使用できる。

use reppuu_core::{Command, MoveKind};
use reppuu_view::strings;

use crate::app::Win;

/// 次(前)の行を探した結果(ブックマーク・差分の「次へ・前へ」)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineStep {
    /// 行 `line` より後(前)に見つかった
    Found(usize),
    /// 見つからず、先頭(末尾)へ回って見つかった
    Wrapped(usize),
    /// 見つからない(折り返し検索なし、または対象マークなし)
    NotFound,
}

/// 次(前)の行の検索結果: `found` は現在行より後(前)で見つかった行、`edge` は折り返し先の端の行。
/// `wrap` が真なら見つからないときに端へ回り込む
pub(crate) fn line_step(found: Option<usize>, edge: Option<usize>, wrap: bool) -> LineStep {
    match (found, edge) {
        (Some(t), _) => LineStep::Found(t),
        (None, Some(t)) if wrap => LineStep::Wrapped(t),
        _ => LineStep::NotFound,
    }
}

/// 移動履歴に記録するコマンドか(すべて選択、ファイルの先頭・末尾への移動。Shift 付きも)。
/// 矢印・PageUp/Down などのキャレットの移動は記録しない
pub(crate) fn records_jump(cmd: Command) -> bool {
    matches!(
        cmd,
        Command::SelectAll
            | Command::Move {
                kind: MoveKind::DocStart | MoveKind::DocEnd,
                ..
            }
    )
}

impl Win {
    /// ジャンプ前の現在キャレット位置を移動履歴に記録する。
    /// 位置は編集のたびに更新されるため、本文を書き換える前に呼ぶこと
    pub(crate) fn record_jump_origin(&mut self) {
        let pos = self.editor.caret();
        self.editor.record_jump(pos);
    }

    /// 移動履歴をたどって移動する(`forward` が真なら次へ、偽なら前へ)。選択を解除し、見える位置までスクロールする。
    /// 行けなければ警告音だけ
    pub(crate) fn jump_history_move(&mut self, forward: bool) {
        if !self.editor.move_in_jump_history(forward) {
            self.message_box.beep();
            return;
        }
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 行 `line` の行頭へ移動する(選択は解除する)。回り込んだ場合(`wrapped`)は向き(`forward`)に応じた通知を出す。
    /// 移動前の位置を移動履歴に記録し、見える位置までスクロールする
    pub(crate) fn move_to_line_head(&mut self, line: usize, wrapped: bool, forward: bool) {
        if wrapped {
            self.status_notice = Some(strings::wrapped(forward).to_string());
        }
        let pos = self.editor.doc.buffer.line_start(line);
        self.record_jump_origin();
        self.editor.set_caret(pos, false);
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }

    /// 現在位置を移動履歴に登録する
    pub(crate) fn jump_history_add(&mut self) {
        self.record_jump_origin();
    }

    /// 検索・置換パネルを開いたため、次回の操作時に検索開始位置を記録し直すよう印を付ける
    pub(crate) fn reset_search_start(&mut self) {
        self.search_start_pending = true;
    }

    /// 検索・置換のパネルのボタン(上検索・下検索・置換・すべて置換・該当行マーク)を押した。
    /// パネルを開いてから最初の操作なら、押下前のキャレット位置を検索開始位置として記録する
    pub(crate) fn note_search_start(&mut self) {
        if self.search_start_pending {
            self.search_start_pending = false;
            let pos = self.editor.caret();
            self.editor.set_search_start(Some(pos));
        }
    }

    /// 検索開始位置へ戻る: 移動履歴に記録してから移る。覚えた位置が無ければ警告音だけ
    pub(crate) fn search_start_return(&mut self) {
        let Some(pos) = self.editor.search_start() else {
            self.message_box.beep();
            return;
        };
        self.record_jump_origin();
        self.editor.jump_to(pos);
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/jump_history_ui/tests.rs"]
mod tests;
