//! アウトラインウィンドウ(見出しツリーとブックマーク一覧を表示する独立した小型モードレスウィンドウ)のトレイトと、
//! OS 非依存の型・レイアウト計算。OS に依存するコードは持たない。実装は platform-win などが行う。
//!
//! 主ウィンドウをオーナーとする。表示内容は見出しツリー・ブックマーク一覧(仮想リスト: 行数と、描画時に行・列から
//! 文字列を返すコールバックを渡す)・メッセージの 3 種類。ユーザー操作はオープン時に渡すコールバックで app へ通知する
//! (処理は軽量に保ち、イベント通知の送信に留めること)。

use std::rc::Rc;

use crate::dock::{DockPlace, DockRanges};
use crate::types::{NativeWindow, Rect, Result};

/// ウィンドウの初期幅(DIP。表示スケールを乗算)
pub const OUTLINE_WIDTH_DIP: f64 = 320.0;
/// ウィンドウの初期高さ(主ウィンドウの高さに対する割合)
pub const OUTLINE_HEIGHT_RATIO: f64 = 0.8;
/// ウィンドウの最小サイズ(DIP)
pub const OUTLINE_MIN_WIDTH_DIP: i32 = 240;
pub const OUTLINE_MIN_HEIGHT_DIP: i32 = 260;
/// コントロール配置の寸法(DIP)
const MARGIN_DIP: f64 = 8.0;
const GAP_DIP: f64 = 6.0;
const CHECK_H_DIP: f64 = 20.0;
/// チェックボックスの上の 1 行(並び順・空行無視)の高さ
const VIEW_OPTION_H_DIP: f64 = 24.0;
const BUTTON_H_DIP: f64 = 26.0;
const BUTTON_W_DIP: f64 = 84.0;

/// ウィンドウタイトル・各コントロールの文言(現在の言語で app が渡す。`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineLabels {
    /// 見出しツリー表示時の初期タイトル(表示後は `set_tree_title` で更新)
    pub title_tree: String,
    /// ブックマーク一覧表示時のタイトル
    pub title_bookmarks: String,
    pub auto_close: String,
    pub focus_on_jump: String,
    /// 見出しツリーの並び順ラベルと選択肢(出現順・名前順)
    pub sort: String,
    pub sort_appearance: String,
    pub sort_name: String,
    /// ブックマーク一覧の「空行を無視する」チェックボックス
    pub ignore_blank: String,
    pub copy: String,
    pub jump: String,
    pub cancel: String,
    /// 一覧の列見出し(行・内容)
    pub column_line: String,
    pub column_text: String,
    /// 一覧の右クリックメニュー
    pub menu_delete: String,
    pub menu_delete_all: String,
    /// 大規模ツリーの分割挿入中に表示するメッセージ(「解析中...」)
    pub analyzing: String,
    /// ファイルツリー表示時のタイトル
    pub title_file_tree: String,
    /// 表示切替タブ 3 つの文言(アウトライン・ブックマーク・ファイルツリー)
    pub tab_outline: String,
    pub tab_bookmarks: String,
    pub tab_file_tree: String,
    /// ファイルツリー表示時の下部ボタン(設定ダイアログを開く・ファイルを開く)
    pub settings: String,
    pub open: String,
    /// フォルダー読み込み中に子ノードとして表示する文言(「読み込み中...」)
    pub loading: String,
    /// ドッキング関連の文言
    pub dock: DockLabels,
}

/// ウィンドウ上部の表示切替タブ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineTab {
    Outline,
    Bookmarks,
    FileTree,
}

impl OutlineTab {
    /// 左から並べた順
    pub const ALL: [OutlineTab; 3] = [
        OutlineTab::Outline,
        OutlineTab::Bookmarks,
        OutlineTab::FileTree,
    ];

    /// 左から数えた番号(0 から)
    pub fn index(self) -> usize {
        match self {
            OutlineTab::Outline => 0,
            OutlineTab::Bookmarks => 1,
            OutlineTab::FileTree => 2,
        }
    }

    /// 番号から。範囲の外は None
    pub fn from_index(index: usize) -> Option<OutlineTab> {
        Self::ALL.get(index).copied()
    }
}

/// ファイルツリーのノード種別
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTreeNodeKind {
    /// まとめフォルダー(ツリー内のみの仮想フォルダー)
    Group,
    /// フォルダー(Grep 項目および配下フォルダー)
    Folder,
    /// ファイル
    File,
    /// 展開不可の注記行(「読み込み中...」「(ほかに N 個)」)
    Note,
}

/// ファイルツリーのノード 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTreeNode {
    /// app 側が割り当てる ID(ウィンドウは選択項目をこの ID で通知する。他項目と重複不可)
    pub id: usize,
    pub text: String,
    pub kind: FileTreeNodeKind,
    /// 未読み込みのフォルダーか。初回展開時に `OutlineEvent::FileTreeExpand` で通知し、
    /// `OutlineWindow::set_file_tree_children` で子が届くまで「読み込み中...」を 1 つ表示する
    pub lazy: bool,
    /// 初期状態で展開するか
    pub open: bool,
    pub children: Vec<FileTreeNode>,
}

/// ドッキング関連の文言(タイトルバーのツールチップ・右クリックメニュー・「ウィンドウの位置」メニュー。`&` がアクセスキー)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockLabels {
    pub tip_update: String,
    pub tip_window: String,
    pub tip_close: String,
    pub band_update: String,
    pub band_copy: String,
    pub band_window: String,
    pub band_close: String,
    pub left: String,
    pub right: String,
    pub top: String,
    pub bottom: String,
    pub floating: String,
    pub no_dock: String,
    pub sync: String,
    pub inherit_common: String,
    pub inherit_type: String,
    pub unify: String,
    /// 「位置と大きさを記憶する」
    pub remember_geometry: String,
}

/// 「ウィンドウの位置」メニューで選択された操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockCommand {
    /// 配置先(左・右・上・下・フローティング・ドッキング禁止)
    Place(DockPlace),
    /// 「ドッキング配置を同期」
    Sync,
    /// 「ドッキング配置を共通継承」
    InheritCommon,
    /// 「ドッキング配置をタイプ別継承」
    InheritType,
    /// 「継承情報を統一」
    Unify,
    /// 「位置と大きさを記憶する」(トグル)
    RememberGeometry,
}

/// 「ウィンドウの位置」メニューのチェック状態の元になる現在状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DockMenuState {
    pub place: DockPlace,
    /// ドッキング配置を同期中か
    pub sync: bool,
    /// タイプ別継承か(false は共通継承)
    pub type_level: bool,
    /// フローティングウィンドウの位置・サイズを記憶するか
    pub remember_geometry: bool,
}

/// チェックボックスと並び順の状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutlineChecks {
    /// 「自動的に閉じる」
    pub auto_close: bool,
    /// 「フォーカスを移す」
    pub focus_on_jump: bool,
    /// 見出しツリーを名前順にするか(false は出現順)
    pub sort_by_name: bool,
    /// ブックマーク一覧で空行を無視するか
    pub ignore_blank: bool,
}

/// フローティングウィンドウを開く・戻すときに使う記憶済みの位置・サイズ。記憶しない設定では None
pub fn remembered_for_open(
    remember_geometry: bool,
    remembered: Option<OutlinePlacement>,
) -> Option<OutlinePlacement> {
    if remember_geometry { remembered } else { None }
}

/// 閉じる際(ドッキング・フローティング切り替え時を含む)に現在の位置・サイズを記憶するか。
/// 記憶設定が有効でフローティング表示のときのみ(ドッキング時の位置はフローティング位置ではないため)
pub fn remember_on_close(remember_geometry: bool, docked: bool) -> bool {
    remember_geometry && !docked
}

/// 見出しツリーの項目 1 件
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    /// 深さ(最上位が 0)
    pub depth: usize,
    pub text: String,
}

/// 一覧のセル文字列を返すコールバック(行は 0 始まり、列は 0 が「行」・1 が「内容」)
pub type OutlineCell = Rc<dyn Fn(usize, usize) -> String>;

/// ウィンドウに表示する内容
#[derive(Clone)]
pub enum OutlineContent {
    /// 見出しツリー。`more` があれば末尾にジャンプ不可の項目として追加する(「(ほかに N 個の見出しがあります)」)
    Tree {
        items: Vec<OutlineItem>,
        more: Option<String>,
    },
    /// ブックマーク一覧。`select` の行を選択状態にする
    List {
        count: usize,
        cell: OutlineCell,
        select: Option<usize>,
    },
    /// コントロールの代わりにメッセージだけを表示する(「解析中...」など)。タイトルは見出しツリーのものを流用
    Message(String),
    /// ファイルツリー。`source` は上部の 1 行表示(設定元など)。`roots` は最上位のノード
    FileTree {
        source: String,
        roots: Vec<FileTreeNode>,
    },
}

/// ウィンドウから app へのイベント通知
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineEvent {
    /// 項目へジャンプ(ツリー: 見出し番号、一覧: 行番号。ダブルクリック・Enter・「ジャンプ」)
    Jump(usize),
    Copy,
    /// キャンセル(ボタン・Esc・閉じるボタン)
    Cancel,
    /// チェックボックスまたは並び順の変更(変更時は全状態を送信)
    Checks(OutlineChecks),
    /// 一覧の行のブックマークを削除(右クリックメニュー・Delete キー)
    DeleteBookmark(usize),
    DeleteAllBookmarks,
    /// ウィンドウが前面に出た(一覧を再構築するため)
    Raised,
    /// ウィンドウ内で F11 が押された
    ShowOutline,
    /// ウィンドウ内で Alt+F2 が押された
    ShowBookmarks,
    /// 「ウィンドウの位置」メニューの選択、またはドッキング可能範囲へのドロップ(`Place(辺)`)
    Dock(DockCommand),
    /// ドッキングウィンドウをドッキング不可の位置へドロップした(画面座標のフローティング矩形)
    Undock(Rect),
    /// ドッキングウィンドウの [×](閉じる)
    DockClose,
    /// ドッキングウィンドウ内で Esc が押された(本文へフォーカスを戻す。閉じない)
    FocusEditor,
    /// ファイルツリータブの選択、またはタイトルバーの「更新」(ファイルツリー表示時)
    ShowFileTree,
    /// ファイルツリーで未読み込みフォルダー(`FileTreeNode::id`)を初回展開した
    FileTreeExpand(usize),
    /// ファイルツリーの「設定」(設定ダイアログを開く)
    FileTreeSettings,
}

/// ウィンドウを開く際のオプション
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineOptions {
    pub labels: OutlineLabels,
    /// チェックボックスと並び順の初期状態
    pub checks: OutlineChecks,
    /// フローティングウィンドウの位置・サイズを記憶するか(false なら初期位置・サイズで開き、閉じる際も記憶しない)
    pub remember_geometry: bool,
    /// 最初からドッキング表示で開くときのウィンドウ矩形(オーナー内側座標。物理ピクセル)
    pub dock_rect: Option<Rect>,
}

/// アウトラインウィンドウ。UI スレッド上で作成・使用する。内部状態はウィンドウが閉じるまで生存する
pub trait OutlineWindow {
    /// ウィンドウを開く(`owner` がオーナー。初期位置・サイズは記憶値(全ウィンドウで最後に閉じた値を共有。
    /// 起動時に履歴ファイルから読んだ値も同様。画面外になる場合は不使用)があればそれ、なければ `outline_initial_rect`)。
    /// 表示内容は `set_content` で設定する。すでに開いていれば何もしない
    fn open(
        &self,
        owner: NativeWindow,
        options: OutlineOptions,
        on_event: Box<dyn Fn(OutlineEvent)>,
    ) -> Result<()>;

    fn is_open(&self) -> bool;

    /// 表示内容を切り替える(タイトルも合わせて更新)。閉じていれば何もしない
    fn set_content(&self, content: OutlineContent);

    /// 見出しツリー・メッセージ表示時のウィンドウタイトルを変更する(閉じていれば何もしない)。
    /// ブックマーク一覧表示中は、次回ツリーかメッセージを表示する際から適用される
    fn set_tree_title(&self, title: &str);

    /// 現在選択中の項目(ツリー: 見出し番号、一覧: 行番号、ファイルツリー: `FileTreeNode::id`)。未選択なら None
    fn selected(&self) -> Option<usize>;

    /// 上部タブの選択を切り替える(`OutlineEvent` は発火しない。閉じていれば何もしない)。
    /// 3 種類で `Message` を共有するため内容からは判定できない。app が表示内容に合わせて渡す
    fn set_tab(&self, tab: OutlineTab) {
        let _ = tab;
    }

    /// 以前設定したファイルツリーを展開状態を保ったまま再表示する。未設定なら false(`set_content` で設定する)
    fn show_file_tree(&self) -> bool {
        false
    }

    /// ファイルツリーのノード `parent`(`FileTreeNode::id`)の子を `children` に置き換える(「読み込み中...」は削除)。
    /// 対象ノードが現行ツリーに無ければ(再構築後に届いた古い結果)何もしない
    fn set_file_tree_children(&self, parent: usize, children: Vec<FileTreeNode>) {
        let _ = (parent, children);
    }

    /// ウィンドウを非表示(`false`)・再表示(`true`。前面化・フォーカス移動なし)する。閉じていれば何もしない。
    /// タブ切り替え時にオーナーの主ウィンドウと一緒に表示・非表示するために使う
    fn set_visible(&self, visible: bool) {
        let _ = visible;
    }

    /// ウィンドウを前面に出し、内容コントロールへフォーカスを移す
    fn bring_to_front(&self);

    /// ウィンドウを閉じる(閉じる位置・サイズは次回オープン時に使用)。ウィンドウハンドルは即座に手放し、
    /// 大規模ツリーのノードは `work` で段階的に削除してから破棄する
    fn close(&self);

    /// オーナーウィンドウ `owner` を前面化して入力フォーカスを移す(ジャンプ後に主ウィンドウへ戻す用途)。
    /// OS の前面化制限で失敗した場合は何もしない。
    /// winit の `focus_window` のようなキー入力擬装(左 Alt の押下・解放が送られメニューバーへ移る)は使わない
    fn focus_owner(&self, owner: NativeWindow);

    /// 開いているウィンドウのチェックボックス・並び順を更新する(閉じていれば何もしない。
    /// `OutlineEvent::Checks` は発火しない)。別ウィンドウで設定変更された際に表示を同期するために使う
    fn set_checks(&self, checks: OutlineChecks);

    /// `UiTheme` の配色変更を開いているウィンドウに反映する(閉じていれば何もしない)
    fn apply_theme(&self);

    /// 開いているウィンドウの有効(`true`)・無効(`false`)を切り替える(閉じていれば何もしない)。
    /// オーナーの主ウィンドウを無効化してもオーナー付きウィンドウは操作可能なままのため、個別に切り替える
    fn set_enabled(&self, enabled: bool);

    /// 記憶している位置・サイズを返す。表示中(最小化除く)なら現在値、それ以外は最後に閉じたウィンドウの値
    /// (全ウィンドウでプロセスに 1 つを共有)。一度も記憶していなければ None。履歴ファイル保存用
    fn remembered(&self) -> Option<OutlinePlacement>;

    /// 記憶済みの位置・サイズを初期設定する(起動時に履歴ファイルから読んだ値を注入)。
    /// すでにプロセス内で記憶値がある場合は何もしない
    fn seed_remembered(&self, placement: OutlinePlacement);

    /// ドッキング表示に切り替える(オーナーの子ウィンドウ化。`rect` はオーナー内側座標、物理ピクセル)。閉じていれば何もしない
    fn dock(&self, rect: Rect) {
        let _ = rect;
    }

    /// フローティング表示に戻す(`rect` は画面座標のウィンドウ矩形。None なら記憶値を使用)
    fn undock(&self, rect: Option<Rect>) {
        let _ = rect;
    }

    /// ドッキング表示中か
    fn is_docked(&self) -> bool {
        false
    }

    /// ドッキング表示時のウィンドウ矩形を更新する(`rect` はオーナー内側座標)
    fn set_dock_rect(&self, rect: Rect) {
        let _ = rect;
    }

    /// ドラッグ時のドッキング可能範囲を事前に渡す(移動ループ中はアプリイベントが滞留するためウィンドウ側だけで判定する)。
    /// None はドッキング不可・範囲不明
    fn set_dock_ranges(&self, ranges: Option<DockRanges>) {
        let _ = ranges;
    }

    /// 「ウィンドウの位置」メニューのチェック状態算出用の現在状態を渡す
    fn set_dock_menu_state(&self, state: DockMenuState) {
        let _ = state;
    }

    /// 大規模ツリーの分割挿入中、または破棄待ちのウィンドウが残っているか(`work` で進める残作業があるか)
    fn has_work(&self) -> bool;

    /// 残作業を一定時間分進める(表示中ウィンドウの挿入を優先し、なければ破棄待ちウィンドウの削除を進める)。
    /// 残作業がまだあれば true。app がイベント処理の区切りごとに呼ぶ(OS タイマーは 1 回が間隔を超えると
    /// メッセージキューが空にならずアイドル通知が来なくなるため使わない。app の区切りなら入力処理と交互に進む)
    fn work(&self) -> bool;
}

/// 記憶するウィンドウ位置・サイズ。位置は画面座標(物理ピクセル)、サイズは外枠の論理ピクセル(物理ピクセル ÷ 表示スケール)。
/// 表示スケールが異なるモニター間でも見た目サイズが変わらないよう、サイズは物理ピクセルで保持しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlinePlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl OutlinePlacement {
    /// 画面の物理ピクセルの矩形 `rect` から、覚える値を作る(`scale` は表示スケール)
    pub fn from_rect(rect: Rect, scale: f64) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: logical_of(rect.w, scale),
            height: logical_of(rect.h, scale),
        }
    }

    /// 表示スケール `scale` の画面での、物理ピクセルの矩形
    pub fn to_rect(self, scale: f64) -> Rect {
        let px = |n: u32| (f64::from(n) * scale).round() as i32;
        Rect::new(self.x, self.y, px(self.width), px(self.height))
    }
}

/// 物理ピクセルの長さ `n` を、論理ピクセルに(四捨五入。負は 0)
fn logical_of(n: i32, scale: f64) -> u32 {
    (f64::from(n.max(0)) / scale).round() as u32
}

/// ウィンドウ矩形 `rect` を作業領域 `work` に収める。超過時は作業領域サイズまで縮小し、はみ出し時は内側へ寄せる
/// (作業領域と重ならないほど外にあるかは呼び出し側で事前確認する)
pub fn clamp_into_work(rect: Rect, work: Rect) -> Rect {
    let w = rect.w.min(work.w).max(1);
    let h = rect.h.min(work.h).max(1);
    let x = rect.x.clamp(work.x, (work.right() - w).max(work.x));
    let y = rect.y.clamp(work.y, (work.bottom() - h).max(work.y));
    Rect::new(x, y, w, h)
}

/// 記憶済みのウィンドウ矩形 `rect` を作業領域 `work` に配置する。重ならないほど外にあれば None(既定位置を使用)、
/// 重なっていれば `clamp_into_work` で収める
pub fn place_in_work(rect: Rect, work: Rect) -> Option<Rect> {
    rect.intersect(&work)?;
    Some(clamp_into_work(rect, work))
}

/// ウィンドウの初期位置・サイズ(物理ピクセル)。`owner` は主ウィンドウ内側範囲(画面座標)、
/// `scale` は表示スケール(1.0 = 100%)。主ウィンドウ右端内側に幅 320 DIP・高さ 8 割で上下中央揃えに配置する
pub fn outline_initial_rect(owner: Rect, scale: f64) -> Rect {
    let w = ((OUTLINE_WIDTH_DIP * scale).round() as i32).clamp(1, owner.w.max(1));
    let h = ((f64::from(owner.h) * OUTLINE_HEIGHT_RATIO).round() as i32).max(1);
    Rect::new(owner.right() - w, owner.y + (owner.h - h) / 2, w, h)
}

/// コントロール配置(ウィンドウ内側座標。物理ピクセル)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlineLayout {
    /// ツリー・一覧・メッセージの表示範囲
    pub content: Rect,
    /// チェックボックスの上の 1 行(ツリー時は並び順選択、ブックマーク一覧時は「空行を無視する」)
    pub view_option: Rect,
    pub auto_close: Rect,
    pub focus_on_jump: Rect,
    pub copy: Rect,
    pub jump: Rect,
    pub cancel: Rect,
}

/// ウィンドウ内寸 `width`×`height` に対するコントロール配置。上から表示内容(残り全体)、並び順・空行行、
/// チェックボックス 2 つ(縦並び)、ボタン 3 つ(コピー・ジャンプ・キャンセル。右揃え)
pub fn outline_layout(width: i32, height: i32, scale: f64) -> OutlineLayout {
    let px = |dip: f64| (dip * scale).round() as i32;
    let (margin, gap) = (px(MARGIN_DIP), px(GAP_DIP));
    let (check_h, button_h) = (px(CHECK_H_DIP), px(BUTTON_H_DIP));
    let view_h = px(VIEW_OPTION_H_DIP);
    let inner_w = (width - 2 * margin).max(0);
    // ボタンの幅: 3 つと間が内側に収まるように狭める
    let button_w = px(BUTTON_W_DIP).min((inner_w - 2 * gap) / 3).max(0);
    let buttons_y = (height - margin - button_h).max(0);
    let check2_y = (buttons_y - gap - check_h).max(0);
    let check1_y = (check2_y - check_h).max(0);
    let view_y = (check1_y - view_h).max(0);
    let content_h = (view_y - gap - margin).max(0);
    let cancel_x = margin + inner_w - button_w;
    let jump_x = cancel_x - gap - button_w;
    let copy_x = jump_x - gap - button_w;
    OutlineLayout {
        content: Rect::new(margin, margin, inner_w, content_h),
        view_option: Rect::new(margin, view_y, inner_w, view_h),
        auto_close: Rect::new(margin, check1_y, inner_w, check_h),
        focus_on_jump: Rect::new(margin, check2_y, inner_w, check_h),
        copy: Rect::new(copy_x, buttons_y, button_w, button_h),
        jump: Rect::new(jump_x, buttons_y, button_w, button_h),
        cancel: Rect::new(cancel_x, buttons_y, button_w, button_h),
    }
}

/// タブの行の高さ・設定元の行の高さ・その下の間(DIP)
const TAB_H_DIP: f64 = 26.0;
const SOURCE_H_DIP: f64 = 20.0;

/// 中身の範囲の上に足す、タブ行(と、ファイルツリー表示時にある設定元の行)の配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabStrip {
    /// タブ 3 つ(`OutlineTab::ALL` の順。左から、幅を等分する)
    pub tabs: [Rect; 3],
    /// 設定元の行(ファイルツリーのときだけ。そうでなければ高さ 0)
    pub source: Rect,
    /// 残りの、中身の範囲
    pub content: Rect,
}

/// 中身の範囲 `content` の上端に、タブの行を置く(`source_row` なら、その下に設定元の行も置く)。
/// 範囲が足りないときは、中身を 0 の大きさにする
pub fn tab_strip(content: Rect, scale: f64, source_row: bool) -> TabStrip {
    let px = |dip: f64| (dip * scale).round() as i32;
    let tab_h = px(TAB_H_DIP).min(content.h.max(0));
    let source_h = if source_row {
        px(SOURCE_H_DIP).min((content.h - tab_h).max(0))
    } else {
        0
    };
    let tab_w = (content.w / 3).max(0);
    let tabs = [0, 1, 2].map(|i| {
        let x = content.x + tab_w * i;
        // 最後のタブは、端数を引き受ける
        let w = if i == 2 { content.w - tab_w * 2 } else { tab_w };
        Rect::new(x, content.y, w.max(0), tab_h)
    });
    let used = tab_h + source_h;
    TabStrip {
        tabs,
        source: Rect::new(content.x, content.y + tab_h, content.w, source_h),
        content: Rect::new(
            content.x,
            content.y + used,
            content.w,
            (content.h - used).max(0),
        ),
    }
}

/// ファイルツリーのボタンの文字の左右の余白の合計(DIP)
const BUTTON_TEXT_PAD_DIP: f64 = 16.0;

/// ファイルツリーのフローティング表示時のレイアウト
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileTreeLayout {
    /// 表示範囲(タブ行・設定元行を除く前)
    pub content: Rect,
    pub auto_close: Rect,
    pub focus_on_jump: Rect,
    /// 下部ボタン 4 つ(設定・コピー・開く・キャンセルの順)
    pub buttons: [Rect; 4],
    /// ボタンを 2 段に折り返したか
    pub two_rows: bool,
}

/// ファイルツリー表示時のレイアウト(表示範囲・チェック 2 つ・右揃えの下部ボタン 4 つ)。
/// `text_w` は 4 ボタンのラベル幅の最大値(ピクセル)。縦方向は `outline_layout` を基準とし、左端の [▼] ボタン
/// (高さの 1.5 倍幅)の領域を確保する。収まらない幅では 2 段(上段: 設定・コピー、下段: 開く・キャンセル、列揃え)に分け、
/// チェックと表示範囲の下端をその分持ち上げる
pub fn file_tree_layout(width: i32, height: i32, scale: f64, text_w: i32) -> FileTreeLayout {
    let px = |dip: f64| (dip * scale).round() as i32;
    let (margin, gap) = (px(MARGIN_DIP), px(GAP_DIP));
    let button_h = px(BUTTON_H_DIP);
    let l = outline_layout(width, height, scale);
    let inner_w = (width - 2 * margin).max(0);
    let need = text_w.max(0) + px(BUTTON_TEXT_PAD_DIP);
    let available = (inner_w - button_h * 3 / 2 - gap).max(0);
    let full = px(BUTTON_W_DIP).max(need);
    let right = margin + inner_w;
    let y = l.copy.y;
    let w1 = full.min((available - 3 * gap) / 4).max(0);
    let two_rows = w1 < need;
    let (buttons, shift) = if two_rows {
        let w2 = full.min((available - gap) / 2).max(0);
        let shift = button_h + gap;
        let (left_x, right_x) = (right - 2 * w2 - gap, right - w2);
        let upper = y - shift;
        (
            [
                Rect::new(left_x, upper, w2, button_h),
                Rect::new(right_x, upper, w2, button_h),
                Rect::new(left_x, y, w2, button_h),
                Rect::new(right_x, y, w2, button_h),
            ],
            shift,
        )
    } else {
        let buttons = [3, 2, 1, 0]
            .map(|from_right| Rect::new(right - w1 - from_right * (w1 + gap), y, w1, button_h));
        (buttons, 0)
    };
    let up = |r: Rect| Rect::new(r.x, (r.y - shift).max(0), r.w, r.h);
    FileTreeLayout {
        // ファイルツリーは並びの行を出さないので、その分まで中身を伸ばす
        content: Rect::new(
            l.content.x,
            l.content.y,
            l.content.w,
            (l.content.h + l.view_option.h - shift).max(0),
        ),
        auto_close: up(l.auto_close),
        focus_on_jump: up(l.focus_on_jump),
        buttons: buttons.map(|r| Rect::new(r.x, r.y.max(0), r.w, r.h)),
        two_rows,
    }
}

/// 見出しの木に項目を入れる位置(項目の番号で言う)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreePlace {
    /// 親の項目(一番上の階層は None)
    pub parent: Option<usize>,
    /// 同じ親の下の、直前の兄弟(最初の子は None)。入れる位置をこれで直接渡すと、兄弟をたどらずに入れられる
    pub prev: Option<usize>,
}

/// 見出しの深さの並び(文書の順)から、項目ごとの入れる位置を求める。
/// 深さは、直前までの道より深く飛んでいたら、直前の項目の子として扱う(浅い深さへ戻れば、その深さの兄弟)
pub fn tree_places(depths: impl IntoIterator<Item = usize>) -> Vec<TreePlace> {
    // 深さごとの、いちばん最近に入れた項目の番号(親から子への道)
    let mut path: Vec<usize> = Vec::new();
    let mut places = Vec::new();
    for (i, depth) in depths.into_iter().enumerate() {
        let depth = depth.min(path.len());
        places.push(TreePlace {
            parent: depth.checked_sub(1).map(|d| path[d]),
            prev: path.get(depth).copied(),
        });
        path.truncate(depth);
        path.push(i);
    }
    places
}

/// ノード数がこの値以下の挿入・削除は同期的に一括処理する(UI 停止の懸念がない)。
/// 超える場合は時間スライスで段階的に処理する
pub const TREE_SYNC_MAX_ITEMS: usize = 2000;

/// ツリーの入れ替え(既存 `prev_items` 件の削除と新規 `new_items` 件の挿入)を同期的に一括処理してよいか。
/// **どちらも** `TREE_SYNC_MAX_ITEMS` 以下のときのみ true。
/// ウィンドウを閉じるときは `new_items` に 0 を渡して同じ判定を使う
pub fn tree_in_one_go(prev_items: usize, new_items: usize) -> bool {
    prev_items <= TREE_SYNC_MAX_ITEMS && new_items <= TREE_SYNC_MAX_ITEMS
}

/// ツリーノードの削除順。`depths` は挿入順(親が子より前)の深さ配列で、削除対象インデックスの並びを返す。
/// 子を親より先、兄弟を先頭から削除することで、対象は常に子を持たない先頭子になる
/// (ツリーコントロールは兄弟を単方向リストで保持するため、末尾から削除すると毎回先頭から走査して O(n^2) になる)。
/// 深さの飛びは `tree_places` と同様に直前ノードの子として扱う
pub fn tree_delete_order(depths: &[usize]) -> Vec<usize> {
    // 親から子への道(項目の番号)。浅い深さへ戻るとき、深い方から順に消す順に出す
    let mut path: Vec<usize> = Vec::new();
    let mut order = Vec::with_capacity(depths.len());
    for (i, &depth) in depths.iter().enumerate() {
        let depth = depth.min(path.len());
        while path.len() > depth {
            order.extend(path.pop());
        }
        path.push(i);
    }
    while let Some(i) = path.pop() {
        order.push(i);
    }
    order
}

/// 一覧の「内容」列の幅: 一覧の見える幅(縦スクロールバーを除く)から「行」列の幅を引いた残り。
/// これより広いと、横のスクロールバーが出てしまう
pub fn list_text_column_width(client_width: i32, line_column_width: i32) -> i32 {
    (client_width - line_column_width).max(0)
}

#[cfg(test)]
#[path = "../../../test/platform/unit/outline/tests.rs"]
mod tests;
