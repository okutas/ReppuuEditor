//! ウィンドウ管理ダイアログ(ウィンドウ(W) の「ウィンドウの管理...」)の一覧行・ボタン規則と、
//! ダイアログから呼ばれる処理。ダイアログはハブが表示する(全ウィンドウの情報と、閉じる・前面化操作を持っているため)。
//!
//! 絞り込みつき 2 列一覧(名前・フォルダー)に、「表示」(OK)・「閉じる」・「上書き保存」・「キャンセル」を置く。
//! - 表示: 選んだウィンドウを前面に出してダイアログを閉じる
//! - 閉じる: 呼び出し元ウィンドウ・保存確認が必要なウィンドウ・保存中・読み込み中のウィンドウは、ダイアログを閉じてから
//!   そのウィンドウを前面に出して通常の「閉じる」を行う(ダイアログの上に別の確認ダイアログを重ねないため)。
//!   それ以外はダイアログを開いたまま一覧から削除する。実際に閉じるのはダイアログを閉じた後(ハブが削除順に行う)
//! - 上書き保存: ダイアログを閉じてから、そのウィンドウを前面に出して通常の上書き保存を行う
//!   (保存はバックグラウンドで進み、ダイアログ表示中は完了通知を受け取れないため)

use std::cell::RefCell;
use std::path::Path;

use reppuu_config::{Id, tr};
use reppuu_platform::{
    PickListButton, PickListDialogSpec, PickListHandlers, PickListOutcome, PickListUpdate,
};

use crate::app::{Win, WinKey};
use crate::edit::Notice;
use crate::manual::{self, HelpDialog};
use crate::titles::NameStyle;
use crate::winlist::{WinInfo, file_name};

/// ボタン「閉じる」の番号
pub(crate) const ACTION_CLOSE: u32 = 1;
/// ボタン「上書き保存」の番号
pub(crate) const ACTION_SAVE: u32 = 2;

/// 一覧の 1 行分のウィンドウの情報
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManagerEntry {
    pub info: WinInfo,
    /// 閉じる前に、保存の確認が要る
    pub close_confirm: bool,
    /// 保存中
    pub saving: bool,
    /// 読み込み中
    pub loading: bool,
}

/// 「閉じる」の行い方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseMode {
    /// ダイアログを開いたまま、一覧から消す
    InDialog,
    /// ダイアログを閉じてから、そのウィンドウを前に出して、ふだんの「閉じる」を行う
    AfterDialog,
}

/// 「閉じる」の動作方針。呼び出し元ウィンドウ(`is_origin`)・保存確認が必要(`confirm`)・保存中・読み込み中のウィンドウは
/// ダイアログを閉じてから閉じる。それ以外はダイアログ内で一覧から削除する
pub(crate) fn close_mode(is_origin: bool, confirm: bool, saving: bool, loading: bool) -> CloseMode {
    if is_origin || confirm || saving || loading {
        CloseMode::AfterDialog
    } else {
        CloseMode::InDialog
    }
}

/// 「上書き保存」が使えるか。ビューモードの文書と、保存中・読み込み中の文書は使えない
pub(crate) fn save_enabled(view_mode: bool, saving: bool, loading: bool) -> bool {
    !(view_mode || saving || loading)
}

/// 一覧の行文字列(名前・フォルダー)と初期選択行(呼び出し元ウィンドウ。無ければ先頭)。
/// 名前はファイル名(無題は「(無題)」、Grep の結果は題の名前。変更があれば前に「*」)、
/// フォルダーはパスの親(簡易表示。パスの無い文書は空)
pub(crate) fn manager_rows(
    infos: &[WinInfo],
    origin: WinKey,
    names: &NameStyle,
) -> (Vec<[String; 2]>, usize) {
    let rows = infos.iter().map(|info| row_of(info, names)).collect();
    let selected = infos.iter().position(|i| i.key == origin).unwrap_or(0);
    (rows, selected)
}

/// 一覧の 1 行(名前・フォルダー)
fn row_of(info: &WinInfo, names: &NameStyle) -> [String; 2] {
    let name = match &info.path {
        Some(path) => file_name(path),
        None => info.full_name(),
    };
    let folder = info
        .path
        .as_deref()
        .and_then(|p| Path::new(p).parent())
        .map(|p| p.to_string_lossy())
        .filter(|p| !p.is_empty())
        .map_or_else(String::new, |p| names.display(&p));
    [format!("{}{name}", info.modified_mark()), folder]
}

/// ダイアログを閉じたあとに行うこと
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    /// そのウィンドウを前に出す
    Activate(WinKey),
    /// そのウィンドウを前に出して、ふだんの「閉じる」を行う
    Close(WinKey),
    /// そのウィンドウを前に出して、ふだんの上書き保存を行う
    Save(WinKey),
}

/// ダイアログが閉じたあとの結果
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManagerResult {
    /// ダイアログの中で一覧から消したウィンドウ(消した順。閉じるのは、ダイアログを閉じたあと)
    pub removed: Vec<WinKey>,
    /// 押したボタンに当たる操作(取り消しは None)
    pub follow: Option<Follow>,
}

/// 一覧の中身(ダイアログの中で、行を消すたびに変わる)
struct Inner {
    entries: Vec<ManagerEntry>,
    removed: Vec<WinKey>,
}

/// ウィンドウの管理のダイアログの状態と、ダイアログが呼ぶ処理
pub(crate) struct ManagerState {
    origin: WinKey,
    names: NameStyle,
    inner: RefCell<Inner>,
}

impl ManagerState {
    /// `entries` は一覧の並び。`origin` は呼び出し元ウィンドウ
    pub(crate) fn new(entries: Vec<ManagerEntry>, origin: WinKey, names: NameStyle) -> Self {
        Self {
            origin,
            names,
            inner: RefCell::new(Inner {
                entries,
                removed: Vec::new(),
            }),
        }
    }

    /// 今の一覧の行と、最初に選ぶ行
    fn rows_and_selected(&self) -> (Vec<[String; 2]>, usize) {
        let infos: Vec<WinInfo> = self
            .inner
            .borrow()
            .entries
            .iter()
            .map(|e| e.info.clone())
            .collect();
        manager_rows(&infos, self.origin, &self.names)
    }

    /// 今の一覧の行
    fn rows(&self) -> Vec<[String; 2]> {
        self.rows_and_selected().0
    }

    /// 行 `row` を選んだときの、ボタン(閉じる・上書き保存)の使える・使えない
    pub(crate) fn enabled(&self, row: usize) -> Vec<bool> {
        let inner = self.inner.borrow();
        match inner.entries.get(row) {
            Some(e) => vec![true, save_enabled(e.info.view_mode, e.saving, e.loading)],
            None => vec![false, false],
        }
    }

    /// 押しても閉じないボタン(閉じる)が押された。行 `row` を、ダイアログの中で消すか、ダイアログを閉じるかを決める
    pub(crate) fn press(&self, action: u32, row: usize) -> PickListUpdate {
        let unchanged = |state: &Self| PickListUpdate {
            close: false,
            rows: state.rows(),
            selected: row,
            enabled: state.enabled(row),
            message: None,
        };
        if action != ACTION_CLOSE {
            return unchanged(self);
        }
        let mode = {
            let inner = self.inner.borrow();
            let Some(e) = inner.entries.get(row) else {
                return unchanged(self);
            };
            close_mode(
                e.info.key == self.origin,
                e.close_confirm,
                e.saving,
                e.loading,
            )
        };
        match mode {
            CloseMode::AfterDialog => PickListUpdate {
                close: true,
                rows: Vec::new(),
                selected: 0,
                enabled: Vec::new(),
                message: None,
            },
            CloseMode::InDialog => {
                {
                    let mut inner = self.inner.borrow_mut();
                    let entry = inner.entries.remove(row);
                    inner.removed.push(entry.info.key);
                }
                // 消した行の次の行(最後なら、ひとつ前の行)を選ぶ。一覧が空になったら、ダイアログが閉じる
                let rows = self.rows();
                let selected = row.min(rows.len().saturating_sub(1));
                PickListUpdate {
                    close: false,
                    rows,
                    selected,
                    enabled: self.enabled(selected),
                    message: None,
                }
            }
        }
    }

    /// ダイアログの指定(初期選択行は呼び出し元ウィンドウ)
    fn spec(&self) -> PickListDialogSpec {
        let (rows, selected) = self.rows_and_selected();
        PickListDialogSpec {
            title: tr(Id::WindowManagerTitle).to_string(),
            filter_label: tr(Id::CodePageFilterLabel).to_string(),
            columns: [
                tr(Id::WindowManagerColName).to_string(),
                tr(Id::WindowManagerColFolder).to_string(),
            ],
            rows,
            selected,
            ok_text: tr(Id::WindowManagerActivate).to_string(),
            cancel_text: tr(Id::DialogCancel).to_string(),
            buttons: vec![
                PickListButton {
                    text: tr(Id::WindowManagerClose).to_string(),
                    action: ACTION_CLOSE,
                    closes: false,
                },
                PickListButton {
                    text: tr(Id::WindowManagerSave).to_string(),
                    action: ACTION_SAVE,
                    closes: true,
                },
            ],
        }
    }

    /// ダイアログ終了後の結果。`outcome` はダイアログの結果(キャンセルは None)
    pub(crate) fn result(&self, outcome: Option<PickListOutcome>) -> ManagerResult {
        let inner = self.inner.borrow();
        let follow = outcome.and_then(|o| {
            let key = inner.entries.get(o.row)?.info.key;
            Some(match o.button {
                None => Follow::Activate(key),
                Some(ACTION_CLOSE) => Follow::Close(key),
                Some(ACTION_SAVE) => Follow::Save(key),
                Some(_) => return None,
            })
        });
        ManagerResult {
            removed: inner.removed.clone(),
            follow,
        }
    }
}

impl Win {
    /// ウィンドウ管理の一覧に出す、このウィンドウの情報。`group` はグループ化のとき、属するグループの番号
    pub(crate) fn manager_entry(&self, group: Option<usize>) -> ManagerEntry {
        let mut info = self.info();
        info.group = group;
        ManagerEntry {
            info,
            close_confirm: self.needs_close_confirm(),
            saving: self.saver.is_some(),
            loading: self.editor.doc.is_loading(),
        }
    }

    /// ウィンドウ管理ダイアログを出して、終了後の結果を返す(このウィンドウがオーナー)。
    /// `block_others` は、出す前に `true`、閉じたあとに `false` で呼ぶ(出している間、ほかのウィンドウを操作できなくするため)。
    /// モーダルのループを回すので、イベントの処理の中からは呼ばない
    pub(crate) fn window_manager_dialog(
        &mut self,
        state: &ManagerState,
        block_others: &mut dyn FnMut(bool),
    ) -> ManagerResult {
        let spec = state.spec();
        let handlers = PickListHandlers {
            press: &|action, row| state.press(action, row),
            enabled: &|row| state.enabled(row),
        };
        block_others(true);
        // 描き直しの合図が残ったままモーダルに入らない
        self.settle_for_modal();
        let answer = manual::with_dialog(HelpDialog::WindowManager, || {
            self.dlg_pick
                .show_pick_list_with(self.owner(), &spec, &handlers)
        });
        let outcome = match answer {
            Ok(outcome) => outcome,
            Err(e) => {
                self.notices.push(Notice::Error(e.to_string()));
                None
            }
        };
        block_others(false);
        self.restore_after_modal();
        self.paint_all();
        state.result(outcome)
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/winmanager/tests.rs"]
mod tests;
