//! IME 再変換。キャレット周辺の文字列を編集・移動のたびに platform の共有領域へコピーしておき、
//! 編集(E) ▸ 変換 の「再変換」および IME 変換キーによる再変換要求(ウィンドウ通知)に対してその文字列を返す。
//!
//! 再変換対象は、選択範囲があればその範囲。未選択ならキャレット位置を渡し、IME 側で単語境界を決定する。
//! IME が決定した範囲を選択状態にする(確定文字列がその範囲を置換する)。

use reppuu_platform::ReconvertText;

use crate::app::Win;

/// キャレット前後から IME へ渡す最大バイト数
const WINDOW_BYTES: usize = 1000;

impl Win {
    /// 再変換用文字列を現在の選択に合わせて platform へ設定する(変化時のみ)。
    /// 複数行選択・表ペイン・編集不可・変換中・マルチカーソル時は設定しない
    /// (IME 変換キーからの再変換要求には対象なしとして応答する)
    pub(crate) fn sync_reconvert_text(&mut self) {
        let sel = self.editor.selection();
        let usable = !self.table_active()
            && self.editor.editable()
            && self.preedit.is_none()
            && self.editor.cursor_count() == 1;
        let key = usable.then_some((sel.anchor, sel.caret, self.generation));
        if key == self.reconvert_key {
            return;
        }
        self.reconvert_key = key;
        let text = key.and_then(|_| self.reconvert_around_caret());
        self.menu_host.set_reconvert_text(text);
    }

    /// キャレット行から選択前後の文字列を抽出する
    fn reconvert_around_caret(&mut self) -> Option<ReconvertText> {
        let buf = &self.editor.doc.buffer;
        let sel = self.editor.selection();
        let (s, e) = (sel.start(), sel.end());
        let line = buf.line_of(s);
        if buf.line_of(e) != line {
            return None;
        }
        let (ls, le) = (buf.line_start(line), buf.line_end(line));
        let from = buf.align_down(s.saturating_sub(WINDOW_BYTES).max(ls));
        let to = buf.align_up((e + WINDOW_BYTES).min(le)).max(e);
        let text = buf.slice(from..to);
        let start = buf.slice(from..s).encode_utf16().count();
        let len = buf.slice(s..e).encode_utf16().count();
        self.reconvert_base = from;
        self.reconvert_text.clone_from(&text);
        Some(ReconvertText { text, start, len })
    }

    /// 編集(E) ▸ 変換 の「再変換」
    pub(crate) fn start_reconvert(&mut self) {
        // 渡す文字列を現在の選択に合わせてから IME に開始させる
        self.reconvert_key = None;
        self.sync_reconvert_text();
        if let Some((start, len)) = self.menu_host.start_reconvert(self.owner()) {
            self.select_reconvert_target(start, len);
        }
    }

    /// IME 変換キーによる再変換で、IME が決定した範囲が届いていれば選択状態にする
    pub(crate) fn poll_reconvert_target(&mut self) {
        if let Some((start, len)) = self.menu_host.take_reconvert_target() {
            self.select_reconvert_target(start, len);
        }
    }

    /// IME が決定した範囲(渡した文字列内の UTF-16 オフセットと長さ)を本文の選択範囲にする
    fn select_reconvert_target(&mut self, start: usize, len: usize) {
        if len == 0 {
            return;
        }
        let mut units = 0usize;
        let (mut a, mut b) = (None, None);
        for (i, ch) in self.reconvert_text.char_indices() {
            if a.is_none() && units >= start {
                a = Some(i);
            }
            if units >= start + len {
                b = Some(i);
                break;
            }
            units += ch.len_utf16();
        }
        let a = a.unwrap_or(self.reconvert_text.len());
        let b = b.unwrap_or(self.reconvert_text.len());
        if a < b {
            let base = self.reconvert_base;
            self.editor.select_range(base + a, base + b);
            self.reset_blink();
            self.paint_all();
        }
    }
}
