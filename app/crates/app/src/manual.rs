//! 付属ヘルプ(EXE と同階層の `help\` 配下の HTML)の処理: 対象ファイルの解決、
//! ブラウザー起動、失敗時の通知メッセージ。存在確認と起動手段は呼び出し側から受け取る。
//! あわせて、ダイアログおよびアウトラインウィンドウで F1 を押した際のページ対応と実行処理を持つ。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use reppuu_config::{
    DIALOG_PAGES, HELP_DIR, Id, LANGUAGE_EN, LANGUAGE_JA, Lang, format_template, language, text,
};
use reppuu_platform::{FileStore, MessageButtons, MessageKind, NativeWindow};
use reppuu_platform_win::HelpSource;
use reppuu_view::strings;

use crate::filetype::TYPE_PAGES;
use crate::launch::launch_failure_reason;

/// 目次のページのファイル名(開くページが無いときは、これを代わりに開く)
const INDEX_FILE: &str = "index.html";

// ---- ダイアログ・アウトラインウィンドウの F1 対応ページ ----
const SETTINGS_FILE: &str = "settings.html";
const FILES_FILE: &str = "files.html";
const ENCODING_FILE: &str = "encoding.html";
const EDIT_FILE: &str = "edit.html";
const JUMP_FILE: &str = "jump.html";
const EXTERNAL_FILE: &str = "external.html";
const TABLE_FILE: &str = "table.html";
const COMPARE_FILE: &str = "compare.html";
const WINDOWS_FILE: &str = "windows.html";
/// 共通設定・タイプ別設定のページのファイル名の前後(間にページの名前が入る)
const SETTINGS_PAGE_PREFIX: &str = "settings-";
const TYPE_PAGE_PREFIX: &str = "type-";
const PAGE_SUFFIX: &str = ".html";

/// 出しているダイアログ(F1 で開くページを決めるもの)
#[derive(Clone, Debug)]
pub(crate) enum HelpDialog {
    /// 共通設定。値は見ているページの番号
    CommonSettings(Rc<Cell<usize>>),
    /// タイプ別設定。値は見ているページの番号
    TypeSettings(Rc<Cell<usize>>),
    TypeList,
    History,
    ProfileManager,
    FileProperties,
    ExternalChange,
    Charset,
    CodePage,
    ControlCode,
    TagJumpList,
    TagMake,
    FileTreeSettings,
    ExternalCommand,
    TableFilter,
    Compare,
    Diff,
    WindowManager,
}

thread_local! {
    /// いま出しているダイアログ(無ければ None)
    static CURRENT_DIALOG: RefCell<Option<HelpDialog>> = const { RefCell::new(None) };
}

/// `dialog` を出している間として `show` を呼び、終わったら前のダイアログに戻す。
/// ここを通さずに中から出す小さなダイアログは、呼んだ側のページになる
pub(crate) fn with_dialog<R>(dialog: HelpDialog, show: impl FnOnce() -> R) -> R {
    /// 持っている間だけ今のダイアログを替える(どの抜け方でも戻す)
    struct Restore(Option<HelpDialog>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT_DIALOG.set(self.0.take());
        }
    }
    let _restore = Restore(CURRENT_DIALOG.replace(Some(dialog)));
    show()
}

/// ダイアログの F1 で開くファイル。対応の無いダイアログ(None)は目次
pub(crate) fn dialog_file_name(dialog: Option<&HelpDialog>) -> String {
    let fixed = match dialog {
        Some(HelpDialog::CommonSettings(page)) => {
            return page_file_name(
                SETTINGS_PAGE_PREFIX,
                DIALOG_PAGES.get(page.get()).map(|p| p.name),
            );
        }
        Some(HelpDialog::TypeSettings(page)) => {
            // ページの名前は、題の文言の名前の最後の部分
            return page_file_name(
                TYPE_PAGE_PREFIX,
                TYPE_PAGES
                    .get(page.get())
                    .and_then(|p| p.title.name().rsplit('.').next()),
            );
        }
        Some(HelpDialog::TypeList | HelpDialog::History | HelpDialog::ProfileManager) => {
            SETTINGS_FILE
        }
        Some(HelpDialog::FileProperties | HelpDialog::ExternalChange) => FILES_FILE,
        Some(HelpDialog::Charset | HelpDialog::CodePage) => ENCODING_FILE,
        Some(HelpDialog::ControlCode) => EDIT_FILE,
        Some(HelpDialog::TagJumpList | HelpDialog::TagMake) => JUMP_FILE,
        Some(HelpDialog::FileTreeSettings | HelpDialog::ExternalCommand) => EXTERNAL_FILE,
        Some(HelpDialog::TableFilter) => TABLE_FILE,
        Some(HelpDialog::Compare | HelpDialog::Diff) => COMPARE_FILE,
        Some(HelpDialog::WindowManager) => WINDOWS_FILE,
        None => INDEX_FILE,
    };
    fixed.to_string()
}

/// 設定のページのファイル名。ページの番号が範囲の外なら目次
fn page_file_name(prefix: &str, name: Option<&str>) -> String {
    name.map_or_else(
        || INDEX_FILE.to_string(),
        |name| format!("{prefix}{name}{PAGE_SUFFIX}"),
    )
}

/// アウトラインウィンドウで F1 を押したときに開くファイル。`file_tree` はファイルツリータブ表示中か
pub(crate) const fn outline_file_name(file_tree: bool) -> &'static str {
    if file_tree { EXTERNAL_FILE } else { JUMP_FILE }
}

/// ダイアログ・アウトラインウィンドウの F1 ハンドラを登録する(最初のダイアログ表示前に 1 回)
pub(crate) fn register_dialog_help() {
    reppuu_platform_win::set_help_handler(show_dialog_help);
}

/// F1 押下元に応じたページを開く。失敗時は `owner` をオーナーウィンドウとしてエラー通知を表示する。
/// メインウィンドウが存在しなくても動作する
fn show_dialog_help(owner: NativeWindow, source: HelpSource) {
    let file = match source {
        HelpSource::Dialog => {
            CURRENT_DIALOG.with_borrow(|dialog| dialog_file_name(dialog.as_ref()))
        }
        HelpSource::Outline { file_tree } => outline_file_name(file_tree).to_string(),
    };
    if !accept_request(&file, Instant::now()) {
        return;
    }
    let store = reppuu_platform_win::create_file_store();
    let opened = open_page(
        &*store,
        help_dir().as_deref(),
        language(),
        &file,
        &Path::is_file,
    );
    if let Err(message) = opened {
        // 通知を出せなかったときは、ほかに伝える手段が無いため何もしない
        let _ = reppuu_platform_win::create_message_box().show(
            owner,
            MessageKind::Info,
            MessageButtons::Ok,
            strings::error_title(),
            &message,
        );
    }
}

/// 同一ページの連続リクエストを 1 回にまとめるデバウンス間隔
const REPEAT_INTERVAL: Duration = Duration::from_millis(1000);

thread_local! {
    /// 最後に求められたページのファイル名と、その時刻
    static LAST_REQUEST: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

/// ページ `file_name` を開いてよいか。キー長押しによる 2 回目以降を抑制する
/// (同一ページが `REPEAT_INTERVAL` 未満の間隔で連続要求されている間)
pub(crate) fn accept_request(file_name: &str, now: Instant) -> bool {
    let last = LAST_REQUEST.replace(Some((file_name.to_string(), now)));
    last.is_none_or(|(file, at)| {
        file != file_name || now.saturating_duration_since(at) >= REPEAT_INTERVAL
    })
}

/// コマンドで開くページ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualPage {
    /// 目次
    Contents,
    /// キーワード検索
    Search,
    /// コマンド一覧
    CommandList,
}

impl ManualPage {
    /// ページのファイル名
    pub(crate) const fn file_name(self) -> &'static str {
        match self {
            ManualPage::Contents => INDEX_FILE,
            ManualPage::Search => "search.html",
            ManualPage::CommandList => "commands.html",
        }
    }
}

/// ヘルプのフォルダー(EXE の隣)。EXE の場所が分からなければ None
pub(crate) fn help_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(HELP_DIR))
}

/// 開くファイル。言語 `lang` のページ、同じ言語の目次、もう一方の言語のページ、もう一方の言語の目次の順で、
/// 最初にあったもの。どれも無ければ None
pub(crate) fn find_page(
    help_dir: &Path,
    lang: Lang,
    file_name: &str,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let (own, other) = match lang {
        Lang::Ja => (LANGUAGE_JA, LANGUAGE_EN),
        Lang::En => (LANGUAGE_EN, LANGUAGE_JA),
    };
    [own, other]
        .into_iter()
        .flat_map(|folder| {
            let folder = help_dir.join(folder);
            [folder.join(file_name), folder.join(INDEX_FILE)]
        })
        .find(|path| exists(path))
}

/// ページ `file_name` を探してブラウザーで開く。ファイルが無い・開けないときはエラー通知メッセージを返す
pub(crate) fn open_page(
    store: &dyn FileStore,
    help_dir: Option<&Path>,
    lang: Lang,
    file_name: &str,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    let Some(file) = help_dir.and_then(|dir| find_page(dir, lang, file_name, exists)) else {
        let dir = help_dir.unwrap_or(Path::new(HELP_DIR));
        return Err(format_template(
            text(lang, Id::HelpFilesMissing),
            &[&dir.display().to_string()],
        ));
    };
    store.open_in_browser(&file).map_err(|failure| {
        format_template(
            text(lang, Id::HelpOpenFailed),
            &[
                &file.display().to_string(),
                launch_failure_reason(lang, &failure),
            ],
        )
    })
}

#[cfg(test)]
#[path = "../../../test/app/unit/manual/tests.rs"]
mod tests;
