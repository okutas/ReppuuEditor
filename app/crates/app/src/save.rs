//! 保存関連処理: 保存の開始と進捗、クローズ/新規作成時の確認、名前を付けて保存、オープン要求(開き先はハブが決定)。
//!
//! メッセージボックスとファイルダイアログはイベントハンドラ内からは開かず、`Notice` に積んで
//! イベント処理後(`about_to_wait` の `show_notices`)に表示する(処理途中でモーダルループを回すとイベントが再入するため)。
//! 保存処理本体は core の `SaveHandle`(バックグラウンドスレッド)であり、ここは開始と通知受信を担う。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    CharCode, Document, EolConvert, EolKind, HoldOutcome, LossInfo, OpenMode, SaveAnswer,
    SaveErrorKind, SaveEvent, SaveHandle, SaveHold, SaveMark, SaveParams, TextBuffer, col_at,
};
use reppuu_platform::{
    FileDialog, MessageButtons, MessageKind, MessageResult, NativeWindow, PickListDialog,
};
use reppuu_view::{eol_name, strings};

use crate::app::{HubRequest, UserEvent, Win};
use crate::config::Prefs;
use crate::dialogs::{self, CharsetPick, SaveChoice};
use crate::edit::Notice;
use crate::groups::{CloseScope, LastTab};
use crate::manual::{self, HelpDialog};
use crate::openfile::{FileIdentity, limit_open_count, same_identity};
use crate::recent::RestoreTarget;
use crate::startup::ScrollOrigin;

/// 保存形式: 文字コード、BOM、改行コード(`None` は「変換なし」)
pub(crate) type SaveOptions = SaveChoice;

/// 「開く」「名前を付けて保存」ダイアログの初期フォルダ(設定に従う。None は OS 既定)。
/// `doc_path` は現在文書のパス、`recent` は最近使ったフォルダの先頭
pub(crate) fn dialog_start_folder_of(
    prefs: &Prefs,
    doc_path: Option<&Path>,
    recent: Option<&Path>,
) -> Option<PathBuf> {
    dialogs::start_folder(
        prefs.dialog_start,
        doc_path,
        recent,
        &prefs.dialog_folder,
        Path::is_dir,
    )
}

/// コードページ選択ダイアログ(`pick`)を `owner` 配下で表示し、選択された文字コードを返す。
/// キャンセル時または OS 一覧が空の場合(ダイアログ非表示)は None
pub(crate) fn pick_code_page_with(
    pick: &dyn PickListDialog,
    owner: NativeWindow,
    current: Option<CharCode>,
) -> reppuu_platform::Result<Option<CharCode>> {
    let items = reppuu_core::code_page_list();
    if items.is_empty() {
        return Ok(None);
    }
    let spec = dialogs::code_page_spec(&items, current, reppuu_core::system_ansi_code_page());
    let picked = manual::with_dialog(HelpDialog::CodePage, || pick.show_pick_list(owner, &spec));
    Ok(picked?.and_then(|row| {
        items
            .get(row)
            .map(|item| CharCode::from_code_page(item.number))
    }))
}

/// 「開く」ダイアログ表示に必要な依存オブジェクト群(ウィンドウを持たないハブもウィンドウ代わりに用意して使う)
pub(crate) struct OpenDialogParts<'a> {
    pub file_dialog: &'a dyn FileDialog,
    pub pick: &'a dyn PickListDialog,
    /// ダイアログのオーナー(オーナーなしは `NativeWindow(0)`)
    pub owner: NativeWindow,
}

/// 「開く」ダイアログを表示し、選択ファイルをオープン要求リストへ変換する。`start` は初期フォルダ、
/// `view_mode` は読み取り専用チェックの初期値、`recent` は最近のファイル/フォルダ候補、`current_code` は現在の文字コード
/// (「コードページ...」選択時の初期選択。文書なしなら None で OS 既定 ANSI)。
/// 文字コードとビューモードのチェック状態は選択した全ファイルに適用する。キャンセル時は None
pub(crate) fn run_open_dialog(
    parts: &OpenDialogParts,
    start: Option<&Path>,
    view_mode: bool,
    (files, folders): (&[String], &[String]),
    current_code: Option<CharCode>,
) -> reppuu_platform::Result<Option<Vec<OpenRequest>>> {
    let spec = dialogs::open_spec_full(start, view_mode, files, folders);
    let Some(o) = parts.file_dialog.open_files_with(parts.owner, &spec)? else {
        return Ok(None);
    };
    let mode = match dialogs::open_pick(&o.extras) {
        CharsetPick::Auto => OpenMode::Auto,
        CharsetPick::Code(code) => OpenMode::Code(code),
        // 「コードページ...」: ファイル選択後にコードページを選択する(キャンセルしたら開かない)
        CharsetPick::CodePageDialog => {
            match pick_code_page_with(parts.pick, parts.owner, current_code)? {
                Some(code) => OpenMode::Code(code),
                None => return Ok(None),
            }
        }
    };
    let view = Some(dialogs::open_view_mode(&o.extras));
    Ok(Some(
        o.paths
            .into_iter()
            .map(|path| OpenRequest {
                mode,
                explicit: mode != OpenMode::Auto,
                view,
                ..OpenRequest::new(path, mode)
            })
            .collect(),
    ))
}

/// 現在文書の文字コード・BOM を維持し改行変換を行わない保存オプション(上書き保存)
fn current_options(doc: &Document) -> SaveOptions {
    SaveChoice {
        code: doc.code,
        bom: doc.bom,
        eol: None,
    }
}

/// すべて保存における単一文書の判定材料
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SaveAllFacts {
    /// 保存中
    pub saving: bool,
    /// 読み込み中
    pub loading: bool,
    /// パスがある(無題・Grep 結果は持たない)
    pub has_path: bool,
    pub view_mode: bool,
    /// 上書き禁止
    pub forbidden: bool,
    /// 本文変更あり
    pub modified: bool,
    /// 文字コード・BOM 指定のみ変更あり
    pub charset_changed: bool,
    /// 保存前に改行混在確認が出る(確認はタブ切り替え可能な経路で行う)
    pub mixed_eol_confirm: bool,
}

/// すべて保存で単一文書をスキップする理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveAllSkip {
    /// 保存中・読み込み中
    Busy,
    /// パスなし
    NoPath,
    ViewMode,
    /// 上書き禁止
    Forbidden,
    /// 本文も文字コードも未変更(ファイル更新日時を変えないため)
    Unchanged,
}

/// すべて保存における単一文書の処理方針
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveAllDecision {
    /// 現在の文字コード・BOM でそのパスへ保存を開始する
    Save,
    /// 保存するが改行混在確認が必要なため、通常の上書き保存経路(`Notice::Save`)へ回す
    SaveViaNotice,
    /// スキップ
    Skip(SaveAllSkip),
}

/// すべて保存で単一文書の処理方針を決定する
pub(crate) fn save_all_decision(f: SaveAllFacts) -> SaveAllDecision {
    use SaveAllDecision::{Save, SaveViaNotice, Skip};
    if f.saving || f.loading {
        Skip(SaveAllSkip::Busy)
    } else if !f.has_path {
        Skip(SaveAllSkip::NoPath)
    } else if f.view_mode {
        Skip(SaveAllSkip::ViewMode)
    } else if f.forbidden {
        Skip(SaveAllSkip::Forbidden)
    } else if !(f.modified || f.charset_changed) {
        Skip(SaveAllSkip::Unchanged)
    } else if f.mixed_eol_confirm {
        SaveViaNotice
    } else {
        Save
    }
}

/// 「保存して閉じる」の経路判定材料
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SaveCloseFacts {
    /// 保存中
    pub saving: bool,
    /// 読み込み中
    pub loading: bool,
    /// パスがある
    pub has_path: bool,
    pub view_mode: bool,
    /// 上書き禁止
    pub forbidden: bool,
    /// 設定「無変更なら保存しない」により書き込み不要な文書(`Win::save_skippable`)
    pub skippable: bool,
}

/// 「保存して閉じる」の処理経路
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveCloseRoute {
    /// 何もしない(保存中・読み込み中)
    Nothing,
    /// 現在の文字コード・BOM でそのパスへ保存する(未変更でも保存する)
    SaveHere,
    /// 上書き禁止の案内後に名前を付けて保存
    ReadOnlyGuide,
    /// 名前を付けて保存(無題・ビューモード)
    SaveAs,
    /// 失う変更がないため保存せず後続操作(閉じる)を実行する
    SkipSave,
}

/// 「保存して閉じる」の処理経路を決定する
pub(crate) fn save_close_route(f: SaveCloseFacts) -> SaveCloseRoute {
    if f.saving || f.loading {
        SaveCloseRoute::Nothing
    } else if f.skippable {
        SaveCloseRoute::SkipSave
    } else if !f.has_path || f.view_mode {
        SaveCloseRoute::SaveAs
    } else if f.forbidden {
        SaveCloseRoute::ReadOnlyGuide
    } else {
        SaveCloseRoute::SaveHere
    }
}

/// 保存後の後続アクション。閉じる(`LastTab::Close`)なら `Close`、
/// グループ最後のタブを無題化して残す(`ToUntitled`)なら `New`、`Nothing` なら後続なし
pub(crate) fn save_close_follow(last: LastTab) -> Option<Action> {
    match last {
        LastTab::Close => Some(Action::Close),
        LastTab::ToUntitled => Some(Action::New),
        LastTab::Nothing => None,
    }
}

/// ファイルオープン要求(「開く」ダイアログ・最近使ったファイル・ドロップ・起動引数・設定ファイルを開く)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenRequest {
    pub path: PathBuf,
    /// 文字コードの指定(`Auto` なら自動判定)
    pub mode: OpenMode,
    /// `mode` がユーザーによる明示指定か(「開く」ダイアログの自動選択以外、`--encoding`)。
    /// 最近使ったファイルの履歴由来は明示ではない。既に開いているファイルを開く際、明示指定が現在と異なれば通知する
    pub explicit: bool,
    /// オープン時のビューモード(「開く」ダイアログのチェック状態。None なら現状維持)
    pub view: Option<bool>,
    /// キャレット復元先(起動引数の行・桁。None なら履歴位置)
    pub caret: Option<RestoreTarget>,
    /// 読み込み完了後に適用する画面左端の桁・上端の行(起動引数 `-VX`・`-VY`。None なら現状維持)
    pub scroll: Option<ScrollOrigin>,
    /// 一時適用するタイプの拡張子(起動引数 `-TYPE`。None ならファイル名から判定)
    pub type_ext: Option<String>,
}

impl OpenRequest {
    /// 文字コードのみ指定した要求(ビューモードは現状維持、キャレットは履歴位置、文字コードは非明示指定)
    pub(crate) fn new(path: PathBuf, mode: OpenMode) -> Self {
        Self {
            path,
            mode,
            explicit: false,
            view: None,
            caret: None,
            scroll: None,
            type_ext: None,
        }
    }
}

/// 開く操作の対象
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenTarget {
    /// 「開く」ダイアログでファイルを選ぶ(`folder` 指定があればそのフォルダから)
    Dialog { folder: Option<PathBuf> },
    /// 開くファイルが決まっている
    File(OpenRequest),
}

/// 変更を破棄し得る操作。変更があれば保存確認してから実行する
/// (ファイルを開く操作は含まない。開き先はハブが決定し、必ずしもこのウィンドウの文書を差し替えるとは限らない)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// 新規の文書
    New,
    /// ウィンドウを閉じる
    Close,
    /// 現在文書を閉じて無題文書にし、続けて「開く」ダイアログを表示する(メニュー「閉じて開く」)
    CloseOpen,
    /// 現在文書を閉じて無題文書にし、続けて `OpenRequest` をこのウィンドウで開く(ドロップの「閉じて開く」)
    CloseOpenFile(OpenRequest),
    /// 保存完了後に SQL*Plus で実行する(変更破棄操作ではない。保存待ちのマーカーとして利用)
    SqlPlusRun,
}

/// 実行中の保存
pub(crate) struct SaveJob {
    pub handle: SaveHandle,
    /// 保存開始時点のマーカー(完了時にその時点を「保存済み状態」とする)
    pub mark: SaveMark,
    pub percent: u32,
    /// 保存完了後に継続する操作(保存中に閉じようとして「はい」と答えた場合など)
    pub then: Option<Action>,
    /// 保存時の文字コード・BOM(完了後に文書属性へ反映する)
    pub options: SaveOptions,
    /// 書き出し対象のスナップショット(変換不能文字の位置を行・桁へ変換するために保持)
    pub snapshot: TextBuffer,
    /// 保存スレッドが返したファイルロックの結果(完了直前に届く)
    pub hold_out: Option<HoldOutcome>,
    /// ごみ箱へ送れなかったバックアップ(完了後にステータスバーへ通知)
    pub recycle_failed: Option<PathBuf>,
    /// 自動保存か(ダイアログを出さない)
    pub auto: bool,
    /// 自動保存を見送った理由(保存スレッドからの問い合わせに停止を返したとき)
    pub skip_reason: Option<Id>,
    /// 変換不能文字の確認で「はい」(続行)を選んだ(完了後にステータスバーへ通知)
    pub loss_continued: bool,
    /// 保存完了後の継続操作前にバックグラウンドの検索・すべて置換を止める(「保存して閉じる」用)
    pub abort_before_then: bool,
}

impl Win {
    /// 保存中なら進捗(0〜100)
    pub(crate) fn save_percent(&self) -> Option<u32> {
        self.saver.as_ref().map(|j| j.percent)
    }

    /// Esc: 保存中なら保存を、読み込み中なら読み込みを中止する。中止するものがあったら true
    pub(crate) fn cancel_running(&mut self) -> bool {
        if let Some(job) = &self.saver {
            job.handle.cancel();
            true
        } else {
            self.cancel_load()
        }
    }

    /// ウィンドウクローズ要求。未変更ならそのまま閉じる(イベント処理後にハブが閉じる)。
    /// 未保存変更があればイベント処理後に確認する
    pub(crate) fn on_close_requested(&mut self) {
        // バックグラウンドの検索・すべて置換は先に中止する(結果は適用しない)
        self.abort_background();
        let clean = !self.needs_close_confirm() && self.saver.is_none();
        if clean {
            self.exit_requested = true;
        } else {
            self.notices.push(Notice::Guarded(Action::Close));
        }
    }

    /// Ctrl+S。パスがあればそのまま保存し、無ければ名前を付けて保存にする
    pub(crate) fn save_command(&mut self) {
        if self.saver.is_some() || self.editor.doc.is_loading() {
            return;
        }
        // 設定「無変更なら保存しない」かつ本文・文字コードとも未変更なら書き込まない
        if self.save_skippable() {
            return;
        }
        match self.editor.doc.path.clone() {
            // ビューモードでの上書き保存は「名前を付けて保存」にする(同一ファイルへは保存しない)
            // 上書き禁止文書は書き込み前に「名前を付けて保存」へ誘導する
            Some(_) if !self.view_mode && self.overwrite_forbidden() => {
                if self.confirm_read_only_save() {
                    self.notices.push(Notice::SaveAs);
                }
            }
            Some(path) if !self.view_mode => {
                // 上書き保存: 現在の文字コード・BOM を維持し改行変換しない。未変更でも保存する
                let options = current_options(&self.editor.doc);
                self.start_save_with(path, None, options);
            }
            _ => self.notices.push(Notice::SaveAs),
        }
    }

    /// 名前を付けて保存。ダイアログで決める(キャンセルなら何もしない)
    pub(crate) fn save_as_flow(&mut self) {
        self.save_as_then(None);
    }

    /// 名前を付けて保存。保存完了後に `then` を継続する(ダイアログをキャンセルしたら保存も継続も行わない)
    pub(crate) fn save_as_then(&mut self, then: Option<Action>) {
        if self.saver.is_some() || self.editor.doc.is_loading() {
            return;
        }
        if let Some((path, options)) = self.ask_save_path() {
            self.start_save_with(path, then, options);
        }
    }

    /// すべて保存におけるこのウィンドウの処理。変更のある文書(本文または文字コード指定)を
    /// 現在の文字コード・BOM で確認なしに上書き保存する(バックグラウンド実行のため完了待ちしない)。
    /// `save_command` は通さない(「無変更なら保存しない」や「名前を付けて保存」への誘導が不要なため)。
    /// 改行混在確認が必要な文書は通常の上書き保存経路(`Notice::Save`)へ回す。スキップ対象は何もしない
    pub(crate) fn save_for_all(&mut self) -> SaveAllDecision {
        let doc = &self.editor.doc;
        let facts = SaveAllFacts {
            saving: self.saver.is_some(),
            loading: doc.is_loading(),
            has_path: doc.path.is_some(),
            view_mode: self.view_mode,
            forbidden: self.overwrite_forbidden(),
            modified: doc.modified,
            charset_changed: doc.charset_changed,
            mixed_eol_confirm: self.mixed_eol_confirm_needed(None, false),
        };
        let decision = save_all_decision(facts);
        match decision {
            SaveAllDecision::Save => {
                if let Some(path) = self.editor.doc.path.clone() {
                    let options = current_options(&self.editor.doc);
                    self.start_save_with(path, None, options);
                }
            }
            SaveAllDecision::SaveViaNotice => self.notices.push(Notice::Save),
            SaveAllDecision::Skip(_) => {}
        }
        decision
    }

    /// 保存して閉じる。閉じ方はメニューの「閉じる」と同じ(`last_tab_for`)。
    /// 経路は `save_close_route` で決定し、いずれの経路でも保存完了後に後続操作を行う。
    /// 保存失敗・キャンセル・保存スレッド問い合わせでの中断・ダイアログキャンセル時は閉じない。
    /// バックグラウンドの検索・すべて置換はクローズ確定時(保存完了直後またはスキップ時)に中止する。
    /// 確認ダイアログを出し得るためイベントハンドラ内からは呼ばない
    pub(crate) fn save_and_close(&mut self) {
        let follow = save_close_follow(self.last_tab_for(CloseScope::Tab));
        let doc = &self.editor.doc;
        let facts = SaveCloseFacts {
            saving: self.saver.is_some(),
            loading: doc.is_loading(),
            has_path: doc.path.is_some(),
            view_mode: self.view_mode,
            forbidden: self.overwrite_forbidden(),
            skippable: self.save_skippable(),
        };
        match save_close_route(facts) {
            SaveCloseRoute::Nothing => {}
            SaveCloseRoute::SaveHere => {
                if let Some(path) = self.editor.doc.path.clone() {
                    let options = current_options(&self.editor.doc);
                    let has_follow = follow.is_some();
                    if self.start_save_with(path, follow, options)
                        && has_follow
                        && let Some(job) = &mut self.saver
                    {
                        job.abort_before_then = true;
                    }
                }
            }
            SaveCloseRoute::ReadOnlyGuide => {
                if self.confirm_read_only_save() {
                    self.save_as_then_closing(follow);
                }
            }
            SaveCloseRoute::SaveAs => self.save_as_then_closing(follow),
            SaveCloseRoute::SkipSave => {
                if let Some(action) = follow {
                    self.abort_background();
                    self.notices.push(Notice::Guarded(action));
                }
            }
        }
    }

    /// 保存して閉じる際の「名前を付けて保存」。開始できたら終了直前にバックグラウンド処理停止を予約する
    fn save_as_then_closing(&mut self, follow: Option<Action>) {
        let has_follow = follow.is_some();
        self.save_as_then(follow);
        if has_follow && let Some(job) = &mut self.saver {
            job.abort_before_then = true;
        }
    }

    /// 保存前に改行混在確認を出すか。改行「変換なし」で保存する混在文書のみ(設定有効かつ自動保存以外)
    fn mixed_eol_confirm_needed(&self, eol: Option<EolKind>, auto: bool) -> bool {
        eol.is_none()
            && self.tview().confirm_mixed_eol
            && !auto
            && self.editor.doc.eol_counts().is_mixed()
    }

    /// 「名前を付けて保存」ダイアログ。保存先と文字コード・BOM・改行コードを返す。
    /// ビューモードではファイル名欄を空にし、元ファイルと同じファイルが選ばれたら通知して保存しない
    fn ask_save_path(&mut self) -> Option<(PathBuf, SaveOptions)> {
        let (start, all_types) = (self.dialog_start_folder(), self.save_all_types());
        let doc = &self.editor.doc;
        let mut spec = dialogs::save_spec_with_charset(
            doc.path.as_deref(),
            start.as_deref(),
            all_types,
            doc.code,
            doc.bom,
        );
        if self.view_mode {
            spec.file_name = None;
        }
        let fallback = current_options(doc);
        match self.file_dialog.save_file_with(self.owner(), &spec) {
            Ok(Some(o)) => {
                // 同一ファイル判定は二重オープン判定と同じ(ファイル ID 比較)
                let same = self.view_mode && {
                    let store = &*self.file_store;
                    self.editor.doc.path.as_deref().is_some_and(|p| {
                        same_identity(
                            &FileIdentity::of(store, p),
                            &FileIdentity::of(store, &o.path),
                        )
                    })
                };
                if same {
                    self.notices
                        .push(Notice::Error(strings::view_mode_same_file().to_string()));
                    return None;
                }
                // 他ウィンドウで開いているファイルには保存しない(このウィンドウの文書は維持)
                if self.open_in_other_window(&o.path) {
                    self.notices
                        .push(Notice::Error(strings::save_open_elsewhere(
                            &o.path.display().to_string(),
                        )));
                    return None;
                }
                let reply = dialogs::save_choice(&o.extras, fallback);
                let mut options = reply.choice;
                // 「コードページ...」: 保存先選択後にコードページを選択する(キャンセルしたら保存しない)
                if reply.code_page_dialog {
                    options.code = self.pick_code_page(Some(fallback.code))?;
                    options.bom = false;
                }
                Some((o.path, options))
            }
            Ok(None) => None,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                None
            }
        }
    }

    /// `path` が他ウィンドウで開いているファイルか(同一性判定は `openfile`。
    /// 他ウィンドウのパス一覧はダイアログ表示前にハブが渡しておく)
    fn open_in_other_window(&self, path: &std::path::Path) -> bool {
        if self.other_paths.is_empty() {
            return false;
        }
        let store = &*self.file_store;
        let target = FileIdentity::of(store, path);
        self.other_paths
            .iter()
            .any(|p| same_identity(&target, &FileIdentity::of(store, p)))
    }

    /// 「文字コードの指定」ダイアログ。OK なら次回保存用の文字コードと BOM のみを変更する
    /// (本文変更・再読み込み・保存は行わない)
    pub(crate) fn charset_dialog(&mut self) {
        if self.saver.is_some() || self.editor.doc.is_loading() {
            return;
        }
        let doc = &self.editor.doc;
        let (current, current_bom) = (doc.code, doc.bom);
        let spec = dialogs::charset_dialog_spec(current, current_bom);
        let answer = manual::with_dialog(HelpDialog::Charset, || {
            self.choice_dialog.show_choice(self.owner(), &spec)
        });
        match answer {
            Ok(Some(o)) => {
                let (code, bom) = match dialogs::charset_dialog_pick(current, o.choice) {
                    CharsetPick::Code(code) => (code, o.checked && code.bom_allowed()),
                    // 「コードページ...」: コードページ選択(キャンセル時は無変更)。BOM は無効
                    CharsetPick::CodePageDialog => match self.pick_code_page(Some(current)) {
                        Some(code) => (code, false),
                        None => return,
                    },
                    CharsetPick::Auto => (current, current_bom),
                };
                let doc = &self.editor.doc;
                if (code, bom) != (doc.code, doc.bom) {
                    let doc = &mut self.editor.doc;
                    doc.code = code;
                    doc.bom = bom;
                    doc.charset_changed = true;
                }
            }
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 変更を破棄し得る操作。保存中なら完了後に再試行する。
    /// 変更があれば「保存しますか」を確認する(はい: 保存して続行、いいえ: 破棄して続行、キャンセル: 中止)
    pub(crate) fn guarded(&mut self, action: Action) {
        if let Some(job) = &mut self.saver {
            job.then = Some(action);
            return;
        }
        // 本文未変更でも文字コード変更時は確認する(設定次第では Grep 結果ウィンドウも対象)
        if self.needs_close_confirm() {
            let doc = &self.editor.doc;
            let message = if doc.charset_changed && !doc.modified {
                strings::confirm_save_charset_changed()
            } else {
                strings::confirm_save()
            };
            let answer = self.message_box.show(
                self.owner(),
                MessageKind::Question,
                MessageButtons::YesNoCancel,
                strings::confirm_title(),
                message,
            );
            match answer {
                Ok(MessageResult::Yes) => {
                    self.save_then(action);
                    return;
                }
                Ok(MessageResult::No) => {}
                _ => return,
            }
        }
        self.perform(action);
    }

    /// 保存してから `action` を続行する。パスが無ければ名前を付けて保存(キャンセル時は中止)。
    /// 確認ダイアログを出し得るためイベントハンドラ内からは呼ばない
    pub(crate) fn save_then(&mut self, action: Action) {
        let target = match self.editor.doc.path.clone() {
            // 上書き禁止文書は「名前を付けて保存」へ誘導する(断られたら中止)
            Some(_) if !self.view_mode && self.overwrite_forbidden() => {
                if !self.confirm_read_only_save() {
                    return;
                }
                self.ask_save_path()
            }
            // ビューモードは同一ファイルへ上書きしない
            Some(p) if !self.view_mode => Some((p, current_options(&self.editor.doc))),
            _ => self.ask_save_path(),
        };
        if let Some((path, options)) = target {
            self.start_save_with(path, Some(action), options);
        }
    }

    /// ファイルオープン操作。「開く」ダイアログなら先にファイルを選択する(キャンセル時は何もしない)。
    /// オープン要求はハブへ渡す(自ウィンドウが空ならここで開き、そうでなければ新規ウィンドウ。
    /// 既オープンならそのウィンドウを前面化)。自ウィンドウの保存確認は行わない
    pub(crate) fn open_target(&mut self, target: OpenTarget) {
        let requests = match target {
            OpenTarget::Dialog { folder } => match self.open_dialog(folder.as_deref()) {
                Ok(Some(requests)) => requests,
                Ok(None) => return,
                Err(e) => {
                    self.notices.push(Notice::Error(e.to_string()));
                    return;
                }
            },
            OpenTarget::File(request) => vec![request],
        };
        self.request_open(requests, true);
    }

    /// オープン要求リストをハブへ依頼する。上限超過分は開かずステータスバーへ通知する
    pub(crate) fn request_open(&mut self, mut requests: Vec<OpenRequest>, allow_current: bool) {
        let dropped = limit_open_count(&mut requests, self.prefs.drop_max);
        if dropped > 0 {
            self.show_status_notice(strings::drop_others_ignored(dropped));
        }
        if !requests.is_empty() {
            self.requests.push(HubRequest::Open {
                requests,
                allow_current,
                external: false,
            });
        }
    }

    /// 「名前を付けて保存」で種類「ユーザー指定」を `*.*` にするか(無題文書と名前付き文書で別設定)
    pub(crate) fn save_all_types(&self) -> bool {
        if self.editor.doc.path.is_some() {
            self.prefs.save_all_types_existing
        } else {
            self.prefs.save_all_types_new
        }
    }

    /// 「開く」「名前を付けて保存」ダイアログの初期フォルダ(設定に従う。None は OS 既定)
    pub(crate) fn dialog_start_folder(&self) -> Option<PathBuf> {
        let recent = self.recent_folders().into_iter().next().map(PathBuf::from);
        dialog_start_folder_of(
            &self.prefs,
            self.editor.doc.path.as_deref(),
            recent.as_deref(),
        )
    }

    /// 「開く」ダイアログを表示する。読み取り専用チェックの初期値は現在のビューモード、
    /// 最近のファイル・フォルダ候補はメニューと同じ件数・新しい順。`folder` 指定時はそこを初期フォルダにする。
    /// 複数選択可能で、選択結果はオープン要求リストへ変換する(文字コード・ビューモードは全件に適用)。キャンセル時は None
    pub(crate) fn open_dialog(
        &mut self,
        folder: Option<&std::path::Path>,
    ) -> reppuu_platform::Result<Option<Vec<OpenRequest>>> {
        let files: Vec<String> = self.recent_files().into_iter().map(|r| r.path).collect();
        let folders = self.recent_folders();
        let start = folder
            .map(Path::to_path_buf)
            .or_else(|| self.dialog_start_folder());
        run_open_dialog(
            &OpenDialogParts {
                file_dialog: &*self.file_dialog,
                pick: &*self.dlg_pick,
                owner: self.owner(),
            },
            start.as_deref(),
            self.view_mode,
            (&files, &folders),
            Some(self.editor.doc.code),
        )
    }

    /// コードページ選択ダイアログを表示し、選択結果(`CharCode::from_code_page`)を返す。
    /// `current` は現在の文字コード(コードページなら該当行を初期選択、それ以外は OS 既定 ANSI)。
    /// キャンセルまたは OS 一覧空(非表示)時は None。モーダルループを回すためイベントハンドラ内からは呼ばない
    pub(crate) fn pick_code_page(&mut self, current: Option<CharCode>) -> Option<CharCode> {
        match pick_code_page_with(&*self.dlg_pick, self.owner(), current) {
            Ok(code) => code,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                None
            }
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::New => {
                // クローズ時に現在文書の位置を履歴へ記録する
                self.leave_document();
                self.drop_loader();
                let doc = self.new_doc_for(None, false);
                self.replace_document(doc);
                self.update_title();
                self.paint_all();
            }
            // クローズ後は空ウィンドウになるため、「開く」ダイアログで選んだファイルはこのウィンドウで開く
            Action::CloseOpen => {
                self.perform(Action::New);
                self.notices
                    .push(Notice::Open(OpenTarget::Dialog { folder: None }));
            }
            Action::CloseOpenFile(request) => {
                self.perform(Action::New);
                self.notices.push(Notice::Open(OpenTarget::File(request)));
            }
            Action::Close => self.exit_requested = true,
            // 保存確認済み。通知を出し得るためイベント処理後に実行する
            Action::SqlPlusRun => self.notices.push(Notice::SqlPlusRun { asked: true }),
        }
    }

    /// 保存前の改行コード統一書き換え。Undo 記録が上限を超える場合は
    /// 書き換え前に「この操作は元に戻せません」を確認する。中止時は false
    fn convert_eols_for_save(&mut self, kind: EolKind) -> bool {
        // 本文書き換えのためバックグラウンド検索を中止し、改行長変化に備え色分け状態を再構築する
        self.on_text_changed();
        self.drop_hl_state();
        let multiple = self.editor.cursor_count() > 1;
        match self.editor.convert_eols(kind, false) {
            EolConvert::Unchanged | EolConvert::Converted => {}
            EolConvert::NeedsConfirm => {
                let answer = self.message_box.show(
                    self.owner(),
                    MessageKind::Question,
                    MessageButtons::YesNo,
                    strings::confirm_title(),
                    strings::confirm_no_undo(),
                );
                if !matches!(answer, Ok(MessageResult::Yes)) {
                    return false;
                }
                self.editor.convert_eols(kind, true);
            }
        }
        // 書き換えで変更ありになる(タイトルに「*」)。ずれたキャレットを可視位置へ移動する
        self.update_title();
        self.ensure_caret_visible();
        // 書き換えで単一カーソルに戻った場合、消えたキャレット・選択が画面に残らないよう再描画する
        if multiple && self.editor.cursor_count() == 1 {
            self.paint_all();
        }
        true
    }

    /// バックグラウンドで保存を開始する。開始時点のスナップショットを書き出すため保存中も編集できる。
    /// 事前に改行混在確認および改行コード統一書き換えを行う。
    /// メッセージボックスを出し得るためイベントハンドラ内からは呼ばない
    pub(crate) fn start_save_with(
        &mut self,
        path: PathBuf,
        then: Option<Action>,
        options: SaveOptions,
    ) -> bool {
        self.start_save_inner(path, then, options, false)
    }

    /// `start_save_with` の本体。`auto` は自動保存(ダイアログ非表示。保存スレッドからの問い合わせには自動停止で応答)
    pub(crate) fn start_save_inner(
        &mut self,
        path: PathBuf,
        then: Option<Action>,
        options: SaveOptions,
        auto: bool,
    ) -> bool {
        if self.saver.is_some() || self.editor.doc.is_loading() {
            return false;
        }
        let mut eol = options.eol;
        // 改行「変換なし」かつ混在している場合は確認する(はい: 入力改行コードへ統一、いいえ: そのまま、キャンセル: 中止)
        if self.mixed_eol_confirm_needed(eol, auto) {
            let input = self.editor.doc.input_eol;
            let answer = self.message_box.show(
                self.owner(),
                MessageKind::Question,
                MessageButtons::YesNoCancel,
                strings::confirm_title(),
                &strings::confirm_mixed_eol(eol_name(input)),
            );
            match answer {
                Ok(MessageResult::Yes) => eol = Some(input),
                Ok(MessageResult::No) => {}
                _ => return false,
            }
        }
        if let Some(kind) = eol
            && !self.convert_eols_for_save(kind)
        {
            return false;
        }
        let (snapshot, mark) = self.editor.begin_save();
        // 同一ファイルへの上書き保存では、書き込み前に外部変更の有無を検証する
        let expect = self.expected_stamp_for_save(&path);
        let params = SaveParams {
            path,
            snapshot: snapshot.clone(),
            code: options.code,
            bom: options.bom,
            backup: self.prefs.backup.clone(),
        };
        let (proxy, flag, key) = (self.proxy.clone(), self.save_wake_pending.clone(), self.key);
        // 同一ファイルへの保存ならロックを保存スレッドへ移譲する(置換直前に解放し、保存後に再ロックする)。
        // 別名保存時は現ロックを保存完了まで保持し、完了後に新しいファイル名側をロックする
        let same_file = self.editor.doc.path.as_deref() == Some(params.path.as_path());
        let hold = SaveHold {
            held: if same_file {
                self.lock.hold.take()
            } else {
                None
            },
            after: self.hold_mode_after_save(),
        };
        let handle = SaveHandle::start_held(
            params,
            self.file_store.clone(),
            move || {
                // 未処理通知が無ければ UI スレッドを起こす
                if !flag.swap(true, Ordering::AcqRel) {
                    let _ = proxy.send_event(UserEvent::SaveProgress(key));
                }
            },
            expect,
            Some(hold),
        );
        self.saver = Some(SaveJob {
            handle,
            mark,
            percent: 0,
            then,
            options,
            snapshot,
            hold_out: None,
            recycle_failed: None,
            auto,
            skip_reason: None,
            loss_continued: false,
            abort_before_then: false,
        });
        self.repaint_status();
        true
    }

    /// 保存スレッドからの通知を反映する
    pub(crate) fn pump_saver(&mut self) {
        self.save_wake_pending.store(false, Ordering::Release);
        let mut progressed = false;
        let mut finished: Option<SaveEvent> = None;
        while let Some(job) = &mut self.saver {
            match job.handle.events.try_recv() {
                Ok(SaveEvent::Progress { written, total }) => {
                    job.percent = (written * 100).checked_div(total).unwrap_or(100).min(100) as u32;
                    progressed = true;
                }
                // 保存文字コードで表現不能な文字あり: 保存スレッドは応答待ち。確認はイベント処理後に行う
                Ok(SaveEvent::Loss(info)) => {
                    if job.auto {
                        // 自動保存はダイアログを出さず見送る
                        job.handle.answer(SaveAnswer::Stop);
                        job.skip_reason.get_or_insert(Id::AutosaveReasonLoss);
                    } else {
                        self.notices.push(Notice::Loss(info));
                    }
                }
                // 保存完了直前にファイルロックの結果が届く
                Ok(SaveEvent::Hold(outcome)) => job.hold_out = Some(outcome),
                // バックアップ作成前/失敗時の確認: 保存スレッドは応答待ち。確認はイベント処理後に行う
                Ok(SaveEvent::BackupConfirm { source, backup }) => {
                    if job.auto {
                        job.handle.answer(SaveAnswer::Stop);
                        job.skip_reason
                            .get_or_insert(Id::AutosaveReasonBackupConfirm);
                    } else {
                        self.notices.push(Notice::BackupConfirm { source, backup });
                    }
                }
                Ok(SaveEvent::BackupFailed { .. }) => {
                    if job.auto {
                        job.handle.answer(SaveAnswer::Stop);
                        job.skip_reason
                            .get_or_insert(Id::AutosaveReasonBackupFailed);
                    } else {
                        self.notices.push(Notice::BackupFailed);
                    }
                }
                Ok(SaveEvent::BackupRecycleFailed(path)) => job.recycle_failed = Some(path),
                // 保存先が外部変更されている: 保存スレッドは応答待ち。確認はイベント処理後に行う
                Ok(SaveEvent::Changed) => {
                    if job.auto {
                        job.handle.answer(SaveAnswer::Stop);
                        job.skip_reason.get_or_insert(Id::AutosaveReasonChanged);
                    } else {
                        self.notices.push(Notice::OverwriteChanged);
                    }
                }
                Ok(ev) => {
                    finished = Some(ev);
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = Some(SaveEvent::Failed(reppuu_core::SaveError {
                        kind: SaveErrorKind::Failed,
                        reason: tr(Id::ErrSaveThreadEnded).into(),
                        backup: None,
                        kept: None,
                    }));
                    break;
                }
            }
        }
        let Some(ev) = finished else {
            if progressed {
                self.repaint_status();
            }
            return;
        };
        let Some(mut job) = self.saver.take() else {
            return;
        };
        // 保存スレッドが再ロックした結果を受け取る
        if let Some(outcome) = job.hold_out.take() {
            let saved = matches!(ev, SaveEvent::Done { .. });
            self.take_hold_outcome(outcome, &job.handle.path, saved);
            self.refresh_forbidden();
        }
        match ev {
            SaveEvent::Done { stamp, .. } => {
                // 書き出し時点を保存済み状態にする(保存中に編集があれば未保存状態を維持)
                self.editor.finish_save(job.mark);
                // 復元用書き出しを削除し(タイトルの「(復元)」も解除)、自動保存間隔をリセットする
                self.recovery_saved();
                self.autosave_rebase();
                // ファイル名が変わった場合は新しい名前からタイプを再判定する(一時適用はここで終了)
                let renamed = self.editor.doc.path.as_deref() != Some(job.handle.path.as_path());
                self.editor.doc.path = Some(job.handle.path.clone());
                // 書き込み完了ファイルのスタンプを記録し、外部変更監視の基準とする
                self.editor.doc.disk = stamp;
                self.refresh_forbidden();
                self.watch_stamped();
                if renamed {
                    self.retype_by_path();
                }
                // 保存した文字コードと BOM を文書属性に反映する(ステータスバー表示も更新)
                let doc = &mut self.editor.doc;
                doc.code = job.options.code;
                doc.bom = job.options.bom;
                doc.charset_changed = false;
                self.update_title();
                // 別名保存したファイルと親フォルダを履歴先頭へ登録する(ディスク書き出しはクローズ・オープン・終了時)
                self.remember_current_doc();
                // 設定ファイルを保存した場合は再読み込みして即時適用する
                let saved = job.handle.path.clone();
                self.reload_settings_if_config(&saved);
                self.reload_types_if_config(&saved);
                self.reload_keys_if_config(&saved);
                self.reload_menus_if_config(&saved);
                self.reload_main_menu_if_config(&saved);
                self.reload_toolbar_if_config(&saved);
                // バックアップをごみ箱へ送れなかったことをステータスバーへ通知する
                if let Some(path) = &job.recycle_failed {
                    self.show_status_notice(trf(
                        Id::BackupRecycleFailed,
                        &[&path.display().to_string()],
                    ));
                }
                // 表現不能文字を「?」置換して保存したことをステータスバーへ通知する(バックアップ通知の後)
                if job.loss_continued {
                    self.show_status_notice(tr(Id::SaveCharsLost).to_string());
                }
                // 保存完了後の継続操作。保存中に再編集があれば継続操作側が再確認する
                if let Some(action) = job.then {
                    // 「保存して閉じる」はクローズ確定のためバックグラウンド検索・すべて置換を止める
                    if job.abort_before_then {
                        self.abort_background();
                    }
                    self.notices.push(Notice::Guarded(action));
                }
            }
            SaveEvent::Cancelled => {
                self.editor.abort_save();
                // 自動保存の見送り理由があればステータスバーへ通知する
                if let Some(reason) = job.skip_reason {
                    self.autosave_skipped(reason);
                }
            }
            SaveEvent::Failed(e) => {
                self.editor.abort_save();
                let path = job.handle.path.display().to_string();
                // 自動保存失敗はダイアログを出さず見送りとして通知する
                if job.auto {
                    self.autosave_skipped(Id::AutosaveReasonFailed);
                    self.repaint_status();
                    return;
                }
                let message = match e.kind {
                    SaveErrorKind::ReadOnly => strings::error_save_read_only(&path),
                    SaveErrorKind::Failed => strings::error_save_failed(
                        &path,
                        &e.reason,
                        e.backup
                            .as_ref()
                            .map(|b| b.display().to_string())
                            .as_deref(),
                        e.kept.as_ref().map(|k| k.display().to_string()).as_deref(),
                    ),
                };
                self.notices.push(Notice::SaveFailed(message));
            }
            SaveEvent::Progress { .. }
            | SaveEvent::Loss(_)
            | SaveEvent::Changed
            | SaveEvent::BackupConfirm { .. }
            | SaveEvent::BackupFailed { .. }
            | SaveEvent::BackupRecycleFailed(_)
            | SaveEvent::Hold(_) => {}
        }
        self.repaint_status();
    }

    /// バックアップ作成前確認。保存スレッドは応答待ち。
    /// はい: 作成して保存、いいえ: 作成せず保存、キャンセル: 保存中止
    pub(crate) fn backup_confirm(&mut self, source: &std::path::Path, backup: &std::path::Path) {
        if self.saver.is_none() {
            return;
        }
        let message = trf(
            Id::BackupConfirmBody,
            &[&source.display().to_string(), &backup.display().to_string()],
        );
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNoCancel,
            tr(Id::BackupConfirmTitle),
            &message,
        );
        let Some(job) = &self.saver else {
            return;
        };
        job.handle.answer(match answer {
            Ok(MessageResult::Yes) => SaveAnswer::Continue,
            Ok(MessageResult::No) => SaveAnswer::SkipBackup,
            _ => SaveAnswer::Stop,
        });
    }

    /// バックアップ作成失敗時の確認。保存スレッドは応答待ち。
    /// はい: バックアップなしで上書き続行、いいえ(既定): 保存中止
    pub(crate) fn backup_failed_confirm(&mut self) {
        if self.saver.is_none() {
            return;
        }
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNoDefaultNo,
            strings::confirm_title(),
            tr(Id::BackupFailed),
        );
        let Some(job) = &self.saver else {
            return;
        };
        job.handle
            .answer(if matches!(answer, Ok(MessageResult::Yes)) {
                SaveAnswer::Continue
            } else {
                SaveAnswer::Stop
            });
    }

    /// 文字コード変換ロス確認。保存スレッドは応答待ち。
    /// はい: 表現不能文字を「?」にして保存、いいえ: 保存中止、
    /// キャンセル: 保存中止して最初の該当位置へキャレットを移動する
    pub(crate) fn loss_confirm(&mut self, info: LossInfo) {
        let Some(job) = &self.saver else {
            return;
        };
        let (line, col) = match self.gfx.as_ref() {
            Some(g) => {
                let line = job.snapshot.line_of(info.first_pos);
                (
                    line,
                    col_at(&job.snapshot, &g.columns, line, info.first_pos),
                )
            }
            None => (0, 0),
        };
        let message = strings::confirm_lossy_save(
            &job.options.code.dialog_name(),
            line + 1,
            col + 1,
            info.first_char,
        );
        let answer = self.message_box.show(
            self.owner(),
            MessageKind::Question,
            MessageButtons::YesNoCancel,
            strings::confirm_title(),
            &message,
        );
        let Some(job) = &mut self.saver else {
            return;
        };
        match answer {
            Ok(MessageResult::Yes) => {
                job.handle.answer(SaveAnswer::Continue);
                job.loss_continued = true;
            }
            Ok(MessageResult::No) => job.handle.answer(SaveAnswer::Stop),
            _ => {
                job.handle.answer(SaveAnswer::Stop);
                // 該当位置へ移動する(確認中は編集不可のためバイト位置は現在本文でも同じ)
                let pos = self.editor.doc.buffer.align_down(info.first_pos);
                self.editor.set_caret(pos, false);
                self.reset_blink();
                self.ensure_caret_visible();
                // 元の行と新しい行(カーソル行・対応括弧強調)を再描画する
                self.paint_all();
            }
        }
    }

    /// ステータスバーを再描画する(保存進捗・完了反映)
    pub(crate) fn repaint_status(&mut self) {
        if let Some(geo) = self.geometry() {
            self.paint(&[geo.status()]);
        }
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/save/tests.rs"]
mod tests;
