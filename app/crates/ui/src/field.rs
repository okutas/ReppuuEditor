//! 入力欄(1 行)。内部実装は `core` の `Editor` を流用する。
//!
//! 改行・Tab・上書きモードは受け付けない。貼り付けは最初の改行の手前まで。
//! 往復変換しない SJIS コードを表す文字は、本文と違って本来の文字に読み替えずに描画する(入力欄には入らない想定)。
//!
//! 改行・タブを持てる複数行モード(`set_multiline`。表セルの入力欄)では、改行は入力改行コードで挿入し、
//! 貼り付けでも改行・タブを残す。描画時は 1 行のまま、改行とタブを 1 桁の記号で表示する(キャレットは記号を 1 文字として移動する)。

use std::ops::Range;

use reppuu_core::{
    Command, Document, Editor, EolKind, EolMode, ExecCtx, MoveKind, Outcome, eol_len_at_with,
    first_line_with, is_eol_char_with, kind_at_with, to_clipboard_eol_with,
};
use reppuu_platform::GlyphKind;
use reppuu_view::{Preedit, eol_glyph};

use crate::input::{Env, Key, Mods, NamedKey};
use crate::panel::norm;
use crate::theme::Dims;

/// 入力欄にキーを渡した結果(`TextField::key`)
#[derive(Debug, Default)]
pub struct FieldKey {
    /// 欄が受けた(受けなかったキーは、ほかのコマンドのキーとして扱う)
    pub handled: bool,
    /// 欄の中のキャレット・選択・文字の変わり方
    pub outcome: Outcome,
    /// クリップボードへ入れる文字列(コピー・切り取り)
    pub copy: Option<String>,
    /// `copy` をクリップボードに入れられたら、選択を消す(切り取り。`delete_selection` を呼ぶ)
    pub cut: bool,
    /// 貼り付けの文字列が要る(クリップボードから読んで `paste` で渡す)
    pub paste: bool,
}

impl FieldKey {
    /// 受けたが、何も変わらない
    fn handled() -> Self {
        Self {
            handled: true,
            ..Self::default()
        }
    }
}

/// 入力欄
pub struct TextField {
    editor: Editor,
    ime: bool,
    digits_only: bool,
    /// 欄の幅(半角の桁数)
    cols: u32,
    /// 横にずらしている量(物理ピクセル)
    scroll_x: i32,
    preedit: Option<Preedit>,
    /// 履歴付き入力欄か(↑ ↓ と Alt+↓ を履歴操作として通知する)
    history: bool,
    /// 値の中に改行・タブを持てる欄か
    multiline: bool,
    /// 改行を入れるときの改行コード(`multiline` の欄)
    eol: EolKind,
    /// 改行として見る範囲(今の文書の指定。`Unicode` なら NEL・LS・PS も改行)
    eol_mode: EolMode,
}

/// 描くための、変換中の文字列を差し込んだ見た目
pub(crate) struct FieldView {
    /// 描く文字。タブは 1 桁の空白にしてある(バイト位置は中身と同じ)
    pub display: String,
    /// 改行・タブの記号にする書記素の `display` の中のバイト位置(`multiline` の欄だけ)
    pub symbols: Vec<(usize, GlyphKind)>,
    /// キャレットのバイト位置(`display` の中)
    pub caret: usize,
    /// 変換中の文字列のバイト範囲(下線)
    pub underline: Option<(usize, usize)>,
    /// 選択のバイト範囲
    pub selection: Option<(usize, usize)>,
}

/// 改行(CRLF・LF・CR、`mode` が `Unicode` なら NEL・LS・PS も)とタブの、バイト位置と記号の種類
fn symbols_of(display: &str, mode: EolMode) -> Vec<(usize, GlyphKind)> {
    let b = display.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\t' {
            out.push((i, GlyphKind::Tab));
        } else if let Some(kind) = kind_at_with(&b[i..], mode) {
            out.push((i, eol_glyph(kind)));
            // 改行の長さ(CRLF は 2、NEL は 2、LS・PS は 3)の分を進める
            i += eol_len_at_with(b, i, mode);
            continue;
        }
        i += 1;
    }
    out
}

fn floor_boundary(s: &str, mut at: usize) -> usize {
    at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl TextField {
    /// `cols` は欄の幅(半角の桁数)。`ime` は IME を使うか、`digits_only` は半角の数字だけを受け付けるか
    /// (数字だけの欄は、入力・貼り付けとも数字以外を捨てる。IME は使わない)
    pub fn new(cols: u32, ime: bool, digits_only: bool) -> Self {
        Self {
            editor: Editor::new(Document::empty(None)),
            ime: ime && !digits_only,
            digits_only,
            cols,
            scroll_x: 0,
            preedit: None,
            history: false,
            multiline: false,
            eol: EolKind::Crlf,
            eol_mode: EolMode::Ascii,
        }
    }

    /// 改行コードとして判定する範囲を替える。内部の本文は同じ文字列・選択状態のまま再構築する
    /// (本文の指定は作成後に変更できないため、Undo 履歴はクリアされる)。同じ指定なら何もしない
    pub fn set_eol_mode(&mut self, mode: EolMode) {
        if mode == self.eol_mode {
            return;
        }
        self.eol_mode = mode;
        let mut text = self.text();
        let mut range = self.selection();
        // 改行を持てない欄は、新しい指定での最初の 1 行にする(切り詰めたら、選択も新しい長さに収める)
        if !self.multiline {
            let keep = first_line_with(&text, mode).len();
            text.truncate(keep);
            range = range.start.min(keep)..range.end.min(keep);
        }
        let mut doc = Document::empty_with(None, mode);
        doc.input_eol = self.eol;
        doc.buffer.insert(0, &text);
        self.editor = Editor::new(doc);
        self.preedit = None;
        self.set_selection(range);
    }

    /// 値の中に改行・タブを持てる欄にする
    pub fn set_multiline(&mut self, multiline: bool) {
        self.multiline = multiline;
    }

    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// 改行を入れるときの改行コード(`multiline` の欄)
    pub fn set_input_eol(&mut self, eol: EolKind) {
        self.eol = eol;
        self.editor.doc.input_eol = eol;
    }

    /// 履歴を持つ欄にする
    pub fn set_history(&mut self, history: bool) {
        self.history = history;
    }

    pub fn has_history(&self) -> bool {
        self.history
    }

    pub fn cols(&self) -> u32 {
        self.cols
    }

    /// IME を使う欄か(app が IME の有効・無効を切り替えるのに使う)
    pub fn uses_ime(&self) -> bool {
        self.ime
    }

    pub fn digits_only(&self) -> bool {
        self.digits_only
    }

    pub fn text(&self) -> String {
        self.editor.doc.buffer.to_string_all()
    }

    /// 選択のバイト範囲
    pub fn selection(&self) -> Range<usize> {
        let s = self.editor.selection();
        s.start()..s.end()
    }

    pub fn caret(&self) -> usize {
        self.editor.caret()
    }

    /// 内容を置き換える(Undo 履歴はクリアされる)。`select_all` なら全選択、それ以外は末尾にキャレットを置く
    pub fn set_text(&mut self, text: &str, select_all: bool) {
        let text = self.filter(self.first_line(text));
        let mut doc = Document::empty_with(None, self.eol_mode);
        doc.input_eol = self.eol;
        doc.buffer.insert(0, &text);
        self.editor = Editor::new(doc);
        self.preedit = None;
        self.scroll_x = 0;
        self.set_selection(if select_all {
            0..text.len()
        } else {
            text.len()..text.len()
        });
    }

    /// 選択を設定する(`range.start` が起点、`range.end` がキャレット)
    pub fn set_selection(&mut self, range: Range<usize>) {
        self.editor.set_caret(range.start, false);
        self.editor.set_caret(range.end, true);
    }

    pub fn select_all(&mut self) {
        let n = self.editor.doc.buffer.len_bytes();
        self.set_selection(0..n);
    }

    /// 変換中の文字列を設定する(`None` で消す)。IME を使わない欄では無視する
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        if self.ime {
            self.preedit = preedit.filter(|p| !p.text.is_empty());
        }
    }

    pub fn has_preedit(&self) -> bool {
        self.preedit.is_some()
    }

    pub(crate) fn clear_preedit(&mut self) {
        self.preedit = None;
    }

    /// 入れる文字列のうち、欄に入る部分(1 行の欄は最初の改行の手前まで。改行を持てる欄は全部)
    fn first_line<'a>(&self, s: &'a str) -> &'a str {
        if self.multiline {
            s
        } else {
            first_line_with(s, self.eol_mode)
        }
    }

    /// 入力できる文字だけにする(タブは残し、それ以外の制御文字を捨てる。数字だけの欄は数字以外も捨てる。
    /// 改行を持てる欄は、改行も残す)
    fn filter(&self, s: &str) -> String {
        s.chars()
            .filter(|c| {
                if self.digits_only {
                    c.is_ascii_digit()
                } else if is_eol_char_with(*c, self.eol_mode) {
                    // 改行の文字は、改行を持てる欄だけが残す
                    self.multiline
                } else {
                    !c.is_control() || matches!(*c, '\t')
                }
            })
            .collect()
    }

    /// キーで打った文字を入れる
    pub fn type_text(&mut self, text: &str) -> Outcome {
        let t = self.filter(text);
        self.editor.type_text(&t)
    }

    /// IME で確定した文字列を入れる(1回の入力)
    pub fn commit_text(&mut self, text: &str) -> Outcome {
        self.preedit = None;
        let t = self.filter(text);
        self.editor.commit_text(&t)
    }

    /// 貼り付ける(1 行の欄は最初の改行の手前まで。改行を持てる欄は、改行・タブも残して全部)
    pub fn paste(&mut self, text: &str) -> Outcome {
        let t = self.filter(self.first_line(text));
        self.editor.paste(&t)
    }

    /// コピーする文字列(選択が無ければ None)
    pub fn copy_text(&self) -> Option<String> {
        let t = self.editor.selected_text();
        (!t.is_empty()).then(|| to_clipboard_eol_with(&t, self.eol_mode))
    }

    /// 選択を消す(切り取りで、選択の文字列をクリップボードへ入れられたあとに呼ぶ)
    pub fn delete_selection(&mut self) -> Outcome {
        self.editor.delete_selection(false)
    }

    /// キャレットの移動・削除・元に戻すなどのコマンドを実行する。
    /// 改行・Tab・上書きモードと、上下の移動は受け付けない
    pub fn exec(&mut self, cmd: Command, env: &Env) -> Outcome {
        match cmd {
            // 改行を持てる欄は、改行を入力改行コードで入れる
            Command::Newline if !self.multiline => Outcome::default(),
            Command::Tab
            | Command::ToggleOverwrite
            | Command::Move {
                kind: MoveKind::Up | MoveKind::Down | MoveKind::PageUp | MoveKind::PageDown,
                ..
            } => Outcome::default(),
            _ => {
                let ctx = ExecCtx {
                    columns: env.columns,
                    page_rows: 1,
                    // パネルの入力欄は折り返さない
                    wrap: reppuu_core::WrapSpec::OFF,
                };
                self.editor.execute(cmd, &ctx)
            }
        }
    }

    /// 編集キー(← → Home End Backspace Delete、Ctrl との組み合わせ、Ctrl+A・Z・Y・C・X・V)を処理する。
    /// パネルの入力欄とツールバーの検索ボックスで共通のルールを使う。1 行なので ↑ ↓ は消費するだけで何もしない。
    /// 未処理のキー(`handled` が false)は、呼び出し側で他のコマンドキーとして扱う
    pub fn key(&mut self, key: Key, mods: Mods, env: &Env) -> FieldKey {
        let (ctrl, shift) = (mods.ctrl, mods.shift);
        let mv = |kind| Command::Move {
            kind,
            extend: shift,
        };
        let cmd = match key {
            Key::Named(NamedKey::ArrowLeft) => mv(if ctrl {
                MoveKind::WordLeft
            } else {
                MoveKind::Left
            }),
            Key::Named(NamedKey::ArrowRight) => mv(if ctrl {
                MoveKind::WordRight
            } else {
                MoveKind::Right
            }),
            Key::Named(NamedKey::Home) => mv(if ctrl {
                MoveKind::DocStart
            } else {
                MoveKind::LineStart
            }),
            Key::Named(NamedKey::End) => mv(if ctrl {
                MoveKind::DocEnd
            } else {
                MoveKind::LineEnd
            }),
            Key::Named(NamedKey::Backspace) => {
                if ctrl {
                    Command::DeleteWordLeft
                } else {
                    Command::Backspace
                }
            }
            Key::Named(NamedKey::Delete) => {
                if ctrl {
                    Command::DeleteWordRight
                } else {
                    Command::Delete
                }
            }
            // 1行なので、上下は何もしない
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => return FieldKey::handled(),
            Key::Char(c) if ctrl && !mods.alt => match norm(c) {
                'a' => Command::SelectAll,
                'z' if shift => Command::Redo,
                'z' => Command::Undo,
                'y' => Command::Redo,
                'c' => {
                    return FieldKey {
                        copy: self.copy_text(),
                        ..FieldKey::handled()
                    };
                }
                'x' => {
                    // 選択はここでは消さない(クリップボードへ入れられたあとに、呼び出し側が消す)
                    let copy = self.copy_text();
                    return FieldKey {
                        cut: copy.is_some(),
                        copy,
                        ..FieldKey::handled()
                    };
                }
                'v' => {
                    return FieldKey {
                        paste: true,
                        ..FieldKey::handled()
                    };
                }
                _ => return FieldKey::default(),
            },
            _ => return FieldKey::default(),
        };
        FieldKey {
            outcome: self.exec(cmd, env),
            ..FieldKey::handled()
        }
    }

    /// キャレットを `pos` に置く(`extend` なら選択を広げる)
    pub(crate) fn set_caret(&mut self, pos: usize, extend: bool) {
        self.editor.set_caret(pos, extend);
    }

    /// 欄の中の x(物理ピクセル。欄の内側の左端が 0、横にずらした分を含まない)に近い文字の境目
    pub(crate) fn pos_at_x(&self, env: &Env, x_in_text: i32) -> usize {
        let cw = f64::from(Dims::new(env).cw);
        if self.multiline {
            // 改行を持てる欄は 1 行に描くので、描く文字の桁から求める(いちばん近い書記素の境目)
            let v = self.view();
            let col = (f64::from(x_in_text) / cw).round().max(0.0) as u32;
            return env.columns.byte_at_col(&v.display, col);
        }
        self.editor
            .pos_at_x(env.columns, 0, f64::from(x_in_text) / cw)
    }

    /// 欄の文字の桁数(描く文字。変換中の文字を含む)
    pub fn text_cols(&self, env: &Env) -> u32 {
        env.columns.total_cols(&self.view().display)
    }

    /// キャレットの x(物理ピクセル)。欄の内側の左端が 0。横にずらした分(`inner_w` は内側の幅)を引いてある
    pub fn caret_x(&self, env: &Env, inner_w: i32) -> i32 {
        let v = self.view();
        let cw = Dims::new(env).cw;
        let caret_col =
            i32::try_from(env.columns.col_at_byte(&v.display, v.caret)).unwrap_or(i32::MAX);
        caret_col * cw - self.scroll_for(env, inner_w)
    }

    /// 欄の中の x(内側の左端が 0)にある文字の境目へ、キャレットを置く(`extend` なら選択を広げる)
    pub fn click_at(&mut self, env: &Env, x: i32, inner_w: i32, extend: bool) {
        let pos = self.pos_at_x(env, x + self.scroll_for(env, inner_w));
        self.editor.set_caret(pos, extend);
    }

    pub(crate) fn view(&self) -> FieldView {
        let mut v = self.view_raw();
        if self.multiline {
            v.symbols = symbols_of(&v.display, self.eol_mode);
            // タブは 1 桁の空白にして描く(バイト位置は変わらない)
            v.display = v.display.replace('\t', " ");
        }
        v
    }

    fn view_raw(&self) -> FieldView {
        let text = self.text();
        let sel = self.editor.selection();
        if let Some(pre) = self.preedit.as_ref().filter(|p| !p.text.is_empty()) {
            let (a, b) = (sel.start().min(text.len()), sel.end().min(text.len()));
            let mut display = String::with_capacity(text.len() + pre.text.len());
            display.push_str(&text[..a]);
            display.push_str(&pre.text);
            display.push_str(&text[b..]);
            let cur = pre
                .cursor
                .map_or(pre.text.len(), |c| floor_boundary(&pre.text, c.0));
            return FieldView {
                display,
                symbols: Vec::new(),
                caret: a + cur,
                underline: Some((a, a + pre.text.len())),
                selection: None,
            };
        }
        FieldView {
            caret: sel.caret.min(text.len()),
            symbols: Vec::new(),
            display: text,
            underline: None,
            selection: (!sel.is_empty()).then(|| (sel.start(), sel.end())),
        }
    }

    /// 欄の内側の幅 `inner_w`(物理ピクセル)に対して、キャレットが見えるように横にずらした量
    pub(crate) fn scroll_for(&self, env: &Env, inner_w: i32) -> i32 {
        let d = Dims::new(env);
        let v = self.view();
        let caret_col =
            i32::try_from(env.columns.col_at_byte(&v.display, v.caret)).unwrap_or(i32::MAX);
        let total_cols = i32::try_from(env.columns.total_cols(&v.display)).unwrap_or(i32::MAX);
        let cx = caret_col * d.cw;
        let total = total_cols * d.cw;
        let mut s = self.scroll_x;
        if cx < s {
            s = cx;
        } else if cx + d.caret_w > s + inner_w {
            s = cx + d.caret_w - inner_w;
        }
        let s = s.clamp(0, (total + d.caret_w - inner_w).max(0));
        if s == 0 {
            return 0;
        }
        // 見えている最初の文字を欄の左端にそろえる(書記素の左端へ送る)。キャレットの位置は書記素の境目なので、
        // 上げても `cx` を超えず、キャレットは見えたまま。そろえないと、半端に隠れる文字の分だけ左端が空く
        env.columns
            .layout(&v.display, u32::MAX)
            .iter()
            .map(|c| i32::try_from(c.col).unwrap_or(i32::MAX) * d.cw)
            .find(|&left| left >= s)
            .unwrap_or(total)
    }

    /// `scroll_for` の結果を覚える
    pub fn sync_scroll(&mut self, env: &Env, inner_w: i32) {
        self.scroll_x = self.scroll_for(env, inner_w);
    }
}
