//! OS 標準のポップアップメニュー(`TrackPopupMenu`)。
//!
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(メッセージボックスと同様、
//! app の `Notice` 経由で `about_to_wait` にて表示する)。
//! サブメニュー(`PopupItem::children`)も構築できる。選択項目番号は `popup_flatten` 順(深さ優先)の添字。

use std::ffi::c_void;

use reppuu_lang::{Id, tr};
use reppuu_platform::{NativeWindow, PlatformError, PopupItem, PopupMenu, Result, popup_flatten};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, HMENU, MENU_ITEM_FLAGS, MENUITEMINFOW, MF_CHECKED, MF_GRAYED, MIIM_BITMAP,
    PostMessageW, SetForegroundWindow, SetMenuItemInfoW, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};

use crate::darkmenu;
use crate::menuicon;

pub struct WinPopupMenu;

fn err(what: &str, e: &windows::core::Error) -> PlatformError {
    PlatformError(format!("{what}: {}", e.message()))
}

/// 項目の状態フラグ(チェック・無効)
fn state_flags(item: &PopupItem) -> MENU_ITEM_FLAGS {
    let mut flags = MENU_ITEM_FLAGS(0);
    if item.checked {
        flags |= MF_CHECKED;
    }
    if !item.enabled {
        flags |= MF_GRAYED;
    }
    flags
}

/// `menu` に `items` を追加する。項目 ID は `next` から連番で採番する(サブメニュー親項目も 1 と数え、続けて子項目を採番。
/// `popup_flatten` の並びと一致)。コマンド ID は 1 始まり(TrackPopupMenu の戻り値 0 は未選択)
///
/// # Safety
/// `menu` は有効なメニューのハンドル
unsafe fn append_items(menu: HMENU, items: &[PopupItem], next: &mut usize) -> Result<()> {
    for item in items {
        *next += 1;
        let id = *next;
        if item.separator {
            // SAFETY: 区切りは文字列を取らない
            unsafe { darkmenu::append_separator(menu) }
                .map_err(|e| err(tr(Id::ErrPopupAddSeparator), &e))?;
            continue;
        }
        match &item.children {
            None => {
                // SAFETY: 文字列は呼び出しの間だけ有効(複製される)
                unsafe { darkmenu::append_item(menu, state_flags(item), id, &item.label) }
                    .map_err(|e| err(tr(Id::ErrPopupAddItem), &e))?;
                if let Some(icon) = &item.icon {
                    // ダークは描画時に ID から引き、ライトは項目にビットマップを設定する
                    menuicon::set_popup_icon(id as u32, icon.clone());
                    if !crate::darkui::is_dark() {
                        let bitmap = menuicon::bitmap_for(icon, !item.enabled).unwrap_or_default();
                        let info = MENUITEMINFOW {
                            cbSize: size_of::<MENUITEMINFOW>() as u32,
                            fMask: MIIM_BITMAP,
                            hbmpItem: bitmap,
                            ..Default::default()
                        };
                        // SAFETY: menu は有効なメニュー。項目は ID で指定する
                        let _ =
                            unsafe { SetMenuItemInfoW(menu, id as u32, false, &raw const info) };
                    }
                }
            }
            Some(children) => {
                // SAFETY: 作成したハンドルは追加成功で親の所有になり、失敗時はここで破棄する
                unsafe {
                    let sub = CreatePopupMenu().map_err(|e| err(tr(Id::ErrPopupCreate), &e))?;
                    if let Err(e) = append_items(sub, children, next) {
                        darkmenu::destroy_menu(sub);
                        return Err(e);
                    }
                    if let Err(e) =
                        darkmenu::append_submenu(menu, sub, state_flags(item), &item.label, false)
                    {
                        darkmenu::destroy_menu(sub);
                        return Err(err(tr(Id::ErrPopupAddItem), &e));
                    }
                }
            }
        }
    }
    Ok(())
}

/// `items` のメニューを、`owner`(メニュー通知の宛先ウィンドウ)の下で画面座標 `at` に表示する。
/// アイコンサイズは `dpi` で決定する。選択項目番号(`popup_flatten` の添字)を返し、未選択時は None。
/// モーダルループを回す。ウィンドウのメニューもタスクトレイのメニューもこの関数で表示する
pub(crate) fn track_popup(
    owner: HWND,
    dpi: u32,
    items: &[PopupItem],
    at: POINT,
) -> Result<Option<usize>> {
    // SAFETY: メニューハンドルはこの関数内で作成・破棄する(サブメニューは親と一緒に破棄される)。
    // 文字列は NUL 終端で呼び出しの間だけ有効(AppendMenuW が複製する)。owner は自プロセスのウィンドウ
    unsafe {
        let menu = CreatePopupMenu().map_err(|e| err(tr(Id::ErrPopupCreate), &e))?;
        let result = (|| {
            // アイコンサイズは表示位置の DPI で決定する
            menuicon::set_dpi(dpi);
            menuicon::clear_popup_icons();
            append_items(menu, items, &mut 0)?;
            darkmenu::set_background(menu, crate::darkui::is_dark());
            // メニュー外クリックで閉じるよう事前に前面化する(TrackPopupMenu の注意点)
            let _ = SetForegroundWindow(owner);
            // ダーク時はオーナー描画の計測・描画通知が必要なため通知を抑止しない
            // (メニューバー状態を本メニューへ適用しないよう表示中フラグを立てる)
            let dark = crate::darkui::is_dark();
            darkmenu::set_popup_active(true);
            let id = TrackPopupMenu(
                menu,
                if dark {
                    TPM_RETURNCMD | TPM_RIGHTBUTTON
                } else {
                    TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY
                },
                at.x,
                at.y,
                None,
                owner,
                None,
            );
            darkmenu::set_popup_active(false);
            // 閉じた直後にウィンドウが次のメッセージを受け取れるようにする(TrackPopupMenu の注意点)
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            let total = popup_flatten(items).len();
            Ok((id.0 as usize).checked_sub(1).filter(|&i| i < total))
        })();
        darkmenu::destroy_menu(menu);
        result
    }
}

impl PopupMenu for WinPopupMenu {
    fn show(
        &self,
        owner: NativeWindow,
        items: &[PopupItem],
        x: i32,
        y: i32,
    ) -> Result<Option<usize>> {
        let hwnd = HWND(owner.0 as *mut c_void);
        let mut pt = POINT { x, y };
        // SAFETY: hwnd は自分のウィンドウ。pt は書き込み先
        let dpi = unsafe {
            if !ClientToScreen(hwnd, &raw mut pt).as_bool() {
                return Err(PlatformError(tr(Id::ErrPopupPosition).into()));
            }
            GetDpiForWindow(hwnd)
        };
        track_popup(hwnd, dpi, items, pt)
    }
}
