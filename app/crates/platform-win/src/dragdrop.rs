//! ドラッグ&ドロップ(OLE)。ウィンドウに自前の `IDropTarget` を登録して文字列・ファイル・URL を受け取り、
//! `IDropSource`・`IDataObject` で烈風から文字列を提供する。
//!
//! ターゲットのコールバックは OLE から UI スレッドで呼ばれる。ウィンドウ状態は直接触らず、`DropEvent` コールバック
//! (app が `UserEvent` に包んで送信)で通知する。`DoDragDrop` はモーダルループを回すため、イベント処理中からは呼ばない。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;

use reppuu_lang::{Id, trf};
use reppuu_platform::{
    DragDrop, DragResult, DropEvent, DropKeys, DropPayload, NativeWindow, PlatformError, Result,
};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL,
    HGLOBAL, HWND, OLE_E_ADVISENOTSUPPORTED, POINT, POINTL, S_OK,
};
use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC,
    IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop, IDropSource,
    IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{
    MK_CONTROL, MK_LBUTTON, MK_RBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP, SHCreateStdEnumFmtEtc};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};
use windows::core::{BOOL, HRESULT, Ref, implement, w};

/// クリップボードの形式の番号(標準のもの)
const CF_TEXT: u16 = 1;
const CF_UNICODETEXT: u16 = 13;
const CF_HDROP: u16 = 15;

/// UI スレッドを OLE (STA) で初期化する。最初のウィンドウ作成前に 1 回だけ呼ぶ。ファイルダイアログ(COM)もこれに依存する
pub fn init_ole() {
    // SAFETY: UI スレッドでウィンドウ作成前に 1 回呼ぶ。失敗しても(初期化済みなど)継続可能
    let _ = unsafe { OleInitialize(None) };
}

/// ドラッグを始める距離(物理ピクセル。左右、上下)。OS の値
pub fn drag_threshold() -> (i32, i32) {
    // SAFETY: 引数は定数。システムの値を読むだけ
    unsafe {
        (
            GetSystemMetrics(SM_CXDRAG).max(1),
            GetSystemMetrics(SM_CYDRAG).max(1),
        )
    }
}

fn format_of(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn box_format() -> u16 {
    // SAFETY: 定数の名前を登録する(同じ名前なら同じ番号)
    unsafe { RegisterClipboardFormatW(w!("MSDEVColumnSelect")) as u16 }
}

fn url_format() -> u16 {
    // SAFETY: 定数の名前を登録する
    unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) as u16 }
}

/// イベント通知用コールバック
type EventFn = Box<dyn Fn(DropEvent)>;

/// ウィンドウごとの共有状態
struct Shared {
    hwnd: Cell<isize>,
    on_event: RefCell<Option<EventFn>>,
    accepting_text: Cell<bool>,
    /// 烈風からのドラッグ中(このウィンドウへのドロップは拒否する)
    own_drag: Cell<bool>,
    /// 烈風からのドラッグが同一ウィンドウへドロップされた際のクライアント座標とコピーフラグ(ドラッグ完了後に app へ返す)
    dropped_on_self: Cell<Option<(i32, i32, bool)>>,
    /// ドロップされたデータの種類(DragEnter で検査): 文字列・ファイル
    has_text: Cell<bool>,
    has_files: Cell<bool>,
    /// ドラッグ中に右ボタンが押されていたか(ドロップ時には既に離されているため記憶しておく)
    right_drag: Cell<bool>,
}

fn keys_of(flags: MODIFIERKEYS_FLAGS) -> DropKeys {
    DropKeys {
        ctrl: flags.0 & MK_CONTROL.0 != 0,
        shift: flags.0 & MK_SHIFT.0 != 0,
        right: flags.0 & MK_RBUTTON.0 != 0,
    }
}

impl Shared {
    /// 右ボタンドラッグかを補った修飾キー状態。ドロップ時には右ボタンフラグが落ちているため、
    /// 進入後に一度でも押されていたら右ボタンドラッグとみなす
    fn with_right(&self, mut keys: DropKeys) -> DropKeys {
        if keys.right {
            self.right_drag.set(true);
        }
        keys.right = self.right_drag.get();
        keys
    }

    fn send(&self, ev: DropEvent) {
        if let Some(f) = self.on_event.borrow().as_ref() {
            f(ev);
        }
    }

    /// スクリーン座標をクライアント座標へ変換する
    fn client(&self, pt: &POINTL) -> (i32, i32) {
        let mut p = POINT { x: pt.x, y: pt.y };
        let hwnd = HWND(self.hwnd.get() as *mut c_void);
        // SAFETY: 自ウィンドウ。変換失敗時はスクリーン座標のまま
        let _ = unsafe { ScreenToClient(hwnd, &raw mut p) };
        (p.x, p.y)
    }

    /// 受けるか。ファイルはいつも、文字列は受けてよいとき
    fn accepts(&self) -> bool {
        self.has_files.get() || (self.has_text.get() && self.accepting_text.get())
    }

    /// ドロップ効果を決定する。ファイルはコピー、文字列は Shift で移動(元テキスト削除)・それ以外はコピー。
    /// 烈風からのドラッグが同一ウィンドウへ戻った場合は、ウィンドウ内ドラッグと同様に Ctrl でコピー・それ以外は移動
    fn effect(&self, keys: DropKeys, allowed: DROPEFFECT) -> DROPEFFECT {
        if !self.accepts() {
            return DROPEFFECT_NONE;
        }
        let may = |e: DROPEFFECT| allowed.0 & e.0 != 0;
        if self.own_drag.get() {
            let (first, second) = if keys.ctrl {
                (DROPEFFECT_COPY, DROPEFFECT_MOVE)
            } else {
                (DROPEFFECT_MOVE, DROPEFFECT_COPY)
            };
            return if may(first) {
                first
            } else if may(second) {
                second
            } else {
                DROPEFFECT_NONE
            };
        }
        if self.has_files.get() {
            return if may(DROPEFFECT_COPY) {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        if keys.shift && may(DROPEFFECT_MOVE) {
            DROPEFFECT_MOVE
        } else if may(DROPEFFECT_COPY) {
            DROPEFFECT_COPY
        } else if may(DROPEFFECT_MOVE) {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_NONE
        }
    }

    /// 入ってきたデータの種類を調べる
    fn inspect(&self, data: &IDataObject) {
        // SAFETY: 渡された有効なデータオブジェクトに、形式を問い合わせるだけ
        let has = |cf: u16| unsafe { data.QueryGetData(&format_of(cf)) }.is_ok();
        self.has_files.set(has(CF_HDROP));
        self.has_text
            .set(has(CF_UNICODETEXT) || has(CF_TEXT) || has(url_format()));
    }
}

/// データから HGLOBAL の形式 `cf` を取り出して、`f` に渡す(ロックして)。無ければ None
fn with_hglobal<R>(
    data: &IDataObject,
    cf: u16,
    f: impl FnOnce(*const c_void, usize) -> R,
) -> Option<R> {
    let fmt = format_of(cf);
    // SAFETY: 渡された有効なデータオブジェクト。取り出した記憶域は、使い終えたら `ReleaseStgMedium` で返す
    unsafe {
        let mut medium = data.GetData(&raw const fmt).ok()?;
        let hg = medium.u.hGlobal;
        let out = if hg.is_invalid() {
            None
        } else {
            let p = GlobalLock(hg);
            if p.is_null() {
                None
            } else {
                let size = GlobalSize(hg);
                let r = f(p.cast_const(), size);
                let _ = GlobalUnlock(hg);
                Some(r)
            }
        };
        ReleaseStgMedium(&raw mut medium);
        out
    }
}

/// ドロップされた文字列(Unicode、無ければ URL、無ければ ANSI)
fn read_text(data: &IDataObject) -> Option<String> {
    let wide = |p: *const c_void, size: usize| {
        let units = size / 2;
        // SAFETY: ロックした記憶域の大きさ `size` バイトの範囲だけ読む
        let slice = unsafe { std::slice::from_raw_parts(p.cast::<u16>(), units) };
        let end = slice.iter().position(|&u| u == 0).unwrap_or(units);
        String::from_utf16_lossy(&slice[..end])
    };
    with_hglobal(data, CF_UNICODETEXT, wide)
        .or_else(|| with_hglobal(data, url_format(), wide))
        .or_else(|| {
            with_hglobal(data, CF_TEXT, |p, size| {
                // SAFETY: ロックした記憶域の大きさ `size` バイトの範囲だけ読む
                let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), size) };
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(size);
                decode_ansi(&bytes[..end])
            })
        })
}

/// OS の既定の文字コード(ANSI)の文字列を Unicode にする
fn decode_ansi(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    // SAFETY: 入力は `bytes`。出力の大きさは、1 回目の呼び出しで求めたもの
    unsafe {
        let n = MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize];
        let got = MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut buf),
        );
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

/// ドロップされたファイル・フォルダー(ドロップされた順)
fn read_files(data: &IDataObject) -> Option<Vec<PathBuf>> {
    let fmt = format_of(CF_HDROP);
    // SAFETY: 渡された有効なデータオブジェクト。ハンドルは `ReleaseStgMedium` までの間だけ使う
    unsafe {
        let mut medium = data.GetData(&raw const fmt).ok()?;
        let hdrop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(
                &buf[..got.min(len)],
            )));
        }
        ReleaseStgMedium(&raw mut medium);
        Some(out)
    }
}

#[implement(IDropTarget)]
struct Target {
    shared: Rc<Shared>,
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let s = &self.shared;
        if let Some(data) = pdataobj.as_ref() {
            s.inspect(data);
        } else {
            s.has_files.set(false);
            s.has_text.set(false);
        }
        s.right_drag.set(false);
        self.DragOver(grfkeystate, pt, pdweffect)
    }

    fn DragOver(
        &self,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let s = &self.shared;
        let keys = s.with_right(keys_of(grfkeystate));
        // SAFETY: OLE が渡す、書き込める効果の欄
        let allowed = unsafe { *pdweffect };
        let effect = s.effect(keys, allowed);
        // SAFETY: 同上
        unsafe { *pdweffect = effect };
        // 烈風からのドラッグ中はモーダルループ内でウィンドウ状態に触れないため通知しない
        if effect != DROPEFFECT_NONE && !s.own_drag.get() {
            let (x, y) = s.client(pt);
            s.send(DropEvent::Over { x, y, keys });
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.shared.right_drag.set(false);
        if !self.shared.own_drag.get() {
            self.shared.send(DropEvent::Leave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let s = &self.shared;
        let keys = s.with_right(keys_of(grfkeystate));
        s.right_drag.set(false);
        let Some(data) = pdataobj.as_ref() else {
            // SAFETY: OLE が渡す、書き込める効果の欄
            unsafe { *pdweffect = DROPEFFECT_NONE };
            return Ok(());
        };
        s.inspect(data);
        // SAFETY: OLE が渡す、書き込める効果の欄
        let allowed = unsafe { *pdweffect };
        let effect = s.effect(keys, allowed);
        // 烈風から開始したドラッグが同一ウィンドウにドロップされた: テキストは読まず、座標とコピーフラグのみ記録する(完了後に app へ返す)
        if s.own_drag.get() {
            if effect != DROPEFFECT_NONE {
                let (x, y) = s.client(pt);
                s.dropped_on_self
                    .set(Some((x, y, effect == DROPEFFECT_COPY)));
            }
            // SAFETY: 同上
            unsafe { *pdweffect = effect };
            return Ok(());
        }
        let payload = if effect == DROPEFFECT_NONE {
            None
        } else if s.has_files.get() {
            read_files(data).map(DropPayload::Files)
        } else {
            read_text(data).map(|text| DropPayload::Text {
                text,
                // SAFETY: 渡された有効なデータオブジェクトに、形式を問い合わせるだけ
                boxed: unsafe { data.QueryGetData(&format_of(box_format())) }.is_ok(),
            })
        };
        let effect = if payload.is_some() {
            effect
        } else {
            DROPEFFECT_NONE
        };
        // SAFETY: 同上
        unsafe { *pdweffect = effect };
        if let Some(payload) = payload {
            let (x, y) = s.client(pt);
            s.send(DropEvent::Drop {
                x,
                y,
                keys,
                payload,
            });
        } else {
            s.send(DropEvent::Leave);
        }
        Ok(())
    }
}

/// ドラッグソース: Esc または右ボタンでキャンセル、左ボタンを離したらドロップ
#[implement(IDropSource)]
struct Source;

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() || grfkeystate.0 & MK_RBUTTON.0 != 0 {
            DRAGDROP_S_CANCEL
        } else if grfkeystate.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// 渡す文字列を持つデータオブジェクト(Unicode の文字列と、矩形なら矩形の印)
#[implement(IDataObject)]
struct TextData {
    text: Vec<u16>,
    boxed: bool,
}

impl TextData {
    fn supports(&self, f: &FORMATETC) -> bool {
        f.tymed & TYMED_HGLOBAL.0 as u32 != 0
            && (f.cfFormat == CF_UNICODETEXT || (self.boxed && f.cfFormat == box_format()))
    }
}

/// 移動可能な HGLOBAL 領域へ `bytes` をコピーする
fn global_of(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    // SAFETY: 確保した記憶域をロックして、大きさ `bytes.len()` ちょうどを書く
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let p = GlobalLock(hg);
        if p.is_null() {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hg);
        Ok(hg)
    }
}

#[allow(non_snake_case)]
impl IDataObject_Impl for TextData_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        // SAFETY: OLE が渡す有効な形式
        let f = unsafe { &*pformatetcin };
        if !self.supports(f) {
            return Err(windows::core::Error::from(DV_E_FORMATETC));
        }
        let hg = if f.cfFormat == CF_UNICODETEXT {
            let bytes: Vec<u8> = self
                .text
                .iter()
                .chain(std::iter::once(&0u16))
                .flat_map(|u| u.to_le_bytes())
                .collect();
            global_of(&bytes)?
        } else {
            global_of(&[0u8])?
        };
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hg },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        // SAFETY: OLE が渡す有効な形式
        if self.supports(unsafe { &*pformatetc }) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }

    fn SetData(
        &self,
        _: *const FORMATETC,
        _: *const STGMEDIUM,
        _: BOOL,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        // DATADIR_GET = 1 だけ
        if dwdirection != 1 {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        let mut formats = vec![format_of(CF_UNICODETEXT)];
        if self.boxed {
            formats.push(format_of(box_format()));
        }
        // SAFETY: 形式の並びは呼び出しの間だけ使う(列挙子がコピーする)
        unsafe { SHCreateStdEnumFmtEtc(&formats) }
    }

    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }
}

pub struct WinDragDrop {
    shared: Rc<Shared>,
    /// 登録済みのドロップターゲット(解除時に使用)
    target: RefCell<Option<IDropTarget>>,
}

impl WinDragDrop {
    pub fn new() -> Self {
        Self {
            shared: Rc::new(Shared {
                hwnd: Cell::new(0),
                on_event: RefCell::new(None),
                accepting_text: Cell::new(true),
                own_drag: Cell::new(false),
                dropped_on_self: Cell::new(None),
                has_text: Cell::new(false),
                has_files: Cell::new(false),
                right_drag: Cell::new(false),
            }),
            target: RefCell::new(None),
        }
    }
}

impl Default for WinDragDrop {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WinDragDrop {
    fn drop(&mut self) {
        if self.target.borrow().is_some() {
            let hwnd = HWND(self.shared.hwnd.get() as *mut c_void);
            // SAFETY: 登録したウィンドウから解除する(ウィンドウが既に破棄されていれば失敗するだけ)
            let _ = unsafe { RevokeDragDrop(hwnd) };
        }
    }
}

impl DragDrop for WinDragDrop {
    fn attach(&self, window: NativeWindow, on_event: Box<dyn Fn(DropEvent)>) -> Result<()> {
        let hwnd = HWND(window.0 as *mut c_void);
        self.shared.hwnd.set(window.0);
        *self.shared.on_event.borrow_mut() = Some(on_event);
        let target: IDropTarget = Target {
            shared: self.shared.clone(),
        }
        .into();
        // SAFETY: 自ウィンドウ(UI スレッドで作成)。成功時は OLE がターゲットの参照を保持する
        unsafe { RegisterDragDrop(hwnd, &target) }
            .map_err(|e| PlatformError(trf(Id::ErrDropTarget, &[&e.to_string()])))?;
        *self.target.borrow_mut() = Some(target);
        Ok(())
    }

    fn set_accepting_text(&self, accepting: bool) {
        self.shared.accepting_text.set(accepting);
    }

    fn drag_text(&self, text: &str, boxed: bool, allow_move: bool) -> DragResult {
        let data: IDataObject = TextData {
            text: text.encode_utf16().collect(),
            boxed,
        }
        .into();
        let source: IDropSource = Source.into();
        let ok = if allow_move {
            DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)
        } else {
            DROPEFFECT_COPY
        };
        let mut effect = DROPEFFECT_NONE;
        self.shared.own_drag.set(true);
        self.shared.dropped_on_self.set(None);
        // SAFETY: 有効なデータオブジェクトとソース。ドロップまたはキャンセルまでブロックする(モーダルループ)
        let hr = unsafe { DoDragDrop(&data, &source, ok, &raw mut effect) };
        self.shared.own_drag.set(false);
        // 同一ウィンドウにドロップされた場合は、ウィンドウ内ドラッグと同様に app が処理する(元テキスト削除も app 側で決定)
        if let Some((x, y, copy)) = self.shared.dropped_on_self.take() {
            return DragResult::DroppedOnSelf { x, y, copy };
        }
        if hr == DRAGDROP_S_DROP {
            if effect == DROPEFFECT_MOVE {
                DragResult::Moved
            } else if effect == DROPEFFECT_COPY {
                DragResult::Copied
            } else {
                DragResult::Cancelled
            }
        } else {
            DragResult::Cancelled
        }
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/dragdrop/tests.rs"]
mod tests;
