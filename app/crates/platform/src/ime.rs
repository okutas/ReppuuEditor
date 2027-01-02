//! 起動時 IME 状態の決定ロジック(OS 非依存の純粋関数)と、メタ文字列展開用の環境情報インターフェース。

/// 起動時の IME の ON/OFF
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImeSwitch {
    /// 設定しない(OS のまま)
    #[default]
    AsIs,
    On,
    Off,
}

/// 起動時の IME の入力モード
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImeMode {
    /// 標準設定(入力モードは設定しない)
    #[default]
    Default,
    /// 全角
    Full,
    /// 全角ひらがな
    FullHira,
    /// 全角カタカナ
    FullKata,
    /// 無変換(半角英数)
    NoConv,
}

/// 変換モードのビット(OS の `IME_CMODE_*` と同じ値)
pub const IME_CMODE_ALPHANUMERIC: u32 = 0x0;
pub const IME_CMODE_NATIVE: u32 = 0x1;
pub const IME_CMODE_KATAKANA: u32 = 0x2;
pub const IME_CMODE_FULLSHAPE: u32 = 0x8;

/// IME に当てる内容
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImePlan {
    /// ON/OFF を替えるときの値
    pub open: Option<bool>,
    /// 変換モードを替えるときの値(`IME_CMODE_*` の和)
    pub conversion: Option<u32>,
}

/// 設定から、IME に当てる内容を決める。そのまま(`AsIs`)のときは何も当てない(入力モードも)。
/// OFF のときは入力モードを当てない。ON のときだけ入力モードを当てる
pub fn ime_plan(switch: ImeSwitch, mode: ImeMode) -> ImePlan {
    match switch {
        ImeSwitch::AsIs => ImePlan::default(),
        ImeSwitch::Off => ImePlan {
            open: Some(false),
            conversion: None,
        },
        ImeSwitch::On => ImePlan {
            open: Some(true),
            conversion: match mode {
                ImeMode::Default => None,
                ImeMode::Full => Some(IME_CMODE_FULLSHAPE),
                ImeMode::FullHira => Some(IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE),
                ImeMode::FullKata => {
                    Some(IME_CMODE_NATIVE | IME_CMODE_KATAKANA | IME_CMODE_FULLSHAPE)
                }
                ImeMode::NoConv => Some(IME_CMODE_ALPHANUMERIC),
            },
        },
    }
}

/// メタ文字列(`%名前%`)の値を解決するインターフェース(既知フォルダー・環境変数・実行ファイルパスなど)
pub trait MetaEnv {
    /// 烈風の実行ファイルのあるフォルダー
    fn app_dir(&self) -> Option<String>;
    /// 設定ファイルのあるフォルダー
    fn data_dir(&self) -> Option<String>;
    /// シェルの特別なフォルダー(名前は `Desktop`・`Personal` など。大文字小文字は呼び出し側が区別しない形で渡す)
    fn shell_folder(&self, name: &str) -> Option<String>;
    /// 環境変数
    fn env_var(&self, name: &str) -> Option<String>;
}

#[cfg(test)]
#[path = "../../../test/platform/unit/ime/tests.rs"]
mod tests;
