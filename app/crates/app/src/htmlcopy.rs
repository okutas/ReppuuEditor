//! 色付き HTML コピー用の HTML 文字列生成(純粋な関数)。
//!
//! `<pre>` 内に、色分けスパンごとに `<span style="…">` を配置する。本文の既定と同じ属性値は省略する。
//! `<pre>` には本文のフォント名・背景色・文字色を指定する。`&`・`<`・`>`・`"` は文字参照へエスケープし、タブはそのまま出力する。

use std::fmt::Write as _;
use std::ops::Range;

use reppuu_platform::{Color, ColorItem};

/// HTML に出す 1 行
pub(crate) struct HtmlLine<'a> {
    /// 行の頭に付ける行番号の文字列(`"  12: "` の形。無ければ None)
    pub number: Option<String>,
    pub text: &'a str,
    /// `text` の中のバイトの範囲と色(昇順、重ならない)
    pub spans: Vec<(Range<usize>, ColorItem)>,
}

/// 本文の既定の見た目と、行番号の色
pub(crate) struct HtmlTheme<'a> {
    pub font_family: &'a str,
    pub text: ColorItem,
    pub number_color: Color,
}

fn css_color(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// `&`・`<`・`>`・`"` を文字参照へエスケープして `out` に追記する
fn push_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// 項目 `item` のうち、既定 `base` と違う値の style 属性の値。全部同じなら空
fn style_of(item: ColorItem, base: ColorItem) -> String {
    let mut parts: Vec<String> = Vec::new();
    if item.fg != base.fg {
        parts.push(format!("color:{}", css_color(item.fg)));
    }
    if item.bg != base.bg {
        parts.push(format!("background-color:{}", css_color(item.bg)));
    }
    if item.bold {
        parts.push("font-weight:bold".to_string());
    }
    if item.underline {
        parts.push("text-decoration:underline".to_string());
    }
    parts.join(";")
}

/// HTML の断片(`<pre>…</pre>`)を作る。行は改行(LF)でつなぐ
pub(crate) fn html_fragment<'a>(
    theme: &HtmlTheme,
    lines: impl IntoIterator<Item = HtmlLine<'a>>,
) -> String {
    let mut out = String::new();
    out.push_str("<pre style=\"font-family:'");
    push_escaped(&mut out, theme.font_family);
    let _ = write!(
        out,
        "',monospace;background-color:{};color:{}\">",
        css_color(theme.text.bg),
        css_color(theme.text.fg)
    );
    for (i, line) in lines.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if let Some(number) = &line.number {
            let _ = write!(
                out,
                "<span style=\"color:{}\">",
                css_color(theme.number_color)
            );
            push_escaped(&mut out, number);
            out.push_str("</span>");
        }
        let mut at = 0;
        for (range, item) in &line.spans {
            let (a, b) = (range.start.max(at), range.end.min(line.text.len()));
            if a >= b || !line.text.is_char_boundary(a) || !line.text.is_char_boundary(b) {
                continue;
            }
            push_escaped(&mut out, &line.text[at..a]);
            let style = style_of(*item, theme.text);
            if style.is_empty() {
                push_escaped(&mut out, &line.text[a..b]);
            } else {
                let _ = write!(out, "<span style=\"{style}\">");
                push_escaped(&mut out, &line.text[a..b]);
                out.push_str("</span>");
            }
            at = b;
        }
        push_escaped(&mut out, &line.text[at..]);
    }
    out.push_str("</pre>");
    out
}

#[cfg(test)]
#[path = "../../../test/app/unit/htmlcopy/tests.rs"]
mod tests;
