//! ファイルダイアログ(開く、名前を付けて保存)。Windows Vista 以降の新しい形式(`IFileOpenDialog` /
//! `IFileSaveDialog`)を使う。
//!
//! COM の初期化は行わない: UI スレッドは最初のウィンドウ作成前に app が `init_ole`(`OleInitialize`、STA)を済ませている
//! (ドラッグ&ドロップターゲットを自前実装したため、winit には依存しない)。ここで `CoInitializeEx` を呼ぶと、S_FALSE に対応する `CoUninitialize` や
//! RPC_E_CHANGED_MODE の処理が必要になるため呼ばない。未初期化の場合は `CoCreateInstance` の失敗を返す。
//! モーダルループを回すため、winit のイベント処理中からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::ffi::OsString;
use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_lang::{Id, tr};
use reppuu_platform::{
    CheckRule, DialogExtra, DialogOutcome, DialogOutcomes, DialogSpec, ExtraValue, FileDialog,
    NativeWindow, PlatformError, Result,
};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    CDCS_ENABLEDVISIBLE, CDCS_VISIBLE, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
    FDEOR_DEFAULT, FDESVR_DEFAULT, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileDialogControlEvents,
    IFileDialogControlEvents_Impl, IFileDialogCustomize, IFileDialogEvents, IFileDialogEvents_Impl,
    IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{BOOL, HRESULT, Interface, PCWSTR, Ref, implement};

use crate::wide::{path_wide, to_wide};

pub struct WinFileDialog;

fn err(what: &str, e: &windows::core::Error) -> PlatformError {
    PlatformError(format!("{what}: {}", e.message()))
}

/// ERROR_CANCELLED(ユーザーが取り消した)か
fn is_cancelled(e: &windows::core::Error) -> bool {
    e.code() == HRESULT::from_win32(ERROR_CANCELLED.0)
}

/// 共通の設定(題、種類、最初のフォルダ)と、`spec` の指定を反映する
fn configure(dlg: &IFileDialog, spec: &DialogSpec, options: FILEOPENDIALOGOPTIONS) -> Result<()> {
    // SAFETY: dlg は有効な COM オブジェクト。渡す文字列は、呼び出しの間だけ有効(ダイアログがコピーする)
    unsafe {
        let current = dlg
            .GetOptions()
            .map_err(|e| err(tr(Id::ErrFileDialogGetOptions), &e))?;
        dlg.SetOptions(current | options | FOS_FORCEFILESYSTEM)
            .map_err(|e| err(tr(Id::ErrFileDialogSetOptions), &e))?;
        let title = to_wide(&spec.title);
        dlg.SetTitle(PCWSTR(title.as_ptr()))
            .map_err(|e| err(tr(Id::ErrFileDialogSetTitle), &e))?;
        if !spec.filters.is_empty() {
            let wide: Vec<(Vec<u16>, Vec<u16>)> = spec
                .filters
                .iter()
                .map(|f| (to_wide(&f.name), to_wide(&f.pattern)))
                .collect();
            let specs: Vec<COMDLG_FILTERSPEC> = wide
                .iter()
                .map(|(n, p)| COMDLG_FILTERSPEC {
                    pszName: PCWSTR(n.as_ptr()),
                    pszSpec: PCWSTR(p.as_ptr()),
                })
                .collect();
            dlg.SetFileTypes(&specs)
                .map_err(|e| err(tr(Id::ErrFileDialogSetTypes), &e))?;
            // 1 から数える。先頭を既定にする
            dlg.SetFileTypeIndex(1)
                .map_err(|e| err(tr(Id::ErrFileDialogSelectType), &e))?;
        }
        if let Some(folder) = &spec.folder {
            let w = path_wide(folder);
            // フォルダを作れなかったら(消えているなど)、OS の既定に任せる
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None)
            {
                let _ = dlg.SetFolder(&item);
            }
        }
    }
    Ok(())
}

/// 項目のファイルシステムのパス
fn item_path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: GetDisplayName が返す文字列は CoTaskMemFree で解放する
    unsafe {
        let name = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| err(tr(Id::ErrFileDialogGetPath), &e))?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.as_ptr() as *const c_void));
        Ok(path)
    }
}

/// 選ばれた項目のファイルシステムのパス
fn result_path(dlg: &IFileDialog) -> Result<PathBuf> {
    // SAFETY: dlg は有効な COM オブジェクト
    let item = unsafe { dlg.GetResult() }.map_err(|e| err(tr(Id::ErrFileDialogGetResult), &e))?;
    item_path(&item)
}

/// 複数選んだときの、選ばれた項目すべてのファイルシステムのパス(ダイアログが返した順)
fn result_paths(dlg: &IFileOpenDialog) -> Result<Vec<PathBuf>> {
    // SAFETY: dlg は有効な COM オブジェクト。位置は項目の数の範囲
    unsafe {
        let items = dlg
            .GetResults()
            .map_err(|e| err(tr(Id::ErrFileDialogGetResult), &e))?;
        let count = items
            .GetCount()
            .map_err(|e| err(tr(Id::ErrFileDialogGetResultCount), &e))?;
        (0..count)
            .map(|i| {
                let item = items
                    .GetItemAt(i)
                    .map_err(|e| err(tr(Id::ErrFileDialogGetResultItem), &e))?;
                item_path(&item)
            })
            .collect()
    }
}

fn show(dlg: &IFileDialog, owner: NativeWindow, wired: Wired) -> Result<bool> {
    // 一覧に連動するチェックや、最近のファイル・フォルダーの一覧があれば、通知を受ける。閉じたら受け取りをやめる
    let cookie = if wired.links.is_empty() && wired.picks.is_empty() {
        None
    } else {
        let events: IFileDialogEvents = DialogEvents {
            links: wired.links,
            picks: wired.picks,
        }
        .into();
        // SAFETY: dlg は有効な COM オブジェクト。events は Advise が参照を持つ
        Some(unsafe { dlg.Advise(&events) }.map_err(|e| err(tr(Id::ErrFileDialogEvents), &e))?)
    };
    // SAFETY: owner は自分のウィンドウのハンドル
    let shown = unsafe { dlg.Show(Some(HWND(owner.0 as *mut c_void))) };
    if let Some(c) = cookie {
        // SAFETY: Advise で得た値
        let _ = unsafe { dlg.Unadvise(c) };
    }
    match shown {
        Ok(()) => Ok(true),
        Err(e) if is_cancelled(&e) => Ok(false),
        Err(e) => Err(err(tr(Id::ErrFileDialogShow), &e)),
    }
}

/// 追加項目の ID の始まり。項目 i の ID は `EXTRA_ID_BASE + i`、一覧内の選択肢の ID は 0 から
pub(crate) const EXTRA_ID_BASE: u32 = 1000;
/// 一覧を囲む視覚的なグループ(題の文字を出す)の ID の始まり。古い形式では、一覧の題の文字(スタティック)の ID
pub(crate) const GROUP_ID_BASE: u32 = 2000;

/// 古い形式のダイアログを使うか(プロセス全体の切り替え。既定は新しい形式)
static CLASSIC: AtomicBool = AtomicBool::new(false);

/// ファイルダイアログを古い形式にする・新しい形式に戻す(アプリが起動時と設定を当てるときに呼ぶ)
pub fn set_classic_dialog(classic: bool) {
    CLASSIC.store(classic, Ordering::Relaxed);
}

/// いま古い形式を使う設定か
pub(crate) fn is_classic_dialog() -> bool {
    CLASSIC.load(Ordering::Relaxed)
}

/// 一覧の選択に連動するチェックボックス(`CheckLink`)。ダイアログ内の ID に変換したもの
pub(crate) struct LinkedCheck {
    pub(crate) choice_id: u32,
    pub(crate) check_id: u32,
    /// 一覧の最初の選択と、そのときのチェック
    pub(crate) initial_option: usize,
    initial_checked: bool,
    rules: Vec<CheckRule>,
}

impl LinkedCheck {
    /// 追加項目 `index`(チェックボックス)の連動規則から生成する。連動先が一覧でなければ None
    fn from_extra(extras: &[DialogExtra], index: usize) -> Option<Self> {
        let DialogExtra::Check {
            checked,
            link: Some(link),
            ..
        } = extras.get(index)?
        else {
            return None;
        };
        let Some(DialogExtra::Choice { selected, .. }) = extras.get(link.choice) else {
            return None;
        };
        Some(Self {
            choice_id: EXTRA_ID_BASE + link.choice as u32,
            check_id: EXTRA_ID_BASE + index as u32,
            initial_option: *selected,
            initial_checked: *checked,
            rules: link.rules.clone(),
        })
    }

    /// 一覧で `option` を選んだときの (チェックを使えるか, チェックの状態)
    pub(crate) fn state_for(&self, option: usize) -> (bool, bool) {
        let rule = self.rules.get(option).copied().unwrap_or(CheckRule {
            enabled: false,
            default: false,
        });
        if !rule.enabled {
            return (false, false);
        }
        let checked = if option == self.initial_option {
            self.initial_checked
        } else {
            rule.default
        };
        (true, checked)
    }

    /// チェックボックスの有効状態とチェック状態をダイアログへ反映する
    fn apply(&self, cust: &IFileDialogCustomize, option: usize) -> windows::core::Result<()> {
        let (enabled, checked) = self.state_for(option);
        // SAFETY: cust は有効な COM オブジェクト
        unsafe {
            cust.SetControlState(
                self.check_id,
                if enabled {
                    CDCS_ENABLEDVISIBLE
                } else {
                    CDCS_VISIBLE
                },
            )?;
            cust.SetCheckButtonState(self.check_id, checked)
        }
    }
}

/// 最近のファイル・フォルダーの一覧(`DialogExtra::PickFile`・`PickFolder`)。ダイアログの中の ID に直したもの
pub(crate) struct PickList {
    pub(crate) ctl_id: u32,
    /// フォルダーの一覧か(false ならファイルの一覧)
    pub(crate) folder: bool,
    /// 選択肢の番号(0 から)に対応するパス
    pub(crate) options: Vec<String>,
}

impl PickList {
    /// 追加項目 `index` が最近のファイル・フォルダー一覧ならその設定を返す
    fn from_extra(extras: &[DialogExtra], index: usize) -> Option<Self> {
        let (DialogExtra::PickFile { options, .. } | DialogExtra::PickFolder { options, .. }) =
            extras.get(index)?
        else {
            return None;
        };
        Some(Self {
            ctl_id: EXTRA_ID_BASE + index as u32,
            folder: matches!(extras[index], DialogExtra::PickFolder { .. }),
            options: options.clone(),
        })
    }

    /// 一覧で `option` を選んだ。ファイルならファイル名の欄にパスを入れ、フォルダーならダイアログをそこへ移す
    /// (パスが無い・移せないときは、何もしない)
    fn apply(&self, cust: &IFileDialogCustomize, option: usize) {
        let Some(path) = self.options.get(option) else {
            return;
        };
        let Ok(dlg) = cust.cast::<IFileDialog>() else {
            return;
        };
        let w = to_wide(path);
        // SAFETY: dlg は有効な COM オブジェクト。文字列は NUL 終端で、呼び出しの間だけ有効(ダイアログがコピーする)
        unsafe {
            if self.folder {
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None)
                {
                    let _ = dlg.SetFolder(&item);
                }
            } else {
                let _ = dlg.SetFileName(PCWSTR(w.as_ptr()));
            }
        }
    }
}

/// 追加項目のうち、ダイアログの通知を受けて動作するもの
#[derive(Default)]
pub(crate) struct Wired {
    pub(crate) links: Vec<LinkedCheck>,
    pub(crate) picks: Vec<PickList>,
}

impl Wired {
    /// 追加の項目から、通知を受けて動かすもの(一覧に連動するチェック・最近の一覧)を取り出す。
    /// 新しい形式と古い形式で共有する
    pub(crate) fn from_extras(extras: &[DialogExtra]) -> Self {
        Self {
            links: (0..extras.len())
                .filter_map(|i| LinkedCheck::from_extra(extras, i))
                .collect(),
            picks: (0..extras.len())
                .filter_map(|i| PickList::from_extra(extras, i))
                .collect(),
        }
    }
}

/// ダイアログの通知を受ける。一覧の選択が変わったとき、連動するチェックを直す・最近のファイル/フォルダーを入れる
/// (`IFileDialogControlEvents`。ダイアログは、`IFileDialogEvents` として渡したものに問い合わせて使う)
#[implement(IFileDialogEvents, IFileDialogControlEvents)]
struct DialogEvents {
    links: Vec<LinkedCheck>,
    picks: Vec<PickList>,
}

impl IFileDialogEvents_Impl for DialogEvents_Impl {
    fn OnFileOk(&self, _pfd: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        _pfd: Ref<IFileDialog>,
        _psifolder: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _pfd: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _pfd: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _pfd: Ref<IFileDialog>,
        _psi: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _pfd: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _pfd: Ref<IFileDialog>,
        _psi: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}

impl IFileDialogControlEvents_Impl for DialogEvents_Impl {
    fn OnItemSelected(
        &self,
        pfdc: Ref<IFileDialogCustomize>,
        dwidctl: u32,
        dwiditem: u32,
    ) -> windows::core::Result<()> {
        let Some(cust) = pfdc.as_ref() else {
            return Ok(());
        };
        for link in self.links.iter().filter(|l| l.choice_id == dwidctl) {
            link.apply(cust, dwiditem as usize)?;
        }
        for pick in self.picks.iter().filter(|p| p.ctl_id == dwidctl) {
            pick.apply(cust, dwiditem as usize);
        }
        Ok(())
    }
    fn OnButtonClicked(
        &self,
        _pfdc: Ref<IFileDialogCustomize>,
        _dwidctl: u32,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnCheckButtonToggled(
        &self,
        _pfdc: Ref<IFileDialogCustomize>,
        _dwidctl: u32,
        _bchecked: BOOL,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnControlActivating(
        &self,
        _pfdc: Ref<IFileDialogCustomize>,
        _dwidctl: u32,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// 追加項目(`DialogSpec::extras`)をダイアログに追加する(`IFileDialogCustomize`)。
/// 一覧はラベル付きのビジュアルグループ内にコンボボックスとして配置する。
/// 通知を受けて動作する項目(連動チェックの規則、最近のファイル・フォルダー一覧)を返す(`show` で使用)
fn add_extras(dlg: &IFileDialog, extras: &[DialogExtra]) -> Result<Wired> {
    let wired = Wired::from_extras(extras);
    if extras.is_empty() {
        return Ok(wired);
    }
    let cust: IFileDialogCustomize = dlg
        .cast()
        .map_err(|e| err(tr(Id::ErrFileDialogCustomize), &e))?;
    // SAFETY: cust は有効な COM オブジェクト。文字列は NUL 終端で、呼び出しの間だけ有効(ダイアログがコピーする)
    unsafe {
        for (i, extra) in extras.iter().enumerate() {
            let id = EXTRA_ID_BASE + i as u32;
            match extra {
                DialogExtra::Choice {
                    label,
                    options,
                    selected,
                } => {
                    let label = to_wide(label);
                    cust.StartVisualGroup(GROUP_ID_BASE + i as u32, PCWSTR(label.as_ptr()))
                        .map_err(|e| err(tr(Id::ErrFileDialogAddLabel), &e))?;
                    cust.AddComboBox(id)
                        .map_err(|e| err(tr(Id::ErrFileDialogAddList), &e))?;
                    for (k, option) in options.iter().enumerate() {
                        let w = to_wide(option);
                        cust.AddControlItem(id, k as u32, PCWSTR(w.as_ptr()))
                            .map_err(|e| err(tr(Id::ErrFileDialogAddListItem), &e))?;
                    }
                    cust.SetSelectedControlItem(id, *selected as u32)
                        .map_err(|e| err(tr(Id::ErrFileDialogSetListSelection), &e))?;
                    cust.EndVisualGroup()
                        .map_err(|e| err(tr(Id::ErrFileDialogEndLabel), &e))?;
                }
                DialogExtra::Check { label, checked, .. } => {
                    let label = to_wide(label);
                    cust.AddCheckButton(id, PCWSTR(label.as_ptr()), *checked)
                        .map_err(|e| err(tr(Id::ErrFileDialogAddCheck), &e))?;
                }
                DialogExtra::PickFile { label, options }
                | DialogExtra::PickFolder { label, options } => {
                    // 最初は何も選ばない(選んだときに、ファイル名・フォルダーをダイアログに入れる)
                    let label = to_wide(label);
                    cust.StartVisualGroup(GROUP_ID_BASE + i as u32, PCWSTR(label.as_ptr()))
                        .map_err(|e| err(tr(Id::ErrFileDialogAddLabel), &e))?;
                    cust.AddComboBox(id)
                        .map_err(|e| err(tr(Id::ErrFileDialogAddList), &e))?;
                    for (k, option) in options.iter().enumerate() {
                        let w = to_wide(option);
                        cust.AddControlItem(id, k as u32, PCWSTR(w.as_ptr()))
                            .map_err(|e| err(tr(Id::ErrFileDialogAddListItem), &e))?;
                    }
                    cust.EndVisualGroup()
                        .map_err(|e| err(tr(Id::ErrFileDialogEndLabel), &e))?;
                }
            }
        }
        // 一覧に連動するチェックは、最初の選択に合わせた状態にする
        for link in &wired.links {
            link.apply(&cust, link.initial_option)
                .map_err(|e| err(tr(Id::ErrFileDialogSetCheck), &e))?;
        }
    }
    Ok(wired)
}

/// ダイアログが閉じた後に、追加の項目の結果を読む
fn read_extras(dlg: &IFileDialog, extras: &[DialogExtra]) -> Result<Vec<ExtraValue>> {
    if extras.is_empty() {
        return Ok(Vec::new());
    }
    let cust: IFileDialogCustomize = dlg
        .cast()
        .map_err(|e| err(tr(Id::ErrFileDialogReadControls), &e))?;
    let mut out = Vec::with_capacity(extras.len());
    // SAFETY: cust は有効な COM オブジェクト
    unsafe {
        for (i, extra) in extras.iter().enumerate() {
            let id = EXTRA_ID_BASE + i as u32;
            out.push(match extra {
                DialogExtra::Choice { .. } => ExtraValue::Choice(
                    cust.GetSelectedControlItem(id)
                        .map_err(|e| err(tr(Id::ErrFileDialogReadListSelection), &e))?
                        as usize,
                ),
                DialogExtra::Check { .. } => ExtraValue::Check(
                    cust.GetCheckButtonState(id)
                        .map_err(|e| err(tr(Id::ErrFileDialogReadCheck), &e))?
                        .as_bool(),
                ),
                DialogExtra::PickFile { .. } | DialogExtra::PickFolder { .. } => ExtraValue::Unused,
            });
        }
    }
    Ok(out)
}

fn outcome(dlg: &IFileDialog, spec: &DialogSpec) -> Result<DialogOutcome> {
    Ok(DialogOutcome {
        path: result_path(dlg)?,
        extras: read_extras(dlg, &spec.extras)?,
    })
}

impl FileDialog for WinFileDialog {
    fn open_files_with(
        &self,
        owner: NativeWindow,
        spec: &DialogSpec,
    ) -> Result<Option<DialogOutcomes>> {
        if is_classic_dialog() {
            return crate::dialog_classic::open_files(owner, spec);
        }
        // SAFETY: COM は winit が STA で初期化済み(上の説明)
        let dlg: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| err(tr(Id::ErrFileDialogCreate), &e))?;
        let base: IFileDialog = dlg
            .cast()
            .map_err(|e| err(tr(Id::ErrFileDialogQuery), &e))?;
        // 複数選べる(選んだファイルすべては、`GetResults` で読む)
        configure(
            &base,
            spec,
            FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_ALLOWMULTISELECT,
        )?;
        let links = add_extras(&base, &spec.extras)?;
        if !show(&base, owner, links)? {
            return Ok(None);
        }
        Ok(Some(DialogOutcomes {
            paths: result_paths(&dlg)?,
            extras: read_extras(&base, &spec.extras)?,
        }))
    }

    fn pick_folder(&self, owner: NativeWindow, spec: &DialogSpec) -> Result<Option<PathBuf>> {
        // SAFETY: COM は winit が STA で初期化済み(上の説明)
        let dlg: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| err(tr(Id::ErrFileDialogCreate), &e))?;
        let base: IFileDialog = dlg
            .cast()
            .map_err(|e| err(tr(Id::ErrFileDialogQuery), &e))?;
        // フォルダーを選ぶ形(ファイルの種類の欄は出ない)
        configure(
            &base,
            spec,
            FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        )?;
        let wired = add_extras(&base, &[])?;
        if !show(&base, owner, wired)? {
            return Ok(None);
        }
        result_path(&base).map(Some)
    }

    fn save_file_with(
        &self,
        owner: NativeWindow,
        spec: &DialogSpec,
    ) -> Result<Option<DialogOutcome>> {
        if is_classic_dialog() {
            return crate::dialog_classic::save_file(owner, spec);
        }
        // SAFETY: 同上
        let dlg: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| err(tr(Id::ErrFileDialogCreate), &e))?;
        let base: IFileDialog = dlg.into();
        configure(
            &base,
            spec,
            FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        )?;
        let links = add_extras(&base, &spec.extras)?;
        // SAFETY: base は有効な COM オブジェクト。文字列はダイアログがコピーする
        unsafe {
            if let Some(name) = &spec.file_name {
                let w = to_wide(name);
                base.SetFileName(PCWSTR(w.as_ptr()))
                    .map_err(|e| err(tr(Id::ErrFileDialogSetName), &e))?;
            }
            if let Some(ext) = &spec.default_ext {
                let w = to_wide(ext);
                base.SetDefaultExtension(PCWSTR(w.as_ptr()))
                    .map_err(|e| err(tr(Id::ErrFileDialogSetDefaultExt), &e))?;
            }
        }
        if !show(&base, owner, links)? {
            return Ok(None);
        }
        outcome(&base, spec).map(Some)
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/dialog/tests.rs"]
mod tests;
