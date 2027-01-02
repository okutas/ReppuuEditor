//! 単語補完: 候補を収集し(大きい文書はバックグラウンド処理)、本文上に候補ウィンドウを表示してキー・マウス操作で選択・確定する。
//!
//! ウィンドウの配置・描画・当たり判定は `reppuu_ui` の純粋なコンポーネントが担う。
//! ここは状態(候補・選択行・先頭行)、キー・マウスの振り分け、閉じる条件を管理する。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Instant;

use reppuu_core::{
    Candidates, Decoder, EolMode, Selection, TextBuffer, detect, is_eol_char_with, word_before,
};
use reppuu_ui::{
    COMPLETION_ROWS_MAX, CompletionGeom, CompletionHit, Env, completion_geom, completion_hit,
};
use reppuu_view::{caret_rect, strings};
use winit::event::{KeyEvent, MouseScrollDelta};
use winit::keyboard::{Key as WKey, NamedKey as WNamed};

use crate::app::Win;
use crate::bg::{BgJob, BgKind, BgResult};
use crate::tabbar_ui::panel_measure;

/// UI スレッドで候補を探す文書のサイズ上限(バイト)。これを超えるとバックグラウンドで検索する
pub(crate) const COMPLETE_UI_BYTES: usize = 4 * 1024 * 1024;
/// 単語ファイルのサイズ上限(バイト)
const WORD_FILE_MAX: u64 = 16 * 1024 * 1024;
/// ホイール 1 目盛りで送る行数
const WHEEL_STEP: usize = 3;

/// 表示中の候補ウィンドウの状態
pub(crate) struct CompletionState {
    pub words: Vec<String>,
    pub selected: usize,
    /// ウィンドウ先頭に表示している候補のインデックス
    pub top: usize,
    /// カーソル左側の単語先頭位置と、ウィンドウ表示時のキャレット位置
    pub start: usize,
    pub caret: usize,
    pub geom: CompletionGeom,
}

impl CompletionState {
    /// 選択中の候補が表示範囲に収まるよう先頭インデックスを調整する
    fn follow_selected(&mut self) {
        let rows = self.geom.rows;
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
    }

    /// 選ぶ候補を `delta` 動かす。`wrap` なら端で反対の端へ
    fn step(&mut self, delta: isize, wrap: bool) {
        let n = self.words.len() as isize;
        let next = self.selected as isize + delta;
        self.selected = if wrap {
            next.rem_euclid(n) as usize
        } else {
            next.clamp(0, n - 1) as usize
        };
        self.follow_selected();
    }
}

/// 設定に書いたファイルのフルパス(絶対パスはそのまま、相対パスは設定のフォルダー `dir` から)。
/// 指定が空・相対パスで設定のフォルダーが無いときは None。単語ファイルと背景画像のファイルが使う
pub(crate) fn config_relative_path(dir: Option<&Path>, setting: &str) -> Option<PathBuf> {
    if setting.is_empty() {
        return None;
    }
    let p = Path::new(setting);
    if p.is_absolute() {
        return Some(p.to_path_buf());
    }
    dir.map(|d| d.join(p))
}

/// 候補収集のリクエスト(バックグラウンドスレッドへも渡せる)
pub(crate) struct CollectSpec {
    pub prefix: String,
    pub ignore_case: bool,
    /// 編集中のファイルから探す場合の本文コピー
    pub buffer: Option<TextBuffer>,
    /// 強調キーワードの語
    pub keywords: Vec<String>,
    /// 単語ファイルのフルパス
    pub word_file: Option<PathBuf>,
    /// 単語ファイルの行区切りに使う改行モード(現在の文書の設定)
    pub eol_mode: EolMode,
}

/// 単語ファイルの行。改行は LF で切り、`mode` が `Unicode` なら NEL・LS・PS でも切る
/// (行の前後の CR・空白は、呼ぶ側が取り除く)
fn word_lines(text: &str, mode: EolMode) -> impl Iterator<Item = &str> {
    text.split(move |c: char| c == '\n' || (mode == EolMode::Unicode && is_eol_char_with(c, mode)))
}

/// 単語ファイルを、文字コードを自動判定して読む。読めない・大きすぎるときは None
fn read_word_file(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > WORD_FILE_MAX {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut decoder = Decoder::new(detect(&bytes).code);
    let mut out = String::new();
    decoder.decode(&bytes, true, &mut out);
    Some(out)
}

/// 候補を集める。`cancel` が立ったら None
pub(crate) fn collect_words(spec: &CollectSpec, cancel: &AtomicBool) -> Option<Vec<String>> {
    let mut c = Candidates::new(&spec.prefix, spec.ignore_case);
    if let Some(buf) = &spec.buffer
        && !c.add_buffer(buf, cancel)
    {
        return None;
    }
    c.add_words(spec.keywords.iter().map(String::as_str));
    if let Some(text) = spec.word_file.as_deref().and_then(read_word_file) {
        c.add_words(
            word_lines(&text, spec.eol_mode)
                .map(str::trim)
                .filter(|l| !l.is_empty()),
        );
    }
    Some(c.into_vec())
}

impl Win {
    /// 単語補完(Ctrl+Space・Ctrl+/)。カーソルの左の単語から候補を集める
    pub(crate) fn start_completion(&mut self) {
        self.close_completion();
        if self.table_active()
            || self.preedit.is_some()
            || !self.editor.editable()
            || self.editor.box_sel().is_some()
            || self.editor.cursor_count() > 1
        {
            return;
        }
        self.ensure_caret_visible();
        let caret = self.editor.caret();
        let Some((start, prefix)) = word_before(&self.editor.doc.buffer, caret) else {
            return;
        };
        let view = self.tview();
        let spec = CollectSpec {
            prefix,
            ignore_case: view.complete_ignore_case,
            buffer: view
                .complete_from_file
                .then(|| self.editor.doc.buffer.clone()),
            keywords: if view.complete_keywords {
                self.type_keyword_words()
            } else {
                Vec::new()
            },
            word_file: self.word_file_path(&view.word_file),
            eol_mode: self.editor.doc.buffer.eol_mode(),
        };
        if self.editor.doc.buffer.len_bytes() <= COMPLETE_UI_BYTES {
            let words = collect_words(&spec, &AtomicBool::new(false)).unwrap_or_default();
            self.show_completion(words, start, caret);
        } else {
            self.start_words_bg(spec, start, caret);
        }
    }

    /// 現在のタイプの強調キーワード(全セット)の語
    fn type_keyword_words(&self) -> Vec<String> {
        let types = &self.prefs.types;
        let Some(def) = types.get(self.type_index()) else {
            return Vec::new();
        };
        def.keywords
            .iter()
            .filter_map(|name| types.set(name))
            .flat_map(|set| set.words.iter().cloned())
            .collect()
    }

    /// 単語ファイルのフルパス(絶対パスはそのまま、相対パスは設定のフォルダーから)。指定が無ければ None
    fn word_file_path(&self, setting: &str) -> Option<PathBuf> {
        config_relative_path(
            self.config_loc.as_ref().map(reppuu_config::Location::dir),
            setting,
        )
    }

    /// 候補をバックグラウンドで収集する。ステータスバーに「単語を探しています」を表示する
    fn start_words_bg(&mut self, spec: CollectSpec, start: usize, caret: usize) {
        self.abort_background();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let rx = self.spawn_bg("words", move || {
            BgResult::Words(collect_words(&spec, &flag))
        });
        self.bg = Some(BgJob {
            generation: self.generation,
            cancel,
            progress: Arc::new(AtomicUsize::new(0)),
            kind: BgKind::Words { start, caret },
            rx,
            canceling: false,
        });
        self.bg_status = Some(strings::words_searching().to_string());
        self.repaint_status();
    }

    /// 候補収集完了時の処理。0 件なら何もしない、1 件ならウィンドウを出さずに補完し、2 件以上なら候補ウィンドウを表示する
    pub(crate) fn show_completion(&mut self, words: Vec<String>, start: usize, caret: usize) {
        match words.len() {
            0 => {}
            1 => self.apply_completion(&words[0], start, caret),
            _ => {
                let Some(geom) = self.completion_geometry(&words) else {
                    return;
                };
                let rect = geom.rect;
                self.completion = Some(CompletionState {
                    words,
                    selected: 0,
                    top: 0,
                    start,
                    caret,
                    geom,
                });
                self.paint(&[rect]);
            }
        }
    }

    /// 候補ウィンドウの配置(キャレット行の直下、収まらなければ上)
    fn completion_geometry(&self, words: &[String]) -> Option<CompletionGeom> {
        let anchor = self.with_params(caret_rect).flatten()?;
        let bounds = self.geometry()?.text_area();
        let gfx = self.gfx.as_ref()?;
        let measure = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: measure.ui(),
        };
        Some(completion_geom(&env, words, anchor, bounds))
    }

    /// カーソル左側の単語を候補で置換する(Undo 1 回分)
    fn apply_completion(&mut self, word: &str, start: usize, caret: usize) {
        let after = Selection::at(start + word.len());
        if let Some((before, out)) = self.exec(|e, _| e.replace_range(start..caret, word, after)) {
            self.after_command(before, out, true);
        }
    }

    /// 候補ウィンドウを閉じる(補完はしない)。背面だった本文領域を再描画する。
    /// 実行中のバックグラウンド検索があればキャンセルする(後からウィンドウが開くのを防ぐ)
    pub(crate) fn close_completion(&mut self) {
        if let Some(c) = self.completion.take() {
            self.paint(&[c.geom.rect]);
        }
        if self.words_searching() {
            self.abort_background();
            self.repaint_status();
        }
    }

    /// バックグラウンドで単語を検索中か
    fn words_searching(&self) -> bool {
        matches!(
            self.bg,
            Some(BgJob {
                kind: BgKind::Words { .. },
                ..
            })
        )
    }

    /// 選択中の候補で補完して閉じる
    fn accept_completion(&mut self) {
        let Some(c) = self.completion.take() else {
            return;
        };
        self.paint(&[c.geom.rect]);
        if let Some(word) = c.words.get(c.selected) {
            self.apply_completion(word, c.start, c.caret);
        }
    }

    /// 候補ウィンドウを再描画する
    fn repaint_completion(&mut self) {
        if let Some(c) = &self.completion {
            let rect = c.geom.rect;
            self.paint(&[rect]);
        }
    }

    /// 候補ウィンドウ表示中のキー処理。消費したら true。
    /// ↑↓・Space(次)・Shift+Space(前)・PageUp・PageDown で選択し、設定された確定キーで補完、Esc で閉じる。
    /// 修飾キー単独の押下は無視し、その他のキーはウィンドウを閉じてから通常どおり本文へ渡す
    pub(crate) fn completion_key(&mut self, event: &KeyEvent) -> bool {
        let searching = self.words_searching();
        if self.completion.is_none() && !searching {
            return false;
        }
        let m = self.modifiers;
        let plain = !m.control_key() && !m.alt_key();
        let shift = m.shift_key();
        let WKey::Named(key) = &event.logical_key else {
            self.close_completion();
            return false;
        };
        // バックグラウンド検索中はウィンドウが無いため、Esc は検索キャンセルのみ。
        // 他のキー(修飾キー単独を除く)もキャンセルしてから通常のキー処理へ渡す
        if searching {
            return match key {
                WNamed::Shift
                | WNamed::Control
                | WNamed::Alt
                | WNamed::AltGraph
                | WNamed::Super
                | WNamed::Meta
                | WNamed::CapsLock => false,
                WNamed::Escape => {
                    self.close_completion();
                    true
                }
                _ => {
                    self.close_completion();
                    false
                }
            };
        }
        let rows = COMPLETION_ROWS_MAX as isize;
        match key {
            WNamed::Shift
            | WNamed::Control
            | WNamed::Alt
            | WNamed::AltGraph
            | WNamed::Super
            | WNamed::Meta
            | WNamed::CapsLock => return false,
            WNamed::Escape => self.close_completion(),
            WNamed::ArrowUp if plain && !shift => self.step_completion(-1, false),
            WNamed::ArrowDown if plain && !shift => self.step_completion(1, false),
            WNamed::Space if plain && !shift => self.step_completion(1, true),
            WNamed::Space if plain => self.step_completion(-1, true),
            WNamed::PageUp if plain && !shift => self.step_completion(-rows, false),
            WNamed::PageDown if plain && !shift => self.step_completion(rows, false),
            WNamed::Enter if plain && !shift && self.prefs.complete_enter => {
                self.accept_completion();
            }
            WNamed::Tab if plain && !shift && self.prefs.complete_tab => {
                self.accept_completion();
            }
            WNamed::ArrowRight if plain && !shift && self.prefs.complete_right => {
                self.accept_completion();
            }
            _ => {
                self.close_completion();
                return false;
            }
        }
        true
    }

    fn step_completion(&mut self, delta: isize, wrap: bool) {
        if let Some(c) = &mut self.completion {
            c.step(delta, wrap);
        }
        self.repaint_completion();
    }

    /// 左ボタン押下の処理。候補ウィンドウ内なら消費して true(クリックで選択、ダブルクリックで確定)。外なら閉じて false
    pub(crate) fn completion_mouse_press(&mut self, x: i32, y: i32) -> bool {
        let Some(c) = &self.completion else {
            return false;
        };
        match completion_hit(&c.geom, c.top, c.words.len(), x, y) {
            CompletionHit::Outside => {
                self.close_completion();
                false
            }
            CompletionHit::Inside => true,
            CompletionHit::Row(i) => {
                let now = Instant::now();
                let again = self.is_double_click(self.last_click, now)
                    && self.completion.as_ref().is_some_and(|c| c.selected == i);
                if again {
                    self.last_click = None;
                    self.accept_completion();
                } else {
                    self.last_click = Some((now, self.mouse));
                    if let Some(c) = &mut self.completion {
                        c.selected = i;
                    }
                    self.repaint_completion();
                }
                true
            }
        }
    }

    /// ホイール操作。候補ウィンドウ上なら候補をスクロールして true
    pub(crate) fn completion_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let Some(c) = &mut self.completion else {
            return false;
        };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if !c.geom.rect.contains_point(x, y) {
            return false;
        }
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, dy) => -dy.signum() as isize,
            MouseScrollDelta::PixelDelta(p) => -(p.y.signum() as isize),
        };
        let max_top = c.words.len().saturating_sub(c.geom.rows);
        c.top = c
            .top
            .saturating_add_signed(notches * WHEEL_STEP as isize)
            .min(max_top);
        self.repaint_completion();
        true
    }
}
