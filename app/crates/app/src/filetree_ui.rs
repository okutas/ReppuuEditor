//! ファイルツリーと `Win` の連携: アウトラインウィンドウ内への表示、バックグラウンドでのフォルダー列挙、
//! ファイルオープン、設定ダイアログによる設定(共通/タイプ別)または設定ファイルへの保存。
//! UI 非依存のロジック(読み込み元優先順位・パス解決・並び順・上限・再構築判定)は `filetree.rs` を参照。
//! ウィンドウ本体と設定ダイアログは `platform` のトレイト(`OutlineWindow` 等)と `platform-win` が担う。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use reppuu_config::{
    Id, Key, TypeChange, Value, edit_file_tree_file, plain_label, read_text, tr, trf, write_atomic,
};
use reppuu_core::OpenMode;
use reppuu_platform::{
    ExchangeButtons, FILE_TREE_FILE_MAX, FILE_TREE_SETTINGS_MAX, FileFilter, FileTreeDialogLabels,
    FileTreeDialogSpec, FileTreeDialogValues, FileTreeHandlers, FileTreeImport, FileTreeItem,
    FileTreeNodeKind, OutlineContent, items_to_lines,
};

use crate::app::{UserEvent, Win};
use crate::colors::ColorChanges;
use crate::edit::Notice;
use crate::filetree::{
    BuildKey, FolderReader, FolderSpec, FtSource, Listing, LoadedItems, NodeTable, PATH_MENU,
    SettingsInput, StdFolderReader, build_roots, choose_items, default_file_path, imported_items,
    iniroot_of, items_of_file, list_folder, needs_rebuild, nodes_of_listing, resolve_path,
};
use crate::importexport::{
    ImportExport, TOML_PATTERN, no_section_message, read_import_text, skipped_message,
    toml_file_texts, write_export,
};
use crate::manual::{self, HelpDialog};
use crate::outline_window_ui::OutlineView;
use crate::save::{OpenRequest, OpenTarget};

/// 設定元行における、設定元テキストと注記(上限超過で破棄など)の区切り
const SOURCE_NOTE_GAP: &str = "  ";
/// 「開く」ダイアログのフィルタ(すべてのファイル)
const ALL_PATTERN: &str = "*.*";
/// エクスポート時の既定ファイル名
const FILE_TREE_EXPORT_FILE_NAME: &str = "reppuu-filetree.toml";
/// インポート対象ファイルで期待する設定キー名(エラー通知に使用)
const FILE_TREE_SECTION: &str = "items";

/// バックグラウンドで列挙したフォルダー内容(UI スレッドでウィンドウへ反映する)
pub(crate) struct FileTreeLoaded {
    /// 読み取り開始時のツリー世代(再構築後に届いた古い結果を破棄するため)
    generation: u64,
    /// ツリーノード ID
    id: usize,
    dir: PathBuf,
    spec: Arc<FolderSpec>,
    result: io::Result<Listing>,
}

/// ファイルツリーの状態
pub(crate) struct FileTreeState {
    /// ツリーノードのテーブル(ID → パス・指定)
    table: NodeTable,
    /// 現在のツリー構築条件(同一なら再構築しない。ウィンドウクローズ時は None)
    key: Option<BuildKey>,
    /// 再構築回数(世代)
    generation: u64,
    /// バックグラウンド列挙結果のチャネル
    tx: Sender<FileTreeLoaded>,
    rx: Receiver<FileTreeLoaded>,
    /// フォルダー読み取りインターフェース
    reader: Arc<dyn FolderReader>,
}

impl Default for FileTreeState {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            table: NodeTable::default(),
            key: None,
            generation: 0,
            tx,
            rx,
            reader: Arc::new(StdFolderReader),
        }
    }
}

impl FileTreeState {
    /// 構築済みツリーを破棄する(ウィンドウクローズ時。次回オープン時に再構築し、未到着の列挙結果も破棄する)
    pub(crate) fn forget_built(&mut self) {
        self.key = None;
        self.generation += 1;
        self.table.clear();
    }
}

/// 設定ファイルの中身を読む(無い・読めないときは None)
fn read_file_text(path: &Path) -> Option<String> {
    read_text(path).ok().flatten()
}

impl Win {
    /// ファイルツリーをウィンドウに表示中か
    pub(crate) fn file_tree_shown(&self) -> bool {
        self.outline_view == OutlineView::FileTree && self.outline_win.is_open()
    }

    /// 設定フォルダー
    fn file_tree_config_dir(&self) -> Option<PathBuf> {
        self.config_loc.as_ref().map(|l| l.dir().to_path_buf())
    }

    /// 項目読み込み時の設定: ドッキング継承がタイプ別ならタイプ設定、共通継承なら共通設定を使用
    fn file_tree_input(&self) -> SettingsInput {
        let type_level = self.dock_settings().is_type_level(&self.doc_type.id);
        if type_level {
            let def = self.prefs.types.get(self.type_index());
            SettingsInput {
                load_folder_files: def.is_some_and(|d| d.file_tree_load_folder_files),
                default_file: def
                    .map(|d| d.file_tree_default_file.clone())
                    .unwrap_or_default(),
                items: def.map(|d| d.file_tree_items.clone()).unwrap_or_default(),
                type_level: true,
            }
        } else {
            let s = &self.settings_values;
            SettingsInput {
                load_folder_files: s.bool(Key::FileTreeLoadFolderFiles),
                default_file: s.text(Key::FileTreeDefaultFile).to_string(),
                items: s.list(Key::FileTreeItems).to_vec(),
                type_level: false,
            }
        }
    }

    /// 現在の条件で読み込んだ項目と、ツリー構築条件
    fn file_tree_load(&self) -> (LoadedItems, BuildKey) {
        let input = self.file_tree_input();
        let dot = self.exec_default_work_dir();
        let config_dir = self.file_tree_config_dir();
        let loaded = choose_items(
            &input,
            dot.as_deref(),
            config_dir.as_deref(),
            &read_file_text,
        );
        let key = BuildKey {
            source: loaded.source.clone(),
            items: loaded.items.clone(),
            dot,
        };
        (loaded, key)
    }

    /// ツリーを再構築してウィンドウへ反映する(展開中の枝は閉じる)
    fn file_tree_rebuild(&mut self, loaded: &LoadedItems, key: BuildKey) {
        self.file_tree.generation += 1;
        self.file_tree.table.clear();
        let config_dir = self.file_tree_config_dir();
        let env = reppuu_platform_win::create_meta_env(
            config_dir
                .as_ref()
                .map(|d| d.to_string_lossy().into_owned()),
        );
        let iniroot = iniroot_of(&loaded.source, config_dir.as_deref());
        let dot = key.dot.clone();
        let resolve = |path: &str| resolve_path(path, dot.as_deref(), iniroot, env.as_ref());
        let roots = build_roots(&loaded.items, &mut self.file_tree.table, &resolve);
        let mut source = loaded.source.caption();
        if loaded.dropped {
            source.push_str(SOURCE_NOTE_GAP);
            source.push_str(&trf(
                Id::FileTreeDropped,
                &[&FILE_TREE_FILE_MAX.to_string()],
            ));
        }
        self.file_tree.key = Some(key);
        self.outline_win
            .set_content(OutlineContent::FileTree { source, roots });
    }

    /// ファイルツリー表示中に、項目または `.` の参照先フォルダーが変わっていればツリーを再構築する
    /// (変化が無ければ展開状態を維持する)。`force` が true なら無条件に再構築。非表示時は何もしない
    pub(crate) fn file_tree_sync(&mut self, force: bool) {
        if !self.file_tree_shown() {
            return;
        }
        let (loaded, key) = self.file_tree_load();
        if force || needs_rebuild(self.file_tree.key.as_ref(), &key) {
            self.file_tree_rebuild(&loaded, key);
        }
    }

    /// 「ファイルツリー」コマンド・タブ切り替え・タイトルバーの「更新」: ウィンドウが閉じていれば開き、
    /// ファイルツリーへ切り替えて前面化する。すでに表示中なら再構築(更新)する。
    /// 別ビューからの切り替えで構築条件が一致していれば、既存のツリー(展開状態)を維持して表示する
    pub(crate) fn show_file_tree(&mut self) {
        self.dock_note_open();
        if !self.ensure_outline_window() {
            return;
        }
        let refresh = self.outline_view == OutlineView::FileTree;
        self.set_outline_view(OutlineView::FileTree);
        self.bookmark_rows = None;
        let (loaded, key) = self.file_tree_load();
        let keep = !refresh
            && !needs_rebuild(self.file_tree.key.as_ref(), &key)
            && self.outline_win.show_file_tree();
        if !keep {
            self.file_tree_rebuild(&loaded, key);
        }
        self.outline_win.bring_to_front();
    }

    /// ウィンドウからの通知: フォルダーノードが初回展開された。バックグラウンドスレッドで列挙する(完了まで「読み込み中...」を表示)
    pub(crate) fn file_tree_expand(&mut self, id: usize) {
        let Some(node) = self.file_tree.table.get(id).cloned() else {
            return;
        };
        let (Some(dir), Some(spec)) = (node.path, node.spec) else {
            return;
        };
        let (tx, reader) = (self.file_tree.tx.clone(), self.file_tree.reader.clone());
        let generation = self.file_tree.generation;
        let (proxy, key) = (self.proxy.clone(), self.key);
        let spawned = std::thread::Builder::new()
            .name("filetree".to_string())
            .spawn(move || {
                let result = list_folder(&*reader, &dir, &spec);
                let _ = tx.send(FileTreeLoaded {
                    generation,
                    id,
                    dir,
                    spec,
                    result,
                });
                let _ = proxy.send_event(UserEvent::FileTree(key));
            });
        if spawned.is_err() {
            // スレッドを作れなかったときは、中は空のまま「読み込み中...」を消す
            self.outline_win.set_file_tree_children(id, Vec::new());
        }
    }

    /// バックグラウンド列挙結果を反映する: 現在のツリー世代と一致する分のみウィンドウへ渡す(失敗時は空にする)
    pub(crate) fn pump_file_tree(&mut self) {
        while let Ok(done) = self.file_tree.rx.try_recv() {
            if done.generation != self.file_tree.generation {
                continue;
            }
            let children = match &done.result {
                Ok(listing) => {
                    nodes_of_listing(listing, &done.dir, &done.spec, &mut self.file_tree.table)
                }
                Err(_) => Vec::new(),
            };
            self.outline_win.set_file_tree_children(done.id, children);
        }
    }

    /// 項目 `id` のファイルを開く(開く(O) と同じ道。開いていればそのウィンドウが前に出る)。開く依頼を出したら true
    pub(crate) fn file_tree_open(&mut self, id: usize) -> bool {
        let Some(node) = self.file_tree.table.get(id) else {
            return false;
        };
        if node.kind != FileTreeNodeKind::File {
            return false;
        }
        let Some(path) = node.path.clone() else {
            return false;
        };
        if !path.is_file() {
            self.notices
                .push(Notice::Error(reppuu_view::strings::recent_file_missing(
                    &path.display().to_string(),
                )));
            return false;
        }
        self.notices
            .push(Notice::Open(OpenTarget::File(OpenRequest::new(
                path,
                OpenMode::Auto,
            ))));
        true
    }

    /// ウィンドウで選択中のノードのフルパス(グループフォルダー・注記行は None)
    pub(crate) fn file_tree_selected_path(&self) -> Option<String> {
        let id = self.outline_win.selected()?;
        let node = self.file_tree.table.get(id)?;
        node.path.as_ref().map(|p| p.display().to_string())
    }

    // ---- 設定のダイアログ ----

    /// ダイアログの文言
    fn file_tree_labels() -> FileTreeDialogLabels {
        let t = |id| tr(id).to_string();
        FileTreeDialogLabels {
            load_folder_files: t(Id::SettingFileTreeLoadFolderFiles),
            default_file: t(Id::SettingFileTreeDefaultFile),
            load: t(Id::FileTreeDlgLoad),
            kind: t(Id::FileTreeDlgKind),
            kind_grep: t(Id::FileTreeDlgKindGrep),
            kind_file: t(Id::FileTreeDlgKindFile),
            kind_group: t(Id::FileTreeDlgKindGroup),
            path: t(Id::FileTreeDlgPath),
            label: t(Id::FileTreeDlgLabel),
            files: t(Id::FileTreeDlgFiles),
            exclude: t(Id::FileTreeDlgExclude),
            attr_hidden: t(Id::FileTreeDlgHidden),
            attr_read_only: t(Id::FileTreeDlgReadOnly),
            attr_system: t(Id::FileTreeDlgSystem),
            insert_above: t(Id::FileTreeDlgInsertAbove),
            insert_below: t(Id::FileTreeDlgInsertBelow),
            append: t(Id::FileTreeDlgAppend),
            update: t(Id::FileTreeDlgUpdate),
            delete: t(Id::FileTreeDlgDelete),
            insert_files: t(Id::FileTreeDlgInsertFiles),
            replace_paths: t(Id::FileTreeDlgReplacePaths),
            up: t(Id::FileTreeDlgUp),
            down: t(Id::FileTreeDlgDown),
            right: t(Id::FileTreeDlgRight),
            left: t(Id::FileTreeDlgLeft),
            ok: t(Id::DialogOk),
            cancel: t(Id::DialogCancel),
        }
    }

    /// ダイアログのインポート・エクスポートの、ボタンとファイルのダイアログの指定
    fn file_tree_exchange_buttons() -> ExchangeButtons {
        let t = |id| tr(id).to_string();
        ExchangeButtons {
            import_button: t(Id::FileTreeDlgImport),
            export_button: t(Id::FileTreeDlgExport),
            file: toml_file_texts(
                Id::FileTreeDlgImportTitle,
                Id::FileTreeDlgExportTitle,
                Id::FileTreeDlgFilterToml,
                FILE_TREE_EXPORT_FILE_NAME,
            ),
        }
    }

    /// ファイルツリー設定ダイアログ(ウィンドウの「設定」)。モーダルなのでイベント処理を抜けてから表示する
    /// (`Notice::FileTreeSettings`)。OK 時は設定元(共通/タイプ別設定または設定ファイル)へ書き込む
    pub(crate) fn file_tree_settings_dialog(&mut self) {
        let input = self.file_tree_input();
        let (loaded, _) = self.file_tree_load();
        let config_dir = self.file_tree_config_dir();
        let dot = self.exec_default_work_dir();
        let to_settings = !matches!(loaded.source, FtSource::File(_));
        let all_files = FileFilter {
            name: tr(Id::FilterAll).to_string(),
            pattern: ALL_PATTERN.to_string(),
        };
        let spec = FileTreeDialogSpec {
            title: tr(Id::FileTreeDialogTitle).to_string(),
            source: loaded.source.caption(),
            labels: Self::file_tree_labels(),
            path_menu: PATH_MENU
                .iter()
                .map(|(id, text)| (tr(*id).to_string(), (*text).to_string()))
                .collect(),
            group_mismatch: tr(Id::FileTreeDlgGroupMismatch).to_string(),
            limit: to_settings.then(|| {
                (
                    FILE_TREE_SETTINGS_MAX,
                    tr(Id::FileTreeDlgOverLimit).to_string(),
                )
            }),
            browse_default_title: plain_label(tr(Id::SettingFileTreeDefaultFile)),
            browse_default_filters: vec![
                FileFilter {
                    name: tr(Id::FileTreeDlgFilterToml).to_string(),
                    pattern: TOML_PATTERN.to_string(),
                },
                all_files.clone(),
            ],
            browse_default_folder: config_dir.clone(),
            browse_path_title: plain_label(tr(Id::FileTreeDlgPath)),
            browse_path_filters: vec![all_files],
            browse_path_folder: dot,
            insert_files_title: plain_label(tr(Id::FileTreeDlgInsertFiles)),
            replace_title: plain_label(tr(Id::FileTreeDlgReplacePaths)),
            replace_from_label: tr(Id::FileTreeDlgReplaceFrom).to_string(),
            replace_to_label: tr(Id::FileTreeDlgReplaceTo).to_string(),
            replace_ok: tr(Id::DialogOk).to_string(),
            exchange: Self::file_tree_exchange_buttons(),
            values: FileTreeDialogValues {
                load_folder_files: input.load_folder_files,
                default_file: input.default_file.clone(),
                items: loaded.items.clone(),
            },
        };
        // 「読み込み」: 欄の既定の設定ファイルを読む(読めなければエラーメッセージを返す)
        let load = |name: &str| -> Result<Vec<FileTreeItem>, String> {
            let path = default_file_path(name, config_dir.as_deref())
                .ok_or_else(|| trf(Id::FileTreeDlgLoadFailed, &[name]))?;
            match read_text(&path) {
                Ok(Some(text)) => Ok(items_of_file(reppuu_config::parse_file_tree_file(&text)).0),
                _ => Err(trf(
                    Id::FileTreeDlgLoadFailed,
                    &[&path.display().to_string()],
                )),
            }
        };
        // 「インポート」: キー `items` の項目でツリーを入れ替える
        let import = |path: &Path| -> FileTreeImport {
            let text = read_import_text(path)?;
            let (items, skipped) =
                imported_items(&text).ok_or_else(|| no_section_message(path, FILE_TREE_SECTION))?;
            Ok((items, skipped_message(skipped)))
        };
        // 「エクスポート」: 説明の行を添えた、新しい設定ファイルの形で書く
        let export = |items: &[FileTreeItem], path: &Path| -> Option<String> {
            let text = edit_file_tree_file("", &items_to_lines(items));
            write_export(&*self.file_store, path, &text)
        };
        let import_export = ImportExport::new(&self.history, self.config_loc.as_ref());
        let handlers = FileTreeHandlers {
            load: &load,
            import: &import,
            export: &export,
            files: &import_export,
        };
        let answer = manual::with_dialog(HelpDialog::FileTreeSettings, || {
            self.dlg_file_tree
                .show_file_tree(self.owner(), &spec, handlers)
        });
        match answer {
            Ok(Some(values)) => self.file_tree_apply(&values, &loaded.source, input.type_level),
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// ダイアログ OK 時の保存: 設定元へ書き込む。設定ファイルから読んでいる場合は、項目はそのファイルへ、
    /// 「各フォルダーの設定ファイルを読む」「既定の設定ファイル」は設定(共通/タイプ別)へ書き込む。保存後にツリーを再構築する
    fn file_tree_apply(
        &mut self,
        values: &FileTreeDialogValues,
        source: &FtSource,
        type_level: bool,
    ) {
        let lines = items_to_lines(&values.items);
        let to_settings = !matches!(source, FtSource::File(_));
        if let FtSource::File(path) = source {
            let mut lines = lines.clone();
            lines.truncate(FILE_TREE_FILE_MAX);
            let current = read_text(path).ok().flatten().unwrap_or_default();
            let text = edit_file_tree_file(&current, &lines);
            if let Err(e) = write_atomic(&*self.file_store, path, text.as_bytes()) {
                self.notices
                    .push(Notice::Error(reppuu_view::strings::settings_write_failed(
                        &path.display().to_string(),
                        &e.to_string(),
                    )));
            }
        }
        let mut settings_lines = lines;
        settings_lines.truncate(FILE_TREE_SETTINGS_MAX);
        if type_level {
            let mut changes = vec![
                TypeChange::FileTreeLoadFolderFiles(values.load_folder_files),
                TypeChange::FileTreeDefaultFile(values.default_file.clone()),
            ];
            if to_settings {
                changes.push(TypeChange::FileTreeItems(settings_lines));
            }
            let id = self.doc_type.id.clone();
            self.commit_type(&id, &changes, ColorChanges::default());
        } else {
            let mut changes = vec![
                (
                    Key::FileTreeLoadFolderFiles,
                    Value::Bool(values.load_folder_files),
                ),
                (
                    Key::FileTreeDefaultFile,
                    Value::Text(values.default_file.clone()),
                ),
            ];
            if to_settings {
                changes.push((Key::FileTreeItems, Value::List(settings_lines)));
            }
            self.write_outline_settings(&changes);
        }
        self.file_tree_sync(true);
    }
}
