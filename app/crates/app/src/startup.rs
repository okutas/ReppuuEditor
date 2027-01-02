//! 起動オプション(タイプ・ウィンドウサイズ/位置・グループ・スクロール位置)および多重起動時の引き渡しデータ。
//! UI 非依存の型定義のみを置く。

use crate::grepargs::GrepLaunch;
use crate::save::OpenRequest;

/// 初回生成ウィンドウの外枠サイズ・位置(ピクセル、スクリーン座標。未指定は None)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowGeometry {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

impl WindowGeometry {
    /// すべて未指定か
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// 起動時に渡すファイル以外の指定
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Startup {
    /// 開き先グループ番号(`-GROUP`。1 始まり、0 は現在のグループ)
    pub group: Option<usize>,
    /// ウィンドウサイズと位置
    pub geometry: WindowGeometry,
    /// 一時適用するタイプ拡張子(`-TYPE`)
    pub type_ext: Option<String>,
}

impl Startup {
    /// すべて未指定か
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// オープン後に適用する画面左端の表示桁と上端の論理行。いずれも 0 始まり(`-VX`・`-VY` は 1 始まり)。
/// 未指定側は現状維持
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollOrigin {
    pub top_line: Option<usize>,
    pub left_col: Option<u32>,
}

impl ScrollOrigin {
    /// `-VX`(桁)・`-VY`(行)の値(いずれも 1 始まり)から生成する。両方未指定なら None
    pub fn from_positions(col: Option<usize>, line: Option<usize>) -> Option<Self> {
        if col.is_none() && line.is_none() {
            return None;
        }
        Some(Self {
            top_line: line.map(|n| n.saturating_sub(1)),
            left_col: col.map(|n| u32::try_from(n.saturating_sub(1)).unwrap_or(u32::MAX)),
        })
    }
}

/// 多重起動時に既存プロセスへ渡す要求データ(受信側で初回起動と同様に適用する)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Delivery {
    pub startup: Startup,
    /// 開くファイル(指定順)
    pub requests: Vec<OpenRequest>,
    /// Grep 実行要求(`-GREPMODE`)
    pub grep: Option<GrepLaunch>,
    /// Grep パネル表示要求(`-GREPDLG`。パネル初期値)
    pub panel: Option<GrepLaunch>,
    /// アウトプットウィンドウ前面化要求(`-DEBUGMODE`。コマンド「アウトプット」相当。ファイルは開かない)
    pub output: bool,
}
