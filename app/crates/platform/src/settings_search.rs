//! 設定ダイアログの検索とページ内スクロールのルール。ウィンドウを作らずにテストできる純粋関数のみを置く。

use crate::services::{SettingsDialogSpec, SettingsField};

/// 検索で当たった行 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsHit {
    /// 切り替える先のページの番号
    pub page: usize,
    /// フォーカスを移す部品の通し番号(移す部品が無いとき None)
    pub field: Option<usize>,
    /// 行に出す文字(アクセスキーの印は除いてある)
    pub label: String,
    /// 行に薄く添えるページの題(ページの題に当たった行は空)
    pub page_title: String,
}

/// ラベルから、アクセスキーの印を除く。`(&X)` の形は括弧ごと、ほかの `&X` は `&` だけ、`&&` は `&` 1 つにする
pub fn strip_accelerator(label: &str) -> String {
    let chars: Vec<char> = label.chars().collect();
    let mut out = String::with_capacity(label.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '('
            && chars.get(i + 1) == Some(&'&')
            && chars.get(i + 2).is_some_and(|k| *k != '&')
            && chars.get(i + 3) == Some(&')')
        {
            i += 4;
        } else if c == '&' {
            if chars.get(i + 1) == Some(&'&') {
                out.push('&');
                i += 2;
            } else {
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// 部品のラベル(検索で当てる文字)。ラベルを持たない部品・ラベルが空の部品は None
pub fn field_label(field: &SettingsField) -> Option<&str> {
    let label = match field {
        SettingsField::Check { label, .. }
        | SettingsField::InlineCheck { label, .. }
        | SettingsField::Number { label, .. }
        | SettingsField::Choice { label, .. }
        | SettingsField::Font { label, .. }
        | SettingsField::Text { label, .. }
        | SettingsField::HotKey { label, .. }
        | SettingsField::Path { label, .. }
        | SettingsField::Radio { label, .. }
        | SettingsField::Button { label, .. }
        | SettingsField::SaveFile { label, .. }
        | SettingsField::Preview { label }
        | SettingsField::List { label, .. }
        | SettingsField::KeywordPick { label, .. } => label,
        SettingsField::Colors { theme_label, .. } => theme_label,
        SettingsField::Sub { button, .. } => button,
        SettingsField::KeywordSets { .. }
        | SettingsField::KeyBindings { .. }
        | SettingsField::CustomMenus { .. }
        | SettingsField::ToolbarSet { .. }
        | SettingsField::MainMenuTree { .. }
        | SettingsField::Note { .. } => return None,
    };
    (!label.is_empty()).then_some(label.as_str())
}

/// 部品の名前(ラベルと、部品が持つインポート・エクスポートのボタン)
fn field_names(field: &SettingsField) -> Vec<&str> {
    let exchange = match field {
        SettingsField::List { exchange, .. } => exchange.as_ref(),
        SettingsField::Colors { exchange, .. } | SettingsField::KeywordSets { exchange, .. } => {
            Some(exchange)
        }
        _ => None,
    };
    field_label(field)
        .into_iter()
        .chain(
            exchange
                .into_iter()
                .flat_map(|e| [e.import_button.as_str(), e.export_button.as_str()]),
        )
        .collect()
}

/// `text` が `needle`(小文字にしたもの)を含むか。大文字小文字は区別しない
fn contains(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(needle)
}

/// 検索文字列 `query` に一致する設定項目の一覧。ページ・見出し・コントロールの順に、
/// ページタイトル・見出し・項目ラベルのいずれかが大小区別なしの部分一致で `query` を含むものを返す。
/// 見出しやページタイトルに一致した場合は配下の全項目ではなく該当行を 1 行のみ返す。
/// `query` の前後の空白は無視し、空なら空リストを返す
pub fn search_hits(spec: &SettingsDialogSpec, query: &str) -> Vec<SettingsHit> {
    let needle = strip_accelerator(query.trim()).to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut n = 0usize;
    for (p, page) in spec.pages.iter().enumerate() {
        let page_title = strip_accelerator(&page.title);
        let page_first = n;
        let page_count: usize = page.groups.iter().map(|g| g.fields.len()).sum();
        if contains(&page_title, &needle) {
            hits.push(SettingsHit {
                page: p,
                field: (page_count > 0).then_some(page_first),
                label: page_title.clone(),
                page_title: String::new(),
            });
        }
        for group in &page.groups {
            let heading = strip_accelerator(&group.title);
            if !heading.is_empty() && contains(&heading, &needle) {
                hits.push(SettingsHit {
                    page: p,
                    field: (!group.fields.is_empty()).then_some(n),
                    label: heading,
                    page_title: page_title.clone(),
                });
            }
            for field in &group.fields {
                // ページ全体を担当するコントロールは、検索対象名のいずれかに一致した名前を行ラベルとして 1 行出す
                let found = match field {
                    SettingsField::KeyBindings { texts } => texts
                        .search_names()
                        .into_iter()
                        .map(strip_accelerator)
                        .find(|name| contains(name, &needle)),
                    SettingsField::CustomMenus { texts } => texts
                        .search_names()
                        .into_iter()
                        .map(strip_accelerator)
                        .find(|name| contains(name, &needle)),
                    SettingsField::ToolbarSet { texts } => texts
                        .search_names()
                        .into_iter()
                        .map(strip_accelerator)
                        .find(|name| contains(name, &needle)),
                    SettingsField::MainMenuTree { texts } => texts
                        .search_names()
                        .into_iter()
                        .map(strip_accelerator)
                        .find(|name| contains(name, &needle)),
                    other => field_names(other)
                        .into_iter()
                        .map(strip_accelerator)
                        .find(|name| contains(name, &needle)),
                };
                if let Some(label) = found {
                    hits.push(SettingsHit {
                        page: p,
                        field: Some(n),
                        label,
                        page_title: page_title.clone(),
                    });
                }
                n += 1;
            }
        }
    }
    hits
}

/// ページの領域の高さ: 全ページの 1 列での高さの最大と、上限 `cap` の小さい方
pub fn area_height(page_heights: &[i16], cap: i16) -> i16 {
    page_heights.iter().copied().max().unwrap_or(0).min(cap)
}

/// スクロールの位置を、0 から (中身の高さ − 見える高さ) の範囲に収める
pub fn clamp_scroll(pos: i32, content: i32, view: i32) -> i32 {
    pos.clamp(0, (content - view).max(0))
}

/// 中身の `top`〜`bottom`(中身の上端からの位置)が見える所までの、新しいスクロールの位置。
/// すでに見えていれば `pos` のまま。`margin` は端に残す隙間。上端を優先する(見える高さに収まらないとき)
pub fn scroll_into_view(
    pos: i32,
    (content, view): (i32, i32),
    (top, bottom): (i32, i32),
    margin: i32,
) -> i32 {
    let mut p = pos;
    if bottom + margin > p + view {
        p = bottom + margin - view;
    }
    if top - margin < p {
        p = top - margin;
    }
    clamp_scroll(p, content, view)
}

/// スクロールバーの操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollRequest {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
    Top,
    Bottom,
    /// つまみを動かして、この位置へ
    To(i32),
}

/// スクロールバーの操作 `request` のあとの位置。`line` は 1 行ぶん、ページは見える高さから 1 行を引いた分
pub fn scroll_by(pos: i32, (content, view): (i32, i32), line: i32, request: ScrollRequest) -> i32 {
    let target = match request {
        ScrollRequest::LineUp => pos - line,
        ScrollRequest::LineDown => pos + line,
        ScrollRequest::PageUp => pos - (view - line).max(line),
        ScrollRequest::PageDown => pos + (view - line).max(line),
        ScrollRequest::Top => 0,
        ScrollRequest::Bottom => content,
        ScrollRequest::To(p) => p,
    };
    clamp_scroll(target, content, view)
}

/// ホイールの回転 `delta`(120 で 1 目盛り。奥へ回すと正)のあとの位置。1 目盛りで 3 行ぶん動く
pub fn wheel_scroll(pos: i32, (content, view): (i32, i32), line: i32, delta: i32) -> i32 {
    clamp_scroll(pos - delta * 3 * line / 120, content, view)
}

#[cfg(test)]
#[path = "../../../test/platform/unit/settings_search/tests.rs"]
mod tests;
