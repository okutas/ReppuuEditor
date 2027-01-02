//! アウトラインウィンドウと `Win` の接続: 開く・内容の更新(見出しツリー、ブックマーク一覧)・ウィンドウからのイベント
//! (ジャンプ、コピー、キャンセル、チェック切り替え、ブックマーク削除)。ウィンドウ本体は `platform` の `OutlineWindow` トレイト。
//! 見出し解析は `outline_ui.rs`(バックグラウンド専用スレッド)。
//!
//! 内容生成・表示文字列の決定は UI に依存しない純粋関数にまとめてある。

use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

use reppuu_config::{Id, Key, OUTLINE_SORT_APPEARANCE, OUTLINE_SORT_NAME, Value, tr};
use reppuu_core::{Heading, Outline, TextBuffer, heading_text};
use reppuu_platform::{
    DockLabels, OutlineCell, OutlineChecks, OutlineContent, OutlineEvent, OutlineItem,
    OutlineLabels, OutlineOptions, OutlineTab, tree_places,
};
use reppuu_syntax::OutlineMethod;
use reppuu_view::strings;

use crate::app::{UserEvent, Win};
use crate::config::Prefs;
use crate::edit::Notice;
use crate::outline_ui::OutlineStatus;

/// 一覧表示のために行文字列を取得する上限(バイト)。巨大な行を丸ごとコピーしない
const LIST_TEXT_MAX_BYTES: usize = 1024;
/// 空白行判定で 1 回に読むバイト数(長い行全体を読み込まない)
const BLANK_SCAN_BYTES: usize = 1024;
/// 一覧・コピーで除去する行頭空白文字
const INDENT_CHARS: [char; 3] = [' ', '　', '\t'];
/// コピー時の改行コード
const COPY_EOL: &str = "\r\n";

/// ウィンドウに現在表示しているビュー
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OutlineView {
    /// 見出しツリー
    #[default]
    Tree,
    /// ブックマーク一覧
    Bookmarks,
    /// ファイルツリー
    FileTree,
}

impl OutlineView {
    /// ウィンドウ上部のタブ
    fn tab(self) -> OutlineTab {
        match self {
            OutlineView::Tree => OutlineTab::Outline,
            OutlineView::Bookmarks => OutlineTab::Bookmarks,
            OutlineView::FileTree => OutlineTab::FileTree,
        }
    }
}

// ---- 純粋な関数 ----

/// 設定からウィンドウのチェック状態一式を生成する
pub(crate) fn outline_checks_of(prefs: &Prefs) -> OutlineChecks {
    OutlineChecks {
        auto_close: prefs.outline_auto_close,
        focus_on_jump: prefs.outline_focus_on_jump,
        sort_by_name: prefs.outline_sort_by_name,
        ignore_blank: prefs.outline_ignore_blank,
    }
}

/// 一覧「内容」欄の表示文字列: 行頭空白を除き、`heading_text` と同じ規則で切り詰める
pub(crate) fn list_text(raw_line: &str) -> String {
    heading_text(raw_line.trim_start_matches(INDENT_CHARS))
}

/// 空白のみの文字列か(空文字列を含む。半角・全角スペースおよびタブのみ)
pub(crate) fn is_blank_text(text: &str) -> bool {
    text.chars().all(|c| INDENT_CHARS.contains(&c))
}

/// 論理行 `line` が空または空白のみか。行頭から `BLANK_SCAN_BYTES` ずつ(文字境界に揃えて)走査し、
/// 空白以外の文字が見つかった時点で打ち切る
pub(crate) fn line_is_blank(buf: &TextBuffer, line: usize) -> bool {
    let (mut pos, end) = (buf.line_start(line), buf.line_end(line));
    while pos < end {
        let aligned = buf.align_down((pos + BLANK_SCAN_BYTES).min(end));
        // 境界合わせで進まない場合(1 文字が読み込み単位より長い)は残りを一括で読む
        let to = if aligned > pos { aligned } else { end };
        if !is_blank_text(&buf.slice(pos..to)) {
            return false;
        }
        pos = to;
    }
    true
}

/// ブックマーク一覧に表示する行番号。`ignore_blank` が true なら `is_blank` が真の行を除く。
/// 行の並び(昇順)は維持する
pub(crate) fn visible_bookmark_lines(
    lines: &[usize],
    ignore_blank: bool,
    is_blank: impl Fn(usize) -> bool,
) -> Vec<usize> {
    lines
        .iter()
        .copied()
        .filter(|&line| !(ignore_blank && is_blank(line)))
        .collect()
}

/// 名前順での表示順序。`headings`(ツリーの前順)で同じ親の下にある項目を見出し文字列
/// (符号順、大文字小文字区別あり、同値時は出現順)でソートし、子ノードは親に追従させる。
/// 戻り値は表示順に並べた元の見出しインデックス。親子判定は `tree_places` と同じ(深さが飛んだら直前項目の子)
pub(crate) fn name_sort_order(headings: &[Heading]) -> Vec<usize> {
    let mut roots = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); headings.len()];
    for (i, place) in tree_places(headings.iter().map(|h| h.depth))
        .iter()
        .enumerate()
    {
        match place.parent {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    let by_text = |a: &usize, b: &usize| headings[*a].text.cmp(&headings[*b].text);
    roots.sort_by(by_text);
    for group in &mut children {
        group.sort_by(by_text);
    }
    // 親が先、子は親の直後(前順)。スタックには後で取り出す順に積む
    let mut order = Vec::with_capacity(headings.len());
    let mut stack: Vec<usize> = roots.into_iter().rev().collect();
    while let Some(i) = stack.pop() {
        order.push(i);
        stack.extend(children[i].iter().rev());
    }
    order
}

/// 見出しツリーの表示順序(表示インデックス → 元の見出しインデックス)。名前順かつ解析完了時のみ返す。
/// 出現順の場合は None(表示インデックスと元の見出しインデックスが一致)
pub(crate) fn tree_display_order(status: &OutlineStatus, sort_by_name: bool) -> Option<Vec<usize>> {
    match status {
        OutlineStatus::Ready(r) if sort_by_name => Some(name_sort_order(&r.outline.headings)),
        _ => None,
    }
}

/// 表示インデックス `shown` に対応する元の見出しインデックス。`order` は `tree_display_order` の戻り値
pub(crate) fn heading_index(order: Option<&[usize]>, shown: usize) -> Option<usize> {
    match order {
        Some(order) => order.get(shown).copied(),
        None => Some(shown),
    }
}

/// 見出しツリーの表示内容。解析状態に応じてツリーまたは通知文(「解析中...」など)を返す。
/// `order` は `tree_display_order` の戻り値(指定があればその順に並べる)
pub(crate) fn tree_content(status: &OutlineStatus, order: Option<&[usize]>) -> OutlineContent {
    match status {
        OutlineStatus::None => OutlineContent::Message(String::new()),
        OutlineStatus::WaitingForLoad => {
            OutlineContent::Message(tr(Id::OutlineWaitingLoad).to_string())
        }
        OutlineStatus::Analyzing => OutlineContent::Message(tr(Id::OutlineAnalyzing).to_string()),
        OutlineStatus::Notice(message) => OutlineContent::Message(message.clone()),
        OutlineStatus::Ready(r) => {
            let headings = &r.outline.headings;
            let item = |h: &Heading| OutlineItem {
                depth: h.depth,
                text: h.text.clone(),
            };
            OutlineContent::Tree {
                items: match order {
                    Some(order) => order
                        .iter()
                        .filter_map(|&i| headings.get(i))
                        .map(item)
                        .collect(),
                    None => headings.iter().map(item).collect(),
                },
                more: (r.outline.more > 0).then(|| strings::outline_more(r.outline.more)),
            }
        }
    }
}

/// 解析方式名から見出しツリー表示時のウィンドウタイトルを返す。`is_c` は文書拡張子が `c` か(`cpp` 方式でのみ使用)。
/// 未知の方式は `text` と同じ扱い
pub(crate) fn method_title(method: &str, is_c: bool) -> &'static str {
    tr(match OutlineMethod::from_name(method) {
        None => Id::OutlineTitleTree,
        Some(OutlineMethod::Wz) => Id::OutlineTitleWz,
        Some(OutlineMethod::Cpp) if is_c => Id::OutlineTitleC,
        Some(OutlineMethod::Cpp) => Id::OutlineTitleCpp,
        Some(OutlineMethod::Java) => Id::OutlineTitleJava,
        Some(OutlineMethod::Python) => Id::OutlineTitlePython,
        Some(OutlineMethod::Cobol) => Id::OutlineTitleCobol,
        Some(OutlineMethod::Vb) => Id::OutlineTitleVb,
        Some(OutlineMethod::Plsql) => Id::OutlineTitlePlsql,
        Some(OutlineMethod::Perl) => Id::OutlineTitlePerl,
        Some(OutlineMethod::Asm) => Id::OutlineTitleAsm,
        Some(OutlineMethod::Html) => Id::OutlineTitleHtml,
        Some(OutlineMethod::Tex) => Id::OutlineTitleTex,
        Some(OutlineMethod::Erlang) => Id::OutlineTitleErlang,
        Some(OutlineMethod::Rule) => Id::OutlineTitleRule,
    })
}

/// ツリーのコピー文字列: 深さ分のタブで字下げした見出し行の列(改行は CRLF)。
/// `order` は `tree_display_order` の戻り値(指定があれば表示順にコピーする)
pub(crate) fn outline_copy_text(outline: &Outline, order: Option<&[usize]>) -> String {
    let mut out = String::new();
    let mut push = |h: &Heading| {
        out.push_str(&"\t".repeat(h.depth));
        out.push_str(&h.text);
        out.push_str(COPY_EOL);
    };
    match order {
        Some(order) => order
            .iter()
            .filter_map(|&i| outline.headings.get(i))
            .for_each(&mut push),
        None => outline.headings.iter().for_each(&mut push),
    }
    out
}

/// 一覧のコピー文字列: 「行番号: 内容」の行の列(改行は CRLF)。`text_of` は行頭空白を含む論理行文字列を返す
pub(crate) fn bookmark_copy_text(lines: &[usize], text_of: impl Fn(usize) -> String) -> String {
    let mut out = String::new();
    for &line in lines {
        let _ = write!(out, "{}: {}", line + 1, list_text(&text_of(line)));
        out.push_str(COPY_EOL);
    }
    out
}

/// 一覧再構築後の選択行。以前の選択行 `old_selected`(旧一覧 `old_rows` 内)の論理行が
/// 新一覧 `new_rows` に残っていればその行、無ければ同じ位置(末尾超過時は最終行)を選ぶ
pub(crate) fn reselect_row(
    old_rows: &[usize],
    old_selected: Option<usize>,
    new_rows: &[usize],
) -> Option<usize> {
    let i = old_selected?;
    let line = *old_rows.get(i)?;
    new_rows
        .binary_search(&line)
        .ok()
        .or_else(|| (!new_rows.is_empty()).then(|| i.min(new_rows.len() - 1)))
}

/// ジャンプ先の行番号(総行数を超えていれば最終行に丸める)
pub(crate) fn clamp_line(line: usize, total_lines: usize) -> usize {
    line.min(total_lines.saturating_sub(1))
}

impl Win {
    /// 現在の文書タイプの方式に対応する見出しツリーのウィンドウタイトル
    pub(crate) fn outline_method_title(&self) -> String {
        let method = self
            .prefs
            .types
            .get(self.type_index())
            .map_or("", |def| def.outline.as_str());
        method_title(method, self.outline_doc_is_c()).to_string()
    }

    /// 見出しツリー表示時のウィンドウタイトル: 解析完了時はそのタイトル(ルールファイル指定を含む)、それ以外は現在の方式のタイトル
    fn outline_title(&self) -> String {
        match &self.outline {
            OutlineStatus::Ready(r) => r.title.clone(),
            _ => self.outline_method_title(),
        }
    }

    /// ウィンドウのタイトル・UI 文言(現在の言語)。`title_tree` は見出しツリーのタイトル
    fn outline_labels(title_tree: String) -> OutlineLabels {
        let text = |id| tr(id).to_string();
        OutlineLabels {
            title_tree,
            title_bookmarks: text(Id::OutlineTitleBookmarks),
            auto_close: text(Id::OutlineAutoClose),
            focus_on_jump: text(Id::OutlineFocus),
            sort: text(Id::OutlineSort),
            sort_appearance: text(Id::SettingOutlineSortAppearance),
            sort_name: text(Id::SettingOutlineSortName),
            ignore_blank: text(Id::OutlineIgnoreBlank),
            copy: text(Id::OutlineCopy),
            jump: text(Id::OutlineJump),
            cancel: text(Id::OutlineCancel),
            column_line: text(Id::OutlineColumnLine),
            column_text: text(Id::OutlineColumnText),
            menu_delete: text(Id::OutlineMenuDelete),
            menu_delete_all: text(Id::OutlineMenuDeleteAll),
            analyzing: text(Id::OutlineAnalyzing),
            title_file_tree: text(Id::FileTreeTitle),
            tab_outline: text(Id::OutlineTabOutline),
            tab_bookmarks: text(Id::OutlineTabBookmarks),
            tab_file_tree: text(Id::OutlineTabFileTree),
            settings: text(Id::FileTreeSettingsButton),
            open: text(Id::FileTreeOpenButton),
            loading: text(Id::FileTreeLoading),
            dock: DockLabels {
                tip_update: text(Id::OutlineTipUpdate),
                tip_window: text(Id::OutlineTipWindow),
                tip_close: text(Id::OutlineTipClose),
                band_update: text(Id::OutlineBandUpdate),
                band_copy: text(Id::OutlineBandCopy),
                band_window: text(Id::OutlineBandWindow),
                band_close: text(Id::OutlineBandClose),
                left: text(Id::DockLeft),
                right: text(Id::DockRight),
                top: text(Id::DockTop),
                bottom: text(Id::DockBottom),
                floating: text(Id::DockFloating),
                no_dock: text(Id::DockNoDock),
                sync: text(Id::DockSync),
                inherit_common: text(Id::DockInheritCommon),
                inherit_type: text(Id::DockInheritType),
                unify: text(Id::DockUnify),
                remember_geometry: text(Id::SettingOutlineRememberGeometry),
            },
        }
    }

    /// ウィンドウが未オープンなら開く。開けた場合は true
    pub(crate) fn ensure_outline_window(&mut self) -> bool {
        if self.outline_win.is_open() {
            return true;
        }
        // ドッキング配置ならドッキング状態で開く
        let dock_rect = self.dock_open_rect();
        let options = OutlineOptions {
            labels: Self::outline_labels(self.outline_title()),
            checks: outline_checks_of(&self.prefs),
            remember_geometry: self.prefs.outline_remember_geometry,
            dock_rect,
        };
        let (proxy, key) = (self.proxy.clone(), self.key);
        let on_event = Box::new(move |ev| {
            let _ = proxy.send_event(UserEvent::OutlineWindow(key, ev));
        });
        match self.outline_win.open(self.owner(), options, on_event) {
            Ok(()) => {
                if dock_rect.is_some() {
                    // 編集領域がドッキングウィンドウの分だけ狭くなる
                    self.after_dock_changed();
                }
                true
            }
            Err(e) => {
                self.dock.side = None;
                self.report(format!("アウトラインの窓を開けない: {e}"));
                false
            }
        }
    }

    /// ウィンドウが無ければ開き、見出しを再解析してツリーを表示する(前面表示・フォーカス移動はしない。
    /// 新規ウィンドウ作成時や他ウィンドウがドッキング配置を変更したときにドッキングウィンドウを表示する用途)
    pub(crate) fn show_outline_quiet(&mut self) {
        if !self.ensure_outline_window() {
            return;
        }
        self.set_outline_view(OutlineView::Tree);
        self.bookmark_rows = None;
        self.start_outline_analysis();
        self.refresh_outline_window();
    }

    /// F11: ウィンドウが無ければ開き、見出しを再解析してツリー表示に切り替え、前面に出す
    pub(crate) fn show_outline(&mut self) {
        self.dock_note_open();
        if !self.ensure_outline_window() {
            return;
        }
        self.set_outline_view(OutlineView::Tree);
        self.bookmark_rows = None;
        self.start_outline_analysis();
        self.refresh_outline_window();
        self.outline_win.bring_to_front();
    }

    /// アウトラインウィンドウの表示切り替え: 表示中(ドッキング中を含む)なら閉じ、非表示なら `show_outline` と同様に開く
    pub(crate) fn toggle_outline(&mut self) {
        if !self.outline_win.is_open() {
            self.show_outline();
        } else if self.outline_docked() {
            // ドッキング中は [×] ボタンで閉じたときと同じ扱い(配置上の表示フラグも解除する)
            self.dock_close_by_user();
        } else {
            self.close_outline_window();
            self.focus_main_window();
        }
    }

    /// Alt+F2: ウィンドウが無ければ開き、ブックマーク一覧に切り替えて前面に出す
    pub(crate) fn show_bookmark_list(&mut self) {
        self.dock_note_open();
        if !self.ensure_outline_window() {
            return;
        }
        self.set_outline_view(OutlineView::Bookmarks);
        self.refresh_bookmark_list();
        self.outline_win.bring_to_front();
    }

    /// 表示ビューを切り替え、ウィンドウ上部のタブ選択も合わせる
    pub(crate) fn set_outline_view(&mut self, view: OutlineView) {
        self.outline_view = view;
        self.outline_win.set_tab(view.tab());
    }

    /// 見出しツリーの内容を解析状態から更新する(ウィンドウが開いておりツリー表示中のみ)
    pub(crate) fn refresh_outline_window(&mut self) {
        if self.outline_win.is_open() && self.outline_view == OutlineView::Tree {
            // 名前順の表示順序はツリー表示時に 1 度算出して保持する(ジャンプ・コピーで参照)
            self.outline_order = tree_display_order(&self.outline, self.prefs.outline_sort_by_name);
            self.outline_win.set_tree_title(&self.outline_title());
            self.outline_win
                .set_content(tree_content(&self.outline, self.outline_order.as_deref()));
        }
    }

    /// ブックマーク一覧を再構築する(ウィンドウが開いており一覧表示中のみ)。
    /// マークの付け外し時やウィンドウが前面に出た際に呼ぶ。同じ行が残っていれば選択を維持する
    pub(crate) fn refresh_bookmark_list(&mut self) {
        if !self.outline_win.is_open() || self.outline_view != OutlineView::Bookmarks {
            return;
        }
        let buf = self.editor.doc.buffer.clone();
        let rows = Arc::new(visible_bookmark_lines(
            self.editor.bookmarks().as_slice(),
            self.prefs.outline_ignore_blank,
            |line| line_is_blank(&buf, line),
        ));
        let old_rows = self
            .bookmark_rows
            .as_deref()
            .map_or(&[][..], |v| v.as_slice());
        let select = reselect_row(old_rows, self.outline_win.selected(), &rows);
        let lines = rows.clone();
        let cell: OutlineCell = Rc::new(move |row, col| {
            let Some(&line) = lines.get(row) else {
                return String::new();
            };
            if col == 0 {
                (line + 1).to_string()
            } else {
                list_text(&buf.line_text(line, LIST_TEXT_MAX_BYTES))
            }
        });
        let count = rows.len();
        self.bookmark_rows = Some(rows);
        self.outline_win.set_content(OutlineContent::List {
            count,
            cell,
            select,
        });
    }

    /// ウィンドウを閉じる(表示状態のキャッシュも破棄する)
    pub(crate) fn close_outline_window(&mut self) {
        self.outline_win.close();
        // ドッキング状態だったなら辺情報もリセットする(配置上の表示フラグはユーザー操作で閉じたときのみ解除)
        self.dock.side = None;
        self.outline_view = OutlineView::Tree;
        self.bookmark_rows = None;
        self.outline_order = None;
        // 次回開くウィンドウにはファイルツリーの構築済み状態がないため再構築させる
        self.file_tree.forget_built();
    }

    /// 主ウィンドウにフォーカスを戻す。winit の `focus_window` は使用しない
    /// (前面化のために左 Alt の押下・解放を OS に送るため、主ウィンドウでメニューバーにフォーカスが移ってしまう)
    pub(crate) fn focus_main_window(&self) {
        self.outline_win.focus_owner(self.owner());
    }

    /// アウトラインウィンドウからのイベント処理
    pub(crate) fn on_outline_event(&mut self, ev: OutlineEvent) {
        if !self.outline_win.is_open() {
            return;
        }
        match ev {
            OutlineEvent::Jump(i) => self.outline_jump(i),
            OutlineEvent::Copy => self.outline_copy(),
            OutlineEvent::Cancel => {
                self.close_outline_window();
                self.focus_main_window();
            }
            OutlineEvent::Checks(checks) => self.outline_checks_changed(checks),
            OutlineEvent::DeleteBookmark(row) => self.outline_delete_bookmark(row),
            OutlineEvent::DeleteAllBookmarks => self.bookmark_clear(),
            OutlineEvent::Raised => self.refresh_bookmark_list(),
            OutlineEvent::ShowOutline => self.show_outline(),
            OutlineEvent::ShowBookmarks => self.show_bookmark_list(),
            OutlineEvent::ShowFileTree => self.show_file_tree(),
            OutlineEvent::FileTreeExpand(id) => self.file_tree_expand(id),
            OutlineEvent::FileTreeSettings => self.notices.push(Notice::FileTreeSettings),
            OutlineEvent::Dock(cmd) => self.dock_command(cmd),
            OutlineEvent::Undock(rect) => self.dock_float_at(rect),
            OutlineEvent::DockClose => self.dock_close_by_user(),
            OutlineEvent::FocusEditor => self.focus_main_window(),
        }
    }

    /// 項目 `i` へジャンプ: 該当行の行頭へキャレットを移動し(移動履歴に記録)、可視範囲までスクロールする。
    /// 設定に応じてウィンドウを閉じる、または主ウィンドウへフォーカスを戻す
    fn outline_jump(&mut self, i: usize) {
        let line = match self.outline_view {
            // ファイルツリーはファイルを開く(「開く(O)」と同じ経路)。閉じる・フォーカスの扱いはジャンプと同じ
            OutlineView::FileTree => {
                if self.file_tree_open(i) {
                    self.after_outline_open();
                }
                return;
            }
            OutlineView::Tree => match &self.outline {
                // 名前順のときは表示インデックスを元の見出しインデックスへ変換する
                OutlineStatus::Ready(r) => heading_index(self.outline_order.as_deref(), i)
                    .and_then(|index| r.outline.headings.get(index))
                    .map(|h| h.line),
                _ => None,
            },
            OutlineView::Bookmarks => self.bookmark_rows.as_ref().and_then(|r| r.get(i).copied()),
        };
        let Some(line) = line else {
            return;
        };
        let buf = &self.editor.doc.buffer;
        let pos = buf.line_start(clamp_line(line, buf.len_lines()));
        self.record_jump_origin();
        self.editor.set_caret(pos, false);
        self.reset_blink();
        self.ensure_caret_visible();
        self.paint_all();
        self.after_outline_open();
    }

    /// 項目を開いた(ジャンプした)後のウィンドウの扱い。ドッキング中は開いたまま使うため「自動的に閉じる」は無効
    fn after_outline_open(&mut self) {
        if self.prefs.outline_auto_close && !self.outline_docked() {
            self.close_outline_window();
            self.focus_main_window();
        } else if self.prefs.outline_focus_on_jump {
            self.focus_main_window();
        }
    }

    /// 内容をクリップボードへコピーする(ツリー: 字下げ見出し、一覧: 「行番号: 内容」)
    fn outline_copy(&mut self) {
        let text = match self.outline_view {
            // ファイルツリーは選択項目のフルパス
            OutlineView::FileTree => match self.file_tree_selected_path() {
                Some(path) => path,
                None => return,
            },
            OutlineView::Tree => match &self.outline {
                OutlineStatus::Ready(r) => {
                    outline_copy_text(&r.outline, self.outline_order.as_deref())
                }
                _ => return,
            },
            OutlineView::Bookmarks => {
                let Some(rows) = self.bookmark_rows.clone() else {
                    return;
                };
                let buf = &self.editor.doc.buffer;
                bookmark_copy_text(&rows, |line| buf.line_text(line, LIST_TEXT_MAX_BYTES))
            }
        };
        if text.is_empty() {
            return;
        }
        if let Err(e) = self.clipboard.set_text(self.owner(), &text) {
            self.notices
                .push(Notice::Error(strings::copy_failed(&e.to_string())));
        }
    }

    /// チェックまたは並び順が変更された: 設定へ反映し、設定ファイルの該当行だけを更新する(`--no-config` 時は書き込まない)。
    /// 並び順変更時は再解析せずツリーを並べ替え、空行無視変更時はブックマーク一覧を再構築する
    fn outline_checks_changed(&mut self, checks: OutlineChecks) {
        let old = outline_checks_of(&self.prefs);
        let mut changes: Vec<(Key, Value)> = Vec::new();
        if checks.auto_close != old.auto_close {
            self.prefs.outline_auto_close = checks.auto_close;
            changes.push((Key::OutlineAutoClose, Value::Bool(checks.auto_close)));
        }
        if checks.focus_on_jump != old.focus_on_jump {
            self.prefs.outline_focus_on_jump = checks.focus_on_jump;
            changes.push((Key::OutlineFocusOnJump, Value::Bool(checks.focus_on_jump)));
        }
        if checks.sort_by_name != old.sort_by_name {
            self.prefs.outline_sort_by_name = checks.sort_by_name;
            let name = if checks.sort_by_name {
                OUTLINE_SORT_NAME
            } else {
                OUTLINE_SORT_APPEARANCE
            };
            changes.push((Key::OutlineSort, Value::Text(name.to_string())));
        }
        if checks.ignore_blank != old.ignore_blank {
            self.prefs.outline_ignore_blank = checks.ignore_blank;
            changes.push((
                Key::OutlineIgnoreBlankBookmarks,
                Value::Bool(checks.ignore_blank),
            ));
        }
        self.write_outline_settings(&changes);
        if checks.sort_by_name != old.sort_by_name {
            self.refresh_outline_window();
        }
        if checks.ignore_blank != old.ignore_blank {
            self.refresh_bookmark_list();
        }
    }

    /// 「位置と大きさを記憶する」を反転して設定へ書き込む。メニューのチェックは次回ウィンドウへ状態を渡す際に反映される
    pub(crate) fn outline_toggle_remember_geometry(&mut self) {
        let on = !self.prefs.outline_remember_geometry;
        self.prefs.outline_remember_geometry = on;
        self.write_outline_settings(&[(Key::OutlineRememberGeometry, Value::Bool(on))]);
    }

    /// ウィンドウで変更された設定 `changes` を値ストアへ反映して他ウィンドウへ配布し、設定ファイルの該当行だけを更新する
    pub(crate) fn write_outline_settings(&mut self, changes: &[(Key, Value)]) {
        if changes.is_empty() {
            return;
        }
        for (key, value) in changes {
            self.settings_values.set(*key, value);
        }
        self.settings_changed();
        let loc = self.config_loc.clone();
        if let Err((path, reason)) =
            crate::settings_ui::write_changes(&*self.file_store, loc.as_ref(), changes)
        {
            self.notices
                .push(Notice::Error(strings::settings_write_failed(
                    &path, &reason,
                )));
        }
    }

    /// 一覧の行 `row` のブックマークを解除する(解除後に一覧を再構築する)
    fn outline_delete_bookmark(&mut self, row: usize) {
        let Some(line) = self
            .bookmark_rows
            .as_ref()
            .and_then(|r| r.get(row).copied())
        else {
            return;
        };
        // トグル操作のため、マークが存在するときのみ呼ぶ(無い場合に呼ぶと新規追加されてしまう)
        if self.editor.bookmarks().contains(line) {
            self.editor.bookmarks_mut().toggle(line);
        }
        self.paint_all();
        self.refresh_bookmark_list();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/outline_window_ui/tests.rs"]
mod tests;
