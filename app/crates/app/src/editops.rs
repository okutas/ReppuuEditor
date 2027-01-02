//! 編集(E) の操作(行・削除と切り取り・インデントと空白・変換の下の階層)の実行: 行の操作・整形・変換、文字コード変換、日付・時刻・コントロールコードの挿入、
//! コピーの種類、Base64・uudecode の保存。文書の書き換えは core の `Editor` が行い、ここはクリップボードとダイアログを受け持つ。

use std::cell::Cell;
use std::io::Write;
use std::path::Path;

use reppuu_core::{
    BigOp, Command, ConvertError, LineOp, LinePrefix, RangeKind, clipboard_chars, decode_base64,
    decode_uu, normalize_eol_with, to_clipboard_eol_with,
};
use reppuu_platform::{FileFilter, FileStore};
use reppuu_view::{HighlightQuery, strings};

use crate::app::Win;
use crate::dialogs;
use crate::edit::Notice;
use crate::highlight::HighlightCtx;
use crate::htmlcopy::{HtmlLine, HtmlTheme, html_fragment};
use crate::keymap::CopyKind;
use crate::keytable::{self, bindings_list_text};
use crate::manual::{self, HelpDialog};

/// 色付き HTML コピーで扱える選択の大きさ(バイト)
const HTML_COPY_MAX: usize = 16 * 1024 * 1024;

/// 文字コード変換失敗時の通知メッセージ
pub(crate) fn convert_error_text(e: ConvertError) -> String {
    match e {
        ConvertError::NotInSjis => strings::code_convert_not_in_sjis().to_string(),
        ConvertError::NotInTarget(name) => strings::code_convert_not_in_code(name),
    }
}

/// 文字列を 1 行ずつ並べる(どの行も LF で終える)。空なら空
fn lines_text(items: &[String]) -> String {
    items.iter().map(|s| format!("{s}\n")).collect()
}

/// 「フルパス(行,桁)」: 行と桁はステータスバーと同じく 1 から数える(`line`・`col` は 0 から)
fn path_with_position(path: &str, line: usize, col: u32) -> String {
    format!("{path}({},{})", line + 1, col + 1)
}

/// バイト列を一時ファイルへ書いてから `target` に置き換える。失敗の理由の文字列を返す
fn write_bytes(store: &dyn FileStore, target: &Path, bytes: &[u8]) -> Result<(), String> {
    let (mut file, temp) = store.create_temp(target).map_err(|e| e.to_string())?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string());
    drop(file);
    if let Err(reason) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(reason);
    }
    store.replace(&temp, target).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

impl Win {
    // ---- 行の操作・整形・変換 ----

    /// 行の操作・整形・変換・文字コード変換 `op` を選択(か対象の行)に当てる。行数の多いものは裏で求める
    pub(crate) fn line_command(&mut self, op: LineOp) {
        if !self.editor.editable() {
            return;
        }
        let big = self.editor.big_op_for_line(&op);
        if self.try_big(big) {
            return;
        }
        if let Some((before, result)) = self.exec(|e, ctx| e.try_line_op(&op, ctx, false)) {
            match result {
                Ok(out) => self.after_command(before, out, true),
                Err(e) => self.notices.push(Notice::Error(convert_error_text(e))),
            }
        }
    }

    /// 行切り取り(折り返し単位): 行モードの印付きでクリップボードへコピーしてから行を削除する
    pub(crate) fn row_cut(&mut self) {
        if !self.editor.editable() {
            return;
        }
        let Some((_, Some((text, line_mark)))) = self.exec(|e, ctx| e.row_copy(ctx)) else {
            return;
        };
        if self.put_text(&text, line_mark) {
            self.line_command(LineOp::RowDelete);
        }
    }

    /// 単語・行頭まで・行末までの切り取り(`cut`)と削除。範囲を選んでから、今の切り取り・削除を呼ぶ
    pub(crate) fn range_edit(&mut self, kind: RangeKind, cut: bool) {
        if !self.editor.editable() {
            return;
        }
        // 矩形は、矩形の切り取り・削除
        if self.editor.cursor_count() > 1 {
            // カーソルごとの範囲を選んでから、切り取り・削除する
            let selected = self.exec(|e, ctx| e.select_ranges_at_cursors(kind, ctx));
            if !selected.is_some_and(|(_, found)| found) {
                return;
            }
            self.paint_all();
        } else if self.editor.box_sel().is_none() {
            let Some((_, Some(range))) = self.exec(|e, ctx| e.range_of_kind(kind, ctx)) else {
                return;
            };
            self.editor.set_caret(range.start, false);
            self.editor.set_caret(range.end, true);
        }
        if cut {
            self.cut();
        } else {
            self.run_edit(Command::Delete);
        }
    }

    // ---- 挿入 ----

    /// 文字列を、文字の入力と同じように入れる(選択があれば置き換える。1 回の元に戻す)
    fn insert_text(&mut self, text: &str) {
        if !self.editor.editable() {
            return;
        }
        if let Some((before, out)) = self.exec(|e, ctx| e.commit_text_in(text, ctx)) {
            self.after_command(before, out, true);
        }
    }

    /// 日付(`time` が偽)・時刻を、設定の書式で入れる
    pub(crate) fn insert_date_time(&mut self, time: bool) {
        let result = if time {
            self.date_time.time_text(&self.prefs.time_format)
        } else {
            self.date_time.date_text(&self.prefs.date_format)
        };
        match result {
            Ok(text) => self.insert_text(&text),
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 最近使ったファイル(`folders` なら最近使ったフォルダー)のパスを、メニューと同じ新しい順に、1 行ずつ入れる。
    /// 改行は入力改行コード。履歴が空なら何もしない
    pub(crate) fn insert_recent(&mut self, folders: bool) {
        let paths: Vec<String> = if folders {
            self.recent_folders()
        } else {
            self.recent_files().into_iter().map(|r| r.path).collect()
        };
        let text = lines_text(&paths);
        if text.is_empty() {
            return;
        }
        let text = normalize_eol_with(
            &text,
            self.editor.doc.input_eol,
            self.editor.doc.buffer.eol_mode(),
        );
        self.insert_text(&text);
    }

    /// コントロールコードのダイアログを出して、選んだコードを入れる(CR・LF もその文字のまま)
    pub(crate) fn control_code_dialog(&mut self) {
        let spec = crate::ctrlcode::dialog_spec();
        let answer = manual::with_dialog(HelpDialog::ControlCode, || {
            self.dlg_ctrl.show_control_codes(self.owner(), &spec)
        });
        match answer {
            Ok(Some(row)) => {
                if let Some(c) = crate::ctrlcode::code_char(row) {
                    self.insert_text(&c.to_string());
                }
            }
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    // ---- Base64・uudecode ----

    /// 選んだ文字列を Base64(`uu` なら uuencode)として復号し、保存のダイアログで選んだファイルにバイト列のまま書く。
    /// 本文は変えない
    pub(crate) fn decode_save_flow(&mut self, uu: bool) {
        let sel = self.editor.selection();
        if sel.is_empty() || self.editor.box_sel().is_some() {
            return;
        }
        let text = self.editor.doc.buffer.slice(sel.start()..sel.end());
        let (bytes, name) = if uu {
            if let Ok(d) = decode_uu(&text) {
                (d.bytes, Some(d.name))
            } else {
                self.notices
                    .push(Notice::Error(strings::not_uuencode().to_string()));
                return;
            }
        } else if let Ok(b) = decode_base64(&text) {
            (b, None)
        } else {
            self.notices
                .push(Notice::Error(strings::not_base64().to_string()));
            return;
        };
        let start = self.dialog_start_folder();
        let mut spec = dialogs::save_spec(self.doc_path(), start.as_deref(), self.save_all_types());
        spec.filters = vec![FileFilter {
            name: strings::filter_all().to_string(),
            pattern: "*.*".to_string(),
        }];
        spec.default_ext = None;
        spec.file_name = name
            .as_deref()
            .and_then(|n| Path::new(n).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty());
        let path = match self.file_dialog.save_file_with(self.owner(), &spec) {
            Ok(Some(o)) => o.path,
            Ok(None) => return,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                return;
            }
        };
        if let Err(reason) = write_bytes(&*self.file_store, &path, &bytes) {
            self.notices
                .push(Notice::Error(strings::decode_save_failed(&reason)));
        }
    }

    // ---- コピー ----

    /// 文字列をクリップボードへコピーする。`lined` が true なら行モードの印も付ける。失敗時はエラー通知を予約して false
    pub(crate) fn put_text(&mut self, text: &str, lined: bool) -> bool {
        let text = &clipboard_chars(text.to_string());
        let result = if lined {
            self.clipboard.set_text_lined(self.owner(), text, true)
        } else {
            self.clipboard.set_text(self.owner(), text)
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::copy_failed(&e.to_string())));
                false
            }
        }
    }

    /// コピーする文字列と、行の印を付けるか。矩形は扱わない(矩形のコピーは別)。
    /// 選択が無いときは、設定がオンならキャレットの論理行(改行を含む)。`crlf` なら改行を CRLF にする。
    /// `wrap_breaks` なら折り返しの位置に改行を付ける。
    /// カーソルが 2 つ以上のときは、すべてのカーソルの分をつないだもの
    pub(crate) fn copy_source(&mut self, crlf: bool, wrap_breaks: bool) -> Option<(String, bool)> {
        let mode = self.editor.doc.buffer.eol_mode();
        if self.editor.cursor_count() > 1 {
            let empty_line = self.prefs.copy_no_selection;
            let (_, copied) =
                self.exec(|e, ctx| e.cursors_copy_text(ctx, empty_line, wrap_breaks))?;
            let (text, lined) = copied?;
            let text = if crlf {
                to_clipboard_eol_with(&text, mode)
            } else {
                text
            };
            return Some((text, lined));
        }
        if self.editor.selection().is_empty() {
            if !self.prefs.copy_no_selection {
                return None;
            }
            let (_, text) = self.exec(|e, ctx| e.caret_line_text(ctx))?;
            let text = text?;
            return Some((
                if crlf {
                    to_clipboard_eol_with(&text, mode)
                } else {
                    text
                },
                true,
            ));
        }
        let broken = if wrap_breaks {
            self.exec(|e, ctx| e.wrap_break_selected(ctx))
                .and_then(|(_, t)| t)
        } else {
            None
        };
        let text = broken.unwrap_or_else(|| self.editor.selected_text());
        Some((
            if crlf {
                to_clipboard_eol_with(&text, mode)
            } else {
                text
            },
            false,
        ))
    }

    /// コピーしたあと、設定がオンなら選択を外す
    pub(crate) fn deselect_after_copy(&mut self) {
        // カーソルが 2 つ以上のときは、すべての選択を外す(カーソルは残す)
        if self.editor.cursor_count() > 1 {
            if self.prefs.copy_deselect && self.editor.deselect_cursors() {
                self.paint_all();
            }
            return;
        }
        if self.prefs.copy_deselect && !self.editor.selection().is_empty() {
            let caret = self.editor.caret();
            self.editor.set_caret(caret, false);
            self.paint_all();
        }
    }

    /// 普通のコピー(Ctrl+C): 矩形なら矩形のコピー(行数が多ければ裏で)、そうでなければ選択か、設定がオンならキャレットの行
    pub(crate) fn copy_normal(&mut self) {
        if self.editor.box_sel().is_some() {
            // 幅 0 の矩形は何もしない
            let zero = self.editor.box_sel().is_some_and(|b| b.is_zero_width());
            if zero || !self.try_big(BigOp::BoxCopy) {
                self.copy_box();
            }
        } else {
            self.copy_command();
        }
    }

    /// 選択(か、設定がオンならキャレットの行)をコピーする
    fn copy_command(&mut self) {
        let wrap = self.prefs.copy_wrap_breaks;
        if let Some((text, lined)) = self.copy_source(false, wrap)
            && self.put_text(&text, lined)
        {
            self.deselect_after_copy();
        }
    }

    /// コピーの種類を指定したコピー
    pub(crate) fn copy_as(&mut self, kind: CopyKind) {
        // 矩形のときは、改行を変える・折り返しの位置に付ける指定でも、普通の矩形のコピー
        if matches!(kind, CopyKind::Crlf | CopyKind::WrapBreaks) && self.editor.box_sel().is_some()
        {
            self.copy_normal();
            return;
        }
        match kind {
            CopyKind::Crlf => {
                if let Some((text, lined)) = self.copy_source(true, false)
                    && self.put_text(&text, lined)
                {
                    self.deselect_after_copy();
                }
            }
            CopyKind::WrapBreaks => {
                if let Some((text, lined)) = self.copy_source(false, true)
                    && self.put_text(&text, lined)
                {
                    self.deselect_after_copy();
                }
            }
            CopyKind::SelectedLines => {
                let Some((_, Some(range))) = self.exec(|e, ctx| e.selected_lines_range(ctx)) else {
                    return;
                };
                self.editor.set_caret(range.start, false);
                self.editor.set_caret(range.end, true);
                let text = self.editor.selected_text();
                if self.put_text(&text, false) {
                    self.paint_all();
                }
            }
            CopyKind::Quoted => {
                let prefix = LinePrefix::Quote(self.prefs.quote.clone());
                self.copy_prefixed(&prefix);
            }
            CopyKind::Numbered => self.copy_prefixed(&LinePrefix::Number),
            CopyKind::Html { numbered } => self.copy_html(numbered),
            CopyKind::PathWithPos => {
                let Some(path) = self.doc_path().map(|p| p.display().to_string()) else {
                    return;
                };
                let Some((_, (line, col))) = self.exec(|e, ctx| e.caret_line_col(ctx.columns))
                else {
                    return;
                };
                self.put_text(&path_with_position(&path, line, col), false);
            }
            CopyKind::FolderName => {
                let folder = self
                    .doc_path()
                    .and_then(Path::parent)
                    .map(|p| p.display().to_string());
                if let Some(folder) = folder {
                    self.put_text(&folder, false);
                }
            }
        }
    }

    /// 現在のキー割り当て一覧をクリップボードへコピーする。失敗時の通知は他のコピーと同様
    pub(crate) fn copy_key_bindings(&mut self) {
        let text = bindings_list_text(&keytable::current());
        self.put_text(&text, false);
    }

    /// 選択のかかる行に前置きを付けてコピーする
    fn copy_prefixed(&mut self, prefix: &LinePrefix) {
        let Some((_, Some(text))) = self.exec(|e, ctx| e.prefixed_lines(prefix, ctx)) else {
            return;
        };
        self.put_text(&text, false);
    }

    /// 選択(または矩形内)を、シンタックス色付きの HTML とプレーンテキストの両形式でコピーする。
    /// 選択サイズが上限を超える場合はコピーせずエラー通知する
    fn copy_html(&mut self, numbered: bool) {
        let Some((_, segments)) = self.exec(|e, ctx| e.selected_segments(ctx)) else {
            return;
        };
        if segments.is_empty() {
            return;
        }
        let total: usize = segments.iter().map(|s| s.range.len()).sum();
        if total > HTML_COPY_MAX {
            self.notices
                .push(Notice::Error(strings::html_copy_too_large().to_string()));
            return;
        }
        let (plain, html) = {
            let doc = &self.editor.doc;
            let buf = &doc.buffer;
            let texts: Vec<String> = segments
                .iter()
                .map(|s| buf.slice(s.range.clone()))
                .collect();
            let width = segments
                .iter()
                .map(|s| s.line + 1)
                .max()
                .unwrap_or(1)
                .to_string()
                .len();
            let provisional = Cell::new(None);
            let highlighter = self.highlighter();
            let ctx = highlighter.as_deref().map(|h| {
                let table = self.hl_state.as_ref().map(|s| &s.table);
                HighlightCtx::new(doc, h, &self.palette, table, &provisional).unlimited()
            });
            let mut lines = Vec::with_capacity(segments.len());
            // 行番号つきの文字列: 行の頭に番号を付け、行の間はその行の文書の改行
            let mut plain = String::new();
            let mut prev_eol = String::new();
            for (i, (seg, text)) in segments.iter().zip(&texts).enumerate() {
                let (line, range) = (&seg.line, &seg.range);
                let (ls, le) = (seg.line_start, seg.line_end);
                let spans = ctx.as_ref().map_or_else(Vec::new, |c| {
                    c.spans(&HighlightQuery {
                        line: *line,
                        line_start: ls,
                        start: range.start,
                        text,
                        partial: range.start != ls || range.end != le,
                    })
                });
                let number = numbered.then(|| format!("{:>width$}: ", line + 1));
                if let Some(n) = &number {
                    if i > 0 {
                        plain.push_str(&prev_eol);
                    }
                    plain.push_str(n);
                    plain.push_str(text);
                    prev_eol = buf.slice(le..seg.next_start);
                    if prev_eol.is_empty() {
                        prev_eol = doc.input_eol.as_str().to_string();
                    }
                }
                lines.push(HtmlLine {
                    number,
                    text,
                    spans,
                });
            }
            let theme = HtmlTheme {
                font_family: &self.prefs.font_family,
                text: self.palette.text,
                number_color: self.palette.line_number.fg,
            };
            (plain, html_fragment(&theme, lines))
        };
        // 行番号が無いときの文字列は、普通のコピーと同じ(矩形は矩形のコピーと同じ形)
        let plain = if numbered {
            plain
        } else if self.editor.box_sel().is_some() {
            let Some((_, Some(text))) = self.exec(|e, ctx| e.box_text(ctx)) else {
                return;
            };
            to_clipboard_eol_with(&text, self.editor.doc.buffer.eol_mode())
        } else {
            let wrap = self.prefs.copy_wrap_breaks;
            let Some((text, _)) = self.copy_source(false, wrap) else {
                return;
            };
            text
        };
        let (plain, html) = (clipboard_chars(plain), clipboard_chars(html));
        if let Err(e) = self.clipboard.set_text_html(self.owner(), &plain, &html) {
            self.notices
                .push(Notice::Error(strings::copy_failed(&e.to_string())));
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/editops/tests.rs"]
mod tests;
