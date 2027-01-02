//! パネルが受ける入力と、返す結果。
//! winit の型は使わない。app が変換して渡す。

use reppuu_platform::FontMetrics;
use reppuu_view::Columns;

/// 呼び出し側が決めるコントロール ID
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ControlId(pub u32);

/// 名前の付いたキー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedKey {
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    Backspace,
    Delete,
    Enter,
    Tab,
    Escape,
}

/// 押したキー
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Named(NamedKey),
    /// 文字のキー(Space は `' '`)。Shift や配列による大小は問わない
    Char(char),
}

/// 修飾キー
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// パネルへの入力。座標は物理ピクセル(ウィンドウの左上が原点)。
///
/// キーの扱い: `Key` を先にパネルへ渡し、`Response::handled` が false で、そのキーが文字を入力するものなら、
/// 続けて `Text` を渡す(入力欄にフォーカスがあるときの文字は `Key` では扱わず、`Text` で入る)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Key {
        key: Key,
        mods: Mods,
    },
    /// キーで入力された文字(IME を通らないもの)
    Text(String),
    /// IME の変換中の文字列。`None` は変換の終わり(取り消し)
    Preedit(Option<reppuu_view::Preedit>),
    /// IME で確定した文字列
    Commit(String),
    /// 貼り付ける文字列(`Response::paste` に応えて、呼び出し側がクリップボードから渡す)
    Paste(String),
    /// フォーカスのある入力欄の選択を消す(`Response::cut` に応えて、クリップボードへ入れられたあとに呼び出し側が渡す)
    DeleteSelection,
    MouseDown {
        x: i32,
        y: i32,
        shift: bool,
    },
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseUp {
        x: i32,
        y: i32,
    },
}

/// 履歴付き入力欄のキー操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldHistory {
    /// ↑(履歴の一つ新しい語を欄に入れる)
    Up,
    /// ↓(履歴の一つ古い語を欄に入れる)
    Down,
    /// Alt+↓(履歴の一覧を出す)
    List,
}

/// コントロールに発生したイベント
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    /// ボタンが押された
    Button(ControlId),
    /// チェックが変わった(新しい値)
    Check(ControlId, bool),
    /// ラジオの選択が変わった(選んだ番号)
    Radio(ControlId, usize),
    /// 入力欄の文字列が書き換わった
    Text(ControlId),
    /// 履歴付き入力欄で履歴操作キー(↑ ↓ Alt+↓)が押された
    History(ControlId, FieldHistory),
}

/// `Panel::handle` の結果
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// パネルが入力を扱った(扱っていなければ false。Esc は常に false)
    pub handled: bool,
    /// 再描画が必要
    pub redraw: bool,
    pub events: Vec<PanelEvent>,
    /// クリップボードへ入れる文字列(コピー・切り取り)
    pub copy: Option<String>,
    /// `copy` をクリップボードに入れられたら、選択を消す(`Input::DeleteSelection` を渡す)
    pub cut: bool,
    /// 貼り付けの文字列が要る(クリップボードから読んで `Input::Paste` で渡す)
    pub paste: bool,
}

impl Response {
    pub(crate) fn handled() -> Self {
        Self {
            handled: true,
            ..Self::default()
        }
    }

    pub(crate) fn redraw() -> Self {
        Self {
            handled: true,
            redraw: true,
            ..Self::default()
        }
    }
}

/// パネルの UI フォント(`UiFont::Panel`)の計測関数。単位は物理ピクセル
#[derive(Clone, Copy)]
pub struct UiMeasure<'a> {
    /// 1 行の文字の幅
    pub width: &'a dyn Fn(&str) -> i32,
    /// フォントの高さ
    pub height: i32,
}

/// 寸法・桁の計算に使う、本文と同じ設定
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub columns: &'a Columns,
    /// 半角1桁の幅と行の高さ(物理ピクセル)
    pub metrics: FontMetrics,
    /// 表示スケール(1.0 = 100%)
    pub scale: f64,
    /// 色の表
    pub palette: &'a reppuu_platform::Palette,
    /// パネルの UI フォントの計測情報
    pub ui: UiMeasure<'a>,
}
