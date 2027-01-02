//! ファイル操作のうちウィンドウ側が行うもの: ファイルのプロパティ、既定のアプリで開く、ターミナルで開く、再描画。
//! UI 非依存のロジック(値の組み立て・起動指定・失敗メッセージ)は `fileprops.rs`・`launch.rs` にある。
//! ダイアログや外部プログラムの起動はイベント処理中に行わず、`Notice` 経由で実行する。

use std::path::Path;

use reppuu_config::{Id, language, tr};
use reppuu_core::EolMode;
use reppuu_platform::{TextDialogResult, TextDialogSpec};
use reppuu_view::strings;

use crate::app::Win;
use crate::edit::Notice;
use crate::fileprops::{FileProps, file_properties_text};
use crate::launch::{
    LaunchTarget, TerminalKind, launch_failure_text, terminal_block_text, terminal_spec,
};
use crate::manual::{self, HelpDialog};

impl Win {
    /// ファイルのプロパティの材料(今の文書の、すでに持っている印と数だけ。ディスクには問い直さず、本文も走査しない)
    fn file_props(&self) -> FileProps {
        let doc = &self.editor.doc;
        FileProps {
            path: doc.path.clone(),
            disk: doc.disk,
            modified_local: doc
                .disk
                .and_then(|d| d.modified)
                .map(|t| self.file_store.local_time(t)),
            code: doc.code,
            bom: doc.bom,
            unicode_eol: doc.buffer.eol_mode() == EolMode::Unicode,
            input_eol: doc.input_eol,
            eol_counts: doc.eol_counts(),
            lines: doc.buffer.len_lines(),
            text_bytes: doc.buffer.len_bytes(),
            type_name: self.type_display_name(),
            type_temp: self.doc_type.temp,
            modified: doc.modified || doc.charset_changed,
            view_mode: self.view_mode,
            forbidden: self.overwrite_forbidden(),
            loading: doc.is_loading(),
        }
    }

    /// ファイルのプロパティのダイアログ。「コピー」を押したら、本文の全体をクリップボードへ写す
    /// (ダイアログはクリップボードに触らない)。読み込み中でも出せる
    pub(crate) fn file_properties_dialog(&mut self) {
        let body = file_properties_text(&self.file_props(), language());
        let spec = TextDialogSpec {
            title: tr(Id::FilePropsTitle).to_string(),
            body,
            copy_text: tr(Id::FilePropsCopy).to_string(),
            close_text: tr(Id::FilePropsClose).to_string(),
        };
        let answer = manual::with_dialog(HelpDialog::FileProperties, || {
            self.text_dialog.show_text(self.owner(), &spec)
        });
        match answer {
            Ok(TextDialogResult::Copy) => {
                if let Err(e) = self.clipboard.set_text(self.owner(), &spec.body) {
                    self.notices
                        .push(Notice::Error(strings::copy_failed(&e.to_string())));
                }
            }
            Ok(TextDialogResult::Close) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 今のファイルを、OS の関連付けで開く。保存はしない(最後に保存した内容が開かれる)。
    /// パスが無いときは何もしない。開けなかったらステータスバーに通知する
    pub(crate) fn browse_file(&mut self) {
        let Some(path) = self.doc_path().map(Path::to_path_buf) else {
            return;
        };
        if let Err(failure) = self.file_store.open_with_default(&path) {
            let text = launch_failure_text(language(), &failure, LaunchTarget::DefaultApp);
            self.show_status_notice(text);
        }
    }

    /// URL を OS に渡して開く。開けなかったらステータスバーに通知する
    pub(crate) fn open_url(&mut self, url: &str) {
        if let Err(failure) = self.file_store.open_url(url) {
            let text = launch_failure_text(language(), &failure, LaunchTarget::Url);
            self.show_status_notice(text);
        }
    }

    /// 今のファイルのあるフォルダーでターミナルを開く。パスが無いときは何もしない。
    /// 起動しなかった・できなかったときはステータスバーに通知する
    pub(crate) fn open_terminal(&mut self, kind: TerminalKind, admin: bool) {
        let Some(folder) = self
            .doc_path()
            .and_then(|p| std::path::absolute(p).ok())
            .and_then(|p| p.parent().map(Path::to_path_buf))
        else {
            return;
        };
        let text = match terminal_spec(kind, admin, &folder) {
            Ok(spec) => match self.file_store.launch(&spec) {
                Ok(()) => return,
                Err(failure) => {
                    launch_failure_text(language(), &failure, LaunchTarget::Terminal(kind))
                }
            },
            Err(block) => terminal_block_text(language(), block),
        };
        self.show_status_notice(text);
    }

    /// 再描画: 再構築可能な描画キャッシュ(ミニマップ行キャッシュ・背景画像合成・レンダラキャッシュ)を破棄して
    /// ウィンドウ全体を再描画する。本文・選択・スクロール位置・折り返し結果は変更しない
    pub(crate) fn redraw_all(&mut self) {
        self.minimap_invalidate();
        // 背景画像ビットマップは、再決定(`sync_background`)がキー一致で早期リターンしないようキーごと破棄する
        self.bg_bitmap = None;
        self.bg_key = None;
        self.bg_dirty = true;
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer.discard_caches();
        }
        self.paint_all();
    }
}
