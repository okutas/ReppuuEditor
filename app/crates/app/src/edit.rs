//! 編集まわりの入力と表示の更新: コマンドの実行、クリップボード、IME、マウスでの選択、キャレットの点滅。
//! 文書の書き換えは core の `Editor` が行い、ここは「どこを再描画するか」「画面外のキャレットを可視範囲に入れる」を担当する。
//!
//! メッセージボックス(エラー、元に戻せない操作の確認)はイベント処理の中からは出さない。
//! `Notice` にキューイングし、イベント処理を抜けた後(`about_to_wait`)に表示する(処理途中でモーダルループを回すとイベント処理が入れ子になるため)。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use reppuu_config::{FileRecord, Id, trf};
use reppuu_core::{
    BigOp, CharCode, Command, CursorChange, Editor, EolKind, EolMode, ExecCtx, LineChange,
    LossInfo, MAX_CURSORS, Outcome, PendingOp, RowLayout, RowRef, Selection, clipboard_chars,
    normalize_eol_with, pos_at_x, word_range_at,
};
use reppuu_csv::Mode;
use reppuu_platform::{
    Clipboard, MessageButtons, MessageKind, MessageResult, NativeWindow, PopupItem, Rect,
};
use reppuu_search::Direction;
use reppuu_syntax::LineState;
use reppuu_ui::Env;
use reppuu_view::{
    BarHit, EditView, Preedit, ScreenParams, caret_rect, caret_row, eol_name, horizontal_scroll,
    status_encoding_rect, status_eol_rect, status_mode_rect, status_rec_rect, strings,
    vertical_scroll, vertical_scroll_wrapped, visible_max_cols,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{Ime, MouseScrollDelta};

use crate::app::{ArrangeKind, BarDrag, HubRequest, Win};
use crate::config;
use crate::custommenu;
use crate::exthelp::HelpKind;
use crate::groups::{CloseScope, LastTab, TabOp};
use crate::jump_history_ui::records_jump;
use crate::keymap::{AppCommand, WheelDir, forbidden_in_view_mode, is_space_indent};
use crate::keyname::KeyBase;
use crate::keytable;
use crate::launch::TerminalKind;
use crate::layout;
use crate::manual::ManualPage;
use crate::menu;
use crate::multicmd::{CursorUse, cursor_use};
use crate::recent::RestoreTarget;
use crate::save::{Action, OpenRequest, OpenTarget};
use crate::tabbar_ui::panel_measure;
use crate::wheelkeys::{
    WheelAction, take_notches, wheel_action, wheel_key_base, wheel_move, wheel_notches,
};
use crate::winlist;

/// 本文のドラッグで、枠の外へ出ている間にスクロールする間隔
pub(crate) const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(50);
/// ダブルクリックとみなすマウスの動きの許容(物理ピクセル)
pub(crate) const DOUBLE_CLICK_SLOP: f64 = 4.0;
/// キャレット行をまとめて再描画する帯の数の上限(超えたら 1 つの帯にする。帯ごとに描画命令を作るため)
const CARET_BANDS_MAX: usize = 4;

/// イベント処理後に表示する通知
#[derive(Debug)]
pub(crate) enum Notice {
    Error(String),
    /// 元に戻せない操作の確認(はい・いいえ)。「はい」なら `Editor::force` で実行する
    Confirm(PendingOp),
    /// 名前を付けて保存(ダイアログを出す)
    SaveAs,
    /// 変更を捨てる操作(新規・閉じる)。変更があれば、保存するか確認してから行う
    Guarded(Action),
    /// ファイルを開く(「開く」ダイアログで選ぶか、指定ファイル)。開く先はハブが決める
    Open(OpenTarget),
    /// 保存に失敗した。原因を通知し、名前を付けて保存を促す
    SaveFailed(String),
    /// ステータスバーの改行コード欄の右クリックメニュー(入力改行コードを選ぶ)。
    /// 位置はクライアント座標(物理ピクセル)
    EolMenu {
        x: i32,
        y: i32,
    },
    /// 指定した文字コードで開き直す(変更があれば確認する)
    Reopen(CharCode),
    /// 上書き保存(確認のメッセージボックスやダイアログを出すので、イベントの処理を抜けてから行う)
    Save,
    /// 保存して閉じる(確認やダイアログを出すので、イベントの処理を抜けてから行う)
    SaveAndClose,
    /// ファイルのプロパティのダイアログ
    FileProperties,
    /// 今のファイルを OS の関連付けで開く(管理者の確認などで待つことがあるので、イベントの処理を抜けてから行う)
    Browse,
    /// URL を OS に渡して開く(同じく、イベントの処理を抜けてから行う)
    OpenUrl(String),
    /// ターミナルを開く(同じく、イベントの処理を抜けてから行う)
    OpenTerminal {
        kind: TerminalKind,
        admin: bool,
    },
    /// 保存すると失われる文字の確認(保存のスレッドが答えを待っている)
    Loss(LossInfo),
    /// 書き出す先が外部で書き換えられているときの、上書きの確認(保存のスレッドが答えを待っている)
    OverwriteChanged,
    /// バックアップを作る前の確認(保存のスレッドが答えを待っている)
    BackupConfirm {
        source: std::path::PathBuf,
        backup: std::path::PathBuf,
    },
    /// バックアップを作れなかった: 上書きを続けるかの確認(保存のスレッドが答えを待っている)
    BackupFailed,
    /// 前回の異常終了で残った、保存されていない文書を復元するかの確認(はい・いいえ・キャンセル)
    RecoverAsk(Vec<reppuu_core::Found>),
    /// ファイルを押さえられなかった(「ロックできませんでした」)
    LockFailed {
        path: String,
        mode: reppuu_platform::ShareMode,
    },
    /// 開いているファイルが外部で書き換えられたことの通知ダイアログ。`epoch` は検知時の文書番号、
    /// `stamp` は書き換え後のファイルスタンプ
    FileUpdated {
        epoch: u64,
        stamp: reppuu_platform::DiskStamp,
    },
    /// 「文字コードの指定」のダイアログ(ステータスバーの文字コードの欄のダブルクリック)
    Charset,
    /// コントロールコードの入力のダイアログ
    ControlCode,
    /// DIFF差分表示のダイアログ。`Some` は、相手が見つからなかったので、入れた値のまま開き直すとき
    DiffDialog(Option<reppuu_platform::DiffDialogValues>),
    /// ファイル内容比較のダイアログ
    CompareDialog,
    /// 外部コマンドの実行のダイアログ
    ExecDialog,
    /// タグジャンプの一覧のダイアログ(ダイレクトタグジャンプの当たり、またはキーワードを指定してタグジャンプ)
    TagList(Box<crate::tagfile_ui::TagListOpen>),
    /// 表の列の絞り込みのダイアログ(列 `col`。`from_button` は列番号の帯のボタンから開いたとき)
    TableFilter {
        col: usize,
        from_button: bool,
    },
    /// タグファイルの作成のダイアログ
    MakeTags,
    /// SQL*Plus で実行(`asked` が真なら、保存の確認は済んでいる。保存が終わったあとの続き)
    SqlPlusRun {
        asked: bool,
    },
    /// 外部ヘルプ・外部 HTML ヘルプ
    ExtHelp(HelpKind),
    /// 付属のヘルプのページをブラウザーで開く
    Manual(ManualPage),
    /// ファイルツリーの設定のダイアログ
    FileTreeSettings,
    /// Base64・uuencode の復号して保存(保存のダイアログを出す)
    DecodeSave {
        uu: bool,
    },
    /// 文字列を他ウィンドウ・他アプリへドラッグする(OS のドラッグ。モーダルループ)。`can_move` なら相手が移動できる
    DragOut {
        text: String,
        boxed: bool,
        can_move: bool,
        /// 通常選択の範囲(同じウィンドウへ戻ってドロップされたときの移動・コピーに使う。矩形では未使用)
        from: std::ops::Range<usize>,
    },
    /// ファイルの右ボタンドロップ時のメニュー(パス名貼り付け・ファイル名貼り付け・ファイルを開く)。
    /// 位置はドロップしたクライアント座標、`pos` はその位置に対応する本文位置
    DropMenu {
        x: i32,
        y: i32,
        pos: Option<usize>,
        paths: Vec<std::path::PathBuf>,
    },
    /// OK ボタンのみの通知(検索語が空、見つからない、など)
    Message(String),
    /// 正規表現の書き方の誤り(題名が「正規表現エラー」)。文は「正規表現の書き方が正しくありません。」と原因
    RegexError(String),
    /// すべて置換の元に戻すの記録が上限を超える。「この操作は元に戻せません」の確認(はい・いいえ)
    ConfirmBulk,
    /// 行数の多い矩形・字下げの元に戻すの記録が上限を超える。同じ確認(`big.rs`)
    ConfirmBig,
    /// 表の書き換えの元に戻すの記録が上限を超える。同じ確認(`tablejob.rs`)
    ConfirmTable,
    /// カスタムメニュー(右クリック・表の右クリック・タブ・メニュー 1〜23)の `menu` 番目。
    /// 位置はウィンドウの内側の座標(物理ピクセル)
    CustomMenu {
        menu: usize,
        x: i32,
        y: i32,
    },
    /// バージョン情報
    About,
    /// タイプ別設定一覧のダイアログ(ツール(T)の「タイプ別設定一覧...」)
    TypeList,
    /// タイプ別設定のダイアログ(ツール(T)の「タイプ別設定...」は今の文書のタイプ。None)。
    /// 一覧の「設定変更」は選んだタイプ(タイプの番号)
    TypeSettings(Option<usize>),
    /// 共通設定のダイアログ(ツール(T)の「共通設定...」)
    SettingsDialog,
    /// 履歴とお気に入りの管理のダイアログ(ツール(T)の「履歴の管理...」)
    HistoryDialog,
    /// プロファイルマネージャ(ツール(T)の「プロファイルマネージャ...」)
    ProfileManager,
    /// フォントのダイアログ(ツール(T)の「フォント...」)
    FontDialog,
    /// キーマクロの保存のファイルのダイアログ
    KeyMacroSave,
    /// キーマクロの読み込みのファイルのダイアログ
    KeyMacroLoad,
    /// 大きいファイルを開く確認(はいなら開く。いいえなら何もしない)
    ConfirmLargeOpen(OpenRequest),
    /// 最近使ったファイルを開く(メニューバー・ツールバーの▼。ファイルが無ければ通知して履歴から外す)
    RecentFile(FileRecord),
    /// 最近使ったフォルダーを選んだ(そのフォルダーで「開く」ダイアログを出す。フォルダーが無ければ通知して履歴から外す)
    RecentFolder(String),
    /// ツールバーの「開く」の▼のメニュー。位置はウィンドウの内側の座標(物理ピクセル。ボタンの左下)
    ToolbarDropdown {
        x: i32,
        y: i32,
    },
    /// タブバーの右端の▼の一覧(`paths` ならパス名の一覧、そうでなければタブ名の一覧)。
    /// 位置はウィンドウの内側の座標(物理ピクセル。ボタンの左下)
    TabList {
        x: i32,
        y: i32,
        paths: bool,
    },
    /// 「継承情報を統一」の確認(確認後、配置を全箇所へコピーする)
    DockUnify,
    /// 検索・置換パネルにある入力欄の履歴一覧(欄の ▼・Alt+↓)。その欄の左下にメニューで出す
    WordHistory(reppuu_ui::ControlId),
    /// 起動引数 `-GREPDLG`: Grep のパネルを、引数の値を初めの値にして開く
    GrepPanel(Box<crate::args::GrepArgs>),
    /// コマンドを、イベントの処理を抜けてから行う(タスクトレイのメニューの「Grep...」が、新しいウィンドウでパネルを開く)
    Command(AppCommand),
    /// Grep のパネルの「...」: 検索するフォルダーを選ぶダイアログ
    GrepFolderDialog,
    /// Grep のパネルの文字コードのボタン: 文字コードのメニュー(ボタンの左下)
    GrepEncodingMenu,
    /// Grep のパネルの文字コードのメニューの「コードページ...」: コードページを選ぶダイアログ
    GrepCodePage,
    /// 開き直すの「コードページ...」: コードページを選んで、そのコードページで開き直す(変更があれば確認する)
    ReopenCodePage,
    /// ウィンドウ一覧のポップアップ(メニューの「ウィンドウの一覧...」)。位置はウィンドウの内側の座標(物理ピクセル)
    WindowList {
        x: i32,
        y: i32,
    },
    /// 前回と違う文字コードで開いた(自動判定の結果が履歴と違う)。前回の文字コードを使うか確認する
    EncodingMismatch {
        path: PathBuf,
        now: CharCode,
        last: CharCode,
        restore: Option<RestoreTarget>,
    },
}

/// 右クリックのメニューに並べる改行コード(この順)
const EOL_MENU: [EolKind; 3] = [EolKind::Crlf, EolKind::Lf, EolKind::Cr];

/// 文書が Unicode の改行(NEL・LS・PS)を改行として見るときだけ、`EOL_MENU` のあとに足す改行コード(この順)
const EOL_MENU_UNICODE: [EolKind; 3] = [EolKind::Nel, EolKind::Ls, EolKind::Ps];

/// 本文のドラッグ(選択)の状態
#[derive(Clone, Copy, Default)]
pub(crate) struct TextDrag {
    /// 次に自動スクロールする時刻(枠の外へ出ている間だけ)
    pub autoscroll_next: Option<Instant>,
    /// Alt を押して始めた(矩形選択のドラッグ)
    pub boxed: bool,
    /// 行番号の欄で始めた(表示行の単位で広げる)
    pub gutter: Option<GutterDrag>,
    /// トリプルクリックで始めた(論理行の単位で広げる。押した論理行)
    pub line_unit: Option<usize>,
    /// 「クリックで URL を選択する」で URL を選んだクリックの、押した位置(動かすと範囲選択に移り、None になる)
    pub url_press: Option<usize>,
    /// Ctrl を押して始めた(押したときの並びにカーソルを足すドラッグ)
    pub cursor: Option<CursorDragAt>,
}

/// カーソル追加ドラッグ時のスナップショット(押下時の並びは `Win::cursor_drag_base`)
#[derive(Clone, Copy)]
pub(crate) struct CursorDragAt {
    /// 追加するカーソルの選択起点
    anchor: usize,
    /// 直前にカーソルを計算したマウス本文位置と、折り返し境界の向き
    last: (usize, bool),
    /// 押下時の本文世代とバイト長(変化していたら記録した位置は無効)
    generation: u64,
    bytes: usize,
}

/// 行番号の欄のドラッグ
#[derive(Clone, Copy)]
pub(crate) struct GutterDrag {
    /// 押した表示行
    pub first: RowRef,
    /// Shift で始めたときの、起点にするキャレットの位置
    pub base: Option<usize>,
}

/// オートスクロールの状態
#[derive(Clone, Copy)]
pub(crate) struct AutoScroll {
    /// 起点(印を描く所。ウィンドウの内側の座標)
    pub origin: PhysicalPosition<f64>,
    /// 前に動かした時刻
    pub last: Instant,
    /// 次に動かす時刻
    pub next: Instant,
    /// 中ボタンを押したままか
    pub held: bool,
    /// 中ボタンを押したまま、止まる幅の外へ動かした(離したときに終える)
    pub dragged: bool,
    /// 動かしきれていない端数 (行, 桁)
    pub rest: (f64, f64),
}

/// コマンドの実行前の状態(実行後に、描き直す範囲を決めるため)
#[derive(Clone, Copy)]
pub(crate) struct Snapshot {
    first_line: usize,
    last_line: usize,
    /// 選択の始まりの本文の位置(折り返しているとき、描き直しの始まりの表示行を決める)
    sel_start: usize,
    lines: usize,
    /// 本文のバイト数(短くする編集のあと、横スクロールの範囲を置き直すか決める)
    bytes: usize,
    modified: bool,
    /// カーソルの数
    cursors: usize,
    /// 先頭行の次の行頭の状態(色分けで、その行の終わりに当たる状態)。編集後に、その行より下で色が変わるかを調べる
    end_state: Option<LineState>,
    /// 同じく、CSV で列ごとに色分けするときの、その行の終わりの状態(囲みの中か、何列目か)
    csv_end: Option<(Mode, u32)>,
}

impl Snapshot {
    pub(crate) fn new(editor: &Editor) -> Self {
        let buf = &editor.doc.buffer;
        let sel = editor.selection();
        Self {
            first_line: buf.line_of(sel.start()),
            last_line: buf.line_of(sel.end()),
            sel_start: sel.start(),
            lines: buf.len_lines(),
            bytes: buf.len_bytes(),
            modified: editor.doc.modified,
            cursors: editor.cursor_count(),
            end_state: None,
            csv_end: None,
        }
    }
}

/// 確認を得た操作の前に、クリップボードへ書くものだけ書く(切り取りのコピー)。
/// 選択範囲の削除(Delete、Backspace など)は、クリップボードを触らない
fn clipboard_before_forced(
    op: &PendingOp,
    editor: &Editor,
    clipboard: &dyn Clipboard,
    owner: NativeWindow,
) -> reppuu_platform::Result<()> {
    if *op == PendingOp::Cut {
        clipboard.set_text(owner, &clipboard_chars(editor.selected_text()))
    } else {
        Ok(())
    }
}

/// 矩形で貼るか: Shift+F9(`force_box`)なら常に。そうでなければ、クリップボードに矩形の印があるときだけ
/// (印の形式があるかだけを見る。読めないときは印なしとして扱う)
fn paste_as_box(clipboard: &dyn Clipboard, owner: NativeWindow, force_box: bool) -> bool {
    force_box || clipboard.has_box_mark(owner).unwrap_or(false)
}

/// ウィンドウをアクティブにした押下(`activating`)を、キャレット・選択を動かさず無視するか。
/// 設定が有効なときの本文領域(`in_text`)の押下のみ。ツールバー・タブバー・行番号などは従来どおり
pub(crate) fn ignores_activating_press(activating: bool, in_text: bool) -> bool {
    activating && in_text
}

/// コマンド `c` でキャレットが画面の上端・下端を越えたとき、一度にずらす行数(設定は `lines`)。
/// キャレットを 1 行ずつ動かす上下のキー(矩形選択の上下を含む)だけに当たり、ページ移動・段落・検索・ジャンプなど、
/// 端を越える移動でないものは 1(見える所まで最小だけずらす)
pub(crate) fn caret_scroll_lines(c: Command, lines: usize) -> usize {
    use reppuu_core::MoveKind::{Down, Down2, Up, Up2};
    match c {
        Command::Move {
            kind: Up | Down | Up2 | Down2,
            ..
        }
        | Command::BoxMove(Up | Down | Up2 | Down2) => lines.max(1),
        _ => 1,
    }
}

impl Notice {
    /// OS のダイアログ(メッセージボックス・ファイルダイアログ・設定ダイアログなど)を出す通知か。
    /// ポップアップメニュー(右クリック・▼)は他をクリックすれば閉じるため除外する
    fn is_modal(&self) -> bool {
        !matches!(
            self,
            Notice::EolMenu { .. }
                | Notice::CustomMenu { .. }
                | Notice::DropMenu { .. }
                | Notice::ToolbarDropdown { .. }
                | Notice::TabList { .. }
                | Notice::WordHistory(_)
                | Notice::GrepEncodingMenu
                | Notice::GrepPanel(_)
                | Notice::Command(_)
                | Notice::WindowList { .. }
        )
    }
}

impl Win {
    // ---- コマンドの実行 ----

    /// エディタに処理を委譲し、実行前の状態と結果を返す
    pub(crate) fn exec<R>(
        &mut self,
        f: impl FnOnce(&mut Editor, &ExecCtx) -> R,
    ) -> Option<(Snapshot, R)> {
        let mut before = self.begin_snapshot();
        let geo = self.geometry()?;
        let gfx = self.gfx.as_ref()?;
        before.end_state = self.hl_next_head(before.first_line);
        before.csv_end = self.csv_next_head(before.first_line);
        let ctx = ExecCtx {
            columns: &gfx.columns,
            // キーマクロの手順が行数を決めているときは、その行数(ページ・半ページの移動)
            page_rows: self.macro_page_rows().unwrap_or_else(|| geo.full_rows()),
            wrap: self.rows.spec(),
        };
        let result = f(&mut self.editor, &ctx);
        Some((before, result))
    }

    /// 書き換え前の状態(`Snapshot`)を生成する。書き換えの入口はこの関数を通す
    /// (絞り込みマークがある場合は書き換え前の本文も退避し、変更範囲の算出に使う)
    pub(crate) fn begin_snapshot(&mut self) -> Snapshot {
        self.filter_note_before();
        Snapshot::new(&self.editor)
    }

    /// キー・メニューから来たコマンドを実行する(同じ処理の道を通す)
    pub(crate) fn run_command(&mut self, cmd: AppCommand) {
        self.run_command_checked(cmd);
    }

    /// `run_command` の、関門を通って行ったか(受け付けなかったら false)を返す版(キーマクロの実行が使う)
    pub(crate) fn run_command_checked(&mut self, cmd: AppCommand) -> bool {
        // コマンドの中で別のコマンドを呼ぶもの(入れ子)は、外側の 1 回だけをキーマクロに記録する
        self.command_depth += 1;
        let passed = self.run_command_gated(cmd);
        self.command_depth -= 1;
        if passed && self.command_depth == 0 {
            self.record_command(cmd);
        }
        passed
    }

    /// `run_command` の本体。関門を通って行ったら true、受け付けなかったら false
    fn run_command_gated(&mut self, cmd: AppCommand) -> bool {
        // ビューモードでは、本文を書き換えるコマンドを音も通知も出さずに無視する。
        // 入力・IME の確定・置換のボタンなど、コマンドを通らない道は、`Editor::editable()` が受け付けない
        if (self.view_mode || self.file_edit_locked()) && forbidden_in_view_mode(cmd) {
            return false;
        }
        // セルの入力欄が開いている間の元に戻す・やり直しは、欄の中に効かせる(確定しない)
        if let AppCommand::Edit(c) = cmd
            && self.cell_field_undo(c)
        {
            return false;
        }
        // セルの入力欄が開いていれば、ほかのコマンドの前に確定する(確定できないときは、コマンドを行わない)。
        // セルの動きは、入力欄が開いているときは何もしないので、確定しない
        if !matches!(cmd, AppCommand::Cell(_)) && self.table.edit.is_some() && !self.table_commit()
        {
            return false;
        }
        // 表のペインでは、本文をキャレットの所で書き換える操作と、本文のキャレットの動きを通さない
        if self.table_intercepts(cmd) {
            return false;
        }
        // インクリメンタルサーチの 4 つのコマンドのほかは、サーチを終えてから行う
        if !matches!(cmd, AppCommand::ISearch { .. }) {
            self.end_isearch();
        }
        // すべてのカーソルでは働かないコマンドは、主なカーソルだけに戻してから行う
        if cursor_use(cmd) == CursorUse::Single {
            self.collapse_to_primary_cursor();
        }
        match cmd {
            AppCommand::Edit(c) => self.run_edit(c),
            AppCommand::Cell(key) => self.run_cell(key),
            AppCommand::ScrollLines(n) => self.scroll_by_rows(n),
            AppCommand::Wrap(mode) => self.set_wrap_mode(mode),
            AppCommand::CsvDelimiter(delimiter) => self.csv_set_delimiter(delimiter),
            AppCommand::CsvQuote(quote) => self.csv_set_quote(quote),
            AppCommand::Copy => self.copy_normal(),
            AppCommand::RowCut => self.row_cut(),
            AppCommand::Line(op) => self.line_command(op),
            AppCommand::RangeEdit { kind, cut } => self.range_edit(kind, cut),
            AppCommand::InsertDateTime { time } => self.insert_date_time(time),
            AppCommand::InsertRecent { folders } => self.insert_recent(folders),
            AppCommand::ControlCode => self.notices.push(Notice::ControlCode),
            AppCommand::DecodeSave { uu } => self.notices.push(Notice::DecodeSave { uu }),
            AppCommand::CopyAs(kind) => self.copy_as(kind),
            AppCommand::SelectWord => {
                // カーソルが 2 つ以上なら、すべてのカーソルで単語を選ぶ
                if self.editor.cursor_count() > 1 {
                    self.editor.select_words_at_cursors(false);
                } else {
                    let caret = self.editor.caret();
                    self.editor.select_word(caret);
                }
                self.reset_blink();
                self.paint_all();
            }
            AppCommand::Cut => self.cut(),
            AppCommand::Paste => self.paste(false),
            AppCommand::PasteBox => self.paste(true),
            // Esc の順: Grep の中止、外部コマンドの中止、裏の検索の中止、パネルを閉じる、読み込み・保存の中止
            AppCommand::Cancel => {
                // キーワードヘルプの説明の枠は、Esc で消す(消したうえで、いつもの Esc の動きも行う)
                self.keyhelp_hide();
                if self.cancel_split_drag() {
                    // 分割バーのドラッグの取りやめ
                } else if self.cancel_grep() {
                    // 0. 動いている Grep の中止(結果のウィンドウ。結果はそこまでの分を残し、末尾に中断を書く)
                } else if self.cancel_exec() {
                    // 実行中の外部コマンドの中止(開始ウィンドウとアウトプットウィンドウ。プロセスと子プロセスをまとめて停止する)
                } else if self.stop_tag_job() {
                    // ダイレクトタグジャンプのタグを探す処理・開く前の行の求めの中止
                } else if self.stop_diff() {
                    // Grep の次、裏の検索の前: 差分を求める処理の中止(印は前のまま)
                } else if self.stop_filter_job() {
                    // 表の絞り込みを裏で掛ける処理の中止(掛ける前の条件と見え方のまま)
                } else if self.request_cancel_background() {
                    // 1. 裏の検索・すべて置換の中止(パネルは開いたまま)
                } else if self.panel.is_some() {
                    // 2. パネルを閉じる
                    self.close_search_panel();
                } else if self.cancel_running() {
                    // 3. 読み込み・保存の中止
                } else if !self.table_active() && self.editor.release_selection() {
                    // 4. カーソルが 2 つ以上なら主なカーソルに戻す。そうでなければ、選択のロックを解き、選択を外す
                    self.stop_cursor_drag();
                    self.reset_blink();
                    self.paint_all();
                }
            }
            AppCommand::CenterLine => self.center_caret_line(),
            AppCommand::Complete => self.start_completion(),
            AppCommand::Reconvert => self.start_reconvert(),
            AppCommand::ReplacePanel => self.open_replace_panel(),
            AppCommand::JumpPanel => self.open_jump_panel(),
            AppCommand::GrepPanel => self.open_grep_panel(),
            AppCommand::GrepReplacePanel => self.open_grep_replace_panel(),
            AppCommand::TagJump => self.tag_jump(),
            AppCommand::TagJumpBack => self.requests.push(HubRequest::TagJumpBack),
            AppCommand::DirectTagJump => self.direct_tag_jump(),
            // ダイアログは、イベントの処理を抜けてから出す
            AppCommand::KeywordTagJump => self.notices.push(Notice::TagList(Box::new(
                crate::tagfile_ui::TagListOpen::Keyword,
            ))),
            AppCommand::MakeTagFile => self.notices.push(Notice::MakeTags),
            AppCommand::BracketMatch => self.find_matching_bracket(),
            AppCommand::Compare => self.notices.push(Notice::CompareDialog),
            AppCommand::DiffDialog => self.notices.push(Notice::DiffDialog(None)),
            // ダイアログは、イベントの処理を抜けてから出す
            AppCommand::ExecCommand => self.notices.push(Notice::ExecDialog),
            AppCommand::ShowOutput => self.requests.push(HubRequest::ShowOutput),
            // 確認・通知を伴う操作は、イベント処理を抜けてから実行する
            AppCommand::SqlPlusRun => self.notices.push(Notice::SqlPlusRun { asked: false }),
            AppCommand::SqlPlusActivate => self.sqlplus_activate(),
            AppCommand::OpenHeaderSource => self.open_header_source(),
            AppCommand::ToggleKeywordHelpAuto => self.toggle_keyword_help_auto(),
            AppCommand::CopyKeywordHelp => self.copy_keyword_help(),
            AppCommand::OpenKeywordDict => self.open_keyword_dict(),
            AppCommand::Manual(page) => self.notices.push(Notice::Manual(page)),
            AppCommand::ExtHelp => self.notices.push(Notice::ExtHelp(HelpKind::External)),
            AppCommand::ExtHtmlHelp => self.notices.push(Notice::ExtHelp(HelpKind::Html)),
            AppCommand::DiffNext => self.diff_move(true),
            AppCommand::DiffPrev => self.diff_move(false),
            AppCommand::DiffReset => self.diff_reset(),
            AppCommand::FindPanel => self.open_search_panel(),
            AppCommand::FindNext => self.find_command(Direction::Forward),
            AppCommand::FindPrev => self.find_command(Direction::Backward),
            AppCommand::MarkToggle => self.toggle_mark(),
            AppCommand::BookmarkToggle => self.bookmark_toggle(),
            AppCommand::BookmarkNext => self.bookmark_move(true),
            AppCommand::BookmarkPrev => self.bookmark_move(false),
            AppCommand::BookmarkClear => self.bookmark_clear(),
            AppCommand::BookmarkList => self.show_bookmark_list(),
            AppCommand::Outline => self.show_outline(),
            AppCommand::FileTree => self.show_file_tree(),
            AppCommand::ISearch { backward, kind } => self.isearch_command(backward, kind),
            AppCommand::SearchStartReturn => self.search_start_return(),
            AppCommand::JumpHistoryPrev => self.jump_history_move(false),
            AppCommand::JumpHistoryNext => self.jump_history_move(true),
            AppCommand::JumpHistoryAdd => self.jump_history_add(),
            // 新規作成は、空の新しいウィンドウを開く(今のウィンドウの文書は替えないので、確認も中止もしない)
            AppCommand::New => self.requests.push(HubRequest::NewWindow),
            // 開くはダイアログで選んだあと、ハブが開く先を決める(今のウィンドウの文書を替えるとは限らない)
            AppCommand::Open => self
                .notices
                .push(Notice::Open(OpenTarget::Dialog { folder: None })),
            // 開き直しは、裏の検索・すべて置換を先に中止する(結果は当てない)
            // 保存は、確認のダイアログを出すことがあるので、イベントの処理を抜けてから行う
            AppCommand::Save => self.notices.push(Notice::Save),
            AppCommand::SaveAs => self.notices.push(Notice::SaveAs),
            // すべて保存は全ウィンドウを管理するハブが行う
            AppCommand::SaveAll => self.requests.push(HubRequest::SaveAll),
            AppCommand::SaveAndClose => self.notices.push(Notice::SaveAndClose),
            AppCommand::FileProperties => self.notices.push(Notice::FileProperties),
            AppCommand::Browse => self.notices.push(Notice::Browse),
            AppCommand::OpenTerminal { kind, admin } => {
                self.notices.push(Notice::OpenTerminal { kind, admin });
            }
            AppCommand::Redraw => self.redraw_all(),
            AppCommand::Reopen(code) => {
                self.abort_background();
                self.notices.push(Notice::Reopen(code));
            }
            AppCommand::ReopenSame => {
                self.abort_background();
                let code = self.editor.doc.code;
                self.notices.push(Notice::Reopen(code));
            }
            AppCommand::ReopenCodePage => {
                self.abort_background();
                self.notices.push(Notice::ReopenCodePage);
            }
            // 閉じる系は、新規・開くと同じく、変更があれば確認してから行う(裏の検索・すべて置換は先に中止する)
            AppCommand::Close => {
                self.abort_background();
                match self.last_tab_for(CloseScope::Tab) {
                    LastTab::Close => self.notices.push(Notice::Guarded(Action::Close)),
                    // グループの最後のタブは、(無題)の文書にして残す(既に空なら何もしない)
                    LastTab::ToUntitled => self.notices.push(Notice::Guarded(Action::New)),
                    LastTab::Nothing => {}
                }
            }
            AppCommand::CloseToUntitled => {
                self.abort_background();
                self.notices.push(Notice::Guarded(Action::New));
            }
            AppCommand::CloseAndOpen => {
                self.abort_background();
                self.notices.push(Notice::Guarded(Action::CloseOpen));
            }
            AppCommand::CharsetDialog => self.notices.push(Notice::Charset),
            AppCommand::SetInputEol(kind) => {
                // 読み込み中は、読み終えたときに入力改行コードが決まるので変えない
                if !self.editor.doc.is_loading() {
                    self.editor.doc.input_eol = kind;
                    self.repaint_status();
                }
            }
            AppCommand::ToggleViewMode => self.set_view_mode(!self.view_mode),
            // ダイアログは、イベントの処理を抜けてから出す
            AppCommand::TypeList => self.notices.push(Notice::TypeList),
            AppCommand::TypeSettings => self.notices.push(Notice::TypeSettings(None)),
            AppCommand::CommonSettings => self.notices.push(Notice::SettingsDialog),
            AppCommand::HistoryManage => self.notices.push(Notice::HistoryDialog),
            AppCommand::ProfileManager => self.notices.push(Notice::ProfileManager),
            AppCommand::FontSettings => self.notices.push(Notice::FontDialog),
            AppCommand::ToggleToolbar => self.toggle_toolbar(),
            AppCommand::ToggleStatusBar => self.toggle_status_bar(),
            AppCommand::ToggleTabBar => self.toggle_tab_bar(),
            AppCommand::ToggleFunctionKeys => self.toggle_function_keys(),
            AppCommand::ToggleMinimap => self.toggle_minimap(),
            AppCommand::About => self.notices.push(Notice::About),
            // ウィンドウ操作: 閉じる対象・前面化・整列は全ウィンドウを管理するハブが行う
            AppCommand::QuitAll => {
                self.requests.push(HubRequest::CloseWindows {
                    command: AppCommand::QuitAll,
                });
            }
            AppCommand::ExitApp => {
                self.requests.push(HubRequest::CloseWindows {
                    command: AppCommand::ExitApp,
                });
            }
            AppCommand::WindowManager => self.requests.push(HubRequest::WindowManager),
            // グループ化のときは、今のグループのタブだけが対象
            AppCommand::CloseAll if self.group_info.grouping => {
                self.requests.push(HubRequest::CloseScope {
                    scope: CloseScope::AllInGroup,
                    subject: self.key,
                });
            }
            AppCommand::CloseAll => {
                self.requests.push(HubRequest::CloseWindows {
                    command: AppCommand::CloseAll,
                });
            }
            AppCommand::CloseOthers if self.group_info.grouping => {
                self.requests.push(HubRequest::CloseScope {
                    scope: CloseScope::OthersInGroup,
                    subject: self.key,
                });
            }
            AppCommand::CloseOthers => {
                self.requests.push(HubRequest::CloseWindows {
                    command: AppCommand::CloseOthers,
                });
            }
            // 分けているときは、先にペインを回り、端のペインからほかのウィンドウへ移る
            AppCommand::NextWindow => self.step_window_or_pane(true),
            AppCommand::PrevWindow => self.step_window_or_pane(false),
            AppCommand::Split(menu) => self.split_menu_command(menu),
            AppCommand::ToggleTable => self.toggle_table(),
            AppCommand::ToggleTableHeader => self.toggle_table_header(),
            AppCommand::Table(op) => self.table_op(op),
            AppCommand::WindowList => self.request_window_list(),
            AppCommand::Cascade => self
                .requests
                .push(HubRequest::Arrange(ArrangeKind::Cascade)),
            AppCommand::TileStacked => {
                self.requests
                    .push(HubRequest::Arrange(ArrangeKind::Stacked));
            }
            AppCommand::TileSideBySide => {
                self.requests
                    .push(HubRequest::Arrange(ArrangeKind::SideBySide));
            }
            AppCommand::MinimizeAll => self.requests.push(HubRequest::MinimizeAll),
            // タブ操作: グループテーブルを管理するハブが行う
            AppCommand::NewWindow => self.requests.push(HubRequest::NewGroup),
            AppCommand::CloseGroup => self.requests.push(HubRequest::CloseScope {
                scope: CloseScope::Group,
                subject: self.key,
            }),
            AppCommand::ToggleGroup => self.toggle_tab_group(),
            AppCommand::CloseLeft => self.requests.push(HubRequest::CloseScope {
                scope: CloseScope::LeftOfCurrent,
                subject: self.key,
            }),
            AppCommand::CloseRight => self.requests.push(HubRequest::CloseScope {
                scope: CloseScope::RightOfCurrent,
                subject: self.key,
            }),
            AppCommand::NextGroup => self.requests.push(HubRequest::TabOp(TabOp::NextGroup)),
            AppCommand::PrevGroup => self.requests.push(HubRequest::TabOp(TabOp::PrevGroup)),
            AppCommand::MoveTabRight => self.requests.push(HubRequest::TabOp(TabOp::MoveRight)),
            AppCommand::MoveTabLeft => self.requests.push(HubRequest::TabOp(TabOp::MoveLeft)),
            AppCommand::SeparateTab => self.requests.push(HubRequest::TabOp(TabOp::Separate)),
            AppCommand::JoinNext => self.requests.push(HubRequest::TabOp(TabOp::JoinNext)),
            AppCommand::JoinPrev => self.requests.push(HubRequest::TabOp(TabOp::JoinPrev)),
            AppCommand::CopyFileName => self.copy_file_text(false),
            AppCommand::CopyFilePath => self.copy_file_text(true),
            AppCommand::OpenFolder => self.open_file_folder(),
            // このウィンドウだけの操作
            AppCommand::ToggleTopmost => self.toggle_topmost(),
            AppCommand::MaximizeVertically => {
                self.main_ops.maximize_vertically(self.owner());
                self.note_arranged();
            }
            AppCommand::MaximizeHorizontally => {
                self.main_ops.maximize_horizontally(self.owner());
                self.note_arranged();
            }
            AppCommand::SelectLine => self.select_caret_line(),
            AppCommand::SelectNextMatch => self.select_next_match(),
            AppCommand::CursorsAtLineEnds => self.cursors_at_line_ends(),
            AppCommand::AutoScroll => self.auto_scroll_command(),
            AppCommand::Wheel { dir, page } => self.wheel_command(dir, page),
            AppCommand::FontSize { larger } => self.zoom_by(if larger { 1 } else { -1 }),
            AppCommand::CycleWrapColumn => self.cycle_wrap_column(),
            AppCommand::ToggleSelectionBytes => self.toggle_selection_bytes(),
            AppCommand::ToggleOutline => self.toggle_outline(),
            AppCommand::CloseAndTagJump => self.tag_jump_and_close(),
            AppCommand::FocusSearchBox => self.go_to_search_box(),
            AppCommand::OpenList => self.open_list(),
            AppCommand::CopyKeyBindings => self.copy_key_bindings(),
            AppCommand::ContextMenu => self.request_caret_menu(),
            AppCommand::TabMenu => self.request_tab_menu(),
            AppCommand::UserMenu(number) => self.request_user_menu(number),
            AppCommand::KeyMacroRecord => self.toggle_key_macro_record(),
            // ダイアログは、イベントの処理を抜けてから出す
            AppCommand::KeyMacroSave => self.notices.push(Notice::KeyMacroSave),
            AppCommand::KeyMacroLoad => self.notices.push(Notice::KeyMacroLoad),
            // 実行と、手順だけの行は、まだ何もしない
            AppCommand::KeyMacroRun => self.key_macro_run(),
            AppCommand::MacroStep(_) => {}
        }
        true
    }

    /// カーソルが 2 つ以上なら、主なカーソルだけに戻して描き直す(消えたキャレットと選択を画面に残さない)。
    /// 主なカーソルの選択は残す
    pub(crate) fn collapse_to_primary_cursor(&mut self) {
        if self.editor.collapse_cursors() {
            self.stop_cursor_drag();
            self.reset_blink();
            self.paint_all();
        }
    }

    /// 1 行選択: キャレットのある論理行の全体(改行を含む)を選ぶ
    fn select_caret_line(&mut self) {
        // カーソルが 2 つ以上なら、すべてのカーソルで行を選ぶ
        if self.editor.cursor_count() > 1 {
            self.editor.select_lines_at_cursors();
        } else {
            let line = self.editor.doc.buffer.line_of(self.editor.caret());
            let (start, end) = self.editor.line_span(line);
            self.editor.select_range(start, end);
        }
        self.reset_blink();
        self.paint_all();
    }

    /// 折り返し桁数の切り替え: 今の文書だけ指定桁折り返しにし、桁数をウィンドウ幅 → 最大 → タイプ別設定値の順に切り替える。
    /// 適用した桁数をステータスバーに通知する
    fn cycle_wrap_column(&mut self) {
        let Some(window_cols) = self.window_wrap_cols() else {
            return;
        };
        let view = self.tview();
        let (current, settings_cols) = (view.resolve_wrap(self.wrap_mode), view.wrap_column);
        let cols = config::next_wrap_column(current, window_cols, settings_cols);
        self.set_wrap_mode(config::WrapMode::Column(cols));
        self.status_notice = Some(trf(Id::StatusWrapColumn, &[&cols.to_string()]));
        self.repaint_status();
    }

    /// 今のペインの本文に収まる折り返し桁(右端で折り返すときと同じ求め方)。ペインの区画が無ければ None
    fn window_wrap_cols(&self) -> Option<u32> {
        let visible = self.pane_geometry(self.panes.current)?.visible_cols();
        config::window_wrap_spec_with(visible, self.tview().hang_margin).width()
    }

    pub(crate) fn run_edit(&mut self, c: Command) {
        // 矩形選択中の逆 TAB インデントは何もしない(警告音)
        if matches!(c, Command::Indent { reverse: true, .. }) && self.editor.box_sel().is_some() {
            self.message_box.beep();
            return;
        }
        // 行数の多い矩形の削除・入力と字下げは、裏で求める(大きさが足りなければ、そのまま下で行う)
        if let Some((_, Some(op))) = self.exec(|e, ctx| e.big_op_for(c, ctx))
            && self.try_big(op)
        {
            return;
        }
        // すべて選択・ファイルの先頭と末尾への移動は、動く前の位置を移動履歴に記録する
        if records_jump(c) {
            self.record_jump_origin();
        }
        // スマートインデントは、行の頭の色分けの状態を使う
        if c == Command::Newline {
            self.feed_line_head();
        }
        // 列の操作を元に戻す・やり直すときは、列幅も戻す(当てる前に、次に当たる記録を見ておく)
        let width_steps = self.table_width_keys_for(c);
        // 元に戻す・やり直しで変わった所が隠れたレコードなら、見せる(印の直しのあとに当てる)
        self.table.filter.reveal_edit = matches!(c, Command::Undo | Command::Redo);
        if let Some((before, out)) = self.exec(|e, ctx| e.execute(c, ctx)) {
            if let Some((undo, keys)) = width_steps.filter(|_| out.edited) {
                self.step_widths_for(undo, &keys);
            }
            // 上下のキーで端を越えたときの、ずらす行数(設定)。ほかの呼び出しは最小のまま
            self.scroll_chunk = caret_scroll_lines(c, self.prefs.scroll_lines);
            self.after_command(before, out, true);
            self.scroll_chunk = 1;
        }
        self.table.filter.reveal_edit = false;
    }

    /// キーで打った文字を入れる(矩形選択中は、各行の矩形の左の桁に入れる)
    pub(crate) fn on_text(&mut self, text: &str) {
        // 表のペインでは、本文に文字を入れず、セルの入力欄に入れる
        if self.table_active() {
            self.table_on_text(text);
            return;
        }
        // キーマクロには、本文に入れた文字を 1 つの手順にまとめて記録する
        if self.editor.editable() {
            self.record_text(text);
        }
        // スマートインデントは、行の頭の色分けの状態を使う
        if matches!(text, "{" | "}") {
            self.feed_line_head();
        }
        // 行数の多い矩形への入力は、裏で求める
        if let Some((_, Some(op))) = self.exec(|e, _| e.big_op_for_text(text))
            && self.try_big(op)
        {
            return;
        }
        if let Some((before, out)) = self.exec(|e, ctx| e.type_text_in(text, ctx)) {
            self.after_command(before, out, true);
        }
    }

    /// 2 行以上の選択があるときの Space・Shift+Space は、SPACE インデント・逆 SPACE インデントにする。
    /// 半角空白が入る普通のキー入力のときだけ。変換中・IME で全角空白を入れる動きは妨げない。
    /// 扱ったら true
    pub(crate) fn space_indent(&mut self, text: Option<&str>) -> bool {
        let m = self.modifiers;
        if !is_space_indent(
            m,
            text,
            self.preedit.is_some(),
            self.editor.has_multiline_selection(),
        ) {
            return false;
        }
        // キーと同じ道(`run_command`)を通す。ビューモードでは、受け付けずに扱ったことにする(空白を入れない)
        self.run_command(AppCommand::Edit(Command::Indent {
            space: true,
            reverse: m.shift_key(),
        }));
        true
    }

    /// 本文を丸ごと入れ替えた(`Editor::apply_bulk`)後の共通後処理。`first_changed` は最初に書き換えた位置
    /// (記録しない書き換えでは不明なため None)。バックグラウンド検索の中止、折り返し表と色分け・CSV 区切り表の再構築、
    /// 行番号の桁数(変化時は折り返し桁も)・タイトル・表示位置・点滅を整える。再描画は呼び出し側で行う
    pub(crate) fn after_bulk_swap(&mut self, first_changed: Option<usize>) {
        self.on_text_changed();
        // ミニマップのキャッシュ行も全体が替わった
        self.minimap_invalidate();
        // 折り返している場合は表示行数のテーブルを再構築する
        self.rows_all_changed();
        // 色分けの区切りテーブルも再構築する(最初に変わった行以降をバックグラウンドで再走査)
        self.hl_edited(LineChange::All, 0, first_changed);
        self.search.note_replaced(None);
        // 行数が変わるので、行番号の桁数・表示位置・タイトルを整える(読み込み中は桁数を動かさない)
        let digits = if self.editor.doc.is_loading() {
            self.digits
        } else {
            self.grown_digits()
        };
        if digits != self.digits {
            self.digits = digits;
            // 行番号の欄の幅が変わると、右端の折り返し桁も変わる
            self.sync_wrap();
        }
        self.update_title();
        self.clamp_viewport();
        self.reset_blink();
    }

    /// 「この操作は元に戻せません」の確認(はい・いいえ)を出す。「はい」なら true
    pub(crate) fn ask_no_undo(&self) -> bool {
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNo,
            strings::confirm_title(),
            strings::confirm_no_undo(),
        );
        matches!(answer, Ok(MessageResult::Yes))
    }

    /// 確認を得た操作を実行する(元に戻せない)
    fn run_forced(&mut self, op: PendingOp) {
        // 切り取りだけ、消す前にクリップボードへ書く。削除はクリップボードを触らない
        if op == PendingOp::Cut && self.editor.cursor_count() > 1 {
            // カーソルが 2 つ以上のときは、すべての選択を写す(書けなければ消さない)
            let wrap = self.prefs.copy_wrap_breaks;
            let Some((text, lined)) = self.copy_source(false, wrap) else {
                return;
            };
            if !self.put_text(&text, lined) {
                return;
            }
        } else if let Err(e) =
            clipboard_before_forced(&op, &self.editor, &*self.clipboard, self.owner())
        {
            self.notices
                .push(Notice::Error(strings::copy_failed(&e.to_string())));
            return;
        }
        if let Some((before, out)) = self.exec(|e, ctx| e.force(op, ctx)) {
            self.after_command(before, out, true);
        }
    }

    /// コマンド実行後の後処理: 確認の予約、点滅のリセット、キャレットの可視範囲への追従、変更範囲の再描画
    pub(crate) fn after_command(&mut self, before: Snapshot, out: Outcome, ensure_visible: bool) {
        if let Some(op) = out.confirm {
            self.notices.push(Notice::Confirm(op));
            return;
        }
        // 複数カーソルに入れる量が上限を超えた(何も変えていない)
        if out.too_large {
            self.notices
                .push(Notice::Error(strings::cursor_paste_too_large().to_string()));
            return;
        }
        if !out.moved && !out.edited {
            return;
        }
        // キャレットが移動・編集されたら単語補完ウィンドウを閉じる
        self.close_completion();
        // 本文を書き換えたら、裏の検索は中止する(位置を補正しない)。
        // 折り返しているときは、表示行の数の表を、変わった論理行の分だけ直す
        // 表示行の位置が下でずれるかもしれないか(折り返しているときの描き直しの範囲に使う)
        let mut rows_shifted = false;
        if out.edited {
            self.on_text_changed();
            rows_shifted = self.rows_changed(out.lines);
            // ほかのペインは、見ている文字が動かないように先頭の行をずらす
            self.follow_other_panes(out.lines);
            // 色分けの行頭の状態の区切りも、書き換えた所を直す
            self.hl_edited(out.lines, before.bytes, out.edit_start);
        }
        // 書き換えた行(論理行。書き換えた位置が分からないときは None)
        let edit_line = out.edit_start.map(|p| self.editor.doc.buffer.line_of(p));
        // 色分けで、書き換えた行の終わりの状態が変わったとき(`/*` を打った、など)も、下の行の色が変わる。
        // 書き換えた行が分からない(先頭の行と違う)ときも、下まで描き直す
        let hl_to_end = out.edited
            && ((before.end_state.is_some()
                && (edit_line != Some(before.first_line)
                    || self.hl_next_head(before.first_line) != before.end_state))
                || (before.csv_end.is_some()
                    && (edit_line != Some(before.first_line)
                        || self.csv_next_head(before.first_line) != before.csv_end)));
        if out.edited {
            // ミニマップは、書き換えた行(行数変化・下の表示行のずれ・色分け状態の変化がある場合はそこから下)を再構築する
            self.minimap_edited(out.lines, rows_shifted || hl_to_end);
        }
        self.reset_blink();
        let Some(geo) = self.geometry() else { return };
        let doc = &self.editor.doc;
        let lines = doc.buffer.len_lines();
        // 行数が変わって行番号の桁数が変わったら、全体を描き直す(読み込み中は桁数を動かさない)
        let digits = if doc.is_loading() {
            self.digits
        } else {
            self.grown_digits()
        };
        let digits_changed = digits != self.digits;
        self.digits = digits;
        if digits_changed {
            // 行番号の欄の幅が変わると、右端の折り返し桁も変わる
            self.sync_wrap();
        }
        let wrapped = self.rows.spec().is_on();
        if wrapped && out.edited {
            // 先頭の行が短くなって、先頭の表示行の番号が収まらなくなったときの直し
            self.clamp_viewport();
        }
        if self.editor.doc.modified != before.modified {
            self.update_title();
        }
        // 表ペイン(現在のペインが表、またはいずれかのペインが表で本文が書き換わった場合):
        // 書き換えでずれた現在セル(元に戻す・やり直しは変更箇所のセル)を本文キャレットから再計算し、表示範囲をクランプして全体を再描画する
        if self.table_active() || (out.edited && self.any_table()) {
            if out.edited {
                // 元に戻す・やり直しで変わった所が、印を直したあとに隠れたレコードなら、見せる
                if std::mem::take(&mut self.table.filter.reveal_edit) {
                    self.reveal_caret_record();
                }
                self.table_resync_cells(false);
            }
            self.table_clamp_all();
            // 今のペインが本文なら、キャレットを見える位置へ。書き換えのあとは、隠れたレコードを見せない
            if ensure_visible {
                self.table.filter.suppress_reveal = out.edited;
                self.ensure_caret_visible();
                self.table.filter.suppress_reveal = false;
            }
            // 印を捨てて掛け直す途中でなければ、条件があるのに印が無いときは掛け直す(元に戻す・やり直しで条件が戻った)
            self.table_filter_settle();
            self.paint_all();
            return;
        }
        // 本文が短くなったら、横スクロール範囲を表示中の行の最大桁に再設定する(縮まないままだと行末の右に余白が残るため)。
        // バイト数が減らない置換で桁だけ減る編集は対象外
        let mut hbar_dirty = false;
        if out.edited
            && !wrapped
            && self.editor.doc.buffer.len_bytes() < before.bytes
            && let Some(cols) = self.with_params(visible_max_cols)
            && cols != self.max_cols
        {
            self.max_cols = cols;
            hbar_dirty = true;
            let left_before = self.viewport.left_col;
            self.clamp_viewport();
            if self.viewport.left_col != left_before {
                self.paint_all();
                return;
            }
        }
        let scrolled = ensure_visible && self.ensure_caret_visible();
        if digits_changed || scrolled {
            self.paint_all();
            return;
        }
        // 変わった行: 実行前後の選択と書き換えた行。行数が変わったら、そこから下はずれるので下端まで
        let buf = &self.editor.doc.buffer;
        let sel = self.editor.selection();
        let first = [
            before.first_line,
            buf.line_of(sel.start()),
            edit_line.unwrap_or(usize::MAX),
        ]
        .into_iter()
        .min()
        .unwrap_or(0);
        // 折り返しているときに書き換えたら、表示行の数が変わりうるので、下はずれる。
        // 1つの論理行内の編集で、その行の表示行数が変わらなかったとき(`rows_shifted` が false)は、その行だけ
        // 本文全体を入れ替えた書き換え(まとめた置換、矩形・字下げの一括)も、どこが変わったか分からないので下まで
        // (色分けで書き換えた行の終わりの状態が変わったとき・書き換えた行が分からないときは、`hl_to_end` で下まで描き直す)
        // 複数カーソルの操作のあとは、本文の全体を描き直す
        let multi = before.cursors > 1 || self.editor.cursor_count() > 1;
        let to_end = lines != before.lines
            || (wrapped && out.edited && rows_shifted)
            || out.lines == LineChange::All
            || hl_to_end
            || (multi && out.edited);
        let last = if wrapped {
            // 論理行の変わった範囲(前後 1 行ずつを含む)の終わりまで
            layout::repaint_last_line(
                before.last_line,
                buf.line_of(sel.end()),
                edit_line,
                out.lines,
            )
        } else {
            [
                before.last_line,
                buf.line_of(sel.end()),
                edit_line.unwrap_or(0),
            ]
            .into_iter()
            .max()
            .unwrap_or(0)
        };
        let mut rects = Vec::new();
        let body = if multi {
            Some(geo.rows_area())
        } else if wrapped {
            // 折り返しているときは、書き換えの始まりがある表示行から描き直す(同じ論理行の中の、それより上の表示行は
            // 変わらない。超長い行では、論理行の最初の表示行が画面の上の外にあるので、全体を描かないで済む)
            let start = layout::repaint_start_byte(before.sel_start, out.edit_start, sel.start());
            let start = self.editor.doc.buffer.align_down(start);
            self.rows_rect_from_byte(&geo, start, (!to_end).then_some(last))
        } else {
            self.lines_rect(&geo, first, (!to_end).then_some(last))
        };
        if let Some(r) = body {
            rects.push(r);
        }
        rects.push(geo.status());
        if to_end {
            rects.push(geo.vbar());
        }
        if hbar_dirty {
            rects.push(geo.hbar());
        }
        // キャレットが動いたらルーラーの桁インジケーターも再描画する(1 行分で軽い)
        if geo.ruler && out.moved {
            rects.push(geo.ruler_area());
        }
        // 他のペインは変更行が見えているときだけ再描画する
        if out.edited {
            let others = self.other_pane_rects(first, (!to_end).then_some(last), to_end);
            rects.extend(others);
        }
        self.paint(&rects);
        self.update_ime_area();
    }

    /// 行 `first` から `last`(None なら画面の下端)までの、画面上の矩形(行番号と本文)。
    /// 折り返しているときは、表示行の単位で出す
    pub(crate) fn lines_rect(
        &self,
        geo: &reppuu_view::Geometry,
        first: usize,
        last: Option<usize>,
    ) -> Option<Rect> {
        let spec = self.rows.spec();
        match self.gfx.as_ref() {
            Some(gfx) if spec.is_on() => {
                let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
                    .with_rules(self.rows.rules());
                layout::rows_rect(geo, &layout, &self.viewport, first, last)
            }
            _ => layout::lines_rect(geo, self.viewport.top_line, first, last),
        }
    }

    /// 折り返しているとき、本文の位置 `start` がある表示行から、論理行 `last`(None なら画面の下端)までの、
    /// 画面上の矩形(行番号と本文)。画面の外なら None
    fn rows_rect_from_byte(
        &self,
        geo: &reppuu_view::Geometry,
        start: usize,
        last: Option<usize>,
    ) -> Option<Rect> {
        let gfx = self.gfx.as_ref()?;
        let layout =
            RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, self.rows.spec())
                .with_rules(self.rows.rules());
        let (row, _) = layout.locate(start, false);
        layout::rows_rect_from(geo, &layout, &self.viewport, row, last)
    }

    /// 今の状態で描画の入力(`ScreenParams`)を作って `f` に渡す。キャレットの位置・ステータスバーの欄の矩形を求めるのに使う
    pub(crate) fn with_params<R>(&self, f: impl FnOnce(&ScreenParams) -> R) -> Option<R> {
        let (geo, gfx) = (self.geometry()?, self.gfx.as_ref()?);
        let params = ScreenParams {
            doc: &self.editor.doc,
            geometry: &geo,
            columns: &gfx.columns,
            viewport: &self.viewport,
            edit: EditView {
                selection: self.editor.selection(),
                cursors: self.editor.extra_cursors(),
                overwrite: self.editor.is_overwrite(),
                recording: self.macro_recording,
                caret_visible: true,
                preedit: self.preedit.as_ref(),
                save_percent: self.save_percent(),
                caret_upstream: self.editor.caret_upstream(),
                symbols: self.symbols,
                guides: self.guides,
                zoom_percent: config::zoom_percent(gfx.font.size_pt, self.base_font_pt),
                box_sel: self.editor.box_sel(),
                free_col: self.editor.free_col(),
                status: self.status_options(),
                ..EditView::plain()
            },
            wrap: self.wrap_view(),
            palette: &self.palette,
        };
        Some(f(&params))
    }

    /// キャレットが画面の外にあれば、見える位置までスクロールする(描き直しは呼び出し側)
    pub(crate) fn ensure_caret_visible(&mut self) -> bool {
        // 表のペインには、本文の表示の位置は無い。本文の選択が動いていたら(検索・ジャンプなど)、その位置のセルを
        // 今のセルにして見せる(描き直しは呼び出し側)
        if self.table_active() {
            // 検索・ジャンプなどが隠れたレコードへ移ったら、そのレコードを見せる
            if !self.table.filter.suppress_reveal {
                self.reveal_caret_record();
            }
            self.table_resync_cells(false);
            return false;
        }
        let (Some(geo), Some(gfx)) = (self.geometry(), self.gfx.as_ref()) else {
            return false;
        };
        // 検索パネルが上端を隠しているときは、その下に入れる
        let hidden = self.panel_hidden_rows(&geo);
        let spec = self.rows.spec();
        let new = if spec.is_on() {
            // 折り返しているとき: 変換中の文字列を含めたキャレットの表示行で追う
            let Some((target, col)) = self.with_params(caret_row).flatten() else {
                return false;
            };
            let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec)
                .with_rules(self.rows.rules());
            layout::follow_caret_rows(self.viewport, &geo, &layout, target, col, hidden)
        } else {
            let (line, col) = self.editor.caret_line_col(&gfx.columns);
            layout::follow_caret_below(self.viewport, &geo, line, col, hidden)
        };
        let old = self.viewport;
        // 上下のキーで端を越えたときは、設定の行数だけずらす
        let new = if self.scroll_chunk > 1 {
            self.scroll_by_chunk(&geo, old, new, hidden)
        } else {
            new
        };
        let changed = new != old;
        self.viewport = new;
        if changed {
            // 同期の相手のペインも、同じ位置にそろえる
            self.sync_scroll_after(self.panes.current, old, new);
        }
        changed
    }

    /// キャレットが端を越えて、最小だけずらした表示位置 `new`(今は `old`)を、設定の行数(`scroll_chunk`)だけずらした位置にする。
    /// 端を 1 回の上下の動き(1〜2 行)で越えたときだけ(遠くから戻るスクロールは最小のまま)。
    /// 画面の行数より多くはずらさない(キャレットが画面の外に出ない)。範囲の外は収める
    fn scroll_by_chunk(
        &mut self,
        geo: &reppuu_view::Geometry,
        old: reppuu_view::Viewport,
        new: reppuu_view::Viewport,
        hidden: usize,
    ) -> reppuu_view::Viewport {
        let rows = geo.full_rows();
        let Some(d) = self
            .top_distance(geo, &old, &new, 3)
            .filter(|d| (1..=2).contains(&d.abs()))
        else {
            return new;
        };
        let extra = (self.scroll_chunk - 1).min(rows.saturating_sub(1 + hidden)) as i64;
        self.viewport = new;
        let (top, row) = self.step_top(if d > 0 { extra } else { -extra });
        let mut moved = reppuu_view::Viewport {
            top_line: top,
            top_row: row,
            ..new
        };
        moved.clamp(&self.view_limits(geo));
        self.viewport = old;
        moved
    }

    /// キャレットの行がウィンドウの縦の中央付近に来るようスクロールする(キャレットは動かさない)
    pub(crate) fn center_caret_line(&mut self) {
        if self.table_active() {
            return;
        }
        let (Some(geo), Some(gfx)) = (self.geometry(), self.gfx.as_ref()) else {
            return;
        };
        let vp = self.viewport;
        let pad = geo.top_pad;
        let at = if self.rows.spec().is_on() {
            let Some((target, _)) = self.with_params(caret_row).flatten() else {
                return;
            };
            (target.line + pad, target.row)
        } else {
            let (line, _) = self.editor.caret_line_col(&gfx.columns);
            (line + pad, 0)
        };
        // キャレットの行を先頭にした位置から、ウィンドウ高さの半分だけ戻した位置を先頭にする
        self.viewport = reppuu_view::Viewport {
            top_line: at.0,
            top_row: at.1,
            left_col: vp.left_col,
        };
        let (top, row) = self.step_top(-((geo.full_rows() / 2) as i64));
        self.viewport = vp;
        self.scroll_to_pos(top, row, vp.left_col);
    }

    // ---- クリップボード ----

    /// 選択範囲をクリップボードへコピーする(改行は文書のまま。設定がオンなら折り返し位置に改行を付ける)。
    /// 失敗時はエラー通知を予約して false
    fn copy_selection(&mut self) -> bool {
        let wrap = self.prefs.copy_wrap_breaks;
        match self.copy_source(false, wrap) {
            Some((text, lined)) => self.put_text(&text, lined),
            None => false,
        }
    }

    /// 矩形の中の文字を、矩形の印つきでクリップボードに置く(幅 0 の矩形は何もしない)
    pub(crate) fn copy_box(&mut self) -> bool {
        let Some((_, text)) = self.exec(|e, ctx| e.box_text(ctx)) else {
            return false;
        };
        let (Some(text), Some(bs)) = (text, self.editor.box_sel()) else {
            return false;
        };
        if bs.is_zero_width() {
            return false;
        }
        self.put_box_text(&text)
    }

    pub(crate) fn cut(&mut self) {
        if self.editor.box_sel().is_some() {
            // 矩形: コピーしてから消す(幅 0 なら、消すのは矩形を外すだけ)
            if !self.editor.editable() {
                return;
            }
            // 行数が多いときは、裏で文字列と削除を求める(幅 0 の矩形は小さい扱い。ここには来ない)
            if self.editor.box_sel().is_some_and(|b| !b.is_zero_width())
                && self.try_big(BigOp::BoxCut)
            {
                return;
            }
            if !self.copy_box() {
                return;
            }
            self.run_edit(Command::Delete);
            return;
        }
        let sel = self.editor.selection();
        if !self.editor.editable() {
            return;
        }
        if self.editor.cursor_count() > 1 {
            self.cut_at_cursors();
            return;
        }
        if sel.is_empty() {
            // 選択が無いときは、設定がオンならキャレットの論理行を、行の印つきで写して消す
            if !self.prefs.copy_no_selection {
                return;
            }
            let Some((_, Some(text))) = self.exec(|e, ctx| e.caret_line_text(ctx)) else {
                return;
            };
            if !self.put_text(&text, true) {
                return;
            }
            if let Some((before, out)) = self.exec(|e, ctx| e.delete_caret_line(ctx, false)) {
                self.after_command(before, out, true);
            }
            return;
        }
        // Undo の上限を超える大きさなら、コピーも削除もせず、確認を待つ
        if self.editor.history().exceeds_limit(sel.len()) {
            self.notices.push(Notice::Confirm(PendingOp::Cut));
            return;
        }
        if !self.copy_selection() {
            return;
        }
        if let Some((before, out)) = self.exec(|e, _| e.delete_selection(false)) {
            self.after_command(before, out, true);
        }
    }

    /// カーソルが 2 つ以上のときの切り取り。コピーと同じ文字列をコピーしてから、対象範囲(選択が 1 つも無く
    /// 行単位コピーになった場合はカーソルのある論理行)を削除する。クリップボードに書けなければ削除しない
    fn cut_at_cursors(&mut self) {
        let selected: usize = self.selections().map(|s| s.end() - s.start()).sum();
        // Undo の上限を超える大きさなら、コピーも削除もせず、確認を待つ
        if selected > 0 && self.editor.history().exceeds_limit(selected) {
            self.notices.push(Notice::Confirm(PendingOp::Cut));
            return;
        }
        let wrap = self.prefs.copy_wrap_breaks;
        let Some((text, lined)) = self.copy_source(false, wrap) else {
            return;
        };
        if !self.put_text(&text, lined) {
            return;
        }
        let done = if lined {
            self.exec(|e, ctx| e.delete_caret_line(ctx, false))
        } else {
            self.exec(|e, _| e.delete_selection(false))
        };
        if let Some((before, out)) = done {
            self.after_command(before, out, true);
        }
    }

    /// すべてのカーソルの選択(主なカーソルが先。選択の無いカーソルのものは空)
    pub(crate) fn selections(&self) -> impl Iterator<Item = Selection> + '_ {
        std::iter::once(self.editor.selection())
            .chain(self.editor.extra_cursors().iter().map(|c| c.sel))
    }

    /// 位置 `pos` を中に含むカーソルの選択(選択の終わりの境目は含まない)
    pub(crate) fn selection_at(&self, pos: usize) -> Option<Selection> {
        self.selections()
            .find(|s| s.start() <= pos && pos < s.end())
    }

    /// 貼り付け。矩形の印のある文字列は Ctrl+V でも矩形で貼る。`force_box`(Shift+F9)は印が無くても矩形で貼る
    fn paste(&mut self, force_box: bool) {
        if !self.editor.editable() {
            return;
        }
        let text = match self.clipboard.get_text(self.owner()) {
            Ok(Some(t)) => t,
            // 文字列が無く、エクスプローラーでコピーしたファイル・フォルダーがあれば、パス名を入れる
            Ok(None) => {
                self.paste_clipboard_paths();
                return;
            }
            Err(e) => {
                self.notices
                    .push(Notice::Error(strings::paste_failed(&e.to_string())));
                return;
            }
        };
        // 印を読むのは、形式があるかだけ(中身は読まない)。
        // カーソルが 2 つ以上のときは、矩形の印を見ず、ふつうの文字列として貼る
        let boxed = self.editor.cursor_count() == 1
            && paste_as_box(&*self.clipboard, self.owner(), force_box);
        // 行数の多い矩形貼り付けは、裏で求める
        if boxed && self.try_big(BigOp::BoxPaste(text.clone())) {
            return;
        }
        let convert = self.prefs.paste_convert_eol;
        // 行ごと写した文字列(行の印あり)は、設定がオンなら、キャレットの行の前に入れる。
        // 改行は、設定がオンならここでそろえる(確認のあとの再実行も、そろえ終えた形)
        if !boxed
            && self.prefs.line_mode_paste
            && self.clipboard.has_line_mark(self.owner()).unwrap_or(false)
        {
            let line_text = if convert {
                normalize_eol_with(
                    &text,
                    self.editor.doc.input_eol,
                    self.editor.doc.buffer.eol_mode(),
                )
            } else {
                text.clone()
            };
            if let Some((before, Some(out))) = self.exec(|e, _| e.paste_line(&line_text, false)) {
                self.after_command(before, out, true);
                return;
            }
        }
        let done = if boxed {
            self.exec(|e, ctx| e.paste_box(&text, ctx, false))
        } else if convert {
            self.exec(|e, ctx| e.paste_in(&text, ctx))
        } else {
            self.exec(|e, ctx| e.paste_raw_in(&text, ctx))
        };
        if let Some((before, out)) = done {
            self.after_command(before, out, true);
        }
    }

    // ---- 通知 ----

    /// キューに積まれた通知を表示する。イベント処理後(`about_to_wait`)に呼び、閉じたら再描画する。
    /// モーダルループを回したか(何か表示したか)を返す。呼び出し側は表示していたらイベントループを起こす(`UserEvent::Wake`)。
    /// `block_others` は OS のダイアログ表示前に `true`、閉じた後に `false` で呼ぶ
    /// (表示中に他ウィンドウの操作をブロックするため。ポップアップメニューでは呼ばない)
    pub(crate) fn show_notices(&mut self, block_others: &mut dyn FnMut(bool)) -> bool {
        let shown = self.show_queued_notices(block_others);
        // 通知表示の完了を待っていたキーマクロをここから再開する
        self.macro_resume();
        shown
    }

    /// `show_notices` のうち、キュー内の通知を順に表示する本体
    fn show_queued_notices(&mut self, block_others: &mut dyn FnMut(bool)) -> bool {
        let owner = self.owner();
        let mut shown = false;
        while let Some(notice) = self.notices.take() {
            shown = true;
            let modal = notice.is_modal();
            if modal {
                block_others(true);
                // 再描画フラグが残ったままモーダルに入らない(自ウィンドウ。他ウィンドウは `block_others` 内でハブが同様に処理)
                self.settle_for_modal();
            }
            match notice {
                Notice::Error(message) => {
                    let _ = self.message_box.show(
                        owner,
                        MessageKind::Error,
                        MessageButtons::Ok,
                        strings::error_title(),
                        &message,
                    );
                }
                Notice::Confirm(op) => {
                    if self.ask_no_undo() {
                        self.run_forced(op);
                    }
                }
                Notice::ConfirmBig => self.confirm_big(),
                Notice::ConfirmTable => self.confirm_table(),
                Notice::SaveAs => self.save_as_flow(),
                Notice::Guarded(action) => self.guarded(action),
                Notice::Open(target) => self.open_target(target),
                Notice::SaveFailed(message) => {
                    let answer = self.message_box.show(
                        owner,
                        MessageKind::Error,
                        MessageButtons::YesNo,
                        strings::error_title(),
                        &message,
                    );
                    if matches!(answer, Ok(MessageResult::Yes)) {
                        self.save_as_flow();
                    }
                }
                Notice::EolMenu { x, y } => self.eol_menu(x, y),
                Notice::CustomMenu { menu, x, y } => self.show_custom_menu(menu, x, y),
                Notice::About => {
                    let _ = self.message_box.show(
                        owner,
                        MessageKind::Info,
                        MessageButtons::Ok,
                        strings::about_title(),
                        &strings::about_text(env!("CARGO_PKG_VERSION")),
                    );
                }
                Notice::TypeList => self.type_list_dialog(),
                Notice::TypeSettings(index) => self.type_settings_dialog(index),
                Notice::SettingsDialog => self.settings_dialog(),
                Notice::HistoryDialog => self.history_dialog(),
                Notice::ProfileManager => self.profile_manager_dialog(),
                Notice::FontDialog => self.font_dialog(),
                Notice::KeyMacroSave => self.key_macro_save(),
                Notice::KeyMacroLoad => self.key_macro_load(),
                Notice::ConfirmLargeOpen(request) => self.confirm_large_open(&request),
                Notice::RecentFile(record) => self.open_recent_file(&record),
                Notice::RecentFolder(folder) => self.open_recent_folder(folder),
                Notice::ToolbarDropdown { x, y } => self.toolbar_dropdown(x, y),
                Notice::TabList { x, y, paths } => self.tab_list_popup(x, y, paths),
                Notice::WordHistory(id) => self.show_word_history(id),
                Notice::GrepPanel(args) => self.open_grep_panel_with(&args),
                Notice::Command(cmd) => self.run_command(cmd),
                Notice::GrepFolderDialog => self.grep_folder_dialog(),
                Notice::GrepEncodingMenu => self.grep_encoding_menu(),
                Notice::GrepCodePage => self.grep_code_page_dialog(),
                Notice::ReopenCodePage => self.reopen_code_page(),
                Notice::DockUnify => self.dock_unify(),
                Notice::WindowList { x, y } => self.show_window_list(x, y),
                Notice::EncodingMismatch {
                    path,
                    now,
                    last,
                    restore,
                } => self.encoding_mismatch(&path, now, last, restore),
                Notice::Reopen(code) => self.reopen(code),
                Notice::Save => self.save_command(),
                Notice::SaveAndClose => self.save_and_close(),
                Notice::FileProperties => self.file_properties_dialog(),
                Notice::Browse => self.browse_file(),
                Notice::OpenUrl(url) => self.open_url(&url),
                Notice::OpenTerminal { kind, admin } => self.open_terminal(kind, admin),
                Notice::Loss(info) => self.loss_confirm(info),
                Notice::OverwriteChanged => self.overwrite_changed_confirm(),
                Notice::BackupConfirm { source, backup } => self.backup_confirm(&source, &backup),
                Notice::BackupFailed => self.backup_failed_confirm(),
                Notice::RecoverAsk(found) => self.recover_ask(found),
                Notice::LockFailed { path, mode } => self.lock_failed_notice(&path, mode),
                Notice::FileUpdated { epoch, stamp } => self.update_dialog_flow(epoch, stamp),
                Notice::Charset => self.charset_dialog(),
                Notice::ControlCode => self.control_code_dialog(),
                Notice::DiffDialog(values) => self.diff_dialog(values),
                Notice::CompareDialog => self.compare_dialog(),
                Notice::ExecDialog => self.exec_dialog(),
                Notice::TagList(open) => self.tag_list_dialog(*open),
                Notice::TableFilter { col, from_button } => {
                    self.table_filter_dialog(col, from_button);
                }
                Notice::MakeTags => self.make_tag_dialog(),
                Notice::SqlPlusRun { asked } => self.sqlplus_run(asked),
                Notice::ExtHelp(kind) => self.ext_help(kind),
                Notice::Manual(page) => self.open_manual(page),
                Notice::FileTreeSettings => self.file_tree_settings_dialog(),
                Notice::DragOut {
                    text,
                    boxed,
                    can_move,
                    from,
                } => self.drag_out(&text, boxed, can_move, from),
                Notice::DropMenu { x, y, pos, paths } => self.drop_files_menu(x, y, pos, paths),
                Notice::DecodeSave { uu } => self.decode_save_flow(uu),
                Notice::Message(message) => {
                    let _ = self.message_box.show(
                        owner,
                        MessageKind::Info,
                        MessageButtons::Ok,
                        strings::error_title(),
                        &message,
                    );
                }
                Notice::ConfirmBulk => self.confirm_bulk(),
                Notice::RegexError(message) => {
                    let _ = self.message_box.show(
                        owner,
                        MessageKind::Error,
                        MessageButtons::Ok,
                        strings::regex_error_title(),
                        &message,
                    );
                }
            }
            if modal {
                block_others(false);
                self.restore_after_modal();
            }
        }
        if shown {
            self.paint_all();
        }
        shown
    }

    // ---- 入力改行コード(ステータスバーの右クリック) ----

    /// ステータスバーの改行コードの欄の矩形(物理ピクセル)
    fn eol_field_rect(&self) -> Option<Rect> {
        self.with_params(status_eol_rect)
    }

    /// ステータスバーの文字コードの欄の矩形(物理ピクセル)
    fn encoding_field_rect(&self) -> Option<Rect> {
        self.with_params(status_encoding_rect)
    }

    /// ステータスバーの挿入/上書きの欄の矩形(物理ピクセル)
    fn mode_field_rect(&self) -> Option<Rect> {
        self.with_params(status_mode_rect)
    }

    /// ステータスバーの欄のクリック。文字コードの欄のダブルクリックで「文字コードの指定」のダイアログを予約し、
    /// 挿入/上書きの欄のダブルクリックで挿入/上書きを切り替える(読み込み中は何もしない)
    fn status_click(&mut self, x: i32, y: i32) {
        if self.editor.doc.is_loading() {
            return;
        }
        // 記録中の欄のダブルクリックで、キーマクロの記録を終える
        if self.macro_recording
            && self
                .with_params(status_rec_rect)
                .is_some_and(|rec| rec.contains_point(x, y))
        {
            let now = Instant::now();
            if self.is_double_click(self.last_status_click, now) {
                self.last_status_click = None;
                self.toggle_key_macro_record();
            } else {
                self.last_status_click = Some((now, self.mouse));
            }
            return;
        }
        let (Some(encoding), Some(mode)) = (self.encoding_field_rect(), self.mode_field_rect())
        else {
            return;
        };
        let Some(action) = status_action(&encoding, &mode, x, y) else {
            self.last_status_click = None;
            return;
        };
        let now = Instant::now();
        if self.is_double_click(self.last_status_click, now) {
            self.last_status_click = None;
            match action {
                StatusAction::Charset => self.notices.push(Notice::Charset),
                StatusAction::ToggleOverwrite => {
                    self.run_command(AppCommand::Edit(Command::ToggleOverwrite));
                }
            }
        } else {
            self.last_status_click = Some((now, self.mouse));
        }
    }

    /// 右ボタンを押した。本文の上なら、左クリックと同じくキャレットを移して選択を外す。
    /// ただし選択(矩形を含む)の内側なら、選択を残す。メニューは、離したときに出す(`on_right_release`)
    pub(crate) fn on_right_press(&mut self) {
        // 説明の枠を出していれば、メニューの項目を足すかをここで決める(押すとキャレットが動いて、枠が消えるため)
        self.keyhelp.hold_for_menu();
        self.right_in_text = false;
        self.right_stroke = None;
        // ドラッグ&ドロップの最中の右ボタンは、取りやめ
        if self.dnd_cancel() {
            return;
        }
        self.close_completion();
        let Some(geo) = self.geometry() else { return };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        self.clear_status_notice();
        self.end_isearch();
        // タブバーの帯の中は、タブバーが扱う(タブならそのウィンドウを前に出す)
        if self.tabbar_right_down(x, y) {
            return;
        }
        // 表のペイン(セル・帯・隅): 押したペインを今のペインにし、範囲の外なら今のセルを動かす(本文のキャレットは動かさない)
        if !self.panel_contains(x, y) && self.table_right_press(x, y) {
            return;
        }
        let t = geo.text_area();
        let inside_text = t.contains_point(x, y);
        if !inside_text || self.panel_contains(x, y) || self.preedit.is_some() {
            return;
        }
        self.right_in_text = true;
        // 本文の上で押したなら、離したときに引くキー(押したときの修飾つき)を覚える
        self.right_stroke = self
            .mouse_over_text_body()
            .then(|| keytable::stroke_with_mods(KeyBase::RightClick, self.modifiers));
        if self.panel_focus {
            self.set_panel_focus(false);
        }
        self.blur_search_box();
        // 表のペイン(のスクロールバーなど)では、右クリックで本文のキャレットを動かさない
        if self.table_active() || self.mouse_in_selection() {
            return;
        }
        let Some((pos, upstream)) = self.mouse_text_pos() else {
            return;
        };
        let before = self.begin_snapshot();
        self.editor.set_caret_at(pos, false, upstream);
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
    }

    /// マウスの位置が、いまの選択(矩形を含む)の内側か。選択の終わりの境目は外側とする
    fn mouse_in_selection(&self) -> bool {
        if let Some(b) = self.editor.box_sel() {
            let Some((row, x_cols)) = self.mouse_row_x() else {
                return false;
            };
            return !b.is_zero_width()
                && b.top() <= row
                && row <= b.bottom()
                && f64::from(b.left()) <= x_cols
                && x_cols < f64::from(b.right());
        }
        self.mouse_text_pos()
            .is_some_and(|(pos, _)| self.selection_at(pos).is_some())
    }

    /// 今のペインでの右クリックメニュー番号(本文のペインは右クリックメニュー、表のペインは表の右クリックメニュー)
    pub(crate) fn context_menu_index(&self) -> usize {
        if self.menu_facts().table {
            custommenu::MENU_TABLE_CONTEXT
        } else {
            custommenu::MENU_CONTEXT
        }
    }

    /// 今のペインの右クリックのメニューを、位置 (`x`, `y`) に出すよう予約する
    fn push_context_menu(&mut self, x: i32, y: i32) {
        // 説明の項目を足すかは、現在表示中の説明枠で再判定する(前回の右クリックのコピーは使わない)
        self.keyhelp.hold_for_menu();
        let menu = self.context_menu_index();
        self.notices.push(Notice::CustomMenu { menu, x, y });
    }

    /// 今のペインの右クリックのメニュー(アプリケーションキーのときは、キャレットの位置)を予約する
    pub(crate) fn request_caret_menu(&mut self) {
        let Some((x, y)) = self.caret_menu_pos() else {
            return;
        };
        self.push_context_menu(x, y);
    }

    /// タブメニューを予約する。タブバーが出ていれば今のタブの下、無ければキャレットの位置
    pub(crate) fn request_tab_menu(&mut self) {
        let Some((x, y)) = self.tab_menu_key_pos().or_else(|| self.caret_menu_pos()) else {
            return;
        };
        self.notices.push(Notice::CustomMenu {
            menu: custommenu::MENU_TAB,
            x,
            y,
        });
    }

    /// メニュー 1〜23 の `number` 番目を、キャレットの位置に出すよう予約する
    pub(crate) fn request_user_menu(&mut self, number: u8) {
        let Some((x, y)) = self.caret_menu_pos() else {
            return;
        };
        self.notices.push(Notice::CustomMenu {
            menu: custommenu::MENU_USER_FIRST + usize::from(number) - 1,
            x,
            y,
        });
    }

    /// ウィンドウ一覧のポップアップ(メニューの「ウィンドウの一覧...」)を、キャレットの位置(見えていなければ本文の左上)に予約する
    pub(crate) fn request_window_list(&mut self) {
        let Some((x, y)) = self.caret_menu_pos() else {
            return;
        };
        self.notices.push(Notice::WindowList { x, y });
    }

    /// ポップアップを出す位置(ウィンドウの内側の座標。物理ピクセル): キャレットの下。見えていなければ本文の左上
    pub(crate) fn caret_menu_pos(&self) -> Option<(i32, i32)> {
        let geo = self.geometry()?;
        // 表のペインは、今のセルの左下
        if let Some(pos) = self.table_cell_menu_pos() {
            return Some(pos);
        }
        Some(if let Some(r) = self.with_params(caret_rect).flatten() {
            (r.x, r.bottom())
        } else {
            let t = geo.text_area();
            (t.x, t.y)
        })
    }

    /// ウィンドウ一覧のポップアップを出す(メニューバーの一覧と同じ並び・文字・印)。選ばれたら、そのウィンドウを前に出すよう頼む
    fn show_window_list(&mut self, x: i32, y: i32) {
        let items = winlist::window_popup(&self.windows, self.key, &self.name_style());
        match self.popup_menu.show(self.owner(), &items, x, y) {
            Ok(Some(i)) => {
                if let Some(info) =
                    winlist::popup_window(&self.windows, i).and_then(|n| self.windows.get(n))
                {
                    self.requests.push(HubRequest::Activate(info.key));
                }
            }
            Ok(None) => {}
            Err(e) => self
                .notices
                .push(Notice::Error(strings::menu_failed(&e.to_string()))),
        }
    }

    /// カスタムメニューの `menu` 番目を、位置 (`x`, `y`) に出す。灰色と印は、いまの状態から決める。項目が 1 つも無ければ出さない。
    /// 選ばれたら、キーと同じコマンドを呼ぶ(ほかのメニューを出す項目は、同じ位置にそのメニューを出す)
    pub(crate) fn show_custom_menu(&mut self, menu: usize, x: i32, y: i32) {
        if menu == custommenu::MENU_TAB {
            self.hide_tab_tip();
        }
        let (items, commands) = menu::popup_of(menu, &self.menu_facts(), self.prefs.menu_icon);
        if !items.is_empty() {
            // 右クリックを受けたとき説明の枠を出していれば、タイプの設定の位置に、説明のための項目を足す
            let (items, commands) = match self.keyhelp.menu_place() {
                Some(place) if menu == custommenu::MENU_CONTEXT => {
                    crate::keyhelp::add_menu_items(place, items, commands)
                }
                _ => (items, commands),
            };
            match self.popup_menu.show(self.owner(), &items, x, y) {
                Ok(Some(i)) => {
                    if let Some(Some(cmd)) = commands.get(i).copied() {
                        if menu == custommenu::MENU_TAB {
                            self.clear_status_notice();
                        }
                        match custommenu::menu_of_command(cmd) {
                            Some(next) => {
                                self.notices.push(Notice::CustomMenu { menu: next, x, y });
                            }
                            None => self.run_command(cmd),
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => self
                    .notices
                    .push(Notice::Error(strings::menu_failed(&e.to_string()))),
            }
        }
        // 持っていた説明の中身は、メニューを閉じて選んだ項目を行ったあとで捨てる
        self.keyhelp.take_menu();
    }

    /// 右ボタンを離した。本文の上で押していたなら、右クリックのメニューを予約する。
    /// そうでなく、ステータスバーの改行コードの欄の上なら、入力改行コードを選ぶメニューを予約する。
    /// 読み込み中は出さない(読み終えたときに、入力改行コードが決まるため)
    pub(crate) fn on_right_release(&mut self) {
        if self.tabbar_right_up() {
            return;
        }
        if std::mem::take(&mut self.right_in_text) {
            let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
            // 押したときのキーの割り当てを引く(覚えたキーが無ければ、右クリックのメニュー)
            match self.right_stroke.take().map(keytable::lookup_text) {
                None => self.push_context_menu(x, y),
                Some(Some(cmd)) => self.run_pointer_command(cmd),
                Some(None) => {}
            }
            return;
        }
        if self.editor.doc.is_loading() {
            return;
        }
        let Some(r) = self.eol_field_rect() else {
            return;
        };
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if r.contains_point(x, y) {
            self.notices.push(Notice::EolMenu { x, y });
        }
    }

    /// 入力改行コードを選ぶメニューを出す。今の入力改行コードに印を付ける。
    /// 選ぶと入力改行コードだけが変わる(本文の改行は変えない。「変更あり」にしない、元に戻すの対象にもしない)
    fn eol_menu(&mut self, x: i32, y: i32) {
        let current = self.editor.doc.input_eol;
        let mut kinds = EOL_MENU.to_vec();
        if self.editor.doc.buffer.eol_mode() == EolMode::Unicode {
            kinds.extend(EOL_MENU_UNICODE);
        }
        let items: Vec<PopupItem> = kinds
            .iter()
            .map(|&k| PopupItem::new(eol_name(k), k == current))
            .collect();
        match self.popup_menu.show(self.owner(), &items, x, y) {
            Ok(Some(i)) => self.editor.doc.input_eol = kinds[i],
            Ok(None) => {}
            Err(e) => self
                .notices
                .push(Notice::Error(strings::menu_failed(&e.to_string()))),
        }
    }

    // ---- IME ----

    pub(crate) fn on_ime(&mut self, ime: Ime) {
        // 変換が始まったら単語補完ウィンドウを閉じる
        if matches!(ime, Ime::Preedit(..)) {
            self.close_completion();
        }
        // インクリメンタルサーチの間は、変換中の文字列をステータスバーへ、確定した文字列を語に足す
        if self.isearch.is_some() {
            self.isearch_ime(ime);
            return;
        }
        // パネルに入力が行くときは、変換中・確定をパネルへ渡す
        if self.panel.is_some() && self.panel_focus {
            self.panel_ime(ime);
            return;
        }
        // ツールバーの検索ボックスに入力が行くときは、変換中・確定を欄へ渡す
        if self.search_box.focus {
            self.search_box_ime(ime);
            return;
        }
        // 表のペインでは、変換中の文字列も確定した文字列も、本文に入れず、セルの入力欄が受ける
        if self.table_active() {
            self.preedit = None;
            self.table_on_ime(ime);
            return;
        }
        match ime {
            Ime::Enabled => {}
            Ime::Disabled => {
                if self.preedit.take().is_some() {
                    self.repaint_caret_row();
                }
            }
            Ime::Preedit(text, cursor) => {
                // 変換中の文字列は本文に入れない(読み込み中は受け付けない)
                self.preedit = (!text.is_empty() && self.editor.editable())
                    .then_some(Preedit { text, cursor });
                self.reset_blink();
                self.repaint_caret_row();
                self.update_ime_area();
            }
            Ime::Commit(text) => {
                self.preedit = None;
                // キーマクロには、確定した文字も文字の入力として記録する(表のペインのセルの入力欄に入れた文字は記録しない)
                if !self.table_active() && self.editor.editable() {
                    self.record_text(&text);
                }
                // 確定した文字列は1回の編集として入れる(選択があれば置き換える)。
                // 行数の多い矩形への入力は、裏で求める
                let big = self
                    .exec(|e, _| e.big_op_for_text(&text))
                    .and_then(|(_, op)| op);
                if big.is_some_and(|op| self.try_big(op)) {
                } else if let Some((before, out)) = self.exec(|e, ctx| e.commit_text_in(&text, ctx))
                {
                    self.after_command(before, out, true);
                }
                self.repaint_caret_row();
            }
        }
    }

    /// 候補ウィンドウの位置を、キャレットの物理座標で伝える
    pub(crate) fn update_ime_area(&mut self) {
        // (ほかのペインを動かしている間の表示の位置では、今のペインのキャレットの位置は求まらない)
        if self.moving_other_pane() {
            return;
        }
        let (Some(gfx), Some(window)) = (self.gfx.as_ref(), self.window.as_ref()) else {
            return;
        };
        // 表のペインは、本文のキャレットを描かない。セルの入力欄が開いていれば、その欄のキャレットに合わせる
        if self.table_active()
            && !self.panel_focus
            && !self.search_box.focus
            && self.isearch.is_none()
        {
            let Some(rect) = self.cell_ime_rect() else {
                return;
            };
            if let Some(window) = self.window.as_ref()
                && Some(rect) != self.last_ime_rect
            {
                window.set_ime_cursor_area(
                    PhysicalPosition::new(rect.x, rect.y),
                    PhysicalSize::new(rect.w.max(1) as u32, rect.h.max(1) as u32),
                );
                self.last_ime_rect = Some(rect);
            }
            return;
        }
        // パネルの入力欄にフォーカスがあるときは、その欄のキャレットに合わせる
        let rect = if let Some(r) = self.isearch_ime_rect() {
            // インクリメンタルサーチの間は、ステータスバーの語の続き
            Some(r)
        } else if self.search_box.focus {
            // ツールバーの検索ボックスに入力が行くときは、その欄のキャレットに合わせる
            self.search_box_ime_rect()
        } else if self.panel_focus
            && let Some(panel) = &self.panel
        {
            let measure = panel_measure(gfx);
            panel.caret_rect(&Env {
                columns: gfx.columns.plain(),
                metrics: gfx.metrics,
                scale: gfx.scale,
                palette: &self.palette,
                ui: measure.ui(),
            })
        } else {
            self.with_params(caret_rect).flatten()
        };
        if rect != self.last_ime_rect {
            if let Some(r) = rect {
                window.set_ime_cursor_area(
                    PhysicalPosition::new(r.x, r.y),
                    PhysicalSize::new(r.w.max(1) as u32, r.h.max(1) as u32),
                );
            }
            self.last_ime_rect = rect;
        }
    }

    // ---- キャレットの点滅 ----

    /// キャレットを表示状態にして点滅周期をリセットする(入力・移動のたび)
    pub(crate) fn reset_blink(&mut self) {
        self.caret_visible = true;
        self.next_blink = (self.focused)
            .then_some(self.blink_interval)
            .flatten()
            .map(|iv| Instant::now() + iv);
    }

    /// キャレットがある行だけを再描画する(点滅、変換中文字列の更新)
    pub(crate) fn repaint_caret_row(&mut self) {
        // ツールバーの検索ボックスに入力が行くときは、点滅するのはその欄のキャレット
        if self.search_box.focus {
            self.repaint_toolbar();
            return;
        }
        // パネルに入力が行くときは、点滅するのはパネルの入力欄のキャレット
        if self.panel_focus
            && let Some(r) = self.panel_rect()
        {
            self.paint(&[r]);
            return;
        }
        // 表のペインには本文のキャレットが無い(セルの入力欄が開いていれば、そのキャレットの点滅を描き直す)
        if self.table_active() {
            if self.table.edit.is_some() {
                let n = self.focus_pane();
                self.table_repaint(n);
            }
            return;
        }
        let Some(geo) = self.geometry() else { return };
        // 折り返しているときに変換中の文字列があると、その行の表示行の数が変わって下がずれるので、下端まで
        let to_end = self.rows.spec().is_on() && self.preedit.is_some();
        self.repaint_cursor_lines(&geo, to_end);
    }

    /// カーソルがある行を再描画する。`to_end` なら最も上のキャレット行から下端まで。
    /// カーソルが 2 つ以上の場合は、主カーソルの行と画面内のキャレット行を対象とする
    pub(crate) fn repaint_cursor_lines(&mut self, geo: &reppuu_view::Geometry, to_end: bool) {
        let buf = &self.editor.doc.buffer;
        let mut lines = vec![buf.line_of(self.editor.caret())];
        let extras = self.editor.extra_cursors();
        if !extras.is_empty() {
            // 見えている行にかかるカーソルだけを引く(並びは位置の順)
            let (first, last) = self.visible_line_range(geo);
            let (start, end) = (buf.line_start(first), buf.line_end(last));
            let from = extras.partition_point(|c| c.sel.end() < start);
            lines.extend(
                extras[from..]
                    .iter()
                    .take_while(|c| c.sel.start() <= end)
                    .map(|c| buf.line_of(c.sel.caret)),
            );
            lines.sort_unstable();
        }
        // 続く行は 1 つの帯にまとめる
        let mut bands: Vec<(usize, usize)> = Vec::new();
        for line in lines {
            match bands.last_mut() {
                Some(band) if line <= band.1 + 1 => band.1 = line,
                _ => bands.push((line, line)),
            }
        }
        let Some(&(top, _)) = bands.first() else {
            return;
        };
        if bands.len() > CARET_BANDS_MAX
            && let Some(&(_, bottom)) = bands.last()
        {
            bands = vec![(top, bottom)];
        }
        let rects: Vec<Rect> = if to_end {
            self.lines_rect(geo, top, None).into_iter().collect()
        } else {
            bands
                .iter()
                .filter_map(|&(a, b)| self.lines_rect(geo, a, Some(b)))
                .collect()
        };
        if !rects.is_empty() {
            self.paint(&rects);
        }
    }

    /// 画面に見えている論理行の (最初, 最後)(今のペイン。長い行の表示行の数は見込み)
    fn visible_line_range(&self, geo: &reppuu_view::Geometry) -> (usize, usize) {
        let buf = &self.editor.doc.buffer;
        let max = buf.len_lines() - 1;
        let top = layout::body_top(geo, &self.viewport).1;
        let rows = geo.visible_rows();
        let spec = self.rows.spec();
        let bottom = match self.gfx.as_ref() {
            Some(gfx) if spec.is_on() => {
                RowLayout::with_estimate(buf, &gfx.columns, spec)
                    .with_rules(self.rows.rules())
                    .step(top, i64::try_from(rows).unwrap_or(i64::MAX))
                    .line
            }
            _ => top.line.saturating_add(rows),
        };
        (top.line.min(max), bottom.min(max))
    }

    pub(crate) fn blink_tick(&mut self, now: Instant) {
        let Some(due) = self.next_blink else { return };
        if now < due {
            return;
        }
        match self.blink_interval {
            Some(iv) => {
                self.caret_visible = !self.caret_visible;
                self.next_blink = Some(now + iv);
                self.repaint_caret_row();
            }
            None => self.next_blink = None,
        }
    }

    pub(crate) fn on_focus(&mut self, focused: bool) {
        self.focused = focused;
        // フォーカスを失ったら、インクリメンタルサーチを終える
        if !focused {
            self.end_isearch();
            self.end_auto_scroll();
            self.close_completion();
            self.keyhelp_hide();
            self.smooth_finish();
            self.held_buttons.clear();
        }
        if focused {
            // OS の設定が変わっている可能性があるため再読み込みする
            self.blink_interval = self
                .settings
                .caret_blink_ms()
                .map(|ms| Duration::from_millis(u64::from(ms)));
            // 前に来たとき、開いているファイルが外部で書き換えられていないか確かめる
            self.watch_on_focus();
        } else {
            // つかんだままの操作を終わらせる
            self.end_drags();
            self.right_in_text = false;
        }
        self.reset_blink();
        self.repaint_caret_row();
        // ファンクションキーの帯は、フォーカスが無い間は修飾キーなしの表示に戻る
        self.sync_function_keys();
        // アクティブ・非アクティブで書式が替わる
        self.update_title();
    }

    // ---- マウス ----

    /// 直前のクリック(`last`)から、今のマウスの位置・時刻がダブルクリックか(OS のダブルクリックの時間と、動きの許容)
    pub(crate) fn is_double_click(
        &self,
        last: Option<(Instant, PhysicalPosition<f64>)>,
        now: Instant,
    ) -> bool {
        let dbl = Duration::from_millis(u64::from(self.settings.double_click_ms()));
        last.is_some_and(|(t, p)| {
            now.duration_since(t) <= dbl
                && (p.x - self.mouse.x).abs() <= DOUBLE_CLICK_SLOP
                && (p.y - self.mouse.y).abs() <= DOUBLE_CLICK_SLOP
        })
    }

    fn end_drags(&mut self) {
        self.cancel_split_drag();
        let panel = std::mem::take(&mut self.panel_drag);
        let toolbar = self.toolbar_cancel_press();
        let tabbar = self.tabbar_cancel_press();
        let function_keys = self.function_keys_cancel_press();
        let minimap = self.minimap_cancel_drag();
        let table = self.table.drag.take().is_some();
        if self.text_drag.take().is_some()
            || table
            || self.bar_drag.take().is_some()
            || panel
            || toolbar
            || tabbar
            || function_keys
            || minimap
        {
            self.mouse_capture.release();
        }
    }

    pub(crate) fn on_wheel(&mut self, delta: MouseScrollDelta) {
        self.end_auto_scroll();
        // 単語補完ウィンドウ上のホイールは候補をスクロールする
        if self.completion_wheel(delta) {
            return;
        }
        // キーワードヘルプの説明の枠の上のホイールは、枠を送る
        if self.keyhelp_wheel(delta) {
            return;
        }
        let Some(geo) = self.geometry() else { return };
        // タブの上のホイール(設定がオンのとき)は、タブを切り替える
        if self.tabbar_wheel(delta) {
            return;
        }
        // 本文の上では、ホイールのキーに割り当てがある軸は、その割り当てを行う。割り当ての無い軸だけを、いつもの動きにする
        let delta = if self.mouse_over_text_body() {
            match self.run_wheel_bindings(delta, &geo) {
                Some(rest) => rest,
                None => return,
            }
        } else {
            delta
        };
        self.wheel_default(delta, geo);
    }

    /// ホイールのキー(今の修飾と向き)に割り当てのある軸は、目盛りごとに 1 回その割り当てを行う。
    /// 割り当ての無い軸の動きだけを残して返す(残りが無ければ None。割り当てがどの軸にも無ければ、動きのまま)
    fn run_wheel_bindings(
        &mut self,
        delta: MouseScrollDelta,
        geo: &reppuu_view::Geometry,
    ) -> Option<MouseScrollDelta> {
        let (nx, ny) = wheel_notches(
            delta,
            f64::from(geo.metrics.line_height),
            f64::from(geo.metrics.cell_width),
        );
        let mut bound = [false, false];
        let mut runs: Vec<(AppCommand, i64)> = Vec::new();
        for (i, (vertical, add)) in [(false, nx), (true, ny)].into_iter().enumerate() {
            let cmd = wheel_key_base(vertical, add).and_then(|base| self.mouse_binding(base));
            let slot = if vertical {
                &mut self.wheel_notch_rest.1
            } else {
                &mut self.wheel_notch_rest.0
            };
            let Some(cmd) = cmd else {
                *slot = 0.0;
                continue;
            };
            bound[i] = true;
            runs.push((cmd, take_notches(slot, add).abs()));
        }
        for (cmd, times) in runs {
            for _ in 0..times {
                self.run_wheel_binding(cmd);
            }
        }
        if !bound[0] && !bound[1] {
            return Some(delta);
        }
        let rest = match delta {
            MouseScrollDelta::LineDelta(x, y) => MouseScrollDelta::LineDelta(
                if bound[0] { 0.0 } else { x },
                if bound[1] { 0.0 } else { y },
            ),
            MouseScrollDelta::PixelDelta(p) => MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                if bound[0] { 0.0 } else { p.x },
                if bound[1] { 0.0 } else { p.y },
            )),
        };
        let empty = match rest {
            MouseScrollDelta::LineDelta(x, y) => x == 0.0 && y == 0.0,
            MouseScrollDelta::PixelDelta(p) => p.x == 0.0 && p.y == 0.0,
        };
        (!empty).then_some(rest)
    }

    /// ホイールに割り当てたコマンドを 1 回行う。ホイールのコマンドは、ポインターの下のペインを動かす
    fn run_wheel_binding(&mut self, cmd: AppCommand) {
        match cmd {
            AppCommand::Wheel { dir, page } => {
                let target = self.pane_at_mouse().unwrap_or(self.panes.current);
                self.wheel_command_in(target, dir, page);
            }
            other => self.run_command(other),
        }
    }

    /// ホイールのいつもの動き(拡大縮小・横・ページ・縦のスクロール)
    fn wheel_default(&mut self, delta: MouseScrollDelta, geo: reppuu_view::Geometry) {
        // 押しているキー・ボタンと設定から、ホイールの動きを決める
        let action = wheel_action(
            self.prefs.wheel_page_key,
            self.prefs.wheel_hscroll_key,
            self.held_buttons,
            self.modifiers.control_key(),
            self.modifiers.shift_key(),
        );
        // Ctrl+ホイール: フォントの大きさを 1 段ずつ変える(上に回すと大きく。設定には書かない)。
        // Ctrl を組み合わせに使っているときは、その組み合わせが先
        if action == WheelAction::Zoom {
            let notches = match delta {
                MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                MouseScrollDelta::PixelDelta(p) => p.y / (3.0 * f64::from(geo.metrics.line_height)),
            };
            self.zoom_remainder += notches;
            let steps = self.zoom_remainder.trunc();
            self.zoom_remainder -= steps;
            if steps != 0.0 {
                self.zoom_by(steps as i32);
            }
            return;
        }
        // ホイールは、ポインターの下のペインを動かす(今のペインは替えない)。ペインの外なら今のペイン
        let target = self.pane_at_mouse().unwrap_or(self.panes.current);
        let pane_geo = self.pane_geometry(target).unwrap_or(geo);
        let per_notch = self.wheel_per_notch(&pane_geo);
        let (dx, dy) = match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                (-f64::from(x) * per_notch, -f64::from(y) * per_notch)
            }
            MouseScrollDelta::PixelDelta(p) => (
                -p.x / f64::from(geo.metrics.cell_width),
                -p.y / f64::from(geo.metrics.line_height),
            ),
        };
        self.wheel_scroll(target, action, (dx, dy), per_notch, &pane_geo);
    }

    /// 1目盛りで進む行数。設定が 0 のときは「1画面ぶん」(OS の設定)
    fn wheel_per_notch(&self, pane_geo: &reppuu_view::Geometry) -> f64 {
        let wheel_lines = self.settings.wheel_scroll_lines();
        if wheel_lines == 0 {
            pane_geo.full_rows() as f64
        } else {
            f64::from(wheel_lines)
        }
    }

    /// ペイン `target` を、ホイールの動き `(dx, dy)`(横の桁・縦の行。下・右が正)だけスクロールする。
    /// `action` の組み合わせで、横にスクロール(既定は Shift+ホイール)・ページでスクロールに直す。
    /// 端数は貯めて、整数になった分だけ動かす
    fn wheel_scroll(
        &mut self,
        target: usize,
        action: WheelAction,
        delta: (f64, f64),
        per_notch: f64,
        pane_geo: &reppuu_view::Geometry,
    ) {
        let (dx, dy) = wheel_move(action, delta, per_notch, pane_geo.full_rows() as f64);
        self.wheel_remainder.0 += dx;
        self.wheel_remainder.1 += dy;
        let (ix, iy) = (
            self.wheel_remainder.0.trunc(),
            self.wheel_remainder.1.trunc(),
        );
        self.wheel_remainder.0 -= ix;
        self.wheel_remainder.1 -= iy;
        self.scroll_pane_by(target, iy as i64, ix as i64);
    }

    /// ペイン `target` を `rows` 行・`cols` 桁スクロールする(今のペインは替えない)。
    /// 表のペインは、縦はレコード・横は列でスクロールする
    fn scroll_pane_by(&mut self, target: usize, rows: i64, cols: i64) {
        if self.pane_table(target).is_some() {
            if rows != 0 || cols != 0 {
                self.table_scroll_by(target, rows, cols);
            }
        } else if target != self.panes.current {
            self.wheel_scroll_pane(target, rows, cols);
        } else {
            self.scroll_request(rows, cols);
        }
    }

    /// ホイールのコマンド: 今のペインを、1 目盛り(`page` なら 1 ページ)スクロールする。
    /// 1 目盛りの動きは、押しているキー・ボタンと設定で縦・横・ページ・拡大縮小を決めるホイールと同じ。
    /// ポインターの下のペイン・単語補完ウィンドウ・キーワードヘルプ枠・タブバーは見ない
    fn wheel_command(&mut self, dir: WheelDir, page: bool) {
        self.wheel_command_in(self.panes.current, dir, page);
    }

    /// ホイールのコマンドを、ペイン `target` に当てる(今のペインは替えない)
    fn wheel_command_in(&mut self, target: usize, dir: WheelDir, page: bool) {
        self.end_auto_scroll();
        let Some(pane_geo) = self.pane_geometry(target).or_else(|| self.geometry()) else {
            return;
        };
        let sign = match dir {
            WheelDir::Up | WheelDir::Left => -1.0,
            WheelDir::Down | WheelDir::Right => 1.0,
        };
        let vertical = matches!(dir, WheelDir::Up | WheelDir::Down);
        if page {
            // 縦は画面の行数、横は画面の桁数。表のペインは、画面に入るレコードの数・列の数
            let (page_rows, page_cols) = self.table_wheel_page(target).unwrap_or((
                i64::try_from(pane_geo.full_rows()).unwrap_or(i64::MAX),
                i64::from(pane_geo.visible_cols()),
            ));
            let (rows, cols) = if vertical {
                (page_rows.max(1), 0)
            } else {
                (0, page_cols.max(1))
            };
            let step = sign as i64;
            self.scroll_pane_by(target, rows * step, cols * step);
            return;
        }
        let action = wheel_action(
            self.prefs.wheel_page_key,
            self.prefs.wheel_hscroll_key,
            self.held_buttons,
            self.modifiers.control_key(),
            self.modifiers.shift_key(),
        );
        // Ctrl+ホイール(組み合わせに使っていないとき): 上は大きく、下は小さく。横の向きは何もしない
        if action == WheelAction::Zoom {
            match dir {
                WheelDir::Up => self.zoom_by(1),
                WheelDir::Down => self.zoom_by(-1),
                WheelDir::Left | WheelDir::Right => {}
            }
            return;
        }
        let per_notch = self.wheel_per_notch(&pane_geo);
        let notch = per_notch * sign;
        let delta = if vertical { (0.0, notch) } else { (notch, 0.0) };
        self.wheel_scroll(target, action, delta, per_notch, &pane_geo);
    }

    /// マウスの位置(物理ピクセル)にある本文の位置と、表示行の境目での向き(折り返しているとき、
    /// 表示行の終わりをクリックしたら true)。枠の外は、いちばん近い行・桁にする
    pub(crate) fn mouse_text_pos(&self) -> Option<(usize, bool)> {
        let geo = self.geometry()?;
        let gfx = self.gfx.as_ref()?;
        let lh = f64::from(geo.metrics.line_height);
        let cw = f64::from(geo.metrics.cell_width);
        // 本文の領域(ルーラーの下)の上端から数える
        let row = ((self.mouse.y - f64::from(geo.rows_area().y)) / lh).floor() as i64;
        let x_cols =
            (self.mouse.x - f64::from(geo.text_x())) / cw + f64::from(self.viewport.left_col);
        let spec = self.rows.spec();
        if spec.is_on() {
            // 画面の先頭から `row` 表示行下の表示行(空き行は先頭の表示行として扱う。文書の終わりを過ぎたら最後の表示行)
            let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec)
                .with_rules(self.rows.rules());
            let (pad_left, base) = layout::body_top(&geo, &self.viewport);
            let k = (row - pad_left as i64).max(0);
            let target = layout.step(base, k);
            return Some(layout.pos_at(target, x_cols.max(0.0), true));
        }
        let last = self.editor.doc.buffer.len_lines() as i64 - 1;
        // 空き行(パネルが足す先頭の行の上の行)をクリックしたら、先頭の行として扱う
        let line =
            (self.viewport.top_line as i64 + row - geo.top_pad as i64).clamp(0, last) as usize;
        Some((
            self.editor.pos_at_x(&gfx.columns, line, x_cols.max(0.0)),
            false,
        ))
    }

    /// マウス下にある文字の先頭位置(文字の右半分でも、その文字)。文字が無い所(行・表示行の最後の文字より右、
    /// 最初の行より上の空き行、最後の行より下)は None。`mouse_text_pos` と違い、いちばん近い行へは寄せない
    pub(crate) fn mouse_char_pos(&self) -> Option<usize> {
        let geo = self.geometry()?;
        let gfx = self.gfx.as_ref()?;
        let lh = f64::from(geo.metrics.line_height);
        let cw = f64::from(geo.metrics.cell_width);
        let row = ((self.mouse.y - f64::from(geo.rows_area().y)) / lh).floor() as i64;
        let x_cols = ((self.mouse.x - f64::from(geo.text_x())) / cw
            + f64::from(self.viewport.left_col))
        .max(0.0);
        let buf = &self.editor.doc.buffer;
        let spec = self.rows.spec();
        let (line, pos) = if spec.is_on() {
            let layout = RowLayout::new(buf, &gfx.columns, spec).with_rules(self.rows.rules());
            let (pad_left, base) = layout::body_top(&geo, &self.viewport);
            let k = row - pad_left as i64;
            if k < 0 {
                return None;
            }
            let target = layout.try_step(base, k)?;
            let (pos, upstream) = layout.pos_at(target, x_cols, false);
            // 表示行の終わり(最後の文字より右)の位置は、次の表示行の先頭と同じ番号なので、向きで見分ける
            if upstream {
                return None;
            }
            (target.line, pos)
        } else {
            let line = self.viewport.top_line as i64 + row - geo.top_pad as i64;
            if line < 0 || line >= buf.len_lines() as i64 {
                return None;
            }
            let line = line as usize;
            (line, pos_at_x(buf, &gfx.columns, line, x_cols, false))
        };
        (pos < buf.line_end(line)).then_some(pos)
    }

    /// マウスの位置の、表示行の先頭から数えた桁(小数。横スクロールを含む)
    fn mouse_x_cols(&self) -> Option<f64> {
        let geo = self.geometry()?;
        let cw = f64::from(geo.metrics.cell_width);
        Some((self.mouse.x - f64::from(geo.text_x())) / cw + f64::from(self.viewport.left_col))
    }

    /// 行番号の欄のクリック: 押した表示行の全体を選ぶ(Shift ならキャレットからその行まで)。ドラッグで続ける
    fn begin_gutter_click(&mut self) {
        let Some((row, _)) = self.mouse_row_x() else {
            return;
        };
        self.last_click = None;
        self.click_count = 0;
        let base = self.modifiers.shift_key().then(|| self.editor.caret());
        if let Some((before, out)) = self.exec(|e, ctx| e.select_rows(ctx, row, row, base)) {
            self.text_drag = Some(TextDrag {
                gutter: Some(GutterDrag { first: row, base }),
                ..TextDrag::default()
            });
            self.mouse_capture.capture(self.owner());
            self.after_command(before, out, false);
        }
    }

    /// マウスの位置にある表示行と桁(矩形選択用。桁は最も近い桁の境目に丸める)。枠の外は、いちばん近い行・桁
    pub(crate) fn mouse_box_pos(&self) -> Option<(RowRef, u32)> {
        let (row, x_cols) = self.mouse_row_x()?;
        Some((row, x_cols.round().clamp(0.0, 1.0e6) as u32))
    }

    /// マウスの位置にある表示行と、表示行の先頭から数えた桁(小数)。枠の外は、いちばん近い行
    fn mouse_row_x(&self) -> Option<(RowRef, f64)> {
        let geo = self.geometry()?;
        let gfx = self.gfx.as_ref()?;
        let lh = f64::from(geo.metrics.line_height);
        let cw = f64::from(geo.metrics.cell_width);
        let row = ((self.mouse.y - f64::from(geo.rows_area().y)) / lh).floor() as i64;
        let x_cols =
            (self.mouse.x - f64::from(geo.text_x())) / cw + f64::from(self.viewport.left_col);
        let spec = self.rows.spec();
        if spec.is_on() {
            let layout = RowLayout::new(&self.editor.doc.buffer, &gfx.columns, spec)
                .with_rules(self.rows.rules());
            let (pad_left, base) = layout::body_top(&geo, &self.viewport);
            let k = (row - pad_left as i64).max(0);
            return Some((layout.step(base, k), x_cols));
        }
        let last = self.editor.doc.buffer.len_lines() as i64 - 1;
        let line =
            (self.viewport.top_line as i64 + row - geo.top_pad as i64).clamp(0, last) as usize;
        Some((RowRef { line, row: 0 }, x_cols))
    }

    /// マウスが本文の領域にあるか(行番号・スクロールバー・ステータスバー・ツールバー・タブバー・検索パネルは含まない)
    pub(crate) fn mouse_in_text_area(&self) -> bool {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        self.geometry()
            .is_some_and(|g| g.text_area().contains_point(x, y))
            && !self.panel_contains(x, y)
    }

    /// ポインターが、表でないペインの本文の領域の上にあるか(パネルの上・変換中は除く)。
    /// マウスのキーの割り当ては、ここでだけ効く
    fn mouse_over_text_body(&self) -> bool {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        if self.preedit.is_some() || self.panel_contains(x, y) {
            return false;
        }
        let n = self.pane_at_mouse().unwrap_or(self.panes.current);
        self.pane_table(n).is_none()
            && self
                .pane_geometry(n)
                .is_some_and(|g| g.text_area().contains_point(x, y))
    }

    /// 本文の上でマウスのキー `base`(今の修飾つき)を操作したときの割り当て(本文の表だけを引く)。
    /// 本文の上でなければ None
    pub(crate) fn mouse_binding(&self, base: KeyBase) -> Option<AppCommand> {
        if !self.mouse_over_text_body() {
            return None;
        }
        keytable::lookup_text(keytable::stroke_with_mods(base, self.modifiers))
    }

    /// マウスのキー・右クリックを離したときに割り当てたコマンドを行う。
    /// メニューを出すコマンドは、ポインターの位置に出す(右クリックのメニューは今のペインのもの)
    fn run_pointer_command(&mut self, cmd: AppCommand) {
        let Some(menu) = custommenu::menu_of_command(cmd) else {
            self.run_command(cmd);
            return;
        };
        self.request_menu_at(menu, self.mouse.x as i32, self.mouse.y as i32);
    }

    /// カスタムメニューの `menu` 番目を、位置 (`x`, `y`) に出すよう予約する(右クリックのメニューは今のペインのもの)
    pub(crate) fn request_menu_at(&mut self, menu: usize, x: i32, y: i32) {
        if menu == custommenu::MENU_CONTEXT {
            self.push_context_menu(x, y);
        } else {
            self.notices.push(Notice::CustomMenu { menu, x, y });
        }
    }

    /// ボタン(中・サイド)の割り当てを行う。ポインターの下のペインを今のペインにしてから行う
    fn run_button_command(&mut self, cmd: AppCommand) {
        if let Some(n) = self.pane_at_mouse()
            && n != self.panes.current
        {
            self.set_current_pane(n);
        }
        self.run_pointer_command(cmd);
    }

    /// サイドボタンを押した。本文の上で割り当てがあるときだけ働く(無ければ何もしない)。
    /// 割り当てがあって、オートスクロールが動いていれば終えるだけ。動いていなければ割り当てを行う
    pub(crate) fn on_side_press(&mut self, button: winit::event::MouseButton) {
        let base = match button {
            winit::event::MouseButton::Back => KeyBase::Side1Click,
            winit::event::MouseButton::Forward => KeyBase::Side2Click,
            _ => return,
        };
        let Some(cmd) = self.mouse_binding(base) else {
            return;
        };
        if self.end_auto_scroll() {
            return;
        }
        self.close_completion();
        self.run_button_command(cmd);
    }

    pub(crate) fn on_mouse_press(&mut self) {
        if self.geometry().is_none() {
            return;
        }
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        self.clear_status_notice();
        // クリックは、滑らかなスクロールの残りを一度に進めてから行う
        self.smooth_finish();
        // マウスのクリックは、インクリメンタルサーチを終えてから普通に行う
        self.end_isearch();
        // 単語補完ウィンドウ内の押下はウィンドウが処理する。外なら閉じて通常処理へ進む
        if self.completion_mouse_press(x, y) {
            return;
        }
        // ツールバーの帯の中の押下はツールバーへ(本文のキャレット・選択、パネルのフォーカスはそのまま)
        if self.toolbar_mouse_down(x, y) {
            return;
        }
        // タブバーの帯の中の押下はタブバーへ(同じく、本文のキャレット・選択、パネルのフォーカスはそのまま)
        if self.tabbar_mouse_down(x, y) {
            return;
        }
        // ファンクションキーの帯の中の押下は帯へ(同じく、本文のキャレット・選択、パネルのフォーカスはそのまま)
        if self.function_keys_mouse_down(x, y) {
            return;
        }
        // ミニマップの中の押下はミニマップへ(押した行へ移る。押したまま動かせる)
        if self.minimap_mouse_down(x, y) {
            return;
        }
        // 検索パネルの帯の中の押下はパネルへ。帯の外(本文など)を押したら、入力を本文へ戻す(パネルは開いたまま)
        if self.panel_contains(x, y) {
            self.panel_mouse_down(x, y);
            return;
        }
        if self.panel_focus {
            self.set_panel_focus(false);
        }
        self.blur_search_box();
        // 分割バー・分割スイッチの押下(ドラッグの始まり、ダブルクリック)
        if self.split_mouse_down(x, y) {
            return;
        }
        // 押したペインを今のペインにしてから、いつもの処理(変換中は替えない)
        if self.preedit.is_none()
            && let Some(n) = self.pane_at_mouse()
            && n != self.panes.current
        {
            self.set_current_pane(n);
        }
        // 表のペイン(セル・帯・列の境・スクロールバー)
        if self.table_active() && self.table_mouse_press(x, y) {
            return;
        }
        let Some(geo) = self.geometry() else { return };
        let inside = |r: Rect| r.contains_point(x, y);
        let (vbar, hbar, text) = (geo.vbar(), geo.hbar(), geo.text_area());
        if inside(vbar) {
            let s = self.vertical_scroll_now(&geo);
            let page = s.page as i64;
            match s.hit(vbar.h, y - vbar.y) {
                BarHit::Thumb { grab } => self.begin_bar_drag(true, grab),
                BarHit::Before => self.scroll_request(-page, 0),
                BarHit::After => self.scroll_request(page, 0),
            }
        } else if inside(hbar) {
            let s = horizontal_scroll(&geo, &self.viewport, self.max_cols);
            let page = s.page as i64;
            match s.hit(hbar.w, x - hbar.x) {
                BarHit::Thumb { grab } => self.begin_bar_drag(false, grab),
                BarHit::Before => self.scroll_request(0, -page),
                BarHit::After => self.scroll_request(0, page),
            }
        } else if inside(text) && self.preedit.is_none() {
            self.begin_text_click();
        } else if inside(geo.gutter_area()) && self.preedit.is_none() {
            self.begin_gutter_click();
        } else if inside(geo.status()) {
            self.status_click(x, y);
        }
    }

    /// 縦スクロールバーの今の状態(折り返しているときは、表示行の数の表の見込み)
    fn vertical_scroll_now(&self, geo: &reppuu_view::Geometry) -> reppuu_view::Scroll {
        let spec = self.rows.spec();
        match self.gfx.as_ref() {
            Some(gfx) if spec.is_on() => {
                let layout = RowLayout::with_estimate(&self.editor.doc.buffer, &gfx.columns, spec)
                    .with_rules(self.rows.rules());
                vertical_scroll_wrapped(&self.editor.doc, geo, &self.viewport, &layout, &self.rows)
            }
            _ => vertical_scroll(&self.editor.doc, geo, &self.viewport),
        }
    }

    fn begin_bar_drag(&mut self, vertical: bool, grab: i32) {
        self.bar_drag = Some(BarDrag { vertical, grab });
        // ボタンを押している間は、ウィンドウ外へ出てもマウスイベントを受け取る
        self.mouse_capture.capture(self.owner());
    }

    /// 連続クリック回数 `count` を記録する(4 回目の後はリセット)
    fn record_click(&mut self, count: u8, now: Instant) {
        if count == 4 {
            self.last_click = None;
            self.click_count = 0;
        } else {
            self.last_click = Some((now, self.mouse));
            self.click_count = count;
        }
    }

    /// 本文のクリック: キャレットを移す(Shift なら選択を広げる)。ダブルクリックで単語を選ぶ
    fn begin_text_click(&mut self) {
        // Alt+クリック・Alt+ドラッグ: 矩形選択(Alt+Shift でも。Alt を先に見る)
        if self.modifiers.alt_key() {
            let Some((row, col)) = self.mouse_box_pos() else {
                return;
            };
            self.last_click = None;
            self.click_count = 0;
            if let Some((before, out)) = self.exec(|e, ctx| e.box_begin(ctx, row, col)) {
                self.text_drag = Some(TextDrag {
                    boxed: true,
                    ..TextDrag::default()
                });
                self.mouse_capture.capture(self.owner());
                self.after_command(before, out, false);
            }
            return;
        }
        let Some((pos, upstream)) = self.mouse_text_pos() else {
            return;
        };
        let now = Instant::now();
        let is_double = self.is_double_click(self.last_click, now);
        let shift = self.modifiers.shift_key();
        // 選択の中で押したら、ドラッグ&ドロップの始まりかもしれない(動かさずに離せば、ふつうのクリック)
        if !shift && !is_double && self.dnd_hits_selection() {
            self.dnd_begin_press();
            return;
        }
        let before = self.begin_snapshot();
        // 連続したクリックの回数(1: 普通、2: 単語、3: 論理行、4: 全体。4 回目の次は数え直す)
        let count = if is_double && (1..4).contains(&self.click_count) {
            self.click_count + 1
        } else {
            1
        };
        // 2 回目以降のクリックは、そのキー(ダブル・トリプル・クアドラプルクリック)の割り当てを引く
        // (本文の上でないときは、割り当てを見ず、今の動き)
        let over_text = self.mouse_over_text_body();
        let click_cmd = match count {
            2 => self.mouse_binding(KeyBase::DoubleClick),
            3 => self.mouse_binding(KeyBase::TripleClick),
            4 => self.mouse_binding(KeyBase::QuadClick),
            _ => None,
        };
        // 既定の割り当て(単語・論理行・全体の選択)なら、今の動き
        let standard = matches!(
            (count, click_cmd),
            (2, Some(AppCommand::SelectWord))
                | (3, Some(AppCommand::SelectLine))
                | (4, Some(AppCommand::Edit(Command::SelectAll)))
        );
        // ほかのコマンドなら、クリックした位置にキャレットを置いて(選択は解く)、そのコマンドを行う(広げるドラッグはしない)
        if let Some(cmd) = click_cmd
            && !standard
        {
            self.editor.set_caret_at(pos, false, upstream);
            self.record_click(count, now);
            let out = Outcome {
                moved: true,
                ..Outcome::default()
            };
            self.after_command(before, out, false);
            self.run_pointer_command(cmd);
            return;
        }
        // 割り当ての無い 2 回目以降のクリックは、1 回目と同じふつうのクリック(回数の記録は残す)
        let action_count = if count > 1 && over_text && click_cmd.is_none() {
            1
        } else {
            count
        };
        // 結果ウィンドウのダブルクリックは、単語を選ばずその行でタグジャンプする(結果行でなければ失敗を通知する)。
        // アウトプットウィンドウは、タグジャンプできない行なら通常のダブルクリック(単語選択)とする
        if action_count == 2
            && self.double_click_is_tag_jump()
            && (!self.output_window || self.tag_target_at(pos).is_some())
        {
            self.editor.set_caret_at(pos, false, upstream);
            self.last_click = None;
            self.click_count = 0;
            let out = Outcome {
                moved: true,
                ..Outcome::default()
            };
            self.after_command(before, out, false);
            self.tag_jump_from_result();
            return;
        }
        // URL の上のダブルクリックは、単語を選ばず、その URL を開く(選択・キャレットは 1 回目のクリックのまま)。
        // 開くのはイベントの処理を抜けてから
        if action_count == 2
            && let Some((_, _, url)) = self.mouse_char_pos().and_then(|p| self.url_at(p))
        {
            self.last_click = None;
            self.click_count = 0;
            self.notices.push(Notice::OpenUrl(url));
            return;
        }
        // Ctrl を押したクリックは、カーソルを足す・外す(Shift も押していれば、Shift+クリックと同じ)
        if self.modifiers.control_key()
            && !shift
            && self.press_add_cursor(action_count, pos, upstream, before)
        {
            self.record_click(count, now);
            return;
        }
        // 「クリックで URL を選択する」: 修飾キーなしの 1 回目のクリックが URL の上なら、その全体を選ぶ
        let url_range = if action_count == 1
            && !shift
            && !self.modifiers.control_key()
            && self.prefs.select_url_on_click
        {
            self.mouse_char_pos()
                .and_then(|p| self.url_at(p))
                .map(|(start, end, _)| (start, end))
        } else {
            None
        };
        let mut url_press = None;
        let mut line_unit = None;
        match action_count {
            2 => self.editor.select_word(pos),
            3 => {
                let line = self.editor.doc.buffer.line_of(pos);
                let (start, end) = self.editor.line_span(line);
                self.editor.select_range(start, end);
                line_unit = Some(line);
            }
            4 => {
                let end = self.editor.doc.buffer.len_bytes();
                self.editor.select_range(0, end);
            }
            _ => {
                if let Some((start, end)) = url_range {
                    self.editor.select_range(start, end);
                    url_press = Some(pos);
                } else {
                    self.editor.set_caret_at(pos, shift, upstream);
                    // フリーカーソル: 行の終わりより右をクリックしたら、その桁にキャレットを置く
                    if !shift && let Some(x) = self.mouse_x_cols() {
                        let free = self
                            .exec(|e, ctx| e.free_col_at(ctx, x))
                            .and_then(|(_, f)| f);
                        self.editor.set_free_col(free);
                    }
                }
            }
        }
        self.record_click(count, now);
        self.text_drag = Some(TextDrag {
            line_unit,
            url_press,
            ..TextDrag::default()
        });
        self.mouse_capture.capture(self.owner());
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
    }

    /// Ctrl を押した本文の押下: カーソルを足す・外す。`action` はクリックの回数で決まる動き
    /// (1: 位置、2: 単語、3: 論理行)。ふつうのクリックとして扱うとき(全体の選択、
    /// カーソルが 1 つだけで選択の中を押したとき)は、何もせず false
    fn press_add_cursor(
        &mut self,
        action: u8,
        pos: usize,
        upstream: bool,
        before: Snapshot,
    ) -> bool {
        if !(1..=3).contains(&action) {
            return false;
        }
        let multi = self.editor.cursor_count() > 1;
        // 選択の中の押下は、ドラッグ&ドロップ編集が切のときにここへ来る
        let inside = action == 1 && self.mouse_in_selection();
        if inside && !multi {
            return false;
        }
        // 単語の選択を足す前に、1 回目のクリックで足したカーソルは外す
        // (残すと、ドラッグで単語から離れたときに、その位置にカーソルが残る)
        if action == 2 && multi {
            let at = Selection::at(pos);
            if self.selections().any(|s| s == at) {
                self.editor.toggle_cursor(pos, upstream);
            }
        }
        let base = self.editor.cursor_snapshot();
        let mut anchor = pos;
        let mut line_unit = None;
        let change = match action {
            1 if inside => {
                self.editor.remove_selection_at(pos);
                CursorChange::Removed
            }
            1 => self.editor.toggle_cursor(pos, upstream),
            2 => {
                anchor = word_range_at(&self.editor.doc.buffer, pos).0;
                self.editor.add_cursor_word(pos)
            }
            _ => {
                line_unit = Some(self.editor.doc.buffer.line_of(pos));
                self.editor.add_cursor_line(pos)
            }
        };
        match change {
            CursorChange::TooMany => {
                self.notify_cursor_limit();
                return true;
            }
            // 外したあとは、ボタンを押したまま動かしても選択を始めない
            CursorChange::Removed => {}
            CursorChange::Placed => {
                self.cursor_drag_base = Some(base);
                self.text_drag = Some(TextDrag {
                    line_unit,
                    cursor: Some(CursorDragAt {
                        anchor,
                        last: (pos, upstream),
                        generation: self.generation,
                        bytes: self.editor.doc.buffer.len_bytes(),
                    }),
                    ..TextDrag::default()
                });
                self.mouse_capture.capture(self.owner());
            }
        }
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
        true
    }

    /// カーソル数が上限に達して追加できなかったときの通知
    pub(crate) fn notify_cursor_limit(&mut self) {
        self.show_status_notice(strings::cursor_limit(MAX_CURSORS));
        self.message_box.beep();
    }

    /// Ctrl のドラッグ中: 押したときの並びに、押した位置からマウスの位置までを選んだカーソルを足したものにする
    fn drag_added_cursor(&mut self, at: CursorDragAt) {
        // 本文が変わったら記録した位置は無効なのでドラッグをやめる
        if at.generation != self.generation || at.bytes != self.editor.doc.buffer.len_bytes() {
            self.stop_cursor_drag();
            return;
        }
        let Some((pos, upstream)) = self.mouse_text_pos() else {
            return;
        };
        if (pos, upstream) == at.last {
            return;
        }
        let Some(drag) = &mut self.text_drag else {
            return;
        };
        drag.cursor = Some(CursorDragAt {
            last: (pos, upstream),
            ..at
        });
        let (anchor, caret, upstream) = match drag.line_unit {
            Some(from) => {
                let to = self.editor.doc.buffer.line_of(pos);
                let (anchor, caret) = self.editor.line_drag_range(from, to);
                (anchor, caret, false)
            }
            None => (at.anchor, pos, upstream),
        };
        let before = self.begin_snapshot();
        let Some(base) = &self.cursor_drag_base else {
            return;
        };
        self.editor.drag_cursor(base, anchor, caret, upstream);
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
    }

    /// Ctrl のドラッグでカーソルを足している途中なら、やめる
    pub(crate) fn stop_cursor_drag(&mut self) {
        if self.text_drag.is_some_and(|d| d.cursor.is_some()) {
            self.text_drag = None;
            self.mouse_capture.release();
        }
    }

    pub(crate) fn on_mouse_release(&mut self) {
        // ドラッグ&ドロップ(または、選択の中を押したまま動かさなかったクリック)の終わり
        if self.dnd_release() {
            return;
        }
        // ツールバーのボタンを押していたなら、離した位置で決まる(同じボタンの上ならコマンドを呼ぶ)
        if self.toolbar_mouse_up() {
            return;
        }
        if self.tabbar_mouse_up() {
            return;
        }
        if self.function_keys_mouse_up() {
            return;
        }
        if self.minimap_mouse_up() {
            return;
        }
        // 分割バー・分割スイッチのドラッグを離した: 離した位置で分け直す
        if self.split_mouse_up() {
            return;
        }
        if self.panel_drag {
            self.panel_mouse_up();
        }
        // 表のペインのドラッグを離した(列の境なら幅を決める)
        if self.table_mouse_release() {
            return;
        }
        self.end_drags();
    }

    pub(crate) fn on_mouse_move(&mut self, pos: PhysicalPosition<f64>) {
        self.mouse = pos;
        // オートスクロールの間は、動きを起点からの距離としてだけ使う
        if self.auto_scroll_mouse_move() {
            return;
        }
        // 選択の中を押している間と、ドラッグ&ドロップの最中
        if self.dnd_active() {
            self.dnd_mouse_move();
            return;
        }
        // ミニマップを押したまま動かしている間は、動きをミニマップが受ける(続けて、動かした先の行へ移る)
        if self.minimap_dragging() {
            self.minimap_mouse_move(pos);
            return;
        }
        // ツールバーのボタンを押している間と、帯の上(ほかのドラッグの最中を除く)は、動きをツールバーが受ける
        // どちらも呼ぶ(帯から帯へ動いたとき、前の帯の乗せた色を消すため)
        let on_toolbar = self.toolbar_mouse_move(pos);
        let on_tabbar = self.toolbar.pressed().is_none() && self.tabbar_mouse_move(pos);
        // ファンクションキーの帯は最後に処理する(ツールチップを、ほかの帯の出し入れのあとで決めるため)
        let on_keys = self.toolbar.pressed().is_none()
            && self.tabbar.pressed().is_none()
            && self.function_keys_mouse_move(pos);
        // ミニマップも最後に処理する(ツールチップの取り合いのため)
        let on_map = self.toolbar.pressed().is_none()
            && self.tabbar.pressed().is_none()
            && self.fkeys.pressed().is_none()
            && self.minimap_mouse_move(pos);
        if on_toolbar || on_tabbar || on_keys || on_map {
            return;
        }
        // パネルで押している間は、動きもパネルへ
        if self.panel_drag {
            self.panel_mouse_move();
            return;
        }
        // 分割バーのドラッグの最中: 印を動かす
        if self.split_dragging() {
            self.split_mouse_move();
            if let (Some(w), Some(icon)) =
                (&self.window, self.split_cursor(pos.x as i32, pos.y as i32))
            {
                w.set_cursor(icon);
            }
            return;
        }
        let Some(geo) = self.geometry() else { return };
        // 表のペインのドラッグ(セルの範囲・列の帯・列の境・スクロールバーのつまみ)
        if self.table_active() {
            if let Some(d) = self.bar_drag {
                self.table_bar_drag_move(d);
                return;
            }
            if self.table_drag_move() {
                if let (Some(w), Some(icon)) =
                    (&self.window, self.table_cursor(pos.x as i32, pos.y as i32))
                {
                    w.set_cursor(icon);
                }
                return;
            }
        }
        if let Some(d) = self.bar_drag {
            if d.vertical {
                let vbar = geo.vbar();
                let s = self.vertical_scroll_now(&geo);
                let at = s.pos_for_thumb_start(vbar.h, pos.y as i32 - vbar.y - d.grab);
                // 折り返しているときは、つまみの位置(通し番号)から論理行と行の中の表示行を求める
                let (top, row) = self.top_for_scroll_pos(at);
                self.scroll_to_pos(top, row, self.viewport.left_col);
            } else {
                let hbar = geo.hbar();
                let s = horizontal_scroll(&geo, &self.viewport, self.max_cols);
                let left = s.pos_for_thumb_start(hbar.w, pos.x as i32 - hbar.x - d.grab);
                self.scroll_to(
                    self.viewport.top_line,
                    u32::try_from(left).unwrap_or(u32::MAX),
                );
            }
            return;
        }
        if self.text_drag.is_some() {
            self.extend_selection_to_mouse();
            // 枠の外へ出ている間は、一定の間隔で自動スクロールする
            let moving = self.autoscroll_step() != (0, 0);
            if let Some(d) = &mut self.text_drag {
                match (moving, d.autoscroll_next) {
                    (true, None) => d.autoscroll_next = Some(Instant::now() + AUTOSCROLL_INTERVAL),
                    (false, Some(_)) => d.autoscroll_next = None,
                    _ => {}
                }
            }
            return;
        }
        // 分割バー・分割スイッチの上では、大きさを変える矢印。本文の上では I 字のカーソル
        // (ポインターの下のペインの本文。今のペインでなくても I 字)
        let split_icon = self.split_cursor(pos.x as i32, pos.y as i32);
        let over_text = self
            .pane_at_mouse()
            .map_or(Some(geo), |n| self.pane_geometry(n))
            .is_some_and(|g| {
                let t = g.text_area();
                pos.x >= f64::from(t.x)
                    && pos.x < f64::from(t.right())
                    && pos.y >= f64::from(t.y)
                    && pos.y < f64::from(t.bottom())
            })
            && !self.panel_contains(pos.x as i32, pos.y as i32);
        // 表のペインの上は矢印、列の境の上は左右の矢印
        let split_icon = split_icon.or_else(|| self.table_cursor(pos.x as i32, pos.y as i32));
        if let Some(w) = &self.window {
            w.set_cursor(split_icon.unwrap_or(if over_text {
                winit::window::CursorIcon::Text
            } else {
                winit::window::CursorIcon::Default
            }));
        }
    }

    /// ドラッグ中、マウスの位置までキャレットを動かして選択を広げる
    fn extend_selection_to_mouse(&mut self) {
        // Ctrl のドラッグ: 足したカーソルの選択を広げる
        if let Some(at) = self.text_drag.and_then(|d| d.cursor) {
            self.drag_added_cursor(at);
            return;
        }
        // 行番号の欄のドラッグ: 表示行の単位で広げる
        if let Some(g) = self.text_drag.and_then(|d| d.gutter) {
            let Some((row, _)) = self.mouse_row_x() else {
                return;
            };
            if let Some((before, out)) =
                self.exec(|e, ctx| e.select_rows(ctx, g.first, row, g.base))
            {
                self.after_command(before, out, false);
            }
            return;
        }
        // トリプルクリックのドラッグ: 論理行の単位で広げる
        if let Some(from) = self.text_drag.and_then(|d| d.line_unit) {
            let Some((pos, _)) = self.mouse_text_pos() else {
                return;
            };
            let to = self.editor.doc.buffer.line_of(pos);
            let before = self.begin_snapshot();
            let out = self.editor.select_lines(from, to);
            self.after_command(before, out, false);
            return;
        }
        if self.text_drag.is_some_and(|d| d.boxed) {
            let Some((row, col)) = self.mouse_box_pos() else {
                return;
            };
            if let Some((before, out)) = self.exec(|e, ctx| e.box_extend(ctx, row, col)) {
                self.after_command(before, out, true);
            }
            return;
        }
        let Some((pos, upstream)) = self.mouse_text_pos() else {
            return;
        };
        // URL を選んだクリックは、押した位置から動かすまでは URL の選択のまま。動いたら、押した位置を起点にした範囲選択に移る
        let url_press = self.text_drag.and_then(|d| d.url_press);
        if url_press.is_some_and(|press| pos == press) {
            return;
        }
        if url_press.is_none()
            && pos == self.editor.caret()
            && upstream == self.editor.caret_upstream()
        {
            return;
        }
        let before = self.begin_snapshot();
        if let Some(press) = url_press {
            if let Some(d) = &mut self.text_drag {
                d.url_press = None;
            }
            self.editor.set_caret_at(press, false, false);
        }
        self.editor.set_caret_at(pos, true, upstream);
        let out = Outcome {
            moved: true,
            ..Outcome::default()
        };
        self.after_command(before, out, false);
    }

    /// 枠の外へのドラッグでスクロールする量 (行, 桁)。枠の中なら (0, 0)。
    /// 枠は、表のペインでは表のセルの領域(固定した見出し行の下)、そうでなければ本文の領域
    pub(crate) fn autoscroll_step(&self) -> (i64, i64) {
        let Some(geo) = self.geometry() else {
            return (0, 0);
        };
        let area = self.table_scroll_area().unwrap_or_else(|| geo.text_area());
        let (dy, dx) = layout::autoscroll_step(&geo, area, self.mouse);
        // 行番号の欄のドラッグは、横には送らない
        if self.text_drag.is_some_and(|d| d.gutter.is_some()) {
            (dy, 0)
        } else {
            (dy, dx)
        }
    }

    pub(crate) fn autoscroll_due(&self) -> Option<Instant> {
        [
            self.text_drag.and_then(|d| d.autoscroll_next),
            self.auto_scroll.map(|a| a.next),
            self.drop_scroll_next,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    // ---- オートスクロール(中ボタン) ----

    /// 中ボタンを押した: 本文の上ならオートスクロールを始める。動いているときは終える
    pub(crate) fn on_middle_press(&mut self) {
        self.close_completion();
        if self.end_auto_scroll() {
            return;
        }
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        // タブバーの上では、押した所を覚える(離したときに、同じタブの上ならそのタブを閉じる)
        if self.tabbar_middle_down(x, y) {
            return;
        }
        // 本文の上で中クリックに割り当てがあれば、オートスクロールは始めず、その割り当てを行う
        if let Some(cmd) = self.mouse_binding(KeyBase::MiddleClick) {
            self.run_button_command(cmd);
            return;
        }
        self.begin_auto_scroll(true);
    }

    /// オートスクロールのコマンド: 動いていれば終える。動いていなければ、マウスポインターがウィンドウの中の
    /// 本文の上にあるときだけ、その位置から始める(ボタンを押していないので、押したままの動きは無い)
    fn auto_scroll_command(&mut self) {
        self.close_completion();
        if self.end_auto_scroll() || !self.cursor_in_window {
            return;
        }
        self.begin_auto_scroll(false);
    }

    /// マウスの位置から、オートスクロールを始める(`held` はボタンを押したままか)。
    /// 変換中・パネルの上・本文の外・分割バーの上では始めない
    fn begin_auto_scroll(&mut self, held: bool) {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        // パネル・ツールバー・タブバー・分割バーの上では始めない
        if self.preedit.is_some() || self.panel_contains(x, y) {
            return;
        }
        if let Some(n) = self.pane_at_mouse()
            && n != self.panes.current
        {
            self.set_current_pane(n);
        }
        let Some(geo) = self.geometry() else { return };
        let area = self.table_scroll_area().unwrap_or_else(|| geo.text_area());
        if !area.contains_point(x, y) || self.split_target_at(x, y).is_some() {
            return;
        }
        let now = Instant::now();
        self.auto_scroll = Some(AutoScroll {
            origin: self.mouse,
            last: now,
            next: now + AUTOSCROLL_INTERVAL,
            held,
            dragged: false,
            rest: (0.0, 0.0),
        });
        if held {
            self.mouse_capture.capture(self.owner());
        }
        self.set_auto_scroll_cursor();
        self.paint_all();
    }

    /// 中ボタンを離した: 押したまま動かしていたなら、ここで終える
    pub(crate) fn on_middle_release(&mut self) {
        // タブバーで押していたなら、ここで終わり(同じタブの上ならそのタブを閉じる)
        if self.tabbar_middle_up() {
            return;
        }
        let Some(a) = &mut self.auto_scroll else {
            return;
        };
        a.held = false;
        if a.dragged {
            self.end_auto_scroll();
        } else {
            self.mouse_capture.release();
        }
    }

    /// オートスクロールを終える。動いていたなら true(印を消すため描き直す)
    pub(crate) fn end_auto_scroll(&mut self) -> bool {
        if self.auto_scroll.take().is_none() {
            return false;
        }
        self.mouse_capture.release();
        if let Some(w) = &self.window {
            w.set_cursor(winit::window::CursorIcon::Text);
        }
        self.paint_all();
        true
    }

    /// オートスクロールの間の、マウスの形(全方向の移動)
    fn set_auto_scroll_cursor(&self) {
        if let Some(w) = &self.window {
            w.set_cursor(winit::window::CursorIcon::AllScroll);
        }
    }

    /// マウスの動き: オートスクロールの間は、中ボタンを押したまま止まる幅の外へ出たかを覚える
    fn auto_scroll_mouse_move(&mut self) -> bool {
        let Some(a) = &mut self.auto_scroll else {
            return false;
        };
        let scale = self.gfx.as_ref().map_or(1.0, |g| g.scale);
        let stop = layout::AUTO_SCROLL_STOP_PX * scale;
        if a.held
            && ((self.mouse.x - a.origin.x).abs() > stop
                || (self.mouse.y - a.origin.y).abs() > stop)
        {
            a.dragged = true;
        }
        self.set_auto_scroll_cursor();
        true
    }

    /// オートスクロールを時間で進める
    fn auto_scroll_tick(&mut self, now: Instant) {
        let Some(mut a) = self.auto_scroll else {
            return;
        };
        if now < a.next {
            return;
        }
        let dt = now.duration_since(a.last).as_secs_f64().min(0.25);
        a.last = now;
        a.next = now + AUTOSCROLL_INTERVAL;
        let scale = self.gfx.as_ref().map_or(1.0, |g| g.scale);
        a.rest.0 += layout::auto_scroll_speed(self.mouse.y - a.origin.y, scale) * dt;
        a.rest.1 += layout::auto_scroll_speed(self.mouse.x - a.origin.x, scale) * dt;
        let (iy, ix) = (a.rest.0.trunc(), a.rest.1.trunc());
        a.rest.0 -= iy;
        a.rest.1 -= ix;
        self.auto_scroll = Some(a);
        if iy == 0.0 && ix == 0.0 {
            return;
        }
        // 表のペインは、縦はレコード・横は列で送る(ホイールと同じ)
        let target = self.panes.current;
        if self.pane_table(target).is_some() {
            self.table_scroll_by(target, iy as i64, ix as i64);
            // インジケーターが画面の移動に引きずられないよう全体を再描画する
            self.paint_all();
        } else {
            // 画面をずらす 1 回の再描画(新しく見えた行と、インジケーターの旧位置・移動先)で済ませる(`scroll_to_pos`)
            if iy != 0.0 {
                self.scroll_by_rows(iy as i64);
            }
            if ix != 0.0 {
                self.scroll_by_cols(ix as i64);
            }
        }
    }

    pub(crate) fn autoscroll_tick(&mut self, now: Instant) {
        self.auto_scroll_tick(now);
        self.drop_scroll_tick(now);
        let Some(due) = self.text_drag.and_then(|d| d.autoscroll_next) else {
            return;
        };
        if now < due {
            return;
        }
        let (dy, dx) = self.autoscroll_step();
        if let Some(d) = &mut self.text_drag {
            d.autoscroll_next = ((dy, dx) != (0, 0)).then_some(now + AUTOSCROLL_INTERVAL);
        }
        if self.table.drag.is_some() {
            self.table_autoscroll(dy, dx);
            return;
        }
        if dy != 0 {
            self.scroll_by_rows(dy);
        }
        if dx != 0 {
            self.scroll_by_cols(dx);
        }
        self.extend_selection_to_mouse();
    }
}

/// ステータスバーの欄をダブルクリックしたときの働き
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusAction {
    /// 「文字コードの指定」のダイアログを出す
    Charset,
    /// 挿入/上書きを切り替える
    ToggleOverwrite,
}

/// 位置 `(x, y)` の欄に当たる働き(どの欄でもなければ None)
fn status_action(encoding: &Rect, mode: &Rect, x: i32, y: i32) -> Option<StatusAction> {
    if encoding.contains_point(x, y) {
        Some(StatusAction::Charset)
    } else if mode.contains_point(x, y) {
        Some(StatusAction::ToggleOverwrite)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/edit/tests.rs"]
mod tests;
