//! アプリのコマンドの型(`AppCommand`)と、コマンドに付いた判定。
//! キーの名前は `keyname`、キー → コマンドの表は `keytable`。

use reppuu_core::{CharCode, CharConv, Command, Conversion, EolKind, LineOp, MoveKind, RangeKind};
use reppuu_csv::{Delimiter, Quote};
use reppuu_view::{Move, Select, SplitMenu};
use winit::keyboard::ModifiersState;

use crate::config::WrapMode;
use crate::isearch::ISearchKind;
use crate::launch::TerminalKind;
use crate::manual::ManualPage;

/// 表ペインでのセル移動・編集操作(キー割り当てから引いたコマンドの種別)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKey {
    /// 今のセルを動かす
    Move { mv: Move, extend: bool },
    /// 範囲を選ぶ
    Select(Select),
    /// F2: 編集モードで入力欄を開く
    Edit,
    /// Backspace: 入力モードで、空の入力欄を開く
    Erase,
    /// Delete: 範囲のセルの値を消す
    ClearCells,
}

/// 表のペインの行と列の操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableOp {
    /// 挿入のキー: 列の全体を選んでいれば列、そうでなければ行
    Insert,
    /// 削除のキー: 同じく
    Delete,
    InsertRows,
    DeleteRows,
    InsertCols,
    DeleteCols,
    /// 選んだ列(無ければ今のセルの列)の幅を自動調整する
    FitColumns,
    /// 今のセルの列で昇順に並べ替える
    SortAscending,
    /// 今のセルの列で降順に並べ替える
    SortDescending,
    /// 絞り込みの入り切り
    Filter,
    /// 今のセルの列の絞り込みのダイアログ
    FilterColumn,
    /// 今のセルの値だけを選んだ値にして、その列を絞り込む
    FilterByValue,
    /// すべての列の条件を外す
    RemoveFilter,
    /// 今の本文で条件に照らして表示・非表示を再判定する
    ReapplyFilter,
}

impl TableOp {
    /// 本文を書き換える操作か(ビューモードなどで受け付けない)
    pub fn edits(self) -> bool {
        !matches!(
            self,
            TableOp::FitColumns
                | TableOp::Filter
                | TableOp::FilterColumn
                | TableOp::FilterByValue
                | TableOp::RemoveFilter
                | TableOp::ReapplyFilter
        )
    }
}

/// app が実行するコマンド。文書の編集は core の `Command`、
/// クリップボードやスクロールなど文書の外の機能を使うものはここで分ける
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCommand {
    Edit(Command),
    /// キャレットを動かさずにスクロールする(行数。上が負)
    ScrollLines(i64),
    Copy,
    Cut,
    Paste,
    /// 矩形貼り付け(Shift+F9。矩形の印が無い文字列も矩形で貼る)
    PasteBox,
    /// 読み込み・保存の中止(Esc)
    Cancel,
    /// 新規(Ctrl+N)
    New,
    /// ファイルを開く(Ctrl+O)
    Open,
    /// 上書き保存(Ctrl+S)
    Save,
    /// 名前を付けて保存(Ctrl+Shift+S)
    SaveAs,
    /// すべてのウィンドウの、変更のある文書を上書き保存する(メニューから。確認は出さない)
    SaveAll,
    /// 上書き保存して、今のウィンドウを閉じる(メニューから)
    SaveAndClose,
    /// ファイルのプロパティのダイアログ(Alt+Enter)
    FileProperties,
    /// 今のファイルを OS の関連付けで開く(Ctrl+B)
    Browse,
    /// ファイルのあるフォルダーで、ターミナルを開く(メニューから。`admin` なら管理者として)
    OpenTerminal {
        kind: TerminalKind,
        admin: bool,
    },
    /// 描画キャッシュを破棄してウィンドウ全体を再描画する(F5)
    Redraw,
    /// 検索パネルを開く(Ctrl+F)
    FindPanel,
    /// 次を検索(F3)
    FindNext,
    /// 前を検索(Shift+F3)
    FindPrev,
    /// 検索マークの付け外し(Ctrl+F3)
    MarkToggle,
    /// ブックマークの設定・解除(Ctrl+F2)
    BookmarkToggle,
    /// 次のブックマークへ(F2)
    BookmarkNext,
    /// 前のブックマークへ(Shift+F2)
    BookmarkPrev,
    /// ブックマークの全解除(Shift+Ctrl+F2)
    BookmarkClear,
    /// ブックマークの一覧(Alt+F2)
    BookmarkList,
    /// アウトライン解析(F11)
    Outline,
    /// インクリメンタルサーチ(キーは割り当てない。メニューから)。`backward`: 後方、`kind`: そのまま・正規表現・MIGEMO
    ISearch {
        backward: bool,
        kind: ISearchKind,
    },
    /// 検索開始位置へ戻る(Shift+Ctrl+F3)
    SearchStartReturn,
    /// 移動履歴: 前へ(Alt+P)
    JumpHistoryPrev,
    /// 移動履歴: 次へ(Alt+N)
    JumpHistoryNext,
    /// 現在位置を移動履歴に登録(キーは割り当てない。メニューから)
    JumpHistoryAdd,
    /// 置換パネルを開く(Ctrl+R)
    ReplacePanel,
    /// 行ジャンプのパネルを開く(Ctrl+J)
    JumpPanel,
    /// Grep のパネルを開く(Ctrl+G)
    GrepPanel,
    /// Grep 置換のパネルを開く(メニューのみ。キーは無い)
    GrepReplacePanel,
    /// タグジャンプ(F12・Ctrl+T)
    TagJump,
    /// タグジャンプバック(Shift+F12・Shift+Ctrl+T)
    TagJumpBack,
    /// ダイレクトタグジャンプ(メニューのみ。キーは無い)
    DirectTagJump,
    /// キーワードを指定してタグジャンプ(メニューのみ。キーは無い)
    KeywordTagJump,
    /// タグファイルの作成(メニューのみ。キーは無い)
    MakeTagFile,
    /// 対括弧の検索(Ctrl+[・Ctrl+])
    BracketMatch,
    /// ファイル内容比較(Ctrl+Enter)
    Compare,
    /// DIFF差分表示(メニューから)
    DiffDialog,
    /// 次の差分へ・前の差分へ・差分表示の全解除(メニューから)
    DiffNext,
    DiffPrev,
    DiffReset,
    /// 外部コマンドの実行のダイアログ(Ctrl+F5)
    ExecCommand,
    /// アウトプットウィンドウを前面に表示する。無ければ空のウィンドウを作る(メニューから。キー未割り当て)
    ShowOutput,
    /// アウトラインウィンドウをファイルツリーとして開く(メニューから。キー未割り当て)
    FileTree,
    /// 動いている SQL*Plus で、今のファイルを実行する(メニューから。キーは割り当てない)
    SqlPlusRun,
    /// 起動中の SQL*Plus ウィンドウを前面に表示する(Shift+F11)
    SqlPlusActivate,
    /// 同じ名前のヘッダー・ソースを開く(Ctrl+Shift+H)
    OpenHeaderSource,
    /// 付属のヘルプのページをブラウザーで開く(目次は Alt+F1、キーワード検索は Shift+Alt+F1)
    Manual(ManualPage),
    /// 外部ヘルプ(Ctrl+F1)
    ExtHelp,
    /// 外部 HTML ヘルプ(F1)
    ExtHtmlHelp,
    /// キーワードヘルプの自動で表示の切り替え(メニューから。キーは割り当てない。設定ファイルの `assist.keyword_help_auto` に書く)
    ToggleKeywordHelpAuto,
    /// 表示中のキーワード説明の訳語をクリップボードへコピーする(右クリックメニューから。キー未割り当て)
    CopyKeywordHelp,
    /// 出している説明の辞書を、その語の行へ移って開く(右クリックのメニューから。キーは割り当てない)
    OpenKeywordDict,
    /// 折り返しの方法を切り替える(Ctrl+Alt+X/S/W。今の文書だけの一時的な切り替え)
    Wrap(WrapMode),
    /// 今の文書だけの CSV の区切り文字の指定(メニューから。None は自動判定に戻す)
    CsvDelimiter(Option<Delimiter>),
    /// 今の文書だけの CSV の囲み文字の指定(メニューから。None は自動判定に戻す)
    CsvQuote(Option<Quote>),
    /// 指定した文字コードで開き直す(キーは割り当てない。メニューから)
    Reopen(CharCode),
    /// 今の文字コードで開き直す(メニューから)
    ReopenSame,
    /// コードページを選んで、そのコードページで開き直す(キーは割り当てない。メニューから)
    ReopenCodePage,
    /// ウィンドウを閉じる(メニューから。変更があれば確認する)
    Close,
    /// 今の文書を閉じて、無題の文書にする(メニューから。変更があれば確認する)
    CloseToUntitled,
    /// 今の文書を閉じて、続けて「開く」のダイアログを出す(メニューから)
    CloseAndOpen,
    /// 「文字コードの指定」のダイアログ(メニューから。ステータスバーの欄のダブルクリックと同じ)
    CharsetDialog,
    /// 入力改行コードを替える(メニューから。ステータスバーの欄の右クリックと同じ)
    SetInputEol(EolKind),
    /// ビューモードの切り替え(メニューから)
    ToggleViewMode,
    /// タイプ別設定一覧のダイアログ(Ctrl+4)
    TypeList,
    /// 今の文書のタイプ別設定のダイアログ(Ctrl+5)
    TypeSettings,
    /// 共通設定のダイアログ(Ctrl+6)
    CommonSettings,
    /// 履歴とお気に入りの管理のダイアログ(メニューから。キーの割り当ては無い)
    HistoryManage,
    /// プロファイルマネージャ(メニューから。キーの割り当ては無い)
    ProfileManager,
    /// フォントのダイアログ(Ctrl+7)
    FontSettings,
    /// ツールバーの表示の切り替え(メニューから。設定ファイルの `view.toolbar` に書く)
    ToggleToolbar,
    /// ステータスバーの表示の切り替え(メニューから。設定ファイルの `view.status_bar` に書く)
    ToggleStatusBar,
    /// タブバーの表示の切り替え(メニューから。設定ファイルの `tab_bar.show` に書く)
    ToggleTabBar,
    /// ファンクションキーバーの表示を切り替える(メニューから。設定ファイルの `view.function_keys` に保存)
    ToggleFunctionKeys,
    /// ミニマップの表示の切り替え(メニューから。設定ファイルの `view.minimap` に書く)
    ToggleMinimap,
    /// バージョン情報(メニューから)
    About,
    /// すべてのウィンドウを閉じる(Shift+Alt+F4)
    CloseAll,
    /// 編集の全終了(メニューバーには無い。働きは「すべて閉じる」と同じで、常駐していなければ烈風も終える)
    QuitAll,
    /// すべてのウィンドウを閉じて、烈風を終える(ファイル(F) の「終了」)
    ExitApp,
    /// このウィンドウ以外を閉じる(メニューから)
    CloseOthers,
    /// 次のウィンドウを前に出す(Ctrl+Tab)
    NextWindow,
    /// 前のウィンドウを前に出す(Shift+Ctrl+Tab)
    PrevWindow,
    /// ウィンドウ一覧をポップアップで出す(メニューから)
    WindowList,
    /// ウィンドウの管理のダイアログを出す(メニューから)
    WindowManager,
    /// 重ねて表示(Ctrl+Alt+E)
    Cascade,
    /// 上下に並べて表示(Ctrl+Alt+H)
    TileStacked,
    /// 左右に並べて表示(Ctrl+Alt+T)
    TileSideBySide,
    /// 常に手前に表示の切り替え(メニューから。今のウィンドウだけの状態で、保存しない)
    ToggleTopmost,
    /// 縦方向に最大化(Shift+Ctrl+Alt+↑)
    MaximizeVertically,
    /// 横方向に最大化(Shift+Ctrl+Alt+→)
    MaximizeHorizontally,
    /// すべて最小化(Shift+Ctrl+Alt+↓)
    MinimizeAll,
    /// 空の文書の新しいグループ(新しいウィンドウ)を開く(メニューから)
    NewWindow,
    /// グループを閉じる(メニューから)
    CloseGroup,
    /// グループ化の入・切(メニューから。設定ファイルの `tab_bar.group` に書く)
    ToggleGroup,
    /// 今のタブより左・右のタブをすべて閉じる(メニューから)
    CloseLeft,
    CloseRight,
    /// 次・前のグループを前に出す(メニューから)
    NextGroup,
    PrevGroup,
    /// 今のタブを右・左へ 1 つ動かす(メニューから)
    MoveTabRight,
    MoveTabLeft,
    /// 今のタブを新しいグループにする(メニューから)
    SeparateTab,
    /// 今のタブを次・前のグループへ移す(メニューから)
    JoinNext,
    JoinPrev,
    /// 現在の文書のファイル名・フルパスをクリップボードへコピーする(メニューから)
    CopyFileName,
    CopyFilePath,
    /// 今の文書のファイルのあるフォルダーをエクスプローラーで開き、ファイルを選ぶ(メニューから)
    OpenFolder,
    /// ウィンドウの分割(上下 F4・Shift+Ctrl+-、左右 Shift+F4・Shift+Ctrl+\、縦横 Shift+Ctrl+;)。
    /// 分けていなければ中央で分け、分けていれば解除する
    Split(SplitMenu),
    /// 今のペインの表形式表示の入り切り(Shift+F5)
    ToggleTable,
    /// 表形式表示の見出し行の固定の入り切り(メニューから。今の文書だけの切り替え)
    ToggleTableHeader,
    /// 表のペインの行・列の挿入と削除、列幅の自動調整(表のペインでだけ働く)
    Table(TableOp),
    /// 表のペインのセルの動き(表のペインが働いていて、セルの入力欄が閉じているときだけ働く)
    Cell(TableKey),
    /// 同じ文字を次も選択(Shift+Ctrl+W)。選択の無いカーソルは、単語を選ぶ
    SelectNextMatch,
    /// 各行の行末にカーソルを置く(Shift+Alt+I)
    CursorsAtLineEnds,
    /// 行切り取り(折り返し単位。行フラグ付きでクリップボードへコピーし、行を削除する)
    RowCut,
    /// 行の操作・整形・変換・文字コード変換
    Line(LineOp),
    /// 単語・行頭まで・行末までの切り取り(`cut`)と削除
    RangeEdit {
        kind: RangeKind,
        cut: bool,
    },
    /// 日付(`time` が偽)・時刻の挿入
    InsertDateTime {
        time: bool,
    },
    /// 最近使ったファイル(`folders` なら最近使ったフォルダー)のパスを、新しい順に 1 行ずつ入れる
    InsertRecent {
        folders: bool,
    },
    /// コントロールコードのダイアログを出して、選んだコードを入れる
    ControlCode,
    /// 選んだ文字列を Base64(`uu` なら uuencode)として復号し、ファイルに保存する
    DecodeSave {
        uu: bool,
    },
    /// コピーの種類を指定したコピー
    CopyAs(CopyKind),
    /// 現在位置の単語選択
    SelectWord,
    /// カーソル行をウィンドウ中央へ(キャレットは動かさずにスクロールする)
    CenterLine,
    /// 単語補完(Ctrl+Space・Ctrl+/)
    Complete,
    /// 再変換(メニューから。選択文字列、未選択時はキャレット位置の単語を IME で再変換する)
    Reconvert,
    /// 1 行選択(キャレットのある論理行の全体を、改行を含めて選ぶ)
    SelectLine,
    /// オートスクロール: 動いていれば終え、動いていなければ、マウスポインターが本文の上にあるときだけ、その位置から始める
    AutoScroll,
    /// ホイールの 1 目盛り(`page` なら 1 目盛りで 1 ページ)を、今のペインに当てる
    Wheel {
        dir: WheelDir,
        page: bool,
    },
    /// フォントの大きさを 1 段ずつ変える(`larger` なら大きく。設定には書かない)
    FontSize {
        larger: bool,
    },
    /// 今の文書だけの折り返し桁数を、ウィンドウの幅 → 最大 → タイプ別設定の値の順に切り替える
    CycleWrapColumn,
    /// ステータスバーの選択の数を、文字数とバイト数で切り替える(このウィンドウだけ。設定には書かない)
    ToggleSelectionBytes,
    /// アウトラインウィンドウが開いていれば閉じ、無ければ開く
    ToggleOutline,
    /// タグジャンプの先を開いてから、元のウィンドウを閉じる
    CloseAndTagJump,
    /// ツールバーの検索ボックスへ入力を移す
    FocusSearchBox,
    /// ツールバーの「開く」の▼と同じ一覧を出す
    OpenList,
    /// キー割り当て一覧をクリップボードへコピーする
    CopyKeyBindings,
    /// 右クリックのメニューを、キャレットの位置に出す
    ContextMenu,
    /// タブメニューを、キーから呼んだときはタブバーが出ていれば今のタブの下(無ければキャレットの位置)に出す
    TabMenu,
    /// メニュー 1〜23(番号は 1 から。`USER_MENU_COUNT` まで)を、キャレットの位置に出す
    UserMenu(u8),
    /// キーマクロの記録の開始・終了
    KeyMacroRecord,
    /// キーマクロの実行
    KeyMacroRun,
    /// キーマクロの保存
    KeyMacroSave,
    /// キーマクロの読み込み
    KeyMacroLoad,
    /// キーマクロの手順だけの行(引数が無いと行えない。キー・メニューには割り当てられない)
    MacroStep(MacroOp),
}

/// キーマクロの手順だけの行の種類(パネル・ダイアログで実行した操作)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroOp {
    /// 置換(1 件)
    ReplaceOne,
    /// すべて置換
    ReplaceAll,
    /// 該当行のマーク
    MarkLines,
    /// Grep
    Grep,
    /// Grep 置換
    GrepReplace,
    /// 指定行へジャンプ
    JumpToLine,
    /// 外部コマンドの実行
    RunCommand,
}

/// 利用者が中身を決めるメニュー(メニュー 1〜)の数
pub const USER_MENU_COUNT: u8 = 23;

/// ホイールの向き(`Up` は奥へ回したときと同じ向き、`Right` は右の部分を見る向き)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelDir {
    Up,
    Down,
    Left,
    Right,
}

/// コピーの種類(メニューの項目ごと)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind {
    /// 改行をすべて CRLF にしてコピー
    Crlf,
    /// 折り返しの位置に改行を付けてコピー
    WrapBreaks,
    /// 選択のかかる行の全体を選び直してコピー
    SelectedLines,
    /// 選択のかかる行を、引用符を付けてコピー
    Quoted,
    /// 選択のかかる行を、行番号を付けてコピー
    Numbered,
    /// 色付き HTML(`numbered` なら行番号つき)でコピー
    Html { numbered: bool },
    /// フルパスと、カーソル位置(行,桁)
    PathWithPos,
    /// ファイルのあるフォルダーのフルパス
    FolderName,
}

/// ビューモードで受け付けないコマンドか: 本文を書き換える操作(元に戻す・やり直しを含む)のほか、
/// 置換パネルと挿入/上書きモードの切り替えも受け付けない。拒否時は通知を出さずに何もしない
pub fn forbidden_in_view_mode(cmd: AppCommand) -> bool {
    match cmd {
        AppCommand::Edit(c) => c.is_edit() || c == Command::ToggleOverwrite,
        AppCommand::Cut
        | AppCommand::Paste
        | AppCommand::PasteBox
        | AppCommand::ReplacePanel
        | AppCommand::RowCut
        | AppCommand::Line(_)
        | AppCommand::InsertDateTime { .. }
        | AppCommand::InsertRecent { .. }
        | AppCommand::ControlCode
        | AppCommand::Complete
        | AppCommand::Reconvert
        | AppCommand::RangeEdit { .. } => true,
        AppCommand::Table(op) => op.edits(),
        _ => false,
    }
}

/// キャレットの移動(`extend` なら選択を広げる)
pub(crate) const fn mv(kind: MoveKind, extend: bool) -> AppCommand {
    AppCommand::Edit(Command::Move { kind, extend })
}

pub(crate) const fn line(op: LineOp) -> AppCommand {
    AppCommand::Line(op)
}

pub(crate) const fn chars(conv: CharConv) -> AppCommand {
    AppCommand::Line(LineOp::Chars(conv))
}

pub(crate) const fn conv(kind: Conversion) -> AppCommand {
    AppCommand::Line(LineOp::CodeConvert(kind))
}

pub(crate) const fn range(kind: RangeKind, cut: bool) -> AppCommand {
    AppCommand::RangeEdit { kind, cut }
}

/// Space・Shift+Space を SPACE インデント・逆 SPACE インデントにするか。
/// 入る文字が半角空白 1 文字(`text`)で、Ctrl・Alt なし、変換中でなく、2 行以上の選択があるときだけ。
/// IME で全角空白を入れる・変換を始める動きは妨げない
pub fn is_space_indent(
    mods: ModifiersState,
    text: Option<&str>,
    composing: bool,
    multiline: bool,
) -> bool {
    !mods.control_key() && !mods.alt_key() && text == Some(" ") && !composing && multiline
}

/// キーボードイベントをキー入力として処理するか。
/// 押下イベントのみを扱う。winit はウィンドウがフォーカスを得た際に押下中のキーを合成イベント(`is_synthetic`)として送るが、
/// ダイアログを Enter で閉じた直後などに誤って改行が入力されるため除外する。
/// 変換中(IME)のキーは IME に委ねる
pub fn accepts_key(pressed: bool, synthetic: bool, composing: bool) -> bool {
    pressed && !synthetic && !composing
}

#[cfg(test)]
#[path = "../../../test/app/unit/keymap/tests.rs"]
mod tests;
