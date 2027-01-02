//! 二重起動時の引数受け渡し(既存プロセスへ後発プロセスが依頼を送信する IPC)のトレイトと、
//! OS 非依存部分(パイプ名の組み立て)。実装は platform-win などが行う。
//!
//! 先発プロセスが名前付きパイプを「最初の 1 つ」として作成して待ち受ける。作成に失敗した(同名パイプが既存)
//! 後発プロセスは、そこへデータを送信し、応答を受け取ったら終了する。パイプ名は利用者・ログオンセッション・
//! 管理者権限の有無・設定の置き場所から生成するため、いずれかが異なれば別インスタンスとして独立動作する。

use std::time::Duration;

use crate::types::Result;

/// 送信データ長の上限(バイト)。超過したデータは受信側で破棄する
pub const INSTANCE_MESSAGE_MAX: usize = 64 * 1024;

/// パイプ名の接頭辞
const NAME_PREFIX: &str = "reppuu-";
/// ハッシュ計算の別個の初期シード(同一入力から独立した 2 つの値を生成するため)
const HASH_SEEDS: [u64; 2] = [0xcbf2_9ce4_8422_2325, 0x9e37_79b9_7f4a_7c15];
/// 64 ビット FNV-1a 素数
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 接続先パイプ名(`\\.\pipe\` 配下の名前)を生成する。
/// `user` は利用者の SID バイト列、`session` はログオンセッション番号、`elevated` は管理者権限の有無、
/// `location` は設定の置き場所(小文字化した絶対パス)。これらから算出した 128 ビット値を 16 進文字列にする
/// (同一入力なら同名、1 要素でも異なれば別名)
pub fn instance_pipe_name(user: &[u8], session: u32, elevated: bool, location: &str) -> String {
    let mut hashes = HASH_SEEDS;
    // 値の区切りが紛れないよう、長さを先に混ぜる
    let parts: [&[u8]; 4] = [
        user,
        &session.to_le_bytes(),
        &[u8::from(elevated)],
        location.as_bytes(),
    ];
    for hash in &mut hashes {
        for part in parts {
            for byte in (part.len() as u64).to_le_bytes().iter().chain(part) {
                *hash ^= u64::from(*byte);
                *hash = hash.wrapping_mul(FNV_PRIME);
            }
        }
    }
    format!("{NAME_PREFIX}{:016x}{:016x}", hashes[0], hashes[1])
}

/// 待ち受けリスナー(先発プロセスのみが保持する)
pub trait InstanceListener: Send {
    /// 専用スレッドを 1 本起動して待ち受ける。データを受信したら先に応答を返してから `on_message` を呼ぶ
    /// (応答はファイルオープン完了を待たない)。上限(`INSTANCE_MESSAGE_MAX`)超過分は読まずに破棄する。
    /// `on_message` は待ち受けスレッドから呼ばれるため軽量に保ち、イベント通知の送信に留めること
    fn listen(self: Box<Self>, on_message: Box<dyn Fn(Vec<u8>) + Send>) -> Result<()>;
}

/// 先発権を取得できたか
pub enum Claim {
    /// 先発プロセスになった(パイプ作成に成功)。待ち受けリスナーを保持する
    First(Box<dyn InstanceListener>),
    /// 同名パイプが既存(先発プロセスが起動済み)
    Taken,
}

/// 二重起動時の引数受け渡しチャネル
pub trait InstanceChannel {
    /// 接続先パイプ名を返す。`location` は設定の置き場所(小文字化した絶対パス)。
    /// 利用者・セッション・管理者権限は OS に問い合わせる(失敗時はエラー)
    fn pipe_name(&self, location: &str) -> Result<String>;

    /// 先発権の取得を試みる。名前を「最初の 1 つ」として作成する(同時試行のうち 1 つだけが成功する)。
    /// リモートマシンからは接続不可。既存以外の理由で作成失敗した場合はエラー
    fn claim(&self, name: &str) -> Result<Claim>;

    /// 先発プロセスへ `payload` を送信し、応答を待つ(`timeout` が上限)。送信前に接続先が同一利用者のプロセスか確認し
    /// (異なれば送信せずエラー)、前面化権限を付与する。送信失敗時は理由付きエラー
    fn send(&self, name: &str, payload: &[u8], timeout: Duration) -> Result<()>;
}

#[cfg(test)]
#[path = "../../../test/platform/unit/instance/tests.rs"]
mod tests;
