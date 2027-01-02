//! 共通設定（簡易設定）ダイアログ(`SettingsDialog`)。
//! メモリ上のテンプレート(`DialogBoxIndirectParamW`)で生成する OS ダイアログ(組み立ては `dlgtemplate.rs`)。
//!
//! 構成: ページが 2 つ以上ある場合、左に検索欄とページ一覧、右にページ領域を配置する。各ページは子ダイアログで、
//! 領域(スクロール枠)内に配置し、高さが超える場合は縦スクロールする。ページ内は 1 列構成で、見出し(太字タイトルと線)の
//! 下にコントロールを並べ、下段にボタンを置く。ページは初回表示時に遅延生成する(開いた直後は先頭ページのみ)。
//! 未生成ページのコントロール値は、開いた時点の初期値として読む。
//!
//! コントロールの種類と並び(見出し・順序)は、呼び出し側が渡す `SettingsDialogSpec`(`config` の項目定義から生成)で決まる。
//! ここで決めるのは配置寸法とコントロールの対応のみ(チェック → チェックボックス、数字 → 入力欄+上下ボタン、
//! 選択肢 → ドロップダウンリスト、フォント → 表示+ボタン、文字 → 入力欄、参照 → 入力欄+「...」ボタン、
//! ラジオグループ → 自動ラジオボタン、ボタン → プッシュボタン)。入力検証は呼び出し側の `validate` が担う。
//! モーダルループを回すため、winit のイベント処理内からは呼ばないこと(app の `Notice` 経由で表示する)。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use std::rc::Rc;

use reppuu_lang::{Id, tr};
use reppuu_platform::{
    ALL_FILES_PATTERN, CustomMenusModel, DialogSpec, FileDialog, FileFilter, FixedFolder,
    FontChoice, ImportExportFiles, KeyBindingsModel, MainMenuPageModel, NativeWindow, PartExchange,
    PathKind, PlatformError, PopupItem, Result, ScrollRequest, SettingsAction,
    SettingsButtonHandler, SettingsChecks, SettingsDialog, SettingsDialogSpec, SettingsField,
    SettingsFileTexts, SettingsFooterButton, SettingsHit, SettingsListCheck, SettingsOutcome,
    SettingsPage, SettingsPreview, SettingsRowCheck, SettingsSubValidator, SettingsValidator,
    SettingsValue, ToolbarPageModel, area_height, clamp_scroll, enabled_flags, scroll_by,
    scroll_into_view, search_hits, strip_accelerator, wheel_scroll,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DEFAULT_CHARSET, DeleteObject, GetDC, GetObjectW, GetTextExtentPoint32W,
    GetTextMetricsW, HDC, HFONT, HGDIOBJ, InvalidateRect, LOGFONTW, MapWindowPoints, ReleaseDC,
    SelectObject, TEXTMETRICW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_LIMITTEXT, EM_SETCUEBANNER, EM_SETSEL, LVN_GETDISPINFOW, NM_CUSTOMDRAW,
    NM_SETFOCUS, NMHDR, SetScrollInfo, UDM_SETRANGE32,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::ImmGetVirtualKey;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CallNextHookEx, CreateDialogIndirectParamW,
    DLGTEMPLATE, EndDialog, GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetClassNameW, GetClientRect,
    GetDlgCtrlID, GetDlgItem, GetNextDlgTabItem, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, HHOOK, IDCANCEL, IDOK, IDYES, IsChild, LB_ADDSTRING, LB_GETCOUNT,
    LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, LB_SETITEMHEIGHT, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MSG,
    MessageBoxW, SB_CTL, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendDlgItemMessageW, SendMessageW, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WH_MSGFILTER,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_DRAWITEM, WM_GETFONT, WM_HELP, WM_INITDIALOG, WM_KEYDOWN,
    WM_MEASUREITEM, WM_MENUCHAR, WM_MOUSEWHEEL, WM_NEXTDLGCTL, WM_NOTIFY, WM_SETREDRAW,
    WM_SYSKEYDOWN, WM_VSCROLL, WindowFromPoint,
};
use windows::core::{PCWSTR, w};

use crate::darkdlg::HeadingKind;
use crate::dialog::WinFileDialog;
use crate::dialog_help::{self, HelpSource};
use crate::dlgtemplate::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BUTTON_H,
    CBS_DROPDOWNLIST, CLASS_BUTTON, CLASS_COMBOBOX, CLASS_EDIT, CLASS_LISTBOX, CLASS_STATIC, Class,
    DIALOG_FONT, DIALOG_FONT_POINTS, DLG_MARGIN as MARGIN, DS_CONTROL, DS_SETFONT, ES_AUTOHSCROLL,
    ES_MULTILINE, ES_READONLY, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, MODAL_STYLE, Template, WS_BORDER,
    WS_CHILD, WS_CLIPSIBLINGS, WS_GROUP, WS_TABSTOP, WS_VSCROLL, get_text, is_checked, set_check,
    set_text, show_modal, store_state,
};
use crate::font_dialog::choose_font;
use crate::import_export::choose_export_file;
use crate::wide::to_wide;

mod history;
mod keys;
mod listparts;
mod mainmenu;
mod menus;
mod parts;
mod small;
mod toolbar;

pub(crate) use history::WinHistoryDialog;
pub(crate) use small::ask as ask_text_input;
pub(crate) use small::{WinColorUnifyDialog, WinTextInputDialog};

pub struct WinSettingsDialog;

// ---- このダイアログ専用のウィンドウ・コントロールスタイル(共通のものは `dlgtemplate.rs`。windows crate の型でラップされているため数値で指定) ----
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
/// 領域・ページ内でのキー移動を子ウィンドウへ通す(子ダイアログ内も Tab・アクセスキーの対象にする)
const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
/// ボタンスタイルのうち、ボタン種別を表す下位ビット
const BS_TYPE_MASK: u32 = 0x000F;
const BS_MULTILINE: u32 = 0x2000;
/// フォーカスの出入りを親ウィンドウへ通知させる
const BS_NOTIFY: u32 = 0x4000;
const LBS_OWNERDRAWFIXED: u32 = 0x0010;
const LBS_HASSTRINGS: u32 = 0x0040;
const SBS_VERT: u32 = 0x0001;
const SS_OWNERDRAW: u32 = 0x000D;
const ES_RIGHT: u32 = 0x0002;
const SS_LEFT: u32 = 0x0000;
const SS_NOPREFIX: u32 = 0x0080;
const SS_ENDELLIPSIS: u32 = 0x4000;
const UDS_SETBUDDYINT: u32 = 0x0002;
const UDS_ALIGNRIGHT: u32 = 0x0004;
const UDS_AUTOBUDDY: u32 = 0x0010;
const UDS_ARROWKEYS: u32 = 0x0020;
const UDS_NOTHOUSANDS: u32 = 0x0080;

/// スクロールバーのクラスのアトム
const CLASS_SCROLLBAR: u16 = 0x0084;
/// 上下ボタンのクラス名
const CLASS_UPDOWN: &str = "msctls_updown32";

/// コントロール本体(チェック・入力欄・一覧)の ID: コントロール通し番号に加算
const ID_FIELD_BASE: i32 = 1000;
/// 補助コントロール(フォント表示のスタティック等)の ID: コントロール通し番号に加算
const ID_AUX_BASE: i32 = 10000;
/// コントロールに付属するボタン(フォント選択・参照の「...」・ボタン項目)の ID: コントロール通し番号に加算
const ID_BUTTON_BASE: i32 = 20000;
/// ラジオグループの 2 つ目以降のボタンの ID: ダイアログ全体で先頭から数えた番号に加算
/// (先頭ボタンは `ID_FIELD_BASE` + コントロール通し番号)
const ID_RADIO_BASE: i32 = 30000;
/// ラベル ID(有効・無効の切り替え用に、コントロール通し番号へ加算して割り当てる)
const ID_LABEL_BASE: i32 = 40000;
/// 数値入力欄の後ろに置く単位テキストの ID
const ID_UNIT_BASE: i32 = 50000;
/// 「設定ファイルを開く」ボタン(900 番台はダイアログ自身の管理用)
const ID_OPEN_FILE: i32 = 900;
/// 下段右端の「ヘルプ」ボタン
const ID_HELP: i32 = 901;
/// 下段左の、押してもダイアログを閉じないボタン(「設定フォルダー」)
const ID_FOOTER_BUTTON: i32 = 902;
/// 左列の検索欄・ページ一覧、右のページ領域(ページを子に持つウィンドウ)とそのスクロールバー
const ID_SEARCH: i32 = 903;
const ID_PAGE_LIST: i32 = 904;
const ID_FRAME: i32 = 905;
const ID_SCROLL: i32 = 906;
/// ページ内の見出しとページタイトル(オーナードローのスタティック。複数あっても同一 ID)
const ID_HEADING: i32 = 910;
const ID_PAGE_TITLE: i32 = 911;
/// ページ切り替えキーをメッセージフックからダイアログへ通知(`wparam` は 0=次・1=前。切り替えたら 1 を返す)
const WM_PAGE_MOVE: u32 = WM_APP + 1;
/// 検索欄・一覧でのキー(Enter・↓・Esc・Ctrl+F)をメッセージフックからダイアログへ通知。
/// `wparam` は下位 16 ビットが仮想キー、`SHELL_KEY_*` が Ctrl・Shift・Alt フラグ。`lparam` は対象ウィンドウ。処理したら 1 を返す
const WM_SHELL_KEY: u32 = WM_APP + 2;
/// マウスホイールをメッセージフックからダイアログへ通知。`wparam` は回転量(120 で 1 ノッチ)、`lparam` はカーソル下ウィンドウ。
/// ページをスクロールしたら 1 を返す(コントロール自身で消費する場合は 0)
const WM_SHELL_WHEEL: u32 = WM_APP + 3;
/// キー入力欄のキーをメッセージフックからダイアログへ通知(引数は `WM_SHELL_KEY` と同じ形式)。
/// 欄で消費したら 1 を返す(ダイアログ標準のアクセスキー処理等へは渡さない)
const WM_KEY_FIELD: u32 = WM_APP + 4;
const SHELL_KEY_CTRL: usize = 1 << 16;
const SHELL_KEY_SHIFT: usize = 1 << 17;
const SHELL_KEY_ALT: usize = 1 << 18;
/// 一覧通知: 選択変更・ダブルクリック
const LBN_SELCHANGE: usize = 1;
const LBN_DBLCLK: usize = 2;
/// 入力欄・ボタン・コンボ・一覧がフォーカスを得た際の親ウィンドウへの通知コード
const EN_SETFOCUS: usize = 0x0100;
const BN_SETFOCUS: usize = 6;
const CBN_SETFOCUS: usize = 3;
const LBN_SETFOCUS: usize = 4;
/// メッセージフックのコード(ダイアログのメッセージループ)
const MSGF_DIALOGBOX: i32 = 0;
/// コントロール通知コード(ボタン押下、選択変更、入力欄変更)
const NOTIFY_CLICKED: usize = 0;
const NOTIFY_SELCHANGE: usize = 1;
const NOTIFY_EDIT_CHANGE: usize = 0x0300;
/// 仮想キーコード
const KEY_TAB: u32 = 0x09;
const KEY_PRIOR: u32 = 0x21;
const KEY_NEXT: u32 = 0x22;
/// 枠・ラベル等、後から参照しないコントロール
const ID_NONE: u16 = 0xFFFF;

// ---- 配置寸法(ダイアログ単位) ----
/// ページ(子ダイアログ)の幅、左右余白、コントロール幅(1 列)
const PAGE_W: i16 = 332;
const IN_X: i16 = 4;
const FIELD_W: i16 = PAGE_W - 2 * IN_X;
/// ページ上下の余白
const PAGE_TOP: i16 = 4;
const PAGE_BOTTOM: i16 = 6;
/// ページタイトルの高さと下の余白
const TITLE_H: i16 = 20;
const TITLE_GAP: i16 = 6;
/// 見出し(タイトルと線)の高さ、下の余白、グループ間の余白
const HEAD_H: i16 = 14;
const HEAD_GAP: i16 = 4;
const GROUP_GAP: i16 = 10;
/// ページ領域の高さ上限
const AREA_MAX_H: i16 = 300;
/// 左列: ページ一覧の最小幅、タイトル幅への余白、検索欄の高さ、一覧との間隔
const LIST_MIN_W: i16 = 100;
const LIST_PAD: i16 = 26;
const SEARCH_H: i16 = 14;
const SEARCH_GAP: i16 = 4;
/// ページ領域右のスクロールバー幅
const SCROLL_W: i16 = 9;
const CHECK_ROW_H: i16 = 12;
const CHECK_H: i16 = 10;
const NUMBER_ROW_H: i16 = 15;
const CHOICE_ROW_H: i16 = 16;
const EDIT_H: i16 = 12;
/// ドロップダウン展開時の高さ
const COMBO_DROP_H: i16 = 90;
/// 入力欄・一覧の左ラベル列の幅。入力欄の左端は常にこの右にそろえる
const LABEL_W: i16 = 88;
/// ラベルと入力欄の間隔
const LABEL_GAP: i16 = 4;
/// ラベルテキスト幅(列幅から間隔を引いた分)。超える場合は折り返す
const LABEL_TEXT_W: i16 = LABEL_W - LABEL_GAP;
const LABEL_H: i16 = 8;
const NUMBER_W: i16 = 40;
const UPDOWN_W: i16 = 10;
const FONT_LABEL_W: i16 = 26;
const FONT_BUTTON_W: i16 = 56;
/// フォントコントロールの「既定に戻す」ボタン幅
const FONT_RESET_W: i16 = 60;
const BUTTON_W: i16 = 48;
const OPEN_BUTTON_W: i16 = 92;
/// 下段左ボタン(「設定フォルダー >>」)の幅
const FOOTER_BUTTON_W: i16 = 80;
const BUTTON_GAP: i16 = 6;
/// 参照ボタン(「...」)の幅と入力欄との間隔
const PATH_BUTTON_W: i16 = 14;
const PATH_GAP: i16 = 2;
/// 参照ボタンの表示文字列
const PATH_BUTTON_TEXT: &str = "...";
/// 横並びラジオボタン間の間隔
const RADIO_GAP: i16 = 6;
/// ボタンテキスト左右の余白
const BUTTON_PAD: i16 = 8;

/// コントロール種別(後で値を読み取る際に使用)
#[derive(Clone, Copy)]
enum Kind {
    Check,
    Number,
    Choice,
    Font,
    Text,
    /// キーを押して入れる、読み取りだけの欄(値は文字の入力欄と同じ)
    HotKey,
    Path,
    /// ラジオの組。`first_extra` は 2 つ目のボタンの、ダイアログ全体での通し(ID の割り当てに使う)
    Radio {
        first_extra: usize,
        count: usize,
    },
    Button,
    /// 子のダイアログを開くボタン
    Sub,
    /// 読み取りだけの文字の欄
    Preview,
    /// 読み取りだけの文の行(値は無い)
    Note,
    /// 一覧編集・色の表・強調キーワードの複合コントロール(`parts`)。`ordinal` はダイアログ全体での同種コントロール連番
    /// (コントロール ID 割り当てに使用)
    Part {
        ordinal: usize,
    },
}

/// ラジオグループの `k` 番目のボタン ID。コントロール通し番号 `n` と 2 つ目以降の開始連番 `first_extra` から算出する
fn radio_id(n: usize, first_extra: usize, k: usize) -> i32 {
    if k == 0 {
        ID_FIELD_BASE + n as i32
    } else {
        ID_RADIO_BASE + (first_extra + k - 1) as i32
    }
}

/// レイアウト構築の開始インデックス(ページの先頭コントロールがダイアログ全体で何番目か)
#[derive(Clone, Copy, Default)]
struct Start {
    /// コントロール通し番号
    field: usize,
    /// ラジオグループの 2 つ目以降のボタン連番
    radio: usize,
    /// 複合コントロール(`Kind::Part`)の連番
    part: usize,
    /// ページタイトルを上部の大見出しとして表示するか
    title: bool,
}

/// ダイアログテンプレートの 1 項目
struct ItemDef {
    style: u32,
    x: i16,
    y: i16,
    cx: i16,
    cy: i16,
    id: u16,
    class: Class,
    text: String,
}

/// 1 ページ分のレイアウト構築結果
struct Built {
    items: Vec<ItemDef>,
    /// ページ内コントロールの種別リスト(先頭から順)
    kinds: Vec<Kind>,
    /// このページのラジオグループの 2 つ目以降のボタン数
    radio_extra: usize,
    /// このページの複合コントロール(`Kind::Part`)数
    part_count: usize,
    /// ページ(子ダイアログ)のサイズ。高さはコンテンツ高で、領域高を超える場合は領域内でスクロールする
    width: i16,
    height: i16,
}

/// 全ページのレイアウト構築結果
struct Layout {
    pages: Vec<Built>,
    /// コントロール通し番号 → 所属ページ番号
    page_of: Vec<usize>,
    /// ページ領域の高さ(全ページ最大高と上限の小さい方。ページ切替時もダイアログサイズを固定する)
    area_h: i16,
}

fn item(style: u32, rect: (i16, i16, i16, i16), id: i32, class: Class, text: &str) -> ItemDef {
    ItemDef {
        style,
        x: rect.0,
        y: rect.1,
        cx: rect.2,
        cy: rect.3,
        id: id as u16,
        class,
        text: text.to_string(),
    }
}

/// 文字列の幅を計測する関数(ダイアログ単位。アクセスキーの `&` は除外)。ダイアログフォントで実測する(`DialogFont`)
type Measure<'a> = &'a dyn Fn(&str) -> i16;

/// ダイアログフォント(テンプレートの `DS_SETFONT` と同じ `DIALOG_FONT`・`DIALOG_FONT_POINTS`)を選択した画面 DC。文字幅の計測用。
/// ダイアログ単位への換算は、平均文字幅(英字 52 文字の幅の 1/52)から OS と同じ式で求める
struct DialogFont {
    hdc: HDC,
    font: HFONT,
    old: HGDIOBJ,
    /// 水平ダイアログ単位 4 つ分の物理ピクセル(= 平均文字幅)
    base_x: i32,
}

impl DialogFont {
    /// `owner` の DPI で作成する。作成できなければ None
    fn new(owner: HWND) -> Option<Self> {
        // SAFETY: owner は有効なウィンドウ。作成した DC・フォントは `Drop` で解放する
        unsafe {
            let dpi = GetDpiForWindow(owner);
            if dpi == 0 {
                return None;
            }
            let mut lf = LOGFONTW {
                lfHeight: -((i32::from(DIALOG_FONT_POINTS) * dpi as i32 + 36) / 72),
                lfCharSet: DEFAULT_CHARSET,
                ..Default::default()
            };
            for (dst, src) in lf.lfFaceName.iter_mut().zip(DIALOG_FONT.encode_utf16()) {
                *dst = src;
            }
            let font = CreateFontIndirectW(&raw const lf);
            if font.is_invalid() {
                return None;
            }
            let hdc = GetDC(None);
            if hdc.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(font.0));
                return None;
            }
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let alphabet: Vec<u16> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
                .encode_utf16()
                .collect();
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &alphabet, &raw mut size);
            let base_x = (size.cx / 26 + 1) / 2;
            if base_x <= 0 {
                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(font.0));
                ReleaseDC(None, hdc);
                return None;
            }
            Some(Self {
                hdc,
                font,
                old,
                base_x,
            })
        }
    }

    /// 文字列の幅(ダイアログ単位。切り上げ)。アクセスキーの `&` は数えない(`&&` は `&` 1 つ)
    fn width_dlu(&self, text: &str) -> i16 {
        let wide: Vec<u16> = crate::darkdlg::strip_accel(text).encode_utf16().collect();
        let (cx, _) = crate::darkdlg::text_size(self.hdc, &wide);
        ((cx * 4 + self.base_x - 1) / self.base_x) as i16
    }
}

impl Drop for DialogFont {
    fn drop(&mut self) {
        // SAFETY: 自前で作成した DC とフォント。元のフォントに戻してから解放する
        unsafe {
            SelectObject(self.hdc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            ReleaseDC(None, self.hdc);
        }
    }
}

/// チェックボックスの四角の分(文字はこの右から)
const CHECK_BOX_W: i16 = 12;
/// 数字の入力欄の後ろの単位の文字との隙間
const UNIT_GAP: i16 = 3;
/// 2 行にしたときの行の高さ
const WRAPPED_ROW_H: i16 = 22;

/// ラベルの行数の上限(これを超える長さは、最後の行で切れる)
const LABEL_MAX_LINES: i16 = 3;
/// 文の行にある、文の上空きと上下余白の合計(ほかの行のラベルを、行の上端から 2 下げて置くことに合わせる)
const NOTE_TOP: i16 = 2;
const NOTE_PAD: i16 = 4;

/// チェックのラベルが 1 行に収まらないか(収まらなければ 2 行にする)
fn check_wraps(m: Measure, label: &str, fw: i16) -> bool {
    m(label) > fw - CHECK_BOX_W
}

/// 入力欄・一覧の前にあるラベルの行数(1〜`LABEL_MAX_LINES`)。入力欄の左端はいつもラベルの列 `LABEL_W` の右にそろえるので、
/// 列に収まらないラベルは入力欄を押さずに行を増やす
fn label_lines(m: Measure, label: &str) -> i16 {
    wrapped_lines(m, label, LABEL_TEXT_W).clamp(1, LABEL_MAX_LINES)
}

/// 文 `text` を幅 `width` で折り返したときの行数(1 以上。行数の上限は設けない)
fn wrapped_lines(m: Measure, text: &str, width: i16) -> i16 {
    if m(text) <= width {
        return 1;
    }
    let fits = |s: &str| m(s.trim_end()) <= width;
    let mut lines: i16 = 1;
    let mut line = String::new();
    for unit in wrap_units(text) {
        let mut next = line.clone();
        next.push_str(unit);
        if fits(&next) {
            line = next;
            continue;
        }
        if !line.is_empty() {
            lines += 1;
            line.clear();
            if fits(unit) {
                line.push_str(unit);
                continue;
            }
        }
        // 1 つの語が列より長いときは、その語の中で折る
        for ch in unit.chars() {
            let mut next = line.clone();
            next.push(ch);
            if !fits(&next) && !line.is_empty() {
                lines += 1;
                line.clear();
            }
            line.push(ch);
        }
    }
    lines.max(1)
}

/// 折り返しの単位に分ける(英字の語は後ろの空白まで、日本語などは 1 文字ずつ)
fn wrap_units(s: &str) -> Vec<&str> {
    let mut units = Vec::new();
    let mut start = 0;
    let mut prev_space = false;
    for (i, c) in s.char_indices() {
        let wide = !c.is_ascii();
        // 空白の後ろの語の頭、または 1 文字ずつの文字の前で区切る
        if i > start && (wide || prev_space || !s[start..i].is_ascii()) {
            units.push(&s[start..i]);
            start = i;
        }
        prev_space = c == ' ';
    }
    if start < s.len() {
        units.push(&s[start..]);
    }
    units
}

/// 前にラベルを置く入力欄の行の高さ。`one` は 1 行のときの高さ、`lines` はラベルの行数
fn labeled_row_h(lines: i16, one: i16) -> i16 {
    if lines <= 1 {
        one
    } else {
        WRAPPED_ROW_H + (lines - 2) * LABEL_H
    }
}

/// 3 行以上のラベルのときに、入力欄を縦の真ん中へ寄せるために足す高さ(2 行までは入力欄ごとの決まった値)
fn lines_shift(lines: i16) -> i16 {
    (lines - 2).max(0) * LABEL_H / 2
}

/// ラジオボタン 1 つの幅(四角の分と文字)
fn radio_w(m: Measure, option: &str) -> i16 {
    CHECK_BOX_W + m(option)
}

/// ラジオの組を横に並べるか。全部のボタンが枠の幅の 1 行に収まれば横、収まらなければ縦
fn radio_horizontal(m: Measure, options: &[String], fw: i16) -> bool {
    let gaps = options.len().saturating_sub(1) as i16 * RADIO_GAP;
    options.iter().map(|o| radio_w(m, o)).sum::<i16>() + gaps <= fw
}

/// 縦に並べたラジオボタン 1 つの高さ(1 行に収まらない文字は 2 行)
fn radio_row_h(m: Measure, option: &str, fw: i16) -> i16 {
    if check_wraps(m, option, fw) {
        WRAPPED_ROW_H
    } else {
        CHECK_ROW_H
    }
}

/// ラジオの組の高さ(小見出しがあればその分を足す)
fn radio_height(m: Measure, label: &str, options: &[String], fw: i16) -> i16 {
    let head = if label.is_empty() { 0 } else { CHECK_ROW_H };
    let body = if radio_horizontal(m, options, fw) {
        CHECK_ROW_H
    } else {
        options.iter().map(|o| radio_row_h(m, o, fw)).sum()
    };
    head + body
}

/// 枠内にある 1 つの部品の高さ。`fw` は枠内にある部品の幅
fn row_height(m: Measure, field: &SettingsField, fw: i16) -> i16 {
    match field {
        SettingsField::Check { label, .. } if check_wraps(m, label, fw) => WRAPPED_ROW_H,
        SettingsField::Check { .. } | SettingsField::InlineCheck { .. } => CHECK_ROW_H,
        SettingsField::Number { label, .. } => labeled_row_h(label_lines(m, label), NUMBER_ROW_H),
        SettingsField::Choice { label, .. }
        | SettingsField::Text { label, .. }
        | SettingsField::HotKey { label, .. }
        | SettingsField::Path { label, .. }
        | SettingsField::Preview { label } => labeled_row_h(label_lines(m, label), CHOICE_ROW_H),
        SettingsField::Font { .. }
        | SettingsField::Button { .. }
        | SettingsField::SaveFile { .. }
        | SettingsField::Sub { .. } => CHOICE_ROW_H,
        SettingsField::Radio { label, options, .. } => radio_height(m, label, options, fw),
        SettingsField::Note { text } => wrapped_lines(m, text, fw) * LABEL_H + NOTE_PAD,
        SettingsField::List { .. }
        | SettingsField::Colors { .. }
        | SettingsField::KeywordSets { .. }
        | SettingsField::KeywordPick { .. }
        | SettingsField::KeyBindings { .. }
        | SettingsField::CustomMenus { .. }
        | SettingsField::ToolbarSet { .. }
        | SettingsField::MainMenuTree { .. } => parts::height(m, field, fw),
    }
}

/// 枠内にある部品の置き場所: 部品ごとの (枠内上端から行の上端までの高さ, 左端からの位置) と、全体の高さ。
/// 行を続けるチェックは、直前の部品も行を続けるチェックで、枠の幅に収まる限り、その右に並ぶ(収まらなければ次の行)
fn flow(m: Measure, fields: &[SettingsField], fw: i16) -> (Vec<(i16, i16)>, i16) {
    let mut places = Vec::with_capacity(fields.len());
    let mut y = 0;
    // 続けられる行の (上端, 次の左端)
    let mut line: Option<(i16, i16)> = None;
    for f in fields {
        if let SettingsField::InlineCheck { label, .. } = f {
            let w = inline_check_w(m, label, fw);
            match line {
                Some((ly, x)) if x + w <= fw => {
                    places.push((ly, x));
                    line = Some((ly, x + w + RADIO_GAP));
                }
                _ => {
                    places.push((y, 0));
                    line = Some((y, w + RADIO_GAP));
                    y += CHECK_ROW_H;
                }
            }
        } else {
            places.push((y, 0));
            line = None;
            y += row_height(m, f, fw);
        }
    }
    (places, y)
}

/// 行を続けるチェック 1 つの幅(四角の分と文字。枠の幅を超えない)
fn inline_check_w(m: Measure, label: &str, fw: i16) -> i16 {
    (CHECK_BOX_W + m(label)).min(fw)
}

/// ページ 1 つ分のテンプレート項目とコントロール種別一覧を構築する。`start` は先頭コントロールの全体連番
/// (ID 割り当てに使用)。`m` は文字幅計測関数
fn build(page: &SettingsPage, start: Start, m: Measure) -> Built {
    let mut items: Vec<ItemDef> = Vec::new();
    let mut kinds: Vec<Kind> = Vec::new();
    let fw = FIELD_W;
    let mut index = start.field;
    let mut radio_extra = 0usize;
    let mut part_count = 0usize;
    // 次の見出しの上端と、今までの中身の下端
    let mut next_top = PAGE_TOP;
    let mut bottom = PAGE_TOP;
    // ページの題: ページの一番上の大きな見出し
    if start.title {
        items.push(item(
            SS_OWNERDRAW,
            (IN_X, next_top, fw, TITLE_H),
            ID_PAGE_TITLE,
            Class::Atom(CLASS_STATIC),
            &page.title,
        ));
        bottom = next_top + TITLE_H;
        next_top = bottom + TITLE_GAP;
    }
    for group in &page.groups {
        let top = next_top;
        let (places, rows_h) = flow(m, &group.fields, fw);
        // 題の無いグループは、見出しを出さずに部品だけを置く
        let titled = !group.title.is_empty();
        let top_pad = if titled { HEAD_H + HEAD_GAP } else { 0 };
        if titled {
            items.push(item(
                SS_OWNERDRAW,
                (IN_X, top, fw, HEAD_H),
                ID_HEADING,
                Class::Atom(CLASS_STATIC),
                &group.title,
            ));
        }
        let fx = IN_X;
        for (field, &(row_y, row_x)) in group.fields.iter().zip(&places) {
            let y = top + top_pad + row_y;
            let id = ID_FIELD_BASE + index as i32;
            let label_id = ID_LABEL_BASE + index as i32;
            match field {
                SettingsField::InlineCheck { label, .. } => {
                    items.push(item(
                        WS_TABSTOP | BS_AUTOCHECKBOX,
                        (fx + row_x, y, inline_check_w(m, label, fw), CHECK_H),
                        id,
                        Class::Atom(CLASS_BUTTON),
                        label,
                    ));
                    kinds.push(Kind::Check);
                }
                SettingsField::Check { label, .. } => {
                    // 1 行に収まらないラベルは、2 行にする
                    let wrap = check_wraps(m, label, fw);
                    items.push(item(
                        WS_TABSTOP | BS_AUTOCHECKBOX | if wrap { BS_MULTILINE } else { 0 },
                        (fx, y, fw, if wrap { WRAPPED_ROW_H - 2 } else { CHECK_H }),
                        id,
                        Class::Atom(CLASS_BUTTON),
                        label,
                    ));
                    kinds.push(Kind::Check);
                }
                SettingsField::Number { label, unit, .. } => {
                    let lines = label_lines(m, label);
                    // 2 行以上のときは、ラベルをその行数分の高さにし、入力欄は縦の真ん中に置く。入力欄の左端は、
                    // ラベルの長さによらずラベルの列の右にそろえる
                    let dy = if lines > 1 { 5 + lines_shift(lines) } else { 0 };
                    items.push(item(
                        SS_LEFT,
                        (fx, y + 2, LABEL_TEXT_W, lines * LABEL_H),
                        label_id,
                        Class::Atom(CLASS_STATIC),
                        label,
                    ));
                    let ex = fx + LABEL_W;
                    let y = y + dy;
                    items.push(item(
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | ES_RIGHT,
                        (ex, y, NUMBER_W, EDIT_H),
                        id,
                        Class::Atom(CLASS_EDIT),
                        "",
                    ));
                    // 直前の部品(入力欄)に付く上下ボタン
                    items.push(item(
                        UDS_SETBUDDYINT
                            | UDS_ALIGNRIGHT
                            | UDS_AUTOBUDDY
                            | UDS_ARROWKEYS
                            | UDS_NOTHOUSANDS,
                        (ex + NUMBER_W, y, UPDOWN_W, EDIT_H),
                        i32::from(ID_NONE),
                        Class::Name(CLASS_UPDOWN),
                        "",
                    ));
                    // 上下ボタンの後ろの単位の文字
                    if !unit.is_empty() {
                        items.push(item(
                            SS_LEFT | SS_NOPREFIX,
                            (ex + NUMBER_W + UPDOWN_W + UNIT_GAP, y + 2, m(unit), LABEL_H),
                            ID_UNIT_BASE + index as i32,
                            Class::Atom(CLASS_STATIC),
                            unit,
                        ));
                    }
                    kinds.push(Kind::Number);
                }
                SettingsField::Choice { label, .. } => {
                    let lines = label_lines(m, label);
                    // ラベルが無ければ、一覧を左端から置く
                    let label_w = if label.is_empty() { 0 } else { LABEL_W };
                    if !label.is_empty() {
                        items.push(item(
                            SS_LEFT,
                            (fx, y + 2, LABEL_TEXT_W, lines * LABEL_H),
                            label_id,
                            Class::Atom(CLASS_STATIC),
                            label,
                        ));
                    }
                    let cx = fx + label_w;
                    let y = y + if lines > 1 { 3 + lines_shift(lines) } else { 0 };
                    items.push(item(
                        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
                        (cx, y, fw - label_w, COMBO_DROP_H),
                        id,
                        Class::Atom(CLASS_COMBOBOX),
                        "",
                    ));
                    kinds.push(Kind::Choice);
                }
                SettingsField::Font {
                    label,
                    button,
                    reset,
                    ..
                } => {
                    items.push(item(
                        SS_LEFT,
                        (fx, y + 3, FONT_LABEL_W, LABEL_H),
                        label_id,
                        Class::Atom(CLASS_STATIC),
                        label,
                    ));
                    let dx = fx + FONT_LABEL_W;
                    // 「既定に戻す」のボタンは、選ぶボタンの右(部品本体の番号。フォントの部品は、ほかにこの番号を使わない)
                    let reset_w = if reset.is_some() { FONT_RESET_W + 4 } else { 0 };
                    if let Some(reset) = reset {
                        items.push(item(
                            WS_TABSTOP | BS_PUSHBUTTON,
                            (fx + fw - FONT_RESET_W, y, FONT_RESET_W, BUTTON_H),
                            id,
                            Class::Atom(CLASS_BUTTON),
                            &reset.label,
                        ));
                    }
                    let dw = fw - FONT_LABEL_W - FONT_BUTTON_W - 4 - reset_w;
                    items.push(item(
                        SS_LEFT | SS_NOPREFIX | SS_ENDELLIPSIS,
                        (dx, y + 3, dw, LABEL_H),
                        ID_AUX_BASE + index as i32,
                        Class::Atom(CLASS_STATIC),
                        "",
                    ));
                    items.push(item(
                        WS_TABSTOP | BS_PUSHBUTTON,
                        (dx + dw + 4, y, FONT_BUTTON_W, BUTTON_H),
                        ID_BUTTON_BASE + index as i32,
                        Class::Atom(CLASS_BUTTON),
                        button,
                    ));
                    kinds.push(Kind::Font);
                }
                SettingsField::Text { label, .. } | SettingsField::Path { label, .. } => {
                    let is_path = matches!(field, SettingsField::Path { .. });
                    // ラベルが無ければ、入力欄を左端から置く。2 行のラベルのときは、入力欄を縦の真ん中に置く
                    let lines = label_lines(m, label);
                    let label_w = if label.is_empty() { 0 } else { LABEL_W };
                    if !label.is_empty() {
                        items.push(item(
                            SS_LEFT,
                            (
                                fx,
                                y + if lines > 1 { 2 } else { 3 },
                                LABEL_TEXT_W,
                                lines * LABEL_H,
                            ),
                            label_id,
                            Class::Atom(CLASS_STATIC),
                            label,
                        ));
                    }
                    let ey = y + if lines > 1 { 4 + lines_shift(lines) } else { 0 };
                    let right = if is_path { PATH_BUTTON_W + PATH_GAP } else { 0 };
                    items.push(item(
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
                        (fx + label_w, ey, fw - label_w - right, BUTTON_H),
                        id,
                        Class::Atom(CLASS_EDIT),
                        "",
                    ));
                    if is_path {
                        items.push(item(
                            WS_TABSTOP | BS_PUSHBUTTON,
                            (fx + fw - PATH_BUTTON_W, ey, PATH_BUTTON_W, BUTTON_H),
                            ID_BUTTON_BASE + index as i32,
                            Class::Atom(CLASS_BUTTON),
                            PATH_BUTTON_TEXT,
                        ));
                    }
                    kinds.push(if is_path { Kind::Path } else { Kind::Text });
                }
                SettingsField::HotKey { label, .. } => {
                    // キーを押して入れる欄: ラベルと、読み取りだけの入力欄(押したキーは、メッセージの横取りが入れる)。
                    // ラベルが無ければ、入力欄を左端から置く。2 行のラベルのときは、入力欄を縦の真ん中に置く
                    let lines = label_lines(m, label);
                    let label_w = if label.is_empty() { 0 } else { LABEL_W };
                    if !label.is_empty() {
                        items.push(item(
                            SS_LEFT,
                            (
                                fx,
                                y + if lines > 1 { 2 } else { 3 },
                                LABEL_TEXT_W,
                                lines * LABEL_H,
                            ),
                            label_id,
                            Class::Atom(CLASS_STATIC),
                            label,
                        ));
                    }
                    let ey = y + if lines > 1 { 4 + lines_shift(lines) } else { 0 };
                    items.push(item(
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | ES_READONLY,
                        (fx + label_w, ey, fw - label_w, BUTTON_H),
                        id,
                        Class::Atom(CLASS_EDIT),
                        "",
                    ));
                    kinds.push(Kind::HotKey);
                }
                SettingsField::Preview { label } => {
                    // 読み取りだけの欄: ラベルと、入力欄と同じ形の欄(文字は開くときと値が変わるたびに入れる)
                    let lines = label_lines(m, label);
                    if !label.is_empty() {
                        items.push(item(
                            SS_LEFT,
                            (
                                fx,
                                y + if lines > 1 { 2 } else { 3 },
                                LABEL_TEXT_W,
                                lines * LABEL_H,
                            ),
                            label_id,
                            Class::Atom(CLASS_STATIC),
                            label,
                        ));
                    }
                    let label_w = if label.is_empty() { 0 } else { LABEL_W };
                    let ey = y + if lines > 1 { 4 + lines_shift(lines) } else { 0 };
                    items.push(item(
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | ES_READONLY,
                        (fx + label_w, ey, fw - label_w, BUTTON_H),
                        id,
                        Class::Atom(CLASS_EDIT),
                        "",
                    ));
                    kinds.push(Kind::Preview);
                }
                SettingsField::Note { text } => {
                    // 読み取りだけの文: 枠の幅いっぱいの文字(フォーカスは受けない)。幅で折り返す
                    items.push(item(
                        SS_LEFT | SS_NOPREFIX,
                        (fx, y + NOTE_TOP, fw, wrapped_lines(m, text, fw) * LABEL_H),
                        label_id,
                        Class::Atom(CLASS_STATIC),
                        text,
                    ));
                    kinds.push(Kind::Note);
                }
                SettingsField::Radio { label, options, .. } => {
                    let mut ry = y;
                    if !label.is_empty() {
                        items.push(item(
                            SS_LEFT,
                            (fx, ry + 2, fw, LABEL_H),
                            label_id,
                            Class::Atom(CLASS_STATIC),
                            label,
                        ));
                        ry += CHECK_ROW_H;
                    }
                    let horizontal = radio_horizontal(m, options, fw);
                    let first_extra = start.radio + radio_extra;
                    let mut rx = fx;
                    for (k, option) in options.iter().enumerate() {
                        // 組の最初のボタンだけ、WS_GROUP と WS_TABSTOP を持つ(組の終わりは、組み立てたあとに決める)
                        let mut style = BS_AUTORADIOBUTTON;
                        if k == 0 {
                            style |= WS_GROUP | WS_TABSTOP;
                        }
                        let rect = if horizontal {
                            let w = radio_w(m, option);
                            let rect = (rx, ry, w, CHECK_H);
                            rx += w + RADIO_GAP;
                            rect
                        } else {
                            let wrap = check_wraps(m, option, fw);
                            if wrap {
                                style |= BS_MULTILINE;
                            }
                            let rect = (fx, ry, fw, if wrap { WRAPPED_ROW_H - 2 } else { CHECK_H });
                            ry += radio_row_h(m, option, fw);
                            rect
                        };
                        items.push(item(
                            style,
                            rect,
                            radio_id(index, first_extra, k),
                            Class::Atom(CLASS_BUTTON),
                            option,
                        ));
                    }
                    radio_extra += options.len().saturating_sub(1);
                    kinds.push(Kind::Radio {
                        first_extra,
                        count: options.len(),
                    });
                }
                SettingsField::Button { label, .. } | SettingsField::SaveFile { label, .. } => {
                    // 枠の右端にそろえる(前の数字の欄の次の行の右寄せ)
                    let w = (m(label) + 2 * BUTTON_PAD).clamp(BUTTON_W, fw);
                    items.push(item(
                        WS_TABSTOP | BS_PUSHBUTTON,
                        (fx + fw - w, y, w, BUTTON_H),
                        ID_BUTTON_BASE + index as i32,
                        Class::Atom(CLASS_BUTTON),
                        label,
                    ));
                    kinds.push(Kind::Button);
                }
                SettingsField::Sub { button, .. } => {
                    // 押しボタン(右にそろえる)。押すと子のダイアログを開く
                    let w = (m(button) + 2 * BUTTON_PAD).clamp(BUTTON_W, fw);
                    items.push(item(
                        WS_TABSTOP | BS_PUSHBUTTON,
                        (fx + fw - w, y, w, BUTTON_H),
                        ID_BUTTON_BASE + index as i32,
                        Class::Atom(CLASS_BUTTON),
                        button,
                    ));
                    kinds.push(Kind::Sub);
                }
                SettingsField::List { .. }
                | SettingsField::Colors { .. }
                | SettingsField::KeywordSets { .. }
                | SettingsField::KeywordPick { .. }
                | SettingsField::KeyBindings { .. }
                | SettingsField::CustomMenus { .. }
                | SettingsField::ToolbarSet { .. }
                | SettingsField::MainMenuTree { .. } => {
                    let ordinal = start.part + part_count;
                    parts::build(m, field, (ordinal, index), (fx, y), fw, LABEL_W, &mut items);
                    part_count += 1;
                    kinds.push(Kind::Part { ordinal });
                }
            }
            index += 1;
        }
        bottom = top + top_pad + rows_h;
        next_top = bottom + GROUP_GAP;
    }
    Built {
        items,
        kinds,
        radio_extra,
        part_count,
        width: PAGE_W,
        height: bottom + PAGE_BOTTOM,
    }
}

/// ラジオの組の終わりを決める: ラジオボタンの次の、ラジオボタンでない部品に `WS_GROUP` を付ける
/// (次の部品から別の組になる)。ダイアログ全体の項目(下の段のボタンまで)に対して行う
fn close_radio_groups(items: &mut [ItemDef]) {
    let is_radio = |d: &ItemDef| {
        matches!(d.class, Class::Atom(CLASS_BUTTON)) && d.style & BS_TYPE_MASK == BS_AUTORADIOBUTTON
    };
    for i in 1..items.len() {
        if is_radio(&items[i - 1]) && !is_radio(&items[i]) {
            items[i].style |= WS_GROUP;
        }
    }
}

/// コントロールにフォーカス取得通知スタイルを付与する(Tab・アクセスキーでの可視領域スクロール用)
fn notify_focus(items: &mut [ItemDef]) {
    for d in items {
        if matches!(d.class, Class::Atom(CLASS_BUTTON)) {
            d.style |= BS_NOTIFY;
        }
    }
}

/// 全ページを組み立てる。ページの領域の高さは、全ページの高さの最大と上限の小さい方
fn layout(spec: &SettingsDialogSpec, m: Measure) -> Layout {
    let mut pages: Vec<Built> = Vec::new();
    let mut page_of: Vec<usize> = Vec::new();
    let mut radio = 0usize;
    let mut part = 0usize;
    for (p, page) in spec.pages.iter().enumerate() {
        let built = build(
            page,
            Start {
                field: page_of.len(),
                radio,
                part,
                title: spec.has_page_list(),
            },
            m,
        );
        page_of.extend(std::iter::repeat_n(p, built.kinds.len()));
        radio += built.radio_extra;
        part += built.part_count;
        pages.push(built);
    }
    let heights: Vec<i16> = pages.iter().map(|b| b.height).collect();
    Layout {
        area_h: area_height(&heights, AREA_MAX_H),
        pages,
        page_of,
    }
}

/// ページごとの、部品を置く領域の大きさ `(幅, 高さ)`(ダイアログ単位)。`measure` は文字列の幅(ダイアログ単位)を返す。
/// ダイアログを開かずに、ページの高さを確かめるために使う
pub fn settings_page_sizes(
    spec: &SettingsDialogSpec,
    measure: &dyn Fn(&str) -> i16,
) -> Vec<(i16, i16)> {
    layout(spec, measure)
        .pages
        .iter()
        .map(|b| (b.width, b.height))
        .collect()
}

/// 下の段のボタン(左に「設定フォルダー」(あれば)・「設定ファイルを開く」、右に OK・キャンセル・「ヘルプ」(あれば))と、
/// ダイアログ全体の高さ。`width` はダイアログ全体の幅、`area_h` は下の段より上の高さ(ページの領域の下端)
fn footer(spec: &SettingsDialogSpec, width: i16, area_h: i16) -> (Vec<ItemDef>, i16) {
    let button_y = area_h + MARGIN;
    // 右端のボタンの左端。文言が空なら「ヘルプ」は作らない
    let right_x = width - MARGIN - BUTTON_W;
    let has_help = !spec.help_text.is_empty();
    let cancel_x = if has_help {
        right_x - BUTTON_GAP - BUTTON_W
    } else {
        right_x
    };
    let mut items = Vec::new();
    let mut left = MARGIN;
    if let Some(b) = &spec.footer_button {
        items.push(item(
            WS_TABSTOP | WS_GROUP | BS_PUSHBUTTON,
            (left, button_y, FOOTER_BUTTON_W, BUTTON_H),
            ID_FOOTER_BUTTON,
            Class::Atom(CLASS_BUTTON),
            &b.text,
        ));
        left += FOOTER_BUTTON_W + BUTTON_GAP;
    }
    // 文言が空なら「設定ファイルを開く」は作らない
    if !spec.open_file_text.is_empty() {
        items.push(item(
            WS_TABSTOP | WS_GROUP | BS_PUSHBUTTON,
            (left, button_y, OPEN_BUTTON_W, BUTTON_H),
            ID_OPEN_FILE,
            Class::Atom(CLASS_BUTTON),
            &spec.open_file_text,
        ));
    }
    // キャンセルの文言が空なら、キャンセルのボタンは作らず、OK(「閉じる」など)の 1 つだけを右端に置く
    let has_cancel = !spec.cancel_text.is_empty();
    let ok_x = if has_cancel {
        cancel_x - BUTTON_GAP - BUTTON_W
    } else {
        cancel_x
    };
    items.push(item(
        WS_TABSTOP | BS_DEFPUSHBUTTON,
        (ok_x, button_y, BUTTON_W, BUTTON_H),
        IDOK.0,
        Class::Atom(CLASS_BUTTON),
        &spec.ok_text,
    ));
    if has_cancel {
        items.push(item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (cancel_x, button_y, BUTTON_W, BUTTON_H),
            IDCANCEL.0,
            Class::Atom(CLASS_BUTTON),
            &spec.cancel_text,
        ));
    }
    if has_help {
        items.push(item(
            WS_TABSTOP | BS_PUSHBUTTON,
            (right_x, button_y, BUTTON_W, BUTTON_H),
            ID_HELP,
            Class::Atom(CLASS_BUTTON),
            &spec.help_text,
        ));
    }
    (items, button_y + BUTTON_H + MARGIN)
}

/// 外のダイアログの寸法(ダイアログ単位)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    /// 左の列(検索欄・ページの一覧)の幅。0 なら左の列は無い
    list_w: i16,
    /// ページの領域の高さ
    area_h: i16,
}

impl Shape {
    /// ページの領域の左端
    fn frame_x(self) -> i16 {
        MARGIN
            + if self.list_w > 0 {
                self.list_w + MARGIN
            } else {
                0
            }
    }

    /// ダイアログ全体の幅(領域の右にスクロールバー)
    fn width(self) -> i16 {
        self.frame_x() + PAGE_W + SCROLL_W + MARGIN
    }
}

/// 左のページの一覧の幅: ページの題の最も長いものに余白を足した幅(最小 `LIST_MIN_W`)
fn page_list_width(spec: &SettingsDialogSpec, m: Measure) -> i16 {
    let longest = spec.pages.iter().map(|p| m(&p.title)).max().unwrap_or(0);
    (longest + LIST_PAD).max(LIST_MIN_W)
}

/// 左列の 2 コントロール: 検索欄とオーナードローのページ(種別)一覧。`list_w` は列幅、`area_h` は列高
fn left_column_items(list_w: i16, area_h: i16) -> [ItemDef; 2] {
    [
        item(
            WS_TABSTOP | WS_GROUP | WS_BORDER | ES_AUTOHSCROLL,
            (MARGIN, MARGIN, list_w, SEARCH_H),
            ID_SEARCH,
            Class::Atom(CLASS_EDIT),
            "",
        ),
        item(
            WS_TABSTOP
                | WS_VSCROLL
                | LBS_NOTIFY
                | LBS_OWNERDRAWFIXED
                | LBS_HASSTRINGS
                | LBS_NOINTEGRALHEIGHT,
            (
                MARGIN,
                MARGIN + SEARCH_H + SEARCH_GAP,
                list_w,
                area_h - SEARCH_H - SEARCH_GAP,
            ),
            ID_PAGE_LIST,
            Class::Atom(CLASS_LISTBOX),
            "",
        ),
    ]
}

/// 外側ダイアログのテンプレート項目と全体高。タブオーダーは 検索欄 → ページ一覧 → ページ領域(内部ページ) → 下段ボタン。
/// 左列(検索欄・ページ一覧)はページが 2 つ以上の場合のみ配置する
fn outer_items(spec: &SettingsDialogSpec, shape: Shape) -> (Vec<ItemDef>, i16) {
    let mut items = Vec::new();
    if shape.list_w > 0 {
        items.extend(left_column_items(shape.list_w, shape.area_h));
    }
    // ページの領域: ページ(子ダイアログ)を中に置き、はみ出す所を隠す。縦のスクロールバーはその右
    items.push(item(
        WS_CLIPCHILDREN | SS_LEFT,
        (shape.frame_x(), MARGIN, PAGE_W, shape.area_h),
        ID_FRAME,
        Class::Atom(CLASS_STATIC),
        "",
    ));
    items.push(item(
        SBS_VERT,
        (shape.frame_x() + PAGE_W, MARGIN, SCROLL_W, shape.area_h),
        ID_SCROLL,
        Class::Atom(CLASS_SCROLLBAR),
        "",
    ));
    let (footer_items, height) = footer(spec, shape.width(), MARGIN + shape.area_h);
    items.extend(footer_items);
    (items, height)
}

/// 外側ダイアログのスタイル(モーダルダイアログ枠)
const OUTER_STYLE: u32 = MODAL_STYLE;
/// ページ子ダイアログのスタイル(枠・タイトルバーなし)
const PAGE_STYLE: u32 = WS_CHILD | WS_CLIPSIBLINGS | DS_CONTROL | DS_SETFONT;

/// ダイアログテンプレートを構築する。サイズは `width` × `height`(ダイアログ単位)。`style`・`ex_style` はウィンドウスタイル
fn build_template(
    title: &str,
    items: &[ItemDef],
    (width, height): (i16, i16),
    (style, ex_style): (u32, u32),
) -> Vec<u16> {
    let mut t = Template::header(
        style,
        ex_style,
        items.len() as u16,
        (width, height),
        title,
        DIALOG_FONT_POINTS,
    );
    for d in items {
        t.item(
            d.style,
            (d.x, d.y, d.cx, d.cy),
            i32::from(d.id),
            d.class,
            &d.text,
        );
    }
    t.0
}

/// ダイアログプロシージャへ渡す状態
struct State<'a> {
    spec: &'a SettingsDialogSpec,
    /// コントロール通し番号ごとの種別(全ページ)
    kinds: Vec<Kind>,
    /// コントロール通し番号 → 所属ページ番号(ウィンドウ検索やエラー時のページ切替に使用)
    page_of: Vec<usize>,
    /// フォント項目の現在選択中のフォント(通し番号位置。その他は None)
    fonts: Vec<Option<FontChoice>>,
    validate: SettingsValidator<'a>,
    on_button: SettingsButtonHandler<'a>,
    /// 一覧編集で行追加・更新する際の単一行検証
    check_row: SettingsRowCheck<'a>,
    /// 一覧編集で行追加・更新する際の全体検証(既存行も含めた検査)
    check_list: SettingsListCheck<'a>,
    /// 子ダイアログで「閉じる」を押した際の検証
    validate_sub: SettingsSubValidator<'a>,
    /// キー割り当てコントロールのモデル API
    key_bindings: Option<&'a dyn KeyBindingsModel>,
    /// カスタムメニューコントロールのモデル API
    custom_menus: Option<&'a dyn CustomMenusModel>,
    toolbar: Option<&'a dyn ToolbarPageModel>,
    /// メインメニューコントロールのモデル API
    main_menu: Option<&'a dyn MainMenuPageModel>,
    /// インポート・エクスポート用ファイルダイアログの仕様
    files: Option<&'a dyn ImportExportFiles>,
    /// 複合コントロール自身のインポート・エクスポート API
    exchange: Option<&'a dyn PartExchange>,
    /// 子ダイアログを閉じた際の値(通し番号位置。未表示・他種別は None)
    subs: Vec<Option<Vec<SettingsValue>>>,
    /// 複合コントロール(一覧・色の表・強調キーワード)の状態(通し番号位置。他種別は None)
    parts: Vec<Option<Rc<parts::Part>>>,
    /// 複合コントロール連番 → コントロール通し番号
    part_fields: Vec<usize>,
    /// 色選択ダイアログのカスタムカラー 16 色(ダイアログ終了まで保持。初期値はすべて白)
    custom_colors: [COLORREF; 16],
    outcome: Option<SettingsOutcome>,
    /// 各ページの子ダイアログテンプレート(初回表示時まで保持)
    page_templates: Vec<Vec<u16>>,
    /// 各ページのウィンドウハンドル(初回表示時に遅延生成するため未生成ページは None)
    pages: Vec<Option<HWND>>,
    /// 現在表示中のページ番号
    current: Option<usize>,
    /// 外側ダイアログ
    outer: HWND,
    /// ページ領域(ページの親ウィンドウ)とそのスクロールバー
    frame: HWND,
    scrollbar: HWND,
    /// 検索欄とページ一覧(ページが 2 つ以上の場合のみ)
    search: Option<HWND>,
    list: Option<HWND>,
    /// 検索結果(検索欄に入力がある場合。None ならページ一覧を表示中)
    hits: Option<Vec<SettingsHit>>,
    /// 左一覧の表示行 `(主ラベル, 補足テキスト)`
    rows: Vec<(String, String)>,
    /// ページ内の縦スクロール位置(ピクセル。0 が先頭)
    scroll: i32,
    /// 見出し・ページタイトル用フォント(開く際に作成し閉じる際に破棄)
    shell_fonts: ShellFonts,
    /// 読み取り専用プレビュー欄の文字列生成関数
    preview: SettingsPreview<'a>,
    /// 初期値投入済みフラグ(これ以前の入力変更通知では有効・無効を再適用しない)
    ready: bool,
    /// 再適用中フラグ(欄テキスト更新に伴う変更通知での再入を防ぐ)
    busy: bool,
    /// 複合コントロール操作中フラグ(`with_part`)
    in_part: bool,
}

/// 見出し(太字)とページタイトル(やや大きめの太字)のフォント。開く際に作成し、閉じる際(`State` の drop 時)に破棄する
#[derive(Default)]
struct ShellFonts {
    heading: HFONT,
    title: HFONT,
}

impl Drop for ShellFonts {
    fn drop(&mut self) {
        for f in [self.heading, self.title] {
            if !f.is_invalid() {
                // SAFETY: 自前で作成したフォント。ダイアログ破棄後のため未使用
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(f.0));
                }
            }
        }
    }
}

impl State<'_> {
    /// フィールド通し番号 `n` が配置されたページウィンドウ。コントロール操作時は必ずここから取得する。
    /// 該当ページが未生成なら None
    fn page_wnd(&self, n: usize) -> Option<HWND> {
        self.pages.get(*self.page_of.get(n)?).copied().flatten()
    }

    /// 現在表示中のページウィンドウ
    fn current_page(&self) -> Option<HWND> {
        self.current
            .and_then(|c| self.pages.get(c).copied().flatten())
    }

    /// 左一覧の表示行をページタイトル一覧へ切り替える(検索結果はクリア)。選択行は現在ページ
    fn use_page_rows(&mut self) -> usize {
        self.hits = None;
        self.rows = self
            .spec
            .pages
            .iter()
            .map(|p| (p.title.clone(), String::new()))
            .collect();
        self.current.unwrap_or(0)
    }

    /// 左の一覧に出す行を、検索の結果にする
    fn use_hit_rows(&mut self, hits: Vec<SettingsHit>) {
        self.rows = hits
            .iter()
            .map(|h| (h.label.clone(), h.page_title.clone()))
            .collect();
        self.hits = Some(hits);
    }
}

/// ページ内スクロールのウィンドウハンドルと寸法(ピクセル)。値型なので、状態の借用終了後にウィンドウ操作へ渡せる
#[derive(Clone, Copy)]
struct Geo {
    page: HWND,
    scrollbar: HWND,
    /// ページ高(コンテンツ高)と領域高(可視高)
    content: i32,
    view: i32,
    pos: i32,
    /// 1 行分(スクロールバーの矢印・ホイールの単位)
    line: i32,
}

impl State<'_> {
    /// 現在ページのスクロール寸法を取得する。ウィンドウ情報の参照のみ(メッセージは送信しない)
    fn geo(&self) -> Option<Geo> {
        let page = self.current_page()?;
        let (mut p, mut v) = (RECT::default(), RECT::default());
        // SAFETY: ページ・領域はこのダイアログのウィンドウ。読み取りのみ
        unsafe {
            GetWindowRect(page, &raw mut p).ok()?;
            GetClientRect(self.frame, &raw mut v).ok()?;
            let dpi = GetDpiForWindow(self.outer).max(96) as i32;
            Some(Geo {
                page,
                scrollbar: self.scrollbar,
                content: p.bottom - p.top,
                view: v.bottom - v.top,
                pos: self.scroll,
                // 1 行 = 論理 12 画素(表示の倍率をかける)
                line: (dpi * 12 / 96).max(8),
            })
        }
    }
}

/// 複合コントロール(`Kind::Part`)の通し番号 `n` について、ウィンドウと状態をまとめて `f` を呼ぶ(非複合コントロールは None)。
/// 操作中に発生した通知(入力欄更新に伴う変更通知など)が再入した場合は重ねて実行せず None を返す
fn with_part<R>(
    sp: Sp,
    outer: HWND,
    n: usize,
    f: impl FnOnce(&parts::Ctx, &parts::Part, &SettingsField) -> R,
) -> Option<R> {
    if sp.with(|s| std::mem::replace(&mut s.in_part, true)) {
        return None;
    }
    let r = with_part_inner(sp, outer, n, f);
    sp.with(|s| s.in_part = false);
    r
}

/// `with_part` の再入チェックなし版。再描画通知(状態を読むだけ)向け。
/// コントロール状態は `Rc` で取り出すため(内部状態は各コントロールが短く借用する)、`f` 実行中はダイアログ状態を借用しない
fn with_part_inner<R>(
    sp: Sp,
    outer: HWND,
    n: usize,
    f: impl FnOnce(&parts::Ctx, &parts::Part, &SettingsField) -> R,
) -> Option<R> {
    let (spec, field, ordinal, page, checks, part) = sp.with(|s| {
        let spec = s.spec;
        let field = spec.fields().nth(n)?;
        let Kind::Part { ordinal } = *s.kinds.get(n)? else {
            return None;
        };
        let page = s.page_wnd(n)?;
        let part = s.parts.get(n)?.clone()?;
        Some((
            spec,
            field,
            ordinal,
            page,
            (
                s.check_row,
                s.check_list,
                s.key_bindings,
                s.custom_menus,
                s.toolbar,
                s.main_menu,
                s.files,
                s.exchange,
            ),
            part,
        ))
    })?;
    let (check_row, check_list, keys, menus, toolbar, main_menu, files, exchange) = checks;
    let cx = parts::Ctx {
        page,
        outer,
        n,
        ordinal,
        title: &spec.title,
        check_row,
        check_list,
        keys,
        menus,
        toolbar,
        main_menu,
        files,
        exchange,
        sp,
    };
    Some(f(&cx, &part, field))
}

/// ページを切り替えるキー: Ctrl+Tab・Ctrl+PageDown で次、Ctrl+Shift+Tab・Ctrl+PageUp で前
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageMove {
    Next,
    Prev,
}

fn page_move_key(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<PageMove> {
    if !ctrl || alt {
        return None;
    }
    match (vk, shift) {
        (KEY_TAB, false) | (KEY_NEXT, false) => Some(PageMove::Next),
        (KEY_TAB, true) | (KEY_PRIOR, false) => Some(PageMove::Prev),
        _ => None,
    }
}

/// 現在のページから次(`back` なら前)のページ番号を返す。端でラップする
fn step_page(current: usize, count: usize, back: bool) -> usize {
    if count == 0 {
        0
    } else if back {
        (current + count - 1) % count
    } else {
        (current + 1) % count
    }
}

thread_local! {
    /// ページ切り替えキーを受けるダイアログのハンドル値(なければ 0)
    static ACTIVE: Cell<isize> = const { Cell::new(0) };
}

/// 検索欄・ページの一覧のキー: Ctrl+F で検索欄へ、Enter・↓・Esc
const KEY_RETURN: u32 = 0x0D;
const KEY_ESCAPE: u32 = 0x1B;
const KEY_DOWN: u32 = 0x28;
const KEY_F: u32 = 0x46;
/// キーを押して入れる欄が使うキー: IME が処理中のキー・Backspace・Delete・F4、修飾キーの番号(Shift・Ctrl・Alt・Win と、左右の別)
const KEY_PROCESSKEY: u32 = 0xE5;
const KEY_BACK: u32 = 0x08;
const KEY_DELETE: u32 = 0x2E;
const KEY_F4: u32 = 0x73;
const KEY_MODIFIERS: [u32; 3] = [0x10, 0x11, 0x12];
const KEY_WINDOWS: [u32; 2] = [0x5B, 0x5C];
const KEY_SIDED_MODIFIERS: std::ops::RangeInclusive<u32> = 0xA0..=0xA5;

/// ダイアログのメッセージループ上のキー・ホイールをフックする(スレッド内限定)。
/// OS のダイアログでは Ctrl+Tab が通常の Tab として扱われるため、ダイアログ(および子ウィンドウ)宛てのキーだけをここで拾う。
/// Enter・↓・Esc・Ctrl+F の処理可否はダイアログ側に委ねる。ホイールはページ上のどのコントロール上でもページをスクロールさせる
/// (コントロール自身が消費する場合を除く)。別ウィンドウ(メッセージボックス等)のキーはそのまま通す
unsafe extern "system" fn msg_filter(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: `MSGF_DIALOGBOX` のとき、`lparam` は有効な `MSG` を指す
    unsafe {
        if code == MSGF_DIALOGBOX {
            let msg = &*(lparam.0 as *const MSG);
            let outer = HWND(ACTIVE.with(Cell::get) as *mut c_void);
            let ours =
                !outer.is_invalid() && (msg.hwnd == outer || IsChild(outer, msg.hwnd).as_bool());
            if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) && ours {
                let down = |vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| {
                    GetKeyState(i32::from(vk.0)) < 0
                };
                let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
                let vk = msg.wParam.0 as u32;
                let flags = (if ctrl { SHELL_KEY_CTRL } else { 0 })
                    | (if shift { SHELL_KEY_SHIFT } else { 0 })
                    | (if alt { SHELL_KEY_ALT } else { 0 });
                // キーを押して入れる欄は、欄が受けるキー(Alt+英字も)を欄が受ける(受けないキーは、欄が決める)。
                // ページの切り替え・検索欄へ移るキー・アクセスキーより先に、欄に渡す(読み取りだけの入力欄のときだけ)
                if is_read_only_edit(msg.hwnd) {
                    // IME が処理中のキー(`VK_PROCESSKEY`)は、押された本当のキーに直す
                    let real = if vk == KEY_PROCESSKEY {
                        ImmGetVirtualKey(msg.hwnd)
                    } else {
                        vk
                    };
                    let sent = SendMessageW(
                        outer,
                        WM_KEY_FIELD,
                        Some(WPARAM(real as usize | flags)),
                        Some(LPARAM(msg.hwnd.0 as isize)),
                    );
                    if sent.0 != 0 {
                        return LRESULT(1);
                    }
                }
                if msg.message != WM_KEYDOWN {
                    return CallNextHookEx(None, code, wparam, lparam);
                }
                if let Some(m) = page_move_key(vk, ctrl, shift, alt) {
                    let back = usize::from(m == PageMove::Prev);
                    if SendMessageW(outer, WM_PAGE_MOVE, Some(WPARAM(back)), None).0 != 0 {
                        return LRESULT(1);
                    }
                } else if matches!(vk, KEY_RETURN | KEY_ESCAPE | KEY_DOWN | KEY_F) {
                    let sent = SendMessageW(
                        outer,
                        WM_SHELL_KEY,
                        Some(WPARAM(vk as usize | flags)),
                        Some(LPARAM(msg.hwnd.0 as isize)),
                    );
                    if sent.0 != 0 {
                        return LRESULT(1);
                    }
                }
            }
            if msg.message == WM_MOUSEWHEEL && !outer.is_invalid() {
                // 回転の量は上位 16 ビット、位置は画面の座標(下位が x・上位が y)
                let delta = i32::from((msg.wParam.0 >> 16) as u16 as i16);
                let at = POINT {
                    x: i32::from(msg.lParam.0 as u16 as i16),
                    y: i32::from((msg.lParam.0 >> 16) as u16 as i16),
                };
                let under = WindowFromPoint(at);
                if !under.is_invalid()
                    && (under == outer || IsChild(outer, under).as_bool())
                    && SendMessageW(
                        outer,
                        WM_SHELL_WHEEL,
                        Some(WPARAM(delta as isize as usize)),
                        Some(LPARAM(under.0 as isize)),
                    )
                    .0 != 0
                {
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// メッセージフックをスコープ中だけ有効化する(どの経路で閉じても `Drop` で解除する)。
/// 2 番目のフィールドは導入前の `ACTIVE`(ダイアログから子設定ダイアログを開いた際、終了後に所有者を復元する)
struct MsgHook(Option<HHOOK>, isize);

impl MsgHook {
    fn install() -> Self {
        let before = ACTIVE.with(Cell::get);
        // SAFETY: このスレッド限定のフック。コールバックは上の `msg_filter`
        let hook = unsafe {
            SetWindowsHookExW(WH_MSGFILTER, Some(msg_filter), None, GetCurrentThreadId()).ok()
        };
        Self(hook, before)
    }
}

impl Drop for MsgHook {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: 自身でインストールしたフック
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        let before = self.1;
        ACTIVE.with(|a| a.set(before));
    }
}

/// メッセージボックスを出す(ダイアログは閉じない)。`style` はボタンとアイコン。押されたボタンを返す
fn message_box(
    hdlg: HWND,
    message: &str,
    title: &str,
    style: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    let (message_w, title_w) = (to_wide(message), to_wide(title));
    // SAFETY: hdlg は処理中のダイアログ。文字列は NUL 終端で、呼び出しの間だけ有効
    unsafe {
        MessageBoxW(
            Some(hdlg),
            PCWSTR(message_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
        )
    }
}

/// 参照ボタンで表示する OS ダイアログの仕様。タイトルはコントロールの `title`。初期フォルダーは入力欄の `current` が
/// 既存フォルダー(ファイル指定ならその親フォルダー)の場合のみ設定する
fn browse_dialog(kind: PathKind, title: &str, current: &str) -> DialogSpec {
    let current = Path::new(current.trim());
    let folder = match kind {
        PathKind::Folder => Some(current),
        PathKind::File | PathKind::HelpFile | PathKind::HtmlHelpFile => current.parent(),
    }
    .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
    .map(Path::to_path_buf);
    DialogSpec {
        title: title.to_string(),
        folder,
        filters: browse_filters(kind),
        ..DialogSpec::default()
    }
}

/// 参照のダイアログの、ファイルの種類(先頭が既定)。ヘルプのファイルだけが、種類と「すべて」を持つ
fn browse_filters(kind: PathKind) -> Vec<FileFilter> {
    let (name, pattern) = match kind {
        PathKind::HelpFile => (Id::FilterHelp, HELP_FILE_PATTERN),
        PathKind::HtmlHelpFile => (Id::FilterHtmlHelp, HTML_HELP_FILE_PATTERN),
        PathKind::File | PathKind::Folder => return Vec::new(),
    };
    vec![
        FileFilter {
            name: tr(name).to_string(),
            pattern: pattern.to_string(),
        },
        FileFilter {
            name: tr(Id::FilterAllFiles).to_string(),
            pattern: ALL_FILES_PATTERN.to_string(),
        },
    ]
}

/// ヘルプのファイルを選ぶ種類のパターン
const HELP_FILE_PATTERN: &str = "*.hlp;*.chm";
/// HTML ヘルプのファイルを選ぶ種類のパターン
const HTML_HELP_FILE_PATTERN: &str = "*.chm;*.col";

/// 参照ボタン: ファイル・フォルダー選択ダイアログを表示し、選択パスを入力欄(通し番号 `n`)へ設定する
fn browse(hdlg: HWND, sp: Sp, n: usize) {
    let (spec, page) = sp.with(|s| (s.spec, s.page_wnd(n)));
    let (Some(page), Some(SettingsField::Path { kind, title, .. })) = (page, spec.fields().nth(n))
    else {
        return;
    };
    let id = ID_FIELD_BASE + n as i32;
    let dialog = browse_dialog(*kind, title, &get_text(page, id));
    let owner = NativeWindow(hdlg.0 as isize);
    let picked = match kind {
        PathKind::Folder => WinFileDialog.pick_folder(owner, &dialog),
        PathKind::File | PathKind::HelpFile | PathKind::HtmlHelpFile => {
            WinFileDialog.open_file(owner, &dialog)
        }
    };
    if let Ok(Some(path)) = picked {
        set_text(page, id, &path.display().to_string());
    }
}

/// ボタンコントロールが押された。閉じるボタンなら OK と同じ終了処理(`try_finish`)、そうでなければ `run_button`
///
/// # Safety
/// `hdlg` は処理中の外側ダイアログ
unsafe fn press(hdlg: HWND, sp: Sp, n: usize) {
    let spec = sp.with(|s| s.spec);
    if let Some(SettingsField::SaveFile { file, .. }) = spec.fields().nth(n) {
        save_new_file(hdlg, sp, n, file);
        return;
    }
    let Some(SettingsField::Button {
        action,
        confirm,
        closes,
        ..
    }) = spec.fields().nth(n)
    else {
        return;
    };
    if !*closes {
        run_button(hdlg, sp, *action, confirm.as_deref());
        return;
    }
    if let Some(confirm) = confirm
        && message_box(
            hdlg,
            confirm,
            &spec.title,
            MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
        ) != IDYES
    {
        return;
    }
    // SAFETY: 呼び出し側が保証する
    unsafe { try_finish(hdlg, sp, SettingsAction::OkAnd(*action)) };
}

/// 新規ファイル書き出しボタン(通し番号 `n`): 呼び出し側指定のフォルダーとファイル名で
/// 保存ダイアログを表示し、選択先へ書き込んで結果を通知する。ダイアログは閉じない
fn save_new_file(hdlg: HWND, sp: Sp, n: usize, file: &SettingsFileTexts) {
    let (spec, exchange) = sp.with(|s| (s.spec, s.exchange));
    let Some(exchange) = exchange else {
        return;
    };
    let notify = |message: &str, icon: u32| {
        message_box(hdlg, message, &spec.title, MESSAGEBOX_STYLE(MB_OK.0 | icon));
    };
    let (folder, name) = match exchange.save_target(n) {
        Some(Ok(target)) => target,
        Some(Err(message)) => return notify(&message, MB_ICONWARNING.0),
        None => return,
    };
    let mut file = file.clone();
    file.export_file_name = name;
    let Some(Ok(path)) = choose_export_file(hdlg, &file, &FixedFolder(folder)) else {
        return;
    };
    match exchange.save_new(n, &path) {
        Ok(message) => notify(&message, MB_ICONINFORMATION.0),
        Err(message) => notify(&message, MB_ICONWARNING.0),
    }
}

/// OK と同じ終了処理: 全ページの値を読み取って検証し、エラーがあれば通知して該当ページ・コントロールへ移動する(閉じない)。
/// 検証通過時は `action` 付きで結果を格納して閉じる。未生成ページの値は初期値として読む
///
/// # Safety
/// `hdlg` は処理中の外側ダイアログ
unsafe fn try_finish(hdlg: HWND, sp: Sp, action: SettingsAction) {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let values = read_values(sp, true);
        let validate = sp.with(|s| s.validate);
        if let Some(invalid) = validate(&values) {
            // 通知後、対象コントロールのページへ切り替えてフォーカスを移す(ダイアログは閉じない)
            message_box(
                hdlg,
                &invalid.message,
                &invalid.title,
                MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONWARNING.0),
            );
            // 対象コントロールのページへ切り替え(検索結果表示中ならページ一覧へ戻す)、可視領域までスクロールする
            let n = invalid.field;
            let ptr = sp.0;
            let search = sp.with(|s| s.search.filter(|_| s.hits.is_some()));
            if let Some(search) = search {
                let _ = SetWindowTextW(search, w!(""));
            }
            if let Some(p) = sp.with(|s| s.page_of.get(n).copied()) {
                show_page(ptr, p);
            }
            if let Some(h) = sp.with(|s| field_target(s, n)) {
                SendMessageW(
                    hdlg,
                    WM_NEXTDLGCTL,
                    Some(WPARAM(h.0 as usize)),
                    Some(LPARAM(1)),
                );
                // 入力欄なら、全部を選んでおく
                SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                reveal(ptr, h);
            }
            return;
        }
        sp.with(|s| s.outcome = Some(SettingsOutcome { action, values }));
        let _ = EndDialog(hdlg, 1);
    }
}

/// ボタン押下処理: 確認文 `confirm` があればはい/いいえで確認し(いいえなら中断)、
/// 呼び出し側のコールバック(`action`)を実行し、返却された通知文があればメッセージボックスで表示する
fn run_button(hdlg: HWND, sp: Sp, action: u32, confirm: Option<&str>) {
    let (spec, on_button) = sp.with(|s| (s.spec, s.on_button));
    let title = &spec.title;
    if let Some(confirm) = confirm
        && message_box(
            hdlg,
            confirm,
            title,
            MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONQUESTION.0),
        ) != IDYES
    {
        return;
    }
    if let Some(message) = on_button(action) {
        message_box(
            hdlg,
            &message,
            title,
            MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONINFORMATION.0),
        );
    }
}

/// 下の段の左のボタン: ボタンの下にメニューを出して、選んだ項目の処理を呼ぶ。ダイアログは閉じない
fn footer_menu(hdlg: HWND, sp: Sp, button: &SettingsFooterButton) {
    let files = sp.with(|s| s.files);
    let items = [
        PopupItem::new(button.open_text.clone(), false),
        PopupItem::new(button.reset_text.clone(), false)
            .enabled(files.is_some_and(ImportExportFiles::has_folder)),
    ];
    // SAFETY: hdlg は処理中のダイアログ。ボタンはその子コントロール
    let (rect, dpi) = unsafe {
        let Ok(h) = GetDlgItem(Some(hdlg), ID_FOOTER_BUTTON) else {
            return;
        };
        let mut rect = RECT::default();
        if GetWindowRect(h, &raw mut rect).is_err() {
            return;
        }
        (rect, GetDpiForWindow(hdlg))
    };
    let at = POINT {
        x: rect.left,
        y: rect.bottom,
    };
    let action = match crate::popup::track_popup(hdlg, dpi, &items, at) {
        Ok(Some(0)) => button.action,
        Ok(Some(1)) => button.reset_action,
        _ => return,
    };
    run_button(hdlg, sp, action, None);
}

/// ページ `p`(ウィンドウは `hdlg`)のコントロールへ初期値を設定する
///
/// # Safety
/// ページ `p` を作成した直後で、`outer` は外側ダイアログ、`hdlg` は作成したページウィンドウ
unsafe fn init_values(outer: HWND, sp: Sp, p: usize, hdlg: HWND) {
    let (spec, page_of) = sp.with(|s| (s.spec, s.page_of.clone()));
    for (i, field) in spec.fields().enumerate() {
        if page_of.get(i) != Some(&p) {
            continue;
        }
        let id = ID_FIELD_BASE + i as i32;
        let kind = sp.with(|s| s.kinds[i]);
        // SAFETY: id のコントロールはテンプレートで作成済み
        unsafe {
            match field {
                SettingsField::Check { value, .. } | SettingsField::InlineCheck { value, .. } => {
                    set_check(hdlg, id, *value);
                }
                SettingsField::Number {
                    value, min, max, ..
                } => {
                    // 上下ボタンの範囲を先に決めてから、入力欄の文字を入れる(範囲を決めると入力欄が書き換わるため)
                    if let Ok(updown) = find_updown(hdlg, id) {
                        SendMessageW(
                            updown,
                            UDM_SETRANGE32,
                            Some(WPARAM(*min as isize as usize)),
                            Some(LPARAM(*max as isize)),
                        );
                    }
                    set_text(hdlg, id, &value.to_string());
                }
                SettingsField::Choice {
                    options, selected, ..
                } => {
                    for o in options {
                        let w = to_wide(o);
                        SendDlgItemMessageW(
                            hdlg,
                            id,
                            CB_ADDSTRING,
                            WPARAM(0),
                            LPARAM(w.as_ptr() as isize),
                        );
                    }
                    SendDlgItemMessageW(hdlg, id, CB_SETCURSEL, WPARAM(*selected), LPARAM(0));
                }
                SettingsField::Font { current, .. } => {
                    set_text(hdlg, ID_AUX_BASE + i as i32, &current.display());
                }
                SettingsField::Text { value, max_len, .. } => {
                    SendDlgItemMessageW(hdlg, id, EM_LIMITTEXT, WPARAM(*max_len), LPARAM(0));
                    set_text(hdlg, id, value);
                }
                SettingsField::HotKey {
                    value, none_text, ..
                } => {
                    // 空のときは、欄に「なし」を薄く出す(フォーカスがあっても出す)
                    let cue = to_wide(none_text);
                    SendDlgItemMessageW(
                        hdlg,
                        id,
                        EM_SETCUEBANNER,
                        WPARAM(1),
                        LPARAM(cue.as_ptr() as isize),
                    );
                    set_text(hdlg, id, value);
                }
                SettingsField::Path { value, .. } => set_text(hdlg, id, value),
                SettingsField::Radio { selected, .. } => {
                    // 選ぶ番号が範囲の外なら、先頭を選ぶ(値を読むとき、必ず 1 つが選ばれているようにする)
                    if let Kind::Radio { first_extra, count } = kind
                        && count > 0
                    {
                        let at = if *selected < count { *selected } else { 0 };
                        set_check(hdlg, radio_id(i, first_extra, at), true);
                    }
                }
                // 読み取りだけの欄の文字は、開いたあとに `refresh` が入れる
                SettingsField::Button { .. }
                | SettingsField::SaveFile { .. }
                | SettingsField::Preview { .. }
                | SettingsField::Note { .. }
                | SettingsField::Sub { .. } => {}
                SettingsField::List { .. }
                | SettingsField::Colors { .. }
                | SettingsField::KeywordSets { .. }
                | SettingsField::KeywordPick { .. }
                | SettingsField::KeyBindings { .. }
                | SettingsField::CustomMenus { .. }
                | SettingsField::ToolbarSet { .. }
                | SettingsField::MainMenuTree { .. } => {
                    with_part(sp, outer, i, parts::init);
                }
            }
        }
    }
}

/// 入力欄 `edit_id` に付いている上下ボタン(テンプレートで入力欄のすぐ後ろに作ってある)
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn find_updown(hdlg: HWND, edit_id: i32) -> std::result::Result<HWND, ()> {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetWindow};
    // SAFETY: hdlg は処理中のダイアログ。入力欄の次の兄弟が上下ボタン
    unsafe {
        let edit = GetDlgItem(Some(hdlg), edit_id).map_err(|_| ())?;
        GetWindow(edit, GW_HWNDNEXT).map_err(|_| ())
    }
}

/// 未生成ページのコントロール値(開いた時点の初期値)。ウィンドウ参照なしで決まる種別のみ Some
/// (フォント・子ダイアログ・複合コントロール・ボタン等は既存の読み込み方式のまま)
fn unmade_value(field: &SettingsField) -> Option<SettingsValue> {
    Some(match field {
        SettingsField::Check { value, .. } | SettingsField::InlineCheck { value, .. } => {
            SettingsValue::Check(*value)
        }
        SettingsField::Number { value, .. } => SettingsValue::Number(value.to_string()),
        // 選択インデックスが範囲外なら先頭(ウィンドウ経由で読み取った場合と同じ)
        SettingsField::Choice {
            options, selected, ..
        }
        | SettingsField::Radio {
            options, selected, ..
        } => SettingsValue::Choice(if *selected < options.len() {
            *selected
        } else {
            0
        }),
        SettingsField::Text { value, .. }
        | SettingsField::HotKey { value, .. }
        | SettingsField::Path { value, .. } => SettingsValue::Text(value.clone()),
        _ => return None,
    })
}

/// 現在のコントロール値を読み取る(数値欄は入力文字列のまま)。`heavy` が false なら、一覧・配色表・強調キーワード
/// セットはコピーせず `Unused` を返す(有効・無効の再適用ごとに語群全体をコピーしないため)。
/// 未生成ページのコントロールはウィンドウを読まず初期値を返す
///
/// # Safety
/// `sp` は処理中のダイアログ状態
unsafe fn read_values(sp: Sp, heavy: bool) -> Vec<SettingsValue> {
    // 種別とページウィンドウは先に取り出し、ウィンドウ読み取り中は状態を借用しない
    let (spec, kinds, pages): (_, Vec<Kind>, Vec<Option<HWND>>) = sp.with(|s| {
        (
            s.spec,
            s.kinds.clone(),
            (0..s.kinds.len()).map(|i| s.page_wnd(i)).collect(),
        )
    });
    let fields: Vec<&SettingsField> = spec.fields().collect();
    let mut out = Vec::with_capacity(kinds.len());
    for (i, kind) in kinds.iter().enumerate() {
        let id = ID_FIELD_BASE + i as i32;
        if pages[i].is_none()
            && let Some(value) = fields.get(i).and_then(|f| unmade_value(f))
        {
            out.push(value);
            continue;
        }
        let hdlg = pages[i].unwrap_or_default();
        // SAFETY: 参照対象のページは作成済みで、id のコントロールはテンプレートで作成済み
        unsafe {
            out.push(match kind {
                Kind::Check => SettingsValue::Check(is_checked(hdlg, id)),
                Kind::Number => SettingsValue::Number(get_text(hdlg, id)),
                Kind::Choice => {
                    let cur = SendDlgItemMessageW(hdlg, id, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                    SettingsValue::Choice(cur.max(0) as usize)
                }
                Kind::Font => {
                    SettingsValue::Font(sp.with(|s| s.fonts[i].clone()).unwrap_or(FontChoice {
                        face: String::new(),
                        size_pt: 0.0,
                    }))
                }
                Kind::Text | Kind::HotKey | Kind::Path => SettingsValue::Text(get_text(hdlg, id)),
                Kind::Radio { first_extra, count } => SettingsValue::Choice(
                    (0..*count)
                        .find(|&k| is_checked(hdlg, radio_id(i, *first_extra, k)))
                        .unwrap_or(0),
                ),
                Kind::Button | Kind::Preview | Kind::Note => SettingsValue::Unused,
                // 子のダイアログを開いていなければ、開いたときの値のまま
                Kind::Sub => SettingsValue::Sub(sp.with(|s| {
                    s.subs
                        .get(i)
                        .and_then(Clone::clone)
                        .or_else(|| match s.spec.fields().nth(i) {
                            Some(SettingsField::Sub { spec, .. }) => Some(spec.initial_values()),
                            _ => None,
                        })
                        .unwrap_or_default()
                })),
                Kind::Part { .. } => sp
                    .with(|s| s.parts.get(i).and_then(Option::as_ref).cloned())
                    .map_or(SettingsValue::Unused, |p| parts::value(&p, heavy)),
            });
        }
    }
    out
}

/// 子ダイアログを開くボタン(通し番号 `n`)が押された: 前回閉じた時点の値で子を、`outer` 所有のモーダルとして開く。
/// 「閉じる」で検証を通過した場合のみ親の状態へ反映する(親の OK まで保存はしない)。Esc・タイトルバーの閉じるは破棄する。
/// 小型ダイアログ表示中はメッセージフックの所有者を差し替える(終了後に `MsgHook` が復元する)
fn open_sub(outer: HWND, sp: Sp, n: usize) {
    let (spec, last, validate_sub, check_row, check_list, files, exchange) = sp.with(|s| {
        (
            s.spec,
            s.subs.get(n).and_then(Option::as_ref).cloned(),
            s.validate_sub,
            s.check_row,
            s.check_list,
            s.files,
            s.exchange,
        )
    });
    let Some(SettingsField::Sub { spec: child, .. }) = spec.fields().nth(n) else {
        return;
    };
    let shown = match &last {
        Some(values) => child.with_values(values),
        None => (**child).clone(),
    };
    let validate = |values: &[SettingsValue]| validate_sub(n, values);
    let checks = SettingsChecks {
        row: check_row,
        list: check_list,
        sub: &|_, _| None,
        key_bindings: None,
        custom_menus: None,
        toolbar: None,
        main_menu: None,
        files,
        exchange,
    };
    let result = WinSettingsDialog.show(
        NativeWindow(outer.0 as isize),
        &shown,
        &validate,
        &|_| None,
        &|_, _| String::new(),
        checks,
    );
    if let Ok(Some(o)) = result
        && matches!(o.action, SettingsAction::Ok)
    {
        sp.with(|s| {
            if let Some(slot) = s.subs.get_mut(n) {
                *slot = Some(o.values);
            }
        });
    }
}

/// コントロールに付属するボタン(フォント・参照・ボタン項目)が押された。`outer` は外側ダイアログ(OS ダイアログ・メッセージボックスの所有者)。
/// 処理したら true
///
/// # Safety
/// `outer` は処理中の外側ダイアログ
unsafe fn field_button(outer: HWND, sp: Sp, id: i32) -> bool {
    let (spec, count) = sp.with(|s| (s.spec, s.kinds.len() as i32));
    // フォントコントロールの「既定に戻す」: 表示と値を既定フォントに戻す
    if let Some(i) = id
        .checked_sub(ID_FIELD_BASE)
        .filter(|&i| (0..count).contains(&i))
        && matches!(sp.with(|s| s.kinds[i as usize]), Kind::Font)
    {
        let i = i as usize;
        let to = match spec.fields().nth(i) {
            Some(SettingsField::Font {
                reset: Some(reset), ..
            }) => reset.to.clone(),
            _ => return false,
        };
        if let Some(page) = sp.with(|s| s.page_wnd(i)) {
            set_text(page, ID_AUX_BASE + i as i32, &to.display());
        }
        sp.with(|s| s.fonts[i] = Some(to));
        return true;
    }
    let Some(i) = id
        .checked_sub(ID_BUTTON_BASE)
        .filter(|&i| (0..count).contains(&i))
    else {
        return false;
    };
    let i = i as usize;
    match sp.with(|s| s.kinds[i]) {
        // OS のフォントのダイアログを出して、表示を替える
        Kind::Font => {
            if let Some(current) = sp.with(|s| s.fonts[i].clone())
                && let Ok(Some(chosen)) = choose_font(outer, &current)
            {
                if let Some(page) = sp.with(|s| s.page_wnd(i)) {
                    set_text(page, ID_AUX_BASE + i as i32, &chosen.display());
                }
                sp.with(|s| s.fonts[i] = Some(chosen));
            }
        }
        Kind::Path => browse(outer, sp, i),
        // SAFETY: `outer` は処理中の外のダイアログ
        Kind::Button => unsafe { press(outer, sp, i) },
        Kind::Sub => open_sub(outer, sp, i),
        _ => return false,
    }
    true
}

/// コントロール `n` に属するウィンドウ(ラベル・単位・上下ボタン・付属ボタン・ラジオボタン含む)の有効・無効を切り替える。
/// 所属ページが未生成なら何もしない(生成時に適用する)
///
/// # Safety
/// `sp` は処理中のダイアログ状態
unsafe fn set_field_enabled(sp: Sp, n: usize, on: bool) {
    let (page, kind, outer) = sp.with(|s| (s.page_wnd(n), s.kinds[n], s.outer));
    let Some(page) = page else {
        return;
    };
    if matches!(kind, Kind::Part { .. }) {
        // 複合コントロールは内部状態(選択行等)と合わせて自身で適用する
        let _ = with_part(sp, outer, n, |cx, part, f| {
            parts::set_enabled(cx, part, f, on);
        });
        return;
    }
    let mut ids = vec![
        ID_FIELD_BASE + n as i32,
        ID_AUX_BASE + n as i32,
        ID_BUTTON_BASE + n as i32,
        ID_LABEL_BASE + n as i32,
        ID_UNIT_BASE + n as i32,
    ];
    if let Kind::Radio { first_extra, count } = kind {
        ids.extend((1..count).map(|k| radio_id(n, first_extra, k)));
    }
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        for id in ids {
            if let Ok(h) = GetDlgItem(Some(page), id) {
                let _ = EnableWindow(h, on);
            }
        }
        if matches!(kind, Kind::Number)
            && let Ok(updown) = find_updown(page, ID_FIELD_BASE + n as i32)
        {
            let _ = EnableWindow(updown, on);
        }
    }
}

/// 現在のコントロール値から、有効・無効状態と読み取り専用プレビュー欄のテキストを再適用する。
/// `WM_INITDIALOG` 末尾、値変更時、およびページ生成時に呼ぶ。未生成ページのコントロールはスキップする
///
/// # Safety
/// `sp` は処理中のダイアログの状態
unsafe fn refresh(sp: Sp) {
    // 再適用中フラグを立てる(更新中に飛んでくる変更通知による再入を防ぐ)
    let start = sp.with(|s| {
        if !s.ready || s.busy {
            return false;
        }
        s.busy = true;
        true
    });
    if !start {
        return;
    }
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let values = read_values(sp, false);
        let (spec, count, preview) = sp.with(|s| (s.spec, s.kinds.len(), s.preview));
        let flags = enabled_flags(count, &spec.enables, &values);
        for (n, on) in flags.into_iter().enumerate() {
            set_field_enabled(sp, n, on);
        }
        for n in 0..count {
            let (page, kind) = sp.with(|s| (s.page_wnd(n), s.kinds[n]));
            let Some(page) = page else {
                continue;
            };
            if matches!(kind, Kind::Preview) {
                let text = preview(&values, n);
                let id = ID_FIELD_BASE + n as i32;
                if get_text(page, id) != text {
                    set_text(page, id, &text);
                }
            }
        }
    }
    sp.with(|s| s.busy = false);
}

/// 状態を `&mut` 借用したままウィンドウ操作を行わないよう、操作に必要な値は先にコピーして取り出す。
/// 状態の所有者は、ダイアログプロシージャが `GWLP_USERDATA` から取得する生ポインタ
type StatePtr = *mut State<'static>;

/// 状態へのポインタ。`with` で短時間だけ借用する
#[derive(Clone, Copy)]
struct Sp(StatePtr);

impl Sp {
    /// 状態を借用して `f` を呼ぶ。借用中はウィンドウへメッセージを送る操作(`SendMessageW`・`SetFocus`・`EnableWindow`・
    /// テキスト設定・ダイアログやメッセージボックスの表示)を行わないこと(送信先プロシージャが同じ状態を二重借用するため)。
    /// また、この関数を入れ子に呼ばないこと
    fn with<R>(self, f: impl FnOnce(&mut State<'static>) -> R) -> R {
        // SAFETY: ダイアログが閉じるまで有効な `State` を指す。借用は `f` の間のみ
        f(unsafe { &mut *self.0 })
    }
}

/// ページ `to` を見せる(今のページは隠す)。まだ作っていないページは、ここで作る。
/// 最後に見たページの記録と、左の一覧の選びも合わせ、スクロールは先頭に戻す。
/// ページの切り替え(一覧・キー・検索・検証の誤り・開くとき)は、すべてここを通す。
/// 隠すページの中にフォーカスがあれば、隠す前に左の一覧(無ければ領域)へ移す。
/// ページを作れなければ、何もしない(今のページのまま)
///
/// # Safety
/// `ptr` は処理中のダイアログの状態
unsafe fn show_page(ptr: StatePtr, to: usize) {
    // 初めて見せるページは、ここで作る
    // SAFETY: 呼び出し側が保証する
    let to = unsafe { to.min((*ptr).pages.len().saturating_sub(1)) };
    // SAFETY: 同上
    if !unsafe { make_page(ptr, to) } {
        return;
    }
    // 状態はここで更新して借用を終える(ウィンドウ操作は更新後の値のみで行う)
    // SAFETY: 呼び出し側が保証する
    let shown = unsafe {
        let st = &mut *ptr;
        let hide = st.current.filter(|&c| c != to).and_then(|c| st.pages[c]);
        st.current = Some(to);
        st.spec.page.set(to);
        st.pages[to].map(|show| (hide, show, st.list, (st.hits.is_none()).then_some(to)))
    };
    let Some((hide, show, list, row)) = shown else {
        return;
    };
    // SAFETY: ページ・一覧はこのダイアログのウィンドウ
    unsafe {
        if let Some(h) = hide {
            // フォーカスが非表示にするページ内にあれば左一覧へ移す(一覧が無ければダイアログ側が選択する)
            if IsChild(h, GetFocus()).as_bool()
                && let Some(to_focus) = list
            {
                let _ = SetFocus(Some(to_focus));
            }
            let _ = ShowWindow(h, SW_HIDE);
        }
        let _ = ShowWindow(show, SW_SHOW);
        if let (Some(list), Some(row)) = (list, row) {
            // 検索結果表示中でない場合のみ一覧選択をページへ合わせる(選択変更通知は送出されない)
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(row)), Some(LPARAM(0)));
        }
        set_scroll(ptr, 0);
    }
}

/// ページ内スクロール位置を `pos` へ設定する(範囲内にクランプ): ページウィンドウ位置とスクロールバーを同期する
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn set_scroll(ptr: StatePtr, pos: i32) {
    // SAFETY: 呼び出し側が保証する。借用は値を取り出すまで
    let Some(g) = (unsafe { (*ptr).geo() }) else {
        return;
    };
    let pos = clamp_scroll(pos, g.content, g.view);
    // SAFETY: 同上
    unsafe { (*ptr).scroll = pos };
    // SAFETY: ページ・スクロールバーはこのダイアログのウィンドウ
    unsafe {
        let _ = SetWindowPos(
            g.page,
            None,
            0,
            -pos,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: (g.content - 1).max(0),
            nPage: g.view.max(0) as u32,
            nPos: pos,
            nTrackPos: 0,
        };
        SetScrollInfo(g.scrollbar, SB_CTL, &raw const info, true);
        // スクロールの要らないページでは、スクロールバーを隠す
        let _ = ShowWindow(
            g.scrollbar,
            if g.content > g.view { SW_SHOW } else { SW_HIDE },
        );
    }
}

/// `target`(現在ページ内のコントロール)を可視領域までスクロールする。ページ外なら何もしない
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn reveal(ptr: StatePtr, target: HWND) {
    // SAFETY: 呼び出し側が保証する。借用は値を取り出すまで
    let Some(g) = (unsafe { (*ptr).geo() }) else {
        return;
    };
    // SAFETY: ウィンドウはこのダイアログのもの。座標読み取りのみ
    let pos = unsafe {
        if !IsChild(g.page, target).as_bool() {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(target, &raw mut r).is_err() {
            return;
        }
        // ページの座標(ページの動きによらない)にする
        let mut at = [
            POINT {
                x: r.left,
                y: r.top,
            },
            POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        MapWindowPoints(None, Some(g.page), &mut at);
        scroll_into_view(g.pos, (g.content, g.view), (at[0].y, at[1].y), g.line / 2)
    };
    if pos != g.pos {
        // SAFETY: 同上
        unsafe { set_scroll(ptr, pos) };
    }
}

/// コントロール `n` へフォーカスを移し、可視領域までスクロールする。フォーカス不可ならスクロールのみ行う
///
/// # Safety
/// `ptr` は処理中のダイアログ状態。対象ページを表示した後に呼ぶこと
unsafe fn focus_field(ptr: StatePtr, n: usize) {
    // SAFETY: 呼び出し側が保証する。借用はウィンドウハンドルを取り出すまで
    let Some(target) = (unsafe { field_target(&*ptr, n) }) else {
        return;
    };
    // SAFETY: target はこのダイアログのウィンドウ
    unsafe {
        let _ = SetFocus(Some(target));
        reveal(ptr, target);
    }
}

/// コントロール `n` のフォーカス移動先ウィンドウ。本体、なければ(フォント等)付属ボタン。
/// 複合コントロール(一覧・配色表等)は主ウィンドウ。ページ未生成なら None
fn field_target(st: &State, n: usize) -> Option<HWND> {
    let page = st.page_wnd(n)?;
    let mut candidates = vec![ID_FIELD_BASE + n as i32, ID_BUTTON_BASE + n as i32];
    if let Some(Kind::Part { ordinal }) = st.kinds.get(n) {
        candidates.insert(0, parts::main_id(*ordinal));
    }
    candidates.into_iter().find_map(|id| {
        // SAFETY: page はこのダイアログのページ
        unsafe { GetDlgItem(Some(page), id).ok() }
    })
}

/// 見出し・ページタイトルのフォントを作成する(ダイアログフォントの太字。ページタイトルは約 1.4 倍サイズ)
///
/// # Safety
/// `hdlg` は処理中のダイアログ
unsafe fn make_fonts(hdlg: HWND) -> ShellFonts {
    // SAFETY: hdlg は有効なウィンドウ。作成したフォントは `ShellFonts` の `Drop` で破棄する
    unsafe {
        // ダイアログのフォント(取得できなければ下段ボタンのフォント)
        let mut base = SendMessageW(hdlg, WM_GETFONT, None, None).0;
        if base == 0
            && let Ok(ok) = GetDlgItem(Some(hdlg), IDOK.0)
        {
            base = SendMessageW(ok, WM_GETFONT, None, None).0;
        }
        let mut lf = LOGFONTW::default();
        if base == 0
            || GetObjectW(
                HGDIOBJ(base as *mut c_void),
                size_of::<LOGFONTW>() as i32,
                Some((&raw mut lf).cast::<c_void>()),
            ) == 0
        {
            return ShellFonts::default();
        }
        lf.lfWeight = 700;
        let heading = CreateFontIndirectW(&raw const lf);
        lf.lfHeight = lf.lfHeight * 14 / 10;
        let title = CreateFontIndirectW(&raw const lf);
        ShellFonts { heading, title }
    }
}

/// 左の一覧にある 1 行の高さ(画素)。`two_lines` なら 2 行の行(検索の結果)。文字の高さの約 1.8 倍(2 行は約 2.8 倍)
///
/// # Safety
/// `list` は処理中のダイアログの一覧
unsafe fn list_row_height(list: HWND, two_lines: bool) -> i32 {
    // SAFETY: list は有効なウィンドウ。取得した DC は必ず解放する
    unsafe {
        let hdc = GetDC(Some(list));
        let font = SendMessageW(list, WM_GETFONT, None, None).0;
        let old = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut c_void)));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &raw mut tm);
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        ReleaseDC(Some(list), hdc);
        let h = tm.tmHeight.max(12);
        if two_lines { h * 28 / 10 } else { h * 18 / 10 }
    }
}

/// 左の一覧の中身を `rows` に入れ替える。`select` の行を選ぶ(無ければ選ばない)
///
/// # Safety
/// `list` は処理中のダイアログの一覧
unsafe fn fill_list(list: HWND, rows: &[(String, String)], select: Option<usize>) {
    // SAFETY: list は有効なウィンドウ。文字列は呼び出し中のみ有効
    unsafe {
        let two_lines = rows.iter().any(|(_, sub)| !sub.is_empty());
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(0)), None);
        SendMessageW(list, LB_RESETCONTENT, None, None);
        SendMessageW(
            list,
            LB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(list_row_height(list, two_lines) as isize)),
        );
        for (text, _) in rows {
            let w = to_wide(text);
            SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(w.as_ptr() as isize)));
        }
        if let Some(row) = select {
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(row)), Some(LPARAM(0)));
        }
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(1)), None);
        let _ = InvalidateRect(Some(list), None, true);
    }
}

/// 検索欄の文字変更時: 文字列があれば左一覧を検索結果へ切り替え、空ならページ一覧へ戻して現在ページを選択する
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn search_changed(ptr: StatePtr) {
    // SAFETY: 呼び出し側が保証する。借用はウィンドウハンドルを取り出すまで
    let (Some(search), Some(list)) = (unsafe { ((*ptr).search, (*ptr).list) }) else {
        return;
    };
    let query = get_window_text(search);
    // SAFETY: 同上。結果構築後、借用を終えてから一覧を更新する
    let (rows, select) = unsafe {
        let st = &mut *ptr;
        if query.trim().is_empty() {
            let current = st.use_page_rows();
            (st.rows.clone(), Some(current))
        } else {
            let hits = search_hits(st.spec, &query);
            st.use_hit_rows(hits);
            (st.rows.clone(), None)
        }
    };
    // SAFETY: list はこのダイアログの一覧
    unsafe { fill_list(list, &rows, select) };
}

/// 検索結果の `row` を選択: 該当ページへ切り替え、対象コントロールを可視領域までスクロールしてフォーカスを移す
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn activate_hit(ptr: StatePtr, row: usize) {
    // SAFETY: 呼び出し側が保証する。借用は値を取り出すまで
    let Some((page, field)) = (unsafe {
        (*ptr)
            .hits
            .as_ref()
            .and_then(|h| h.get(row))
            .map(|h| (h.page, h.field))
    }) else {
        return;
    };
    // SAFETY: 同上
    unsafe {
        show_page(ptr, page);
        match field {
            Some(n) => focus_field(ptr, n),
            None => {
                // ページにコントロールが無い: 先頭コントロールへフォーカスする
                if let Some(first) = (*ptr)
                    .current_page()
                    .and_then(|p| GetNextDlgTabItem(p, None, false).ok())
                {
                    let _ = SetFocus(Some(first));
                }
            }
        }
    }
}

/// ウィンドウのテキストを取得する
fn get_window_text(hwnd: HWND) -> String {
    // SAFETY: hwnd は有効なウィンドウ。バッファは文字長 + 終端 NUL 分を確保済み
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n =
            windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n.min(len)])
    }
}

/// ウィンドウのクラス名を取得する
fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: hwnd は有効なウィンドウ
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// 通知をボタン押下として扱うか。送信元が `Button` クラスのウィンドウなら `BN_CLICKED` のみ通す
/// (`BS_NOTIFY` 付きボタンはフォーカス出入り・ダブルクリックも通知する)。それ以外(送信元のないアクセラレーター等)は
/// 通知コードがコントロール種別間で重複するため、ここでは弾かない
fn counts_as_press(sender_is_button: bool, code: usize) -> bool {
    !sender_is_button || code == NOTIFY_CLICKED
}

/// `lparam`(通知元ウィンドウ)が `Button` クラスか
fn sender_is_button(lparam: LPARAM) -> bool {
    let h = HWND(lparam.0 as *mut c_void);
    !h.is_invalid() && class_of(h).eq_ignore_ascii_case("button")
}

/// カスタムメッセージの戻り値を設定する(`DWLP_MSGRESULT` へ格納し、処理済みとして 1 を返す)
fn reply(hdlg: HWND, value: isize) -> isize {
    crate::lvutil::set_msg_result(hdlg, value);
    1
}

/// `WM_SHELL_KEY`・`WM_KEY_FIELD` の引数: `(仮想キー, (Ctrl, Shift, Alt), 対象ウィンドウ)`
fn shell_key_args(wparam: WPARAM, lparam: LPARAM) -> (u32, (bool, bool, bool), HWND) {
    (
        (wparam.0 & 0xFFFF) as u32,
        (
            wparam.0 & SHELL_KEY_CTRL != 0,
            wparam.0 & SHELL_KEY_SHIFT != 0,
            wparam.0 & SHELL_KEY_ALT != 0,
        ),
        HWND(lparam.0 as *mut c_void),
    )
}

/// Ctrl+F: 検索欄へ移り、文字を全部選ぶ
fn focus_search_select_all(search: HWND) {
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        let _ = SetFocus(Some(search));
        SendMessageW(search, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

/// Esc: 検索欄が空なら false。文字があればクリアして検索欄へフォーカスし true
fn clear_search_text(search: HWND) -> bool {
    if get_window_text(search).is_empty() {
        return false;
    }
    // SAFETY: ウィンドウはこのダイアログのもの。文字列は定数
    unsafe {
        let _ = SetWindowTextW(search, w!(""));
        let _ = SetFocus(Some(search));
    }
    true
}

/// 検索欄・ページ一覧のキー処理。処理したら true(未処理ならダイアログ標準処理へ委ねる)。
/// Ctrl+F: 検索欄へ。検索欄の ↓: 一覧へ。検索欄・一覧の Enter: 検索結果の先頭(一覧は選択行)へ移動、
/// ページ一覧ではページ先頭のコントロールへ。検索欄・一覧の Esc: 検索欄に入力がある場合はクリアのみ
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn shell_key(
    ptr: StatePtr,
    vk: u32,
    (ctrl, shift, alt): (bool, bool, bool),
    target: HWND,
) -> bool {
    // SAFETY: 呼び出し側が保証する。借用はウィンドウハンドルを取り出すまで
    let (Some(search), Some(list), searching, page) = (unsafe {
        let st = &*ptr;
        (st.search, st.list, st.hits.is_some(), st.current_page())
    }) else {
        return false;
    };
    let (in_search, in_list) = (target == search, target == list);
    let plain = !ctrl && !shift && !alt;
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        match vk {
            KEY_F if ctrl && !shift && !alt => {
                focus_search_select_all(search);
                true
            }
            KEY_DOWN if plain && in_search => {
                if SendMessageW(list, LB_GETCOUNT, None, None).0 <= 0 {
                    return false;
                }
                if SendMessageW(list, LB_GETCURSEL, None, None).0 < 0 {
                    SendMessageW(list, LB_SETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)));
                }
                let _ = SetFocus(Some(list));
                true
            }
            KEY_RETURN if plain && (in_search || in_list) => {
                if searching {
                    // 検索欄では先頭の行、一覧では選んでいる行へ(結果が無ければ、何もせず閉じもしない)
                    let row = if in_search {
                        0
                    } else {
                        SendMessageW(list, LB_GETCURSEL, None, None).0.max(0) as usize
                    };
                    if SendMessageW(list, LB_GETCOUNT, None, None).0 > 0 {
                        SendMessageW(list, LB_SETCURSEL, Some(WPARAM(row)), Some(LPARAM(0)));
                        activate_hit(ptr, row);
                    }
                    true
                } else if in_list {
                    let first = page.and_then(|p| GetNextDlgTabItem(p, None, false).ok());
                    if let Some(h) = first {
                        let _ = SetFocus(Some(h));
                        reveal(ptr, h);
                    }
                    true
                } else {
                    false
                }
            }
            // 文字を消すと、一覧はページの一覧に戻る
            KEY_ESCAPE if plain && (in_search || in_list) => clear_search_text(search),
            _ => false,
        }
    }
}

/// `hwnd` が読み取り専用入力欄か(キー入力欄および表示例欄。他ウィンドウへはキー通知を送らない)
fn is_read_only_edit(hwnd: HWND) -> bool {
    // SAFETY: hwnd は有効なウィンドウ(取得失敗時は 0)
    class_of(hwnd).eq_ignore_ascii_case("edit")
        && unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 } & ES_READONLY != 0
}

/// `target` がホットキー入力欄か
///
/// # Safety
/// `ptr` は処理中のダイアログ状態
unsafe fn is_hotkey_field(ptr: StatePtr, target: HWND) -> bool {
    // SAFETY: 呼び出し側が保証する。借用は種別とウィンドウを取り出すまで
    unsafe {
        let st = &*ptr;
        let index = GetDlgCtrlID(target) - ID_FIELD_BASE;
        usize::try_from(index)
            .ok()
            .filter(|&n| n < st.kinds.len())
            .is_some_and(|n| {
                matches!(st.kinds[n], Kind::HotKey)
                    && st.page_wnd(n).is_some_and(|page| {
                        GetDlgItem(Some(page), ID_FIELD_BASE + n as i32).is_ok_and(|h| h == target)
                    })
            })
    }
}

/// キーを押して入れる欄(`target`)のキー。欄が受けたら true(受けたキーは、ダイアログの普通の動きに渡さない)。
/// 読める組(Ctrl か Alt を含み、キーが英字・数字・ファンクションキー)なら、欄をその組の文字にする。読めない組は、何も変えずに受ける。
/// 修飾なしの Backspace・Delete は、欄を空にする。Alt+F4(ウィンドウを閉じる)は欄に使わず、普通の動きに任せる
///
/// # Safety
/// `ptr` は処理中のダイアログの状態
unsafe fn key_field_press(
    ptr: StatePtr,
    vk: u32,
    (ctrl, shift, alt): (bool, bool, bool),
    target: HWND,
) -> bool {
    // キー割り当てコントロールの「キーを押して選ぶ」欄はそちらで判定する
    if let Some(handled) = keys::field_press(Sp(ptr), vk, (ctrl, shift, alt), target) {
        return handled;
    }
    // ホットキー欄は Tab・Enter・Esc を受けない(フォーカス移動・既定ボタン・ダイアログ終了に委ねる)
    if matches!(vk, KEY_TAB | KEY_RETURN | KEY_ESCAPE) {
        return false;
    }
    // SAFETY: 呼び出し側が保証する
    if !unsafe { is_hotkey_field(ptr, target) } || (alt && !ctrl && !shift && vk == KEY_F4) {
        return false;
    }
    // 修飾キー単体の押下では何も変更しない
    if KEY_MODIFIERS.contains(&vk) || KEY_WINDOWS.contains(&vk) || KEY_SIDED_MODIFIERS.contains(&vk)
    {
        return true;
    }
    // SAFETY: ウィンドウはこのダイアログのもの
    unsafe {
        let windows_key = KEY_WINDOWS.iter().any(|&k| GetKeyState(k as i32) < 0);
        let chosen = if !ctrl && !alt && !shift && matches!(vk, KEY_BACK | KEY_DELETE) {
            Some(String::new())
        } else if windows_key {
            None
        } else {
            crate::tray::hotkey_from_keys(vk, ctrl, alt, shift).map(|k| k.to_string())
        };
        if let Some(text) = chosen {
            let wide = to_wide(&text);
            let _ = SetWindowTextW(target, PCWSTR(wide.as_ptr()));
            SendMessageW(target, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    true
}

/// ホイール入力をページ上のコントロール自身が消費するか(消費する場合はページをスクロールしない)。
/// リストボックス・リストビュー・ツリービュー・複数行入力欄は自身でスクロールする。その他(閉じたコンボ含む)上ではページをスクロールする
fn uses_wheel_itself(hwnd: HWND) -> bool {
    let class = class_of(hwnd).to_ascii_lowercase();
    match class.as_str() {
        "listbox" | "syslistview32" | "systreeview32" => true,
        // SAFETY: hwnd は有効なウィンドウ
        "edit" => unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & ES_MULTILINE != 0 },
        _ => false,
    }
}

/// ページを未生成なら領域内に子ダイアログとして作成(非表示のまま)し、初期値設定・ダークモード適用・有効/無効の反映を行う。
/// 作成済みなら何もせず true、作成失敗時は false
///
/// # Safety
/// `ptr` は処理中のダイアログ状態。外側ダイアログのウィンドウハンドルは取得済みであること
unsafe fn make_page(ptr: StatePtr, p: usize) -> bool {
    let sp = Sp(ptr);
    let Some((made, frame, outer, template)) = sp.with(|st| {
        let made = st.pages.get(p)?.is_some();
        let template = st.page_templates.get(p)?.as_ptr().cast::<DLGTEMPLATE>();
        Some((made, st.frame, st.outer, template))
    }) else {
        return false;
    };
    if made {
        return true;
    }
    // 初期値設定中は変更通知による再適用やコントロール通知が走らないよう抑制する
    let ready = sp.with(|st| std::mem::replace(&mut st.ready, false));
    // SAFETY: テンプレートは `State` が保持しダイアログ終了まで移動しない。ページプロシージャは `ptr` で `State` を受け取る
    let page = unsafe {
        CreateDialogIndirectParamW(
            None,
            template,
            Some(frame),
            Some(page_proc),
            LPARAM(ptr as isize),
        )
    };
    let Ok(page) = page else {
        sp.with(|st| st.ready = ready);
        return false;
    };
    sp.with(|st| st.pages[p] = Some(page));
    // SAFETY: ページ作成直後。ウィンドウはこのダイアログのもの
    unsafe { init_values(outer, sp, p, page) };
    crate::darkdlg::style_added_children(page);
    sp.with(|st| st.ready = ready);
    if ready {
        // 使える・使えないの条件はページをまたぐので、作ったページにも当てる
        // SAFETY: 呼び出し側が保証する
        unsafe { refresh(sp) };
    }
    true
}

/// `WM_INITDIALOG`: 左の一覧(あれば)を埋め、最初のページを作って見せる(ほかのページは、初めて見せるときに作る)。
/// 最初のページを作れなければ false
///
/// # Safety
/// `ptr` は `WM_INITDIALOG` を処理中の外のダイアログの状態
unsafe fn init_pages(hdlg: HWND, ptr: StatePtr) -> bool {
    let sp = Sp(ptr);
    let spec = sp.with(|st| st.spec);
    // SAFETY: 呼び出し側が保証する。借用はウィンドウハンドル取得まで(フォント作成の `make_fonts` は借用外)
    sp.with(|st| unsafe {
        st.outer = hdlg;
        st.frame = GetDlgItem(Some(hdlg), ID_FRAME).unwrap_or_default();
        st.scrollbar = GetDlgItem(Some(hdlg), ID_SCROLL).unwrap_or_default();
        st.search = GetDlgItem(Some(hdlg), ID_SEARCH).ok();
        st.list = GetDlgItem(Some(hdlg), ID_PAGE_LIST).ok();
    });
    // SAFETY: hdlg は処理中のダイアログ
    let fonts = unsafe { make_fonts(hdlg) };
    let frame = sp.with(|st| {
        st.shell_fonts = fonts;
        st.pages = vec![None; st.page_templates.len()];
        st.frame
    });
    // SAFETY: ウィンドウはこのダイアログのもの。領域内ページ間でも Tab・アクセスキーが通るよう設定する
    unsafe {
        let ex = GetWindowLongPtrW(frame, GWL_EXSTYLE);
        SetWindowLongPtrW(frame, GWL_EXSTYLE, ex | WS_EX_CONTROLPARENT as isize);
        if let Ok(h) = GetDlgItem(Some(hdlg), ID_OPEN_FILE) {
            let _ = EnableWindow(h, spec.open_file_enabled);
        }
        if let Some(b) = &spec.footer_button
            && let Ok(h) = GetDlgItem(Some(hdlg), ID_FOOTER_BUTTON)
        {
            let _ = EnableWindow(h, b.enabled);
        }
        sp.with(|st| st.ready = true);
        refresh(sp);
        crate::darkdlg::init_dialog(hdlg);
        // 左列: 検索欄プレースホルダーとページタイトル一覧
        let (search, list, hint) = sp.with(|st| (st.search, st.list, st.spec.search_hint.clone()));
        if let Some(search) = search {
            let w = to_wide(&hint);
            SendMessageW(
                search,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(w.as_ptr() as isize)),
            );
        }
        let first = spec.page.get();
        if let Some(list) = list {
            let (current, rows) = sp.with(|st| (st.use_page_rows(), st.rows.clone()));
            fill_list(list, &rows, Some(current.min(rows.len().saturating_sub(1))));
        }
        show_page(ptr, first);
        if sp.with(|st| st.current.is_none()) {
            return false;
        }
        // 初期フォーカス: 一覧があれば一覧(↑↓でページ切替)、なければ先頭ページの先頭コントロール
        let focus = match list {
            Some(list) => Some(list),
            None => sp
                .with(|st| st.current_page())
                .and_then(|p| GetNextDlgTabItem(p, None, false).ok()),
        };
        if let Some(h) = focus {
            let _ = SetFocus(Some(h));
        }
    }
    true
}

/// `WM_NOTIFY`(複合コントロール一覧からの通知)。処理したら戻り値を `DWLP_MSGRESULT` へ格納して 1 を返す
///
/// # Safety
/// `lparam` は通知の `NMHDR` を指す
unsafe fn part_notify(sp: Sp, outer: HWND, lparam: LPARAM) -> isize {
    // SAFETY: 呼び出し側が保証する
    unsafe {
        let hdr = &*(lparam.0 as *const NMHDR);
        let Some((ordinal, k)) = parts::split_id(hdr.idFrom as i32) else {
            return 0;
        };
        let Some((n, page)) = sp.with(|s| {
            let n = *s.part_fields.get(ordinal)?;
            let page = s.page_wnd(n)?;
            s.ready.then_some((n, page))
        }) else {
            return 0;
        };
        let code = hdr.code;
        let run = |cx: &parts::Ctx, part: &parts::Part, f: &SettingsField| {
            parts::notify(cx, part, f, (k, code), lparam)
        };
        // 描画通知はコントロール操作中(色選択ダイアログ表示中等)にも届くため再入を許可する
        let handled = if code == NM_CUSTOMDRAW || code == LVN_GETDISPINFOW {
            with_part_inner(sp, outer, n, run)
        } else {
            with_part(sp, outer, n, run)
        }
        .flatten();
        match handled {
            Some(result) => {
                crate::lvutil::set_msg_result(page, result);
                1
            }
            None => 0,
        }
    }
}

/// オーナードローボタン(色見本)の描画(`WM_DRAWITEM`)。描画したら 1
///
/// # Safety
/// `lparam` は `DRAWITEMSTRUCT` を指す
unsafe fn part_draw(sp: Sp, hpage: HWND, lparam: LPARAM) -> isize {
    // SAFETY: 呼び出し側が保証する
    let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    let Some((ordinal, _)) = parts::split_id(dis.CtlID as i32) else {
        return 0;
    };
    let part = sp.with(|s| {
        s.part_fields
            .get(ordinal)
            .and_then(|&n| s.parts.get(n))
            .and_then(Option::as_ref)
            .cloned()
    });
    match part {
        Some(p) => isize::from(parts::draw_item(&p, ordinal, hpage, dis)),
        None => 0,
    }
}

/// ページ(子ダイアログ)のウィンドウプロシージャ。コントロールの配色通知・ボタン押下等を処理する
unsafe extern "system" fn page_proc(
    hpage: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: WM_INITDIALOG で、外のダイアログが渡した `State` を保存している。ダイアログが閉じるまで有効
    unsafe {
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hpage, lparam);
            // フォーカスは外のダイアログが決める
            return 0;
        }
        let ptr = GetWindowLongPtrW(hpage, GWLP_USERDATA) as StatePtr;
        if ptr.is_null() {
            return 0;
        }
        // 見出し・ページタイトルの描画とフォーカス取得通知(可視領域スクロール)は状態借用なしで行う
        match msg {
            WM_DRAWITEM => {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                let kind = match dis.CtlID as i32 {
                    ID_HEADING => Some(HeadingKind::Section),
                    ID_PAGE_TITLE => Some(HeadingKind::PageTitle),
                    _ => None,
                };
                if let Some(kind) = kind {
                    let fonts = &(*ptr).shell_fonts;
                    let font = if kind == HeadingKind::Section {
                        fonts.heading
                    } else {
                        fonts.title
                    };
                    let text = strip_accelerator(&get_window_text(dis.hwndItem));
                    crate::darkdlg::paint_heading(dis, kind, &text, font);
                    return 1;
                }
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                if hdr.code == NM_SETFOCUS {
                    reveal(ptr, hdr.hwndFrom);
                    return 0;
                }
            }
            WM_COMMAND
                if matches!(
                    (wparam.0 >> 16) & 0xFFFF,
                    EN_SETFOCUS | BN_SETFOCUS | CBN_SETFOCUS | LBN_SETFOCUS
                ) =>
            {
                reveal(ptr, GetFocus());
                return 0;
            }
            _ => {}
        }
        let sp = Sp(ptr);
        let outer = sp.with(|s| s.outer);
        match msg {
            WM_NOTIFY => return part_notify(sp, outer, lparam),
            WM_DRAWITEM => return part_draw(sp, hpage, lparam),
            WM_COMMAND => {}
            _ => return 0,
        }
        let id = (wparam.0 & 0xFFFF) as i32;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        // 一覧・配色表・強調キーワード等の複合コントロールからの通知
        if let Some((ordinal, k)) = parts::split_id(id) {
            if let Some(n) = sp.with(|s| s.part_fields.get(ordinal).copied()) {
                with_part(sp, outer, n, |cx, part, f| {
                    parts::command(cx, part, f, k, code)
                });
                refresh(sp);
            }
            return 1;
        }
        if counts_as_press(sender_is_button(lparam), code as usize) && field_button(outer, sp, id) {
            return 1;
        }
        // チェック・ラジオ・一覧・入力欄の値変更: 有効/無効とプレビュー欄を再適用する
        if matches!(
            (wparam.0 >> 16) & 0xFFFF,
            NOTIFY_CLICKED | NOTIFY_SELCHANGE | NOTIFY_EDIT_CHANGE
        ) {
            refresh(sp);
        }
        0
    }
}

unsafe extern "system" fn dlg_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG で、呼び出し側が渡した `State` を保存している。
    // ダイアログが閉じるまで、呼び出し側の `State` は有効
    unsafe {
        // ダークのときの背景と文字の色
        if let Some(r) = crate::darkdlg::filter(msg, wparam, lparam) {
            return r;
        }
        if msg == WM_INITDIALOG {
            store_state(hdlg, lparam);
            ACTIVE.with(|a| a.set(hdlg.0 as isize));
            let initialized = init_pages(hdlg, lparam.0 as StatePtr);
            if !initialized {
                let _ = EndDialog(hdlg, -1);
            }
            // フォーカスは自分で置いた(0 を返すと、既定のフォーカスに替えない)
            return 0;
        }
        let ptr = GetWindowLongPtrW(hdlg, GWLP_USERDATA) as StatePtr;
        if ptr.is_null() {
            return 0;
        }
        // キーを受ける欄の上の F1 は、欄のキーとして扱い、ヘルプを出さない(1 を返して止める)
        if msg == WM_HELP {
            let taken = dialog_help::f1_target(lparam).is_some_and(|target| {
                keys::press_field_of(Sp(ptr), target).is_some() || is_hotkey_field(ptr, target)
            });
            return isize::from(taken);
        }
        // 左列・スクロール・キー・ホイールは状態を借用したままウィンドウ操作を行わない(借用は値取り出しまで)。
        // 戻り値は `DWLP_MSGRESULT` 経由で返す(送信側はプロシージャ戻り値ではなくこちらを受け取る)
        match msg {
            WM_DRAWITEM => {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                if dis.CtlID as i32 == ID_PAGE_LIST {
                    let rows = &(*ptr).rows;
                    let (text, sub) = rows.get(dis.itemID as usize).cloned().unwrap_or_default();
                    crate::darkdlg::paint_list_row(dis, &strip_accelerator(&text), &sub);
                    return 1;
                }
                // 下の段のメニューを、ダークのときに自分で描く
                if crate::darkmenu::handle_message(hdlg, msg, wparam, lparam).is_some() {
                    return 1;
                }
            }
            // 下の段のメニューを、ダークのときに自分で測る・アクセスキーを引く
            WM_MEASUREITEM | WM_MENUCHAR => {
                if let Some(r) = crate::darkmenu::handle_message(hdlg, msg, wparam, lparam) {
                    if msg == WM_MENUCHAR {
                        return reply(hdlg, r.0);
                    }
                    return 1;
                }
            }
            WM_VSCROLL => {
                let request = match wparam.0 & 0xFFFF {
                    0 => ScrollRequest::LineUp,
                    1 => ScrollRequest::LineDown,
                    2 => ScrollRequest::PageUp,
                    3 => ScrollRequest::PageDown,
                    4 | 5 => ScrollRequest::To(((wparam.0 >> 16) & 0xFFFF) as i32),
                    6 => ScrollRequest::Top,
                    7 => ScrollRequest::Bottom,
                    _ => return 0,
                };
                if let Some(g) = (*ptr).geo() {
                    set_scroll(ptr, scroll_by(g.pos, (g.content, g.view), g.line, request));
                }
                return 0;
            }
            WM_PAGE_MOVE => {
                let moved = match ((*ptr).list, (*ptr).current, (*ptr).pages.len()) {
                    (Some(list), Some(cur), count) => {
                        show_page(ptr, step_page(cur, count, wparam.0 != 0));
                        let _ = SetFocus(Some(list));
                        true
                    }
                    _ => false,
                };
                return reply(hdlg, isize::from(moved));
            }
            WM_SHELL_KEY => {
                let (vk, mods, target) = shell_key_args(wparam, lparam);
                return reply(hdlg, isize::from(shell_key(ptr, vk, mods, target)));
            }
            WM_KEY_FIELD => {
                let (vk, mods, target) = shell_key_args(wparam, lparam);
                return reply(hdlg, isize::from(key_field_press(ptr, vk, mods, target)));
            }
            WM_SHELL_WHEEL => {
                let target = HWND(lparam.0 as *mut c_void);
                let delta = wparam.0 as isize as i32;
                let frame = (*ptr).frame;
                let on_page = target == frame || IsChild(frame, target).as_bool();
                let moved = match (*ptr).geo() {
                    Some(g) if on_page && !uses_wheel_itself(target) => {
                        set_scroll(ptr, wheel_scroll(g.pos, (g.content, g.view), g.line, delta));
                        true
                    }
                    _ => false,
                };
                return reply(hdlg, isize::from(moved));
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = (wparam.0 >> 16) & 0xFFFF;
                if id == ID_SEARCH {
                    if code == NOTIFY_EDIT_CHANGE {
                        search_changed(ptr);
                    }
                    return 1;
                }
                if id == ID_PAGE_LIST {
                    if let Some(list) = (*ptr).list {
                        let sel = SendMessageW(list, LB_GETCURSEL, None, None).0;
                        let searching = (*ptr).hits.is_some();
                        if sel >= 0 {
                            let sel = sel as usize;
                            if !searching && code == LBN_SELCHANGE {
                                show_page(ptr, sel);
                            } else if searching
                                && (code == LBN_DBLCLK
                                    || (code == LBN_SELCHANGE
                                        && GetKeyState(i32::from(VK_LBUTTON.0)) < 0))
                            {
                                // 検索の結果は、クリック・ダブルクリックで移る(キーの上下では、選びだけ動かす)
                                activate_hit(ptr, sel);
                            }
                        }
                    }
                    return 1;
                }
            }
            _ => {}
        }
        let sp = Sp(ptr);
        // タイトルバーの閉じるボタン(キャンセルボタンがないダイアログでもキャンセル同様に破棄して閉じる)
        if msg == WM_CLOSE {
            let _ = EndDialog(hdlg, 0);
            return 1;
        }
        if msg == WM_COMMAND {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = (wparam.0 >> 16) & 0xFFFF;
            if counts_as_press(sender_is_button(lparam), code) && field_button(hdlg, sp, id) {
                return 1;
            }
            if id == IDOK.0 {
                try_finish(hdlg, sp, SettingsAction::Ok);
                return 1;
            }
            let spec = sp.with(|s| s.spec);
            if id == ID_FOOTER_BUTTON
                && let Some(b) = &spec.footer_button
            {
                footer_menu(hdlg, sp, b);
                return 1;
            }
            if id == ID_OPEN_FILE {
                // キャンセルと同じく閉じて、設定ファイルを開く(入力は使わない)
                sp.with(|s| {
                    s.outcome = Some(SettingsOutcome {
                        action: SettingsAction::OpenFile,
                        values: Vec::new(),
                    });
                });
                let _ = EndDialog(hdlg, 1);
                return 1;
            }
            if id == IDCANCEL.0 {
                let _ = EndDialog(hdlg, 0);
                return 1;
            }
            // 「ヘルプ」は F1 と同じ(ダイアログは閉じず、値も変えない)
            if id == ID_HELP {
                dialog_help::request(hdlg, HelpSource::Dialog);
                return 1;
            }
        }
    }
    0
}

impl SettingsDialog for WinSettingsDialog {
    fn show(
        &self,
        owner: NativeWindow,
        spec: &SettingsDialogSpec,
        validate: SettingsValidator<'_>,
        on_button: SettingsButtonHandler<'_>,
        preview: SettingsPreview<'_>,
        checks: SettingsChecks<'_>,
    ) -> Result<Option<SettingsOutcome>> {
        // 上下ボタン・スクロールバーなどのクラスを使えるようにする
        crate::lvutil::init_common_controls();
        // 文字幅はダイアログフォントで実測する(計測できなければ 0 として従来配置)
        let (layout, list_w) = {
            let font = DialogFont::new(HWND(owner.0 as *mut c_void));
            let measure = |s: &str| font.as_ref().map_or(0, |f| f.width_dlu(s));
            let list_w = if spec.has_page_list() {
                page_list_width(spec, &measure)
            } else {
                0
            };
            (layout(spec, &measure), list_w)
        };
        if layout.pages.is_empty() {
            return Err(PlatformError(tr(Id::ErrDialogNoPages).into()));
        }
        let shape = Shape {
            list_w,
            area_h: layout.area_h,
        };
        // 外側ダイアログ: 左列(検索欄・ページ一覧。2 ページ以上の場合)、ページ領域、下段ボタン。
        // 各ページは初回表示時に領域内へ子ダイアログとして作成する(コントロールは各ページ内に配置)
        let (items, height) = outer_items(spec, shape);
        let template = build_template(
            &spec.title,
            &items,
            (shape.width(), height),
            (OUTER_STYLE, WS_EX_CONTROLPARENT),
        );
        let mut kinds: Vec<Kind> = Vec::new();
        let mut page_templates: Vec<Vec<u16>> = Vec::new();
        for mut page in layout.pages {
            close_radio_groups(&mut page.items);
            notify_focus(&mut page.items);
            page_templates.push(build_template(
                "",
                &page.items,
                (page.width, page.height),
                (PAGE_STYLE, 0),
            ));
            kinds.extend(page.kinds);
        }
        let count = kinds.len();
        let mut part_fields: Vec<usize> = vec![0; kinds.len()];
        let mut part_count = 0usize;
        for (n, kind) in kinds.iter().enumerate() {
            if let Kind::Part { ordinal } = kind {
                part_fields[*ordinal] = n;
                part_count = part_count.max(*ordinal + 1);
            }
        }
        part_fields.truncate(part_count);
        let mut state = State {
            spec,
            kinds,
            page_of: layout.page_of,
            // まだ作っていないページのフォントの値も読めるように、開いたときの値を入れておく
            fonts: spec
                .fields()
                .map(|f| match f {
                    SettingsField::Font { current, .. } => Some(current.clone()),
                    _ => None,
                })
                .collect(),
            validate,
            on_button,
            check_row: checks.row,
            check_list: checks.list,
            validate_sub: checks.sub,
            key_bindings: checks.key_bindings,
            custom_menus: checks.custom_menus,
            toolbar: checks.toolbar,
            main_menu: checks.main_menu,
            files: checks.files,
            exchange: checks.exchange,
            subs: vec![None; count],
            parts: spec.fields().map(parts::new_part).collect(),
            part_fields,
            custom_colors: [COLORREF(0x00FF_FFFF); 16],
            outcome: None,
            page_templates,
            pages: Vec::new(),
            current: None,
            outer: HWND::default(),
            frame: HWND::default(),
            scrollbar: HWND::default(),
            search: None,
            list: None,
            hits: None,
            rows: Vec::new(),
            scroll: 0,
            shell_fonts: ShellFonts::default(),
            preview,
            ready: false,
            busy: false,
            in_part: false,
        };
        // メッセージフックはダイアログ表示中のみ有効(どの経路で閉じても解除される)
        let _hook = MsgHook::install();
        let shown = show_modal(
            owner,
            &template,
            Some(dlg_proc),
            LPARAM(&raw mut state as isize),
        );
        shown?;
        Ok(state.outcome)
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/settings_dialog/tests.rs"]
mod tests;
