//! タスクトレイ(通知領域アイコンとグローバルホットキー)のインターフェース(`TrayHost`)と、
//! ホットキー文字列(`Ctrl+Alt+Z` 形式)のパース・フォーマット。OS 非依存。実装は platform-win などが行う。

use std::fmt;
use std::path::Path;

use crate::services::PopupItem;
use crate::types::Result;

/// 呼び出しのキーの既定の文字列
pub const HOTKEY_DEFAULT: &str = "Ctrl+Alt+Z";

/// 文字列の中の、修飾キーの名前(大文字小文字は区別しない)
const NAME_CTRL: &str = "Ctrl";
const NAME_ALT: &str = "Alt";
const NAME_SHIFT: &str = "Shift";
/// 修飾キーとキーの区切り
const SEPARATOR: char = '+';
/// ファンクションキーの名前の頭と、番号の範囲
const FUNCTION_PREFIX: char = 'F';
const FUNCTION_MIN: u8 = 1;
const FUNCTION_MAX: u8 = 24;

/// 呼び出しのキーの、修飾キーを除いたキー
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotKeyKey {
    /// 英字 `A`〜`Z`(大文字)か数字 `0`〜`9`
    Char(char),
    /// ファンクションキー(`F1`〜`F24` の番号)
    Function(u8),
}

impl HotKeyKey {
    /// 使えるキーか(英字は大文字、数字、ファンクションキーの番号が範囲の中)
    fn is_valid(self) -> bool {
        match self {
            HotKeyKey::Char(c) => c.is_ascii_uppercase() || c.is_ascii_digit(),
            HotKeyKey::Function(n) => (FUNCTION_MIN..=FUNCTION_MAX).contains(&n),
        }
    }

    /// キーの名前から読む(英字は大文字小文字を区別しない。`F` に続く 1〜24 の数字)。読めなければ None
    fn parse(name: &str) -> Option<Self> {
        let mut chars = name.chars();
        let first = chars.next()?;
        if chars.as_str().is_empty() {
            return first
                .is_ascii_alphanumeric()
                .then(|| HotKeyKey::Char(first.to_ascii_uppercase()));
        }
        let digits = name.strip_prefix([FUNCTION_PREFIX, FUNCTION_PREFIX.to_ascii_lowercase()])?;
        // 数字だけ。先頭の 0・符号・空白は読まない
        if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u8 = digits.parse().ok()?;
        let key = HotKeyKey::Function(n);
        key.is_valid().then_some(key)
    }
}

impl fmt::Display for HotKeyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HotKeyKey::Char(c) => write!(f, "{c}"),
            HotKeyKey::Function(n) => write!(f, "{FUNCTION_PREFIX}{n}"),
        }
    }
}

/// OS 全体で受ける、メニューの呼び出しのキー。`Ctrl` か `Alt` を含む(ふつうのキーを OS 全体で取らないため)。
/// Win キーは使わない
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HotKey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: HotKeyKey,
}

impl HotKey {
    /// 組を作る。キーが使えない・`Ctrl` も `Alt` も無いときは None
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: HotKeyKey) -> Option<Self> {
        (key.is_valid() && (ctrl || alt)).then_some(Self {
            ctrl,
            alt,
            shift,
            key,
        })
    }

    /// 文字列から読む。大文字小文字を区別せず、`+` の前後の空白は無視する。修飾キー(`Ctrl`・`Alt`・`Shift`)は順不同で、
    /// 同じものは 2 回書けない。キーは最後に 1 つ。`Ctrl` も `Alt` も無い組・読めない文字列は None
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(SEPARATOR).map(str::trim).collect();
        let (key, modifiers) = parts.split_last()?;
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        for name in modifiers {
            let flag = if name.eq_ignore_ascii_case(NAME_CTRL) {
                &mut ctrl
            } else if name.eq_ignore_ascii_case(NAME_ALT) {
                &mut alt
            } else if name.eq_ignore_ascii_case(NAME_SHIFT) {
                &mut shift
            } else {
                return None;
            };
            if std::mem::replace(flag, true) {
                return None;
            }
        }
        Self::new(ctrl, alt, shift, HotKeyKey::parse(key)?)
    }
}

impl fmt::Display for HotKey {
    /// いつも `Ctrl+Alt+Shift+<キー>` の順(無い修飾キーは飛ばす)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, NAME_CTRL),
            (self.alt, NAME_ALT),
            (self.shift, NAME_SHIFT),
        ] {
            if on {
                write!(f, "{name}{SEPARATOR}")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

/// タスクトレイからのイベント通知(UI スレッドのウィンドウプロシージャから呼ばれる。軽量に保ちイベント通知の送信に留めること)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// メニュー表示要求(右クリック・キーボード・左クリック・ホットキー)
    ShowMenu,
    /// 新規作成(アイコンのダブルクリック)
    New,
}

/// タスクトレイのインターフェース(プロセスに 1 つ。UI スレッドで作成・使用する)。
/// 生成時に通知を受け取る非表示ウィンドウを作成し、ドロップ時にアイコン削除・ホットキー解除・ウィンドウ破棄を行う
pub trait TrayHost {
    /// 通知領域のアイコンを指定ファイル `path` のものに変更する(表示中なら再表示する)。
    /// `None` および読み込み失敗時は EXE のアプリアイコンを使用する
    fn set_icon_file(&self, path: Option<&Path>);

    /// 通知領域にアイコンを 1 つ表示する(表示中ならツールチップを更新)。`set_icon_file` 未指定時は EXE のアイコン。
    /// エクスプローラー再起動(`TaskbarCreated`)時は自動で再登録する。失敗時は理由付きエラー
    fn show_icon(&self, tooltip: &str) -> Result<()>;

    /// アイコンを非表示にする(未表示なら何もしない)。再登録も行わない
    fn hide_icon(&self);

    /// グローバルホットキーを登録する(既存登録は解除)。`None` は未登録。
    /// 失敗時は理由付きエラー(未登録状態になる)。一時停止中は登録を保留して記憶する
    fn set_hotkey(&self, key: Option<HotKey>) -> Result<()>;

    /// ダイアログ・メッセージボックス表示中は一時停止(`true`)にする。停止中はクリック・ダブルクリック・
    /// ホットキー通知を破棄し、ホットキー登録を一時解除する。再開(`false`)時に再登録し、失敗時は理由付きエラー
    fn set_suspended(&self, suspended: bool) -> Result<()>;

    /// マウス位置にメニューを表示し、選択項目番号を返す(番号体系は `PopupMenu::show` と同じ。未選択は None)。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと。表示中のトレイ通知は破棄する
    fn popup(&self, items: &[PopupItem]) -> Result<Option<usize>>;
}

#[cfg(test)]
#[path = "../../../test/platform/unit/tray/tests.rs"]
mod tests;
