//! スマートインデント(C/C++)。字下げの文字の判定と、波括弧・丸括弧の対応から字下げを決める。
//!
//! コメント・文字列の中(無視する設定のとき)と、`#` で始まる行では効かせない。コメント・文字列は、その行の中だけで判定する
//! (前の行から続く複数行のコメントの中は分からない)。

use crate::boxsel::SmartIndent;
use crate::editor::Editor;

/// 前へ調べる行数の上限
const SCAN_LINES_MAX: usize = 20_000;
/// 1 行から読むバイト数
const LINE_BYTES: usize = 4096;
/// 上へ調べるときにまとめて読む行数(最初の回、増やす倍率、上限)
const FIRST_BLOCK_LINES: usize = 32;
const BLOCK_GROWTH: usize = 4;
const BLOCK_LINES_MAX: usize = 1024;

/// 1 行を調べた結果
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct LineScan {
    /// 閉じていない `{` `(`(開いた順)
    pub open: Vec<char>,
    /// コメント・文字列の外にある `{` と `}`(出てきた順)
    pub braces: Vec<char>,
    /// 行の終わりがコメントか文字列の中
    pub inside_at_end: bool,
    /// `#` で始まる行
    pub preprocessor: bool,
}

/// 行の頭の状態(色分けが分かる状態。前の行から続くコメント・文字列の中か)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineHead {
    /// 何の中でもない
    #[default]
    Normal,
    /// ブロックコメントの中
    Block,
    /// 文字列の中
    Str,
}

/// 1 行を調べるときの指定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScanOpts {
    /// 文字列の中の括弧を数えない(false なら、引用符は普通の文字)
    pub ignore_strings: bool,
    /// コメントの中の括弧を数えない(false なら、コメントの記号は普通の文字)
    pub ignore_comments: bool,
}

impl LineHead {
    /// 指定を当てた行の頭の状態。無視しない指定のコメント・文字列の続きは、普通の行として扱う
    fn effective(self, opts: ScanOpts) -> LineHead {
        match self {
            LineHead::Block if opts.ignore_comments => LineHead::Block,
            LineHead::Str if opts.ignore_strings => LineHead::Str,
            _ => LineHead::Normal,
        }
    }
}

/// 1 行(の頭から調べたい所まで)を調べる。`head` は行の頭の状態
pub(crate) fn scan_line(text: &str, head: LineHead, opts: ScanOpts) -> LineScan {
    enum State {
        Code,
        Block,
        Quote(char),
    }
    let mut scan = LineScan {
        // コメント・文字列の続きの行は、`#` で始まっても前処理の行ではない
        preprocessor: head == LineHead::Normal && text.trim_start().starts_with('#'),
        ..LineScan::default()
    };
    if scan.preprocessor {
        return scan;
    }
    let mut state = match head.effective(opts) {
        LineHead::Block => State::Block,
        LineHead::Str => State::Quote('"'),
        LineHead::Normal => State::Code,
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match state {
            State::Code => match c {
                '/' if opts.ignore_comments && chars.peek() == Some(&'/') => {
                    scan.inside_at_end = true;
                    return scan;
                }
                '/' if opts.ignore_comments && chars.peek() == Some(&'*') => {
                    chars.next();
                    state = State::Block;
                }
                '"' | '\'' if opts.ignore_strings => state = State::Quote(c),
                '{' | '(' => {
                    scan.open.push(c);
                    if c == '{' {
                        scan.braces.push('{');
                    }
                }
                '}' | ')' => {
                    scan.open.pop();
                    if c == '}' {
                        scan.braces.push('}');
                    }
                }
                _ => {}
            },
            State::Block => {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    state = State::Code;
                }
            }
            State::Quote(q) => {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    state = State::Code;
                }
            }
        }
    }
    scan.inside_at_end = !matches!(state, State::Code);
    scan
}

impl Editor {
    /// 行 `line` の頭の状態を渡しておく(app が色分けの状態から求める。分からないときは渡さない = 普通)
    pub fn set_line_head(&mut self, line: usize, head: LineHead) {
        self.line_head = Some((line, head));
    }

    /// 行 `line` の頭の状態(渡されていなければ普通)
    fn head_of(&self, line: usize) -> LineHead {
        match self.line_head {
            Some((l, head)) if l == line => head,
            _ => LineHead::Normal,
        }
    }

    fn is_indent_char(&self, c: char) -> bool {
        match c {
            ' ' | '\t' => true,
            '\u{3000}' => self.indent.zen_space,
            _ => self.indent.extra_chars.contains(c),
        }
    }

    /// 行 `line` の頭の字下げの文字の並び
    fn indent_of_line(&self, line: usize) -> String {
        let text = self.doc.buffer.line_text(line, LINE_BYTES);
        text.chars()
            .take_while(|&c| self.is_indent_char(c))
            .collect()
    }

    /// 位置 `pos` の直前の、同じ行の半角空白・全角空白・タブの並びのバイト数
    pub(crate) fn blank_run_before(&self, pos: usize) -> usize {
        let buf = &self.doc.buffer;
        self.blank_run_between(buf.line_start(buf.line_of(pos)), pos)
    }

    /// `from` から `pos` までの文字列の、終わりに続く半角空白・全角空白・タブの並びのバイト数
    pub(crate) fn blank_run_between(&self, from: usize, pos: usize) -> usize {
        let head = self.doc.buffer.slice(from..pos.max(from));
        head.len() - head.trim_end_matches(crate::textops::is_blank).len()
    }

    /// 1 行解析時のオプション(設定の文字列・コメント無視フラグ)
    fn scan_opts(&self) -> ScanOpts {
        ScanOpts {
            ignore_strings: self.indent.smart_ignore_strings,
            ignore_comments: self.indent.smart_ignore_comments,
        }
    }

    /// 字下げ 1 段(タブ 1 つ。「タブを空白に置き換える」ならタブ幅の数の半角空白)
    fn indent_level(&self) -> String {
        if self.indent.replace_tabs {
            " ".repeat(self.indent.tab_width.max(1) as usize)
        } else {
            "\t".to_string()
        }
    }

    /// Enter 時に新行のインデントへ追加する 1 段(前行のキャレット前に未閉じの `{` `(` がある場合)
    pub(crate) fn smart_newline_extra(&self, pos: usize) -> String {
        if self.indent.smart != SmartIndent::Cpp {
            return String::new();
        }
        let buf = &self.doc.buffer;
        let line = buf.line_of(pos);
        let ls = buf.line_start(line);
        let scan = scan_line(&buf.slice(ls..pos), self.head_of(line), self.scan_opts());
        if scan.preprocessor || scan.inside_at_end || scan.open.is_empty() {
            String::new()
        } else {
            self.indent_level()
        }
    }

    /// 字下げ文字の判定(自動インデントで引き継ぐ文字)
    pub(crate) fn auto_indent_chars(&self, head: &str) -> String {
        head.chars()
            .take_while(|&c| self.is_indent_char(c))
            .collect()
    }

    /// 行 `line` より前の行を近い順に最大 `SCAN_LINES_MAX` 行まで走査し、`f(行番号, 先頭 LINE_BYTES バイト)` を呼ぶ。
    /// `f` が Some を返したらそこで止める。行は塊で読む(1 行ずつ `line_text` で引くと、行ごとにチャンクの中の行数に比例して遅い)。
    /// 近くで見つかることが多いので、塊は小さく始めて、見つからなければ増やす
    fn scan_back<T>(&self, line: usize, mut f: impl FnMut(usize, &str) -> Option<T>) -> Option<T> {
        let buf = &self.doc.buffer;
        let lo = line.saturating_sub(SCAN_LINES_MAX);
        let (mut end, mut batch) = (line, FIRST_BLOCK_LINES);
        while end > lo {
            let from = end.saturating_sub(batch).max(lo);
            for l in buf.lines_from(from, end - from, LINE_BYTES).iter().rev() {
                if let Some(found) = f(l.number, &l.text) {
                    return Some(found);
                }
            }
            end = from;
            batch = (batch * BLOCK_GROWTH).min(BLOCK_LINES_MAX);
        }
        None
    }

    /// 行 `line` より前で、対応する `{` が閉じていない行を探す
    fn unclosed_brace_line(&self, line: usize) -> Option<usize> {
        let mut depth = 0usize;
        let opts = self.scan_opts();
        self.scan_back(line, |l, text| {
            let scan = scan_line(text, LineHead::Normal, opts);
            for &b in scan.braces.iter().rev() {
                if b == '}' {
                    depth += 1;
                } else if depth == 0 {
                    return Some(l);
                } else {
                    depth -= 1;
                }
            }
            None
        })
    }

    /// 行 `line` より前で、最も近い `}` のある行
    fn previous_close_line(&self, line: usize) -> Option<usize> {
        let opts = self.scan_opts();
        self.scan_back(line, |l, text| {
            scan_line(text, LineHead::Normal, opts)
                .braces
                .contains(&'}')
                .then_some(l)
        })
    }

    /// 行の頭(字下げの文字だけの後ろ)で `{`・`}` を打つときの、その行の新しい字下げ。
    /// 効かせない所(スマートインデントが切れている・字下げの文字以外が前にある・選択がある)では None。
    /// 戻り値は (行の頭の位置, 新しい字下げ)
    pub(crate) fn smart_brace_indent(&self, ch: char) -> Option<(usize, String)> {
        if self.indent.smart != SmartIndent::Cpp || !self.sel.is_empty() || self.boxsel.is_some() {
            return None;
        }
        let buf = &self.doc.buffer;
        let caret = self.sel.caret;
        let line = buf.line_of(caret);
        let ls = buf.line_start(line);
        if !buf.slice(ls..caret).chars().all(|c| self.is_indent_char(c)) {
            return None;
        }
        // 行頭が無視対象のコメント・文字列内ならインデントを調整しない
        if self.head_of(line).effective(self.scan_opts()) != LineHead::Normal {
            return None;
        }
        let indent = match ch {
            '}' => self.indent_of_line(self.unclosed_brace_line(line)?),
            '{' => match self.unclosed_brace_line(line) {
                Some(open) => self.indent_of_line(open) + &self.indent_level(),
                None => self.indent_of_line(self.previous_close_line(line)?),
            },
            _ => return None,
        };
        Some((ls, indent))
    }
}

#[cfg(test)]
#[path = "../../../test/core/unit/smartindent/tests.rs"]
mod tests;
