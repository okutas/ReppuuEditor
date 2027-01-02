//! ドラッグ&ドロップ(OS の仕組み)の型とトレイト。ウィンドウ側で受け取るデータ(文字列・ファイル・URL)と、
//! 烈風から文字列をドラッグアウトする機能。OS に依存するコードは持たない。実装は platform-win が行う。

use std::path::PathBuf;

use crate::types::{NativeWindow, Result};

/// ドロップされたデータ
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropPayload {
    /// 文字列(URL を含む)。`boxed` は矩形選択データのマーカー有無
    Text { text: String, boxed: bool },
    /// ファイル・フォルダーのパス(ドロップされた順)
    Files(Vec<PathBuf>),
}

/// ドラッグ中に押されている修飾キーとマウスボタン
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DropKeys {
    pub ctrl: bool,
    pub shift: bool,
    /// 右ボタンでドラッグ中か
    pub right: bool,
}

/// ウィンドウに届いたドラッグ&ドロップイベントの通知。位置はウィンドウ内側の座標(物理ピクセル)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropEvent {
    /// ウィンドウ上をドラッグ中(ドロップ可能なもののみ通知)
    Over { x: i32, y: i32, keys: DropKeys },
    /// ウィンドウ外へ出た・キャンセルされた
    Leave,
    /// ドロップされた
    Drop {
        x: i32,
        y: i32,
        keys: DropKeys,
        payload: DropPayload,
    },
}

/// 烈風から文字列をドラッグアウトした結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragResult {
    /// どこにもドロップしなかった・キャンセルされた
    Cancelled,
    /// ドロップ先がコピーした
    Copied,
    /// ドロップ先が移動した(元の文字列を削除すること)
    Moved,
    /// ドラッグ開始後、同じウィンドウ上にドロップした(ウィンドウ内側座標とコピーか否か)。app はウィンドウ内ドラッグと同様に扱う
    DroppedOnSelf { x: i32, y: i32, copy: bool },
}

/// ウィンドウのドラッグ&ドロップ
pub trait DragDrop {
    /// ウィンドウに独自のドロップターゲットを登録する。`on_event` は UI スレッドから呼ばれるため軽量に保ち、イベント通知の送信に留めること
    fn attach(&self, window: NativeWindow, on_event: Box<dyn Fn(DropEvent)>) -> Result<()>;

    /// 文字列のドロップを受け入れるか(ビューモード・上書き禁止・読み込み中は false)。ファイルは常に受け入れる
    fn set_accepting_text(&self, accepting: bool);

    /// 文字列を他のウィンドウ・アプリへドラッグする。`boxed` なら矩形選択マーカーを付与する。`allow_move` なら
    /// ドロップ先での移動を許可する。ドロップまたはキャンセルされるまで戻らない(モーダル)ため、イベントハンドラー内からは呼ばないこと。
    /// 戻るまでの間、このウィンドウへのドロップは受け付けない
    fn drag_text(&self, text: &str, boxed: bool, allow_move: bool) -> DragResult;
}
