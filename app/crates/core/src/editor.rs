//! 編集: キャレットと選択、移動・削除・入力のコマンド、元に戻す・やり直し。
//! 文書(`Document`)を持ち、本文の書き換えはすべてここを通して履歴に記録する。
//! OS の機能(クリップボード、IME)は呼ばない。クリップボードの読み書きは呼び出し側が行い、
//! 文字列だけをやり取りする。

use std::ops::Range;

use crate::bookmarks::Bookmarks;
use crate::boxsel::{BoxJob, BoxSel, IndentOptions};
use crate::buffer::TextBuffer;
use crate::bulk::BulkEdit;
use crate::columns::{ColumnMetric, col_at, pos_at_col, pos_at_x};
use crate::diffmarks::DiffMarks;
use crate::document::Document;
use crate::eol::{self, EolKind, EolMode};
use crate::history::{Edit, EditKind, EolRewrite, History, Rewrite, SaveMark, Selection};
use crate::jumps::{JumpHistory, TrackedPositions};
use crate::lineplan::LineOp;
use crate::modlines::ModifiedLines;
use crate::multicursor::{TextCursor, moves_every_cursor};
use crate::nav;
use crate::para;
use crate::track::{clamp_positions, shift_position, shift_positions};
use crate::wrap::{LineChange, RowLayout, RowRef, WrapSpec};
use crate::wraprules::WrapRules;

/// キャレットを動かす単位
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveKind {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
    WordLeft,
    WordRight,
    /// 2 行ごとの上下
    Up2,
    Down2,
    /// ウィンドウ高さの半分の行数だけ動く
    HalfPageUp,
    HalfPageDown,
    /// 前・次の段落(空の行の並びの頭)
    ParaPrev,
    ParaNext,
    /// 論理行の頭(折り返しても、改行の直後)
    LogicalLineStart,
    /// 次・前の関数リストマークの行の頭
    FuncMarkNext,
    FuncMarkPrev,
    /// 次・前の変更行のブロックの頭
    ModifiedNext,
    ModifiedPrev,
}

/// 選択のロック(範囲選択開始・矩形範囲選択開始)。ロックの間は、Shift を押さない移動でも選択が広がる
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelLock {
    /// 範囲選択
    Range,
    /// 矩形選択
    Box,
}

/// 移動のふるまいの設定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveOptions {
    /// 単語単位で移動するときに単語の両端に止まる
    pub word_both_ends: bool,
    /// 段落単位で移動するときに段落の両端に止まる
    pub para_both_ends: bool,
    /// 矩形選択移動のあと矩形ロックに入る
    pub box_lock: bool,
    /// フリーカーソル(キャレットを行の終わりより右の桁に置ける)
    pub free_cursor: bool,
}

impl Default for MoveOptions {
    fn default() -> Self {
        Self {
            word_both_ends: false,
            para_both_ends: false,
            box_lock: true,
            free_cursor: false,
        }
    }
}

/// 文字の入力のふるまいの設定
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditOptions {
    /// 上書きモードで、改行を置き換えない
    pub overwrite_keep_eol: bool,
    /// 矩形選択に文字を入力したとき、矩形の中身を先に消す
    pub box_input_deletes: bool,
    /// 上書きモードで全角を半角で置き換えた際、桁差分の半角空白を補う
    pub overwrite_fill_space: bool,
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            overwrite_keep_eol: true,
            box_input_deletes: false,
            overwrite_fill_space: false,
        }
    }
}

/// 桁の数え方が無いとき(矩形でない入力)の簡易の幅: 半角(ASCII)は 1、ほかは 2
struct HalfFullWidth;

impl ColumnMetric for HalfFullWidth {
    fn measure(&self, grapheme: &str, _col: u32) -> (u32, bool) {
        (if grapheme.is_ascii() { 1 } else { 2 }, false)
    }
}

/// 上書きで `typed` が `replaced` を置き換える際、桁揃えのために補う半角空白の数。
/// 置換対象にタブが含まれる場合や、入力文字の幅が同等以上の場合は 0。`start_col` は置換開始桁
fn fill_spaces(typed: &str, replaced: &str, start_col: u32, metric: &dyn ColumnMetric) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    if replaced.contains('\t') {
        return 0;
    }
    let width = |s: &str| {
        let mut col = start_col;
        for g in s.graphemes(true) {
            col += metric.measure(g, col).0;
        }
        col - start_col
    };
    width(replaced).saturating_sub(width(typed)) as usize
}

/// エディタのコマンド(キー → コマンドID → 実行)。
/// クリップボードやスクロールなど、文書の外の機能を使うコマンドは app が扱う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// キャレットを動かす。`extend` なら選択を広げる(Shift)
    Move {
        kind: MoveKind,
        extend: bool,
    },
    SelectAll,
    /// 範囲選択開始(`boxed` なら矩形範囲選択開始)。選択のロックの入り・切り
    BeginSelect {
        boxed: bool,
    },
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    Newline,
    Tab,
    ToggleOverwrite,
    Undo,
    Redo,
    /// 矩形を選びながら動く(Alt+移動キー)
    BoxMove(MoveKind),
    /// 2 行以上の選択の字下げ。`space` なら SPACE インデント(半角空白)、そうでなければ TAB インデント。
    /// `reverse` なら逆字下げ(Shift+Tab・Shift+Space)。矩形選択のときは、Tab・Space は左の桁への入力、
    /// 逆字下げは何もしない
    Indent {
        space: bool,
        reverse: bool,
    },
}

impl Command {
    /// 文書を書き換えるコマンドか(読み込み中は受け付けない)
    pub fn is_edit(&self) -> bool {
        matches!(
            self,
            Command::Backspace
                | Command::Delete
                | Command::DeleteWordLeft
                | Command::DeleteWordRight
                | Command::Newline
                | Command::Tab
                | Command::Indent { .. }
                | Command::Undo
                | Command::Redo
        )
    }
}

/// コマンドの実行に必要な、文書の外の情報
pub struct ExecCtx<'a> {
    pub columns: &'a dyn ColumnMetric,
    /// PageUp/PageDown で動く行数(折り返しているときは表示行の数)
    pub page_rows: usize,
    /// 折り返しの指定。折り返しているとき、↑↓・Home・End・PageUp/PageDown は表示行で動く
    pub wrap: WrapSpec,
}

/// Undo の上限を超える操作。確認(「この操作は元に戻せません」)を得てから `Editor::force` で実行する
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingOp {
    Command(Command),
    /// 選択範囲の削除(Delete、Backspace など)。クリップボードは触らない
    DeleteSelection,
    /// 選択範囲の切り取り。`Editor` は削除だけを行い、クリップボードへのコピーは app が行う
    /// (app の切り取りからだけ作る)
    Cut,
    Paste(String),
    /// 改行をそろえない貼り付け
    PasteRaw(String),
    /// 行単位コピー文字列の貼り付け(キャレット行の前に挿入する。改行処理済みのもの)
    PasteLine(String),
    /// 選択が無いときの切り取りで、キャレットの論理行を消す(コピーは app が済ませる)
    CaretLineDelete,
    Type(String),
    Commit(String),
    /// 矩形の操作(文字を各行に入れる、矩形貼り付け)
    Box(BoxJob),
    /// 行の操作・整形・変換
    Line(LineOp),
}

/// `Editor::convert_eols` の結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EolConvert {
    /// 書き換える改行が無かった
    Unchanged,
    /// 書き換えた
    Converted,
    /// 元に戻すの記録が上限を超える。確認(「この操作は元に戻せません」)が要る
    NeedsConfirm,
}

/// コマンドの実行結果
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// 本文を書き換えた
    pub edited: bool,
    /// キャレット・選択が変わった(書き換えを含む)
    pub moved: bool,
    /// 書き換えた最初の位置(書き換え後の本文での位置)
    pub edit_start: Option<usize>,
    /// 実行前に確認が要る
    pub confirm: Option<PendingOp>,
    /// 編集による論理行の変化(表示行数テーブルの差分更新用)
    pub lines: LineChange,
    /// 貼り付けで入れる量が多すぎて、何もしなかった(複数カーソルの貼り付け)
    pub too_large: bool,
}

impl Outcome {
    fn moved(moved: bool) -> Self {
        Self {
            moved,
            ..Self::default()
        }
    }

    pub(crate) fn confirm(op: PendingOp) -> Self {
        Self {
            confirm: Some(op),
            ..Self::default()
        }
    }

    pub(crate) fn too_large() -> Self {
        Self {
            too_large: true,
            ..Self::default()
        }
    }

    /// 続けて行った 2 つの書き換えの結果を 1 つにする(行の変わり方は、どちらかが変えていれば全体)
    fn joined(self, next: Outcome) -> Outcome {
        let lines = if self.lines == LineChange::None && next.lines == LineChange::None {
            LineChange::None
        } else {
            LineChange::All
        };
        Outcome {
            edited: self.edited || next.edited,
            moved: self.moved || next.moved,
            edit_start: match (self.edit_start, next.edit_start) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            confirm: None,
            lines,
            too_large: false,
        }
    }
}

/// フリーカーソルの桁上限(折り返し時はウィンドウ右端まで)
fn free_max(ctx: &ExecCtx) -> u32 {
    ctx.wrap.width().unwrap_or(crate::wrap::WRAP_MAX_COLS * 100)
}

/// 上下に動く移動の、動く行数(上が負)。上下の移動でなければ None
pub(crate) fn vertical_delta(kind: MoveKind, page_rows: usize) -> Option<i64> {
    let page = page_rows.max(1) as i64;
    Some(match kind {
        MoveKind::Up => -1,
        MoveKind::Down => 1,
        MoveKind::Up2 => -2,
        MoveKind::Down2 => 2,
        MoveKind::PageUp => -page,
        MoveKind::PageDown => page,
        MoveKind::HalfPageUp => -(page / 2).max(1),
        MoveKind::HalfPageDown => (page / 2).max(1),
        _ => return None,
    })
}

/// 貼り付ける文字列の改行(CRLF・LF・CR のどれも)を、入力改行コードにそろえる
pub fn normalize_eol(text: &str, eol: EolKind) -> String {
    eol::normalize(text, eol)
}

/// `normalize_eol` の、改行の範囲の指定つき(`Unicode` なら NEL・LS・PS も入力改行コードにそろえる)
pub fn normalize_eol_with(text: &str, eol: EolKind, mode: EolMode) -> String {
    eol::normalize_with(text, eol, mode)
}

/// クリップボードへ出す文字列の改行は CRLF にする(Windows の慣習。CR だけの改行も CRLF にする)
///
/// あわせて、往復しない SJIS の符号(U+100000 + 符号に置いた文字)は本来の文字にして渡す。
/// 退避した文字は、そのまま渡す
pub fn to_clipboard_eol(text: &str) -> String {
    clipboard_chars(normalize_eol(text, EolKind::Crlf))
}

/// `to_clipboard_eol` の、改行の範囲の指定つき(`Unicode` なら NEL・LS・PS も CRLF にする)
pub fn to_clipboard_eol_with(text: &str, mode: EolMode) -> String {
    clipboard_chars(normalize_eol_with(text, EolKind::Crlf, mode))
}

/// クリップボードへ出す文字列の、往復しない SJIS の符号(U+100000 + 符号に置いた文字)を本来の文字に戻す。
/// 改行は変えない。退避した文字は、そのまま渡す
pub fn clipboard_chars(text: String) -> String {
    // U+100000 以上の文字は UTF-8 で F4 から始まる。無ければ変換は要らない
    if !text.as_bytes().contains(&0xF4) {
        return text;
    }
    text.chars().map(reppuu_encoding::base_char).collect()
}

/// 今のペインでないペインのキャレット・選択と、それに付く状態。
/// 今のペインの分は `Editor` の各欄にあり、ペインを替えるときに入れ替える
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneSel {
    pub sel: Selection,
    /// 上下の移動で保つ桁
    pub desired_col: Option<u32>,
    /// キャレットが表示行の境目にあるとき、前の表示行の終わりに描くか
    pub caret_upstream: bool,
    /// 矩形選択
    pub boxsel: Option<BoxSel>,
    /// 選択のロック
    pub lock: Option<SelLock>,
    /// フリーカーソル: キャレットが行の終わりより右にあるときの、表示行の中の桁
    pub free_col: Option<u32>,
}

pub struct Editor {
    pub doc: Document,
    pub(crate) sel: Selection,
    /// 上下の移動で保つ桁(希望の桁。折り返しているときは表示行の中の桁)
    pub(crate) desired_col: Option<u32>,
    /// キャレットが表示行の境目にあるとき、前の表示行の終わりに描く(End・クリック・↑↓で終わりに着いたとき)
    pub(crate) caret_upstream: bool,
    /// 主なカーソル(上の 3 つの欄)のほかのカーソル(位置の順。互いに重ならない)。カーソルが 1 つなら空
    pub(crate) extras: Vec<TextCursor>,
    pub(crate) overwrite: bool,
    pub(crate) history: History,
    /// すべて置換の最中(本文を書き換える操作を受け付けない。読み込み中と同じ扱い)
    busy: bool,
    /// ビューモード(本文を書き換える操作を受け付けない。検索・コピー・移動はできるので、`busy` とは別に持つ)
    read_only: bool,
    /// 矩形選択(あれば、`sel` はその 2 つの角の位置)
    pub(crate) boxsel: Option<BoxSel>,
    /// 字下げ・自動インデントの設定
    pub(crate) indent: IndentOptions,
    /// 折り返しルール(折り返し時の表示行移動・矩形選択・行操作で使用する)
    pub(crate) wrap_rules: WrapRules,
    /// ブックマーク(論理行マーク)。編集のたびに追従更新する
    bookmarks: Bookmarks,
    /// 変更行マーク(開いた後に編集した論理行)。編集のたびに追従更新する
    modified_lines: ModifiedLines,
    /// 関数リストマーク(アウトライン解析の見出し論理行)。編集のたびに追従更新する
    func_marks: Bookmarks,
    /// 差分マーク(比較結果の論理行マーク)。編集のたびに追従更新する
    diff_marks: DiffMarks,
    /// 差分表示中か(マーク欄を表示するか)。編集でマークがすべて消えても全解除まで true のまま
    diff_shown: bool,
    /// 選択のロック
    pub(crate) lock: Option<SelLock>,
    /// フリーカーソルの桁(キャレットの位置は行の終わりのまま、画面と入力だけがこの桁になる)
    pub(crate) free_col: Option<u32>,
    /// スマートインデントのために app が渡した、ある行の頭の状態(行の番号と状態)
    pub(crate) line_head: Option<(usize, crate::smartindent::LineHead)>,
    /// 移動のふるまいの設定
    moves: MoveOptions,
    /// 文字の入力のふるまいの設定
    pub(crate) edits: EditOptions,
    /// 移動履歴と検索開始位置(本文のバイト位置)。編集のたびに追従更新する
    positions: TrackedPositions,
    /// 非アクティブペインのキャレット・選択。編集のたびに追従更新する
    others: Vec<PaneSel>,
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            sel: Selection::at(0),
            desired_col: None,
            caret_upstream: false,
            extras: Vec::new(),
            overwrite: false,
            history: History::default(),
            busy: false,
            read_only: false,
            boxsel: None,
            indent: IndentOptions::default(),
            wrap_rules: WrapRules::CURRENT,
            bookmarks: Bookmarks::new(),
            modified_lines: ModifiedLines::new(),
            func_marks: Bookmarks::new(),
            diff_marks: DiffMarks::new(),
            diff_shown: false,
            lock: None,
            free_col: None,
            line_head: None,
            moves: MoveOptions::default(),
            edits: EditOptions::default(),
            positions: TrackedPositions::default(),
            others: Vec::new(),
        }
    }

    // ---- ペイン ----

    /// 今のペインのキャレット・選択と、それに付く状態
    pub fn pane_sel(&self) -> PaneSel {
        PaneSel {
            sel: self.sel,
            desired_col: self.desired_col,
            caret_upstream: self.caret_upstream,
            boxsel: self.boxsel,
            lock: self.lock,
            free_col: self.free_col,
        }
    }

    /// 非アクティブペインの一覧(追加順)
    pub fn other_panes(&self) -> &[PaneSel] {
        &self.others
    }

    /// 今のペイン以外のペインの数
    pub fn other_pane_count(&self) -> usize {
        self.others.len()
    }

    /// 今のペイン以外のペインを `count` 個にして、すべて今のペインのキャレット・選択にそろえる
    /// (文書を替えて `Editor` を作り直したあと、分割を保つため)
    pub fn reset_other_panes(&mut self, count: usize) {
        let here = self.pane_sel();
        self.others = vec![here; count];
    }

    /// 全ペインのキャレット・選択を一括で置き換える
    /// (分割方式の変更時・アクティブペイン切替時・再読み込み後の位置復元時)
    pub fn set_panes(&mut self, current: PaneSel, others: Vec<PaneSel>) {
        self.collapse_cursors();
        self.sel = current.sel;
        self.desired_col = current.desired_col;
        self.caret_upstream = current.caret_upstream;
        self.boxsel = current.boxsel;
        self.lock = current.lock;
        self.free_col = current.free_col;
        self.others = others;
    }

    /// 移動履歴
    pub fn jump_history(&self) -> &JumpHistory {
        &self.positions.jumps
    }

    /// 移動履歴に位置 `pos` を記録する。書き換えで位置を直すので、本文を書き換える前に記録すること
    pub fn record_jump(&mut self, pos: usize) {
        self.positions.jumps.record(pos);
    }

    /// 移動履歴を一つ前(`forward` なら次)へ進めて、キャレットをそこへ移す(選択は外す)。行けなければ false
    pub fn move_in_jump_history(&mut self, forward: bool) -> bool {
        let target = if forward {
            self.positions.jumps.next()
        } else {
            self.positions.jumps.prev(self.sel.caret)
        };
        match target {
            Some(pos) => {
                self.jump_to(pos);
                true
            }
            None => false,
        }
    }

    /// 検索開始位置(検索・置換のパネルを開いてから最初に検索したときのキャレットの位置)
    pub fn search_start(&self) -> Option<usize> {
        self.positions.search_start
    }

    pub fn set_search_start(&mut self, pos: Option<usize>) {
        self.positions.search_start = pos;
    }

    /// キャレットを `pos` に移す(選択は外す)。本文の長さで切り、文字の境目に合わせる
    /// (CRLF の間、結合文字など書記素の途中には置かない。途中なら、その書記素の先頭へ寄せる)
    pub fn jump_to(&mut self, pos: usize) {
        let buf = &self.doc.buffer;
        let pos = buf.skip_crlf_middle(buf.align_down(pos.min(buf.len_bytes())));
        // `prev_boundary` は `pos` の前の書記素の先頭。そこから次の境目が `pos` を越えるなら、`pos` は書記素の途中
        let before = nav::prev_boundary(buf, pos);
        let pos = if nav::next_boundary(buf, before) > pos {
            before
        } else {
            pos
        };
        self.set_caret(pos, false);
    }

    pub fn bookmarks(&self) -> &Bookmarks {
        &self.bookmarks
    }

    pub fn bookmarks_mut(&mut self) -> &mut Bookmarks {
        &mut self.bookmarks
    }

    /// 変更した論理行の範囲(昇順、両端を含む)
    pub fn modified_lines(&self) -> &[(usize, usize)] {
        self.modified_lines.as_slice()
    }

    /// 差分の印
    pub fn diff_marks(&self) -> &DiffMarks {
        &self.diff_marks
    }

    /// 差分を表示しているか(印の欄を出すか)
    pub fn diff_shown(&self) -> bool {
        self.diff_shown
    }

    /// 比較結果のマークへ置き換える(既存マークはすべて破棄する)。マークが 0 件なら差分表示状態を解除する
    pub fn set_diff_marks(&mut self, marks: DiffMarks) {
        self.diff_shown = !marks.is_empty();
        self.diff_marks = marks;
    }

    /// 差分表示の全解除: 印をすべて消し、差分を表示していない形に戻す
    pub fn clear_diff_marks(&mut self) {
        self.diff_marks.clear();
        self.diff_shown = false;
    }

    /// 関数リストマークの論理行
    pub fn func_marks(&self) -> &Bookmarks {
        &self.func_marks
    }

    /// 関数リストマークを入れ替える(アウトライン解析の結果が届いたとき)
    pub fn set_func_marks(&mut self, marks: Bookmarks) {
        self.func_marks = marks;
    }

    /// 移動のふるまいの設定を替える
    pub fn set_move_options(&mut self, o: MoveOptions) {
        self.moves = o;
        if !o.free_cursor {
            self.free_col = None;
        }
    }

    /// 文字の入力のふるまいの設定を替える
    pub fn set_edit_options(&mut self, o: EditOptions) {
        self.edits = o;
    }

    /// 折り返しルールを変更する(表示行数テーブルのルールと一致させる)
    pub fn set_wrap_rules(&mut self, rules: WrapRules) {
        self.wrap_rules = rules;
    }

    /// 今の折り返しの決まり
    pub fn wrap_rules(&self) -> &WrapRules {
        &self.wrap_rules
    }

    /// 選択のロック
    pub fn lock(&self) -> Option<SelLock> {
        self.lock
    }

    /// 選択のロックを解く(選択は残す)。解いたら true
    pub fn release_lock(&mut self) -> bool {
        self.lock.take().is_some()
    }

    /// Esc: カーソルが 2 つ以上なら、主なカーソルだけに戻す(選択は残す)。
    /// そうでなければ、ロックを解き、選択を外してキャレットだけにする。何か変わったら true
    pub fn release_selection(&mut self) -> bool {
        if self.collapse_cursors() {
            return true;
        }
        let had_lock = self.lock.take().is_some();
        let had_box = self.boxsel.take().is_some();
        let had_sel = !self.sel.is_empty();
        self.sel.anchor = self.sel.caret;
        self.desired_col = None;
        self.history.break_group();
        had_lock || had_box || had_sel
    }

    /// 範囲選択開始(`boxed` なら矩形範囲選択開始)。ロック中なら解く(選択は残す)
    fn toggle_lock(&mut self, boxed: bool, ctx: &ExecCtx) -> Outcome {
        self.collapse_cursors();
        self.history.break_group();
        let want = if boxed { SelLock::Box } else { SelLock::Range };
        if self.lock == Some(want) {
            self.lock = None;
            return Outcome::moved(true);
        }
        self.lock = Some(want);
        if boxed {
            // 矩形は今のキャレットの角から始める(広げる起点)
            if self.boxsel.is_none() {
                let layout = RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap)
                    .with_rules(&self.wrap_rules);
                let (row, col) = layout.locate(self.sel.caret, self.caret_upstream);
                let p = crate::boxsel::BoxPos { row, col };
                self.boxsel = Some(BoxSel {
                    anchor: p,
                    caret: p,
                });
            }
        } else {
            self.boxsel = None;
        }
        Outcome::moved(true)
    }

    /// ブックマークを丸ごと入れ替える(文字コード指定の再読み込みで既存マークを引き継ぐ場合)
    pub fn set_bookmarks(&mut self, bookmarks: Bookmarks) {
        self.bookmarks = bookmarks;
    }

    /// すべて置換実行中フラグを設定する。true の間は `editable()` が false
    /// (編集のコマンド・入力・貼り付け・IME の確定・切り取り・元に戻す・やり直しを受け付けない)
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// ビューモードフラグを設定する。true の間は `editable()` が false
    /// (編集コマンド・入力・貼り付け・IME 確定・切り取り・Undo・Redo を黙って無視する)。
    /// ビューモードは文書ではなくウィンドウの状態なので app が保持する。文書切替で `Editor` を再生成するたびに再設定する
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub fn selection(&self) -> Selection {
        self.sel
    }

    pub fn caret(&self) -> usize {
        self.sel.caret
    }

    /// キャレットが表示行の境目にあるとき、前の表示行の終わりに描くか
    pub fn caret_upstream(&self) -> bool {
        self.caret_upstream
    }

    pub fn is_overwrite(&self) -> bool {
        self.overwrite
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// これから `end_history_chain` までの編集を、まとめて 1 回の元に戻す・やり直しにする
    pub fn begin_history_chain(&mut self) {
        self.history.begin_chain();
    }

    /// 編集のまとめを終える
    pub fn end_history_chain(&mut self) {
        self.history.end_chain();
    }

    /// 編集のまとめの間か(文書を替えて `Editor` を作り直すと、まとめは切れる)
    pub fn history_chain_active(&self) -> bool {
        self.history.in_chain()
    }

    /// 読み込み中・すべて置換の最中・ビューモードは編集を受け付けない
    pub fn editable(&self) -> bool {
        !self.doc.is_loading() && !self.busy && !self.read_only
    }

    /// 今の状態を保存した状態とする(保存中でない場合。保存は `begin_save` と `finish_save`)
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
        self.doc.modified = false;
    }

    /// 保存を開始する(バックグラウンドスレッドへ渡すスナップショットと同一時点)。以降の入力を直前の編集へマージしないよう区切る
    pub fn begin_save(&mut self) -> (TextBuffer, SaveMark) {
        let mark = self.history.begin_save();
        (self.doc.buffer.clone(), mark)
    }

    /// 保存完了を記録し、書き出し時点を「保存済み」とする。保存中に編集があれば「変更あり」のまま。
    /// 保存中に履歴を破棄した(元に戻せない操作を行った)などでその時点に戻れない場合は false
    pub fn finish_save(&mut self, mark: SaveMark) -> bool {
        let ok = self.history.finish_save(mark);
        self.doc.modified = self.history.is_modified();
        ok
    }

    /// 現在の本文を未保存の変更として扱う(復元した文書)。Undo 履歴は空であり、どの時点に戻っても「保存済み」にはならない
    pub fn mark_unsaved(&mut self) {
        self.history.clear();
        self.doc.modified = true;
    }

    /// 保存を中止した、または失敗した
    pub fn abort_save(&mut self) {
        self.history.abort_save();
    }

    /// 選択範囲の文字列
    pub fn selected_text(&self) -> String {
        self.doc.buffer.slice(self.sel.start()..self.sel.end())
    }

    fn len(&self) -> usize {
        self.doc.buffer.len_bytes()
    }

    pub(crate) fn line_of(&self, pos: usize) -> usize {
        self.doc.buffer.line_of(pos)
    }

    /// キャレットの (行, 桁)(どちらも0から)
    pub fn caret_line_col(&self, columns: &dyn ColumnMetric) -> (usize, u32) {
        let line = self.line_of(self.sel.caret);
        (
            line,
            self.free_col
                .unwrap_or_else(|| col_at(&self.doc.buffer, columns, line, self.sel.caret)),
        )
    }

    // ---- 位置の設定(マウス) ----

    /// キャレットを `pos` に置く。`extend` なら選択を広げる(起点はそのまま)
    pub fn set_caret(&mut self, pos: usize, extend: bool) {
        self.set_caret_at(pos, extend, false);
    }

    /// `set_caret` の、表示行の境目での向きも指定する版(折り返しているとき、マウスで表示行の終わりをクリックした)
    pub fn set_caret_at(&mut self, pos: usize, extend: bool, upstream: bool) {
        let pos = self.doc.buffer.align_down(pos.min(self.len()));
        self.collapse_cursors();
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        self.sel.caret = pos;
        if !extend {
            self.sel.anchor = pos;
        }
        self.desired_col = None;
        self.caret_upstream = upstream;
        self.history.break_group();
    }

    /// `pos` にある単語を選ぶ(ダブルクリック)
    pub fn select_word(&mut self, pos: usize) {
        let (a, b) = nav::word_range_at(&self.doc.buffer, pos);
        self.collapse_cursors();
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        self.sel = Selection {
            anchor: a,
            caret: b,
        };
        self.desired_col = None;
        self.caret_upstream = false;
        self.history.break_group();
    }

    /// 起点 `anchor`・キャレット `caret` の選択にする(トリプル・クアドラプルクリック、行番号の欄)
    pub fn select_range(&mut self, anchor: usize, caret: usize) -> Outcome {
        let before = (self.sel, self.boxsel, self.lock, self.free_col);
        let len = self.len();
        let collapsed = self.collapse_cursors();
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        self.sel = Selection {
            anchor: self.doc.buffer.align_down(anchor.min(len)),
            caret: self.doc.buffer.align_down(caret.min(len)),
        };
        self.desired_col = None;
        self.caret_upstream = false;
        self.history.break_group();
        Outcome::moved(collapsed || (self.sel, self.boxsel, self.lock, self.free_col) != before)
    }

    /// 論理行 `line` の範囲 (頭, 次の行の頭)。最後の行は文書の終わりまで
    pub fn line_span(&self, line: usize) -> (usize, usize) {
        let buf = &self.doc.buffer;
        let line = line.min(buf.len_lines() - 1);
        let end = if line + 1 >= buf.len_lines() {
            buf.len_bytes()
        } else {
            buf.line_start(line + 1)
        };
        (buf.line_start(line), end)
    }

    /// 論理行 `from` から `to` までを、行の単位で選ぶ(トリプルクリックのドラッグ)
    pub fn select_lines(&mut self, from: usize, to: usize) -> Outcome {
        let (anchor, caret) = self.line_drag_range(from, to);
        self.select_range(anchor, caret)
    }

    /// 論理行 `from` から `to` までを行の単位で選ぶときの (起点, キャレット)。
    /// `to` が下(同じ行を含む)なら `from` の頭から `to` の次の行の頭まで、上なら逆向き
    pub fn line_drag_range(&self, from: usize, to: usize) -> (usize, usize) {
        let (fs, fe) = self.line_span(from);
        let (ts, te) = self.line_span(to);
        if to >= from { (fs, te) } else { (fe, ts) }
    }

    /// 表示行 `r` の範囲 (頭, 次の表示行頭)。論理行末の表示行は、次の論理行の頭(最終行は文書末)まで
    pub fn row_span(&self, ctx: &ExecCtx, r: RowRef) -> (usize, usize) {
        let buf = &self.doc.buffer;
        let layout = RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let range = layout.row_range(r);
        let end = if layout.is_last_row(r) {
            self.line_span(r.line).1
        } else {
            range.end
        };
        (range.start, end)
    }

    /// 行番号の欄の選択: 表示行 `first` から `last` までを、表示行の単位で選ぶ。
    /// `base` があれば(Shift)、その位置から `last` の行まで(下の行なら行の終わり、上の行なら行の頭まで)
    pub fn select_rows(
        &mut self,
        ctx: &ExecCtx,
        first: RowRef,
        last: RowRef,
        base: Option<usize>,
    ) -> Outcome {
        let (fs, fe) = self.row_span(ctx, first);
        let (ls, le) = self.row_span(ctx, last);
        let (anchor, caret) = match base {
            Some(b) if ls >= b => (b, le),
            Some(b) => (b, ls),
            None if last >= first => (fs, le),
            None => (fe, ls),
        };
        self.select_range(anchor, caret)
    }

    /// 行 `line` の桁(小数)にある位置。マウスの位置から求める
    pub fn pos_at_x(&self, columns: &dyn ColumnMetric, line: usize, x_cols: f64) -> usize {
        let line = line.min(self.doc.buffer.len_lines() - 1);
        pos_at_x(&self.doc.buffer, columns, line, x_cols.max(0.0), true)
    }

    // ---- コマンド ----

    /// コマンドを実行する。Undo の上限を超える操作は、実行せずに確認を求める
    pub fn execute(&mut self, cmd: Command, ctx: &ExecCtx) -> Outcome {
        self.execute_inner(cmd, ctx, false)
    }

    /// 確認を得た操作を実行する。元に戻せないので、履歴は捨てる
    pub fn force(&mut self, op: PendingOp, ctx: &ExecCtx) -> Outcome {
        match op {
            PendingOp::Command(c) => self.execute_inner(c, ctx, true),
            PendingOp::DeleteSelection | PendingOp::Cut => {
                if self.boxsel.is_some() {
                    self.box_delete(ctx, true, Command::Delete)
                } else {
                    self.delete_selection(true)
                }
            }
            PendingOp::Paste(t) => self.paste_inner(&t, true, Some(ctx), true),
            PendingOp::PasteRaw(t) => self.paste_inner(&t, true, Some(ctx), false),
            PendingOp::PasteLine(t) => self.paste_line(&t, true).unwrap_or_default(),
            PendingOp::Line(op) => self.line_op(&op, ctx, true),
            PendingOp::CaretLineDelete => self.delete_caret_line(ctx, true),

            PendingOp::Type(t) => self.type_inner(&t, EditKind::Typing, true, Some(ctx)),
            PendingOp::Commit(t) => self.type_inner(&t, EditKind::Other, true, Some(ctx)),
            PendingOp::Box(BoxJob::Insert(t)) => self.box_insert(&t, ctx, true),
            PendingOp::Box(BoxJob::PasteBox(t)) => self.paste_box(&t, ctx, true),
        }
    }

    fn execute_inner(&mut self, cmd: Command, ctx: &ExecCtx, force: bool) -> Outcome {
        if cmd.is_edit() && !self.editable() {
            return Outcome::default();
        }
        // カーソルが 2 つ以上のとき: 移動・削除・改行・Tab はすべてのカーソルで行い、元に戻す・やり直しと
        // 挿入・上書きの切り替えはそのまま行う。ほかは、主なカーソルだけに戻してから行う
        if !self.extras.is_empty() {
            match cmd {
                Command::Move { kind, extend } if moves_every_cursor(kind) => {
                    return self.move_cursors(kind, extend, ctx);
                }
                Command::Backspace
                | Command::Delete
                | Command::DeleteWordLeft
                | Command::DeleteWordRight => return self.delete_at_cursors(cmd, force),
                Command::Newline => return self.newline_at_cursors(force),
                Command::Tab => {
                    // 2 行以上の選択があれば字下げになるので、主なカーソルだけにする
                    if !self.has_multiline_selection() {
                        return self.tab_at_cursors(ctx, force);
                    }
                    self.collapse_cursors();
                    let out = self.indent_lines(false, false, force);
                    return Outcome { moved: true, ..out };
                }
                Command::ToggleOverwrite | Command::Undo | Command::Redo => {}
                _ => {
                    self.collapse_cursors();
                    let out = self.execute_inner(cmd, ctx, force);
                    return Outcome { moved: true, ..out };
                }
            }
        }
        // 矩形選択中の削除・Enter・Tab・字下げは、矩形に対する操作にする
        if self.boxsel.is_some() {
            match cmd {
                Command::Backspace
                | Command::Delete
                | Command::DeleteWordLeft
                | Command::DeleteWordRight => return self.box_delete(ctx, force, cmd),
                Command::Newline => {
                    let at = self.boxsel.map_or(0, |_| self.box_top_left(ctx));
                    let text = self.newline_text(at);
                    return self
                        .box_replace(&text, ctx, force, || PendingOp::Command(Command::Newline));
                }
                Command::Tab
                | Command::Indent {
                    space: false,
                    reverse: false,
                } => {
                    let at = self.box_top_left(ctx);
                    let text = self.tab_text(ctx, at);
                    return self.box_insert(&text, ctx, force);
                }
                Command::Indent {
                    space: true,
                    reverse: false,
                } => {
                    return self.box_insert(" ", ctx, force);
                }
                // 矩形での逆字下げは何もしない(警告音は app が鳴らす)
                Command::Indent { reverse: true, .. } => return Outcome::default(),
                _ => {}
            }
        }
        // フリーカーソルの桁にキャレットがあるとき
        if self.free_col.is_some() && self.sel.is_empty() && self.boxsel.is_none() {
            match cmd {
                // Backspace は桁を 1 つ戻し、Delete は消すものが無い
                Command::Backspace => return self.do_move(MoveKind::Left, false, ctx),
                Command::Delete => return Outcome::default(),
                // 改行は行の終わりで行う(空白で埋めない)
                Command::Newline => self.free_col = None,
                // Tab は、その桁まで埋めてから次のタブの位置まで
                Command::Tab => {
                    let pad = self.free_pad(ctx);
                    let col = self.free_col.unwrap_or(0);
                    let tab = if self.indent.replace_tabs {
                        let w = self.indent.tab_width.max(1);
                        " ".repeat((w - col % w) as usize)
                    } else {
                        "\t".to_string()
                    };
                    return self.insert_at_selection(
                        &format!("{pad}{tab}"),
                        EditKind::Typing,
                        false,
                        force,
                    );
                }
                _ => {}
            }
        }
        match cmd {
            Command::Move { kind, extend } => self.do_move(kind, extend, ctx),
            Command::BoxMove(kind) => {
                let out = self.box_move(kind, ctx);
                // 矩形選択移動のあと、設定が有効なら矩形ロックに入る
                if self.moves.box_lock && self.lock != Some(SelLock::Box) {
                    self.lock = Some(SelLock::Box);
                    return Outcome { moved: true, ..out };
                }
                out
            }
            Command::Indent { space, reverse } => self.indent_lines(space, reverse, force),
            Command::BeginSelect { boxed } => self.toggle_lock(boxed, ctx),
            Command::SelectAll => {
                self.boxsel = None;
                self.lock = None;
                self.free_col = None;
                let n = self.len();
                let new = Selection {
                    anchor: 0,
                    caret: n,
                };
                self.history.break_group();
                self.desired_col = None;
                self.caret_upstream = false;
                let moved = self.sel != new;
                self.sel = new;
                Outcome::moved(moved)
            }
            Command::Backspace => {
                if !self.sel.is_empty() {
                    return self.delete_selection(force);
                }
                let c = self.sel.caret;
                let start = nav::prev_boundary(&self.doc.buffer, c);
                self.edit(start..c, "", EditKind::Backspace, force)
            }
            Command::Delete => {
                if !self.sel.is_empty() {
                    return self.delete_selection(force);
                }
                let c = self.sel.caret;
                let end = nav::next_boundary(&self.doc.buffer, c);
                self.edit(c..end, "", EditKind::Delete, force)
            }
            Command::DeleteWordLeft => {
                if !self.sel.is_empty() {
                    return self.delete_selection(force);
                }
                let c = self.sel.caret;
                let start = nav::word_left(&self.doc.buffer, c);
                self.edit(start..c, "", EditKind::Other, force)
            }
            Command::DeleteWordRight => {
                if !self.sel.is_empty() {
                    return self.delete_selection(force);
                }
                let c = self.sel.caret;
                let end = nav::word_right(&self.doc.buffer, c);
                self.edit(c..end, "", EditKind::Other, force)
            }
            Command::Newline => {
                // 自動インデント: 改行位置(選択があれば先頭)より前の字下げを引き継ぐ
                let pos = self.sel.start();
                let text = self.newline_text(pos);
                // 改行時に末尾の空白を削除: キャレットの直前の空白を消してから改行する(1 回の元に戻す)
                let trim = if self.indent.trim_on_newline {
                    self.blank_run_before(pos)
                } else {
                    0
                };
                if trim == 0 {
                    return self.insert_at_selection(&text, EditKind::Other, false, force);
                }
                let out = self.edit(pos - trim..self.sel.end(), &text, EditKind::Other, force);
                if out.confirm.is_some() {
                    Outcome::confirm(PendingOp::Command(Command::Newline))
                } else {
                    out
                }
            }
            Command::Tab => {
                if self.has_multiline_selection() {
                    self.indent_lines(false, false, force)
                } else {
                    let text = self.tab_text(ctx, self.sel.start());
                    self.type_inner(&text, EditKind::Typing, force, None)
                }
            }
            Command::ToggleOverwrite => {
                self.overwrite = !self.overwrite;
                // キャレットの形とステータスバーが変わるので、動いたものとして扱う
                Outcome::moved(true)
            }
            Command::Undo => self.undo(),
            Command::Redo => self.redo(),
        }
    }

    // ---- 移動 ----

    /// フリーカーソルを効かせるか(カーソルが 2 つ以上のときは、行の終わりより右へは置かない)
    fn free_cursor_active(&self) -> bool {
        self.moves.free_cursor && self.extras.is_empty()
    }

    pub(crate) fn do_move(&mut self, kind: MoveKind, extend: bool, ctx: &ExecCtx) -> Outcome {
        // 矩形のロックの間は、Shift の有無に関わらず矩形が広がる
        if self.lock == Some(SelLock::Box) {
            return self.box_move(kind, ctx);
        }
        // 範囲選択のロックの間は、Shift を押したのと同じ
        let extend = extend || self.lock == Some(SelLock::Range);
        self.history.break_group();
        // フリーカーソル: 行の終わりでの → と、行の終わりより右での ← は、桁だけを動かす
        if self.free_cursor_active()
            && matches!(kind, MoveKind::Left | MoveKind::Right)
            && (extend || self.sel.is_empty())
            && let Some(out) = self.free_horizontal(kind, ctx)
        {
            return out;
        }
        // Alt なしの移動は矩形を外す(Shift+移動なら、2 つの角を端とする普通の選択に変わる)
        let had_box = self.boxsel.take().is_some();
        let was_free = self.free_col;
        // 上下に動いたあとの、行の終わりより右の桁(フリーカーソル)
        let mut free_after: Option<u32> = None;
        let before = self.sel;
        let before_upstream = self.caret_upstream;
        let buf = &self.doc.buffer;
        let caret = self.sel.caret;
        let collapse = !extend && !self.sel.is_empty();
        let mut keep_desired = false;
        // 動いたあとのキャレットが、表示行の境目で前の表示行の終わりに描かれるか
        let mut upstream = false;
        let wrapped = ctx.wrap.is_on();
        let vdelta = vertical_delta(kind, ctx.page_rows);
        let new_caret = match kind {
            MoveKind::Left if collapse => self.sel.start(),
            MoveKind::Right if collapse => self.sel.end(),
            MoveKind::Left => nav::prev_boundary(buf, caret),
            MoveKind::Right => nav::next_boundary(buf, caret),
            MoveKind::WordLeft | MoveKind::WordRight => self.word_target(kind, caret),
            MoveKind::ParaPrev
            | MoveKind::ParaNext
            | MoveKind::FuncMarkNext
            | MoveKind::FuncMarkPrev
            | MoveKind::ModifiedNext
            | MoveKind::ModifiedPrev => self.jump_target(kind, caret).unwrap_or(caret),
            // 折り返しているときの Home・End は、表示行の先頭・終わり
            MoveKind::LineStart if wrapped => {
                let layout =
                    RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
                let (r, _) = layout.locate(caret, self.caret_upstream);
                layout.row_range(r).start
            }
            MoveKind::LineEnd if wrapped => {
                let layout =
                    RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
                let (r, _) = layout.locate(caret, self.caret_upstream);
                upstream = !layout.is_last_row(r);
                layout.row_range(r).end
            }
            MoveKind::LogicalLineStart | MoveKind::LineStart => buf.line_start(buf.line_of(caret)),
            MoveKind::LineEnd => buf.line_end(buf.line_of(caret)),
            MoveKind::DocStart => 0,
            MoveKind::DocEnd => buf.len_bytes(),
            // 折り返しているときの上下は、表示行で動く(希望の桁は表示行の中の桁)
            _ if wrapped && vdelta.is_some() => {
                keep_desired = true;
                let delta = vdelta.unwrap_or(0);
                let layout =
                    RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
                let (row, col) = layout.locate(caret, self.caret_upstream);
                let target = layout.step(row, delta);
                let start = self.free_col.unwrap_or(col);
                let col = *self.desired_col.get_or_insert(start);
                if target == row {
                    // 先頭・末尾の表示行でこれ以上動けない
                    upstream = before_upstream;
                    free_after = was_free;
                    caret
                } else {
                    let (pos, up) = layout.pos_at(target, f64::from(col), false);
                    upstream = up;
                    if self.free_cursor_active() && pos == buf.line_end(buf.line_of(pos)) {
                        let (r, c) = layout.locate(pos, up);
                        if layout.is_last_row(r) && col > c {
                            free_after = Some(col.min(free_max(ctx)));
                        }
                    }
                    pos
                }
            }
            _ => {
                keep_desired = true;
                let delta = vdelta.unwrap_or(0);
                let line = buf.line_of(caret);
                let last = buf.len_lines() - 1;
                let target = line.saturating_add_signed(delta as isize).min(last);
                let start = self
                    .free_col
                    .unwrap_or_else(|| col_at(buf, ctx.columns, line, caret));
                let col = *self.desired_col.get_or_insert(start);
                if target == line {
                    // 先頭・末尾の行でこれ以上動けない
                    free_after = was_free;
                    caret
                } else {
                    let pos = pos_at_col(buf, ctx.columns, target, col, false);
                    if self.free_cursor_active()
                        && pos == buf.line_end(target)
                        && col > col_at(buf, ctx.columns, target, pos)
                    {
                        free_after = Some(col.min(free_max(ctx)));
                    }
                    pos
                }
            }
        };
        if !keep_desired {
            self.desired_col = None;
        }
        self.sel.caret = new_caret;
        if !extend {
            self.sel.anchor = new_caret;
        }
        self.caret_upstream = upstream;
        self.free_col = free_after;
        Outcome::moved(
            self.sel != before || upstream != before_upstream || had_box || free_after != was_free,
        )
    }

    /// フリーカーソルでの ←→。行の終わりでの → は桁を 1 つ右へ、行の終わりより右での ← は桁を 1 つ左へ(行の終わりに
    /// 着いたら普通のキャレットに戻る)。それ以外は None(普通の移動)
    fn free_horizontal(&mut self, kind: MoveKind, ctx: &ExecCtx) -> Option<Outcome> {
        let buf = &self.doc.buffer;
        let caret = self.sel.caret;
        let layout = RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let (row, col) = layout.locate(caret, self.caret_upstream);
        let new = match (kind, self.free_col) {
            (MoveKind::Left, Some(fc)) => {
                let n = fc - 1;
                (n > col).then_some(n)
            }
            (MoveKind::Right, free)
                if caret == buf.line_end(buf.line_of(caret)) && layout.is_last_row(row) =>
            {
                let n = free.unwrap_or(col);
                if n >= free_max(ctx) {
                    return Some(Outcome::moved(false));
                }
                Some(n + 1)
            }
            _ => return None,
        };
        self.boxsel = None;
        self.free_col = new;
        self.desired_col = None;
        Some(Outcome::moved(true))
    }

    /// フリーカーソルの桁を置く(クリック)。キャレットが行の終わりにあり、`x_cols`(クリックした桁)が
    /// 表示行の終わりの桁より右なら、その桁。それ以外は None
    pub fn free_col_at(&self, ctx: &ExecCtx, x_cols: f64) -> Option<u32> {
        if !self.free_cursor_active() {
            return None;
        }
        let buf = &self.doc.buffer;
        let caret = self.sel.caret;
        if caret != buf.line_end(buf.line_of(caret)) {
            return None;
        }
        let layout = RowLayout::new(buf, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let (row, col) = layout.locate(caret, self.caret_upstream);
        let want = x_cols.round().clamp(0.0, f64::from(free_max(ctx))) as u32;
        (layout.is_last_row(row) && want > col).then_some(want)
    }

    /// フリーカーソルの桁を置く・外す(クリックのあと)
    pub fn set_free_col(&mut self, col: Option<u32>) {
        let active = self.free_cursor_active();
        self.free_col = col.filter(|_| active);
    }

    /// 行の終わりより右の桁にキャレットがあるときの桁(無ければ None)
    pub fn free_col(&self) -> Option<u32> {
        self.free_col
    }

    /// フリーカーソルの桁まで、行の終わりから半角空白で埋める文字列(桁が無い・選択があるときは空)
    fn free_pad(&self, ctx: &ExecCtx) -> String {
        let Some(fc) = self.free_col else {
            return String::new();
        };
        if !self.sel.is_empty() || self.boxsel.is_some() {
            return String::new();
        }
        let layout =
            RowLayout::new(&self.doc.buffer, ctx.columns, ctx.wrap).with_rules(&self.wrap_rules);
        let (_, col) = layout.locate(self.sel.caret, self.caret_upstream);
        " ".repeat(fc.saturating_sub(col) as usize)
    }

    /// 単語の左・右への移動先(設定が「両端に止まる」ならその動き)
    pub(crate) fn word_target(&self, kind: MoveKind, from: usize) -> usize {
        let buf = &self.doc.buffer;
        match (kind == MoveKind::WordLeft, self.moves.word_both_ends) {
            (true, false) => nav::word_left(buf, from),
            (true, true) => nav::word_left_both(buf, from),
            (false, false) => nav::word_right(buf, from),
            (false, true) => nav::word_right_both(buf, from),
        }
    }

    /// 段落・関数リストマーク・変更行への移動先。行けなければ None
    pub(crate) fn jump_target(&self, kind: MoveKind, from: usize) -> Option<usize> {
        let buf = &self.doc.buffer;
        let line = buf.line_of(from);
        match kind {
            MoveKind::ParaNext => Some(para::next_paragraph(buf, from, self.moves.para_both_ends)),
            MoveKind::ParaPrev => Some(para::prev_paragraph(buf, from, self.moves.para_both_ends)),
            MoveKind::FuncMarkNext => self.func_marks.next_after(line).map(|l| buf.line_start(l)),
            MoveKind::FuncMarkPrev => self.func_marks.prev_before(line).map(|l| buf.line_start(l)),
            MoveKind::ModifiedNext => self
                .modified_lines
                .head_after(line)
                .map(|l| buf.line_start(l)),
            MoveKind::ModifiedPrev => self
                .modified_lines
                .head_before(line)
                .map(|l| buf.line_start(l)),
            _ => None,
        }
    }

    // ---- 編集 ----

    /// 選択範囲を消す。選択が無ければ何もしない。カーソルが 2 つ以上なら、すべてのカーソルの選択
    pub fn delete_selection(&mut self, force: bool) -> Outcome {
        if !self.extras.is_empty() && self.editable() {
            return self.delete_selections_at_cursors(force);
        }
        if self.sel.is_empty() || !self.editable() {
            return Outcome::default();
        }
        let r = self.sel.start()..self.sel.end();
        self.edit(r, "", EditKind::Other, force)
    }

    /// `range` を `text` に置き換える。Undo の上限を超えるなら、確認を求める
    fn edit(&mut self, range: Range<usize>, text: &str, kind: EditKind, force: bool) -> Outcome {
        self.edit_with(range, text, kind, force, None)
    }

    /// `edit` の、置き換えたあとの選択を指定できる版(`after` が None なら、入れた文字列の後ろにキャレット)
    fn edit_with(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        force: bool,
        after: Option<Selection>,
    ) -> Outcome {
        if range.is_empty() && text.is_empty() {
            return Outcome::default();
        }
        if !force && self.history.exceeds_limit(range.len() + text.len()) {
            return Outcome::confirm(self.pending_for(&range, text, kind));
        }
        self.collapse_cursors();
        let buf = &mut self.doc.buffer;
        let removed = if force {
            String::new()
        } else {
            buf.slice(range.clone())
        };
        let before = self.sel;
        self.boxsel = None;
        let line_before = change_before(buf, &range);
        self.bookmarks
            .apply_pieces(buf, std::iter::once((range.clone(), text)));
        self.modified_lines
            .apply_pieces(buf, std::iter::once((range.clone(), text)));
        self.func_marks
            .apply_pieces(buf, std::iter::once((range.clone(), text)));
        self.diff_marks
            .apply_pieces(buf, std::iter::once((range.clone(), text)));
        self.positions.shift(&range, text.len());
        shift_panes(&mut self.others, &range, text.len());
        self.lock = None;
        self.free_col = None;
        buf.replace(range.clone(), text);
        let lines = change_after(buf, line_before);
        // CR を入れた直後に LF があると CRLF になる。その間にキャレットを置かず、LF の後ろにする
        let caret = buf.skip_crlf_middle(range.start + text.len());
        self.sel = after.unwrap_or(Selection::at(caret));
        self.desired_col = None;
        self.caret_upstream = false;
        if force {
            // 元に戻せない。履歴は、位置が合わなくなるので捨てる
            self.history.clear();
        } else {
            self.history.record(Edit {
                pos: range.start,
                removed,
                inserted: text.to_string(),
                before,
                after: self.sel,
                kind,
                eol: None,
                chain: None,
            });
        }
        self.doc.modified = self.history.is_modified();
        Outcome {
            edited: true,
            moved: true,
            edit_start: Some(range.start),
            confirm: None,
            lines,
            too_large: false,
        }
    }

    /// 確認が要る操作を、あとで `force` に渡す形にする
    fn pending_for(&self, range: &Range<usize>, text: &str, kind: EditKind) -> PendingOp {
        if text.is_empty() && range.start == self.sel.start() && range.end == self.sel.end() {
            PendingOp::DeleteSelection
        } else if range.is_empty() {
            PendingOp::PasteRaw(text.to_string())
        } else {
            PendingOp::Command(match kind {
                EditKind::Backspace => Command::Backspace,
                _ => Command::Delete,
            })
        }
    }

    /// 選択を置き換えて `text` を入れる(選択が無ければキャレットの位置に入れる)。
    /// `overwrite` なら、選択が無いとき入力の分だけ後ろの書記素を置き換える
    /// 行の頭で `{`・`}` を打ったとき、打った文字と字下げの直しを別々の元に戻す単位にする。
    /// 先に文字を入れ(続けた入力にまとまる)、そのあと字下げを直す(まとめない)ので、
    /// 1 回目の元に戻すは字下げの直しだけを戻し、打った文字は残る
    fn type_brace_split(
        &mut self,
        line_start: usize,
        indent: &str,
        text: &str,
        force: bool,
    ) -> Outcome {
        let caret = self.sel.caret;
        let typed = self.edit(caret..caret, text, EditKind::Typing, force);
        if typed.confirm.is_some() {
            return Outcome::confirm(PendingOp::Type(text.to_string()));
        }
        // 字下げが変わらないときは、直しの記録を作らない
        if self.doc.buffer.slice(line_start..caret) == indent {
            return typed;
        }
        let after = Selection::at(line_start + indent.len() + text.len());
        let fixed = self.edit_with(
            line_start..caret,
            indent,
            EditKind::Other,
            force,
            Some(after),
        );
        Outcome {
            edit_start: Some(line_start),
            ..fixed
        }
    }

    fn insert_at_selection(
        &mut self,
        text: &str,
        kind: EditKind,
        overwrite: bool,
        force: bool,
    ) -> Outcome {
        let (start, end) = if !self.sel.is_empty() {
            (self.sel.start(), self.sel.end())
        } else if overwrite {
            (self.sel.caret, self.overwrite_end(text))
        } else {
            (self.sel.caret, self.sel.caret)
        };
        // 選択範囲を置き換えるときは、続けた入力にまとめない(上書きで置き換える文字は、入力の一部としてまとめる)
        let kind = if self.sel.is_empty() {
            kind
        } else {
            EditKind::Other
        };
        let out = self.edit(start..end, text, kind, force);
        // 確認が要るときは、元の入力の種類で作り直す
        match out.confirm {
            Some(_) => Outcome::confirm(match kind {
                EditKind::Typing => PendingOp::Type(text.to_string()),
                _ => PendingOp::PasteRaw(text.to_string()),
            }),
            _ => out,
        }
    }

    /// 上書きモードで、`text` の書記素の数だけ後ろの書記素を置き換えるときの終わりの位置。
    /// 設定が「改行は上書きしない」のとき、改行は置き換えない(行末では挿入になる)
    fn overwrite_end(&self, text: &str) -> usize {
        self.overwrite_end_from(self.sel.caret, text, self.len())
    }

    /// `overwrite_end` の、位置 `from` から数える版。置き換える範囲は `limit` を越えない
    pub(crate) fn overwrite_end_from(&self, from: usize, text: &str, limit: usize) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        let buf = &self.doc.buffer;
        let mut end = from;
        for _ in text.graphemes(true) {
            let next = nav::next_boundary(buf, end);
            if next == end || next > limit {
                break;
            }
            let g = buf.slice(end..next);
            if self.edits.overwrite_keep_eol && eol::is_eol_with(&g, buf.eol_mode()) {
                break;
            }
            end = next;
        }
        end
    }

    /// `ctx` は矩形選択中の入力に要る。無いときは矩形を外して普通の選択として扱う
    fn type_inner(
        &mut self,
        text: &str,
        kind: EditKind,
        force: bool,
        ctx: Option<&ExecCtx>,
    ) -> Outcome {
        if !self.editable() || text.is_empty() {
            return Outcome::default();
        }
        // カーソルが 2 つ以上のときは、すべてのカーソルに入れる(字下げの直しはしない)
        if !self.extras.is_empty() {
            return self.type_at_cursors(text, kind, force, ctx);
        }
        if self.boxsel.is_some() {
            match ctx {
                // 設定がオンで幅のある矩形は、中身を消してから入れる(1 回の元に戻す)
                Some(ctx)
                    if self.edits.box_input_deletes
                        && self.boxsel.is_some_and(|b| !b.is_zero_width()) =>
                {
                    let t = text.to_string();
                    return self.box_replace(text, ctx, force, || match kind {
                        EditKind::Typing => PendingOp::Type(t),
                        _ => PendingOp::Commit(t),
                    });
                }
                // 矩形の各行の左の桁に入れる(選択を置き換えない)
                Some(ctx) => return self.box_insert(text, ctx, force),
                None => self.boxsel = None,
            }
        }
        // スマートインデント: 行の頭で `{`・`}` を打つと、その行の字下げを直す(打った文字とまとめて 1 回の元に戻す)
        if kind == EditKind::Typing
            && let Some(ch) = text.chars().next().filter(|c| matches!(c, '{' | '}'))
            && text.len() == 1
            && let Some((line_start, indent)) = self.smart_brace_indent(ch)
        {
            let caret = self.sel.caret;
            if self.indent.smart_split_undo {
                return self.type_brace_split(line_start, &indent, text, force);
            }
            let out = self.edit(
                line_start..caret,
                &format!("{indent}{text}"),
                EditKind::Typing,
                force,
            );
            return if out.confirm.is_some() {
                Outcome::confirm(PendingOp::Type(text.to_string()))
            } else {
                out
            };
        }
        // フリーカーソル: 行の終わりからその桁まで半角空白で埋めてから入れる(1 回の元に戻す)
        if let Some(ctx) = ctx {
            let pad = self.free_pad(ctx);
            if !pad.is_empty() {
                return self.insert_at_selection(&format!("{pad}{text}"), kind, false, force);
            }
        }
        let overwrite = self.overwrite;
        if overwrite
            && self.edits.overwrite_fill_space
            && self.sel.is_empty()
            && let Some(out) = self.overwrite_filling(text, kind, force, ctx)
        {
            return out;
        }
        self.insert_at_selection(text, kind, overwrite, force)
    }

    /// 上書き入力文字が置換対象より狭い場合、桁差分の半角空白を補って挿入する(1 回の Undo)。
    /// キャレットは入力文字の直後(補った空白の前)。補う空白が無ければ None(通常の上書きにする)
    fn overwrite_filling(
        &mut self,
        text: &str,
        kind: EditKind,
        force: bool,
        ctx: Option<&ExecCtx>,
    ) -> Option<Outcome> {
        let start = self.sel.caret;
        let end = self.overwrite_end(text);
        let pad = self.overwrite_pad(start..end, text, ctx);
        if pad == 0 {
            return None;
        }
        let filled = format!("{text}{}", " ".repeat(pad));
        let after = Selection::at(start + text.len());
        let out = self.edit_with(start..end, &filled, kind, force, Some(after));
        Some(match out.confirm {
            Some(_) => Outcome::confirm(match kind {
                EditKind::Typing => PendingOp::Type(text.to_string()),
                _ => PendingOp::PasteRaw(text.to_string()),
            }),
            None => out,
        })
    }

    /// 上書きで `text` が範囲 `range` の文字を置き換えるとき、桁をそろえるために足す半角空白の数
    pub(crate) fn overwrite_pad(
        &self,
        range: Range<usize>,
        text: &str,
        ctx: Option<&ExecCtx>,
    ) -> usize {
        let buf = &self.doc.buffer;
        let start = range.start;
        let replaced = buf.slice(range);
        let (metric, col): (&dyn ColumnMetric, u32) = match ctx {
            Some(c) => (c.columns, col_at(buf, c.columns, buf.line_of(start), start)),
            None => (&HalfFullWidth, 0),
        };
        fill_spaces(text, &replaced, col, metric)
    }

    /// キーで打った文字を入れる(続けた入力は1回の編集にまとまる)
    pub fn type_text(&mut self, text: &str) -> Outcome {
        self.type_inner(text, EditKind::Typing, false, None)
    }

    /// `type_text` の、矩形選択中は各行の左の桁に入れる版
    pub fn type_text_in(&mut self, text: &str, ctx: &ExecCtx) -> Outcome {
        self.type_inner(text, EditKind::Typing, false, Some(ctx))
    }

    /// IME で確定した文字列を入れる(1回の編集)
    pub fn commit_text(&mut self, text: &str) -> Outcome {
        self.type_inner(text, EditKind::Other, false, None)
    }

    /// `commit_text` の、矩形選択中は各行の左の桁に入れる版
    pub fn commit_text_in(&mut self, text: &str, ctx: &ExecCtx) -> Outcome {
        self.type_inner(text, EditKind::Other, false, Some(ctx))
    }

    /// 貼り付ける。改行は入力改行コードにそろえる
    pub fn paste(&mut self, text: &str) -> Outcome {
        self.paste_inner(text, false, None, true)
    }

    /// `paste` の、矩形選択中は矩形を消してその左上に貼る版
    pub fn paste_in(&mut self, text: &str, ctx: &ExecCtx) -> Outcome {
        self.paste_inner(text, false, Some(ctx), true)
    }

    /// `paste_in` の、貼る文字列の改行をそろえない版(クリップボードの改行のまま入れる)
    pub fn paste_raw_in(&mut self, text: &str, ctx: &ExecCtx) -> Outcome {
        self.paste_inner(text, false, Some(ctx), false)
    }

    fn paste_inner(
        &mut self,
        text: &str,
        force: bool,
        ctx: Option<&ExecCtx>,
        normalize: bool,
    ) -> Outcome {
        if !self.editable() {
            return Outcome::default();
        }
        if !self.extras.is_empty() {
            return self.paste_at_cursors(text, force, normalize);
        }
        let text = if normalize {
            normalize_eol_with(text, self.doc.input_eol, self.doc.buffer.eol_mode())
        } else {
            text.to_string()
        };
        if self.boxsel.is_some() {
            match ctx {
                Some(ctx) => {
                    let t = text.clone();
                    return self.box_replace(&text, ctx, force, || {
                        if normalize {
                            PendingOp::Paste(t)
                        } else {
                            PendingOp::PasteRaw(t)
                        }
                    });
                }
                None => self.boxsel = None,
            }
        }
        // フリーカーソル: 行の終わりからその桁まで半角空白で埋めてから入れる
        let pad = ctx.map(|c| self.free_pad(c)).unwrap_or_default();
        if !pad.is_empty() {
            return self.insert_at_selection(
                &format!("{pad}{text}"),
                EditKind::Other,
                false,
                force,
            );
        }
        self.insert_at_selection(&text, EditKind::Other, false, force)
    }

    // ---- 置換 ----

    /// 範囲を `text` に置き換えて、1回の元に戻すにする(置換の1件ずつ)。置き換えたあとの選択を `after` で指定する
    /// (置換後の本文での位置)。Undo の上限を超えるときは、確認を求める
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, after: Selection) -> Outcome {
        if !self.editable() {
            return Outcome::default();
        }
        self.edit_with(range, text, EditKind::Other, false, Some(after))
    }

    /// 本文末尾に文字列を追記する(外部コマンド出力用)。Undo 履歴には記録せず、変更フラグ・変更行マークも更新しない。
    /// 読み込み中でなければビューモードでも追記できる。キャレットが末尾(選択なし)の場合のみキャレットも新末尾へ移動する。
    /// 追記文字列の改行は呼び出し側で揃えておく
    pub fn append_untracked(&mut self, text: &str) -> Outcome {
        if text.is_empty() || self.doc.is_loading() {
            return Outcome::default();
        }
        let at = self.doc.buffer.len_bytes();
        let follow = self.sel.is_empty() && self.sel.caret == at && self.boxsel.is_none();
        let range = at..at;
        let line_before = change_before(&self.doc.buffer, &range);
        let collapsed = self.collapse_cursors();
        self.doc.buffer.replace(range, text);
        let lines = change_after(&self.doc.buffer, line_before);
        if follow {
            self.sel = Selection::at(self.doc.buffer.len_bytes());
            self.desired_col = None;
            self.caret_upstream = false;
            self.free_col = None;
        }
        Outcome {
            edited: true,
            moved: follow || collapsed,
            edit_start: Some(at),
            confirm: None,
            lines,
            too_large: false,
        }
    }

    /// すべて置換の記録が上限を超えるか(超えるなら、当てる前に確認する)
    pub fn bulk_exceeds_limit(&self, record_bytes: usize) -> bool {
        self.history.exceeds_limit(record_bytes)
    }

    /// バックグラウンドスレッドで作成した新しい本文(`TextBuffer::replaced`)へ差し替える。`bulk` があれば 1 回の Undo 単位として
    /// 記録する。無ければ(記録サイズ超過や確認済みで破棄する場合)履歴をクリアする。
    /// 選択は `after`(置換後の本文での位置)にする。本文は参照を差し替えるだけなので UI スレッドを止めない
    pub fn apply_bulk(
        &mut self,
        new_buffer: TextBuffer,
        bulk: Option<BulkEdit>,
        after: Selection,
    ) -> Outcome {
        self.collapse_cursors();
        let before = self.sel;
        self.boxsel = None;
        let start = bulk.as_ref().map_or(0, BulkEdit::first_start);
        if let Some(b) = &bulk {
            self.shift_by_bulk(b, false);
        } else {
            self.bookmarks.truncate_lines(new_buffer.len_lines());
            self.modified_lines.mark_all(new_buffer.len_lines());
            self.func_marks.truncate_lines(new_buffer.len_lines());
            self.diff_marks.truncate_lines(new_buffer.len_lines());
            self.positions.clamp(new_buffer.len_bytes());
            clamp_panes(&mut self.others, new_buffer.len_bytes());
        }
        self.lock = None;
        self.free_col = None;
        self.doc.buffer = new_buffer;
        self.sel = after;
        self.desired_col = None;
        self.caret_upstream = false;
        match bulk {
            Some(b) if !b.is_empty() => self.history.record(Edit {
                pos: 0,
                removed: String::new(),
                inserted: String::new(),
                before,
                after,
                kind: EditKind::Other,
                eol: Some(Rewrite::Bulk(b)),
                chain: None,
            }),
            Some(_) => {}
            None => self.history.clear(),
        }
        self.doc.modified = self.history.is_modified();
        Outcome {
            edited: true,
            moved: true,
            edit_start: Some(start),
            confirm: None,
            lines: LineChange::All,
            too_large: false,
        }
    }

    /// 一括置換(`backward` なら逆向き)に合わせて、各マーク・移動履歴・他ペインの位置を追従更新する。
    /// 本文は、このあとで入れ替える
    pub(crate) fn shift_by_bulk(&mut self, bulk: &BulkEdit, backward: bool) {
        let pieces = || {
            if backward {
                bulk.backward_pieces()
            } else {
                bulk.forward_pieces()
            }
        };
        self.bookmarks.apply_pieces(&self.doc.buffer, pieces());
        self.modified_lines.apply_pieces(&self.doc.buffer, pieces());
        self.func_marks.apply_pieces(&self.doc.buffer, pieces());
        self.diff_marks.apply_pieces(&self.doc.buffer, pieces());
        self.positions
            .shift_pieces(pieces().map(|(r, t)| (r, t.len())));
        shift_panes_pieces(&mut self.others, pieces().map(|(r, t)| (r, t.len())));
    }

    // ---- 改行をそろえる ----

    /// 文書のすべての改行を `to` にそろえる(保存の前の書き換え)。入力改行コードも `to` にする。
    /// 指定と違う改行だけを書き換え、書き換えは1つの操作として元に戻せる(キャレット・選択も戻る)。
    /// 書き換えが1つも無ければ、履歴を増やさない。
    /// Undo 記録が上限を超える場合は実行せず `NeedsConfirm` を返す(確認後は `force = true` で再実行する。
    /// その場合は元に戻せず、履歴は破棄する)
    pub fn convert_eols(&mut self, to: EolKind, force: bool) -> EolConvert {
        // 保存の前の書き換えなので、ビューモード(別のファイルへ名前を付けて保存するとき)でも行う
        if self.doc.is_loading() || self.busy {
            return EolConvert::Unchanged;
        }
        let counts = self.doc.buffer.eol_counts();
        let same = match to {
            EolKind::Crlf => counts.crlf,
            EolKind::Lf => counts.lf,
            EolKind::Cr => counts.cr,
            EolKind::Nel => counts.nel,
            EolKind::Ls => counts.ls,
            EolKind::Ps => counts.ps,
        };
        let changed = (counts.total() - same) as usize;
        if changed == 0 {
            self.doc.input_eol = to;
            return EolConvert::Unchanged;
        }
        // 記録は、書き換える改行1つにつき値 1 つ(4バイト)。元が NEL・LS・PS の改行は、種類の番号を別の値に入れるので 2 つ(8バイト)
        let unicode_same = if matches!(to, EolKind::Nel | EolKind::Ls | EolKind::Ps) {
            same
        } else {
            0
        };
        let unicode_changed = (counts.nel + counts.ls + counts.ps - unicode_same) as usize;
        let values = changed + unicode_changed;
        let too_big = counts.total() >= (1 << 30) || self.history.exceeds_limit(values * 4);
        if too_big && !force {
            return EolConvert::NeedsConfirm;
        }
        self.collapse_cursors();
        let before = self.sel;
        // 選択の 2 つの位置に、ほかのペインの選択、移動履歴と検索開始位置を続けて、まとめて直す
        let mut pos = vec![self.sel.anchor, self.sel.caret];
        pos.extend(pane_positions(&self.others));
        let tracked_at = pos.len();
        pos.extend(self.positions.to_vec());
        let mut entries = Vec::new();
        if too_big {
            self.doc.buffer.convert_eols(to, None, &mut pos);
        } else {
            entries.reserve_exact(values);
            self.doc
                .buffer
                .convert_eols(to, Some(&mut entries), &mut pos);
        }
        self.sel = Selection {
            anchor: pos[0],
            caret: pos[1],
        };
        set_pane_positions(&mut self.others, &pos[2..tracked_at]);
        self.positions.restore(&pos[tracked_at..]);
        self.desired_col = None;
        self.caret_upstream = false;
        self.doc.input_eol = to;
        if too_big {
            // 元に戻せない。履歴は捨てる
            self.history.clear();
        } else {
            self.history.record(Edit {
                pos: 0,
                removed: String::new(),
                inserted: String::new(),
                before,
                after: self.sel,
                kind: EditKind::Other,
                eol: Some(Rewrite::Eol(EolRewrite { to, entries })),
                chain: None,
            });
        }
        self.doc.modified = self.history.is_modified();
        EolConvert::Converted
    }

    // ---- 元に戻す・やり直し ----

    /// 元に戻す。戻した記録がまとめた操作(`History::begin_chain`)の編集で、そのまとめが今のまとめでないなら、
    /// 同じまとめの番号の記録を続けて戻して、結果を 1 つにする。今のまとめ(実行中)の編集は 1 件ずつ
    fn undo(&mut self) -> Outcome {
        let mut total = self.undo_one();
        let current = self.history.current_chain();
        // 前の記録が同じまとめなら、一緒に戻す(古い記録を捨てて、先頭が残っていなければ、残っている分まで)
        while let Some(id) = self
            .history
            .peek_redo()
            .and_then(|e| e.chain)
            .filter(|id| Some(*id) != current)
            && self
                .history
                .peek_undo()
                .is_some_and(|e| e.chain == Some(id))
        {
            let more = self.undo_one();
            total = total.joined(more);
        }
        total
    }

    /// やり直す。やり直した記録がまとめた操作の編集で、そのまとめが今のまとめでないなら、次の記録が同じまとめの番号の間、
    /// 続けてやり直して、結果を 1 つにする。今のまとめ(実行中)の編集は 1 件ずつ
    fn redo(&mut self) -> Outcome {
        let mut total = self.redo_one();
        let current = self.history.current_chain();
        while let Some(id) = self
            .history
            .peek_undo()
            .and_then(|e| e.chain)
            .filter(|id| Some(*id) != current)
            && self
                .history
                .peek_redo()
                .is_some_and(|e| e.chain == Some(id))
        {
            let more = self.redo_one();
            total = total.joined(more);
        }
        total
    }

    /// 記録 1 件を元に戻す
    fn undo_one(&mut self) -> Outcome {
        let Some(mut e) = self.history.pop_undo() else {
            return Outcome::default();
        };
        self.collapse_cursors();
        // 続けた入力・削除の記録は、ここで 1 つの置換の並びにする
        if let Some(Rewrite::Cursors(c)) = &mut e.eol {
            c.compact(e.kind == EditKind::Backspace);
        }
        let buf = &mut self.doc.buffer;
        let mut start = e.pos;
        let mut lines = LineChange::None;
        match &e.eol {
            // 改行をそろえた書き換え: 書き換えた改行を元の種類に戻す
            Some(Rewrite::Eol(r)) => {
                let mut tracked = pane_positions(&self.others);
                let tracked_at = tracked.len();
                tracked.extend(self.positions.to_vec());
                buf.restore_eols(&r.entries, &mut tracked);
                set_pane_positions(&mut self.others, &tracked[..tracked_at]);
                self.positions.restore(&tracked[tracked_at..]);
            }
            // すべて置換: 逆向きの置換の並びで、新しい本文を作って入れ替える
            Some(Rewrite::Bulk(b)) => {
                start = b.first_start();
                self.shift_by_bulk(b, true);
                self.doc.buffer = self.doc.buffer.replaced(b.backward_pieces());
                lines = LineChange::All;
            }
            // 複数カーソルの書き換え: 行の変わり方は、書き換えた行の範囲だけ
            Some(Rewrite::Cursors(c)) => {
                start = c.bulk().first_start();
                lines = self.replace_span(c.bulk(), true);
            }
            None => {
                let range = e.pos..e.pos + e.inserted.len();
                let before = change_before(buf, &range);
                self.bookmarks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.removed.as_str())));
                self.modified_lines
                    .apply_pieces(buf, std::iter::once((range.clone(), e.removed.as_str())));
                self.func_marks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.removed.as_str())));
                self.diff_marks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.removed.as_str())));
                self.positions.shift(&range, e.removed.len());
                shift_panes(&mut self.others, &range, e.removed.len());
                buf.replace(range, &e.removed);
                lines = change_after(buf, before);
            }
        }
        self.sel = e.before;
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        self.desired_col = None;
        self.caret_upstream = false;
        if let Some(Rewrite::Cursors(c)) = &e.eol {
            self.restore_cursors(c.before());
        }
        self.history.push_redo(e);
        self.doc.modified = self.history.is_modified();
        Outcome {
            edited: true,
            moved: true,
            edit_start: Some(start),
            confirm: None,
            lines,
            too_large: false,
        }
    }

    /// 記録 1 件をやり直す
    fn redo_one(&mut self) -> Outcome {
        let Some(e) = self.history.pop_redo() else {
            return Outcome::default();
        };
        self.collapse_cursors();
        let buf = &mut self.doc.buffer;
        let mut start = e.pos;
        let mut lines = LineChange::None;
        match &e.eol {
            Some(Rewrite::Eol(r)) => {
                let mut tracked = pane_positions(&self.others);
                let tracked_at = tracked.len();
                tracked.extend(self.positions.to_vec());
                buf.convert_eols(r.to, None, &mut tracked);
                set_pane_positions(&mut self.others, &tracked[..tracked_at]);
                self.positions.restore(&tracked[tracked_at..]);
            }
            Some(Rewrite::Bulk(b)) => {
                start = b.first_start();
                self.shift_by_bulk(b, false);
                self.doc.buffer = self.doc.buffer.replaced(b.forward_pieces());
                lines = LineChange::All;
            }
            Some(Rewrite::Cursors(c)) => {
                start = c.bulk().first_start();
                lines = self.replace_span(c.bulk(), false);
            }
            None => {
                let range = e.pos..e.pos + e.removed.len();
                let before = change_before(buf, &range);
                self.bookmarks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.inserted.as_str())));
                self.modified_lines
                    .apply_pieces(buf, std::iter::once((range.clone(), e.inserted.as_str())));
                self.func_marks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.inserted.as_str())));
                self.diff_marks
                    .apply_pieces(buf, std::iter::once((range.clone(), e.inserted.as_str())));
                self.positions.shift(&range, e.inserted.len());
                shift_panes(&mut self.others, &range, e.inserted.len());
                buf.replace(range, &e.inserted);
                lines = change_after(buf, before);
            }
        }
        self.sel = e.after;
        self.boxsel = None;
        self.lock = None;
        self.free_col = None;
        self.desired_col = None;
        self.caret_upstream = false;
        if let Some(Rewrite::Cursors(c)) = &e.eol {
            self.restore_cursors(c.after());
        }
        self.history.push_undo(e);
        self.doc.modified = self.history.is_modified();
        Outcome {
            edited: true,
            moved: true,
            edit_start: Some(start),
            confirm: None,
            lines,
            too_large: false,
        }
    }
}

/// ペインの選択の位置を並べたもの(ペインごとに起点、キャレットの順)
fn pane_positions(panes: &[PaneSel]) -> Vec<usize> {
    panes
        .iter()
        .flat_map(|p| [p.sel.anchor, p.sel.caret])
        .collect()
}

/// `pane_positions` の並びのまま直した位置を戻す。上下移動で保つ桁は消し、矩形選択は外す
fn set_pane_positions(panes: &mut [PaneSel], positions: &[usize]) {
    for (p, v) in panes.iter_mut().zip(positions.as_chunks::<2>().0) {
        p.sel = Selection {
            anchor: v[0],
            caret: v[1],
        };
        p.desired_col = None;
        p.boxsel = None;
    }
}

/// 1 回の書き換え(`range` を長さ `new_len` の文字列に置き換える)に合わせて、ペインの選択を直す
fn shift_panes(panes: &mut [PaneSel], range: &Range<usize>, new_len: usize) {
    for p in panes {
        p.sel.anchor = shift_position(p.sel.anchor, range, new_len);
        p.sel.caret = shift_position(p.sel.caret, range, new_len);
        p.desired_col = None;
        p.boxsel = None;
    }
}

/// 置換の並び(書き換える前の範囲 → 入れる文字列の長さ)に合わせて、ペインの選択を直す
fn shift_panes_pieces(
    panes: &mut [PaneSel],
    pieces: impl IntoIterator<Item = (Range<usize>, usize)>,
) {
    if panes.is_empty() {
        return;
    }
    let mut v = pane_positions(panes);
    shift_positions(&mut v, pieces);
    set_pane_positions(panes, &v);
}

/// 置換の並びが分からない書き換えのあと、ペインの選択を本文の長さ `len` で切る
fn clamp_panes(panes: &mut [PaneSel], len: usize) {
    let mut v = pane_positions(panes);
    clamp_positions(&mut v, len);
    set_pane_positions(panes, &v);
}

/// 本文の `range` を書き換える前に、論理行の変わり方を決める材料を取る: (最初の行, 行数, 書き換え前の全体の行数)。
/// 範囲は、始まりの行の1つ前から、終わりの行の1つ後まで(CR と LF が隣り合って CRLF になるなど、
/// 前後行の改行が変わる編集があるため。余分に広げた分は表示行数の再計算対象が増えるだけで実害はない)
pub(crate) fn change_before(buf: &TextBuffer, range: &Range<usize>) -> (usize, usize, usize) {
    let lines = buf.len_lines();
    let first = buf.line_of(range.start).saturating_sub(1);
    let last = (buf.line_of(range.end) + 1).min(lines - 1);
    (first, last + 1 - first, lines)
}

/// 編集後、`change_before` の情報から論理行の変化範囲(`LineChange`)を生成する
pub(crate) fn change_after(buf: &TextBuffer, before: (usize, usize, usize)) -> LineChange {
    let (first, old, lines_before) = before;
    let new = old
        .saturating_add(buf.len_lines())
        .saturating_sub(lines_before)
        .max(1);
    LineChange::Span { first, old, new }
}

#[cfg(test)]
#[path = "../../../test/core/unit/editor/tests.rs"]
mod tests;
