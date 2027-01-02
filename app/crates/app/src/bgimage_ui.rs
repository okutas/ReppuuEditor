//! 背景画像(app 側): 現在のタイプで指定された画像を、設定・テーマに合わせて読み込み、背景色と合成したビットマップとして保持する。
//! 同一ファイル(パスと更新日時)・不透明度・背景色のビットマップはウィンドウ間で共有する
//! (参照するウィンドウがなくなったら破棄する)。未指定のタイプでは画像コンポーネントの初期化も読み込みも行わない。
//!
//! 読み込みはタイプ設定やテーマが変化したあとの初回描画時に行う(UI スレッドで 1 回)。
//! 配置・スクロールとの関係は `reppuu_view`、実際の描画は描画層が担当する。

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use reppuu_platform::{BgBitmap, Color, blend_image};
use reppuu_view::{Background, can_reuse_scroll};

use crate::app::Win;
use crate::complete_ui::config_relative_path;

/// 合成済みビットマップのキャッシュキー: ファイル(パスと更新日時)・不透明度・背景色
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BgKey {
    path: PathBuf,
    modified: Option<SystemTime>,
    opacity: u32,
    back: Color,
}

thread_local! {
    /// ウィンドウ間で共有するビットマップ(参照ウィンドウがなくなると Weak が失効して破棄される)
    static SHARED: RefCell<Vec<(BgKey, Weak<BgBitmap>)>> = const { RefCell::new(Vec::new()) };
}

/// 共有ビットマップから `key` に一致する有効なものを取得する。失効した Weak エントリは除去する
fn shared_get(key: &BgKey) -> Option<Arc<BgBitmap>> {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|(_, w)| w.strong_count() > 0);
        s.iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, w)| w.upgrade())
    })
}

/// 生成したビットマップを共有キャッシュへ登録する
fn shared_put(key: BgKey, bitmap: &Arc<BgBitmap>) {
    SHARED.with(|s| s.borrow_mut().push((key, Arc::downgrade(bitmap))));
}

impl Win {
    /// 設定・テーマ・タイプが変化していれば、背景画像のビットマップを再決定する(描画前・スクロール前に呼ぶ)
    pub(crate) fn ensure_background(&mut self) {
        if self.bg_dirty {
            self.sync_background();
        }
    }

    /// 現在のタイプが指定した背景画像のビットマップを、設定・テーマに合わせて再決定する(未指定なら破棄)。
    /// ビットマップが切り替わった(表示開始・解除・画像変更)場合は、ペイン全体の再描画フラグ(`bg_repaint`)を立てる。
    /// 再描画は次回描画時に `paint_now` が追加する。OS 側のコピーはビットマップ破棄時にあわせて解放される
    pub(crate) fn sync_background(&mut self) {
        self.bg_dirty = false;
        let view = self.tview();
        let setting = view.background_image.clone();
        let opacity = view.background_opacity;
        let key = if setting.is_empty() {
            None
        } else {
            config_relative_path(self.bg_dir.as_deref(), &setting).map(|path| BgKey {
                modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                path,
                opacity,
                back: self.palette.text.bg,
            })
        };
        if key == self.bg_key {
            return;
        }
        let before = self.bg_bitmap.as_ref().map(|b| b.id());
        self.bg_bitmap = key.as_ref().and_then(Self::bitmap_for);
        self.bg_key = key;
        if self.bg_bitmap.as_ref().map(|b| b.id()) != before {
            self.bg_repaint = true;
        }
    }

    /// `key` に対応するビットマップ: 共有キャッシュにあればそれを返し、なければファイルを読み込んで合成する(失敗時は None)
    fn bitmap_for(key: &BgKey) -> Option<Arc<BgBitmap>> {
        if let Some(bitmap) = shared_get(key) {
            return Some(bitmap);
        }
        match reppuu_platform_win::load_image(&key.path) {
            Ok(image) => {
                let bitmap = Arc::new(blend_image(&image, key.opacity, key.back));
                shared_put(key.clone(), &bitmap);
                Some(bitmap)
            }
            Err(_) => None,
        }
    }

    /// 描画用の背景画像情報(現在のタイプの配置設定と保持中のビットマップ)。非表示なら None。
    /// オフセットは現在の表示スケールを掛けた物理ピクセルに変換する
    pub(crate) fn background_view(&self) -> Option<Background> {
        let bitmap = self.bg_bitmap.clone()?;
        let scale = self.gfx.as_ref()?.scale;
        let view = self.tview();
        let px = |dip: i32| (f64::from(dip) * scale).round() as i32;
        Some(Background {
            bitmap,
            position: view.background_position,
            offset: (px(view.background_offset.0), px(view.background_offset.1)),
            repeat: view.background_repeat,
            scroll: view.background_scroll,
        })
    }

    /// 背景画像があるとき、(横, 縦) の「スクロールに連動して動かす」設定。なければ None
    pub(crate) fn background_scroll(&self) -> Option<(bool, bool)> {
        self.bg_bitmap
            .is_some()
            .then(|| self.tview().background_scroll)
    }

    /// 本文領域を縦(`vertical`)・横(`horizontal`)にスクロールしたとき、既存の画面内容をずらして再利用してよいか。
    /// 背景画像が固定の向きにスクロールする場合は再利用せず、本文領域を再描画する
    pub(crate) fn reuse_scroll_ok(&self, vertical: bool, horizontal: bool) -> bool {
        can_reuse_scroll(self.background_scroll(), vertical, horizontal)
    }

    /// 背景画像を保持しているか(行番号桁数の増加時に、画面内容のスクロール再利用を抑止する判断などに使用)
    pub(crate) fn has_background(&self) -> bool {
        self.bg_bitmap.is_some()
    }
}
