//! UI の言語設定と文字列テーブル。
//!
//! UI 文字列は ID と文字列のテーブルで管理する。`texts!` の各エントリに日本語と英語を並べて定義するため、
//! 片方の言語の定義漏れはコンパイルエラーになる。言語は起動時に 1 回だけ決定する(`set_language`)。
//! 文字列の取得には `tr`(`{0}` や `{1}` などの差し込みを伴う場合は `trf`)を使う。
//! 言語ファイルから渡された文言がある場合、現在の言語では組み込みより優先する。
//!
//! 英語のメニュー文言は文頭のみ大文字とし、アクセスキーは語中の `&` で指定する(固有名詞・略語は
//! 元の表記を維持)。メニュー以外の英語文言は既存の表記のまま。
//! 文字コード名(SJIS、UTF-8 など)と改行コード名は言語に依存しないためここには含めない。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// 設定の `ui.language` の値: 日本語
pub const LANGUAGE_JA: &str = "ja";
/// 設定の `ui.language` の値: 英語
pub const LANGUAGE_EN: &str = "en";

/// 言語
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ja = 0,
    En = 1,
}

/// 現在の言語(既定は日本語。起動時に `set_language` で設定)
static CURRENT: AtomicU8 = AtomicU8::new(Lang::Ja as u8);

/// 言語を設定する(起動時に 1 回だけ呼び出す)
pub fn set_language(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// 現在の言語を返す
pub fn language() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::En as u8 {
        Lang::En
    } else {
        Lang::Ja
    }
}

/// 設定の `ui.language`(`auto`・`ja`・`en`)と OS の UI 言語が日本語かどうかから、使用言語を決定する。
/// 「OS に従う」(`auto` および未知の値)は、OS が日本語なら日本語、それ以外は英語を返す。
pub fn resolve_language(setting: &str, os_is_japanese: bool) -> Lang {
    match setting {
        LANGUAGE_JA => Lang::Ja,
        LANGUAGE_EN => Lang::En,
        _ if os_is_japanese => Lang::Ja,
        _ => Lang::En,
    }
}

macro_rules! texts {
    ($( $id:ident $name:literal : $ja:literal | $en:literal ; )*) => {
        /// 文字列の ID
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Id { $($id),* }

        /// すべての ID(`Id` の定義順)
        pub const IDS: &[Id] = &[$(Id::$id),*];
        /// すべての ID の名前(`Id` の定義順)
        const NAMES: &[&str] = &[$($name),*];
        const JA: &[&str] = &[$($ja),*];
        const EN: &[&str] = &[$($en),*];
    };
}

texts! {
    // ---- アプリ ----
    AppName "app.name": "烈風エディタ" | "Reppuu Editor";
    Untitled "app.untitled": "(無題)" | "(No Title)";
    ViewModeSuffix "app.view_mode_suffix": " (ビューモード)" | " (View mode)";
    ReadOnlySuffix "app.read_only_suffix": " (上書き禁止)" | " (Read only)";
    RecoveredSuffix "app.recovered_suffix": " (復元)" | " (Recovered)";
    ViewModeSameFile "app.view_mode_same_file":
        "ビューモードでは同一ファイルへの保存はできません。" | "Cannot overwrite file in view-mode.";
    AboutTitle "app.about_title": "バージョン情報" | "About";
    AboutText "app.about_text":
        "{0}\nバージョン {1}\n\n使用しているライブラリのライセンスは、ヘルプの目次の「使用しているライブラリのライセンス」にあります。"
        | "{0}\nVersion {1}\n\nFor the licenses of the components used, see \"Third-party licenses\" in the help contents.";

    // ---- ステータスバー ----
    EolMixedSuffix "status.eol_mixed": "(混在)" | "(mixed)";
    BomSuffix "status.bom": " BOM付" | " BOM";
    ModeInsert "status.mode_insert": "挿入" | "INS";
    ModeOverwrite "status.mode_overwrite": "上書き" | "OVR";
    LoadingProgress "status.loading": "読み込み中 {0}%" | "Loading {0}%";
    SavingProgress "status.saving": "保存中 {0}%" | "Saving {0}%";
    CaretPosition "status.caret": "{0} 行 {1} 桁" | "{0} Ln {1} Col";
    Searching "status.searching": "検索中" | "Searching";
    BookmarkNextNotFound "status.bookmark_next_not_found":
        "前方(↓) にブックマークが見つかりません。" | "Forward (↓) bookmark wasn't found.";
    BookmarkPrevNotFound "status.bookmark_prev_not_found":
        "後方(↑) にブックマークが見つかりません。" | "Previous (↑) bookmark wasn't found.";
    Replacing "status.replacing": "置換中 {0} 件" | "Replacing ({0} replaced)";
    BookmarkingLines "status.bookmarking": "該当行マーク中 {0} 行" | "Bookmarking ({0} lines)";
    BookmarkedLines "status.bookmarked": "{0} 行にブックマークを付けました" | "Bookmarked {0} lines";
    ISearchNext "status.isearch_next": "I-Search(↓): " | "I-Search(↓): ";
    ISearchPrev "status.isearch_prev": "I-Search(↑): " | "I-Search(↑): ";
    ISearchRegexNext "status.isearch_regex_next":
        "正規表現 I-Search(↓): " | "Regex I-Search(↓): ";
    ISearchRegexPrev "status.isearch_regex_prev":
        "正規表現 I-Search(↑): " | "Regex I-Search(↑): ";
    ISearchMigemoNext "status.isearch_migemo_next":
        "MIGEMO I-Search(↓): " | "Migemo I-Search(↓): ";
    ISearchMigemoPrev "status.isearch_migemo_prev":
        "MIGEMO I-Search(↑): " | "Migemo I-Search(↑): ";
    MigemoUnavailable "status.migemo_unavailable":
        "MIGEMO を使えません: {0}" | "Migemo is not available: {0}";
    ISearchNoMatch "status.isearch_no_match": " (見つかりません)" | " (No Matches)";
    ISearchBadRegex "status.isearch_bad_regex":
        " (正規表現が正しくありません)" | " (Invalid regex)";
    NoMatchingLines "status.no_matching_lines": "一致する行はありません" | "No matching lines";
    BoxCopying "status.copying": "コピー中" | "Copying";
    BoxCutting "status.cutting": "切り取り中" | "Cutting";
    BoxDeleting "status.deleting": "削除中" | "Deleting";
    BoxTyping "status.typing": "入力中" | "Typing";
    BoxPasting "status.pasting": "貼り付け中" | "Pasting";
    Indenting "status.indenting": "インデント中" | "Indenting";
    Sorting "status.sorting": "並べ替え中" | "Sorting";
    Converting "status.converting": "変換中" | "Converting";
    EditingLines "status.editing_lines": "処理中" | "Working";

    // ---- 文字コード変換・Base64・uudecode・HTML コピーの通知 ----
    CodeConvertNotInSjis "msg.code_convert_not_in_sjis":
        "Shift_JIS にない文字があるので、変換できません"
        | "Cannot convert: the selection contains characters not in Shift_JIS";
    CodeConvertNotInCode "msg.code_convert_not_in_code":
        "{0} にない文字があるので、変換できません"
        | "Cannot convert: the selection contains characters not in {0}";
    NotBase64 "msg.not_base64":
        "選んだ文字列は Base64 として読めません" | "The selection is not valid Base64";
    NotUuencode "msg.not_uuencode":
        "選んだ文字列は uuencode として読めません" | "The selection is not valid uuencode";
    DecodeSaveFailed "msg.decode_save_failed":
        "保存できませんでした: {0}" | "Could not save: {0}";
    HtmlCopyTooLarge "msg.html_copy_too_large":
        "選択が大きすぎて、HTML でコピーできません"
        | "The selection is too large to copy as HTML";
    CursorPasteTooLarge "msg.cursor_paste_too_large":
        "貼り付ける文字が多すぎて、すべてのカーソルには入れられません"
        | "The text is too large to paste at every cursor";

    // ---- コントロールコードのダイアログ ----
    CtrlCodeTitle "dialog.ctrl_code.title": "コントロールコードの入力" | "Control Code Input";
    CtrlCodeColCode "dialog.ctrl_code.col_code": "コード" | "Code";
    CtrlCodeColNotation "dialog.ctrl_code.col_notation": "表記" | "Notation";
    CtrlCodeColName "dialog.ctrl_code.col_name": "名前" | "Name";
    CtrlCodeColDesc "dialog.ctrl_code.col_desc": "説明" | "Description";

    // ---- 確認・エラーのメッセージ ----
    ConfirmReopen "msg.confirm_reopen":
        "このファイルは変更されています。再ロードを行うと変更が失われますが、よろしいですか？"
        | "This file has been modified.\nReloading will cause all changes to be lost. Continue?";
    ConfirmNoUndo "msg.confirm_no_undo":
        "この操作は元に戻せません。実行しますか？" | "This operation cannot be undone. Continue?";
    ConfirmSave "msg.confirm_save": "変更を保存しますか？" | "Save changes?";
    ConfirmSaveCharsetChanged "msg.confirm_save_charset_changed":
        "テキストの変更はありませんが、文字コードセットが変更されています。閉じる前に保存しますか？"
        | "The text has not changed, but the encoding has. Save before closing?";
    ErrorOpenFailed "msg.error_open_failed":
        "ファイルを開けませんでした。\n\n{0}\n{1}" | "Could not open the file.\n\n{0}\n{1}";
    OpenedOtherEncoding "msg.opened_other_encoding":
        "{0}\n\n\n既に開いているファイルを違う文字コードで開く場合は、\nファイルメニューから「開き直す」を使用してください。\n\n現在の文字コードセット=[{1}]\n新しい文字コードセット=[{2}]"
        | "{0}\n\n\nTo reopen a file with a different encoding,\nchoose \"Reopen\" from the File menu.\n\nCurrent encoding=[{1}]\nNew encoding=[{2}]";
    UncheckedCodePage "msg.unchecked_code_page":
        "{0} は、読めないバイトの退避と、保存で失われる文字の確認が働きません"
        | "{0}: unreadable bytes are not preserved and lost characters are not checked on save";
    SaveOpenElsewhere "msg.save_open_elsewhere":
        "'{0}'\nファイルを保存できません。\n他のウィンドウで使用中です。"
        | "'{0}'\nCannot save the file.\nIt is open in another window.";
    ErrorNewWindowFailed "msg.error_new_window_failed":
        "新しいウィンドウを作成できませんでした。\n{0}" | "Could not create a new window.\n{0}";
    ErrorSaveReadOnly "msg.error_save_read_only":
        "読み取り専用のファイルのため、保存しませんでした。\n編集した内容はそのまま残っています。\n\n{0}\n\n名前を付けて保存しますか？"
        | "The file is read-only, so it was not saved.\nYour edits are still in the editor.\n\n{0}\n\nSave under a different name?";
    ErrorSaveFailed "msg.error_save_failed":
        "保存できませんでした。編集した内容はそのまま残っています。\n\n{0}\n{1}{2}{3}\n\n名前を付けて保存しますか？"
        | "Could not save. Your edits are still in the editor.\n\n{0}\n{1}{2}{3}\n\nSave under a different name?";
    ErrorSaveKept "msg.error_save_kept":
        "\n\n保存先が失われたため、編集した内容を次の場所に残してあります。\n{0}"
        | "\n\nThe destination was lost, so your edits have been kept at:\n{0}";
    ErrorSaveBackup "msg.error_save_backup":
        "\n\n元のファイルのバックアップを次の場所に残してあります。\n{0}"
        | "\n\nA backup of the original file has been kept at:\n{0}";
    ConfirmMixedEol "msg.confirm_mixed_eol":
        "改行コードが混在しています。\n現在の入力改行コード {0} に統一しますか？"
        | "Line endings are mixed.\nConvert them all to the current input line ending {0}?";
    ConfirmLossySave "msg.confirm_lossy_save":
        "文字エンコード {0} で保存しようとしていますが、\n文字コード変換により一部の文字情報が失われます。\n保存処理を続行しますか？\n\n最初の場所: {1} 行 {2} 桁 「{3}」(U+{4})\nキャンセル=該当位置に移動"
        | "You are about to save as {0}, but\nsome characters will be lost in the encoding conversion.\nContinue saving?\n\nFirst location: Ln {1} Col {2} \"{3}\" (U+{4})\nCancel = go to that location";
    ConfirmSaveReadOnly "msg.confirm_save_read_only":
        "このファイルは上書き禁止です。名前を付けて保存しますか？"
        | "This file is read-only. Save it with a different name?";
    LockFailed "msg.lock_failed":
        "{0}を{1}でロックできませんでした。このファイルの排他制御は無効になります。"
        | "Could not lock {0} ({1}). Exclusive mode is off for this file.";
    LockModeDenyWrite "msg.lock_mode_deny_write": "上書き禁止" | "deny write";
    LockModeDenyReadWrite "msg.lock_mode_deny_read_write": "読み書き禁止" | "deny read and write";
    ConfirmOverwriteChanged "msg.confirm_overwrite_changed":
        "ファイルが外部で変更されています。上書きしますか？"
        | "The file has been changed by another program. Overwrite it?";
    BackupConfirmTitle "msg.backup_confirm_title": "バックアップ作成の確認" | "Confirm backup";
    BackupConfirmBody "msg.backup_confirm_body":
        "変更される前に、バックアップファイルを作成します。よろしいですか？\n[いいえ] を選ぶと作成せずに保存します。\n\n{0}\n↓\n{1}"
        | "Create a backup before saving?\nChoose [No] to save without a backup.\n\n{0}\n↓\n{1}";
    BackupFailed "msg.backup_failed":
        "バックアップの作成に失敗しました。元ファイルへの上書きを継続して行いますか。"
        | "Failed to create the backup. Continue to overwrite the original file?";
    BackupRecycleFailed "status.backup_recycle_failed":
        "バックアップをごみ箱へ送れませんでした: {0}"
        | "Could not send the backup to the Recycle Bin: {0}";
    SaveCharsLost "status.save_chars_lost":
        "一部の文字情報が、保存時の変換により失われました"
        | "Some characters were lost in the encoding conversion when saving";
    LaunchCancelled "status.launch_cancelled":
        "管理者としての起動は取り消されました" | "Starting as administrator was cancelled";
    LaunchNoAssociation "status.launch_no_association":
        "このファイルを開くアプリが登録されていません"
        | "No app is associated with this file";
    OpenDefaultFailed "status.open_default_failed":
        "既定のアプリで開けませんでした: {0}" | "Could not open in the default app: {0}";
    UrlNoAssociation "status.url_no_association":
        "この URL を開くアプリが登録されていません" | "No app is associated with this URL";
    UrlOpenFailed "status.url_open_failed":
        "URL を開けませんでした: {0}" | "Could not open the URL: {0}";
    TerminalFailed "status.terminal_failed":
        "{0}を起動できませんでした: {1}" | "Could not start {0}: {1}";
    TerminalCmdAdminBlocked "status.terminal_cmd_admin_blocked":
        "フォルダーの名前に % か \" があるため、管理者のコマンドプロンプトを開けません"
        | "Cannot open Command Prompt as administrator because the folder name contains % or \"";
    TerminalNameCmd "terminal.name_cmd": "コマンドプロンプト" | "Command Prompt";
    TerminalNamePs "terminal.name_ps": "PowerShell" | "PowerShell";
    FilePropsTitle "dialog.file_props.title": "ファイルのプロパティ" | "File properties";
    FilePropsCopy "dialog.file_props.copy": "コピー(&C)" | "&Copy";
    FilePropsClose "dialog.file_props.close": "閉じる" | "Close";
    FilePropsName "file_props.name": "ファイル名" | "File name";
    FilePropsFolder "file_props.folder": "フォルダー" | "Folder";
    FilePropsSize "file_props.size": "サイズ" | "Size";
    FilePropsModified "file_props.modified": "更新日時" | "Modified";
    FilePropsReadOnly "file_props.read_only": "読み取り専用" | "Read-only";
    FilePropsEncoding "file_props.encoding": "文字コード" | "Encoding";
    FilePropsUnicodeEol "file_props.unicode_eol": "Unicode の改行" | "Unicode line breaks";
    FilePropsInputEol "file_props.input_eol": "入力の改行コード" | "Input line ending";
    FilePropsEolCounts "file_props.eol_counts": "改行の数" | "Line endings";
    FilePropsLines "file_props.lines": "行の数" | "Lines";
    FilePropsTextSize "file_props.text_size": "本文のサイズ" | "Text size";
    FilePropsType "file_props.type": "タイプ" | "Type";
    FilePropsState "file_props.state": "状態" | "State";
    FilePropsYes "file_props.yes": "はい" | "Yes";
    FilePropsNo "file_props.no": "いいえ" | "No";
    FilePropsOn "file_props.on": "扱う" | "On";
    FilePropsOff "file_props.off": "扱わない" | "Off";
    FilePropsNone "file_props.none": "なし" | "None";
    FilePropsBomWith "file_props.bom_with": " (BOM あり)" | " (with BOM)";
    FilePropsBomNone "file_props.bom_none": " (BOM なし)" | " (no BOM)";
    FilePropsBytes "file_props.bytes": "{0} バイト" | "{0} bytes";
    FilePropsTextBytes "file_props.text_bytes": "{0} バイト (UTF-8)" | "{0} bytes (UTF-8)";
    FilePropsTempApplied "file_props.temp_applied": " (一時的に適用)" | " (temporarily applied)";
    FilePropsStateModified "file_props.state_modified": "変更あり" | "Modified";
    FilePropsStateView "file_props.state_view": "ビューモード" | "View mode";
    FilePropsStateForbidden "file_props.state_forbidden": "上書き禁止" | "Overwrite forbidden";
    FilePropsStateLoading "file_props.state_loading": "読み込み中" | "Loading";
    FilePropsListSep "file_props.list_sep": "、" | ", ";
    RecoverAsk "msg.recover_ask":
        "前回、烈風が正しく終了しなかったため、保存されていない文書が {0} 件あります。復元しますか？"
        | "Reppuu did not exit normally last time. There are {0} unsaved documents. Recover them?";
    RecoverAskOne "msg.recover_ask_one":
        "前回、烈風が正しく終了しなかったため、保存されていない文書が 1 件あります。復元しますか？"
        | "Reppuu did not exit normally last time. There is 1 unsaved document. Recover it?";
    AutosaveSkipped "status.autosave_skipped":
        "自動保存を見送りました: {0}" | "Autosave skipped: {0}";
    AutosaveReasonChanged "status.autosave_reason_changed":
        "ファイルが外部で変更されています" | "the file was changed by another program";
    AutosaveReasonLoss "status.autosave_reason_loss":
        "文字コードで表せない文字があります" | "some characters cannot be saved in this encoding";
    AutosaveReasonBackupConfirm "status.autosave_reason_backup_confirm":
        "バックアップの確認が必要です" | "a backup confirmation is needed";
    AutosaveReasonBackupFailed "status.autosave_reason_backup_failed":
        "バックアップを作成できません" | "the backup cannot be created";
    AutosaveReasonMixedEol "status.autosave_reason_mixed_eol":
        "改行コードが混在しています" | "line endings are mixed";
    AutosaveReasonFailed "status.autosave_reason_failed":
        "保存に失敗しました" | "saving failed";
    CopyFailed "msg.copy_failed": "コピーできませんでした。\n{0}" | "Could not copy.\n{0}";
    PasteFailed "msg.paste_failed": "貼り付けできませんでした。\n{0}" | "Could not paste.\n{0}";
    MenuFailed "msg.menu_failed":
        "メニューを表示できませんでした。\n{0}" | "Could not show the menu.\n{0}";
    ClipboardReadFailed "msg.clipboard_read_failed":
        "クリップボードから読めませんでした。\n{0}" | "Could not read from the clipboard.\n{0}";
    ReplaceTooLarge "msg.replace_too_large":
        "置換の量が大きすぎて、置換できませんでした。" | "The replacement is too large to perform.";

    // ---- 外部更新の通知(ダイアログとステータスバー) ----
    UpdateTitle "msg.update_title": "ファイルが更新されました" | "File has changed";
    UpdateBody "msg.update_body":
        "このファイルは外部のエディタ等で変更されています。"
        | "This file has been altered by an external editor or other program.";
    UpdateDiscard "msg.update_discard":
        "再読込すると、烈風での変更は失われます。" | "Reloading discards your changes in Reppuu.";
    UpdateReload "dialog.update.reload": "再読込(&R)" | "&Reload";
    UpdateClose "dialog.update.close": "閉じる(&C)" | "&Close";
    UpdateAutoReload "dialog.update.auto_reload":
        "以後未編集で再読込(&L)" | "Autoreload whi&le not modified";
    UpdateNotifyOnly "dialog.update.notify_only": "以後通知メッセージのみ(&M)" | "Notify &me only";
    UpdateOff "dialog.update.off": "以後更新を監視しない(&N)" | "Do&n't watch for updates";
    FileUpdatedNotice "status.file_updated": "★ファイル更新 {0}" | "★File updated at {0}";
    FileMissingNotice "status.file_missing": "ファイルが見つかりません: {0}" | "File not found: {0}";

    // ---- ファイルまわりのメッセージ(最近使ったファイル、ドラッグ&ドロップ、前回と違う文字コード) ----
    RecentFileMissing "msg.recent_file_missing":
        "ファイルが見つかりません。\n\n{0}" | "File not found.\n\n{0}";
    RecentFolderMissing "msg.recent_folder_missing":
        "フォルダーが見つかりません。\n\n{0}" | "Folder not found.\n\n{0}";
    DropOthersIgnored "status.drop_others":
        "ほかの{0}個のファイルは開いていません" | "{0} other file(s) were not opened";
    DropFolderOnly "status.drop_folder_only":
        "フォルダーは開けません" | "Folders cannot be opened";
    EncodingMismatchTitle "msg.encoding_mismatch_title":
        "文字コード情報" | "Character Encoding";
    EncodingMismatch "msg.encoding_mismatch":
        "{0}\n\nこのファイルを文字コード {1} で開こうとしていますが、前回は別の文字コード {2} で開かれています。\n前回と同じ文字コードを使いますか？\n\n・[はい(Y)]  ＝{3}\n・[いいえ(N)]＝{4}\n"
        | "{0}\n\nOpening in {1}, but it has been opened in {2} last time.\nUse same character formatting as last time?\n\n\t[(Y)es]  ={3}\n\t[(N)o]={4}\n";

    // ---- 検索・置換・行ジャンプのメッセージ ----
    FindEmpty "find.empty": "検索条件を指定してください。" | "Please supply a search term first.";
    RegexErrorTitle "find.regex_error_title": "正規表現エラー" | "Regular Expression Error";
    RegexError "find.regex_error":
        "正規表現の書き方が正しくありません。" | "The regular expression is not valid.";
    WrappedForward "find.wrapped_forward": "▼先頭から再検索しました" | "▼Restarted search from top";
    WrappedBackward "find.wrapped_backward": "▲末尾から再検索しました" | "▲Restarted search from bottom";
    NotFoundForward "find.not_found_forward": "▽見つかりませんでした" | "▽Not Found";
    NotFoundBackward "find.not_found_backward": "△見つかりませんでした" | "△Not Found";
    NotFoundMessageForward "find.not_found_message_forward":
        "前方(↓) に文字列 '{0}' が１つも見つかりません。"
        | "Forward searching (↓) for '{0}' found no further instances.";
    NotFoundMessageBackward "find.not_found_message_backward":
        "後方(↑) に文字列 '{0}' が１つも見つかりません。"
        | "Reverse searching (↑) for '{0}' found no further instances.";
    ReplaceEmpty "replace.empty": "文字列を指定してください。" | "Please specify the string to search for.";
    ReplaceReachedEnd "replace.reached_end":
        "最後まで置換しました。" | "Replaced all occurrences to end of file.";
    ReplacedCount "replace.count": "{0}箇所を置換しました。" | "Changed {0} occurrences";
    JumpInvalid "jump.invalid":
        "正しく行番号を入力してください。" | "Please input correct line number";

    // ---- Grep の結果の見出しと末尾(文書の中身になる文字列。先頭の空白は意味がある) ----
    GrepHeadQuery "grep.head.query": "□検索条件  \"{0}\"" | "□ Search Conditions  \"{0}\"";
    GrepHeadFileSearch "grep.head.file_search":
        "□検索条件  「ファイル検索」" | "□ Search Conditions  [File Search]";
    GrepHeadReplaceTo "grep.head.replace_to": "置換後 \"{0}\"" | "Replace with \"{0}\"";
    GrepHeadReplaceClipboard "grep.head.replace_clipboard":
        "置換後 (クリップボードから貼り付け)" | "Replace with (pasted from the clipboard)";
    GrepHeadTarget "grep.head.target": "検索対象   {0}" | "Search Target   {0}";
    GrepHeadExcludeFiles "grep.head.exclude_files": "除外ファイル   {0}" | "Exclude Files   {0}";
    GrepHeadExcludeFolders "grep.head.exclude_folders":
        "除外フォルダー   {0}" | "Exclude Folders   {0}";
    GrepHeadFolder "grep.head.folder": "フォルダー   {0}" | "Folder   {0}";
    GrepHeadSubfolders "grep.head.subfolders":
        " (サブフォルダーも検索)" | " (Include Subfolders)";
    GrepHeadWord "grep.head.word": " (単語単位で探す)" | " (Match Whole Word)";
    GrepHeadCaseOff "grep.head.case_off":
        " (英大文字小文字を区別しない)" | " (Case Insensitive)";
    GrepHeadCaseOn "grep.head.case_on": " (英大文字小文字を区別する)" | " (Case Sensitive)";
    GrepHeadRegex "grep.head.regex": " (正規表現)" | " (Regex)";
    GrepHeadEncodingAuto "grep.head.encoding_auto":
        " (文字コードセットの自動判別)" | " (Detect encoding automatically)";
    GrepHeadEncoding "grep.head.encoding": " (文字コードセット：{0})" | " (Encoding: {0})";
    GrepHeadOutLine "grep.head.out_line": " (一致した行を出力)" | " (Output matched lines)";
    GrepHeadOutPart "grep.head.out_part": " (一致した部分を出力)" | " (Output matched parts)";
    GrepHeadOutUnmatched "grep.head.out_unmatched":
        " (一致しなかった行を出力)" | " (Output unmatched lines)";
    GrepHeadFirstOnly "grep.head.first_only":
        " (ファイル毎最初のみ検索)" | " (First match per file only)";
    GrepFound "grep.found": "{0} 個が検索されました。" | "{0} items were found.";
    GrepReplaced "grep.replaced": "{0} 個を置換しました。" | "{0} items replaced.";
    GrepTime "grep.time": "処理時間: {0}ミリ秒" | "Processing time: {0}ms";
    GrepSuspended "grep.suspended": "中断しました。" | "Suspended.";
    GrepTruncated "grep.truncated":
        "結果が {0} 行を超えたので、打ち切りました。"
        | "Output was cut off because the results exceeded {0} lines.";
    GrepFilesChecked "grep.files_checked": "調べたファイル: {0} 個" | "Files searched: {0}";
    GrepFilesNonText "grep.files_non_text":
        "文字でないので飛ばしたファイル: {0} 個" | "Skipped non-text files: {0}";
    GrepFilesUnreadable "grep.files_unreadable":
        "開けなかったファイル: {0} 個" | "Files that could not be opened: {0}";
    GrepMore "grep.more": "ほかに {0} 個" | "{0} more";
    GrepFilesWritten "grep.files_written": "書き換えたファイル: {0} 個" | "Files modified: {0}";
    GrepSkipBackup "grep.skip_backup":
        "バックアップを作成できなかったので置換しなかったファイル: {0} 個"
        | "Files not replaced because a backup could not be made: {0}";
    GrepSkipUnencodable "grep.skip_unencodable":
        "元の文字コードで書けない文字があるので置換しなかったファイル: {0} 個"
        | "Files not replaced because the original encoding cannot hold the new text: {0}";
    GrepSkipBakFile "grep.skip_bak_file":
        "バックアップファイル(.bak)なので置換しなかったファイル: {0} 個"
        | "Backup files (.bak) not replaced: {0}";
    GrepSkipOpenModified "grep.skip_open_modified":
        "開いていて変更があるので置換しなかったファイル: {0} 個"
        | "Open files with unsaved changes, not replaced: {0}";
    GrepSkipChanged "grep.skip_changed":
        "読み込んだあとに外部で変更されたので置換しなかったファイル: {0} 個"
        | "Files changed by another program after reading, not replaced: {0}";
    GrepSkipNotReopened "grep.skip_not_reopened":
        "開き直さなかったファイル: {0} 個" | "Files not reloaded: {0}";
    GrepWriteFailed "grep.write_failed": "書き込めませんでした。 [{0}]" | "Could not write. [{0}]";

    // ---- Grep の実行(進捗、実行前確認の通知) ----
    GrepProgress "status.grep_progress":
        "Grep 中: {0} 個のファイル、{1} 件" | "Grep: {0} files, {1} hits";
    GrepRunning "grep.running": "Grepの処理中です。" | "Grep is running.";
    GrepTitle "grep.title": "【Grep】{0}" | "[Grep] {0}";
    GrepTitleFileSearch "grep.title_file_search": "【Grep】" | "[Grep]";
    GrepErrPlaceEmpty "grep.err.place_empty":
        "検索対象フォルダーを指定してください。" | "Please specify the folder to search.";
    GrepErrPlaceInvalid "grep.err.place_invalid":
        "検索対象フォルダーが正しくありません。" | "The folder to search is not valid.";
    GrepErrQuote "grep.err.quote":
        "対象ファイル・除外ファイル・除外フォルダーの指定は、引用符で正しく囲んでください。"
        | "Enclose the patterns in Filters, Exclude file and Exclude folder correctly in double quotes.";
    GrepErrFolderInPattern "grep.err.folder_in_pattern":
        "ファイル指定にはフォルダーを含められません。" | "A file pattern cannot contain a folder.";
    GrepErrExcludeRegex "grep.err.exclude_regex":
        "除外ファイルの正規表現が正しくありません。"
        | "The regular expression in Exclude file is invalid.";

    // ---- パネルの文言(末尾の「(X)」がアクセスキー) ----
    PanelFindQuery "panel.find_query": "条件(N)" | "Find what(N)";
    PanelUp "panel.up": "上検索(U)" | "Search Up(U)";
    PanelDown "panel.down": "下検索(D)" | "Search Down(D)";
    PanelBookmark "panel.bookmark": "該当行マーク(B)" | "Bookmark(B)";
    PanelClose "panel.close": "閉じる(X)" | "Close(X)";
    PanelWord "panel.word": "単語単位で探す(W)" | "Match Whole Word(W)";
    PanelCase "panel.case": "英大文字と小文字を区別する(C)" | "Case Sensitive(C)";
    PanelRegex "panel.regex": "正規表現(E)" | "Regex(E)";
    PanelReplaceIterative "panel.replace_iterative":
        "すべて置換は置換の繰返し(I)" | "Replace All iteratively(I)";
    PanelNotify "panel.notify":
        "見つからないときにメッセージを表示(M)" | "Display a message if not found(M)";
    PanelAutoCloseFind "panel.auto_close_find":
        "検索パネルを自動的に閉じる(L)" | "Automatically close the search panel(L)";
    PanelWrapSearch "panel.wrap_search":
        "先頭(末尾)から再検索する(Z)" | "Re-start search from beginning(end)(Z)";
    PanelReplaceFind "panel.replace_find": "置換前(N)" | "Find what(N)";
    PanelReplaceWith "panel.replace_with": "置換後(P)" | "Replace with(P)";
    PanelReplace "panel.replace": "置換(R)" | "Replace(R)";
    PanelReplaceAll "panel.replace_all": "すべて置換(A)" | "Replace All(A)";
    PanelPasteClip "panel.paste_clip":
        "クリップボードから貼り付ける(T)" | "Paste from Clipboard(T)";
    PanelAutoCloseReplace "panel.auto_close_replace":
        "置換パネルを自動的に閉じる(L)" | "Automatically close the replace panel(L)";
    PanelReplaceTargetHead "panel.replace_target_head": "置換対象" | "Replace";
    PanelReplaceScopeHead "panel.replace_scope_head": "範囲" | "Scope";
    PanelMethodOverwrite "panel.method_overwrite": "選択文字(0)" | "Overwrite(0)";
    PanelMethodInsertBefore "panel.method_insert_before": "選択始点挿入(1)" | "Insert before(1)";
    PanelMethodInsertAfter "panel.method_insert_after": "選択終点追加(2)" | "Insert after(2)";
    PanelMethodDeleteLine "panel.method_delete_line": "行削除(3)" | "Delete line(3)";
    PanelScopeSelection "panel.scope_selection": "選択範囲(S)" | "Selected text(S)";
    PanelScopeAll "panel.scope_all": "ファイル全体(O)" | "Whole document(O)";
    PanelLineNumber "panel.line_number": "行番号(N)" | "Line Number(N)";
    PanelJumpLayout "panel.jump_layout": "折り返し単位の行番号(R)" | "Use Layout(R)";
    PanelJumpCrlf "panel.jump_crlf": "改行単位の行番号(W)" | "Use CRLF(W)";
    PanelJump "panel.jump": "ジャンプ(J)" | "Jump(J)";
    PanelGrepFind "panel.grep_find": "検索(F)" | "Find(F)";
    PanelGrepFolder "panel.grep_folder": "検索場所(L)" | "Look in(L)";
    PanelGrepBrowse "panel.grep_browse": "..." | "...";
    PanelGrepUp "panel.grep_up": "上階層へ(U)" | "Move Up(U)";
    PanelGrepCurrent "panel.grep_current": "現フォルダー(G)" | "Current Folder(G)";
    PanelGrepSubfolders "panel.grep_subfolders":
        "サブフォルダーも検索(S)" | "Include Subfolders(S)";
    PanelGrepDefaultFolder "panel.grep_default_folder":
        "カレントフォルダーが初期値(D)" | "Current Folder as Default(D)";
    PanelGrepFilters "panel.grep_filters": "対象ファイル(I)" | "Filters(I)";
    PanelGrepExcludeFiles "panel.grep_exclude_files": "除外ファイル(J)" | "Exclude Files(J)";
    PanelGrepExcludeRegex "panel.grep_exclude_regex": "正規表現(Q)" | "Regex(Q)";
    PanelGrepExcludeFolders "panel.grep_exclude_folders":
        "除外フォルダー(K)" | "Exclude Folders(K)";
    PanelGrepOutputHead "panel.grep_output_head": "結果出力" | "Result Output";
    PanelGrepOutLine "panel.grep_out_line": "該当行(1)" | "Matched Line(1)";
    PanelGrepOutPart "panel.grep_out_part": "該当部分(2)" | "Matched Part(2)";
    PanelGrepOutUnmatched "panel.grep_out_unmatched": "否該当行(3)" | "Unmatched Line(3)";
    PanelGrepFormatHead "panel.grep_format_head": "結果出力形式" | "Output Format";
    PanelGrepFormatNormal "panel.grep_format_normal": "ノーマル(4)" | "Normal(4)";
    PanelGrepFormatEachFile "panel.grep_format_each_file": "ファイル毎(5)" | "Each File(5)";
    PanelGrepFormatResultOnly "panel.grep_format_result_only": "結果のみ(6)" | "Result Only(6)";
    PanelGrepFirstOnly "panel.grep_first_only":
        "ファイル毎最初のみ検索(7)" | "First Match per File(7)";
    PanelGrepPerFolder "panel.grep_per_folder": "フォルダー毎に表示(8)" | "Output Each Folder(8)";
    PanelGrepBaseFolder "panel.grep_base_folder":
        "ベースフォルダー表示(9)" | "Output with Relative Path(9)";
    PanelGrepEncoding "panel.grep_encoding": "文字コードセット(A): {0}" | "Encoding(A): {0}";
    PanelGrepEncodingAuto "panel.grep_encoding_auto": "自動選択" | "Auto";
    GrepPickFolder "grep.pick_folder":
        "検索するフォルダーを選んでください" | "Select the folder to search";
    PanelGrepReplaceWith "panel.grep_replace_with": "置換後(Z)" | "Replace with(Z)";
    PanelGrepPaste "panel.grep_paste":
        "クリップボードの内容で置換(V)" | "Replace from Clipboard(V)";
    PanelGrepBackup "panel.grep_backup": "バックアップ作成(B)" | "Make Backup(B)";
    PanelGrepThisFile "panel.grep_this_file": "このファイルだけを検索(M)" | "This file only(M)";
    GrepThisFileUnsaved "status.grep_this_file_unsaved":
        "保存していない変更は、探す対象になりません" | "Unsaved changes are not searched";
    GrepReplaceSaveFirst "grep.replace_save_first":
        "保存してから Grep 置換をしてください" | "Save the file before Grep replace";
    GrepReplaceEmpty "grep.replace_empty":
        "置換条件を指定してください。" | "Please specify the text to find.";
    GrepReplaceClipboardEmpty "grep.replace_clipboard_empty":
        "クリップボードに有効なデータがありません！"
        | "There is no valid data in the clipboard!";
    GrepReplaceClipboardNotStarted "status.grep_replace_clipboard_empty":
        "クリップボードに文字がないため、Grep 置換を始めませんでした"
        | "Grep replace was not started because the clipboard has no text";
    GrepReplaceTitle "grep.replace_title": "【Grep置換】{0}" | "[Grep Replace] {0}";
    MenuGrep "menu.search.grep": "Grep(&G)..." | "&Grep...";
    MenuGrepReplace "menu.search.grep_replace": "Grep 置換(&A)..." | "Grep repl&ace...";
    MenuTagJump "menu.search.tag_jump": "タグジャンプ(&T)" | "&Tag jump";
    MenuTagJumpBack "menu.search.tag_jump_back": "タグジャンプから戻る(&K)" | "Tag jump bac&k";
    TagJumpFailed "status.tag_jump_failed": "タグジャンプできません" | "Cannot tag jump";
    TagJumpBackFailed "status.tag_jump_back_failed":
        "タグジャンプバックできません" | "Cannot jump back";
    TagJumpNoWord "status.tag_jump_no_word":
        "タグジャンプする語がありません" | "No word to tag jump";
    TagJumpSearching "status.tag_jump_searching":
        "タグファイルを探しています" | "Searching tag files";
    TagJumpLocating "status.tag_jump_locating":
        "タグの行を探しています" | "Locating the tag";
    TagJumpNoFile "status.tag_jump_no_file":
        "タグファイルが見つかりません" | "No tag file was found";
    TagJumpNotFound "status.tag_jump_not_found":
        "タグファイルに「{0}」が見つかりません" | "\"{0}\" was not found in the tag files";
    TagJumpMaking "status.tag_jump_making":
        "タグファイルを作成しています" | "Creating the tag file";
    TagJumpMade "status.tag_jump_made":
        "タグファイルを作成しました: {0}" | "Created the tag file: {0}";
    TagsListTitle "tags.list_title": "タグジャンプの一覧" | "Tag Jump List";
    TagsKeyword "tags.keyword": "キーワード(&K):" | "&Keyword:";
    TagsCase "tags.case": "英大文字と小文字を区別する(&C)" | "&Case sensitive";
    TagsAnywhere "tags.anywhere":
        "名前の途中にも一致する(&A)" | "Match &anywhere in the name";
    TagsColName "tags.col_name": "名前" | "Name";
    TagsColDepth "tags.col_depth": "階層" | "Level";
    TagsColLine "tags.col_line": "行" | "Line";
    TagsColKind "tags.col_kind": "種類" | "Kind";
    TagsColFile "tags.col_file": "ファイル" | "File";
    TagsColNote "tags.col_note": "備考" | "Notes";
    TagsSearching "tags.searching": "探しています..." | "Searching...";
    TagsCount "tags.count": "{0} 件" | "{0} found";
    TagsNoneFound "tags.none_found": "見つかりません" | "No matches";
    TagsNoFile "tags.no_file": "タグファイルが見つかりません" | "No tag file was found";
    TagsTooMany "tags.too_many":
        "{0} 件を超えたため、先頭の {0} 件を出しています"
        | "More than {0} matches; showing the first {0}";
    TagsBaseFolder "tags.base_folder":
        "探し始めるフォルダー: {0}" | "Search starts in: {0}";
    TagsJump "tags.jump": "ジャンプ(&J)" | "&Jump";
    TagsMakeTitle "tags.make_title": "タグファイルの作成" | "Create Tag File";
    TagsMakeFolder "tags.make_folder": "フォルダー(&F):" | "&Folder:";
    TagsMakeBrowse "tags.make_browse": "..." | "...";
    TagsMakeUp "tags.make_up": "上へ(&U)" | "&Up";
    TagsMakeSubfolders "tags.make_subfolders":
        "サブフォルダーも対象にする(&S)" | "Include &subfolders";
    TagsMakeOptions "tags.make_options": "ctags のオプション(&O):" | "ctags &options:";
    TagsMakeCreate "tags.make_create": "作成(&C)" | "&Create";
    TagsMakePickFolder "tags.make_pick_folder":
        "タグファイルを作るフォルダーの選択" | "Select the folder for the tag file";
    TagsMakeNoFolder "tags.make_no_folder":
        "フォルダーがありません。\n{0}" | "The folder does not exist.\n{0}";
    TagsCtagsMissing "tags.ctags_missing":
        "ctags.exe が見つからないため、タグファイルを作成できません。\nctags.exe を烈風エディタと同じフォルダーか、PATH の通ったフォルダーに置いてください。"
        | "ctags.exe was not found, so the tag file cannot be created.\nPlace ctags.exe in the Reppuu Editor folder or in a folder on the PATH.";
    TagsMakeFailed "tags.make_failed":
        "タグファイルを作成できませんでした。\n{0}" | "Could not create the tag file.\n{0}";
    TagsMakeExitCode "tags.make_exit_code":
        "ctags が終了コード {0} で終わりました" | "ctags exited with code {0}";
    TagsMakeBusy "tags.make_busy":
        "タグファイルを作成しています。終わってからやり直してください。"
        | "A tag file is being created. Try again after it finishes.";
    MenuBracket "menu.search.bracket": "対応する括弧へ(&R)" | "Matching b&racket";
    BracketNotFound "status.bracket_not_found":
        "対括弧が見つかりません。" | "No matching bracket.";
    MenuCompare "menu.search.compare": "ファイルを比較(&C)..." | "&Compare files...";
    CompareDlgTitle "compare.dlg.title": "ファイル内容比較" | "File Compare";
    CompareDlgLabel "compare.dlg.label":
        "比較するファイルを下から選択してください(&C):"
        | "&Choose a file from below to use as comparison:";
    CompareDlgSide "compare.dlg.side": "左右に表示(&T)" | "Display side-by-side(&T)";
    CompareFound "compare.found": "異なる箇所が見つかりました。" | "Some differences were found.";
    CompareNone "compare.none":
        "異なる箇所は見つかりませんでした。" | "Did not find any differences.";
    CompareOtherClosed "compare.other_closed":
        "比較する相手のウィンドウが閉じられたので、比較をやめました"
        | "Comparison canceled because the other window was closed";
    MenuDiff "menu.search.diff": "差分を表示(&D)..." | "Show &differences...";
    MenuDiffNext "menu.search.diff_next": "次の差分へ(&D)" | "Next &difference";
    MenuDiffPrev "menu.search.diff_prev": "前の差分へ(&E)" | "Pr&evious difference";
    MenuDiffReset "menu.search.diff_reset": "差分の表示を消す(&E)" | "Clear diff&erences";
    DiffNone "diff.none":
        "DIFF差分は見つかりませんでした。" | "No differences were found by DIFF.";
    DiffNextNotFound "diff.next_not_found":
        "前方(↓) に差分が見つかりません。" | "Forwards (↓) searching didn't find differences.";
    DiffPrevNotFound "diff.prev_not_found":
        "後方(↑) に差分が見つかりません。" | "Backward (↑) searching didn't find differences.";
    DiffNotFound "diff.not_found":
        "比較するファイルが見つかりません。" | "File to be used for comparison wasn't found.";
    DiffFileNotFound "diff.file_not_found":
        "比較するファイルが見つかりません。\n{0}\n{1}"
        | "File to be used for comparison wasn't found.\n{0}\n{1}";
    DiffBinary "diff.binary":
        "DIFF差分を行おうとしたファイルはバイナリファイルです。"
        | "The file to be used for comparison appears to be a binary file.";
    DiffLoading "diff.loading":
        "読み込み中の文書とは比べられません。"
        | "Cannot compare with a document that is still loading.";
    DiffProgress "diff.progress": "比較中 {0} 行" | "Comparing {0} lines";
    DiffCanceledByEdit "diff.canceled_by_edit":
        "書き換えたので、比較をやめました"
        | "Comparison canceled because the text was changed";
    DiffDlgTitle "diff.dlg.title": "DIFF差分表示" | "DIFF Differences";
    DiffDlgEditFile "diff.dlg.edit_file": "編集中のファイル" | "Current Editor File";
    DiffDlgGroup "diff.dlg.group": "比較するファイル" | "Compare with";
    DiffDlgExternal "diff.dlg.external": "外部ファイルを指定" | "Using External File";
    DiffDlgBrowse "diff.dlg.browse": "参照(&R)..." | "Select(&R)...";
    DiffDlgOpen "diff.dlg.open": "他の編集中のファイル" | "Other Open Editor Files";
    DiffDlgCase "diff.dlg.case": "大文字小文字の同一視(&C)" | "&Case Insensitive";
    DiffDlgSpace "diff.dlg.space": "空白無視(&W)" | "Ignore &Whitespace";
    DiffDlgSpaceChange "diff.dlg.space_change":
        "空白変更無視(&B)" | "Ignore diff in whitespace(&B)";
    DiffDlgBlankLines "diff.dlg.blank_lines": "空白行無視(&L)" | "Ignore Blank &Lines";
    DiffDlgTab "diff.dlg.tab": "タブ空白変換(&T)" | "&Tab whitespace diff";
    DiffDlgSide "diff.dlg.side": "編集中ファイルが..." | "Editor File is...";
    DiffDlgNew "diff.dlg.new": "新ファイル(&N)" | "&New File";
    DiffDlgOld "diff.dlg.old": "旧ファイル(&D)" | "Ol&d File";
    DiffDlgJump "diff.dlg.jump":
        "次の差分(前の差分)へ移動時" | "Jump to Prev(Next) diff";
    DiffDlgShowMessage "diff.dlg.show_message":
        "見つからないときにメッセージを表示(&M)" | "Show &message if not found";
    DiffDlgWrap "diff.dlg.wrap":
        "先頭（末尾）から再検索する(&Z)" | "Continue search from top of file(&Z)";
    DiffDlgNotifyNone "diff.dlg.notify_none":
        "DIFF差分がないときにメッセージを表示" | "Show message if no differences found";
    DiffDlgBrowseTitle "diff.dlg.browse_title": "比較するファイル" | "Compare with";
    DiffTruncated "diff.truncated":
        "違いが多い箇所は、まとめて変更として表示しました"
        | "Regions with many differences were marked as changed as a whole";
    BracketSearching "status.bracket_searching":
        "対括弧を探しています..." | "Searching for matching bracket...";

    // ---- アウトラインウィンドウ(末尾の「(&X)」・先頭の「&X」がアクセスキー) ----
    OutlineTitleTree "outline.title_tree": "テキスト トピックツリー" | "Text Topic Tree";
    OutlineTitleWz "outline.title_wz": "WZ階層付テキスト" | "WZ Hierarchy Text";
    OutlineTitleCpp "outline.title_cpp": "C++ メソッドツリー" | "C++ Method Tree";
    OutlineTitleC "outline.title_c": "C 関数一覧" | "C Function List";
    OutlineTitleJava "outline.title_java": "Java メソッドツリー" | "Java Method Tree";
    OutlineTitlePython "outline.title_python": "Python メソッドツリー" | "Python Method Tree";
    OutlineTitleCobol "outline.title_cobol": "COBOL アウトライン" | "COBOL Outline";
    OutlineTitleVb "outline.title_vb":
        "Visual Basic アウトライン" | "Visual Basic Outline";
    OutlineTitlePlsql "outline.title_plsql": "PL/SQL 関数一覧" | "PL/SQL Function List";
    OutlineTitlePerl "outline.title_perl": "Perl 関数一覧" | "Perl Function List";
    OutlineTitleAsm "outline.title_asm": "アセンブラ アウトライン" | "Assembler Outline";
    OutlineTitleHtml "outline.title_html": "HTML" | "HTML";
    OutlineTitleTex "outline.title_tex": "TeX" | "TeX";
    OutlineTitleErlang "outline.title_erlang": "Erlang 関数一覧" | "Erlang Function List";
    OutlineTitleRule "outline.title_rule": "ルールファイル" | "Rule File";
    OutlineRuleNone "outline.rule_none":
        "ルールファイルが指定されていません。" | "No rule file is specified.";
    OutlineRuleUnreadable "outline.rule_unreadable":
        "ルールファイルを読み込めません: {0}" | "Cannot read the rule file: {0}";
    OutlineTitleBookmarks "outline.title_bookmarks": "ブックマーク" | "Bookmark";
    OutlineAutoClose "outline.auto_close": "自動的に閉じる(&D)" | "Automatically Close(&D)";
    OutlineFocus "outline.focus": "フォーカスを移す(&F)" | "Swap &Focus";
    OutlineSort "outline.sort": "並び(&S)" | "&Sort";
    OutlineIgnoreBlank "outline.ignore_blank": "空行を無視する(&B)" | "Ignore &blank lines";
    OutlineCopy "outline.copy": "コピー(&C)" | "&Copy";
    OutlineJump "outline.jump": "ジャンプ(&J)" | "&Jump";
    OutlineCancel "outline.cancel": "キャンセル(&X)" | "Cancel(&X)";
    OutlineColumnLine "outline.column_line": "行" | "Line";
    OutlineColumnText "outline.column_text": "内容" | "Text";
    OutlineMenuDelete "outline.menu_delete": "ブックマーク削除(&D)" | "&Delete bookmark";
    OutlineMenuDeleteAll "outline.menu_delete_all":
        "ブックマーク全削除(&A)" | "Delete &All bookmarks";
    OutlineAnalyzing "outline.analyzing": "解析中..." | "Analyzing...";
    OutlineWaitingLoad "outline.waiting_load":
        "読み込みが終わってから解析します" | "Analysis will start after loading.";
    OutlineMore "outline.more":
        "(ほかに {0} 個の見出しがあります)" | "({0} more headings)";

    // ---- ファイルのダイアログ、文字コードの指定 ----
    DialogOpenTitle "dialog.open_title": "開く" | "Open";
    DialogSaveTitle "dialog.save_title": "名前を付けて保存" | "Save As";
    FilterUser "dialog.filter_user": "ユーザー指定" | "User setting";
    FilterText "dialog.filter_text": "テキストファイル" | "Text File";
    FilterAll "dialog.filter_all": "すべてのファイル" | "All Files";
    DialogCharsetLabel "dialog.charset_label": "文字コードセット(&C):" | "En&coding:";
    CharsetAuto "dialog.charset_auto": "自動選択" | "Auto";
    DialogBomLabel "dialog.bom_label": "&BOM" | "&BOM";
    DialogEolLabel "dialog.eol_label": "改行コード(&E):" | "&End of line:";
    SaveEolAsIs "dialog.save_eol_as_is": "変換なし" | "as is";
    DialogReadOnly "dialog.read_only":
        "読み取り専用ファイルとして開く(&R)" | "Open as &read-only";
    DialogRecentFile "dialog.recent_file": "最近のファイル(&F):" | "Recent &File:";
    DialogRecentFolder "dialog.recent_folder": "最近のフォルダー(&D):" | "Recent Fol&der:";
    CharsetDialogTitle "dialog.charset_title": "文字コードの指定" | "Select Encoding";
    CharsetCodePageItem "dialog.charset_code_page": "コードページ..." | "Code page...";
    CodePageTitle "dialog.code_page.title": "コードページの選択" | "Select Code Page";
    CodePageFilterLabel "dialog.code_page.filter_label": "絞り込み(&F):" | "&Filter:";
    CodePageColNumber "dialog.code_page.col_number": "番号" | "Number";
    CodePageColName "dialog.code_page.col_name": "名前" | "Name";
    DialogOk "dialog.ok": "OK" | "OK";
    DialogCancel "dialog.cancel": "キャンセル" | "Cancel";

    // ---- メニュー(日本語は「(&X)」、英語は語中の「&」がアクセスキー。ツールチップ名はここから生成) ----
    MenuTopFile "menu.top.file": "ファイル(&F)" | "&File";
    MenuTopEdit "menu.top.edit": "編集(&E)" | "&Edit";
    MenuTopSearch "menu.top.search": "検索(&S)" | "&Search";
    MenuTopGo "menu.top.go": "移動(&G)" | "&Go";
    MenuTopView "menu.top.view": "表示(&V)" | "&View";
    MenuTopTools "menu.top.tools": "ツール(&T)" | "&Tools";
    MenuTopWindow "menu.top.window": "ウィンドウ(&W)" | "&Window";
    MenuTopHelp "menu.top.help": "ヘルプ(&H)" | "&Help";
    MenuNew "menu.file.new": "新規作成(&N)" | "&New";
    MenuOpen "menu.file.open": "開く(&O)..." | "&Open...";
    MenuSave "menu.file.save": "上書き保存(&S)" | "&Save";
    MenuSaveAs "menu.file.save_as": "名前を付けて保存(&A)..." | "Save &as...";
    MenuSaveAll "menu.file.save_all": "すべて保存(&V)" | "Sa&ve all";
    MenuSaveAndClose "menu.file.save_and_close": "保存して閉じる(&H)" | "Save, t&hen close";
    MenuFileProperties "menu.file.properties":
        "ファイルのプロパティ(&I)..." | "File propert&ies...";
    MenuBrowse "menu.file.browse": "既定のアプリで開く(&U)" | "Open in defa&ult app";
    MenuTerminalSub "menu.file.terminal_sub": "ターミナルで開く(&M)" | "Open in ter&minal";
    MenuTerminalCmd "menu.file.terminal_cmd": "コマンドプロンプト(&C)" | "&Command Prompt";
    MenuTerminalPs "menu.file.terminal_ps": "PowerShell(&P)" | "&PowerShell";
    MenuTerminalCmdAdmin "menu.file.terminal_cmd_admin":
        "コマンドプロンプト(管理者)(&M)" | "Command Prompt (ad&min)";
    MenuTerminalPsAdmin "menu.file.terminal_ps_admin":
        "PowerShell(管理者)(&D)" | "PowerShell (a&dmin)";
    MenuRedraw "menu.view.redraw": "再描画(&R)" | "&Redraw";
    MenuClose "menu.file.close": "閉じる(&C)" | "&Close";
    MenuCloseUntitled "menu.file.close_untitled": "閉じて新規作成(&L)" | "C&lose and new";
    MenuCloseOpen "menu.file.close_open": "閉じて開く(&P)..." | "Close and o&pen...";
    MenuRecentFiles "menu.file.recent_files":
        "最近使ったファイル(&F)" | "Recent &files";
    MenuRecentFolders "menu.file.recent_folders":
        "最近使ったフォルダー(&D)" | "Recent fol&ders";
    MenuRecentNone "menu.file.recent_none": "(なし)" | "(None)";
    MenuQuitAll "menu.file.quit_all": "終了(&X)" | "E&xit";
    MenuReopenSub "menu.file.reopen_sub": "開き直す(&R)" | "&Reopen";
    MenuReopenSame "menu.file.reopen_same": "今の文字コード(&C)" | "&Current encoding";
    MenuReopenSjis "menu.file.reopen_sjis": "SJIS(&S)" | "&SJIS";
    MenuReopenJis "menu.file.reopen_jis": "JIS(&J)" | "&JIS";
    MenuReopenEuc "menu.file.reopen_euc": "EUC(&E)" | "&EUC";
    MenuReopenLatin1 "menu.file.reopen_latin1": "Latin1(&L)" | "&Latin1";
    MenuReopenUtf16 "menu.file.reopen_utf16": "UTF-16(&1)" | "UTF-&16";
    MenuReopenUtf16Be "menu.file.reopen_utf16be": "UTF-16BE(&B)" | "UTF-16&BE";
    MenuReopenUtf8 "menu.file.reopen_utf8": "UTF-8(&8)" | "UTF-&8";
    MenuReopenCesu8 "menu.file.reopen_cesu8": "CESU-8(&U)" | "CES&U-8";
    MenuReopenUtf7 "menu.file.reopen_utf7": "UTF-7(&7)" | "UTF-&7";
    MenuReopenCodePage "menu.file.reopen_code_page": "コードページ(&P)..." | "Code &page...";
    MenuUndo "menu.edit.undo": "元に戻す(&U)" | "&Undo";
    MenuRedo "menu.edit.redo": "やり直し(&R)" | "&Redo";
    MenuCut "menu.edit.cut": "切り取り(&T)" | "Cu&t";
    MenuCopy "menu.edit.copy": "コピー(&C)" | "&Copy";
    MenuPaste "menu.edit.paste": "貼り付け(&P)" | "&Paste";
    MenuDelete "menu.edit.delete": "削除(&D)" | "&Delete";
    MenuSelectAll "menu.edit.select_all": "すべて選択(&A)" | "Select &all";
    MenuPasteBox "menu.edit.paste_box": "矩形で貼り付け(&X)" | "Paste as bo&x";
    MenuCopyAsSub "menu.edit.copy_as_sub": "コピーの形式(&Y)" | "Cop&y as";
    MenuLineSub "menu.edit.line_sub": "行(&L)" | "&Line";
    MenuDeleteCutSub "menu.edit.delete_cut_sub": "削除と切り取り(&E)" | "D&elete and cut";
    MenuIndentSub "menu.edit.indent_sub": "インデントと空白(&N)" | "I&ndent and whitespace";
    MenuConvertSub "menu.edit.convert_sub": "変換(&V)" | "Con&vert";
    MenuDeleteWordLeft "menu.edit.delete_word_left":
        "単語の先頭まで削除(&S)" | "Delete to word &start";
    MenuDeleteWordRight "menu.edit.delete_word_right":
        "単語の末尾まで削除(&E)" | "Delete to word &end";
    MenuIndentTab "menu.edit.indent_tab": "タブでインデント(&T)" | "Indent with &tab";
    MenuUnindentTab "menu.edit.unindent_tab": "タブのインデントを減らす(&U)" | "O&utdent with tab";
    MenuIndentSpace "menu.edit.indent_space": "空白でインデント(&S)" | "Indent with &spaces";
    MenuUnindentSpace "menu.edit.unindent_space":
        "空白のインデントを減らす(&P)" | "Outdent with s&paces";
    MenuCursorSub "menu.edit.cursor_sub": "カーソルの移動(&C)" | "&Cursor";
    MenuJumpHistoryPrev "menu.edit.jump_history_prev":
        "前の位置へ戻る(&B)" | "&Back";
    MenuJumpHistoryNext "menu.edit.jump_history_next":
        "次の位置へ進む(&F)" | "&Forward";
    MenuJumpHistoryAdd "menu.edit.jump_history_add":
        "今の位置を履歴に追加(&A)" | "&Add position to history";
    MenuSearchStart "menu.search.search_start":
        "検索を始めた位置へ戻る(&S)" | "Back to search &start";
    MenuFind "menu.search.find": "検索(&F)..." | "&Find...";
    MenuFindNext "menu.search.find_next": "次を検索(&N)" | "Find &next";
    MenuFindPrev "menu.search.find_prev": "前を検索(&P)" | "Find &previous";
    MenuReplace "menu.search.replace": "置換(&R)..." | "&Replace...";
    MenuMarkToggle "menu.search.mark_toggle":
        "検索の印を付ける・外す(&M)" | "Toggle search &marks";
    MenuJump "menu.search.jump": "指定行へ移動(&L)..." | "Go to &line...";
    MenuGoDirectTagJump "menu.go.direct_tag_jump":
        "ダイレクトタグジャンプ(&J)" | "Direct tag &jump";
    MenuGoKeywordTagJump "menu.go.keyword_tag_jump":
        "キーワードを指定してタグジャンプ(&W)..." | "Tag jump by key&word...";
    MenuGoMakeTagFile "menu.go.make_tag_file":
        "タグファイルの作成(&G)..." | "Create ta&g file...";
    MenuISearchSub "menu.search.isearch_sub": "インクリメンタルサーチ(&I)" | "&Incremental search";
    MenuISearchNext "menu.search.isearch_next":
        "次へ(&N)" | "&Next";
    MenuISearchPrev "menu.search.isearch_prev":
        "前へ(&P)" | "&Previous";
    MenuISearchRegexNext "menu.search.isearch_regex_next":
        "正規表現で次へ(&R)" | "&Regex next";
    MenuISearchRegexPrev "menu.search.isearch_regex_prev":
        "正規表現で前へ(&E)" | "R&egex previous";
    MenuISearchMigemoNext "menu.search.isearch_migemo_next":
        "MIGEMO で次へ(&M)" | "&Migemo next";
    MenuISearchMigemoPrev "menu.search.isearch_migemo_prev":
        "MIGEMO で前へ(&G)" | "Mi&gemo previous";
    MenuOutline "menu.search.outline": "アウトライン(&O)" | "&Outline";
    MenuBookmarkList "menu.search.bookmark_list":
        "ブックマークの一覧(&L)" | "Bookmark &list";
    MenuBookmarkSub "menu.search.bookmark_sub": "ブックマーク(&M)" | "Book&marks";
    MenuBookmarkToggle "menu.search.bookmark_toggle":
        "ブックマークを付ける・外す(&T)" | "&Toggle bookmark";
    MenuBookmarkNext "menu.search.bookmark_next":
        "次のブックマークへ(&N)" | "&Next bookmark";
    MenuBookmarkPrev "menu.search.bookmark_prev":
        "前のブックマークへ(&P)" | "&Previous bookmark";
    MenuBookmarkClear "menu.search.bookmark_clear":
        "ブックマークをすべて外す(&A)" | "Remove &all bookmarks";
    MenuShowToolbar "menu.settings.toolbar": "ツールバー(&T)" | "&Toolbar";
    MenuShowStatusBar "menu.settings.status_bar": "ステータスバー(&S)" | "&Status bar";
    MenuShowTabBar "menu.settings.tab_bar": "タブバー(&B)" | "Tab &bar";
    MenuShowFunctionKeys "menu.view.function_keys": "ファンクションキー(&F)" | "&Function keys";
    MenuShowMinimap "menu.view.minimap": "ミニマップ(&M)" | "&Minimap";
    MenuCommonSettings "menu.settings.common": "共通設定(&O)..." | "C&ommon settings...";
    MenuFontSettings "menu.settings.font": "フォント(&F)..." | "&Font...";
    MenuWrapSub "menu.settings.wrap_sub": "折り返し(&W)" | "&Wrap";
    MenuSplitSub "menu.view.split_sub": "分割(&P)" | "S&plit";
    MenuWrapNone "menu.settings.wrap_none": "折り返さない(&N)" | "&No wrap";
    MenuWrapColumn "menu.settings.wrap_column":
        "指定の桁で折り返す(&C)" | "Wrap at &column";
    MenuWrapWindow "menu.settings.wrap_window":
        "ウィンドウの幅で折り返す(&W)" | "Wrap at &window width";
    MenuToggleOverwrite "menu.settings.toggle_overwrite":
        "挿入モード(&S)" | "In&sert mode";
    MenuViewMode "menu.settings.view_mode": "ビューモード(&O)" | "View m&ode";
    MenuCharset "menu.settings.charset": "文字コードを指定(&E)..." | "Set &encoding...";
    MenuEolSub "menu.settings.eol_sub": "入力の改行コード(&G)" | "Input line endin&g";
    MenuEolCrlf "menu.settings.eol_crlf":
        "CRLF(&C)" | "&CRLF";
    MenuEolLf "menu.settings.eol_lf": "LF(&L)" | "&LF";
    MenuEolCr "menu.settings.eol_cr": "CR(&R)" | "C&R";
    MenuAbout "menu.help.about": "バージョン情報(&A)" | "&About";
    MenuSplitV "menu.window.split_v": "上下に分割(&B)" | "Split top and &bottom";
    MenuSplitVOff "menu.window.split_v_off":
        "上下の分割を解除(&B)" | "Remove top and &bottom split";
    MenuSplitH "menu.window.split_h": "左右に分割(&R)" | "Split left and &right";
    MenuSplitHOff "menu.window.split_h_off":
        "左右の分割を解除(&R)" | "Remove left and &right split";
    MenuSplitVh "menu.window.split_vh": "縦横に分割(&F)" | "Split &four ways";
    MenuSplitVhOff "menu.window.split_vh_off":
        "縦横の分割を解除(&F)" | "Remove &four-way split";
    OutlineTipUpdate "outline.tip.update": "更新" | "Update";
    OutlineTipWindow "outline.tip.window": "ウィンドウの位置" | "Window Position";
    OutlineTipClose "outline.tip.close": "閉じる" | "Close";
    OutlineBandUpdate "outline.band.update": "更新(&U)" | "&Update";
    OutlineBandCopy "outline.band.copy": "コピー(&C)" | "&Copy";
    OutlineBandWindow "outline.band.window": "ウィンドウの位置(&W)" | "&Window Position";
    OutlineBandClose "outline.band.close": "閉じる(&X)" | "Close(&X)";
    DockLeft "outline.dock.left": "左ドッキング(&L)" | "Dock &Left";
    DockRight "outline.dock.right": "右ドッキング(&R)" | "Dock &Right";
    DockTop "outline.dock.top": "上ドッキング(&T)" | "Dock &Top";
    DockBottom "outline.dock.bottom": "下ドッキング(&B)" | "Dock &Bottom";
    DockFloating "outline.dock.floating": "フローティング(&F)" | "&Floating";
    DockNoDock "outline.dock.no_dock": "ドッキング禁止(&I)" | "No Docking(&I)";
    DockSync "outline.dock.sync": "ドッキング配置を同期(&S)" | "&Sync Docking Layout";
    DockInheritCommon "outline.dock.inherit_common":
        "ドッキング配置を共通継承(&C)" | "Use &Common Docking Layout";
    DockInheritType "outline.dock.inherit_type":
        "ドッキング配置をタイプ別継承(&Y)" | "Use T&ype Docking Layout";
    DockUnify "outline.dock.unify": "継承情報を統一(&U)" | "&Unify Docking Layouts";
    DockUnifyConfirm "outline.dock.unify_confirm":
        "現在の画面のドッキング配置情報をすべての共通設定・タイプ別設定にコピーして統一します。\n(現在開いている他画面の状態も統一します。)"
        | "This copies the docking layout of this window to the common setting and all type settings.\n(The other open windows are unified too.)";
    MenuCloseAll "menu.window.close_all": "すべて閉じる(&E)" | "Clos&e all";
    MenuCloseOthers "menu.window.close_others":
        "このウィンドウ以外を閉じる(&O)" | "Close &others";
    MenuNextWindow "menu.window.next": "次のウィンドウ(&N)" | "&Next window";
    MenuPrevWindow "menu.window.prev": "前のウィンドウ(&P)" | "&Previous window";
    MenuWindowList "menu.window.list": "ウィンドウの一覧(&L)..." | "Window &list...";
    MenuCascade "menu.window.cascade": "重ねて表示(&A)" | "C&ascade";
    MenuTileStacked "menu.window.tile_stacked":
        "上下に並べて表示(&S)" | "Show windows &stacked";
    MenuTileSideBySide "menu.window.tile_side_by_side":
        "左右に並べて表示(&I)" | "Show windows s&ide by side";
    MenuTopmost "menu.window.topmost": "常に手前に表示(&T)" | "Always on &top";
    MenuMaximizeV "menu.window.maximize_v": "縦方向に最大化(&V)" | "Maximize &vertically";
    MenuMaximizeH "menu.window.maximize_h": "横方向に最大化(&Z)" | "Maximize hori&zontally";
    MenuMinimizeAll "menu.window.minimize_all": "すべて最小化(&M)" | "&Minimize all";
    MenuWindowListSub "menu.window.list_sub": "開いているウィンドウ(&W)" | "Open &windows";
    MenuNewWindow "menu.file.new_window":
        "新しいウィンドウ(&W)" | "New &window";
    MenuCloseGroup "menu.tab.close_group": "グループを閉じる(&G)" | "Close &group";
    MenuTabOpsSub "menu.window.tab_ops": "タブ(&B)" | "Ta&bs";
    MenuGroupWindows "menu.tab.group_windows": "グループ化(&U)" | "Gro&up windows";
    MenuCloseLeft "menu.tab.close_left":
        "左のタブをすべて閉じる(&L)" | "Close tabs to the &left";
    MenuCloseRight "menu.tab.close_right":
        "右のタブをすべて閉じる(&R)" | "Close tabs to the &right";
    MenuNextGroup "menu.tab.next_group": "次のグループ(&N)" | "&Next group";
    MenuPrevGroup "menu.tab.prev_group": "前のグループ(&P)" | "&Previous group";
    MenuMoveTabRight "menu.tab.move_right": "タブを右へ移動(&I)" | "Move tab r&ight";
    MenuMoveTabLeft "menu.tab.move_left": "タブを左へ移動(&F)" | "Move tab le&ft";
    MenuNewTabGroup "menu.tab.separate": "新しいグループに分ける(&W)" | "Move to ne&w group";
    MenuJoinNext "menu.tab.join_next":
        "次のグループへ移す(&X)" | "Move to ne&xt group";
    MenuJoinPrev "menu.tab.join_prev":
        "前のグループへ移す(&V)" | "Move to pre&vious group";
    MenuCloseOtherTabs "menu.tab.close_others":
        "このタブ以外を閉じる(&O)" | "Close &other tabs";
    MenuCopyFileName "menu.tab.copy_name":
        "ファイル名をコピー(&N)" | "Copy file &name";
    MenuCopyFilePath "menu.tab.copy_path":
        "パスをコピー(&P)" | "Copy &path";
    MenuOpenFolder "menu.tab.open_folder":
        "ファイルの場所を開く(&T)" | "Open con&taining folder";

    // ---- タブバー ----
    TabListToPaths "tab.list.to_paths":
        "パス名一覧に切替える(&W)" | "Switch to Path List(&W)";
    TabListToNames "tab.list.to_names":
        "タブ名一覧に切替える(&W)" | "Switch to Tab Name List(&W)";
    TabListShowAll "tab.list.show_all": "すべて表示(&A)" | "Show All(&A)";
    TabTipList "tab.tip.list":
        "左クリック: タブ名一覧\n右クリック: パス名一覧"
        | "Left-click: Tab name list\nRight-click: Path list";
    TabTipClose "tab.tip.close": "タブを閉じる" | "Close Tab";
    TabTipQuitAll "tab.tip.quit_all": "編集の全終了" | "Quit All Editors";
    TabTipScrollPrev "tab.tip.scroll_prev": "前のタブを表示" | "Show previous tabs";
    TabTipScrollNext "tab.tip.scroll_next": "次のタブを表示" | "Show next tabs";

    // ---- ツールバーの検索ボックス ----
    SearchBoxTip "toolbar.search_box.tip": "検索ボックス" | "Search box";

    // ---- 設定ファイルに出力する説明(行頭の「# 」は書き出し側で付与) ----
    NoteSettingsHeader1 "settings_file.header1": "烈風エディタの設定ファイル。変えたい項目の行を書き換えて保存してください。" | "Reppuu Editor settings file. Edit the lines of the items you want to change, then save.";
    NoteSettingsHeader2 "settings_file.header2": "烈風エディタでこのファイルを保存すると、すぐ反映されます。" | "When you save this file in Reppuu Editor, the changes take effect immediately.";
    NoteColorHelp1 "settings_file.color_help1": "色の上書き。キーは色の項目の名前、値は空白で区切った並びです。" | "Color overrides. The key is the name of a color item, and the value is a list separated by spaces.";
    NoteColorHelp2 "settings_file.color_help2": "  #RRGGBB は文字色、bg:#RRGGBB は背景色、bold は太字、underline は下線(nobold・nounderline は消す)。書いた部分だけを上書きします。" | "  #RRGGBB is the text color, bg:#RRGGBB is the background color, bold is bold, underline is underline (nobold and nounderline turn them off). Only the parts you write are overridden.";
    NoteColorHelp3 "settings_file.color_help3": "  例: comment = \"#7FB07F\"   keyword1 = \"#80B0FF bold\"   bracket = \"bg:#505070\"" | "  Example: comment = \"#7FB07F\"   keyword1 = \"#80B0FF bold\"   bracket = \"bg:#505070\"";
    NoteColorHelp4 "settings_file.color_help4": "烈風の色の設定の画面は、既定と違う部分だけをここに書きます(既定と同じ色にすると、その行は消えます)。" | "The color settings screen of Reppuu Editor writes only the parts that differ from the default here (if a color is set back to the default, its line is removed).";
    NoteNameReplaceHelp "settings_file.name_replace_help": "ファイル名の簡易表示の置換。上から順に、from を to に替える(大文字小文字は区別しない。from には %REPPUU% などのメタ文字列も使える)。" | "Replacements for the simplified file name display. They are applied from top to bottom, replacing from with to (case is not distinguished; from can also use meta strings such as %REPPUU%).";
    NoteValue "settings_file.value": "値: " | "Value: ";
    NoteHintText "settings_file.hint.text": "文字列" | "Text";
    NoteHintTextOrEmpty "settings_file.hint.text_or_empty": "文字列(空でもよい)" | "Text (may be empty)";
    NoteHintHotKey "settings_file.hint.hotkey": "\"{0}\" の形(空でもよい)" | "In the form \"{0}\" (may be empty)";
    NoteHintTextList "settings_file.hint.text_list": "文字列の並び(空でもよい)" | "List of text (may be empty)";
    NoteHintRange "settings_file.hint.range": "{0}〜{1}" | "{0} to {1}";
    NoteHintLanguage "settings_file.hint.language":
        "auto / ja / en / 言語ファイルの名前(拡張子なし)"
        | "auto / ja / en / name of a language file (without the extension)";
    NoteFontFace "settings_file.font.face": "フォントの名前(見つからないときは、ＭＳ ゴシックなどの候補から選ぶ)" | "Font name (if not found, one of the candidates such as MS Gothic is used)";
    NoteFontSize "settings_file.font.size": "フォントのサイズ(ポイント)" | "Font size (points)";
    NoteEditTabWidth "settings_file.edit.tab_width": "タブ幅(桁)" | "Tab width (columns)";
    NoteEditInsertSpaces "settings_file.edit.insert_spaces": "Tab キーで、タブの代わりに空白を入れる" | "Insert spaces instead of a tab with the Tab key";
    NoteEditAutoIndent "settings_file.edit.auto_indent": "Enter で前の行の字下げをコピーする" | "Copy the indent of the previous line with Enter";
    NoteEditAutoIndentZenkakuSpace "settings_file.edit.auto_indent_zenkaku_space": "全角空白も字下げとみなす" | "Treat full-width spaces as indent too";
    NoteWrapMode "settings_file.wrap.mode": "折り返しの方法(折り返さない / 指定桁 / ウィンドウの右端)" | "Wrap method (no wrap / set column / right edge of the window)";
    NoteWrapColumn "settings_file.wrap.column": "指定桁で折り返すときの桁数" | "Number of columns when wrapping at a set column";
    NoteViewToolbar "settings_file.view.toolbar": "ツールバーを表示する" | "Show the toolbar";
    NoteViewStatusBar "settings_file.view.status_bar": "ステータスバーを表示する" | "Show the status bar";
    NoteViewLineNumbers "settings_file.view.line_numbers": "行番号を表示する" | "Show line numbers";
    NoteViewRuler "settings_file.view.ruler": "ルーラーを表示する" | "Show the ruler";
    NoteViewShowSpace "settings_file.view.show_space": "半角空白の記号を表示する" | "Show a mark for half-width spaces";
    NoteViewShowTab "settings_file.view.show_tab": "タブの記号を表示する" | "Show a mark for tabs";
    NoteViewShowZenkakuSpace "settings_file.view.show_zenkaku_space": "全角空白の記号を表示する" | "Show a mark for full-width spaces";
    NoteViewShowEol "settings_file.view.show_eol": "改行の記号を表示する" | "Show a mark for line ends";
    NoteViewShowEof "settings_file.view.show_eof": "文書の終わり(EOF)の記号を表示する" | "Show a mark for the end of the document (EOF)";
    NoteViewScrollPastEnd "settings_file.view.scroll_past_end": "最後の行が画面の上端に来るまでスクロールできるようにする" | "Allow scrolling until the last line reaches the top of the screen";
    NoteViewAmbiguousWidth "settings_file.view.ambiguous_width": "幅があいまいな文字の桁数(フォントに合わせる / 1桁 / 2桁)" | "Columns for ambiguous-width characters (match the font / 1 column / 2 columns)";
    NoteFileNewEncoding "settings_file.file.new_encoding": "新規の文書の文字コード(CP は、new_code_page のコードページ)" | "Character encoding of new documents (CP uses the code page of new_code_page)";
    NoteFileNewCodePage "settings_file.file.new_code_page": "新規の文書の文字コードが CP のときの、コードページの番号" | "Code page number when the encoding of new documents is CP";
    NoteFileNewBom "settings_file.file.new_bom": "新規の文書に BOM を付ける" | "Add a BOM to new documents";
    NoteFileNewEol "settings_file.file.new_eol": "新規の文書の改行コード" | "Line ending of new documents";
    NoteFileConfirmMixedEol "settings_file.file.confirm_mixed_eol": "保存するとき、改行コードが混在していれば確認する" | "Confirm when saving if line endings are mixed";
    NoteFileRestoreCaret "settings_file.file.restore_caret": "ファイルを開いたとき、前回のキャレットの位置に戻す" | "Restore the previous caret position when opening a file";
    NoteFileRestoreBookmarks "settings_file.file.restore_bookmarks": "ファイルを開いたとき、前回のブックマークを戻す" | "Restore the previous bookmarks when opening a file";
    NoteFileWatchUpdates "settings_file.file.watch_updates": "開いているファイルがほかのプログラムに書き換えられたら気づく" | "Notice when an open file is changed by another program";
    NoteFileUneditableIfUnwritable "settings_file.file.uneditable_if_unwritable": "上書き禁止(読み取り専用の属性など)のファイルは、ビューモードと同じく編集できなくする" | "Make write-protected files (such as those with the read-only attribute) uneditable, as in view mode";
    NoteFileShareMode "settings_file.file.share_mode": "開いている間のファイルの排他制御(しない / 上書きを禁止する / 読み書きを禁止する)" | "File locking while open (none / deny writing / deny reading and writing)";
    NoteFileAutosave "settings_file.file.autosave": "決めた間隔で、変更のある文書を自動的に上書き保存する" | "Automatically save modified documents at a set interval";
    NoteFileAutosaveMinutes "settings_file.file.autosave_minutes": "自動保存の間隔(分)" | "Autosave interval (minutes)";
    NoteBackupEnabled "settings_file.backup.enabled": "保存するとき、置き換える前の元のファイルのバックアップを作る" | "When saving, make a backup of the original file before replacing it";
    NoteBackupKind "settings_file.backup.kind": "バックアップの名前の付け方(bak: 拡張子を .bak に替える / numbered: 拡張子を .b00 からの連番に替える / date: 名前の後ろに日付と時刻を付ける / format: 詳細の書式)" | "Backup naming (bak: change the extension to .bak / numbered: change the extension to a number starting at .b00 / date: append the date and time to the name / format: detailed format)";
    NoteBackupRetainExtension "settings_file.backup.retain_extension": "kind が bak のとき、元の拡張子を残す(readme.txt.bak)" | "Keep the original extension when kind is bak (readme.txt.bak)";
    NoteBackupGenerations "settings_file.backup.generations": "kind が numbered のときの世代数" | "Number of generations when kind is numbered";
    NoteBackupDateBase "settings_file.backup.date_base": "kind が date か format のときの日時の基準(save: 保存したとき / modified: 前回の更新日時)" | "Date and time source when kind is date or format (save: time of saving / modified: previous modification time)";
    NoteBackupDateParts "settings_file.backup.date_parts": "kind が date のときに名前へ付ける項目(Y: 年 / M: 月 / D: 日 / h: 時 / m: 分 / s: 秒 を並べる)" | "Parts added to the name when kind is date (list Y: year / M: month / D: day / h: hour / m: minute / s: second)";
    NoteBackupFormat "settings_file.backup.format": "kind が format のときの書式($0: ファイル名 / $1〜$9: 1〜9 個上のフォルダー名 / *: 拡張子 / %Y %y %m %d %H %M %S: 日時 / %%: %。.\\ などの相対パスはバックアップの置き場所から)" | "Format when kind is format ($0: file name / $1 to $9: name of the folder 1 to 9 levels up / *: extension / %Y %y %m %d %H %M %S: date and time / %%: %. A relative path such as .\\ is from the backup location)";
    NoteBackupFolder "settings_file.backup.folder": "バックアップを作るフォルダー(空なら元のファイルと同じフォルダー。なければ作る)" | "Folder to make backups in (empty means the same folder as the original file; created if missing)";
    NoteBackupFolderRemovableOnly "settings_file.backup.folder_removable_only": "folder を、元のファイルがリムーバブルのドライブにあるときだけ使う" | "Use folder only when the original file is on a removable drive";
    NoteBackupRecycle "settings_file.backup.recycle": "作ったバックアップをごみ箱へ送る" | "Send the created backup to the Recycle Bin";
    NoteBackupConfirm "settings_file.backup.confirm": "バックアップを作る前に確認する" | "Confirm before making a backup";
    NoteRecoveryEnabled "settings_file.recovery.enabled": "異常終了に備えて、変更のある文書を裏で定期的に書き出す(次の起動で復元できる)" | "Periodically write out modified documents in the background in case of a crash (they can be restored at the next start)";
    NoteHistoryMaxFiles "settings_file.history.max_files": "最近使ったファイルの件数" | "Number of recently used files";
    NoteHistoryMaxFolders "settings_file.history.max_folders": "最近使ったフォルダーの件数" | "Number of recently used folders";
    NoteOutlineHeadingMarks "settings_file.outline.heading_marks": "アウトライン解析で、見出しにする行の最初の文字(この中の文字で始まる行を見出しにする)" | "First characters of heading lines in outline analysis (lines starting with one of these characters become headings)";
    NoteOutlineNumberedHeadings "settings_file.outline.numbered_headings": "アウトライン解析で、番号(1. 1.2 ① 一、 (1) 第1章 など)で始まる行も見出しにする" | "In outline analysis, also treat lines starting with a number (1. 1.2 ① 一、 (1) 第1章, etc.) as headings";
    NoteOutlineAutoClose "settings_file.outline.auto_close": "アウトラインウィンドウで項目を選択したら、自動的に閉じる" | "Close the outline window automatically when an item is selected in it";
    NoteOutlineFocusOnJump "settings_file.outline.focus_on_jump": "アウトラインウィンドウで項目を選択したら、本文にフォーカスを移す" | "Move focus to the text when an item is selected in the outline window";
    NoteTabBarShow "settings_file.tab_bar.show": "タブバーを表示する" | "Show the tab bar";
    NoteTabBarGroup "settings_file.tab_bar.group": "ウィンドウをまとめてグループ化する(タブバーを表示しているときだけ働く)" | "Group windows together (works only while the tab bar is shown)";
    NoteTabBarRetainEmpty "settings_file.tab_bar.retain_empty": "最後のファイルを閉じたとき、(無題)の文書を残す" | "Keep a (No Title) document when the last file is closed";
    NoteTabBarCloseOne "settings_file.tab_bar.close_one": "ウィンドウの閉じるボタンは、現在のファイルだけを閉じる" | "The window's close button closes only the current file";
    NoteTabBarOpenNewWindow "settings_file.tab_bar.open_new_window": "外部から起動するときは、新しいウィンドウで開く" | "Open in a new window when launched from outside";
    NoteTabBarIcon "settings_file.tab_bar.icon": "タブにアイコンを表示する" | "Show icons on tabs";
    NoteTabBarSameWidth "settings_file.tab_bar.same_width": "すべてのタブを同じ幅にする" | "Make all tabs the same width";
    NoteTabBarCloseButton "settings_file.tab_bar.close_button": "タブの閉じるボタン(出さない / いつも出す / マウスが乗っているタブにだけ出す)" | "Close button on tabs (never show / always show / show only on the tab under the mouse)";
    NoteTabBarSortList "settings_file.tab_bar.sort_list": "タブの一覧(右端の▼)を名前の順に並べる" | "Sort the tab list (the ▼ at the right end) by name";
    NoteTabBarMultiLine "settings_file.tab_bar.multi_line": "入りきらないタブを次の段に送る(多段)" | "Move tabs that do not fit to the next row (multiple rows)";
    NoteTabBarPosition "settings_file.tab_bar.position": "タブバーを置く場所(上 / 下 / 右 / 左)" | "Where to place the tab bar (top / bottom / right / left)";
    NoteTabBarWheel "settings_file.tab_bar.wheel": "タブの上のマウスホイールで、タブを切り替える" | "Switch tabs with the mouse wheel over the tabs";
    NoteSplitSyncVscroll "settings_file.split.sync_vscroll": "分割したペインの垂直スクロールの同期をとる" | "Sync vertical scrolling of split panes";
    NoteSplitSyncHscroll "settings_file.split.sync_hscroll": "分割したペインの水平スクロールの同期をとる" | "Sync horizontal scrolling of split panes";
    NoteUiLanguage "settings_file.ui.language": "表示の言語(OS に従う / 日本語 / 英語 / lang フォルダーに追加した言語ファイルの名前。次の起動から反映)" | "Display language (follow the OS / Japanese / English / the name of a language file added to the lang folder; applied from the next start)";
    NoteUiTheme "settings_file.ui.theme": "配色のテーマ(OS に従う / ライト / ダーク)" | "Color theme (follow the OS / light / dark)";
    NoteEditCopyNoSelection "settings_file.edit.copy_no_selection": "選択がないときのコピー・切り取りで、キャレットの行を対象にする" | "When copying or cutting with no selection, copy the caret's line";
    NoteEditLineModePaste "settings_file.edit.line_mode_paste": "行単位でコピーした文字列を、キャレットの行の前に貼り付ける" | "Text copied as whole lines is pasted before the caret's line";
    NoteEditCopyDeselect "settings_file.edit.copy_deselect": "コピーしたら選択を外す" | "Deselect after copying";
    NoteEditCopyWrapBreaks "settings_file.edit.copy_wrap_breaks": "コピー・切り取りで、折り返しの位置に改行を付ける" | "When copying or cutting, add line breaks at wrap points";
    NoteEditPasteConvertEol "settings_file.edit.paste_convert_eol": "貼り付ける文字列の改行を、入力改行コードにそろえる" | "Convert line breaks in pasted text to the input line ending";
    NoteFormatDateKind "settings_file.format.date_kind": "日付の書式(OS の長い形式 / 書式の文字列)" | "Date format (OS long format / format string)";
    NoteFormatDate "settings_file.format.date": "日付の書式の文字列(date_kind が custom のとき。yyyy MM dd dddd など。'…' は文字のまま)" | "Date format string (when date_kind is custom; yyyy MM dd dddd, etc.; '…' is kept as literal text)";
    NoteFormatTimeKind "settings_file.format.time_kind": "時刻の書式(OS の既定の形式 / 書式の文字列)" | "Time format (OS default format / format string)";
    NoteFormatTime "settings_file.format.time": "時刻の書式の文字列(time_kind が custom のとき。HH mm ss tt など。'…' は文字のまま)" | "Time format string (when time_kind is custom; HH mm ss tt, etc.; '…' is kept as literal text)";
    NoteFormatQuote "settings_file.format.quote": "引用符(選択範囲内全行引用符付きコピーで、行の頭に付ける文字列)" | "Quotation mark (text added to the start of each line when copying the selected lines with quotation marks)";
    NoteEditBoxMoveLock "settings_file.edit.box_move_lock": "(矩形選択)の移動のあと、選択をロックして矩形を広げ続ける" | "After moving a box selection, lock the selection and keep extending the box";
    NoteGeneralWordBothEnds "settings_file.general.word_both_ends": "単語単位で移動するときに、単語の両端に止まる" | "Stop at both ends of a word when moving by word";
    NoteGeneralParaBothEnds "settings_file.general.para_both_ends": "段落単位で移動するときに、段落の両端に止まる" | "Stop at both ends of a paragraph when moving by paragraph";
    NoteGeneralFreeCursor "settings_file.general.free_cursor": "フリーカーソル(キャレットを行の終わりより右の桁に置ける)" | "Free cursor (the caret can be placed in a column to the right of the end of the line)";
    NoteCompleteEnter "settings_file.complete.key_enter": "単語補完の候補一覧で、Enter で候補を確定する" | "In the word completion candidate window, accept a candidate with Enter";
    NoteCompleteTab "settings_file.complete.key_tab": "単語補完の候補一覧で、Tab で候補を確定する" | "In the word completion candidate window, accept a candidate with Tab";
    NoteCompleteRight "settings_file.complete.key_right": "単語補完の候補一覧で、→ で候補を確定する" | "In the word completion candidate window, accept a candidate with →";
    NoteEditDndEdit "settings_file.edit.dnd_edit": "ドラッグ & ドロップ編集する(選択の中で押して動かすと、選んだ文字列を移す・コピーする)" | "Edit by drag and drop (press inside a selection and move it to move or copy the selected text)";
    NoteEditDndSource "settings_file.edit.dnd_source": "ドロップ元にする(ほかのアプリへ文字列をドラッグ & ドロップできる)" | "Act as a drop source (text can be dragged and dropped to other apps)";
    NoteBackupUseFolder "settings_file.backup.use_folder": "folder を使う(false にすると、folder に名前があっても使わず、元のファイルと同じフォルダーに作る。folder の名前は残る)" | "Use folder (if false, folder is not used even if it has a name, and backups are made in the same folder as the original file; the name in folder is kept)";
    NoteGeneralNoMoveOnActivate "settings_file.general.no_move_on_activate": "ウィンドウをクリックして前に出したとき、そのクリックではキャレットを動かさない" | "Do not move the caret with the click that brings a window to the front";
    NoteScrollLines "settings_file.scroll.lines": "↑↓ などでキャレットが画面の端を越えたとき、一度にずらす行数(1 は、見える所まで最小だけずらす)" | "Number of lines to scroll at once when the caret goes past the edge of the screen with ↑↓, etc. (1 scrolls the minimum needed to bring it into view)";
    NoteEditOverwriteKeepEol "settings_file.edit.overwrite_keep_eol": "上書きモードで、改行を置き換えない(false にすると、改行も置き換える)" | "In overwrite mode, do not replace line breaks (if false, line breaks are replaced too)";
    NoteEditBoxInputDeletes "settings_file.edit.box_input_deletes": "矩形選択に文字を入力したとき、矩形の中身を先に消す(false は、消さずに各行の左の桁に入れる)" | "When typing into a box selection, delete the contents of the box first (false inserts at the left column of each line without deleting)";
    NoteFileDialogStart "settings_file.file.dialog_start": "「開く」「名前を付けて保存」のダイアログの最初のフォルダー(current: 開いているファイルのフォルダー / recent: 最近使ったフォルダーの先頭 / fixed: dialog_folder)" | "Initial folder of the Open and Save As dialogs (current: folder of the open file / recent: first of the recently used folders / fixed: dialog_folder)";
    NoteFileDialogFolder "settings_file.file.dialog_folder": "dialog_start が fixed のときのフォルダー(空・存在しないときは current と同じ)" | "Folder when dialog_start is fixed (empty or nonexistent behaves like current)";
    NoteFileAutoloadDelay "settings_file.file.autoload_delay": "外部での変更を検出してから、書き込みの途中でないことを確認して通知するまでの待ち時間(秒)" | "Wait (seconds) after noticing an external change, before checking again that the write is finished and notifying";
    NoteFileSaveUnmodified "settings_file.file.save_unmodified": "変更がなくても上書き保存する(false にすると、変更も文字コードの変更もなければ保存しない)" | "Save even when there are no changes (if false, nothing is saved when neither the text nor the encoding changed)";
    NoteFileSaveAllTypesNew "settings_file.file.save_all_types_new": "無題の文書の「名前を付けて保存」で、種類「ユーザー指定」を *.* にする" | "In Save As for an untitled document, set the file type [User specified] to *.*";
    NoteFileSaveAllTypesExisting "settings_file.file.save_all_types_existing": "名前のある文書の「名前を付けて保存」で、種類「ユーザー指定」を *.* にする" | "In Save As for a named document, set the file type [User specified] to *.*";
    NoteFileDropMax "settings_file.file.drop_max": "一度に開くファイルの数の上限(ドロップ・「開く」の複数の選択・起動の引数)" | "Maximum number of files to open at once (drop, multiple selection in Open, startup arguments)";
    NoteFileAskCodeChange "settings_file.file.ask_code_change": "自動判定で開いた結果が履歴の前回の文字コードと違うとき、確認する" | "Confirm when the encoding detected on opening differs from the previous one in the history";
    NoteFileWarnMissing "settings_file.file.warn_missing": "存在しないパスを開こうとしたとき、新しい文書にする前に警告する" | "When opening a path that does not exist, notify before making it a new document";
    NoteSearchDefaultFromCursor "settings_file.search.default_from_cursor": "検索・置換・Grep のパネルを開くとき、検索語の初期値を選択かカーソルの単語から取る(false は、前回の検索語)" | "When opening the Search, Replace, or Grep panel, take the initial search text from the selection or the word at the cursor (false uses the previous search text)";
    NoteSearchShareConditions "settings_file.search.share_conditions": "検索の条件(検索語・大小・単語・正規表現など)を、すべてのウィンドウで共有する" | "Share search conditions (search text, case, word, regex, etc.) among all windows";
    NoteGrepConfirmOnClose "settings_file.grep.confirm_on_close": "Grep の結果のウィンドウ(名前のない文書)を閉じるとき、保存の確認を出す" | "Ask whether to save when closing a Grep results window (an unnamed document)";
    NoteGrepRealtime "settings_file.grep.realtime": "Grep の結果を、見つかるたびに少しずつ出す(false は、終わってからまとめて出す)" | "Show Grep results a little at a time as they are found (false shows them all at once after finishing)";
    NoteGrepTagjumpEnter "settings_file.grep.tagjump_enter": "Grep の結果のウィンドウで、Enter でタグジャンプする" | "Tag jump with Enter in a Grep results window";
    NoteGrepTagjumpDblclick "settings_file.grep.tagjump_dblclick": "Grep の結果のウィンドウで、ダブルクリックでタグジャンプする" | "Tag jump with a double-click in a Grep results window";
    NoteSearchTagfileSearch "settings_file.search.tagfile_search": "ダイレクトタグジャンプで、読んだタグファイルの次(1 つ上のフォルダー、またはタグファイルの中で指したフォルダーのもの)も読むか" | "In direct tag jump, whether to also read the next tag file (in the parent folder, or in the folder named in the tag file)";
    NoteSearchTagfileSearchKeyword "settings_file.search.tagfile_search_keyword": "キーワードを指定してタグジャンプで、読んだタグファイルの次も読むか" | "In tag jump by keyword, whether to also read the next tag file";
    NoteMenuAccessKeyParentheses "settings_file.menu.access_key_parentheses": "メニューの文言のアクセスキーを必ず「(&X)」の形で表示する(false は、文言の中の同じ文字の前に & を置く)" | "Always show menu access keys in the form \"(&X)\" (false puts & before the same character inside the text)";
    NoteGeneralCaretStyle "settings_file.general.caret_style": "キャレットの形(windows = 挿入は細い棒・上書きは箱 / dos = 挿入は低い箱・上書きは箱)" | "Caret shape (windows = thin bar for insert, box for overwrite / dos = low box for insert, box for overwrite)";
    NoteGeneralConfirmCloseMultiple "settings_file.general.confirm_close_multiple": "複数のウィンドウをまとめて閉じるとき、閉じる前に確認する" | "Confirm before closing multiple windows at once";
    NoteGeneralConfirmExit "settings_file.general.confirm_exit": "終了するとき、開いているウィンドウがあれば、閉じる前に確認する" | "When exiting, confirm before closing if there are open windows";
    NoteScrollSmooth "settings_file.scroll.smooth": "ホイール・スクロールバーのスクロールを、少し滑らかにする" | "Make scrolling with the wheel and scroll bars a little smoother";
    NoteScrollWheelPageKey "settings_file.scroll.wheel_page_key": "このキー・ボタンを押しながらホイールを回すと、ページ単位でスクロールする" | "Turning the wheel while holding this key or button scrolls by page";
    NoteScrollWheelHscrollKey "settings_file.scroll.wheel_hscroll_key": "このキー・ボタンを押しながらホイールを回すと、横にスクロールする" | "Turning the wheel while holding this key or button scrolls horizontally";
    NoteViewHscrollbar "settings_file.view.hscrollbar": "水平スクロールバーを出す" | "Show the horizontal scroll bar";
    NoteViewMenuIcon "settings_file.view.menu_icon": "メニューにアイコンを付けて表示する" | "Show icons in menus";
    NoteViewRulerHeight "settings_file.view.ruler_height": "ルーラーの高さ(論理ピクセル。0 は行の高さ)" | "Ruler height (logical pixels; 0 is the line height)";
    NoteViewRulerGap "settings_file.view.ruler_gap": "ルーラーとテキストの隙間(論理ピクセル)" | "Gap between the ruler and the text (logical pixels)";
    NoteViewLineNumberGap "settings_file.view.line_number_gap": "行番号とテキストの隙間(論理ピクセル)" | "Gap between line numbers and the text (logical pixels)";
    NoteViewTitleActive "settings_file.view.title_active": "アクティブなウィンドウのタイトルの書式(空は既定の書式。$A アプリ名 $f ファイル名 $F パス ${U?*$} 変更の印 など)" | "Title format of the active window (empty is the default format; $A app name, $f file name, $F path, ${U?*$} modified mark, etc.)";
    NoteViewTitleInactive "settings_file.view.title_inactive": "アクティブでないウィンドウのタイトルの書式(空は既定の書式)" | "Title format of inactive windows (empty is the default format)";
    NoteViewToolbarFlat "settings_file.view.toolbar_flat": "ツールバーのボタンを平らにする(false は、縁取りのある立体のボタン)" | "Make toolbar buttons flat (false gives raised buttons with borders)";
    NoteViewToolbarWrap "settings_file.view.toolbar_wrap": "ツールバーに収まらないボタンを、次の段に折り返して出す" | "Wrap toolbar buttons that do not fit onto the next row";
    NoteViewToolbarSearchBox "settings_file.view.toolbar_search_box": "ツールバーに検索ボックスを出す" | "Show a search box on the toolbar";
    NoteTabBarFontFace "settings_file.tab_bar.font_face": "タブの文字のフォントの名前(空は OS の画面の文字のフォント)" | "Font name for tab text (empty uses the OS UI font)";
    NoteTabBarFontSize "settings_file.tab_bar.font_size": "タブの文字のサイズ(ポイント。0 は OS の画面の文字のサイズ)" | "Font size for tab text (points; 0 uses the OS UI font size)";
    NoteTabBarTitle "settings_file.tab_bar.title": "タブの題の書式(空は既定の書式)" | "Tab title format (empty is the default format)";
    NoteStatusUnicodeSjis "settings_file.status.unicode_sjis": "SJIS の文書の文字コード値を、Unicode で表示する" | "Show the character code value of SJIS documents as Unicode";
    NoteStatusUnicodeJis "settings_file.status.unicode_jis": "JIS の文書の文字コード値を、Unicode で表示する" | "Show the character code value of JIS documents as Unicode";
    NoteStatusUnicodeEuc "settings_file.status.unicode_euc": "EUC の文書の文字コード値を、Unicode で表示する" | "Show the character code value of EUC documents as Unicode";
    NoteStatusUtf8Codepoint "settings_file.status.utf8_codepoint": "UTF-8 の文書の文字コード値を、コードポイントで表示する(false は、UTF-8 のバイト列)" | "Show the character code value of UTF-8 documents as a code point (false shows the UTF-8 bytes)";
    NoteStatusSurrogateCodepoint "settings_file.status.surrogate_codepoint": "サロゲートペアを、1 つのコードポイントで表示する(false は、2 つの値)" | "Show a surrogate pair as one code point (false shows two values)";
    NoteStatusSelectionBytes "settings_file.status.selection_bytes": "選択のサイズを、文字数ではなくバイト数で表示する(大きい選択では時間がかかる)" | "Show the selection size in bytes instead of characters (slow for large selections)";
    NoteStatusColumnByChar "settings_file.status.column_by_char": "現在の桁を、表示の桁ではなく文字数で表示する" | "Show the current column as a character count instead of a display column";
    NoteDisplayPathEllipsis "settings_file.display.path_ellipsis": "長いパスを省略して表示する" | "Abbreviate long paths when showing them";
    NoteDisplayPathEllipsisChars "settings_file.display.path_ellipsis_chars": "省略の基準にする幅(半角の桁数)" | "Width used as the limit for abbreviation (half-width columns)";
    NoteWindowPositionMode "settings_file.window.position_mode": "起動時の位置(default = OS 任せ / last = 最後の位置 / custom = x・y)" | "Position at startup (default = left to the OS / last = last position / custom = x and y)";
    NoteWindowX "settings_file.window.x": "直接指定の位置の x(画面の座標。物理ピクセル)" | "x of the position set directly (screen coordinates; physical pixels)";
    NoteWindowY "settings_file.window.y": "直接指定の位置の y(画面の座標。物理ピクセル)" | "y of the position set directly (screen coordinates; physical pixels)";
    NoteWindowSizeMode "settings_file.window.size_mode": "起動時のサイズ(default = 既定のサイズ / last = 最後のサイズ / custom = width・height)" | "Size at startup (default = default size / last = last size / custom = width and height)";
    NoteWindowState "settings_file.window.state": "起動時の状態(サイズが last のときは、最後の状態)" | "State at startup (when the size is last, the last state)";
    NoteWindowWidth "settings_file.window.width": "直接指定の幅(論理ピクセル)" | "Width set directly (logical pixels)";
    NoteWindowHeight "settings_file.window.height": "直接指定の高さ(論理ピクセル)" | "Height set directly (logical pixels)";
    NoteFileDropCloseOpen "settings_file.file.drop_close_open": "ファイルのドロップは、今の文書を閉じてから開く(最初の 1 つだけ)" | "Dropping a file closes the current document first, then opens it (first one only)";
    NoteFileDecodeMimeHeader "settings_file.file.decode_mime_header": "ファイルを開くとき、MIME で符号化されたヘッダーを文字に直す" | "When opening a file, decode MIME-encoded headers into text";
    NoteFileWarnLarge "settings_file.file.warn_large": "大きいファイルを開こうとしたとき、確認する" | "Confirm when opening a large file";
    NoteFileWarnLargeMb "settings_file.file.warn_large_mb": "警告するサイズ(MB。1 MB = 1,048,576 バイト)" | "Size that triggers the warning (MB; 1 MB = 1,048,576 bytes)";
    NoteFileVistaDialog "settings_file.file.vista_dialog": "ファイルのダイアログを新しい形式で出す(false は、古い形式)" | "Show file dialogs in the new style (false uses the old style)";
    NoteEditOverwriteFillSpace "settings_file.edit.overwrite_fill_space": "上書きで全角を半角に替えたとき、文字幅に合わせて空白を詰める" | "When overwriting a full-width character with a half-width one, pad with a space to keep the width";
    NoteViewFunctionKeys "settings_file.view.function_keys": "ファンクションキーの帯を表示する" | "Show the function key bar";
    NoteViewFunctionKeysPosition "settings_file.view.function_keys_position": "ファンクションキーの帯を置く場所(上 / 下)" | "Where to place the function key bar (top / bottom)";
    NoteViewFunctionKeysGroup "settings_file.view.function_keys_group": "ファンクションキーの帯の、1 グループのボタンの数(グループごとに余白を空ける)" | "Number of buttons in one group on the function key bar (a gap is left between groups)";
    NoteViewMinimap "settings_file.view.minimap": "ミニマップを表示する" | "Show the minimap";
    NoteViewMinimapWidth "settings_file.view.minimap_width": "ミニマップの幅(論理ピクセル)" | "Minimap width (logical pixels)";
    NoteEditUnicodeEol "settings_file.edit.unicode_eol": "Unicode の改行(NEL・LS・PS)を改行として扱う(開く・新しく作る文書から効く。開いている文書は変えない)" | "Treat Unicode line breaks (NEL, LS, PS) as line breaks (applies to documents opened or created afterward; open documents are not changed)";
    NoteGeneralTrayIcon "settings_file.general.tray_icon": "タスクトレイ(通知領域)にアイコンを出す" | "Show an icon in the task tray (notification area)";
    NoteGeneralTrayResident "settings_file.general.tray_resident": "すべてのウィンドウを閉じても、タスクトレイに常駐する(tray_icon が true のときだけ働く)" | "Stay resident in the task tray even after all windows are closed (works only when tray_icon is true)";
    NoteGeneralTrayHotkey "settings_file.general.tray_hotkey": "タスクトレイのメニューを呼び出す OS 全体のキー(Ctrl か Alt を含む。例: Ctrl+Alt+Z。空なら使わない。tray_icon が true のときだけ登録する)" | "System-wide key that calls the task tray menu (must include Ctrl or Alt; e.g. Ctrl+Alt+Z; empty means not used; registered only when tray_icon is true)";
    NoteEditSelectUrlOnClick "settings_file.edit.select_url_on_click": "クリックで URL を選択する" | "Select a URL by clicking it";
    NoteOutlineSort "settings_file.outline.sort": "アウトラインウィンドウの並び(appearance: 出現順、name: 同じ親の下を見出しの名前順)" | "Order in the outline window (appearance: order of appearance, name: by heading text under the same parent)";
    NoteOutlineIgnoreBlankBookmarks "settings_file.outline.ignore_blank_bookmarks": "ブックマークの一覧で、中身が空か空白だけの行を出さない" | "Hide lines that are empty or only whitespace in the bookmark list";
    NoteOutlineRememberGeometry "settings_file.outline.remember_geometry": "フローティング表示のアウトラインの位置とサイズを記憶する(false にすると、表示するたびに初期の位置とサイズに戻る)" | "Remember the position and size of the floating outline window (if false, it opens at the initial position and size each time)";
    NoteSearchRegexLibrary "settings_file.search.regex_library": "正規表現ライブラリ(bregonig.dll)のパス。空は、EXE のフォルダーの bregonig.dll(あれば使う)。相対パスは EXE のフォルダーから" | "Path of the regex library (bregonig.dll). Empty uses bregonig.dll in the EXE folder (used if present). A relative path is from the EXE folder";
    NoteMigemoDll "settings_file.migemo.dll": "MIGEMO の DLL(migemo.dll)のパス。空は、EXE のフォルダーの migemo.dll。相対パスは EXE のフォルダーから" | "Path of the Migemo DLL (migemo.dll). Empty uses migemo.dll in the EXE folder. A relative path is from the EXE folder";
    NoteMigemoDict "settings_file.migemo.dict": "MIGEMO の辞書のフォルダーのパス。空は、EXE のフォルダーの dict。相対パスは EXE のフォルダーから" | "Path of the Migemo dictionary folder. Empty uses dict in the EXE folder. A relative path is from the EXE folder";
    NoteFileTreeLoadFolderFiles "settings_file.file_tree.load_folder_files": "ファイルツリーで、各フォルダーの設定ファイル(_reppuu_filetree.toml)を読む" | "In the file tree, read the settings file (_reppuu_filetree.toml) of each folder";
    NoteFileTreeDefaultFile "settings_file.file_tree.default_file": "ファイルツリーの既定の設定ファイル。空は使わない。相対パスは設定のフォルダーから" | "Default settings file for the file tree. Empty means not used. A relative path is from the settings folder";
    NoteFileTreeItems "settings_file.file_tree.items": "ファイルツリーの項目(1 項目を、種類・深さ・除く属性・パス・ラベル・ファイルをタブで区切った 1 つの文字列で書く。20 個まで)" | "File tree items (write each item as one string with kind, depth, excluded attributes, path, label, and files separated by tabs; up to 20)";
    NoteTypesHeader1 "types_file.header1": "烈風エディタのタイプ別設定ファイル。変えたい項目の行を書き換えて保存してください。" | "Reppuu Editor file type settings file. Edit the lines of the items you want to change, then save.";
    NoteTypesHeader2 "types_file.header2": "烈風エディタでこのファイルを保存すると、すぐ反映されます。" | "When you save this file in Reppuu Editor, the changes take effect immediately.";
    NoteTypesHeader3 "types_file.header3": "[[type]] は上から順にファイル名と照らします(同じ id の [[type]] は、書いた項目だけを上書きします)。" | "[[type]] entries are matched against the file name from top to bottom (a [[type]] with the same id overrides only the items you write).";
    NoteTypesHeader4 "types_file.header4": "新しいタイプを追加するときは、id と name と extensions を書いた [[type]] を追加します。" | "To add a new type, add a [[type]] with id, name, and extensions.";
    NoteTypesHeader5 "types_file.header5": "enabled = false を書いたタイプは使いません。" | "A type with enabled = false is not used.";
    NoteTypesHeader6 "types_file.header6": "[[keywords]] は同じ name のセットの語を、書いたものにすべて置き換えます。" | "A [[keywords]] replaces all the words of the set with the same name with the ones you write.";
    NoteTypeExportHeader "type_export_file.header":
        "烈風エディタのタイプ別設定(1 つのタイプ)です。タイプ別設定一覧の「インポート」で読み込めます。"
        | "Reppuu Editor settings for one file type. Load it with Import in the file type list.";
    NoteKeywordsName "types_file.keywords.name": "セットの名前" | "Name of the set";
    NoteKeywordsIgnoreCase "types_file.keywords.ignore_case": "半角英字の大小を区別しない" | "Ignore case of half-width letters";
    NoteKeywordsWords "types_file.keywords.words": "語(1 語は 63 文字まで。空白を含む語は使えません)" | "Words (up to 63 characters each; words containing spaces cannot be used)";
    NoteTypesId "types_file.id": "識別名(英小文字・数字・_)" | "Identifier (lowercase letters, digits, _)";
    NoteTypesName "types_file.name": "タイプ別設定一覧に出す名前" | "Name shown in the file type list";
    NoteTypesNameEn "types_file.name_en": "英語の画面で出す名前" | "Name shown when the UI is in English";
    NoteTypesExtensions "types_file.extensions": "拡張子(ドットを付けず、カンマで区切る。* ? を含む書き方はファイル名全体と照らす。output は Grep の結果のウィンドウ)" | "Extensions (without a dot, separated by commas; a pattern containing * or ? is matched against the whole file name; output is the Grep results window)";
    NoteTypesLineComment "types_file.line_comment": "行コメントの始まりの記号(3 つまで。空なら使わない)" | "Symbols that start a line comment (up to 3; empty means not used)";
    NoteTypesLineCommentColumn "types_file.line_comment_column": "行コメントが始まる桁(1〜1000。0 は桁を問わない)" | "Column where a line comment starts (1 to 1000; 0 means any column)";
    NoteTypesBlockComment "types_file.block_comment": "ブロックコメントの始まりと終わり(2 つまで。[] なら使わない)" | "Start and end of a block comment (up to 2; [] means not used)";
    NoteTypesBlockComment2 "types_file.block_comment2": "2 つ目のブロックコメント" | "Second block comment";
    NoteTypesStringEscape "types_file.string_escape": "文字列のエスケープ(\"c\" / \"plsql\" / \"html\" / \"csharp\" / \"python\")" | "String escape (\"c\" / \"plsql\" / \"html\" / \"csharp\" / \"python\")";
    NoteTypesStringSingleLine "types_file.string_single_line": "文字列を行内だけにする" | "Limit strings to a single line";
    NoteTypesStringToEol "types_file.string_to_eol": "終わりの引用符がないとき、行末まで文字列の色にする" | "When the closing quote is missing, color the string to the end of the line";
    NoteTypesColorComment "types_file.color_comment": "コメントを色分けする" | "Color comments";
    NoteTypesColorSingleQuote "types_file.color_single_quote": "シングルクォーテーション文字列を色分けする" | "Color single-quoted strings";
    NoteTypesColorDoubleQuote "types_file.color_double_quote": "ダブルクォーテーション文字列を色分けする" | "Color double-quoted strings";
    NoteTypesColorNumber "types_file.color_number": "半角数値を色分けする" | "Color half-width numbers";
    NoteTypesColorUrl "types_file.color_url": "URL を色分けする" | "Color URLs";
    NoteTypesColorKeywords "types_file.color_keywords": "強調キーワードを色分けする" | "Color keyword highlighting";
    NoteTypesColorRegex "types_file.color_regex": "正規表現キーワードを色分けする" | "Color regex keywords";
    NoteTypesColorIf0 "types_file.color_if0": "#if 0 の範囲を色分けする" | "Color the range of #if 0";
    NoteTypesColorHeredoc "types_file.color_heredoc": "ヒアドキュメントを色分けする" | "Color here-documents";
    NoteTypesKeywords "types_file.keywords": "使うキーワードのセットの名前(10 まで。1 つ目が強調キーワード1の色)" | "Names of the keyword sets to use (up to 10; the first uses the color of keyword highlight 1)";
    NoteTypesRegexKeywords "types_file.regex_keywords": "正規表現キーワード(色の項目の名前 /パターン/k。大小を区別しないときは /パターン/ki。100 まで)" | "Regex keywords (color item name /pattern/k; /pattern/ki to ignore case; up to 100)";
    NoteTypesFileTreeLoadFolderFiles "types_file.file_tree_load_folder_files": "ファイルツリーで、各フォルダーの設定ファイル(_reppuu_filetree.toml)を読む" | "In the file tree, read the settings file (_reppuu_filetree.toml) of each folder";
    NoteTypesFileTreeDefaultFile "types_file.file_tree_default_file": "ファイルツリーの既定の設定ファイル(空は使わない。相対パスは設定のフォルダーから)" | "Default settings file for the file tree (empty means not used; a relative path is from the settings folder)";
    NoteTypesFileTreeItems "types_file.file_tree_items": "ファイルツリーの項目(1 項目を、種類・深さ・除く属性・パス・ラベル・ファイルをタブで区切った 1 つの文字列で書く。20 個まで)" | "File tree items (write each item as one string with kind, depth, excluded attributes, path, label, and files separated by tabs; up to 20)";
    NoteTypesOutline "types_file.outline": "アウトライン解析の方式({0})" | "Outline analysis method ({0})";
    NoteTypesOutlineRuleFile "types_file.outline_rule_file": "アウトライン解析のルールファイル(outline が rule のとき)" | "Rule file for outline analysis (when outline is rule)";
    NoteTypeCursorLineUnderline "types_file.cursor_line_underline": "カーソルのある行に下線を引く" | "Underline the line with the cursor";
    NoteTypeCursorLineBackground "types_file.cursor_line_background": "カーソルのある行の背景を塗る" | "Paint the background of the line with the cursor";
    NoteTypeBracketHighlight "types_file.bracket_highlight": "カーソルのそばの括弧と、対になる括弧を強調する" | "Highlight the bracket near the cursor and its matching bracket";
    NoteTypePreferCesu8 "types_file.prefer_cesu8": "ファイルの文字コードを自動判別するとき、UTF-8 としても CESU-8 としても正しいファイルを CESU-8 とする" | "When detecting the encoding of a file automatically, treat a file that is valid as both UTF-8 and CESU-8 as CESU-8";
    NoteTypeTsvMode "types_file.tsv_mode": "テキストのまま列の始まりの桁をそろえる(normal=そろえない・tsv=タブ・csv=カンマ)" | "Align the start column of each field while keeping the text as is (normal=don't align, tsv=tab, csv=comma)";
    NoteTypeCsvDelimiter "types_file.csv_delimiter": "CSV の区切り文字(auto=自動判定)" | "CSV delimiter (auto=detect automatically)";
    NoteTypeCsvQuote "types_file.csv_quote": "CSV の囲み文字(auto=自動判定)" | "CSV quote character (auto=detect automatically)";
    NoteTypeCsvColumnColors "types_file.csv_column_colors": "列ごとに文字の色を替える" | "Change the text color for each column";
    NoteTypeCsvHeader "types_file.csv_header": "表形式で、先頭のレコードを見出し行として固定する" | "In table view, pin the first record as the header row";
    NoteTypeSmartIndent "types_file.smart_indent": "スマートインデント(none=なし・cpp=C/C++)" | "Smart indent (none=off, cpp=C/C++)";
    NoteTypeIndentChars "types_file.indent_chars": "自動インデントで字下げの文字としてコピーする、半角空白・タブ・全角空白以外の文字" | "Characters other than half-width space, tab, and full-width space that auto indent copies as indent";
    NoteTypeTrimOnNewline "types_file.trim_on_newline": "改行するとき、キャレットの直前の空白を消す" | "Delete the spaces just before the caret when inserting a line break";
    NoteTypeWordFile "types_file.word_file": "単語補完の単語ファイル(1 行に 1 語。絶対パス、または設定のフォルダーからの相対パス)" | "Word file for word completion (one word per line; an absolute path, or a path relative to the settings folder)";
    NoteTypeCompleteIgnoreCase "types_file.complete_ignore_case": "単語補完で英大文字小文字を同一視する" | "Treat uppercase and lowercase letters as the same in word completion";
    NoteTypeCompleteFromFile "types_file.complete_from_file": "単語補完の候補を、編集中のファイルから探す" | "Look for word completion candidates in the file being edited";
    NoteTypeCompleteKeywords "types_file.complete_keywords": "単語補完の候補に、このタイプの強調キーワードを含める" | "Include the keyword highlighting words of this file type in word completion candidates";
    NoteTypeLineNumberDigits "types_file.line_number_digits": "行番号の欄の最小の桁数(行数の表示にこれより多い桁が必要なときは、必要な桁数にする)" | "Minimum number of digits in the line number column (if the line count needs more digits, the needed number is used)";
    NoteTypeLineNumberSeparator "types_file.line_number_separator": "行番号と本文の区切り(none=なし・line=縦線・char=区切りの文字)" | "Separator between line numbers and text (none=off, line=vertical line, char=separator character)";
    NoteTypeLineNumberSeparatorChar "types_file.line_number_separator_char": "区切りが char のときの、区切りの半角 1 文字(記号・英数字)" | "The one half-width separator character when the separator is char (symbol or alphanumeric)";
    NoteTypeSmartIndentIgnoreStrings "types_file.smart_indent_ignore_strings": "スマートインデントで、文字列の中の括弧を数えない" | "In smart indent, do not count brackets inside strings";
    NoteTypeSmartIndentIgnoreComments "types_file.smart_indent_ignore_comments": "スマートインデントで、コメントの中の括弧を数えない" | "In smart indent, do not count brackets inside comments";
    NoteTypeSmartIndentSplitUndo "types_file.smart_indent_split_undo": "括弧を入力したときの字下げの調整を、入力した文字とは別の「元に戻す」の単位にする" | "Make the indent correction made when typing a bracket a separate Undo step from the typed character";
    NoteTypeDetectIndentStyle "types_file.detect_indent_style": "ファイルを読み込んだとき、字下げの形式(タブか空白か)を調べて、その文書だけに適用する" | "When loading a file, detect its indent style (tabs or spaces) and apply it to that document only";
    NoteTypeImeSwitch "types_file.ime_switch": "起動時の IME の ON/OFF(as_is = そのまま / on = 常に ON / off = 常に OFF)" | "IME ON/OFF at startup (as_is = unchanged / on = always ON / off = always OFF)";
    NoteTypeImeState "types_file.ime_state": "起動時の IME の入力モード(default / full / full_hira / full_kata / no_conv)" | "IME input mode at startup (default / full / full_hira / full_kata / no_conv)";
    NoteTypeDocIcon "types_file.doc_icon": "ウィンドウのアイコンを、文書の拡張子に OS が当てているアイコンにする" | "Use the icon the OS assigns to the document's extension as the window icon";
    NoteTypeWordWrap "types_file.word_wrap": "折り返すとき、英単語・数字・パスの途中で切らない" | "When wrapping, do not break in the middle of an English word, number, or path";
    NoteTypeKinsokuHead "types_file.kinsoku_head": "行頭禁則: 次の欄の文字を、折り返した行の先頭に置かない" | "Line-start prohibition: do not put the characters in the next field at the start of a wrapped line";
    NoteTypeKinsokuHeadChars "types_file.kinsoku_head_chars": "行頭禁則の文字(区切らずに並べて書く)" | "Characters for line-start prohibition (write them in a row without separators)";
    NoteTypeKinsokuTail "types_file.kinsoku_tail": "行末禁則: 次の欄の文字を、折り返す行の最後に置かない" | "Line-end prohibition: do not put the characters in the next field at the end of a wrapped line";
    NoteTypeKinsokuTailChars "types_file.kinsoku_tail_chars": "行末禁則の文字(区切らずに並べて書く)" | "Characters for line-end prohibition (write them in a row without separators)";
    NoteTypeHangPunctuation "types_file.hang_punctuation": "句読点(、。，．､｡,.)が折り返し桁を超えるとき、行末にぶら下げる" | "Hang punctuation (、。，．､｡,.) at the end of the line when it goes past the wrap column";
    NoteTypeHangEol "types_file.hang_eol": "折り返し桁ちょうどで終わる行の後ろに、改行だけの表示行を作らない" | "Do not make a display line containing only a line break after a line that ends exactly at the wrap column";
    NoteTypeHideHangingMargin "types_file.hide_hanging_margin": "句読点ぶら下げのための右の余白を取らない" | "Do not reserve the right margin for hanging punctuation";
    NoteTypeWrapIndent "types_file.wrap_indent": "折り返した行の字下げ(none=しない・tab=1行目の最後のタブの後ろ・line_start=行頭の字下げ)" | "Indent of wrapped lines (none=off, tab=after the last tab of the first line, line_start=the indent of the line start)";
    NoteTypeLineNumberUnit "types_file.line_number_unit": "行番号の単位(logical=改行ごと・row=折り返した行ごと)" | "Unit of line numbers (logical=per line break, row=per wrapped line)";
    NoteTypeShowWrapMark "types_file.show_wrap_mark": "折り返した行の終わりに、折り返し記号を出す" | "Show a wrap mark at the end of a wrapped line";
    NoteTypeUseTypeFont "types_file.use_type_font": "このタイプの文書の本文に、共通設定のフォントの代わりにタイプ別のフォントを使う" | "Use the file type's own font instead of the Common settings font for the text of documents of this type";
    NoteTypeTypeFontFace "types_file.type_font_face": "タイプ別のフォントの名前(空なら共通設定のフォント)" | "Font name for this file type (empty uses the Common settings font)";
    NoteTypeTypeFontSize "types_file.type_font_size": "タイプ別のフォントのサイズ(ポイント。0 なら共通設定のサイズ)" | "Font size for this file type (points; 0 uses the Common settings size)";
    NoteTypeCharSpacing "types_file.char_spacing": "文字と文字の間隔(論理ピクセル。表示スケールで拡大する)" | "Spacing between characters (logical pixels; scaled by the display scale)";
    NoteTypeLineSpacing "types_file.line_spacing": "行と行の間隔(論理ピクセル。表示スケールで拡大する)" | "Spacing between lines (logical pixels; scaled by the display scale)";
    NoteTypeTabMark "types_file.tab_mark": "TAB 記号の表示(text=文字指定・short_arrow=短い矢印・long_arrow=長い矢印)" | "Display of the TAB mark (text=specified text, short_arrow=short arrow, long_arrow=long arrow)";
    NoteTypeTabMarkText "types_file.tab_mark_text": "TAB 表示の文字(半角 8 文字まで。空なら何も描かない)" | "Text for the TAB mark (up to 8 half-width characters; empty draws nothing)";
    NoteTypeVerticalLines "types_file.vertical_lines": "指定桁縦線の桁(例: 5(6,21), 80 は 6・11・16・21・80 桁目の右。16 本まで)" | "Columns for the vertical lines (e.g. 5(6,21), 80 means to the right of columns 6, 11, 16, 21, and 80; up to 16 lines)";
    NoteTypeShowCursorColumn "types_file.show_cursor_column": "カーソルのある桁に縦線を引く" | "Draw a vertical line at the column with the cursor";
    NoteTypeShowEvenLines "types_file.show_even_lines": "偶数行の背景を塗る" | "Paint the background of even lines";
    NoteTypeShowControlCodes "types_file.show_control_codes": "制御文字を枠で表示する" | "Show control characters in a frame";
    NoteTypeShowVerticalLines "types_file.show_vertical_lines": "指定桁縦線を引く" | "Draw the vertical lines at the set columns";
    NoteTypeShowNoteLines "types_file.show_note_lines": "各行の下にノート線を引く" | "Draw a note line under each line";
    NoteTypeHeredoc "types_file.heredoc": "ヒアドキュメントの書き方(none=なし・php=<<<・shell=<<。色の項目のヒアドキュメントが入のときに使う)" | "Here-document syntax (none=off, php=<<<, shell=<<; used when the here-document color item is on)";
    NoteTypeShowMinimapView "types_file.show_minimap_view": "ミニマップに、今見ている範囲を塗る" | "Paint the range currently in view on the minimap";
    NoteTypeBackgroundImage "types_file.background_image": "背景画像のファイル(空なら出さない。絶対パス、または設定のフォルダーからの相対パス)" | "Background image file (empty shows none; an absolute path, or a path relative to the settings folder)";
    NoteTypeBackgroundPosition "types_file.background_position": "背景画像を置く位置(top_left・top・top_right・left・center・right・bottom_left・bottom・bottom_right)" | "Where to place the background image (top_left, top, top_right, left, center, right, bottom_left, bottom, bottom_right)";
    NoteTypeBackgroundOffsetX "types_file.background_offset_x": "背景画像を右へずらす量(論理ピクセル。負なら左へ)" | "Amount to shift the background image to the right (logical pixels; negative shifts left)";
    NoteTypeBackgroundOffsetY "types_file.background_offset_y": "背景画像を下へずらす量(論理ピクセル。負なら上へ)" | "Amount to shift the background image down (logical pixels; negative shifts up)";
    NoteTypeBackgroundRepeatX "types_file.background_repeat_x": "背景画像を横に繰り返す" | "Repeat the background image horizontally";
    NoteTypeBackgroundRepeatY "types_file.background_repeat_y": "背景画像を縦に繰り返す" | "Repeat the background image vertically";
    NoteTypeBackgroundScrollX "types_file.background_scroll_x": "横スクロールに合わせて背景画像も動かす(false は、固定)" | "Move the background image with horizontal scrolling (false keeps it fixed)";
    NoteTypeBackgroundScrollY "types_file.background_scroll_y": "縦スクロールに合わせて背景画像も動かす(false は、固定)" | "Move the background image with vertical scrolling (false keeps it fixed)";
    NoteTypeBackgroundOpacity "types_file.background_opacity": "背景画像の不透明度(%。100 は画像そのまま、0 は見えない)" | "Opacity of the background image (%; 100 shows the image as is, 0 is invisible)";
    NoteFileTreeHeader1 "filetree_file.header1": "烈風エディタのファイルツリーの設定ファイル。" | "Reppuu Editor file tree settings file.";
    NoteFileTreeHeader2 "filetree_file.header2": "items の 1 項目は、種類(grep・file・folder)・深さ・除く属性(h・r・s)・パス・ラベル・ファイルを、タブで区切った 1 つの文字列です。" | "Each item of items is one string with kind (grep, file, folder), depth, excluded attributes (h, r, s), path, label, and files separated by tabs.";
    NoteAssistExtHelp "settings_file.assist.ext_help": "外部ヘルプのファイル(.hlp・.chm・.chi・.col。空なら使わない。相対パスは設定のフォルダーから。「..」は使えない)" | "External help file (.hlp, .chm, .chi, .col; empty means not used; a relative path is from the settings folder; \"..\" cannot be used)";
    NoteAssistExtHtmlHelp "settings_file.assist.ext_html_help": "外部 HTML ヘルプのファイル(.chm・.col。空なら使わない。相対パスは設定のフォルダーから。「..」は使えない)" | "External HTML help file (.chm, .col; empty means not used; a relative path is from the settings folder; \"..\" cannot be used)";
    NoteAssistHtmlHelpSingle "settings_file.assist.html_help_single": "HTML ヘルプのビューアを 1 つにする(false にすると、ウィンドウごとに別のビューアで開く)" | "Use one HTML help viewer (if false, each window opens its own viewer)";
    NoteTypeExtHelp "types_file.ext_help": "このタイプの外部ヘルプのファイル(空なら共通設定のファイルを使う。相対パスは設定のフォルダーから。「..」は使えない)" | "External help file for this file type (empty uses the file in Common settings; a relative path is from the settings folder; \"..\" cannot be used)";
    NoteTypeExtHtmlHelp "types_file.ext_html_help": "このタイプの外部 HTML ヘルプのファイル(空なら共通設定のファイルを使う。相対パスは設定のフォルダーから。「..」は使えない)" | "External HTML help file for this file type (empty uses the file in Common settings; a relative path is from the settings folder; \"..\" cannot be used)";
    NoteTypeHtmlHelpSingle "types_file.html_help_single": "このタイプで使う HTML ヘルプのビューアを 1 つにする(false にすると、ウィンドウごとに別のビューアで開く)" | "Use one HTML help viewer for this file type (if false, each window opens its own viewer)";
    NoteAssistKeywordHelpFontFace "settings_file.assist.keyword_help_font_face": "キーワードヘルプの説明の枠のフォントの名前(空はパネルのフォント)" | "Font name for the keyword help description box (empty uses the panel font)";
    NoteAssistKeywordHelpFontSize "settings_file.assist.keyword_help_font_size": "キーワードヘルプの説明の枠のフォントのサイズ(ポイント。0 はパネルのフォントのサイズ)" | "Font size for the keyword help description box (points; 0 uses the panel font size)";
    NoteAssistKeywordHelpAuto "settings_file.assist.keyword_help_auto": "キーワードヘルプを自動で表示する(true はキャレットの位置の単語、false は選択した文字で引く)" | "Show keyword help automatically (true looks up the word at the caret, false looks up the selected text)";
    NoteTypeKeywordHelp "types_file.keyword_help": "キーワードヘルプを使う" | "Use keyword help";
    NoteTypeKeywordHelpAll "types_file.keyword_help_all": "当たったあとの辞書も引く(false は、最初に当たった辞書だけ)" | "Also search the remaining dictionaries after a match (false uses only the first dictionary that matches)";
    NoteTypeKeywordHelpShowWord "types_file.keyword_help_show_word": "訳語の上に、当たった語も出す" | "Show the matched word above the description";
    NoteTypeKeywordHelpPrefix "types_file.keyword_help_prefix": "選択した文字で引くとき、その文字で始まる語を前方一致で引く" | "When looking up the selected text, match words that start with it";
    NoteTypeKeywordHelpMenu "types_file.keyword_help_menu": "説明を出している間の右クリックのメニュー(none: 出さない / top: 先頭に出す / bottom: 末尾に出す)" | "Right-click menu items while the description is shown (none: not shown / top: at the top / bottom: at the bottom)";
    NoteTypesKeywordHelpDicts "types_file.keyword_help_dicts": "キーワードヘルプの辞書のファイル(上ほど先に引く。20 個まで。相対パスは設定のフォルダーから)" | "Keyword help dictionary files (searched from the top; up to 20; a relative path is from the settings folder)";
    NoteHistoryHeader "history_file.header":"烈風エディタの履歴。烈風エディタが自動で書きます(新しい順)。" | "Reppuu Editor history. Reppuu Editor writes it automatically (newest first).";

    // ---- 設定ファイルに読み込みエラーがあったときの通知 ----
    SettingsProblemHead "settings.problem_head":
        "設定ファイルの一部を読めませんでした。その項目は既定値で動きます。"
        | "Part of the settings file could not be read. Those items use their default values.";
    TypesProblemHead "types.problem_head":
        "タイプ別設定ファイル(types.toml)の一部を読めませんでした。その項目は使いません。"
        | "Part of the file type settings file (types.toml) could not be read. Those items are not used.";
    SettingsUnreadable "settings.unreadable": "{0} 行目: 読めない行です" | "Line {0}: unreadable line";
    SettingsInvalidValue "settings.invalid_value":
        "{0} 行目: {1} の値が正しくありません" | "Line {0}: invalid value for {1}";
    SettingsUnknownKey "settings.unknown_key":
        "{0} 行目: {1} は知らない項目です" | "Line {0}: unknown item {1}";
    SettingsDuplicateKey "settings.duplicate_key":
        "{0} 行目: {1} が重複しています(最初のものを使います)"
        | "Line {0}: {1} is duplicated (the first one is used)";
    SettingsReadFailed "settings.read_failed":
        "ファイルを読めません: {0}" | "Cannot read the file: {0}";
    SettingsMore "settings.more": "ほか {0} 件" | "and {0} more";

    // ---- 言語ファイル ----
    SettingLanguageExport "dialog.settings.language_export":
        "言語ファイルのひな形を書き出す(&O)..." | "E&xport language file template...";
    LanguageExportTitle "dialog.settings.language_export_title":
        "言語ファイルのひな形を書き出す" | "Export language file template";
    FilterLanguageFile "dialog.filter.language_file": "言語ファイル" | "Language files";
    LanguageFileHeader1 "language_file.header1":
        "烈風エディタの言語ファイル。変えたい文言の行の先頭の「# 」を外し、= の右を書き換えて保存してください。次の起動から反映されます。"
        | "Reppuu Editor language file. Remove \"# \" from the start of the lines you want to change, edit the text to the right of =, and save. Applied from the next start.";
    LanguageFileHeader2 "language_file.header2":
        "ja.toml は日本語、en.toml は英語の文言の上書きです。ほかの名前(英数字と - _)で保存すると言語の追加になり、共通設定の「表示言語」で選べます。"
        | "ja.toml overrides the Japanese text and en.toml the English text. Any other name (letters, digits, - and _) adds a language, which you can select under \"Display language\" in the common settings.";
    LanguageFileHeader3 "language_file.header3":
        "{0} {1} などは、表示するときに数や名前に置き換わります。& の次の文字はアクセスキーです。改行は、バックスラッシュと n の 2 文字で書きます。"
        | "{0}, {1} and so on are replaced with numbers or names when displayed. The character after & is the access key. Write a line break as a backslash followed by n.";
    LanguageFileHeader4 "language_file.header4":
        "言語を追加するときは、name に画面に出す名前、base に、書いていない文言を出す言語(ja か en)を書いてください。"
        | "When adding a language, set name to the name shown on screen and base to the language (ja or en) used for text not written here.";
    LanguageFileProblemHead "language_file.problem_head":
        "言語ファイルの一部を読めませんでした。その文言は組み込みのもので表示します。"
        | "Part of the language file could not be read. The built-in text is shown instead.";
    // `{0}` は行の番号、`{1}` は文言の名前
    LanguageFileInvalidText "language_file.invalid_text":
        "{0} 行目: {1} は使えない文言です(空、長すぎる、もとにない差し込みの番号や改行がある、など)"
        | "Line {0}: the text for {1} cannot be used (empty, too long, or contains a placeholder number or line break not in the original)";
    LanguageFileTooLarge "language_file.too_large":
        "ファイルが大きすぎます(2 MB まで)" | "The file is too large (up to 2 MB)";
    // `{0}` は設定の値、`{1}` はファイルのパス
    LanguageFileMissing "language_file.missing":
        "表示言語「{0}」の言語ファイルがありません。OS の言語に従って表示します。\n{1}"
        | "The language file for the display language \"{0}\" was not found. The language of the OS is used.\n{1}";
    LanguageFileMissingOption "language_file.missing_option":
        "{0}(ファイルがありません)" | "{0} (file not found)";
    LanguageFileExists "language_file.exists":
        "{0} はすでにあります。上書きはしないので、別の名前にしてください。"
        | "{0} already exists and will not be overwritten. Choose another name.";
    LanguageFileExported "language_file.exported":
        "言語ファイルのひな形を書き出しました。変えたい文言の行の先頭の「# 」を外して書き換えると、次の起動から反映されます。\n{0}"
        | "The language file template was exported. Remove \"# \" from the lines you want to change and edit them. They are applied from the next start.\n{0}";
    // `{0}` は現在の言語に適用されるファイル名
    LanguageFileExportedOther "language_file.exported_other":
        "このファイルを使うには、名前を {0} に変えるか、共通設定の「表示言語」で選んでください。"
        | "To use this file, rename it to {0} or select it under \"Display language\" in the common settings.";
    SettingsToggleWriteFailed "settings.toggle_write_failed":
        "表示の切り替えを設定ファイルに保存できませんでした。今回だけ切り替わります。\n{0}\n{1}"
        | "Could not save the display setting to the settings file. It applies for this session only.\n{0}\n{1}";
    SettingsWriteFailed "settings.write_failed":
        "設定を設定ファイルに保存できませんでした。今回だけ反映されます。\n{0}\n{1}"
        | "Could not save the settings to the settings file. They apply for this session only.\n{0}\n{1}";
    SettingsCreateFailed "settings.create_failed":
        "設定ファイルを作成できませんでした。\n{0}\n{1}" | "Could not create the settings file.\n{0}\n{1}";
    SettingsLanguageNote "settings.language_note":
        "表示言語の変更は、次回の起動から反映されます。"
        | "The language change will take effect the next time you start the application.";
    SettingsInvalidNumber "settings.invalid_number":
        "「{0}」は {1} から {2} までの数字で入力してください。"
        | "Enter a number from {1} to {2} for \"{0}\".";

    SettingsInvalidDateParts "settings.invalid_date_parts":
        "日時の項目を 1 つ以上選んでください。" | "Select at least one date/time item.";
    SettingsInvalidDialogFolder "settings.invalid_dialog_folder":
        "指定フォルダーが見つかりません。存在するフォルダーを指定してください。\n{0}"
        | "The specified folder was not found. Specify a folder that exists.\n{0}";
    OpenMissing "app.open_missing":
        "ファイルが見つかりません。新しいファイルとして開きます。\n{0}"
        | "The file was not found. It will be opened as a new file.\n{0}";

    // ---- 共通設定のダイアログ ----
    SettingsTitle "dialog.settings.title": "共通設定" | "Common settings";
    SettingsOpenFile "dialog.settings.open_file": "設定ファイルを開く(&Q)" | "Open settin&gs file";
    SettingsHelp "dialog.settings.help": "ヘルプ" | "Help";
    SettingsFolder "dialog.settings.folder": "設定フォルダー(&/) >>" | "Settings fol&der >>";
    SettingsFolderMenuOpen "dialog.settings.folder_menu.open": "開く(&O)" | "&Open";
    SettingsFolderMenuReset "dialog.settings.folder_menu.reset":
        "インポート・エクスポートの最初のフォルダーを戻す(&R)" | "&Reset the import/export folder";
    SettingsFolderMenuResetDone "dialog.settings.folder_menu.reset_done":
        "インポート・エクスポートのファイルを選ぶとき、最初に設定フォルダーを出すように戻しました。"
        | "Import and export dialogs will start in the settings folder again.";
    // `{0}` はファイル名
    // `{0}` はパス、`{1}` は理由
    ImportExportReadFailed "import_export.read_failed":
        "ファイルを読めませんでした。\n{0}\n{1}" | "Could not read the file.\n{0}\n{1}";
    ImportExportWriteFailed "import_export.write_failed":
        "ファイルに書けませんでした。\n{0}\n{1}" | "Could not write to the file.\n{0}\n{1}";
    // `{0}` はファイル名、`{1}` は期待する見出しの名前
    ImportExportNoSection "import_export.no_section":
        "{0} には、ここで読み込める設定({1})がありません。"
        | "{0} contains no settings that can be imported here ({1}).";
    // `{0}` は個数
    ImportExportSkipped "import_export.skipped":
        "使えない項目が {0} 個あったので、読み飛ばしました。" | "{0} unusable item(s) were skipped.";
    // `{0}` はファイル名
    ImportExportOwnFile "import_export.own_file":
        "{0} は烈風が使っている設定のファイルなので、上書きできません。別の名前にしてください。"
        | "{0} is a settings file in use by Reppuu and cannot be overwritten. Choose another name.";
    SettingsFolderFailed "dialog.settings.folder_failed":
        "設定フォルダーを開けませんでした。\n{0}" | "Could not open the settings folder.\n{0}";
    SettingsSearchHint "dialog.settings.search_hint": "設定を検索" | "Search settings";
    HistoryClearFiles "dialog.settings.history_clear_files":
        "ファイル履歴をクリア(&C)..." | "&Clear file history...";
    HistoryClearFolders "dialog.settings.history_clear_folders":
        "フォルダー履歴をクリア(&L)..." | "Clea&r folder history...";
    HistoryClearFilesConfirm "dialog.settings.history_clear_files_confirm":
        "最近使ったファイルの履歴を削除します。\n共通設定をキャンセルしても元に戻りません。よろしいですか？"
        | "The list of recently used files will be deleted.\nThis is not undone even if you cancel the settings dialog. Are you sure?";
    HistoryClearFoldersConfirm "dialog.settings.history_clear_folders_confirm":
        "最近使ったフォルダーの履歴を削除します。\n共通設定をキャンセルしても元に戻りません。よろしいですか？"
        | "The list of recently used folders will be deleted.\nThis is not undone even if you cancel the settings dialog. Are you sure?";
    HistoryClearFailed "dialog.settings.history_clear_failed":
        "履歴ファイルに書けませんでした。今回の履歴だけを消しました。\n{0}\n{1}"
        | "Could not write the history file. The history was cleared for this session only.\n{0}\n{1}";
    SettingsFontLabel "dialog.settings.font_label": "フォント" | "Font";
    SettingsFontButton "dialog.settings.font_button": "フォント(&F)..." | "&Font...";
    GroupFont "dialog.group.font": "フォント" | "Font";
    GroupEdit "dialog.group.edit": "編集" | "Editing";
    GroupWrap "dialog.group.wrap": "折り返し" | "Line wrap";
    GroupScroll "dialog.group.scroll": "スクロール" | "Scrolling";
    GroupBasic "dialog.group.basic": "基本" | "Basic";
    GroupFunctionKeys "dialog.group.function_keys":
        "ファンクションキーとミニマップ" | "Function keys and minimap";
    GroupTabAutomatic "dialog.group.tab_automatic": "動作" | "Behavior";
    GroupBackupCreate "dialog.group.backup_create": "バックアップの作成" | "Backup creation";
    PageGeneral "dialog.settings.page.general": "全般" | "General";
    PageWindow "dialog.settings.page.window": "ウィンドウ" | "Window";
    PageTabBar "dialog.settings.page.tab_bar": "タブバー" | "Tab bar";
    PageFile "dialog.settings.page.file": "ファイル" | "Files";
    PageBackup "dialog.settings.page.backup": "バックアップ" | "Backup";
    PageEdit "dialog.settings.page.edit": "編集" | "Editing";
    PageFormat "dialog.settings.page.format": "書式" | "Format";
    PageAssist "dialog.settings.page.assist": "支援" | "Assistance";
    PageMainMenu "dialog.settings.page.main_menu": "メインメニュー" | "Main menu";
    PageToolbar "dialog.settings.page.toolbar": "ツールバー" | "Toolbar";
    GroupMainMenu "dialog.group.main_menu": "メインメニュー" | "Main menu";
    GroupToolbar "dialog.group.toolbar": "ツールバー" | "Toolbar";
    GroupClosing "dialog.group.closing": "閉じるとき" | "Closing";
    GroupFileDialogs "dialog.group.file_dialogs": "ファイルダイアログ" | "File dialogs";
    PageSearch "dialog.settings.page.search": "検索" | "Search";
    PageStatusBar "dialog.settings.page.status_bar": "ステータスバー" | "Status bar";
    GroupStatusCode "dialog.group.status_code": "文字コードの表示" | "Character code";
    GroupStatusCount "dialog.group.status_count": "文字数の表示" | "Counts";
    PageDisplay "dialog.settings.page.display": "ファイル名表示" | "File name display";
    GroupNameReplace "dialog.group.name_replace":
        "ファイル名の簡易表示(&I)" | "Simplified &file name display";
    GroupTitleBar "dialog.group.title_bar": "タイトルバー" | "Title bar";
    GroupCaretStyle "dialog.group.caret_style": "カーソルの形" | "Cursor shape";
    GroupRulerLines "dialog.group.ruler_lines":
        "ルーラーと行番号" | "Ruler and line numbers";
    SettingRulerUnit "settings.view.ruler.unit": "ドット" | "pixels";
    TabFontReset "dialog.settings.tab_font_reset": "既定に戻す(&H)" | "&Reset to default";
    NameReplaceEmptyFrom "dialog.name_replace.empty_from":
        "置換前の文字列を入力してください。" | "Enter the text to replace.";
    NameReplaceColumnFrom "dialog.name_replace.column_from": "置換前" | "Replace";
    NameReplaceColumnTo "dialog.name_replace.column_to": "置換後" | "With";
    NameReplaceFrom "dialog.name_replace.from": "置換前(&F)" | "&Replace";
    NameReplaceTo "dialog.name_replace.to": "置換後(&R)" | "&With";
    NameReplaceFirst "dialog.name_replace.first": "先頭(&T)" | "Move &to top";
    NameReplaceUp "dialog.name_replace.up": "上へ(&U)" | "Move &up";
    NameReplaceDown "dialog.name_replace.down": "下へ(&G)" | "&Move down";
    NameReplaceLast "dialog.name_replace.last": "最終(&B)" | "Move to &bottom";
    NameReplaceInsert "dialog.name_replace.insert": "挿入(&S)" | "&Insert";
    NameReplaceAppend "dialog.name_replace.append": "追加(&A)" | "&Add";
    NameReplaceUpdate "dialog.name_replace.update": "更新(&E)" | "U&pdate";
    NameReplaceDelete "dialog.name_replace.delete": "削除(&D)" | "De&lete";
    GroupFileDialogStart "dialog.group.file_dialog_start":
        "ファイルダイアログの初期位置" | "Initial folder for file dialogs";
    GroupOverwrite "dialog.group.overwrite": "上書きモード" | "Overwrite mode";
    GroupSaveAllTypes "dialog.group.save_all_types":
        "「名前を付けて保存」の一覧(種類が[ユーザー指定]のとき)"
        | "Save As list (when the file type is [User specified])";
    GroupSearchAll "dialog.group.search_all": "検索・置換・Grep" | "Search, replace, and Grep";
    GroupGrep "dialog.group.grep": "Grep" | "Grep";
    GroupTagJump "dialog.group.tag_jump":
        "Grep 結果からのタグジャンプ" | "Tag jump from Grep results";
    GroupTagFiles "dialog.group.tag_files": "タグファイル" | "Tag files";
    GroupCursor "dialog.group.cursor": "カーソル" | "Cursor";
    GroupHistory "dialog.group.history": "履歴" | "History";
    GroupTabAppearance "dialog.group.tab_appearance": "外観" | "Appearance";
    GroupTabMisc "dialog.group.tab_misc": "その他" | "Other";
    GroupCopy "dialog.group.copy": "コピー" | "Copy";
    GroupDnd "dialog.group.dnd": "ドラッグ&&ドロップ" | "Drag and drop";
    GroupEtc "dialog.group.etc": "その他" | "Other";
    GroupFileOpen "dialog.group.file_open": "ファイルを開くとき" | "Opening files";
    GroupDateFormat "dialog.group.date_format": "日付の書式" | "Date format";
    GroupTimeFormat "dialog.group.time_format": "時刻の書式" | "Time format";
    GroupHeaderNumbering "dialog.group.header_numbering":
        "見出し記号(&R)" | "&Heading marks";
    GroupQuote "dialog.group.quote": "引用符(&P)" | "&Quotation mark";
    GroupOutline "dialog.group.outline": "アウトライン" | "Outline";
    GroupComplete "dialog.group.complete": "入力補完" | "Autocomplete";
    GroupMigemo "dialog.group.migemo": "MIGEMO" | "Migemo";
    SettingsPreviewLabel "dialog.settings.preview_label": "表示例" | "Example";
    RegexStatusLabel "dialog.settings.regex_status_label": "状態" | "Status";
    RegexStatusInUse "dialog.settings.regex_status.in_use": "使用中: {0}" | "In use: {0}";
    RegexStatusBuiltin "dialog.settings.regex_status.builtin":
        "内蔵の正規表現を使用中" | "Using the built-in regular expressions";
    RegexStatusUnavailable "dialog.settings.regex_status.unavailable":
        "{0} を使えません: {1}。内蔵の正規表現を使用中"
        | "Cannot use {0}: {1}. Using the built-in regular expressions";
    ExtLibMigemoMissingFunctions "extlib.migemo_missing_functions":
        "必要な関数がありません" | "Required functions are missing";
    MigemoDictNotFound "extlib.migemo_dict_not_found":
        "辞書が見つかりません" | "The dictionary was not found";
    MigemoPathChars "extlib.migemo_path_chars":
        "辞書のパスに使えない文字があります" | "The dictionary path contains unsupported characters";
    MigemoCannotLoad "extlib.migemo_cannot_load":
        "辞書を読めません" | "Could not load the dictionary";
    ExtLibNotFound "extlib.not_found": "DLL が見つかりません" | "The DLL was not found";
    ExtLibNot64Bit "extlib.not_64bit": "64 ビット版の DLL ではありません" | "Not a 64-bit DLL";
    ExtLibRegexMissingFunctions "extlib.regex_missing_functions":
        "必要な関数がありません(新しいバージョンの bregonig.dll が必要です)"
        | "Required functions are missing (a newer bregonig.dll is needed)";
    BackupKindBak "dialog.settings.backup_kind.bak":
        "拡張子を .bak にする(1世代)(&B)" | "Change the extension to .&bak (one generation)";
    BackupKindNumbered "dialog.settings.backup_kind.numbered":
        "拡張子を連番(.b00～.b98)にする(&G)" | "Change the e&xtension to a number (.b00 to .b98)";
    BackupKindDateSave "dialog.settings.backup_kind.date_save":
        "ファイル名に保存時の日時を付ける(&E)"
        | "&Append the date and time of saving to the file name";
    BackupKindDateModified "dialog.settings.backup_kind.date_modified":
        "ファイル名に前回保存時の日時を付ける(&U)"
        | "Append the date and time of the &previous save to the file name";
    BackupDetailed "dialog.settings.backup_detailed": "詳細に指定する(&A)" | "Specify &in detail";
    BackupPartYear "dialog.settings.backup_part.year": "西暦(&Y)" | "Y&ear";
    BackupPartMonth "dialog.settings.backup_part.month": "月(&M)" | "M&onth";
    BackupPartDay "dialog.settings.backup_part.day": "日(&D)" | "Da&y";
    BackupPartHour "dialog.settings.backup_part.hour": "時(&H)" | "&Hour";
    BackupPartMinute "dialog.settings.backup_part.minute": "分(&I)" | "&Minute";
    BackupPartSecond "dialog.settings.backup_part.second": "秒(&S)" | "&Second";
    BackupBaseSave "dialog.settings.backup_base.save":
        "保存時の日時を使う(&T)" | "Use &the date and time of saving";
    BackupBaseModified "dialog.settings.backup_base.modified":
        "前回の更新時の日時を使う(&O)" | "&Use the date and time of the previous update";
    SettingAutosaveUnit "settings.file.autosave_minutes.unit": "分ごと" | "minutes";
    GroupSymbols "dialog.group.symbols": "記号の表示" | "Show symbols";
    GroupFile "dialog.group.file": "新規作成のファイル" | "New files";
    GroupLanguage "dialog.group.language": "言語" | "Language";
    GroupFileLock "dialog.group.file_lock": "排他制御" | "File locking";
    GroupSaving "dialog.group.saving": "保存" | "Saving";
    GroupSplit "dialog.group.split": "分割ウィンドウ" | "Split window";

    // ---- 設定の項目の表示名(`config` の項目の `label_id`) ----
    SettingFontFace "settings.font.face": "フォント名" | "Font face";
    SettingFontSize "settings.font.size": "フォントのサイズ" | "Font size";
    SettingTabWidth "settings.edit.tab_width": "タブ幅(&T):" | "Tab width(&T):";
    SettingInsertSpaces "settings.edit.insert_spaces":
        "タブを空白に置き換える(&S)" | "Replace tabs with spaces(&S)";
    SettingAutoIndent "settings.edit.auto_indent": "自動インデント(&I)" | "Auto indent(&I)";
    SettingAutoIndentZen "settings.edit.auto_indent_zenkaku_space":
        "全角空白も字下げとみなす(&Z)" | "Treat full-width spaces as indent(&Z)";
    SettingWrapMode "settings.wrap.mode": "折り返し方法(&W):" | "Wrap method(&W):";
    SettingWrapModeNone "settings.wrap.mode.none": "折り返さない" | "Don't wrap";
    SettingWrapModeColumn "settings.wrap.mode.column": "指定桁で折り返す" | "Wrap at set column";
    SettingWrapModeWindow "settings.wrap.mode.window": "右端で折り返す" | "Wrap at right side of window";
    SettingWrapColumn "settings.wrap.column": "折り返し桁数(&N):" | "Wrap column(&N):";
    SettingToolbar "settings.view.toolbar": "ツールバーを表示(&T)" | "Show t&oolbar";
    SettingStatusBar "settings.view.status_bar": "ステータスバーを表示(&S)" | "&Show status bar";
    SettingLineNumbers "settings.view.line_numbers": "行番号を表示する(&L)" | "Show line numbers(&L)";
    SettingRuler "settings.view.ruler": "ルーラーを表示する(&R)" | "Show ruler(&R)";
    SettingShowSpace "settings.view.show_space": "半角空白(&P)" | "Half-width space(&P)";
    SettingShowTab "settings.view.show_tab": "タブ(&K)" | "Tab(&K)";
    SettingShowZenkakuSpace "settings.view.show_zenkaku_space":
        "全角空白(&J)" | "Full-width space(&J)";
    SettingShowEol "settings.view.show_eol": "改行(&V)" | "Line end(&V)";
    SettingShowEof "settings.view.show_eof": "EOF(&G)" | "EOF(&G)";
    SettingScrollPastEnd "settings.view.scroll_past_end":
        "最後の行が上端に来るまでスクロールする(&E)"
        | "Scroll until the &last line reaches the top";
    SettingAmbiguous "settings.view.ambiguous_width":
        "あいまい幅の文字(&A)" | "Ambiguous-width &characters";
    SettingAmbiguousFont "settings.view.ambiguous_width.font": "フォントに合わせる" | "Match font";
    SettingAmbiguousNarrow "settings.view.ambiguous_width.narrow":
        "半角(1桁)" | "Half-width (1 column)";
    SettingAmbiguousWide "settings.view.ambiguous_width.wide":
        "全角(2桁)" | "Full-width (2 columns)";
    SettingNewEncoding "settings.file.new_encoding": "文字コード(&C):" | "Encoding(&C):";
    SettingNewCodePage "settings.file.new_code_page": "コードページ(&G):" | "Code pa&ge:";
    SettingNewBom "settings.file.new_bom": "BOM を付ける(&B)" | "With BOM(&B)";
    SettingNewEol "settings.file.new_eol": "改行コード(&D):" | "Line ending(&D):";
    SettingConfirmMixedEol "settings.file.confirm_mixed_eol":
        "保存時に改行コードの混在を確認する(&M)"
        | "Confirm mixed line endings when saving(&M)";
    SettingRestoreCaret "settings.file.restore_caret":
        "カーソル位置を復元する(&C)"
        | "Restore cursor &position when opening";
    SettingRestoreBookmarks "settings.file.restore_bookmarks":
        "ブックマークを復元する(&B)"
        | "Restore &bookmarks when opening";
    SettingShareMode "settings.file.share_mode": "排他制御(&H)" | "&Locking mode";
    SettingShareModeNone "settings.file.share_mode.none": "しない" | "Don't lock";
    SettingShareModeDenyWrite "settings.file.share_mode.deny_write":
        "上書きを禁止する" | "Deny writing";
    SettingShareModeDenyReadWrite "settings.file.share_mode.deny_read_write":
        "読み書きを禁止する" | "Deny reading and writing";
    SettingUneditable "settings.file.uneditable_if_unwritable":
        "上書き禁止を検出したら編集も禁止にする(&N)"
        | "Disable &editing when write protection is detected";
    SettingWatchUpdates "settings.file.watch_updates":
        "更新を監視する(&W)" | "Watch for &file updates";
    SettingAutosave "settings.file.autosave": "自動保存する(&U)" | "Sa&ve automatically";
    SettingAutosaveMinutes "settings.file.autosave_minutes":
        "保存の間隔(&I)" | "In&terval";
    SettingRecovery "settings.recovery.enabled":
        "異常終了に備えて復元用データを書き出す(&R)" | "Write &recovery data in case of a crash";
    SettingBackupEnabled "settings.backup.enabled":
        "保存時にバックアップを作成する(&K)" | "Create a backup &when saving";
    SettingBackupKind "settings.backup.kind": "バックアップの名前の付け方" | "Backup naming";
    SettingBackupRetainExtension "settings.backup.retain_extension":
        "元の拡張子を残す(&R)" | "&Keep the original extension";
    SettingBackupGenerations "settings.backup.generations":
        "世代数(1-99)(&N)" | "Generations to keep (&1-99)";
    SettingBackupUseFolder "settings.backup.use_folder":
        "指定フォルダーに作成する(&P)" | "Create in a specific &folder";
    SettingBackupDateBase "settings.backup.date_base":
        "日時の基準" | "Date and time source";
    SettingBackupDateParts "settings.backup.date_parts":
        "名前に付ける日時の項目" | "Date and time parts in the name";
    SettingBackupFormat "settings.backup.format": "詳細の書式(&W)" | "&Name format";
    SettingBackupFolder "settings.backup.folder":
        "フォルダー名(&F)" | "Fo&lder name";
    SettingBackupFolderRemovableOnly "settings.backup.folder_removable_only":
        "リムーバブルメディアのみ(&L)" | "Remo&vable media only";
    SettingBackupRecycle "settings.backup.recycle":
        "バックアップファイルをごみ箱へ移す(&X)" | "Move backup files to the &Recycle Bin";
    SettingBackupConfirm "settings.backup.confirm":
        "作成前に確認する(&V)" | "&Confirm before creating";
    SettingMaxFiles "settings.history.max_files":
        "ファイル履歴の最大数(&M)" | "Maximum recent f&iles";
    SettingMaxFolders "settings.history.max_folders":
        "フォルダー履歴の最大数(&X)" | "Maximum recent f&olders";
    SettingOutlineMarks "settings.outline.heading_marks":
        "アウトラインの見出しの記号" | "Outline heading marks";
    SettingOutlineNumbered "settings.outline.numbered_headings":
        "番号(1. 1.2 ① 一、 (1) 第1章 など)で始まる行も見出しにする(&H)"
        | "&Also treat lines starting with a number as headings";
    SettingOutlineAutoClose "settings.outline.auto_close":
        "項目を選択したらアウトラインウィンドウを閉じる(&A)"
        | "Close the &outline window after selecting an item";
    SettingOutlineFocus "settings.outline.focus_on_jump":
        "項目を選択したら本文にフォーカスを移す(&F)"
        | "&Move focus to the text after selecting an item";
    SettingOutlineSort "settings.outline.sort": "アウトラインの並び(&O)" | "Outline so&rt order";
    SettingOutlineSortAppearance "settings.outline.sort.appearance":
        "出現順" | "Order of appearance";
    SettingOutlineSortName "settings.outline.sort.name": "名前の順" | "By name";
    SettingOutlineIgnoreBlank "settings.outline.ignore_blank_bookmarks":
        "ブックマークの一覧で空行を無視する(&B)" | "Ignore &blank lines in the bookmark list";
    SettingOutlineRememberGeometry "settings.outline.remember_geometry":
        "位置とサイズを記憶する(&M)" | "Re&member position and size";
    SettingTabBarShow "settings.tab_bar.show": "タブバーを表示(&D)" | "&Show tab bar";
    SettingTabBarGroup "settings.tab_bar.group":
        "ウィンドウをグループ化して、まとめて扱う(&B)" | "Group tabs &into a common window";
    SettingTabBarRetainEmpty "settings.tab_bar.retain_empty":
        "最後のファイルを閉じたとき、無題の文書を残す(&R)"
        | "&Open a new blank document after closing the last one";
    SettingTabBarCloseOne "settings.tab_bar.close_one":
        "ウィンドウの閉じるボタンで、今のファイルだけを閉じる(&C)"
        | "&Close only the current file with the window's close button";
    SettingTabBarOpenNewWindow "settings.tab_bar.open_new_window":
        "外部から起動するときは新しいウィンドウで開く(&O)"
        | "Open in a &new window when launched from outside";
    SettingTabBarIcon "settings.tab_bar.icon": "アイコンを表示(&I)" | "S&how icons";
    SettingTabBarSameWidth "settings.tab_bar.same_width": "タブを同じ幅にする(&E)" | "Make tabs the same &width";
    SettingTabBarCloseButton "settings.tab_bar.close_button":
        "閉じるボタン(&X)" | "Close &button";
    SettingTabBarCloseButtonNone "settings.tab_bar.close_button.none": "表示しない" | "Never";
    SettingTabBarCloseButtonAlways "settings.tab_bar.close_button.always": "常に表示" | "Always";
    SettingTabBarCloseButtonAuto "settings.tab_bar.close_button.auto": "自動表示" | "Automatic";
    SettingTabBarSortList "settings.tab_bar.sort_list":
        "タブ一覧を並べ替える(&S)" | "Sort the tab &list";
    SettingTabBarMultiLine "settings.tab_bar.multi_line": "タブを多段にする(&M)" | "Show tabs in &multiple rows";
    SettingTabBarPosition "settings.tab_bar.position": "表示位置(&P)" | "&Position";
    SettingTabBarPositionTop "settings.tab_bar.position.top": "上" | "Top";
    SettingTabBarPositionBottom "settings.tab_bar.position.bottom": "下" | "Bottom";
    SettingTabBarWheel "settings.tab_bar.wheel":
        "マウスホイールでタブを切り替える(&W)" | "Switch &tabs with the mouse wheel";
    SettingCopyNoSelection "settings.edit.copy_no_selection":
        "選択なしでも現在行をコピーできる(&E)" | "Copy the current line when &nothing is selected";
    SettingLineModePaste "settings.edit.line_mode_paste":
        "ライン単位のコピーを行頭に貼り付ける(&L)" | "&Paste copied lines at the start of the line";
    SettingCopyDeselect "settings.edit.copy_deselect":
        "コピー後に選択を解除する(&R)" | "Deselect &after copying";
    SettingCopyWrapBreaks "settings.edit.copy_wrap_breaks":
        "折り返し位置に改行を入れてコピー(&C)" | "&Insert line breaks at wrap points when copying";
    SettingPasteConvertEol "settings.edit.paste_convert_eol":
        "改行コードを変換して貼り付ける(&P)" | "Convert &line endings when pasting";
    SettingUnicodeEol "settings.edit.unicode_eol":
        "Unicode の改行(NEL・LS・PS)を改行として扱う(&K)"
        | "Treat &Unicode line breaks (NEL, LS, PS) as line endings";
    SettingBoxMoveLock "settings.edit.box_move_lock":
        "矩形選択移動で選択をロックする(&B)" | "Lock the selection when moving a &box selection";
    SettingSelectUrlOnClick "settings.edit.select_url_on_click":
        "クリックで URL を選択する(&J)" | "Select the URL with a single clic&k";
    SettingWordBothEnds "settings.general.word_both_ends":
        "単語単位の移動で、両端に止まる(&B)"
        | "Stop at &both ends of a word when moving by word";
    SettingParaBothEnds "settings.general.para_both_ends":
        "段落単位の移動で、両端に止まる(&P)"
        | "Stop at both ends of a &paragraph when moving by paragraph";
    MenuDropPath "menu.drop.path": "パスを貼り付け(&P)" | "Paste &path";
    MenuDropFile "menu.drop.file": "ファイル名を貼り付け(&F)" | "Paste &file name";
    MenuDropOpen "menu.drop.open": "ファイルを開く(&O)" | "&Open file";
    SettingDndEdit "settings.edit.dnd_edit":
        "ドラッグ&&ドロップで編集する(&D)" | "&Edit by dragging and dropping";
    SettingDndSource "settings.edit.dnd_source":
        "ほかのアプリへドラッグできるようにする(&S)" | "Allow dragging to other app&s";
    SettingCompleteEnter "settings.complete.key_enter":
        "Enter キーで候補を決定する(&E)" | "Accept with the &Enter key";
    SettingCompleteTab "settings.complete.key_tab":
        "Tab キーで候補を決定する(&T)" | "Accept with &the Tab key";
    SettingCompleteRight "settings.complete.key_right":
        "→ キーで候補を決定する(&R)" | "Accept with the &Right arrow key";
    SettingMigemoDll "settings.migemo.dll": "DLL(&M)" | "D&LL";
    SettingMigemoDict "settings.migemo.dict":
        "辞書のフォルダー(&D)" | "Dictionary &folder";
    SettingFileTreeLoadFolderFiles "settings.file_tree.load_folder_files":
        "各フォルダーの設定ファイルを読む(&I)" | "Read settings files &in folders";
    SettingFileTreeDefaultFile "settings.file_tree.default_file":
        "既定の設定ファイル(&J)" | "Default settings file(&J)";
    SettingFileTreeItems "settings.file_tree.items":
        "ファイルツリーの項目" | "File tree items";
    FileTreeTitle "file_tree.title": "ファイルツリー" | "File Tree";
    OutlineTabOutline "outline.tab.outline": "アウトライン" | "Outline";
    OutlineTabBookmarks "outline.tab.bookmarks": "ブックマーク" | "Bookmarks";
    OutlineTabFileTree "outline.tab.file_tree": "ファイルツリー" | "File tree";
    FileTreeSettingsButton "file_tree.settings": "設定(&S)..." | "&Settings...";
    FileTreeOpenButton "file_tree.open": "開く(&J)" | "Open(&J)";
    FileTreeLoading "file_tree.loading": "読み込み中..." | "Loading...";
    FileTreeMore "file_tree.more": "(ほかに {0} 個)" | "({0} more)";
    FileTreeSourceCommon "file_tree.source.common": "設定: 共通設定" | "Setting: Common";
    FileTreeSourceType "file_tree.source.type": "設定: タイプ別設定" | "Setting: File type";
    FileTreeSourceFile "file_tree.source.file": "設定: {0}" | "Setting: {0}";
    FileTreeDropped "file_tree.dropped":
        "最大数({0})を超えたため、切り捨てました" | "Items over the limit ({0}) were dropped";
    FileTreeDialogTitle "dialog.file_tree.title": "ファイルツリーの設定" | "File Tree Settings";
    FileTreeDlgLoad "dialog.file_tree.load": "読み込み(&V)" | "Load(&V)";
    FileTreeDlgKind "dialog.file_tree.kind": "種類" | "Kind";
    FileTreeDlgKindGrep "dialog.file_tree.kind.grep": "フォルダーから下(&G)" | "Folder tree(&G)";
    FileTreeDlgKindFile "dialog.file_tree.kind.file": "ファイル(&F)" | "&File";
    FileTreeDlgKindGroup "dialog.file_tree.kind.group": "まとめのフォルダー(&2)" | "Group(&2)";
    FileTreeDlgPath "dialog.file_tree.path": "パス(&T)" | "Pa&th";
    FileTreeDlgLabel "dialog.file_tree.label": "ラベル(&E)" | "Lab&el";
    FileTreeDlgFiles "dialog.file_tree.files": "ファイル(&K)" | "Files(&K)";
    FileTreeDlgExclude "dialog.file_tree.exclude": "除く属性" | "Exclude";
    FileTreeDlgHidden "dialog.file_tree.attr.hidden": "隠しファイル(&W)" | "Hidden(&W)";
    FileTreeDlgReadOnly "dialog.file_tree.attr.read_only": "読み取り専用(&Z)" | "Read-only(&Z)";
    FileTreeDlgSystem "dialog.file_tree.attr.system": "システムファイル(&S)" | "&System";
    FileTreeDlgInsertAbove "dialog.file_tree.insert_above":
        "上に挿入(&Q)" | "Insert above(&Q)";
    FileTreeDlgInsertBelow "dialog.file_tree.insert_below":
        "下に挿入(&A)" | "Insert below(&A)";
    FileTreeDlgAppend "dialog.file_tree.append": "末尾に追加(&B)" | "Add at end(&B)";
    FileTreeDlgUpdate "dialog.file_tree.update": "更新(&P)" | "U&pdate";
    FileTreeDlgDelete "dialog.file_tree.delete": "削除(&4)" | "Delete(&4)";
    FileTreeDlgInsertFiles "dialog.file_tree.insert_files":
        "ファイルを挿入(&C)..." | "Insert files(&C)...";
    FileTreeDlgReplacePaths "dialog.file_tree.replace_paths":
        "パスの一括置換(&N)..." | "Replace paths(&N)...";
    FileTreeDlgUp "dialog.file_tree.up": "↑(&U)" | "↑(&U)";
    FileTreeDlgDown "dialog.file_tree.down": "↓(&D)" | "↓(&D)";
    FileTreeDlgRight "dialog.file_tree.right": "→(&R)" | "→(&R)";
    FileTreeDlgLeft "dialog.file_tree.left": "←(&L)" | "←(&L)";
    FileTreeDlgReplaceFrom "dialog.file_tree.replace_from":
        "置換前の文字列" | "Text to replace";
    FileTreeDlgReplaceTo "dialog.file_tree.replace_to": "置換後の文字列" | "Replace with";
    FileTreeDlgGroupMismatch "dialog.file_tree.group_mismatch":
        "まとめのフォルダーとほかの種類は、互いに替えられません"
            | "A group cannot be changed to another kind, or back";
    FileTreeDlgOverLimit "dialog.file_tree.over_limit":
        "設定に置けるのは 20 個までです。21 個目からは捨てます"
            | "Only 20 items can be kept in the settings. Items after the 20th will be dropped";
    FileTreeDlgLoadFailed "dialog.file_tree.load_failed":
        "設定ファイルを読めません: {0}" | "Could not read the settings file: {0}";
    FileTreeDlgFilterToml "dialog.file_tree.filter_toml":
        "設定ファイル (*.toml)" | "Settings files (*.toml)";
    FileTreeDlgImport "dialog.file_tree.import": "インポート(&M)..." | "I&mport...";
    FileTreeDlgExport "dialog.file_tree.export": "エクスポート(&Y)..." | "Export(&Y)...";
    FileTreeDlgImportTitle "dialog.file_tree.import_title": "ファイルツリーのインポート" | "Import file tree";
    FileTreeDlgExportTitle "dialog.file_tree.export_title": "ファイルツリーのエクスポート" | "Export file tree";
    FileTreePathCurrent "dialog.file_tree.path_menu.current":
        "今の文書のフォルダー(&C)" | "&Current document folder";
    FileTreePathIniRoot "dialog.file_tree.path_menu.iniroot":
        "設定ファイルのフォルダー(&I)" | "Settings f&ile folder";
    FileTreePathDocuments "dialog.file_tree.path_menu.documents":
        "ドキュメント(&Y)" | "Documents(&Y)";
    FileTreePathDesktop "dialog.file_tree.path_menu.desktop": "デスクトップ(&D)" | "&Desktop";
    FileTreePathTemp "dialog.file_tree.path_menu.temp": "一時フォルダー(&T)" | "&Temp";
    FileTreePathReppuu "dialog.file_tree.path_menu.reppuu":
        "烈風のフォルダー(&R)" | "&Reppuu folder";
    FileTreePathReppuuData "dialog.file_tree.path_menu.reppuu_data":
        "烈風の設定フォルダー(&A)" | "Reppuu settings folder(&A)";
    MenuFileTree "menu.search.file_tree": "ファイルツリー(&E)" | "File tr&ee";
    SettingFreeCursor "settings.general.free_cursor":
        "フリーカーソル(&F)" | "&Free cursor";
    SettingFormatDateKind "settings.format.date_kind":
        "日付書式" | "Date format";
    SettingFormatDateKindStandard "settings.format.date_kind.standard": "標準(&S)" | "&Standard";
    SettingFormatDateKindCustom "settings.format.date_kind.custom": "カスタム(&C)" | "&Custom";
    SettingFormatDate "settings.format.date":
        "書式(&D)" | "&Format";
    SettingFormatTimeKind "settings.format.time_kind":
        "時刻書式" | "Time format";
    SettingFormatTimeKindStandard "settings.format.time_kind.standard": "標準(&N)" | "Sta&ndard";
    SettingFormatTimeKindCustom "settings.format.time_kind.custom": "カスタム(&U)" | "C&ustom";
    SettingFormatTime "settings.format.time":
        "書式(&T)" | "Forma&t";
    SettingFormatQuote "settings.format.quote":
        "引用符" | "Quotation mark";
    SettingSplitSyncVscroll "settings.split.sync_vscroll":
        "垂直スクロールを同期する(&V)" | "Sync &vertical scrolling";
    SettingSplitSyncHscroll "settings.split.sync_hscroll":
        "水平スクロールを同期する(&Z)" | "Sync hori&zontal scrolling";
    SettingLanguage "settings.ui.language":"表示言語(&Y)" | "Display &language";
    SettingLanguageAuto "settings.ui.language.auto": "OS に従う" | "Use system setting";
    SettingLanguageJa "settings.ui.language.ja": "日本語" | "日本語";
    SettingLanguageEn "settings.ui.language.en": "English" | "English";
    SettingTheme "settings.ui.theme": "テーマ(&H)" | "&Theme";
    SettingThemeAuto "settings.ui.theme.auto": "OS に従う" | "Use system setting";
    SettingThemeLight "settings.ui.theme.light": "ライト" | "Light";
    SettingThemeDark "settings.ui.theme.dark": "ダーク" | "Dark";
    SettingNoMoveOnActivate "settings.general.no_move_on_activate":
        "クリックでウィンドウを有効にするとき、カーソルを動かさない(&O)"
        | "Don'&t move the cursor when clicking to activate the window";
    SettingScrollLines "settings.scroll.lines": "スクロール行数(&N)" | "&Number of lines per scroll";
    SettingOverwriteKeepEol "settings.edit.overwrite_keep_eol":
        "改行コードは上書きしない(&N)" | "Don't &overwrite line breaks";
    SettingBoxInputDeletes "settings.edit.box_input_deletes":
        "矩形入力で選択範囲を削除する(&G)" | "Delete the selection when &typing in a box selection";
    SettingDialogStart "settings.file.dialog_start":
        "ファイルダイアログの初期位置" | "Initial folder for file dialogs";
    SettingDialogStartCurrent "settings.file.dialog_start.current":
        "カレントフォルダー(&U)" | "&Current folder";
    SettingDialogStartRecent "settings.file.dialog_start.recent":
        "最近使ったフォルダー(&M)" | "&Recently used folder";
    SettingDialogStartFixed "settings.file.dialog_start.fixed":
        "指定フォルダー(&F)" | "Specific &folder";
    SettingDialogFolder "settings.file.dialog_folder": "指定フォルダー" | "Specific folder";
    SettingAutoloadDelay "settings.file.autoload_delay":
        "自動読み込みの遅延(&A)" | "A&utoload delay";
    SettingAutoloadUnit "settings.file.autoload_delay.unit": "秒" | "seconds";
    SettingSaveUnmodified "settings.file.save_unmodified":
        "変更がなくても上書き保存する(&S)" | "Save even &if nothing has changed";
    SettingSaveAllTypesNew "settings.file.save_all_types_new":
        "新規ファイルの保存時は、すべてのファイルを表示(&O)" | "Show all files when saving a &new file";
    SettingSaveAllTypesExisting "settings.file.save_all_types_existing":
        "保存済みファイルの保存時は、すべてのファイルを表示(&F)" | "&Show all files when saving an existing file";
    SettingDropMax "settings.file.drop_max":
        "一度にドロップできる最大数(&M)" | "&Maximum files per drop";
    SettingDropMaxUnit "settings.file.drop_max.unit": "個" | "files";
    SettingAskCodeChange "settings.file.ask_code_change":
        "前回と異なる文字コードのとき確認する(&G)"
        | "&Ask when the encoding differs from last time";
    SettingWarnMissing "settings.file.warn_missing":
        "存在しないファイルを開こうとしたとき警告する(&E)"
        | "&Warn when the file does not exist";
    SettingSearchDefaultFromCursor "settings.search.default_from_cursor":
        "カーソル位置の文字列を検索文字列の初期値にする(&C)"
        | "&Use the word at the cursor as the default search text";
    SettingSearchShare "settings.search.share_conditions":
        "次・前を検索するとき、ほかのビューでの条件変更を引き継ぐ(&I)"
        | "&Share search conditions with other views when finding next or previous";
    SettingSearchRegexLibrary "settings.search.regex_library":
        "正規表現ライブラリ(&L)" | "Regex &library";
    SettingGrepConfirm "settings.grep.confirm_on_close":
        "Grep 結果を閉じるとき、保存を確認する(&V)" | "&Confirm saving when closing Grep results";
    SettingGrepRealtime "settings.grep.realtime":
        "結果をリアルタイムで表示する(&R)" | "Show &results in real time";
    SettingTagJumpEnter "settings.grep.tagjump_enter":
        "Enter キーでタグジャンプ(&E)" | "Tag jump with the &Enter key";
    SettingTagJumpDblclick "settings.grep.tagjump_dblclick":
        "ダブルクリックでタグジャンプ(&W)" | "&Tag jump with double-click";
    SettingTagfileSearch "settings.search.tagfile_search":
        "タグファイルの検索(&T)" | "Tag &file search";
    SettingTagfileSearchNone "settings.search.tagfile_search.none":
        "次のタグファイルは探さない" | "Do not search the next tag file";
    SettingTagfileSearchUntilFound "settings.search.tagfile_search.until_found":
        "見つかったら次のタグファイルは探さない" | "Stop at a tag file with a match";
    SettingTagfileSearchUntilExact "settings.search.tagfile_search.until_exact":
        "完全一致で見つかったら次のタグファイルは探さない"
        | "Stop at a tag file with an exact match";
    SettingTagfileSearchAll "settings.search.tagfile_search.all":
        "次のタグファイルも探す" | "Also search the next tag files";
    SettingTagfileSearchKeyword "settings.search.tagfile_search_keyword":
        "キーワード指定のタグファイルの検索(&K)" | "Tag file search by &keyword";
    SettingTagfileSearchKeywordNone "settings.search.tagfile_search_keyword.none":
        "次のタグファイルは探さない" | "Do not search the next tag file";
    SettingTagfileSearchKeywordUntilFound "settings.search.tagfile_search_keyword.until_found":
        "見つかったら次のタグファイルは探さない" | "Stop at a tag file with a match";
    SettingTagfileSearchKeywordUntilExact "settings.search.tagfile_search_keyword.until_exact":
        "完全一致で見つかったら次のタグファイルは探さない"
        | "Stop at a tag file with an exact match";
    SettingTagfileSearchKeywordAll "settings.search.tagfile_search_keyword.all":
        "次のタグファイルも探す" | "Also search the next tag files";
    SettingMenuAccessKeyParen "settings.menu.access_key_parentheses":
        "アクセスキーを必ず(X)の形で表示(&P)" | "Always show access keys in &parentheses";
    SettingCaretStyle "settings.general.caret_style": "カーソル形状" | "Cursor Style";
    SettingCaretStyleWindows "settings.general.caret_style.windows":
        "Windows風(&W)" | "&Windows style";
    SettingCaretStyleDos "settings.general.caret_style.dos": "MS-DOS風(&D)" | "&MS-DOS style";
    SettingConfirmCloseMultiple "settings.general.confirm_close_multiple":
        "複数のウィンドウを同時に閉じるとき確認する(&U)"
        | "Confirm when closing m&ultiple windows at once";
    SettingScrollSmooth "settings.scroll.smooth": "少し滑らかにスクロールする(&S)" | "&Slightly smoother scrolling";
    SettingWheelPageKey "settings.scroll.wheel_page_key":
        "ホイールでページ送り(&J)"
        | "Hold to p&age-scroll with the wheel";
    SettingWheelPageKeyNone "settings.scroll.wheel_page_key.none": "なし" | "None";
    SettingWheelPageKeyMiddle "settings.scroll.wheel_page_key.middle":
        "マウス中ボタン" | "Middle button";
    SettingWheelPageKeySide1 "settings.scroll.wheel_page_key.side1":
        "マウスのサイドボタン1" | "Side button 1";
    SettingWheelPageKeySide2 "settings.scroll.wheel_page_key.side2":
        "マウスのサイドボタン2" | "Side button 2";
    SettingWheelPageKeyCtrl "settings.scroll.wheel_page_key.ctrl": "Ctrl キー" | "Ctrl key";
    SettingWheelPageKeyShift "settings.scroll.wheel_page_key.shift": "Shift キー" | "Shift key";
    SettingWheelHscrollKey "settings.scroll.wheel_hscroll_key":
        "ホイールで横スクロール(&H)"
        | "Hold to scroll &horizontally with the wheel";
    SettingWheelHscrollKeyNone "settings.scroll.wheel_hscroll_key.none":
        "なし" | "None";
    SettingWheelHscrollKeyMiddle "settings.scroll.wheel_hscroll_key.middle":
        "マウス中ボタン" | "Middle button";
    SettingWheelHscrollKeySide1 "settings.scroll.wheel_hscroll_key.side1":
        "マウスのサイドボタン1" | "Side button 1";
    SettingWheelHscrollKeySide2 "settings.scroll.wheel_hscroll_key.side2":
        "マウスのサイドボタン2" | "Side button 2";
    SettingWheelHscrollKeyCtrl "settings.scroll.wheel_hscroll_key.ctrl":
        "Ctrl キー" | "Ctrl key";
    SettingWheelHscrollKeyShift "settings.scroll.wheel_hscroll_key.shift":
        "Shift キー" | "Shift key";
    SettingViewHscrollbar "settings.view.hscrollbar":
        "水平スクロールバーを表示(&R)" | "Show &horizontal scroll bar";
    SettingViewMenuIcon "settings.view.menu_icon": "アイコン付きメニュー(&I)" | "Show icons in &menus";
    SettingViewRulerHeight "settings.view.ruler_height": "ルーラーの高さ(&E)" | "&Ruler height";
    SettingViewRulerGap "settings.view.ruler_gap":
        "ルーラーと本文の間隔(&P)" | "Spacing &between ruler and text";
    SettingViewLineNumberGap "settings.view.line_number_gap":
        "行番号と本文の間隔(&L)" | "Spacing between line &numbers and text";
    SettingViewTitleActive "settings.view.title_active": "アクティブ時(&1)" | "When &active";
    SettingViewTitleInactive "settings.view.title_inactive":
        "非アクティブ時(&2)" | "When &inactive";
    SettingViewToolbarFlat "settings.view.toolbar_flat":
        "フラットなボタン(&L)" | "&Flat buttons";
    SettingViewToolbarWrap "settings.view.toolbar_wrap": "ボタンを折り返して表示(&W)" | "&Wrap buttons";
    SettingViewToolbarSearchBox "settings.view.toolbar_search_box":
        "検索ボックスを表示(&B)" | "Show search &box";
    SettingViewFunctionKeys "settings.view.function_keys":
        "ファンクションキーを表示(&K)" | "Show function &keys";
    SettingViewFunctionKeysPosition "settings.view.function_keys_position":
        "ファンクションキーの位置(&N)" | "Function ke&y position";
    SettingViewFunctionKeysPositionTop "settings.view.function_keys_position.top":
        "上" | "Top";
    SettingViewFunctionKeysPositionBottom "settings.view.function_keys_position.bottom":
        "下" | "Bottom";
    SettingViewFunctionKeysGroup "settings.view.function_keys_group":
        "グループのボタンの数(&G)" | "B&uttons per group";
    SettingViewMinimap "settings.view.minimap": "ミニマップを表示(&M)" | "&Enable minimap";
    SettingViewMinimapWidth "settings.view.minimap_width":
        "ミニマップの幅(&B)" | "Minimap &width";
    SettingTabBarFontFace "settings.tab_bar.font_face": "フォント(&F)..." | "&Font...";
    SettingTabBarFontSize "settings.tab_bar.font_size": "フォントのサイズ" | "Font size";
    SettingTabBarTitle "settings.tab_bar.title": "タブのタイトル(&T)" | "Tab titl&e";
    SettingTabBarPositionRight "settings.tab_bar.position.right": "右" | "Right";
    SettingTabBarPositionLeft "settings.tab_bar.position.left": "左" | "Left";
    SettingStatusUnicodeSjis "settings.status.unicode_sjis":
        "SJIS・Latin1 などの文字コード値を Unicode で表示(&S)"
        | "&Show Unicode values for SJIS and Latin1";
    SettingStatusUnicodeJis "settings.status.unicode_jis":
        "JIS の文字コード値を Unicode で表示(&J)"
        | "Show Unicode values for &JIS";
    SettingStatusUnicodeEuc "settings.status.unicode_euc":
        "EUC の文字コード値を Unicode で表示(&E)"
        | "Show Unicode values for &EUC";
    SettingStatusUtf8Codepoint "settings.status.utf8_codepoint":
        "UTF-8・CESU-8 をコードポイントで表示(&8)"
        | "Show code points for UTF-&8 and CESU-8";
    SettingStatusSurrogateCodepoint "settings.status.surrogate_codepoint":
        "サロゲートペアをコードポイントで表示(&P)"
        | "Show code &points for surrogate pairs";
    SettingStatusSelectionBytes "settings.status.selection_bytes":
        "選択範囲をバイト数で表示(&B)　※高負荷のため非推奨"
        | "Show selection size in &bytes (heavy; not recommended)";
    SettingStatusColumnByChar "settings.status.column_by_char":
        "現在桁を、ルーラーの桁でなく文字数で表示(&C)"
        | "Show the &current column as a character count";
    SettingDisplayPathEllipsis "settings.display.path_ellipsis":
        "長いパスを省略して表示(&L)" | "&Shorten long paths with an ellipsis";
    SettingDisplayPathEllipsisChars "settings.display.path_ellipsis_chars":
        "文字数(&N)" | "&Number of characters";
    SettingWindowPositionMode "settings.window.position_mode": "起動時の位置" | "Startup position";
    SettingWindowPositionModeDefault "settings.window.position_mode.default":
        "指定しない(&D)" | "&Default";
    SettingWindowPositionModeLast "settings.window.position_mode.last":
        "前回の位置を使う(&I)" | "Use last &position";
    SettingWindowPositionModeCustom "settings.window.position_mode.custom":
        "直接指定(&S)" | "C&ustom";
    SettingWindowX "settings.window.x": "X 座標(&X)" | "&X position";
    SettingWindowY "settings.window.y": "Y 座標(&Y)" | "&Y position";
    SettingWindowSizeMode "settings.window.size_mode": "サイズ" | "Size";
    SettingWindowSizeModeDefault "settings.window.size_mode.default":
        "指定しない(&E)" | "D&efault";
    SettingWindowSizeModeLast "settings.window.size_mode.last": "前回のサイズを使う(&N)" | "Use &last size";
    SettingWindowSizeModeCustom "settings.window.size_mode.custom":
        "直接指定(&T)" | "Cus&tom";
    SettingWindowState "settings.window.state": "起動時の状態(&A)" | "&Startup state";
    SettingWindowStateNormal "settings.window.state.normal": "通常" | "Normal";
    SettingWindowStateMaximized "settings.window.state.maximized": "最大化" | "Maximized";
    SettingWindowWidth "settings.window.width": "幅(&W)" | "&Width";
    SettingWindowHeight "settings.window.height": "高さ(&G)" | "&Height";
    SettingWindowPlacementButton "settings.window.placement_button":
        "ウィンドウの位置とサイズ(&W)..." | "Window &position and size...";
    WindowPlacementTitle "dialog.window_placement.title":
        "ウィンドウの位置とサイズ" | "Window position and size";
    DialogCloseButton "dialog.close_button": "閉じる(&C)" | "&Close";

    // ---- 大きいファイルの警告・複数のウィンドウを閉じる確認 ----
    LargeOpenTitle "dialog.large_open.title": "大きいファイル" | "Large File";
    LargeOpenConfirm "dialog.large_open.confirm":
        "「{0}」は {1} MB あります。警告するサイズ({2} MB)を超えています。開きますか？"
        | "\"{0}\" is {1} MB, which is larger than the warning size ({2} MB). Open it?";
    CloseMultipleTitle "dialog.close_multiple.title":
        "ウィンドウを閉じる" | "Close Windows";
    CloseMultipleConfirm "dialog.close_multiple.confirm":
        "{0} 個のウィンドウを閉じます。よろしいですか？" | "Close {0} windows. OK?";

    // ---- 終了の確認・ウィンドウの管理 ----
    SettingConfirmExit "settings.general.confirm_exit":
        "終了のとき、開いているウィンドウがあれば確認する(&Y)"
        | "Confirm before e&xiting when windows are open";
    // ---- タスクトレイ ----
    GroupTray "dialog.group.tray": "タスクトレイ" | "Notification area";
    SettingTrayIcon "settings.general.tray_icon":
        "タスクトレイを使う(&T)" | "Us&e the notification area icon";
    SettingTrayResident "settings.general.tray_resident":
        "タスクトレイに常駐する(&R)"
        | "Sta&y in the notification area after all windows are closed";
    SettingTrayHotkey "settings.general.tray_hotkey":
        "メニューを呼び出すキー(&K)" | "Shortcut &key for the menu";
    HotKeyNone "dialog.hotkey.none": "なし" | "None";
    TrayMenuSaveAll "tray.menu.save_all": "すべて保存(&S)" | "&Save all";
    TrayMenuSettings "tray.menu.settings": "共通設定(&C)..." | "&Common settings...";
    TrayMenuCloseAll "tray.menu.close_all":
        "すべてのウィンドウを閉じる(&W)" | "Close all &windows";
    TrayHotkeyFailed "status.tray_hotkey_failed":
        "メニューを呼び出すキー({0})を登録できませんでした。ほかのアプリが使っているかもしれません。"
        | "Could not register the menu shortcut key ({0}). Another app may be using it.";
    ExitConfirmTitle "dialog.exit.title": "終了" | "Exit";
    ExitConfirm "dialog.exit.confirm":
        "開いているウィンドウをすべて閉じて、烈風を終了しますか？"
        | "Close all open windows and exit Reppuu?";
    MenuWindowManager "menu.window.manager": "ウィンドウの管理(&G)..." | "Mana&ge windows...";
    WindowManagerTitle "dialog.window_manager.title": "ウィンドウの管理" | "Manage windows";
    WindowManagerColName "dialog.window_manager.col_name": "名前" | "Name";
    WindowManagerColFolder "dialog.window_manager.col_folder": "フォルダー" | "Folder";
    WindowManagerActivate "dialog.window_manager.activate": "表示(&A)" | "&Activate";
    WindowManagerClose "dialog.window_manager.close": "閉じる(&C)" | "&Close window";
    WindowManagerSave "dialog.window_manager.save": "上書き保存(&S)" | "&Save";

    // ---- 履歴とお気に入りの管理 ----
    MenuHistoryManage "menu.settings.history_manage":
        "履歴の管理(&H)..." | "Manage &history...";
    HistoryTitle "dialog.history.title":
        "履歴とお気に入りの管理" | "Manage history and favorites";
    HistorySearchHint "dialog.history.search_hint": "履歴を検索" | "Search history";
    HistoryTabFile "dialog.history.tab.file": "ファイル" | "Files";
    HistoryTabFolder "dialog.history.tab.folder": "フォルダー" | "Folders";
    HistoryTabExclude "dialog.history.tab.exclude": "除外リスト" | "Exclude list";
    HistoryTabFind "dialog.history.tab.find": "検索" | "Find";
    HistoryTabReplace "dialog.history.tab.replace": "置換" | "Replace";
    HistoryTabGrepFile "dialog.history.tab.grep_file": "Grepファイル" | "Grep files";
    HistoryTabGrepFolder "dialog.history.tab.grep_folder": "Grepフォルダー" | "Grep folders";
    HistoryTabGrepExcludeFile "dialog.history.tab.grep_exclude_file":
        "Grep除外ファイル" | "Grep excluded files";
    HistoryTabGrepExcludeFolder "dialog.history.tab.grep_exclude_folder":
        "Grep除外フォルダー" | "Grep excluded folders";
    HistoryColFavorite "dialog.history.col.favorite": "お気に入り" | "Favorite";
    HistoryColPath "dialog.history.col.path": "パス" | "Path";
    HistoryColEncoding "dialog.history.col.encoding": "文字コード" | "Encoding";
    HistoryColLine "dialog.history.col.line": "行" | "Line";
    HistoryColText "dialog.history.col.text": "文字列" | "Text";
    HistoryAddButton "dialog.history.add": "追加(&I)" | "&Add";
    HistoryClearLabel "dialog.history.clear_label": "削除" | "Delete";
    HistoryClearAll "dialog.history.clear_all": "すべて(&A)..." | "A&ll...";
    HistoryClearNotFavorite "dialog.history.clear_not_favorite":
        "お気に入り以外(&F)..." | "Except &favorites...";
    HistoryClearMissing "dialog.history.clear_missing": "存在しない項目(&N)..." | "&Missing...";
    HistoryClearSelected "dialog.history.clear_selected": "選択項目(&D)" | "&Selected";
    HistoryMenuEdit "dialog.history.menu.edit": "編集(&E)" | "&Edit";
    HistoryMenuAdd "dialog.history.menu.add": "追加(&I)" | "&Add";
    HistoryMenuAddExclude "dialog.history.menu.add_exclude":
        "除外リストに追加(&L)" | "Add to e&xclude list";
    HistoryMenuNotFavorite "dialog.history.menu.not_favorite":
        "お気に入り以外を削除(&F)" | "Delete except &favorites";
    HistoryMenuMissing "dialog.history.menu.missing":
        "存在しない項目を削除(&N)" | "Delete &missing items";
    HistoryMenuAll "dialog.history.menu.all": "すべて削除(&A)" | "Delete a&ll";
    HistoryMenuSelected "dialog.history.menu.selected":
        "選択項目を削除(&D)" | "Delete &selected";
    HistoryAddTitle "dialog.history.add_title": "追加" | "Add";
    HistoryAddPrompt "dialog.history.add_prompt":
        "追加する文字列を入力してください。" | "Enter the text to add.";
    HistoryEditTitle "dialog.history.edit_title": "編集" | "Edit";
    HistoryEditPrompt "dialog.history.edit_prompt":
        "編集する文字列を入力してください。" | "Enter the text to edit.";
    HistoryConfirmAll "dialog.history.confirm_all":
        "「%s」の履歴をすべて削除します。\nよろしいですか？"
        | "Delete all history in \"%s\"?";
    HistoryConfirmNotFavorite "dialog.history.confirm_not_favorite":
        "「%s」の履歴から、お気に入り以外を削除します。\nよろしいですか？"
        | "Delete everything in \"%s\" except favorites?";
    HistoryConfirmMissing "dialog.history.confirm_missing":
        "「%s」の履歴から、存在しない項目を削除します。\nよろしいですか？"
        | "Delete items in \"%s\" that no longer exist?";
    HistoryChecking "dialog.history.checking": "調べています…" | "Checking...";
    HistoryNothingMissing "dialog.history.nothing_missing":
        "存在しない項目はありませんでした。" | "No missing items.";
    HistoryRemoved "dialog.history.removed": "{0} 件を削除しました。" | "Deleted {0} item(s).";
    HistoryExcludeFull "dialog.history.exclude_full":
        "除外リストがいっぱいで追加できませんでした。"
        | "The exclude list is full, so the item was not added.";
    HistoryFavoriteFull "dialog.history.favorite_full":
        "お気に入りがいっぱいで、付けられませんでした。"
        | "The favorites list is full, so the mark was not added.";
    HistoryRefreshed "dialog.history.refreshed":
        "履歴(%s)が更新されたため、一覧を読み直しました。"
        | "History (%s) was updated, so the list was reloaded.";
    HistorySaveFailed "dialog.history.save_failed":
        "履歴ファイル「{0}」に書けませんでした: {1}" | "Could not write history file \"{0}\": {1}";
    SettingFileDropCloseOpen "settings.file.drop_close_open":
        "ファイルをドロップしたら、今のファイルを閉じて開く(&L)"
        | "&Close the current file when dropping a new one";
    SettingFileDecodeMimeHeader "settings.file.decode_mime_header":
        "MIME エンコードされたヘッダーをデコードする(&D)"
        | "Decode MIME &headers when opening";
    SettingFileWarnLarge "settings.file.warn_large":
        "大きいファイルを開くとき警告する(&T)" | "Warn when &opening a large file";
    SettingFileWarnLargeMb "settings.file.warn_large_mb": "MB" | "MB";
    SettingFileVistaDialog "settings.file.vista_dialog":
        "Vista スタイルのファイルダイアログを使う(&I)" | "Use &Vista-style file dialogs";
    SettingOverwriteFillSpace "settings.edit.overwrite_fill_space":
        "全角文字を半角で上書きするとき、空白で埋める(&W)"
        | "Fill &with a space when overwriting a full-width character with a half-width one";

    // ---- タイプ別設定一覧のダイアログ ----
    TypeListTitle "dialog.type_list.title": "タイプ別設定一覧" | "File type list";
    TypeListCaption "dialog.type_list.caption":
        "タイプを選んでください(&T)" | "Select a &type";
    TypeListChange "dialog.type_list.change": "設定を変更(&S)..." | "Change &settings...";
    TypeListTempApply "dialog.type_list.temp_apply": "一時的に適用(&R)" | "Apply tempo&rarily";
    TypeListCancel "dialog.type_list.cancel": "キャンセル(&X)" | "&Cancel";
    TypeListReset "dialog.type_list.reset": "初期化(&N)" | "R&eset";
    TypeListDuplicate "dialog.type_list.duplicate": "複製(&C)" | "&Duplicate";
    TypeListUp "dialog.type_list.up": "↑(&U)" | "Move &up";
    TypeListDown "dialog.type_list.down": "↓(&O)" | "&Move down";
    TypeListAdd "dialog.type_list.add": "追加(&A)" | "&Add";
    TypeListDelete "dialog.type_list.delete": "削除(&D)" | "De&lete";
    TypeListResetConfirm "dialog.type_list.reset_confirm":
        "「{0}」の設定を初期状態に戻します。よろしいですか"
        | "Reset the settings of \"{0}\" to their initial state?";
    TypeListDeleteConfirm "dialog.type_list.delete_confirm":
        "「{0}」を削除します。よろしいですか" | "Delete \"{0}\"?";
    TypeListDeleteBuiltinNote "dialog.type_list.delete_builtin_note":
        "\n(設定ファイルの enabled = false の行を消すと、元に戻せます)"
        | "\n(Removing the enabled = false line in the settings file restores it.)";
    TypeListNewName "dialog.type_list.new_name": "新しいタイプ {0}" | "New Type {0}";
    TypeListAssocMenu "dialog.type_list.assoc_menu":
        "右クリックメニューに追加(&M)" | "Add to the right-clic&k menu";
    TypeListAssocCandidate "dialog.type_list.assoc_candidate":
        "既定のアプリの候補に登録(&W)" | "Re&gister as a default app candidate";
    TypeListAssocOpenSettings "dialog.type_list.assoc_open_settings":
        "既定のアプリの設定を開く(&P)..." | "O&pen default apps settings...";
    TypeListImport "dialog.type_list.import": "インポート(&I)..." | "&Import...";
    TypeListExport "dialog.type_list.export": "エクスポート(&E)..." | "E&xport...";
    TypeListImportTitle "type_list.import_title": "タイプ別設定のインポート" | "Import file type settings";
    TypeListExportTitle "type_list.export_title": "タイプ別設定のエクスポート" | "Export file type settings";
    TypeListFileType "type_list.file_type": "タイプ別設定 (*.toml)" | "File type settings (*.toml)";
    // `{0}` はファイルのタイプの名前
    TypeListImportTarget "type_list.import_target": "「{0}」の読み込み先(&T)" | "Import \"{0}\" &to";
    TypeListImportAsNew "type_list.import_as_new": "新しいタイプとして追加" | "Add as a new type";
    // `{0}` は選んでいるタイプの名前
    TypeListImportOverwrite "type_list.import_overwrite": "「{0}」を上書き" | "Overwrite \"{0}\"";
    // `{0}` はファイル名
    TypeListImportMany "type_list.import_many":
        "{0} にはタイプが 2 つ以上あります。1 つだけのファイルを選んでください。"
        | "{0} contains more than one type. Choose a file with only one.";
    // `{0}` は除外したセット名の一覧
    TypeListImportSetsDropped "type_list.import_sets_dropped":
        "次の強調キーワードのセットは、中身がないか、数が上限に達しているため、外しました: {0}"
        | "These keyword sets were removed because they have no contents or the limit has been reached: {0}";
    AssocMenuName "assoc.menu_name": "烈風エディタで開く" | "Open with Reppuu Editor";
    AssocWriteFailed "assoc.write_failed":
        "関連付けを書けませんでした: {0}" | "Could not write the file association: {0}";
    AssocRemoveFailed "assoc.remove_failed":
        "関連付けを消せませんでした: {0}" | "Could not remove the file association: {0}";
    AssocOpenSettingsFailed "assoc.open_settings_failed":
        "既定のアプリの設定画面を開けませんでした: {0}"
        | "Could not open the default apps settings: {0}";

    // ---- タイプ別設定のダイアログ ----
    TypeTitle "dialog.type.title": "タイプ別設定 - {0}" | "File type settings - {0}";
    TypeOpenFile "dialog.type.open_file": "設定ファイルを開く(&O)" | "Open settin&gs file";
    TypeGroupLayout "dialog.type.group.layout": "レイアウト" | "Layout";
    TypeGroupIndent "dialog.type.group.indent": "インデント" | "Indent";
    TypeGroupDisplay "dialog.type.group.display": "表示" | "Display";
    TypeGroupEncoding "dialog.type.group.encoding":
        "既定の文字コード" | "Default encoding";
    TypeGroupOutline "dialog.type.group.outline":
        "アウトライン解析" | "Outline analysis";
    TypeGroupLineNumber "dialog.type.group.line_number": "行番号" | "Line numbers";
    TypeGroupSeparator "dialog.type.group.separator": "行番号の区切り" | "Line number separator";
    TypeGroupIme "dialog.type.group.ime": "起動時の IME" | "IME at startup";
    TypeGroupWindow "dialog.type.group.window": "ウィンドウ" | "Window";
    TypeGroupSmartIndent "dialog.type.group.smart_indent":
        "C/C++ インデントの詳細" | "C/C++ indent details";
    TypeGroupRegex "dialog.type.group.regex": "正規表現キーワード(&K)" | "Regex &keywords";
    TypePageScreen "dialog.type.page.screen": "スクリーン" | "Screen";
    TypePageWindow "dialog.type.page.window": "ウィンドウ" | "Window";
    TypePageBackground "dialog.type.page.background": "背景" | "Background";
    TypeGroupBackground "dialog.type.group.background": "背景画像" | "Background image";
    TypeBackgroundImage "type.background_image": "画像ファイル(&F)" | "Image &file";
    TypeBackgroundPosition "type.background_position": "表示位置(&P)" | "&Position";
    TypeBackgroundPositionTopLeft "type.background_position.top_left": "左上" | "Top left";
    TypeBackgroundPositionTop "type.background_position.top": "上" | "Top";
    TypeBackgroundPositionTopRight "type.background_position.top_right": "右上" | "Top right";
    TypeBackgroundPositionLeft "type.background_position.left": "左" | "Left";
    TypeBackgroundPositionCenter "type.background_position.center": "中央" | "Center";
    TypeBackgroundPositionRight "type.background_position.right": "右" | "Right";
    TypeBackgroundPositionBottomLeft "type.background_position.bottom_left":
        "左下" | "Bottom left";
    TypeBackgroundPositionBottom "type.background_position.bottom": "下" | "Bottom";
    TypeBackgroundPositionBottomRight "type.background_position.bottom_right":
        "右下" | "Bottom right";
    TypeBackgroundOffsetX "type.background_offset_x": "横のずらし(&X)" | "Offset &X";
    TypeBackgroundOffsetY "type.background_offset_y": "縦のずらし(&Y)" | "Offset &Y";
    TypeBackgroundRepeatX "type.background_repeat_x":
        "横に繰り返す(&H)" | "Repeat &horizontally";
    TypeBackgroundRepeatY "type.background_repeat_y": "縦に繰り返す(&V)" | "Repeat &vertically";
    TypeBackgroundScrollX "type.background_scroll_x":
        "横スクロールに合わせて動かす(&L)" | "Scro&ll horizontally with text";
    TypeBackgroundScrollY "type.background_scroll_y":
        "縦スクロールに合わせて動かす(&S)" | "&Scroll vertically with text";
    TypeBackgroundOpacity "type.background_opacity": "不透明度(&A)" | "Op&acity";
    TypeInvalidBackgroundImage "type.invalid.background_image":
        "背景画像のファイルが見つかりません。" | "The background image file was not found.";
    TypePageSupport "dialog.type.page.support": "支援" | "Assistance";
    TypePageRegex "dialog.type.page.regex": "正規表現キーワード" | "Regex keywords";
    TypeName "type.name": "タイプの名前(&N)" | "&Name";
    TypeNameEn "type.name_en": "英語での名前(&G)" | "&English name";
    TypeExtensions "type.extensions": "ファイル拡張子(&X)" | "File e&xtensions";
    TypeOutlineStandard "type.outline.standard": "標準ルール(&B)" | "&Standard rules";
    TypeOutlineRuleFile "type.outline.rule_file": "ルールファイル(&D)" | "&Rule file";
    TypeOutlineText "type.outline_method.text": "テキスト" | "Text";
    TypeOutlineWz "type.outline_method.wz": "WZ 階層付きテキスト" | "WZ hierarchical text";
    TypeOutlineCpp "type.outline_method.cpp": "C/C++" | "C/C++";
    TypeOutlineJava "type.outline_method.java": "Java" | "Java";
    TypeOutlinePython "type.outline_method.python": "Python" | "Python";
    TypeOutlineCobol "type.outline_method.cobol": "COBOL" | "COBOL";
    TypeOutlineVb "type.outline_method.vb": "Visual Basic" | "Visual Basic";
    TypeOutlinePlsql "type.outline_method.plsql": "PL/SQL" | "PL/SQL";
    TypeOutlinePerl "type.outline_method.perl": "Perl" | "Perl";
    TypeOutlineAsm "type.outline_method.asm": "アセンブラ" | "Assembler";
    TypeOutlineHtml "type.outline_method.html": "HTML" | "HTML";
    TypeOutlineTex "type.outline_method.tex": "TeX" | "TeX";
    TypeOutlineErlang "type.outline_method.erlang": "Erlang" | "Erlang";
    TypeColorRegex "type.color_regex": "正規表現キーワードを使用する(&R)" | "&Use regex keywords";
    TypeRegexEngineNote "dialog.type.regex_engine_note": "正規表現キーワードは、内蔵の正規表現で照らします(共通設定『検索』の正規表現ライブラリは使いません)。" | "Regex keywords always use the built-in regular expressions (the regex library in Common settings > Search is not used).";
    TypeRegexUrlNote "dialog.type.regex_url_note": "色指定で「URL」を選ぶと、当たった文字がクリッカブル URL になります(ダブルクリックで開きます)。" | "Choose \"URL\" as the color to make the matched text a clickable URL (double-click to open).";
    TypeRegexColumnPattern "type.regex.column_pattern": "正規表現" | "Regular expression";
    TypeRegexColumnColor "type.regex.column_color": "色指定" | "Color";
    TypeRegexPattern "type.regex.pattern": "正規表現(&N)" | "&Regular expression";
    TypeRegexColor "type.regex.color": "色指定(&C)" | "&Color";
    TypeRegexFirst "type.regex.first": "先頭(&T)" | "Move &to top";
    TypeRegexUp "type.regex.up": "上へ(&U)" | "&Move up";
    TypeRegexDown "type.regex.down": "下へ(&G)" | "Move &down";
    TypeRegexLast "type.regex.last": "最終(&B)" | "Move to &bottom";
    TypeRegexInsert "type.regex.insert": "挿入(&S)" | "&Insert";
    TypeRegexAppend "type.regex.append": "追加(&A)" | "&Add";
    TypeRegexUpdate "type.regex.update": "更新(&E)" | "U&pdate";
    TypeRegexDelete "type.regex.delete": "削除(&D)" | "De&lete";
    EditListImport "type.list.import": "インポート(&I)..." | "Imp&ort...";
    EditListExport "type.list.export": "エクスポート(&X)..." | "E&xport...";
    TypeRegexImportTitle "type.regex.import_title": "正規表現キーワードのインポート" | "Import regex keywords";
    TypeRegexExportTitle "type.regex.export_title": "正規表現キーワードのエクスポート" | "Export regex keywords";
    TypeRegexFileType "type.regex.file_type": "正規表現キーワード (*.toml)" | "Regex keywords (*.toml)";
    TypeKeywordHelpImportTitle "type.keyword_help.import_title": "キーワードヘルプのインポート" | "Import keyword help";
    TypeKeywordHelpExportTitle "type.keyword_help.export_title": "キーワードヘルプのエクスポート" | "Export keyword help";
    TypeKeywordHelpFileType "type.keyword_help.file_type": "キーワードヘルプの設定 (*.toml)" | "Keyword help settings (*.toml)";
    TypeColorImport "type.color.import": "インポート(&3)..." | "Import(&3)...";
    TypeColorExport "type.color.export": "エクスポート(&4)..." | "Export(&4)...";
    TypeColorImportTitle "type.color.import_title": "色のインポート" | "Import colors";
    TypeColorExportTitle "type.color.export_title": "色のエクスポート" | "Export colors";
    TypeColorFileType "type.color.file_type": "色の設定 (*.toml)" | "Color settings (*.toml)";
    TypeInvalidName "type.invalid.name":
        "設定の名前を入力してください。" | "Enter a name for the setting.";
    TypeInvalidExtensions "type.invalid.extensions":
        "ファイル拡張子を入力してください。" | "Enter the file extensions.";
    TypeInvalidRuleFile "type.invalid.rule_file":
        "ルールファイルを指定してください。" | "Specify the rule file.";
    TypeInvalidSeparatorChar "type.invalid.separator_char":
        "行番号区切りの文字は、半角の記号・英数字 1 文字で入力してください。"
        | "Enter one ASCII symbol or alphanumeric character for the line number delimiter.";
    TypeInvalidRegex "type.invalid.regex":
        "正規表現キーワードの書き方が正しくないか、正規表現が組めません。\n書き方: /パターン/k(大小を区別しないときは /パターン/ki、パターンに / があるときは m#パターン#k)"
        | "The regex keyword is invalid.\nWrite it as /pattern/k (/pattern/ki to ignore case, or m#pattern#k when the pattern contains /).";
    TypeRegexTooMany "type.invalid.regex_too_many":
        "正規表現キーワードは {0} 個までです。" | "Up to {0} regex keywords are allowed.";
    TypeWrapMode "type.wrap_mode": "折り返し(&W)" | "&Line wrap";
    TypeWrapModeNone "type.wrap_mode.none": "折り返さない" | "Don't wrap";
    TypeWrapModeColumn "type.wrap_mode.column": "指定桁で折り返す" | "Wrap at column";
    TypeWrapModeWindow "type.wrap_mode.window":
        "右端で折り返す" | "Wrap at window edge";
    TypeWrapColumn "type.wrap_column": "折り返し桁数(&R)" | "&Wrap column";
    TypeTabWidth "type.tab_width": "タブ幅(&T)" | "&Tab width";
    TypeInsertSpaces "type.insert_spaces": "タブの代わりに空白を入れる(&P)" | "Insert s&paces instead of tabs";
    TypeAutoIndent "type.auto_indent": "自動インデント(&U)" | "&Auto indent";
    TypeAutoIndentZenkaku "type.auto_indent_zenkaku_space":
        "全角空白も字下げとみなす(&Z)" | "Treat &full-width spaces as indent";
    TypeLineNumbers "type.show_line_numbers": "行番号(&L)" | "Line No.(&L)";
    TypeRuler "type.show_ruler": "ルーラー(&R)" | "Ruler(&R)";
    TypeShowSpace "type.show_space": "半角空白(&P)" | "ASCII Space(&P)";
    TypeShowZenkakuSpace "type.show_zenkaku_space": "日本語空白(&J)" | "Japanese Space(&J)";
    TypeShowTab "type.show_tab": "TAB記号(&K)" | "TAB Mark(&K)";
    TypeShowEol "type.show_eol": "改行記号(&V)" | "Newline Mark(&V)";
    TypeShowEof "type.show_eof": "EOF記号(&G)" | "EOF Mark(&G)";
    TypeCursorLineUnderline "type.cursor_line_underline":
        "カーソル行アンダーライン(&U)" | "Cursor Line Underline(&U)";
    TypeCursorLineBackground "type.cursor_line_background":
        "カーソル行の背景色(&B)" | "Cursor Line Background(&B)";
    TypeBracketHighlight "type.bracket_highlight":
        "対括弧の強調表示(&H)" | "Matching Bracket(&H)";
    TypeNewEncoding "type.new_encoding": "文字コード(&C)" | "&Encoding";
    TypeNewCodePage "type.new_code_page": "コードページ(&H)" | "Code page(&J)";
    TypePreferCesu8 "type.prefer_cesu8":
        "自動判別のとき CESU-8 を優先する(&U)" | "Prefer CESU-8 &when detecting";
    TypeNewBom "type.new_bom": "BOM を付ける(&B)" | "Add &BOM";
    TypeNewEol "type.new_eol": "改行コード(&E)" | "&Line ending";
    TypeConfirmMixedEol "type.confirm_mixed_eol":
        "保存時に改行コードの混在を警告する(&E)"
        | "Warn about &mixed line endings when saving";
    TypeGroupCsv "dialog.type.group.csv": "CSV" | "CSV";
    TypeGroupLineBreaking "dialog.type.group.line_breaking": "禁則処理" | "Line breaking";
    TypeWordWrap "type.word_wrap": "英文ワードラップ(&J)" | "Englis&h word wrap";
    TypeKinsokuHead "type.kinsoku_head": "行頭禁則(&H)" | "Don't start a line with";
    TypeKinsokuHeadChars "type.kinsoku_head_chars":
        "行頭禁則の文字" | "Characters not to start a line";
    TypeKinsokuTail "type.kinsoku_tail": "行末禁則(&M)" | "Don't end a line with";
    TypeKinsokuTailChars "type.kinsoku_tail_chars":
        "行末禁則の文字" | "Characters not to end a line";
    TypeHangPunctuation "type.hang_punctuation":
        "句読点ぶら下げ(&1)" | "Hang punctuation mar&ks";
    TypeHangEol "type.hang_eol": "改行ぶら下げ(&C)" | "Never wrap onl&y the line end";
    TypeHideHangingMargin "type.hide_hanging_margin":
        "ぶら下げの余白を取らない(&L)" | "Hide the hanging-mark &zone";
    TypeWrapIndent "type.wrap_indent": "折り返した行の字下げ(&2)" | "Ad&just wrapped lines";
    TypeWrapIndentNone "type.wrap_indent.none": "しない" | "None";
    TypeWrapIndentTab "type.wrap_indent.tab": "タブの後ろに合わせる" | "After the last tab";
    TypeWrapIndentLineStart "type.wrap_indent.line_start":
        "行頭の字下げに合わせる" | "Same as the line start";
    TypeLineNumberUnit "type.line_number_unit": "行番号の単位" | "Numbering";
    TypeLineNumberUnitLogical "type.line_number_unit.logical":
        "改行ごと(&W)" | "E&ach logical line";
    TypeLineNumberUnitRow "type.line_number_unit.row":
        "折り返した行ごと(&R)" | "Each &display row";
    TypeShowWrapMark "type.show_wrap_mark": "折り返し記号" | "Wrap mark";
    TypeUseTypeFont "type.use_type_font":
        "タイプ別のフォントを使う(&F)" | "Use a type-specific &font";
    TypeFontButton "type.type_font": "フォント(&T)..." | "Choose fon&t...";
    TypeCharSpacing "type.char_spacing": "文字の間隔(&A)" | "Character &spacing";
    TypeLineSpacing "type.line_spacing": "行の間隔(&G)" | "Line s&pacing";
    TypeTabMark "type.tab_mark": "TAB の表示(&P)" | "Tab mar&k";
    TypeTabMarkText "type.tab_mark.text": "文字" | "Text";
    TypeTabMarkShortArrow "type.tab_mark.short_arrow": "短い矢印" | "Short arrow";
    TypeTabMarkLongArrow "type.tab_mark.long_arrow": "長い矢印" | "Long arrow";
    TypeTabMarkString "type.tab_mark_text": "TAB 表示の文字(&Q)" | "Tab mark te&xt";
    TypeVerticalLines "type.vertical_lines": "指定桁縦線の桁(&K)" | "Ve&rtical line columns";
    TypeInvalidVerticalLines "type.invalid.vertical_lines":
        "指定桁縦線の桁の書き方が正しくありません。「5」「5(6,21)」をカンマで並べて書いてください(16 本まで、桁は 1〜10240)"
        | "The vertical line columns are not valid. Write numbers such as \"5\" or \"5(6,21)\" separated by commas (up to 16 lines, columns 1-10240)";
    TypeInvalidTabMarkText "type.invalid.tab_mark_text":
        "TAB 表示の文字は、半角の文字を 8 文字までで書いてください"
        | "Write the tab mark text with up to 8 half-width characters";
    TypeHeredoc "type.heredoc": "ヒアドキュメントの書き方(&R)" | "Here document style";
    TypeHeredocNone "type.heredoc.none": "なし" | "None";
    TypeHeredocPhp "type.heredoc.php": "PHP(<<<)" | "PHP (<<<)";
    TypeHeredocShell "type.heredoc.shell": "シェル・Perl(<<)" | "Shell and Perl (<<)";
    TypeGroupHeredoc "dialog.type.group.heredoc": "ヒアドキュメント" | "Here document";
    TypeGroupComplete "dialog.type.group.complete":
        "入力補完" | "Autocomplete";
    TypeSmartIndent "type.smart_indent": "スマートインデント(&S)" | "S&mart indent";
    TypeSmartIndentNone "type.smart_indent.none": "なし" | "None";
    TypeSmartIndentCpp "type.smart_indent.cpp": "C/C++" | "C/C++";
    TypeIndentChars "type.indent_chars":
        "ほかのインデント文字(&I)" | "&Other indent characters";
    TypeTrimOnNewline "type.trim_on_newline":
        "改行時に行末の空白を削除(&E)" | "Trim trailing spaces on line &break";
    TypeWordFile "type.word_file":
        "単語ファイル(&W)(相対パスは設定フォルダー基準)" | "&Word list file (relative to the settings folder)";
    TypeCompleteIgnoreCase "type.complete_ignore_case":
        "大小文字を区別しない(&I)" | "&Ignore case";
    TypeCompleteFromFile "type.complete_from_file":
        "候補: 編集中のファイル(&F)" | "Candidates: current &file";
    TypeCompleteKeywords "type.complete_keywords":
        "候補: 強調キーワード(&K)" | "Candidates: &keyword set";
    TypeLineNumberDigits "type.line_number_digits":
        "最小桁数(&L)" | "&Minimum digits";
    TypeLineNumberSeparator "type.line_number_separator":
        "行番号区切り" | "Line number delimiter";
    TypeLineNumberSeparatorNone "type.line_number_separator.none": "なし(&N)" | "&None";
    TypeLineNumberSeparatorLine "type.line_number_separator.line": "縦線(&V)" | "&Vertical line";
    TypeLineNumberSeparatorOptionChar "type.line_number_separator.char": "任意(&Y)" | "&Custom character";
    TypeLineNumberSeparatorCharLabel "type.line_number_separator_char":
        "半角 1 文字(&S)" | "C&haracter";
    TypeSmartIndentIgnoreStrings "type.smart_indent_ignore_strings":
        "文字列を無視する(&S)" | "Ignore characters in &strings";
    TypeSmartIndentIgnoreComments "type.smart_indent_ignore_comments":
        "コメントを無視する(&C)" | "Ignore &characters in comments";
    TypeSmartIndentSplitUndo "type.smart_indent_split_undo":
        "Undoバッファを分ける(&U)" | "&Undo separately from editing";
    TypeDetectIndentStyle "type.detect_indent_style":
        "ファイルを開くときにインデントスタイルを検出する(&V)"
        | "Detect the &indent style when opening a file";
    TypeImeSwitch "type.ime_switch": "IME の ON/OFF(&M)" | "IME on/&off";
    TypeImeSwitchAsIs "type.ime_switch.as_is": "そのまま" | "Leave as is";
    TypeImeSwitchOn "type.ime_switch.on": "常にON" | "Always on";
    TypeImeSwitchOff "type.ime_switch.off": "常にOFF" | "Always off";
    TypeImeState "type.ime_state": "入力モード(&D)" | "&Input mode";
    TypeImeStateDefault "type.ime_state.default": "標準設定" | "Default";
    TypeImeStateFull "type.ime_state.full": "全角" | "Full-width";
    TypeImeStateFullHira "type.ime_state.full_hira": "全角ひらがな" | "Full-width hiragana";
    TypeImeStateFullKata "type.ime_state.full_kata": "全角カタカナ" | "Full-width katakana";
    TypeImeStateNoConv "type.ime_state.no_conv": "無変換" | "No conversion";
    TypeDocIcon "type.doc_icon": "文書アイコンを使う(&I)" | "&Use document icon";
    TypeTsvMode "type.tsv_mode": "TSV/CSV モード(&F)" | "TS&V/CSV mode";
    TypeTsvModeNormal "type.tsv_mode.normal": "通常" | "Normal";
    TypeTsvModeTsv "type.tsv_mode.tsv": "TSV" | "TSV";
    TypeTsvModeCsv "type.tsv_mode.csv": "CSV" | "CSV";
    TypeCsvDelimiter "type.csv_delimiter": "区切り文字(&A)" | "&Delimiter";
    TypeCsvDelimiterAuto "type.csv_delimiter.auto": "自動判定" | "Auto";
    TypeCsvDelimiterComma "type.csv_delimiter.comma": "カンマ(,)" | "Comma (,)";
    TypeCsvDelimiterTab "type.csv_delimiter.tab": "タブ" | "Tab";
    TypeCsvDelimiterSemicolon "type.csv_delimiter.semicolon": "セミコロン(;)" | "Semicolon (;)";
    TypeCsvDelimiterBar "type.csv_delimiter.bar": "縦棒(|)" | "Vertical bar (|)";
    TypeCsvQuote "type.csv_quote": "囲み文字(&Q)" | "&Quote character";
    TypeCsvQuoteAuto "type.csv_quote.auto": "自動判定" | "Auto";
    TypeCsvQuoteDouble "type.csv_quote.double": "ダブルクォート(\")" | "Double quote (\")";
    TypeCsvQuoteSingle "type.csv_quote.single": "シングルクォート(')" | "Single quote (')";
    TypeCsvQuoteNone "type.csv_quote.none": "なし" | "None";
    TypeCsvColumnColors "type.csv_column_colors": "列ごとに色分けする(&K)" | "&Color each column";
    // ---- 正規表現キーワードの色指定の選択肢(色の項目の名前。色の一覧の名前と同じ) ----
    ColorComment "color.comment": "コメント" | "Comment";
    ColorSingleQuote "color.single_quote":
        "シングルクォート文字列" | "Single-quoted string";
    ColorDoubleQuote "color.double_quote":
        "ダブルクォート文字列" | "Double-quoted string";
    ColorNumber "color.number": "半角数値" | "Half-width number";
    ColorUrl "color.url": "URL" | "URL";
    ColorKeyword1 "color.keyword1": "強調キーワード1" | "Keyword highlight 1";
    ColorKeyword2 "color.keyword2": "強調キーワード2" | "Keyword highlight 2";
    ColorKeyword3 "color.keyword3": "強調キーワード3" | "Keyword highlight 3";
    ColorKeyword4 "color.keyword4": "強調キーワード4" | "Keyword highlight 4";
    ColorKeyword5 "color.keyword5": "強調キーワード5" | "Keyword highlight 5";
    ColorKeyword6 "color.keyword6": "強調キーワード6" | "Keyword highlight 6";
    ColorKeyword7 "color.keyword7": "強調キーワード7" | "Keyword highlight 7";
    ColorKeyword8 "color.keyword8": "強調キーワード8" | "Keyword highlight 8";
    ColorKeyword9 "color.keyword9": "強調キーワード9" | "Keyword highlight 9";
    ColorKeyword10 "color.keyword10": "強調キーワード10" | "Keyword highlight 10";
    ColorRegex1 "color.regex1": "正規表現キーワード1" | "Regex keyword 1";
    ColorRegex2 "color.regex2": "正規表現キーワード2" | "Regex keyword 2";
    ColorRegex3 "color.regex3": "正規表現キーワード3" | "Regex keyword 3";
    ColorRegex4 "color.regex4": "正規表現キーワード4" | "Regex keyword 4";
    ColorRegex5 "color.regex5": "正規表現キーワード5" | "Regex keyword 5";
    ColorRegex6 "color.regex6": "正規表現キーワード6" | "Regex keyword 6";
    ColorRegex7 "color.regex7": "正規表現キーワード7" | "Regex keyword 7";
    ColorRegex8 "color.regex8": "正規表現キーワード8" | "Regex keyword 8";
    ColorRegex9 "color.regex9": "正規表現キーワード9" | "Regex keyword 9";
    ColorRegex10 "color.regex10": "正規表現キーワード10" | "Regex keyword 10";
    ColorIf0 "color.if0": "#if 0 の範囲" | "#if 0 block";
    ColorHeredoc "color.heredoc": "ヒアドキュメント" | "Here document";
    TypeCsvHeader "type.csv_header": "先頭行を見出しにする(&Y)" | "&Use the first row as the header";

    // ---- タイプ別設定のカラーのページ ----
    TypePageColor "dialog.type.page.color": "カラー" | "Colors";
    TypeGroupColors "dialog.type.group.colors": "色指定(&L)" | "Colo&rs";
    TypeGroupKeywords "dialog.type.group.keywords": "強調キーワード" | "Keyword highlighting";
    TypeGroupComments "dialog.type.group.comments": "コメント" | "Comments";
    TypeGroupEscape "dialog.type.group.escape": "文字列エスケープ(&Q)" | "String esca&pe";
    TypeColorTheme "type.color.theme": "編集するテーマ(&H)" | "T&heme to edit";
    TypeColorThemeLight "type.color.theme.light": "ライト" | "Light";
    TypeColorThemeDark "type.color.theme.dark": "ダーク" | "Dark";
    TypeColorColumnName "type.color.column.name": "項目" | "Item";
    TypeColorColumnFg "type.color.column.fg": "文字色" | "Text";
    TypeColorColumnBg "type.color.column.bg": "背景色" | "Background";
    TypeColorToggle "type.color.toggle": "色分け・表示する(&D)" | "Color an&d show";
    TypeColorBold "type.color.bold": "太字(&B)" | "&Bold";
    TypeColorUnderline "type.color.underline": "下線(&U)" | "&Underline";
    TypeColorFgButton "type.color.fg_button": "文字色(&C)..." | "Te&xt color...";
    TypeColorBgButton "type.color.bg_button": "背景色(&K)..." | "B&ackground color...";
    TypeColorUnifyFg "type.color.unify_fg": "文字色を統一(&I)..." | "Unif&y text colors...";
    TypeColorUnifyBg "type.color.unify_bg": "背景色を統一(&V)..." | "Uni&fy background colors...";
    TypeColorUnifyTitleFg "dialog.color_unify.title_fg": "文字色を統一" | "Unify text colors";
    TypeColorUnifyTitleBg "dialog.color_unify.title_bg": "背景色を統一" | "Unify background colors";
    TypeColorUnifyPrompt "dialog.color_unify.prompt":
        "変更する色にチェックを付けてください(&C)"
        | "&Check the colors to change";
    TypeColorUnifyColor "dialog.color_unify.color": "統一後の色" | "Unified color";
    TypeColorUnifyFg1 "dialog.color_unify.fg": "文字色" | "Text";
    TypeColorUnifyBg1 "dialog.color_unify.bg": "背景色" | "Background";
    TypeColorUnifyCheckAll "dialog.color_unify.check_all": "すべてチェック(&A)" | "Check &all";
    TypeColorUnifyUncheckAll "dialog.color_unify.uncheck_all": "すべて解除(&N)" | "&Uncheck all";
    TypeKeywordFirst "type.keyword.first": "強調キーワード 1(&1)" | "Keyword set &1";
    TypeKeywordMore "type.keyword.more": "2～10(&2)..." | "Sets &2 to 10...";
    TypeKeywordCommon "type.keyword.common": "キーワードの共通設定(&S)..." | "Common key&word settings...";
    TypeKeywordNone "type.keyword.none": "(なし)" | "(None)";
    TypeKeywordPickTitle "dialog.keyword_pick.title":
        "強調キーワードのセット" | "Keyword highlight sets";
    // `{0}` は番号。アクセスキーは呼び出し側が番号の最後の桁に付ける
    TypeKeywordPickLabel "dialog.keyword_pick.label": "強調キーワード{0}" | "Keyword set {0}";
    TypeBlockStart1 "type.block_comment.start1": "ブロック型(&F)" | "Bloc&k comment";
    TypeBlockEnd1 "type.block_comment.end1": "～(&T)" | "to";
    TypeBlockStart2 "type.block_comment.start2": "ブロック型(&A)" | "Block comm&ent";
    TypeBlockEnd2 "type.block_comment.end2": "～(&Z)" | "to";
    TypeLineComment1 "type.line_comment.start1": "行型(&M)" | "&Line";
    TypeLineColumn1 "type.line_comment.column1": "桁(&P)" | "&Column";
    TypeLineComment2 "type.line_comment.start2": "行型(&E)" | "L&ine";
    TypeLineColumn2 "type.line_comment.column2": "桁(&X)" | "C&olumn";
    TypeLineComment3 "type.line_comment.start3": "行型(&G)" | "Li&ne";
    TypeLineColumn3 "type.line_comment.column3": "桁(&J)" | "Colu&mn";
    TypeEscapeC "type.string_escape.c": "C/C++ 風" | "C/C++ style";
    TypeEscapePlsql "type.string_escape.plsql": "PL/SQL 風" | "PL/SQL style";
    TypeEscapeHtml "type.string_escape.html": "HTML/XML 風" | "HTML/XML style";
    TypeEscapeCsharp "type.string_escape.csharp": "C# 風" | "C# style";
    TypeEscapePython "type.string_escape.python": "Python 風" | "Python style";
    TypeStringSingleLine "type.string_single_line": "行内のみ(&W)" | "&Single line only";
    TypeStringToEol "type.string_to_eol":
        "終了文字がない場合行末まで色分け(&N)" | "Color to end of line if &there is no closing mark";
    TypeInvalidBlockComment "type.invalid.block_comment":
        "ブロック型のコメントは、始まりと終わりの両方を入力するか、両方を空にしてください。"
        | "Enter both the start and the end of a block comment, or leave both empty.";
    TypeInvalidLineColumn "type.invalid.line_column":
        "行型のコメントの桁は {0}〜{1} の数字で入力してください。"
        | "Enter a column number between {0} and {1} for the line comment.";
    // ---- 色の一覧の項目の名前(色の項目の名前 `color.<名前>`) ----
    ColorText "color.text": "テキスト" | "Text";
    ColorCaret "color.caret": "カーソル" | "Cursor";
    ColorLineNumber "color.line_number": "行番号" | "Line numbers";
    ColorLineNumberBorder "color.line_number_border":
        "行番号(区切りの線)" | "Line numbers (separator)";
    ColorLineNumberModified "color.line_number_modified":
        "行番号(変更行)" | "Line numbers (modified lines)";
    ColorCompletion "color.completion": "補完ウィンドウ" | "Completion window";
    ColorCompletionBorder "color.completion_border": "補完ウィンドウの枠" | "Completion window border";
    ColorBookmark "color.bookmark": "ブックマーク" | "Bookmark";
    ColorDiffAdd "color.diff_add": "DIFF 差分表示(追加)" | "Diff (added)";
    ColorDiffChange "color.diff_change": "DIFF 差分表示(変更)" | "Diff (changed)";
    ColorDiffDelete "color.diff_delete": "DIFF 差分表示(削除)" | "Diff (deleted)";
    ColorRuler "color.ruler": "ルーラー" | "Ruler";
    ColorRulerCaret "color.ruler_caret": "ルーラー(カーソル位置)" | "Ruler (cursor position)";
    ColorStatusBar "color.status_bar": "ステータスバー" | "Status bar";
    ColorStatusBarBorder "color.status_bar_border": "ステータスバーの線" | "Status bar border";
    ColorScrollBar "color.scroll_bar": "スクロールバー" | "Scroll bar";
    ColorSelection "color.selection": "選択範囲" | "Selection";
    ColorSearch "color.search": "検索文字列" | "Search text";
    ColorSearch2 "color.search2": "検索文字列2" | "Search text 2";
    ColorSearch3 "color.search3": "検索文字列3" | "Search text 3";
    ColorSearch4 "color.search4": "検索文字列4" | "Search text 4";
    ColorSearch5 "color.search5": "検索文字列5" | "Search text 5";
    ColorSpace "color.space": "半角空白" | "Half-width space";
    ColorZenkakuSpace "color.zenkaku_space": "全角空白" | "Full-width space";
    ColorTab "color.tab": "タブ記号" | "Tab mark";
    ColorEol "color.eol": "改行記号" | "Line break mark";
    ColorEof "color.eof": "EOF記号" | "EOF mark";
    ColorMinimapView "color.minimap_view":
        "表示範囲(ミニマップ)" | "Visible range (minimap)";
    ColorWrapMark "color.wrap_mark": "折り返し記号" | "Wrap mark";
    ColorCaretImeOn "color.caret_ime_on": "カーソル(IME ON)" | "Cursor (IME on)";
    ColorCursorColumn "color.cursor_column": "カーソル位置縦線" | "Cursor column line";
    ColorEvenLine "color.even_line": "偶数行の背景色" | "Even line background";
    ColorControlCode "color.control_code": "コントロールコード" | "Control codes";
    ColorVerticalLine "color.vertical_line": "指定桁縦線" | "Vertical lines";
    ColorNoteLine "color.note_line": "ノート線" | "Note lines";
    ColorCursorLineUnderline "color.cursor_line_underline":
        "カーソル行の下線" | "Cursor line underline";
    ColorCursorLineBackground "color.cursor_line_background":
        "カーソル行の背景色" | "Cursor line background";
    ColorBracket "color.bracket": "対括弧の強調表示" | "Matching bracket highlight";
    ColorCsvColumn1 "color.csv_column1": "CSV の列の色1" | "CSV column color 1";
    ColorCsvColumn2 "color.csv_column2": "CSV の列の色2" | "CSV column color 2";
    ColorCsvColumn3 "color.csv_column3": "CSV の列の色3" | "CSV column color 3";
    ColorCsvColumn4 "color.csv_column4": "CSV の列の色4" | "CSV column color 4";
    ColorCsvColumn5 "color.csv_column5": "CSV の列の色5" | "CSV column color 5";
    ColorCsvColumn6 "color.csv_column6": "CSV の列の色6" | "CSV column color 6";
    ColorCsvColumn7 "color.csv_column7": "CSV の列の色7" | "CSV column color 7";
    ColorCsvColumn8 "color.csv_column8": "CSV の列の色8" | "CSV column color 8";
    ColorTableGrid "color.table_grid": "表形式の罫線" | "Table grid";
    ColorTableBand "color.table_band": "表形式の行番号・列番号" | "Table row and column headers";
    ColorTableHeader "color.table_header": "表形式の見出し行" | "Table header row";
    ColorTableCursor "color.table_cursor": "表形式のセルの枠" | "Table cell cursor";
    ColorPanel "color.panel": "パネル" | "Panel";
    ColorPanelBorder "color.panel_border": "パネルの線" | "Panel border";
    ColorField "color.field": "入力欄" | "Input field";
    ColorFieldDisabled "color.field_disabled": "入力欄(無効のとき)" | "Input field (disabled)";
    ColorControlBorder "color.control_border": "コントロールの枠" | "Control border";
    ColorControlBorderDisabled "color.control_border_disabled":
        "コントロールの枠(無効のとき)" | "Control border (disabled)";
    ColorFocusBorder "color.focus_border": "フォーカスの枠" | "Focus border";
    ColorButton "color.button": "ボタン" | "Button";
    ColorTextDisabled "color.text_disabled": "無効なコントロールの文字" | "Disabled text";
    ColorCheckMark "color.check_mark": "チェックの印" | "Check mark";
    ColorCheckMarkDisabled "color.check_mark_disabled":
        "チェックの印(無効のとき)" | "Check mark (disabled)";
    ColorToolbar "color.toolbar": "ツールバー" | "Toolbar";
    ColorToolbarBorder "color.toolbar_border": "ツールバーの線" | "Toolbar border";
    ColorToolbarIconDisabled "color.toolbar_icon_disabled":
        "ツールバーのアイコン(無効のとき)" | "Toolbar icon (disabled)";
    ColorToolbarHover "color.toolbar_hover":
        "ツールバー(マウスが乗ったとき)" | "Toolbar (hover)";
    ColorToolbarPressed "color.toolbar_pressed": "ツールバー(押したとき)" | "Toolbar (pressed)";
    ColorToolbarSeparator "color.toolbar_separator": "ツールバーの区切り" | "Toolbar separator";
    ColorTabBar "color.tab_bar": "タブバー" | "Tab bar";
    ColorTabHover "color.tab_hover": "タブ(マウスが乗ったとき)" | "Tab (hover)";
    ColorTabCurrent "color.tab_current": "今のタブ" | "Current tab";
    ColorTabSeparator "color.tab_separator": "タブの区切り" | "Tab separator";
    ColorTabCloseHover "color.tab_close_hover":
        "タブの閉じるボタン(マウスが乗ったとき)" | "Tab close button (hover)";
    ColorTabDropMark "color.tab_drop_mark": "タブの移動先の印" | "Tab drop mark";
    ColorMenu "color.menu": "メニュー" | "Menu";
    ColorMenuSelected "color.menu_selected": "メニュー(選択)" | "Menu (selected)";
    ColorMenuDisabled "color.menu_disabled": "メニュー(無効な項目)" | "Menu (disabled)";
    ColorMenuSeparator "color.menu_separator": "メニューの区切り" | "Menu separator";
    ColorDialog "color.dialog": "ダイアログ" | "Dialog";
    ColorDialogField "color.dialog_field": "ダイアログの入力欄・一覧" | "Dialog field and list";
    ColorDialogBorder "color.dialog_border": "ダイアログの枠" | "Dialog border";
    ColorDialogDisabled "color.dialog_disabled":
        "ダイアログ(無効なコントロール)" | "Dialog (disabled)";
    ColorListSelected "color.list_selected": "一覧の選んだ項目" | "List selection";

    // ---- 共通設定の強調キーワードのページ ----
    PageKeywords "dialog.settings.page.keywords": "強調キーワード" | "Keyword highlight";
    GroupKeywords "dialog.group.keywords": "強調キーワード(&K)" | "&Keyword highlighting";
    KwSetLabel "keywords.set_label": "セット名(&N)" | "&Name";
    KwChange "keywords.change": "名前を変更(&H)" | "&Rename";
    KwAddSet "keywords.add_set": "セットを追加(&M)..." | "Add &set...";
    KwRemoveSet "keywords.remove_set": "セットを削除(&R)..." | "Remo&ve set...";
    KwAddWord "keywords.add_word": "追加(&A)..." | "&Add...";
    KwEditWord "keywords.edit_word": "編集(&E)..." | "&Edit...";
    KwDeleteWord "keywords.delete_word": "削除(&D)" | "De&lete";
    KwTidy "keywords.tidy": "整理(&O)" | "&Tidy up";
    KwCase "keywords.case": "大文字と小文字を区別する(&C)" | "Match &case";
    KwCount "keywords.count":
        "(最大 {max} 文字・登録数 {count} / {limit} 個)"
        | "(Max {max} characters; {count} of {limit} registered)";
    KwRemoveSetConfirm "keywords.remove_set_confirm":
        "セット「{name}」を削除します。このセットを使っているタイプからも外します。よろしいですか"
        | "Delete the set \"{name}\"? It is also removed from the types that use it.";
    KwTidyResult "keywords.tidy_result":
        "使えないキーワードを {count} 語削除しました。"
        | "Removed {count} unusable keyword(s).";
    KwAddSetTitle "keywords.add_set_title": "セットの追加" | "Add keyword set";
    KwRenameSetTitle "keywords.rename_set_title": "セット名の変更" | "Rename keyword set";
    KwSetNamePrompt "keywords.set_name_prompt":
        "セット名を入力してください。" | "Enter a set name.";
    KwAddWordTitle "keywords.add_word_title": "キーワードの追加" | "Add keyword";
    KwEditWordTitle "keywords.edit_word_title": "キーワードの編集" | "Edit keyword";
    KwWordPrompt "keywords.word_prompt":
        "キーワードを入力してください。" | "Enter a keyword.";
    KwEmptyWord "keywords.empty_word": "キーワードを入力してください。" | "Enter a keyword.";
    KwSpaceInWord "keywords.space_in_word":
        "キーワードに空白は使えません。" | "A keyword cannot contain spaces.";
    KwWordTooLong "keywords.word_too_long":
        "キーワードは {max} 文字までです。" | "A keyword can be up to {max} characters.";
    KwDuplicateWord "keywords.duplicate_word":
        "同じキーワードが既にあります。" | "The keyword is already registered.";
    KwWordsFull "keywords.words_full":
        "登録できるキーワード数が上限({max} 個)に達しています。"
        | "The keyword limit ({max}) has been reached.";
    KwEmptyName "keywords.empty_name": "セット名を入力してください。" | "Enter the set name.";
    KwNameTooLong "keywords.name_too_long":
        "セット名は {max} 文字までです。" | "A set name can be up to {max} characters.";
    KwDuplicateName "keywords.duplicate_name":
        "同じ名前のセットが既にあります。" | "A set with the same name already exists.";
    KwSetsFull "keywords.sets_full":
        "セットは {max} 個までしか登録できません。"
        | "Up to {max} sets can be registered.";
    KwImport "keywords.import": "インポート(&I)..." | "&Import...";
    KwExport "keywords.export": "エクスポート(&X)..." | "E&xport...";
    KwImportTitle "keywords.import_title": "強調キーワードのインポート" | "Import keywords";
    KwExportTitle "keywords.export_title": "強調キーワードのエクスポート" | "Export keywords";
    KwFileType "keywords.file_type": "強調キーワード (*.kwd;*.txt)" | "Keywords (*.kwd;*.txt)";
    KwImportResult "keywords.import_result":
        "{added} 語を追加しました。使わなかった語は {skipped} 語です(すでにある語・空白を含む語・上限を超えた語)。"
        | "Added {added} keyword(s). {skipped} keyword(s) were not used (already registered, containing spaces, or over the limit).";

    // ---- 表示(V)メニューの CSV の項目 ----
    MenuCsvDelimiterSub "menu.settings.csv_delimiter_sub": "CSV の区切り文字(&D)" | "CSV &delimiter";
    MenuCsvQuoteSub "menu.settings.csv_quote_sub": "CSV の囲み文字(&Q)" | "CSV &quote";
    MenuCsvAuto "menu.settings.csv_auto": "自動判定(&A)" | "&Auto";
    // 判定結果の文字名を添える。`{0}` は文字名(`CsvName…`)
    MenuCsvAutoWith "menu.settings.csv_auto_with": "自動判定({0})(&A)" | "&Auto ({0})";
    MenuCsvComma "menu.settings.csv_comma": "カンマ(,)(&C)" | "&Comma (,)";
    MenuCsvTab "menu.settings.csv_tab": "タブ(&T)" | "&Tab";
    MenuCsvSemicolon "menu.settings.csv_semicolon": "セミコロン(;)(&S)" | "&Semicolon (;)";
    MenuCsvBar "menu.settings.csv_bar": "縦棒(|)(&B)" | "Vertical &bar (|)";
    MenuCsvDouble "menu.settings.csv_double": "ダブルクォート(\")(&D)" | "&Double quote (\")";
    MenuCsvSingle "menu.settings.csv_single": "シングルクォート(')(&S)" | "&Single quote (')";
    MenuCsvNone "menu.settings.csv_none": "なし(&N)" | "&None";
    // ---- 表示(V)メニューの表の項目と、ステータスバー ----
    MenuTableView "menu.settings.table_view": "表として表示(&A)" | "T&able view";
    MenuTableHeader "menu.settings.table_header": "見出し行を固定(&H)" | "Freeze &header row";
    TableCaretPosition "status.table_caret": "{0} 行、{1} 列" | "Row {0}, Col {1}";
    TableNeedsQuote "status.table_needs_quote":
        "囲み文字が「なし」なので、区切り文字・改行を含む値は書けません"
        | "Values containing delimiters or line breaks cannot be written when Quote is None";
    TableUncounted "status.table_uncounted":
        "まだ表を数えています。数え終えてから確定してください"
        | "The table is still being counted. Confirm after it is done.";
    TableTooManyColumns "status.table_too_many_columns":
        "列の数の上限(16,384)を超えるので、書けません"
        | "Cannot write: the column limit (16,384) would be exceeded";
    TableUncountedOp "status.table_uncounted_op":
        "まだ表を数えています。数え終えてから操作してください"
        | "The table is still being counted. Try again after it is done.";
    TableCopyTooBig "status.table_copy_too_big":
        "範囲が大きすぎて、コピーできません"
        | "The range is too large to copy";
    TableEditing "status.table_editing":
        "表を書き換え中 {0} 行" | "Updating table ({0} rows)";
    TableFiltering "status.table_filtering": "絞り込み中 {0} 行" | "Filtering ({0} rows)";
    TableFiltered "status.table_filtered":
        "{0} 件のうち {1} 件を表示しています" | "Showing {1} of {0} records";
    // ---- 列の絞り込みのダイアログ ----
    TableFilterTitle "table_filter.title": "列の絞り込み: {0}" | "Filter Column: {0}";
    TableFilterColumn "table_filter.column": "{0} 列目" | "Column {0}";
    TableFilterColumnHeader "table_filter.column_header": "{0} 列目({1})" | "Column {0} ({1})";
    TableFilterSortAsc "table_filter.sort_asc": "昇順に並べ替え(&A)" | "Sort &ascending";
    TableFilterSortDesc "table_filter.sort_desc": "降順に並べ替え(&D)" | "Sort &descending";
    TableFilterByValues "table_filter.by_values": "値を選ぶ(&V)" | "Select &values";
    TableFilterSearch "table_filter.search": "検索(&S):" | "&Search:";
    TableFilterSelectAll "table_filter.select_all": "(すべて選択)" | "(Select all)";
    TableFilterBlank "table_filter.blank": "(空白)" | "(Blanks)";
    TableFilterCollecting "table_filter.collecting":
        "値を集めています..." | "Collecting values...";
    TableFilterTooMany "table_filter.too_many":
        "値が多いので、先の {0} 個だけを出しています。"
        | "Too many values; showing the first {0}.";
    TableFilterByCondition "table_filter.by_condition":
        "比べ方で選ぶ(&M)" | "&Match a condition";
    TableFilterOpEquals "table_filter.op_equals": "等しい" | "Equals";
    TableFilterOpNotEquals "table_filter.op_not_equals": "等しくない" | "Does not equal";
    TableFilterOpContains "table_filter.op_contains": "含む" | "Contains";
    TableFilterOpNotContains "table_filter.op_not_contains": "含まない" | "Does not contain";
    TableFilterOpBegins "table_filter.op_begins": "で始まる" | "Begins with";
    TableFilterOpEnds "table_filter.op_ends": "で終わる" | "Ends with";
    TableFilterOpGreater "table_filter.op_greater": "より大きい" | "Is greater than";
    TableFilterOpGreaterEq "table_filter.op_greater_eq":
        "以上" | "Is greater than or equal to";
    TableFilterOpLess "table_filter.op_less": "より小さい" | "Is less than";
    TableFilterOpLessEq "table_filter.op_less_eq": "以下" | "Is less than or equal to";
    TableFilterClear "table_filter.clear":
        "この列の絞り込みを解除(&C)" | "&Clear filter from this column";
    // ---- 編集(E)メニューおよび表の右クリックメニューの絞り込み項目 ----
    MenuTableFilter "menu.edit.table_filter": "絞り込み(&F)" | "&Filter";
    MenuTableFilterColumn "menu.edit.table_filter_column":
        "列の絞り込み(&C)..." | "Filter this &column...";
    MenuTableFilterByValue "menu.edit.table_filter_by_value":
        "選んだセルの値で絞り込み(&V)" | "Filter by selected cell &value";
    MenuTableFilterClear "menu.edit.table_filter_clear":
        "絞り込みを解除(&L)" | "Remove fi&lter";
    MenuTableFilterReapply "menu.edit.table_filter_reapply":
        "絞り込みを再適用(&R)" | "&Reapply filter";
    MenuContextTableFilterColumn "menu.context.table_filter_column":
        "列の絞り込み(&O)..." | "Filter this c&olumn...";
    MenuContextTableFilterClear "menu.context.table_filter_clear":
        "絞り込みを解除(&M)" | "Re&move filter";
    // ---- 編集(E)メニューの表の行と列、表の右クリックのメニュー ----
    MenuTableSub "menu.edit.table_sub": "表の行と列(&M)" | "Table rows and colu&mns";

    MenuReconvert "menu.edit.reconvert": "再変換(&R)" | "&Reconvert (IME)";

    // ---- 移動(G) のカーソル移動・範囲選択移動・矩形選択移動 ----
    MenuMoveUp2 "menu.edit.move_up2":
        "2 行上へ(&U)" | "&Up 2 lines";
    MenuMoveDown2 "menu.edit.move_down2":
        "2 行下へ(&D)" | "&Down 2 lines";
    MenuMoveWordLeft "menu.edit.move_word_left":
        "単語の左端へ(&L)" | "Word &left";
    MenuMoveWordRight "menu.edit.move_word_right":
        "単語の右端へ(&R)" | "Word &right";
    MenuParaPrev "menu.edit.para_prev": "前の段落へ(&A)" | "Previous p&aragraph";
    MenuParaNext "menu.edit.para_next": "次の段落へ(&G)" | "Next para&graph";
    MenuMoveLineHead "menu.edit.move_line_head":
        "行頭へ(&S)" | "Line &start";
    MenuMoveLineEnd "menu.edit.move_line_end":
        "行末へ(&E)" | "Line &end";
    MenuPageUp "menu.edit.page_up": "1 ページ上へ(&P)" | "&Page up";
    MenuPageDown "menu.edit.page_down": "1 ページ下へ(&N)" | "Page dow&n";
    MenuDocStart "menu.edit.doc_start": "ファイルの先頭へ(&T)" | "&Top of file";
    MenuDocEnd "menu.edit.doc_end": "ファイルの末尾へ(&B)" | "&Bottom of file";
    MenuCenterLine "menu.edit.center_line":
        "カーソル行を中央へ(&C)" | "&Center current line";
    MenuFuncMarkNext "menu.edit.func_mark_next":
        "アウトラインの次の項目へ(&U)" | "Next o&utline item";
    MenuFuncMarkPrev "menu.edit.func_mark_prev":
        "アウトラインの前の項目へ(&I)" | "Previous outl&ine item";
    MenuModifiedNext "menu.edit.modified_next": "次の変更行へ(&N)" | "&Next change";
    MenuModifiedPrev "menu.edit.modified_prev": "前の変更行へ(&P)" | "&Previous change";

    MenuSelectSub "menu.edit.select_sub": "選択しながら移動(&H)" | "Select w&hile moving";
    MenuBeginSelect "menu.edit.begin_select": "範囲選択モード(&M)" | "Selection &mode";
    MenuSelModifiedNext "menu.edit.sel_modified_next":
        "次の変更行へ(&X)" | "Ne&xt change";
    MenuSelModifiedPrev "menu.edit.sel_modified_prev":
        "前の変更行へ(&V)" | "Pre&vious change";

    MenuBoxSelectSub "menu.edit.box_select_sub": "矩形で選択しながら移動(&X)" | "Bo&x select while moving";
    MenuBeginBox "menu.edit.begin_box": "矩形選択モード(&M)" | "Box selection &mode";
    MenuBoxLogicalHead "menu.edit.box_logical_head":
        "折り返す前の行頭へ(&O)" | "Start &of unwrapped line";

    // ステータスバーの選択のロックの表示
    StatusSearchingWords "status.searching_words": "単語を探しています" | "Searching words";
    StatusSelecting "status.selecting": "範囲選択" | "Selecting";
    StatusBoxSelecting "status.box_selecting": "矩形選択" | "Box Selecting";
    // タイトル書式でファイルの更新日時を取得できない場合の文言
    TitleNotSaved "title.not_saved": "(保存されていません)" | "(not saved)";
    // ステータスバーの選択のサイズの欄
    StatusSelectionChars "status.selection_chars":
        "選択 {0}行 {1}文字" | "Sel {0} lines {1} chars";
    StatusSelectionBytes "status.selection_bytes":
        "選択 {0}行 {1}バイト" | "Sel {0} lines {1} bytes";
    StatusBoxSize "status.box_size": "矩形 {0}行 × {1}桁" | "Box {0} lines x {1} cols";
    // 複数カーソル: ステータスバーの選択欄、上限到達・一致なしの通知
    StatusCursors "status.cursors": "カーソル {0}個" | "{0} cursors";
    StatusCursorLimit "status.cursor_limit": "カーソルは {0} 個までです" | "Up to {0} cursors";
    StatusNoMoreMatches "status.no_more_matches":
        "ほかに同じ文字はありません" | "No more matches";

    // ---- 編集(E) の項目 ----
    MenuCopyCrlf "menu.edit.copy_crlf": "改行を CRLF にしてコピー(&C)" | "Copy with &CRLF";
    MenuCopyWrapBreaks "menu.edit.copy_wrap_breaks":
        "折り返し位置で改行してコピー(&W)" | "Copy with &wrap breaks";
    MenuBackspace "menu.edit.backspace": "カーソルの前を削除(&B)" | "&Backspace";
    MenuInsertSub "menu.edit.insert_sub": "挿入(&I)" | "&Insert";
    MenuInsertDate "menu.edit.insert_date": "日付(&D)" | "&Date";
    MenuInsertTime "menu.edit.insert_time": "時刻(&T)" | "&Time";
    MenuInsertCtrlCode "menu.edit.insert_ctrl_code":
        "コントロールコード(&C)..." | "&Control code...";
    MenuInsertRecentFiles "menu.edit.insert_recent_files":
        "最近使ったファイルの一覧(&F)" | "Recent &files list";
    MenuInsertRecentFolders "menu.edit.insert_recent_folders":
        "最近使ったフォルダーの一覧(&O)" | "Recent f&olders list";
    MenuTrimLeft "menu.edit.trim_left":
        "先頭の空白を削除(&L)" | "Trim &leading whitespace";
    MenuTrimRight "menu.edit.trim_right":
        "末尾の空白を削除(&R)" | "Trim t&railing whitespace";
    MenuSortAsc "menu.edit.sort_asc":
        "昇順に並べ替え(&A)" | "Sort &ascending";
    MenuSortDesc "menu.edit.sort_desc":
        "降順に並べ替え(&E)" | "Sort d&escending";
    MenuUniq "menu.edit.uniq":
        "続いた重複行を削除(&R)" | "&Remove consecutive duplicates";
    MenuSelectWord "menu.edit.select_word": "単語を選択(&W)" | "Select &word";
    MenuSelectNextMatch "menu.edit.select_next_match":
        "同じ文字を次も選択(&H)" | "Also select next matc&h";
    MenuCursorsAtLineEnds "menu.edit.cursors_at_line_ends":
        "各行の行末にカーソルを置く(&K)" | "Ma&ke cursors at line ends";
    MenuWordCut "menu.edit.word_cut": "単語を切り取り(&T)" | "Cu&t word";
    MenuWordDelete "menu.edit.word_delete": "単語を削除(&D)" | "&Delete word";
    MenuHeadCut "menu.edit.head_cut":
        "行頭まで切り取り(&G)" | "Cut to line be&ginning";
    MenuEndCut "menu.edit.end_cut":
        "行末まで切り取り(&U)" | "C&ut to line end";
    MenuHeadDelete "menu.edit.head_delete":
        "行頭まで削除(&B)" | "Delete to line &beginning";
    MenuEndDelete "menu.edit.end_delete":
        "行末まで削除(&N)" | "Delete to line e&nd";
    MenuRowCut "menu.edit.row_cut": "行を切り取り(&C)" | "&Cut line";
    MenuRowDelete "menu.edit.row_delete": "行を削除(&L)" | "Delete &line";
    MenuRowDuplicate "menu.edit.row_duplicate":
        "行を複製(&D)" | "&Duplicate line";
    MenuLineUp "menu.edit.line_up": "行を上へ移動(&U)" | "Move line &up";
    MenuLineDown "menu.edit.line_down": "行を下へ移動(&W)" | "Move line do&wn";
    MenuCopyLines "menu.edit.copy_lines": "選択した行をコピー(&L)" | "Copy selected &lines";
    MenuCopyQuoted "menu.edit.copy_quoted":
        "引用符を付けてコピー(&Q)" | "Copy &quoted";
    MenuCopyNumbered "menu.edit.copy_numbered":
        "行番号を付けてコピー(&N)" | "Copy with line &numbers";
    MenuCopyHtml "menu.edit.copy_html":
        "色付きの HTML でコピー(&H)" | "Copy as colored &HTML";
    MenuCopyHtmlNumbered "menu.edit.copy_html_numbered":
        "行番号と色付きの HTML でコピー(&M)" | "Copy as colored HTML with line nu&mbers";
    MenuCopyThisName "menu.edit.copy_this_name":
        "ファイル名をコピー(&F)" | "Copy &file name";
    MenuCopyThisPath "menu.edit.copy_this_path":
        "パスをコピー(&P)" | "Copy &path";
    MenuCopyThisPathPos "menu.edit.copy_this_path_pos":
        "パスとカーソル位置をコピー(&O)"
        | "Copy path and p&osition";
    MenuContextCopyCrlf "menu.context.copy_crlf": "改行を CRLF にしてコピー(&Y)" | "Cop&y with CRLF";
    MenuContextCopyPath "menu.context.copy_path": "パスをコピー(&H)" | "Copy pat&h";
    MenuContextTagJump "menu.context.tag_jump": "タグジャンプ(&G)" | "Ta&g jump";
    MenuContextTagJumpBack "menu.context.tag_jump_back":
        "タグジャンプから戻る(&B)" | "Tag jump &back";
    MenuConvLower "menu.convert.lower": "小文字に(&L)" | "&Lowercase";
    MenuConvUpper "menu.convert.upper": "大文字に(&U)" | "&Uppercase";
    MenuConvToHalf "menu.convert.to_half": "全角を半角に(&F)" | "&Full width to half width";
    MenuConvToKata "menu.convert.to_kata":
        "全角カタカナに(&K)" | "To full-width &katakana";
    MenuConvToHira "menu.convert.to_hira":
        "全角ひらがなに(&H)" | "To full-width &hiragana";
    MenuConvZenAlnum "menu.convert.zen_alnum":
        "英数字を半角に(&A)" | "&Alphanumerics to half width";
    MenuConvHanAlnum "menu.convert.han_alnum":
        "英数字を全角に(&N)" | "Alpha&numerics to full width";
    MenuConvZenKata "menu.convert.zen_kata":
        "カタカナを半角に(&T)" | "Ka&takana to half width";
    MenuConvHanKataToKata "menu.convert.han_kata_to_kata":
        "半角カタカナを全角カタカナに(&W)" | "Half-width katakana to full &width";
    MenuConvHanKataToHira "menu.convert.han_kata_to_hira":
        "半角カタカナを全角ひらがなに(&I)" | "Half-width katakana to h&iragana";
    MenuConvTabsToSpaces "menu.convert.tabs_to_spaces": "タブを空白に(&A)" | "Convert t&abs to spaces";
    MenuConvSpacesToTabs "menu.convert.spaces_to_tabs": "空白をタブに(&C)" | "&Convert spaces to tabs";
    MenuCodeSub "menu.convert.code_sub": "文字コード変換(&C)" | "&Code conversion";
    MenuCodeAuto "menu.convert.code_auto":
        "自動判別して SJIS に(&A)" | "&Auto-detect to SJIS";
    MenuCodeMail "menu.convert.code_mail":
        "メールの JIS を SJIS に(&M)" | "&Mail (JIS) to SJIS";
    MenuCodeEuc "menu.convert.code_euc": "EUC を SJIS に(&E)" | "&EUC to SJIS";
    MenuCodeUtf16 "menu.convert.code_utf16": "UTF-16 を SJIS に(&U)" | "&UTF-16 to SJIS";
    MenuCodeUtf16Be "menu.convert.code_utf16be":
        "UTF-16BE を SJIS に(&B)" | "UTF-16&BE to SJIS";
    MenuCodeUtf8 "menu.convert.code_utf8": "UTF-8 を SJIS に(&8)" | "UTF-&8 to SJIS";
    MenuCodeUtf7 "menu.convert.code_utf7": "UTF-7 を SJIS に(&7)" | "UTF-&7 to SJIS";
    MenuCodeToJis "menu.convert.code_to_jis": "SJIS を JIS に(&J)" | "SJIS to &JIS";
    MenuCodeToEuc "menu.convert.code_to_euc": "SJIS を EUC に(&C)" | "SJIS to EU&C";
    MenuCodeToUtf8 "menu.convert.code_to_utf8":
        "SJIS を UTF-8 に(&T)" | "SJIS to U&TF-8";
    MenuCodeToUtf7 "menu.convert.code_to_utf7":
        "SJIS を UTF-7 に(&O)" | "SJIS t&o UTF-7";
    MenuCodeBase64 "menu.convert.code_base64":
        "Base64 をデコードして保存(&D)..." | "&Decode Base64 and save...";
    MenuCodeUu "menu.convert.code_uu": "uudecode して保存(&V)..." | "Uudecode and sa&ve...";
    MenuTableInsertRows "menu.edit.table_insert_rows": "行の挿入(&I)" | "&Insert rows";
    MenuTableDeleteRows "menu.edit.table_delete_rows": "行の削除(&W)" | "Delete ro&ws";
    MenuTableInsertCols "menu.edit.table_insert_cols": "列の挿入(&N)" | "I&nsert columns";
    MenuTableDeleteCols "menu.edit.table_delete_cols": "列の削除(&E)" | "D&elete columns";
    MenuTableFit "menu.edit.table_fit": "列幅の自動調整(&F)" | "Auto&fit column width";
    MenuClearContents "menu.edit.clear_contents": "値を消す(&L)" | "C&lear contents";
    MenuTableSortFilterSub "menu.edit.table_sort_filter_sub":
        "表の並べ替えと絞り込み(&F)" | "Table sort and &filter";
    MenuTableSortAsc "menu.edit.table_sort_asc": "昇順に並べ替え(&A)" | "Sort &ascending";
    MenuTableSortDesc "menu.edit.table_sort_desc": "降順に並べ替え(&D)" | "Sort &descending";
    MenuContextTableSortAsc "menu.context.table_sort_asc": "昇順に並べ替え(&S)" | "&Sort ascending";
    CsvNameComma "csv.name.comma": "カンマ" | "Comma";
    CsvNameTab "csv.name.tab": "タブ" | "Tab";
    CsvNameSemicolon "csv.name.semicolon": "セミコロン" | "Semicolon";
    CsvNameBar "csv.name.bar": "縦棒" | "Vertical Bar";
    CsvNameDouble "csv.name.double": "ダブルクォート" | "Double Quote";
    CsvNameSingle "csv.name.single": "シングルクォート" | "Single Quote";
    CsvNameNone "csv.name.none": "なし" | "None";

    // ---- ツール(T)メニューの項目(タイプ別設定一覧・タイプ別設定) ----
    MenuTypeList "menu.settings.type_list":
        "タイプ別設定一覧(&L)..." | "File type &list...";
    MenuTypeSettings "menu.settings.type_settings":
        "タイプ別設定(&Y)..." | "File t&ype settings...";

    // ---- プロファイル ----
    MenuProfileManager "menu.settings.profile_manager":
        "プロファイルマネージャ(&P)..." | "&Profile manager...";
    ProfileTitle "dialog.profile.title": "プロファイルマネージャ" | "Profile manager";
    ProfileCaption "dialog.profile.caption": "プロファイル(&P):" | "&Profiles:";
    ProfileLaunch "dialog.profile.launch": "起動(&L)" | "&Launch";
    ProfileClose "dialog.profile.close": "閉じる" | "Close";
    ProfileNew "dialog.profile.new": "新規作成(&N)..." | "&New...";
    ProfileRename "dialog.profile.rename": "名前の変更(&R)..." | "&Rename...";
    ProfileDelete "dialog.profile.delete": "削除(&D)" | "&Delete";
    ProfileSetDefault "dialog.profile.set_default":
        "起動時の既定にする(&S)" | "&Set as startup default";
    ProfileUnsetDefault "dialog.profile.unset_default":
        "既定を外す(&U)" | "&Unset startup default";
    ProfileMakeDefault "dialog.profile.make_default":
        "起動時の既定にして起動する(&M)" | "&Make it the startup default when launching";
    ProfileDeleteConfirm "dialog.profile.delete_confirm":
        "プロファイル「{0}」を一覧から削除しますか。フォルダーは削除しません。"
        | "Remove the profile \"{0}\" from the list? The folder is not deleted.";
    // 一覧の先頭の行(元のフォルダーにじかに置く設定)と、行の名前に添える印(先頭の空白を含む)
    ProfileDefaultRow "dialog.profile.default_row": "(既定)" | "(default)";
    ProfileStartupDefaultMark "dialog.profile.startup_default_mark":
        " (起動時の既定)" | " (startup default)";
    ProfileInUseMark "dialog.profile.in_use_mark": " (使用中)" | " (in use)";
    // 名前を入れるダイアログ
    ProfileNewTitle "dialog.profile.new_title": "新しいプロファイル" | "New profile";
    ProfileRenameTitle "dialog.profile.rename_title":
        "プロファイルの名前の変更" | "Rename profile";
    ProfileNameLabel "dialog.profile.name_label": "名前(&A):" | "N&ame:";
    ProfileNameEmpty "dialog.profile.name_empty": "名前を入れてください。" | "Enter a name.";
    ProfileNameTooLong "dialog.profile.name_too_long":
        "名前は 64 文字までです。" | "The name can be up to 64 characters.";
    ProfileNameInvalid "dialog.profile.name_invalid":
        "この名前は使えません。" | "This name cannot be used.";
    ProfileNameDuplicate "dialog.profile.name_duplicate":
        "同じ名前のプロファイルがあります。" | "A profile with the same name already exists.";
    // 通知メッセージ
    ProfileRenameFailed "dialog.profile.rename_failed":
        "フォルダーの名前を変えられませんでした: {0}" | "Could not rename the folder: {0}";
    ProfileListWriteFailed "dialog.profile.list_write_failed":
        "プロファイルの一覧を書けませんでした: {0}" | "Could not write the profile list: {0}";
    ProfileLaunchFailed "status.profile_launch_failed":
        "新しい烈風を起動できませんでした: {0}" | "Could not start a new Reppuu: {0}";
    ProfileNameIgnored "status.profile_name_ignored":
        "プロファイルの名前として使えないため、指定を無視しました: {0}"
        | "The profile name was ignored because it cannot be used: {0}";

    // ---- 外部コマンドの実行・アウトプット ----
    MenuExecCommand "menu.tools.exec_command":
        "外部コマンドを実行(&X)..." | "E&xternal command...";
    MenuOutput "menu.window.output": "アウトプット(&U)" | "O&utput";
    OutputTitle "output.title": "【アウトプット】" | "[Output]";
    ExecDlgTitle "dialog.exec.title": "外部コマンドの実行" | "Run External Command";
    ExecDlgCommand "dialog.exec.command": "コマンド(&C)" | "&Command";
    ExecDlgNote "dialog.exec.note":
        "$F: 編集中のファイルのパス、$f: ファイル名、$$: $"
        | "$F: path of the file, $f: file name, $$: $";
    ExecDlgCapture "dialog.exec.capture": "出力を受け取る(&O)" | "Capture &output";
    ExecDlgToOutput "dialog.exec.to_output": "アウトプットに出す(&U)" | "Show in o&utput";
    ExecDlgToEditor "dialog.exec.to_editor":
        "編集中の文書に入れる(&E)" | "Insert into the &editor";
    ExecDlgStdin "dialog.exec.stdin": "標準入力に送る(&I)" | "Send to standard &input";
    ExecDlgDir "dialog.exec.dir": "作業フォルダー(&W)" | "&Working folder";
    ExecDlgRun "dialog.exec.run": "実行(&R)" | "&Run";
    ExecDlgBrowseExeTitle "dialog.exec.browse_exe_title":
        "実行するファイルを選択" | "Select the file to run";
    ExecDlgExeFilter "dialog.exec.exe_filter": "実行ファイル" | "Executable files";
    ExecDlgBrowseDirTitle "dialog.exec.browse_dir_title":
        "作業フォルダーを選択" | "Select the working folder";
    ExecDirNotFound "exec.dir_not_found":
        "作業フォルダーが見つかりません" | "The working folder was not found";
    ExecRunning "exec.running": "外部コマンドが実行中です" | "An external command is already running";
    ExecStatus "status.exec_running":
        "外部コマンドを実行中(Esc で中止)" | "Running external command (Esc to cancel)";
    ExecFailed "exec.failed":
        "外部コマンドを実行できませんでした: {0}" | "Could not run the external command: {0}";
    ExecBoxSelection "exec.box_selection":
        "矩形選択では使えません。選択を解除してください"
        | "Not available with a box selection. Clear the selection first";
    ExecDocChanged "exec.doc_changed":
        "実行中に文書が変わったので、出力をアウトプットに出しました"
        | "The document changed while running, so the output went to Output";
    ExecCutOff "exec.cut_off":
        "出力が 64MB を超えたので、打ち切りました" | "Output exceeded 64 MB and was cut off";
    ExecEndExit "exec.end.exit": "[終了コード {0}]" | "[Exit code {0}]";
    ExecEndCanceled "exec.end.canceled": "[中止しました]" | "[Canceled]";
    ExecEndCutOff "exec.end.cut_off": "[打ち切りました]" | "[Cut off]";
    HistoryTabExecCommand "dialog.history.tab.exec_command": "コマンド" | "Commands";
    HistoryTabExecDir "dialog.history.tab.exec_dir": "作業フォルダー" | "Working folders";

    // ---- SQL*Plus・同名のヘッダー・ソース・外部ヘルプ ----
    MenuOpenHeaderSource "menu.file.open_header_source": "同名のヘッダー・ソースを開く(&B)" | "Open header/source &by name";
    MenuSqlPlusRun "menu.tools.sqlplus_run": "SQL*Plus で実行(&S)" | "Run in &SQL*Plus";
    MenuSqlPlusActivate "menu.tools.sqlplus_activate": "SQL*Plus に切り替え(&W)" | "S&witch to SQL*Plus";
    MenuHelpContents "menu.help.contents": "ヘルプの目次(&C)" | "Help &contents";
    MenuHelpSearch "menu.help.search": "ヘルプのキーワード検索(&S)" | "&Search help";
    MenuHelpCommandList "menu.help.command_list": "コマンド一覧(&L)" | "Command &list";
    MenuExtHelp "menu.help.ext_help": "外部ヘルプ(&E)" | "&External help";
    MenuExtHtmlHelp "menu.help.ext_html_help": "外部 HTML ヘルプ(&H)" | "External &HTML help";
    SqlPlusUntitled "sqlplus.untitled": "SQL をファイルに保存しないと、SQL*Plus で実行できません" | "Save the SQL to a file to run it in SQL*Plus";
    SqlPlusAskSave "sqlplus.ask_save": "{0} は変更されています。SQL*Plus で実行する前に保存しますか？" | "{0} has been changed. Save before running it in SQL*Plus?";
    SqlPlusNotRunning "sqlplus.not_running": "SQL*Plus が起動していません" | "SQL*Plus is not running";
    SqlPlusNoResponse "sqlplus.no_response": "SQL*Plus から反応がありません。しばらく待ってから、もう一度実行してください" | "SQL*Plus did not respond. Wait a moment and try again";
    HeaderNotFound "headersrc.header_not_found": "同じ名前のヘッダーファイルが見つかりません" | "No header file with the same name was found";
    SourceNotFound "headersrc.source_not_found": "同じ名前のソースファイルが見つかりません" | "No source file with the same name was found";
    HelpFilesMissing "help.files_missing": "ヘルプのファイルがありません。EXE と同じフォルダーに help フォルダーを置いてください。\n{0}" | "The help files were not found. Put the help folder in the same folder as the EXE.\n{0}";
    HelpOpenFailed "help.open_failed": "ヘルプを開けません: {0}\n{1}" | "Cannot open the help: {0}\n{1}";
    HtmlHelpUnavailable "help.html_unavailable": "HTML ヘルプ(hhctrl.ocx)を使えません" | "HTML Help (hhctrl.ocx) is not available";
    ExtHelpNotSet "help.ext_not_set": "外部ヘルプが設定されていません。今すぐ設定しますか？" | "External help is not set. Set it now?";
    ExtHtmlHelpNotSet "help.ext_html_not_set": "外部 HTML ヘルプが設定されていません。今すぐ設定しますか？" | "External HTML help is not set. Set it now?";
    HelpParentRef "help.parent_ref": ".. は使えません" | "\"..\" cannot be used";
    GroupExtHelp "dialog.group.ext_help": "外部ヘルプ" | "External help";
    GroupExtHtmlHelp "dialog.group.ext_html_help": "外部 HTML ヘルプ" | "External HTML help";
    SettingExtHelp "settings.assist.ext_help": "ファイル(&L)" | "F&ile";
    SettingExtHtmlHelp "settings.assist.ext_html_help": "ファイル(&P)" | "File(&P)";
    SettingHtmlHelpSingle "settings.assist.html_help_single": "ビューアを 1 つにする(&N)" | "Use o&ne viewer";
    TypeExtHelp "type.ext_help": "ファイル(&L)" | "Fi&le";
    TypeExtHtmlHelp "type.ext_html_help": "ファイル(&P)" | "File(&P)";
    TypeHtmlHelpSingle "type.html_help_single": "ビューアを 1 つにする(&N)" | "Use o&ne viewer";
    FilterHelp "dialog.filter.help": "ヘルプ(*.hlp;*.chm)" | "Help (*.hlp;*.chm)";
    FilterHtmlHelp "dialog.filter.html_help": "HTML ヘルプ(*.chm;*.col)" | "HTML Help (*.chm;*.col)";
    FilterAllFiles "dialog.filter.all_files": "すべて(*.*)" | "All files (*.*)";

    // ---- キーワードヘルプ ----
    MenuKeywordHelpAuto "menu.view.keyword_help_auto": "キーワードヘルプを自動で表示(&K)" | "Show &keyword help automatically";
    MenuCopyKeywordHelp "menu.context.keyword_help_copy": "説明をコピー(&K)" | "Copy description(&K)";
    MenuOpenKeywordDict "menu.context.keyword_help_open_dict": "辞書を開く(&J)" | "Open dictionary(&J)";
    KeywordDictUnreadable "keyword_help.dict_unreadable": "辞書を読めません: {0}" | "Could not read the dictionary: {0}";
    GroupKeywordHelp "dialog.group.keyword_help": "キーワードヘルプ" | "Keyword help";
    SettingKeywordHelpFont "settings.assist.keyword_help_font": "フォント(&F)..." | "F&ont...";
    KeywordFontReset "dialog.settings.keyword_help_font_reset": "既定に戻す(&H)" | "Reset to defa&ult";
    SettingKeywordHelpFontFace "settings.assist.keyword_help_font_face": "フォントの名前" | "Font face";
    SettingKeywordHelpFontSize "settings.assist.keyword_help_font_size": "フォントのサイズ" | "Font size";
    SettingKeywordHelpAuto "settings.assist.keyword_help_auto": "キーワードヘルプを自動で表示する" | "Show keyword help automatically";
    TypePageKeywordHelp "dialog.type.page.keyword_help": "キーワードヘルプ" | "Keyword help";
    TypeGroupKeywordHelp "dialog.type.group.keyword_help": "キーワードヘルプ" | "Keyword help";
    TypeKeywordHelp "type.keyword_help": "キーワードヘルプを使う(&K)" | "Use &keyword help";
    TypeKeywordHelpDicts "type.keyword_help_dicts": "辞書(上ほど先に引く)(&L)" | "Dictionaries (top first)(&Y)";
    TypeKeywordHelpAll "type.keyword_help_all": "当たったあとの辞書も引く(&H)" | "Also search the r&emaining dictionaries";
    TypeKeywordHelpShowWord "type.keyword_help_show_word": "当たった語も出す(&W)" | "Sho&w the matched word";
    TypeKeywordHelpPrefix "type.keyword_help_prefix": "選択した文字で前方一致で引く(&P)" | "Pre&fix match with the selection";
    TypeKeywordHelpMenu "type.keyword_help_menu": "右クリックのメニュー(&R)" | "&Right-click menu";
    TypeKeywordHelpMenuNone "type.keyword_help_menu.none": "出さない" | "None";
    TypeKeywordHelpMenuTop "type.keyword_help_menu.top": "先頭" | "Top";
    TypeKeywordHelpMenuBottom "type.keyword_help_menu.bottom": "末尾" | "Bottom";
    KeywordDictColumnPath "keyword_help.column_path": "パス" | "Path";
    KeywordDictColumnDescription "keyword_help.column_description": "説明" | "Description";
    KeywordDictInputPath "keyword_help.input_path": "パス(&N)" | "Pat&h";
    KeywordDictEmpty "keyword_help.empty": "辞書のパスを入力してください" | "Enter the path of the dictionary";
    KeywordDictLimit "keyword_help.limit": "これ以上登録できません" | "No more dictionaries can be added";
    KeywordDictDuplicate "keyword_help.duplicate": "すでに登録してある辞書です" | "This dictionary is already in the list";
    KeywordDictCannotOpen "keyword_help.cannot_open": "(開けません)" | "(Cannot open)";
    KeywordDictBrowseTitle "keyword_help.browse_title": "辞書のファイル" | "Dictionary file";
    FilterKeywordDict "dialog.filter.keyword_dict": "キーワード辞書(*.khp;*.txt)" | "Keyword dictionary (*.khp;*.txt)";

    // ---- OS コンポーネント・保存処理のエラー(画面の通知に表示) ----
    ErrFileDialogGetOptions "error.file_dialog.get_options": "オプションの取得" | "Getting the options";
    ErrFileDialogSetOptions "error.file_dialog.set_options": "オプションの設定" | "Setting the options";
    ErrFileDialogSetTitle "error.file_dialog.set_title": "題の設定" | "Setting the title";
    ErrFileDialogSetTypes "error.file_dialog.set_types": "ファイルの種類の設定" | "Setting the file types";
    ErrFileDialogSelectType "error.file_dialog.select_type": "ファイルの種類の選択" | "Selecting the file type";
    ErrFileDialogGetPath "error.file_dialog.get_path": "パスの取得" | "Getting the path";
    ErrFileDialogGetResult "error.file_dialog.get_result": "結果の取得" | "Getting the result";
    ErrFileDialogGetResultCount "error.file_dialog.get_result_count": "結果の数の取得" | "Getting the number of results";
    ErrFileDialogGetResultItem "error.file_dialog.get_result_item": "結果の項目の取得" | "Getting a result item";
    ErrFileDialogEvents "error.file_dialog.events": "ダイアログの通知を受け取れません" | "Cannot receive dialog notifications";
    ErrFileDialogShow "error.file_dialog.show": "ファイルダイアログを表示できません" | "Cannot show the file dialog";
    ErrFileDialogCustomize "error.file_dialog.customize": "ダイアログの項目を追加できません" | "Cannot add dialog controls";
    ErrFileDialogAddLabel "error.file_dialog.add_label": "項目の題を追加できません" | "Cannot add a control label";
    ErrFileDialogAddList "error.file_dialog.add_list": "一覧を追加できません" | "Cannot add a list";
    ErrFileDialogAddListItem "error.file_dialog.add_list_item": "一覧の項目を追加できません" | "Cannot add a list item";
    ErrFileDialogSetListSelection "error.file_dialog.set_list_selection": "一覧の選択を設定できません" | "Cannot set the list selection";
    ErrFileDialogEndLabel "error.file_dialog.end_label": "項目の題を閉じられません" | "Cannot end a control label";
    ErrFileDialogAddCheck "error.file_dialog.add_check": "チェックを追加できません" | "Cannot add a check box";
    ErrFileDialogSetCheck "error.file_dialog.set_check": "チェックの状態を設定できません" | "Cannot set the check box state";
    ErrFileDialogReadControls "error.file_dialog.read_controls": "ダイアログの項目を読み込めません" | "Cannot read dialog controls";
    ErrFileDialogReadListSelection "error.file_dialog.read_list_selection": "一覧の選択を読み込めません" | "Cannot read the list selection";
    ErrFileDialogReadCheck "error.file_dialog.read_check": "チェックを読み込めません" | "Cannot read the check box";
    ErrFileDialogCreate "error.file_dialog.create": "ファイルダイアログを作成できません" | "Cannot create the file dialog";
    ErrFileDialogQuery "error.file_dialog.query": "ファイルダイアログを使用できません" | "Cannot use the file dialog";
    ErrFileDialogSetName "error.file_dialog.set_name": "名前の設定" | "Setting the file name";
    ErrFileDialogSetDefaultExt "error.file_dialog.set_default_ext": "既定の拡張子の設定" | "Setting the default extension";
    ErrInstanceOpenToken "error.instance.open_token": "プロセスのトークンを開けません" | "Cannot open the process token";
    ErrInstanceTokenSize "error.instance.token_size": "トークンの情報のサイズを取得できません" | "Cannot get the size of the token information";
    ErrInstanceReadToken "error.instance.read_token": "トークンの情報を読み込めません" | "Cannot read the token information";
    ErrInstanceListenThread "error.instance.listen_thread": "待ち受けのスレッドを開始できません" | "Cannot start the listening thread";
    ErrInstancePeerQuery "error.instance.peer_query": "接続先のプロセスを確認できません" | "Cannot identify the other process";
    ErrInstancePeerOpen "error.instance.peer_open": "接続先のプロセスを開けません" | "Cannot open the other process";
    ErrInstancePeerOtherUser "error.instance.peer_other_user": "接続先は別のユーザーのプロセスです" | "The other process belongs to another user";
    ErrInstanceBusy "error.instance.busy": "起動中の烈風が処理中のため、時間内に接続できませんでした" | "The running Reppuu is busy and could not be reached in time";
    ErrInstanceConnect "error.instance.connect": "起動中の烈風に接続できません" | "Cannot connect to the running Reppuu";
    ErrInstancePipeCreate "error.instance.pipe_create": "パイプを作成できません" | "Cannot create the pipe";
    ErrInstanceErrorCode "error.instance.error_code": "エラー {0}" | "Error {0}";
    ErrInstanceTooLarge "error.instance.too_large": "渡すデータが大きすぎます" | "The data to pass is too large";
    ErrInstanceSend "error.instance.send": "起動中の烈風に送信できません" | "Cannot send to the running Reppuu";
    ErrInstanceNoReply "error.instance.no_reply": "起動中の烈風から応答がありません" | "No reply from the running Reppuu";
    ErrInstanceBadReply "error.instance.bad_reply": "起動中の烈風からの応答が正しくありません" | "The reply from the running Reppuu is invalid";
    ErrClipboardOpen "error.clipboard.open":
        "クリップボードを開けません(ほかのアプリが使用中)" | "Cannot open the clipboard (another app is using it)";
    ErrClipboardLock "error.clipboard.lock": "クリップボードのデータをロックできません" | "Cannot lock the clipboard data";
    ErrClipboardSetText "error.clipboard.set_text": "クリップボードに文字列を設定できません" | "Cannot put the text on the clipboard";
    ErrDateFormat "error.datetime.date_format": "日付の書式を作成できません" | "Cannot format the date";
    ErrTimeFormat "error.datetime.time_format": "時刻の書式を作成できません" | "Cannot format the time";
    ErrDateRange "error.datetime.date_range": "日付を作成できません(時刻が範囲外です)" | "Cannot make the date (time out of range)";
    ErrTimeRange "error.datetime.time_range": "時刻を作成できません(時刻が範囲外です)" | "Cannot make the time (time out of range)";
    ErrSaveRestoreOriginal "error.save.restore_original":
        "{0}\n元のファイルを元の名前へ戻せませんでした({1}):\n元のファイル: {2}\n編集した内容: {3}"
        | "{0}\nCould not restore the original file to its original name ({1}):\nOriginal file: {2}\nEdited content: {3}";
    ErrSaveTempFile "error.save.temp_file": "一時ファイルを作成できません" | "Cannot create a temporary file";
    ErrRecycleNoBin "error.recycle.no_bin":
        "このドライブにはごみ箱がないため、送りませんでした" | "This drive has no Recycle Bin, so the file was not sent there";
    ErrRecycleFailed "error.recycle.failed": "ごみ箱へ送れませんでした(コード {0})" | "Could not send to the Recycle Bin (code {0})";
    ErrUserClassesKey "error.user_classes.key": "キーの指定が正しくありません" | "The key is invalid";
    ErrShellExecute "error.user_classes.shell_execute": "ShellExecute のエラー {0}" | "ShellExecute error {0}";
    ErrPopupAddSeparator "error.popup.add_separator": "メニューの区切りを追加できません" | "Cannot add a menu separator";
    ErrPopupAddItem "error.popup.add_item": "メニューの項目を追加できません" | "Cannot add a menu item";
    ErrPopupCreate "error.popup.create": "メニューを作成できません" | "Cannot create the menu";
    ErrPopupPosition "error.popup.position": "メニューの位置を決定できません" | "Cannot determine the menu position";
    ErrTrayIcon "error.tray.icon":
        "通知領域にアイコンを表示できません(タスクバーが再作成されると、もう一度表示します)"
        | "Cannot show the icon in the notification area (it will be shown again when the taskbar is recreated)";
    ErrTrayHotkey "error.tray.hotkey": "呼び出しのキーを登録できません" | "Cannot register the hotkey";
    ErrTrayClass "error.tray.class": "タスクトレイのウィンドウのクラスを登録できません" | "Cannot register the task tray window class";
    ErrTrayWindow "error.tray.window": "タスクトレイのウィンドウを作成できません" | "Cannot create the task tray window";
    ErrTrayCursor "error.tray.cursor": "マウスの位置を取得できません" | "Cannot get the mouse position";
    ErrOutlineControls "error.outline_window.controls":
        "アウトラインウィンドウのコントロールを作成できません: {0}" | "Cannot create the outline window controls: {0}";
    ErrOutlineClass "error.outline_window.class":
        "アウトラインウィンドウのクラスを登録できません" | "Cannot register the outline window class";
    ErrOutlineWindow "error.outline_window.window": "アウトラインウィンドウを作成できません: {0}" | "Cannot create the outline window: {0}";
    ErrTooltipCreate "error.tooltip.create": "ツールチップを作成できません: {0}" | "Cannot create the tooltip: {0}";
    ErrDropTarget "error.dragdrop.target": "ドラッグ & ドロップの受け入れを登録できません: {0}" | "Cannot register the drop target: {0}";
    ErrMessageBox "error.system.message_box": "メッセージボックスを表示できません" | "Cannot show the message box";
    ErrReadNotUtf8 "error.read.not_utf8": "本文が正しい UTF-8 ではありません" | "The text is not valid UTF-8";
    ErrSaveBackupDir "error.save.backup_dir": "バックアップの置き場所を作成できません: {0}" | "Cannot create the backup location: {0}";
    ErrSaveBackupCopy "error.save.backup_copy": "バックアップを作成できません: {0}" | "Cannot make the backup: {0}";
    ErrSaveRestoreAfterCancel "error.save.restore_after_cancel":
        "中止しましたが、元の内容を戻せませんでした: {0}" | "Canceled, but could not restore the original content: {0}";
    ErrSaveThreadEnded "error.save.thread_ended": "保存のスレッドが予期せず終了しました" | "The save thread ended unexpectedly";
    ErrWriteReadOnly "error.write.read_only": "読み取り専用のファイル" | "Read-only file";
    ErrDialogShow "error.dialog.show": "ダイアログを表示できません" | "Cannot show the dialog";
    ErrDialogNoPages "error.dialog.no_pages": "ページのないダイアログは表示できません" | "Cannot show a dialog with no pages";
    ErrDialogTemplateAlloc "error.dialog.template_alloc": "テンプレートの領域: {0}" | "Template memory: {0}";
    ErrDialogTemplateLock "error.dialog.template_lock": "テンプレートの領域をロックできません" | "Cannot lock the template memory";
    ErrFileDialogShowCode "error.file_dialog.show_code": "ファイルダイアログを表示できません(エラー {0})" | "Cannot show the file dialog (error {0})";
    ErrFontDialogShow "error.font_dialog.show": "フォントのダイアログを表示できません(エラー {0})" | "Cannot show the font dialog (error {0})";

    // ---- ツール(T) の入力補完 ----
    MenuComplete "menu.tools.complete": "入力補完(&U)" | "A&uto-complete";
    MenuCopyKeyBindings "menu.tools.copy_key_bindings":
        "キー割り当て一覧をコピー(&B)" | "Copy key &bindings list";

    // ---- 表示(V) の選択範囲のカウント方式・折り返し桁数の切り替え ----
    MenuCountSelectionBytes "menu.view.count_selection_bytes":
        "選択範囲をバイト数で数える(&Y)" | "Count selection in b&ytes";
    MenuCycleWrapColumn "menu.view.cycle_wrap_column":
        "折り返し桁数を切り替え(&U)" | "Cycle wrap col&umn";
    // `{0}` は切り替えた桁数
    StatusWrapColumn "status.wrap_column": "折り返し桁数: {0}" | "Wrap column: {0}";

    // ---- キー割り当て一覧のコピー ----
    BindingsHeadingText "key_bindings.heading_text": "[本文]" | "[Text]";
    BindingsHeadingTable "key_bindings.heading_table": "[表形式表示]" | "[Table view]";
    BindingsDoNothing "key_bindings.do_nothing": "(何もしない)" | "(Do nothing)";
    BindingsKeyDoubleClick "key_bindings.key_double_click": "ダブルクリック" | "DoubleClick";
    BindingsKeyRightClick "key_bindings.key_right_click": "右クリック" | "RightClick";
    BindingsKeyMiddleClick "key_bindings.key_middle_click": "中クリック" | "MiddleClick";
    BindingsKeySide1Click "key_bindings.key_side1_click": "左サイドクリック" | "Side1Click";
    BindingsKeySide2Click "key_bindings.key_side2_click": "右サイドクリック" | "Side2Click";
    BindingsKeyTripleClick "key_bindings.key_triple_click": "トリプルクリック" | "TripleClick";
    BindingsKeyQuadClick "key_bindings.key_quad_click": "クアドラプルクリック" | "QuadClick";
    BindingsKeyWheelUp "key_bindings.key_wheel_up": "ホイール上" | "WheelUp";
    BindingsKeyWheelDown "key_bindings.key_wheel_down": "ホイール下" | "WheelDown";
    BindingsKeyWheelLeft "key_bindings.key_wheel_left": "ホイール左" | "WheelLeft";
    BindingsKeyWheelRight "key_bindings.key_wheel_right": "ホイール右" | "WheelRight";

    // ---- キー割り当てのページ・ファイル ----
    // キー割り当てファイルの先頭説明
    NoteKeysHeader "keys_file.header":
        "既定と違うキーだけを書きます。値が空の文字列のキーは、割り当てなしです。"
        | "Only keys that differ from the defaults are written. A key whose value is an empty string has no binding.";
    MenuItemSeparator "dialog.custom_menus.separator": "(区切り)" | "(Separator)";
    NoteMenusHeader "menus_file.header":
        "既定と違うメニューだけを書きます。項目は識別名、\"-\" は区切り、\"識別名|X\" はアクセスキーを X にしたものです。"
        | "Only menus that differ from the defaults are written. An item is an identifier, \"-\" is a separator, and \"identifier|X\" sets the access key to X.";
    NoteToolbarHeader "toolbar_file.header":
        "ツールバーの並びです。項目は識別名、\"-\" は区切り、\"[Break]\" は折り返し、\"[SearchBox]\" は検索ボックスの場所です。"
        | "The toolbar layout. An item is an identifier, \"-\" is a separator, \"[Break]\" starts a new row, and \"[SearchBox]\" is the place of the search box.";
    NoteMainMenuHeader "main_menu_file.header":
        "メインメニューの並びです。行の頭の > の数が階層の深さです。\"[識別名]\" は見出し、\"[]名前\" は自分で作った見出し、\"-\" は区切り、\"識別名|X\" はアクセスキーを X にしたものです。"
        | "The main menu layout. The number of > at the start is the depth. \"[identifier]\" is a heading, \"[]name\" is your own heading, \"-\" is a separator, and \"identifier|X\" sets the access key to X.";
    MainMenuNewHeading "dialog.main_menu.new_heading": "新しいメニュー" | "New menu";
    MainMenuCheckOk "dialog.main_menu.check_ok": "問題はありませんでした。" | "No problems were found.";
    MainMenuNoSettings "dialog.main_menu.no_settings":
        "メインメニューに「共通設定」がありません。設定を開けなくなるので、どこかに入れてください。"
        | "The main menu has no \"Common settings\". Add it somewhere so that you can still open the settings.";
    // `{0}` はアクセスキー、`{1}` は見つかった所
    MainMenuCheckDuplicate "dialog.main_menu.check_duplicate":
        "アクセスキー {0} が重なっています: {1}" | "Access key {0} is used more than once: {1}";
    MainMenuCheckNoAccess "dialog.main_menu.check_no_access":
        "アクセスキーがありません: {0}" | "No access key: {0}";
    MainMenuCheckEmpty "dialog.main_menu.check_empty":
        "中身がないので表示されません: {0}" | "Empty, so it is not shown: {0}";
    // `{0}` は件数
    MainMenuCheckMore "dialog.main_menu.check_more": "ほか {0} 件" | "{0} more";
    MainMenuCategory "dialog.main_menu.category": "種別(&K)" | "Cat&egory";
    MainMenuCategoryLists "dialog.main_menu.category_lists": "一覧" | "Lists";
    MainMenuFunction "dialog.main_menu.function": "機能(&F)" | "&Function";
    MainMenuTreeLabel "dialog.main_menu.tree": "メニュー(&M)" | "&Menu";
    MainMenuName "dialog.main_menu.name": "名前(&N)" | "&Name";
    MainMenuAccess "dialog.main_menu.access": "アクセスキー(&C)" | "A&ccess key";
    MainMenuInsertBefore "dialog.main_menu.insert_before": "前に挿入(&A)" | "&Add before";
    MainMenuInsertAfter "dialog.main_menu.insert_after": "後ろに挿入(&T)" | "Add af&ter";
    MainMenuAppend "dialog.main_menu.append": "末尾に追加(&B)" | "Add at &bottom";
    MainMenuSeparatorButton "dialog.main_menu.separator_button": "区切りを挿入(&S)" | "Insert &separator";
    MainMenuSubmenu "dialog.main_menu.submenu": "サブメニューを挿入(&W)" | "Ne&w submenu";
    MainMenuDelete "dialog.main_menu.delete": "削除(&D)" | "De&lete";
    MainMenuUp "dialog.main_menu.up": "上へ(&U)" | "Move &up";
    MainMenuDown "dialog.main_menu.down": "下へ(&O)" | "Move d&own";
    MainMenuLevelUp "dialog.main_menu.level_up": "上の階層へ(&L)" | "&Raise level";
    MainMenuLevelDown "dialog.main_menu.level_down": "下の階層へ(&R)" | "Lower le&vel";
    MainMenuExpand "dialog.main_menu.expand": "すべて開く(&H)" | "S&how all levels";
    MainMenuCollapse "dialog.main_menu.collapse": "すべて閉じる(&Z)" | "Top level onl&y";
    MainMenuCheck "dialog.main_menu.check": "検査(&E)" | "Chec&k";
    MainMenuClear "dialog.main_menu.clear": "クリア(&J)" | "Clear";
    MainMenuReset "dialog.main_menu.reset": "既定に戻す(&V)" | "Reset to default";
    // `{0}` は見出しの名前
    MainMenuDeleteConfirm "dialog.main_menu.delete_confirm":
        "「{0}」を中の項目ごと削除しますか？" | "Delete \"{0}\" and all items in it?";
    MainMenuClearConfirm "dialog.main_menu.clear_confirm":
        "メインメニューの項目をすべて消しますか？" | "Remove all items from the main menu?";
    MainMenuResetConfirm "dialog.main_menu.reset_confirm":
        "メインメニューを既定の並びに戻しますか？" | "Reset the main menu to the default layout?";
    MainMenuImport "dialog.main_menu.import": "インポート(&I)..." | "&Import...";
    MainMenuExport "dialog.main_menu.export": "エクスポート(&X)..." | "E&xport...";
    MainMenuImportTitle "dialog.main_menu.import_title": "メインメニューのインポート" | "Import main menu";
    MainMenuExportTitle "dialog.main_menu.export_title": "メインメニューのエクスポート" | "Export main menu";
    MainMenuFileType "dialog.main_menu.file_type": "メインメニュー (*.toml)" | "Main menu (*.toml)";
    // `{0}` はファイル名
    MainMenuImportNoSection "dialog.main_menu.import_no_section":
        "{0} にはメインメニュー([menu])がありません。" | "{0} contains no main menu ([menu]).";
    // `{0}` はパス、`{1}` は理由
    MainMenuImportReadFailed "dialog.main_menu.import_read_failed":
        "メインメニューのファイルを読めませんでした。\n{0}\n{1}"
        | "Could not read the main menu file.\n{0}\n{1}";
    MainMenuExportWriteFailed "dialog.main_menu.export_write_failed":
        "メインメニューをファイルに書けませんでした。\n{0}\n{1}"
        | "Could not write the main menu to the file.\n{0}\n{1}";
    BindingsCategoryAll "key_bindings.category_all": "すべて" | "All";
    BindingsCategoryMenu "key_bindings.category_menu": "メニュー" | "Menus";
    BindingsCategoryTable "key_bindings.category_table": "表形式表示" | "Table view";
    // 表形式表示に個別割り当てのないキーが本文に従う場合。`{0}` は本文側の機能表示名
    BindingsFollowsText "key_bindings.follows_text": "(本文: {0})" | "(Text: {0})";
    BindingsNoteTypesCharacter "key_bindings.note_types_character":
        "文字の入力になるキーには割り当てられません。Ctrl か Alt と組み合わせてください。"
        | "Keys that type characters cannot be assigned. Combine them with Ctrl or Alt.";
    BindingsNoteAltF4 "key_bindings.note_alt_f4":
        "Alt+F4 は OS がウィンドウを閉じるのに使うため、割り当てられません。"
        | "Alt+F4 is used by the OS to close the window and cannot be assigned.";
    BindingsNoteAltSpace "key_bindings.note_alt_space":
        "Alt+Space は OS がウィンドウのメニューを出すのに使うため、割り当てられません。"
        | "Alt+Space is used by the OS to open the window menu and cannot be assigned.";
    BindingsNoteAltClick "key_bindings.note_alt_click":
        "Alt を押したクリックは矩形選択に使うため、割り当てられません。"
        | "Alt+click is used for box selection and cannot be assigned.";
    BindingsNoteTableMouse "key_bindings.note_table_mouse":
        "表形式表示では、マウスのキーは割り当てられません。"
        | "Mouse keys cannot be assigned in the table view.";
    BindingsNoteMenuAccess "key_bindings.note_menu_access":
        "メニューのアクセスキーに当たる文字に割り当てると、そのメニューは Alt では開かなくなります。"
        | "Assigning a menu access letter stops Alt from opening that menu.";
    BindingsNoteF10 "key_bindings.note_f10":
        "F10 に割り当てると、F10 でメニューバーに移らなくなります。"
        | "Assigning F10 stops it from moving to the menu bar.";
    // `{0}` はファイル名
    BindingsImportNoSections "key_bindings.import_no_sections":
        "{0} にはキー割り当て([text]・[table])がありません。"
        | "{0} contains no key bindings ([text] or [table]).";
    // `{0}` はパス、`{1}` は理由
    BindingsImportReadFailed "key_bindings.import_read_failed":
        "キー割り当てのファイルを読めませんでした。\n{0}\n{1}"
        | "Could not read the key bindings file.\n{0}\n{1}";
    BindingsExportWriteFailed "key_bindings.export_write_failed":
        "キー割り当てをファイルに書けませんでした。\n{0}\n{1}"
        | "Could not write the key bindings to the file.\n{0}\n{1}";

    // ---- 共通設定『キー割り当て』のページ ----
    PageKeyBindings "dialog.settings.page.key_bindings": "キー割り当て" | "Key bindings";
    GroupKeyBindings "dialog.group.key_bindings": "キー割り当て" | "Key bindings";
    KeysTarget "dialog.key_bindings.target": "対象(&T)" | "&Target";
    KeysTargetText "dialog.key_bindings.target_text": "本文" | "Text";
    KeysCategory "dialog.key_bindings.category": "種別(&K)" | "Cat&egory";
    KeysFunction "dialog.key_bindings.function": "機能(&F)" | "&Function";
    KeysShift "dialog.key_bindings.shift": "Shift(&S)" | "&Shift";
    KeysCtrl "dialog.key_bindings.ctrl": "Ctrl(&C)" | "&Ctrl";
    KeysAlt "dialog.key_bindings.alt": "Alt(&L)" | "A&lt";
    KeysPress "dialog.key_bindings.press": "キーを押して選ぶ(&P)" | "&Press a key";
    KeysPressCue "dialog.key_bindings.press_cue": "ここでキーを押します" | "Press a key here";
    KeysKey "dialog.key_bindings.key": "キー(&Y)" | "Ke&y";
    KeysColumnFunction "dialog.key_bindings.column_function": "機能" | "Function";
    KeysColumnKeys "dialog.key_bindings.column_keys": "キー" | "Keys";
    KeysColumnKey "dialog.key_bindings.column_key": "キー" | "Key";
    KeysAssign "dialog.key_bindings.assign": "割り当て(&B)" | "&Assign";
    KeysRemove "dialog.key_bindings.remove": "解除(&R)" | "&Remove";
    KeysFollowText "dialog.key_bindings.follow_text": "本文に従う(&W)" | "Follo&w text";
    KeysImport "dialog.key_bindings.import": "インポート(&I)..." | "&Import...";
    KeysExport "dialog.key_bindings.export": "エクスポート(&X)..." | "E&xport...";
    KeysReset "dialog.key_bindings.reset": "すべて既定に戻す(&D)" | "Reset all to defa&ults";
    KeysResetConfirm "dialog.key_bindings.reset_confirm":
        "本文と表形式表示のキー割り当てを、すべて既定に戻しますか？"
        | "Reset all key bindings (text and table view) to the defaults?";
    KeysImportTitle "dialog.key_bindings.import_title": "キー割り当てのインポート" | "Import key bindings";
    KeysExportTitle "dialog.key_bindings.export_title": "キー割り当てのエクスポート" | "Export key bindings";
    KeysFileType "dialog.key_bindings.file_type": "キー割り当て (*.toml)" | "Key bindings (*.toml)";

    // ---- 共通設定『カスタムメニュー』のページ ----
    PageCustomMenus "dialog.settings.page.custom_menus": "カスタムメニュー" | "Custom menus";
    GroupCustomMenus "dialog.group.custom_menus": "カスタムメニュー" | "Custom menus";
    MenusMenu "dialog.custom_menus.menu": "メニュー(&M)" | "&Menu";
    MenusName "dialog.custom_menus.name": "名前(&N)" | "&Name";
    MenusSubmenu "dialog.custom_menus.submenu": "サブメニューとして出す(&W)" | "Sho&w as submenu";
    MenusInsert "dialog.custom_menus.insert": "前に挿入(&A)" | "&Add before";
    MenusAppend "dialog.custom_menus.append": "末尾に追加(&B)" | "Add at &bottom";
    MenusSeparator "dialog.custom_menus.separator_button": "区切りを挿入(&S)" | "Insert &separator";
    MenusDelete "dialog.custom_menus.delete": "削除(&D)" | "De&lete";
    MenusUp "dialog.custom_menus.up": "上へ(&U)" | "Move &up";
    MenusDown "dialog.custom_menus.down": "下へ(&O)" | "Move d&own";
    MenusItems "dialog.custom_menus.items": "項目(&J)" | "I&tems";
    MenusAccess "dialog.custom_menus.access": "アクセスキー(&C)" | "A&ccess key";
    MenusReset "dialog.custom_menus.reset": "既定に戻す(&R)" | "&Reset to default";
    MenusColumnItem "dialog.custom_menus.column_item": "項目" | "Item";
    MenusColumnAccess "dialog.custom_menus.column_access": "アクセスキー" | "Access key";
    MenusImportTitle "dialog.custom_menus.import_title": "カスタムメニューのインポート" | "Import custom menus";
    ToolbarCategory "dialog.toolbar.category": "種別(&K)" | "Cat&egory";
    ToolbarFunction "dialog.toolbar.function": "機能(&F)" | "F&unction";
    ToolbarItems "dialog.toolbar.items": "ツールバー(&T)" | "&Toolbar";
    ToolbarInsert "dialog.toolbar.insert": "前に挿入(&A)" | "&Add before";
    ToolbarAppend "dialog.toolbar.append": "末尾に追加(&E)" | "Add at botto&m";
    ToolbarSeparator "dialog.toolbar.separator_button": "区切りを挿入(&S)" | "Insert &separator";
    ToolbarBreak "dialog.toolbar.break_button": "折り返しを挿入(&N)" | "Insert row brea&k";
    ToolbarDelete "dialog.toolbar.delete": "削除(&D)" | "De&lete";
    ToolbarUp "dialog.toolbar.up": "上へ(&U)" | "Move u&p";
    ToolbarDown "dialog.toolbar.down": "下へ(&O)" | "Move d&own";
    ToolbarReset "dialog.toolbar.reset": "既定に戻す(&R)" | "&Reset to default";
    ToolbarResetConfirm "dialog.toolbar.reset_confirm": "ツールバーを既定の並びに戻しますか？" | "Reset the toolbar to the default layout?";
    ToolbarOpenIcons "dialog.toolbar.open_icons": "アイコンフォルダーを開く(&I)" | "Open &icon folder";
    ToolbarIconNote "dialog.toolbar.icon_note": "「識別名.png」(例 File.New.png)を置くと、そのボタンのアイコンになります" | "Put \"identifier.png\" (such as File.New.png) here to replace a button's icon";
    ToolbarItemBreak "dialog.toolbar.item_break": "(折り返し)" | "(Row break)";
    ToolbarItemSearchBox "dialog.toolbar.item_search_box": "(検索ボックス)" | "(Search box)";
    MenusExportTitle "dialog.custom_menus.export_title": "カスタムメニューのエクスポート" | "Export custom menus";
    MenusFileType "dialog.custom_menus.file_type": "カスタムメニュー (*.toml)" | "Custom menus (*.toml)";
    // `{0}` はファイル名
    MenusImportNoSections "dialog.custom_menus.import_no_sections":
        "{0} にはカスタムメニュー([context] など)がありません。"
        | "{0} contains no custom menus (such as [context]).";
    // `{0}` はパス、`{1}` は理由
    MenusImportReadFailed "dialog.custom_menus.import_read_failed":
        "カスタムメニューのファイルを読めませんでした。\n{0}\n{1}"
        | "Could not read the custom menus file.\n{0}\n{1}";
    // ---- キーマクロ ----
    MenuKeyMacroSub "menu.tools.key_macro": "キーマクロ(&K)" | "&Key macro";
    MenuKeyMacroRecord "menu.tools.key_macro.record": "記録開始(&R)" | "Start &recording";
    MenuKeyMacroStop "menu.tools.key_macro.stop": "記録終了(&R)" | "Stop &recording";
    MenuKeyMacroRun "menu.tools.key_macro.run": "実行(&U)" | "R&un";
    MenuKeyMacroSave "menu.tools.key_macro.save": "保存(&S)..." | "&Save...";
    MenuKeyMacroLoad "menu.tools.key_macro.load": "読み込み(&L)..." | "&Load...";
    CmdNameKeyMacroRecord "cmd_name.key_macro_record": "記録開始/終了" | "Start/stop recording";
    CmdNameStepReplaceOne "cmd_name.step_replace_one": "置換" | "Replace";
    CmdNameStepReplaceAll "cmd_name.step_replace_all": "すべて置換" | "Replace all";
    CmdNameStepMarkLines "cmd_name.step_mark_lines": "該当行のマーク" | "Mark matching lines";
    CmdNameStepGrep "cmd_name.step_grep": "Grep" | "Grep";
    CmdNameStepGrepReplace "cmd_name.step_grep_replace": "Grep 置換" | "Grep replace";
    CmdNameStepJumpToLine "cmd_name.step_jump_to_line": "指定行へジャンプ" | "Jump to line";
    CmdNameStepRunCommand "cmd_name.step_run_command": "外部コマンドの実行" | "Run external command";
    NoteMacroHeader "macro_file.header": "烈風のキーマクロ" | "Reppuu Editor key macro";
    NoteMacroFolder "settings_file.macro.folder":
        "キーマクロの記録を書くフォルダー。相対パスは設定のフォルダーから"
        | "Folder where the recorded key macro is written. A relative path is from the settings folder";
    SettingMacroFolder "settings.macro.folder": "マクロフォルダー(&M)" | "&Macro folder";
    PageMacro "dialog.settings.page.macro": "マクロ" | "Macros";
    GroupMacro "dialog.group.macro": "キーマクロ" | "Key macro";
    MacroFolderNote "dialog.macro.folder_note":
        "キーマクロの記録を終えると、このフォルダーの recorded.rkm に書きます"
        | "When recording ends, the key macro is written to recorded.rkm in this folder.";
    // ステータスバーの記録中の欄
    StatusMacroRec "status.macro_rec": "REC" | "REC";
    // タイトルの `$m` に付加する記録中の表示
    TitleMacroRecording "title.macro_recording": " 【キーマクロの記録中】" | " [Recording macro]";
    // キーマクロ実行中・停止時のステータスバー通知(`{0}` は停止したステップ番号。1 始まり)
    MacroRunning "macro.running":
        "キーマクロを実行しています(Esc で止めます)" | "Running the key macro (Esc to stop).";
    MacroStopped "macro.stopped":
        "キーマクロの {0} 番目の手順で止めました" | "The key macro stopped at step {0}.";
    MacroFileType "macro.file_type": "キーマクロ (*.rkm)" | "Key macro (*.rkm)";
    MacroSaveTitle "macro.save_title": "キーマクロの保存" | "Save key macro";
    MacroLoadTitle "macro.load_title": "キーマクロの読み込み" | "Load key macro";
    // `{0}` は行の番号
    MacroLineUnreadable "macro.line_unreadable": "{0} 行目を読めません" | "Line {0} cannot be read";
    // `{0}` はパス、`{1}` は理由
    MacroReadFailed "macro.read_failed":
        "キーマクロのファイルを読めませんでした。\n{0}\n{1}" | "Could not read the key macro file.\n{0}\n{1}";
    MacroWriteFailed "macro.write_failed":
        "キーマクロをファイルに書けませんでした。\n{0}\n{1}" | "Could not write the key macro to the file.\n{0}\n{1}";
    MacroNoFolder "macro.no_folder":
        "マクロフォルダーが決まらないため、キーマクロを書けませんでした" | "The key macro was not written because the macro folder is not set";
    MenusExportWriteFailed "dialog.custom_menus.export_write_failed":
        "カスタムメニューをファイルに書けませんでした。\n{0}\n{1}"
        | "Could not write the custom menus to the file.\n{0}\n{1}";

    // ---- コマンド名(メニューにないコマンドの表示名。下位階層は見出しと項目を連結) ----
    CmdNameNewLine "cmd_name.new_line": "改行" | "New line";
    CmdNameQuitAll "cmd_name.quit_all": "編集の全終了" | "Close all and quit";
    CmdNameCancelMode "cmd_name.cancel_mode": "各種モードの取り消し" | "Cancel mode";
    CmdNameScrollUp "cmd_name.scroll_up": "1 行上へスクロール" | "Scroll up one line";
    CmdNameScrollDown "cmd_name.scroll_down": "1 行下へスクロール" | "Scroll down one line";
    CmdNameHalfPageUp "cmd_name.half_page_up": "半ページ上へ" | "Half page up";
    CmdNameHalfPageDown "cmd_name.half_page_down": "半ページ下へ" | "Half page down";
    CmdNameLeft "cmd_name.left": "左へ" | "Left";
    CmdNameRight "cmd_name.right": "右へ" | "Right";
    CmdNameUp "cmd_name.up": "上へ" | "Up";
    CmdNameDown "cmd_name.down": "下へ" | "Down";
    CmdNameLeftEdge "cmd_name.left_edge": "左端へ" | "Left edge";
    CmdNameRightEdge "cmd_name.right_edge": "右端へ" | "Right edge";
    CmdNameTopEdge "cmd_name.top_edge": "上端へ" | "Top edge";
    CmdNameBottomEdge "cmd_name.bottom_edge": "下端へ" | "Bottom edge";
    CmdNameRowStart "cmd_name.row_start": "行の先頭へ" | "Row start";
    CmdNameTableStart "cmd_name.table_start": "表の先頭へ" | "Table start";
    CmdNameTableEnd "cmd_name.table_end": "表の末尾へ" | "Table end";
    CmdNamePageUp "cmd_name.page_up": "前のページへ" | "Page up";
    CmdNamePageDown "cmd_name.page_down": "次のページへ" | "Page down";
    CmdNamePageLeft "cmd_name.page_left": "左のページへ" | "Page left";
    CmdNamePageRight "cmd_name.page_right": "右のページへ" | "Page right";
    CmdNameNextEnter "cmd_name.next_enter": "次のセルへ(Enter)" | "Next (Enter)";
    CmdNamePrevEnter "cmd_name.prev_enter": "前のセルへ(Enter)" | "Previous (Enter)";
    CmdNameNextTab "cmd_name.next_tab": "次のセルへ(Tab)" | "Next (Tab)";
    CmdNamePrevTab "cmd_name.prev_tab": "前のセルへ(Tab)" | "Previous (Tab)";
    CmdNameTable "cmd_name.table": "表" | "Table";
    CmdNameMoveCell "cmd_name.move_cell": "セルの移動" | "Move cell";
    CmdNameExtendCell "cmd_name.extend_cell": "セルの選択を広げる" | "Extend cell selection";
    CmdNameInsertRowsOrCols "cmd_name.insert_rows_or_cols":
        "行か列を挿入" | "Insert rows or columns";
    CmdNameDeleteRowsOrCols "cmd_name.delete_rows_or_cols":
        "行か列を削除" | "Delete rows or columns";
    CmdNameSelectColumn "cmd_name.select_column": "列を選ぶ" | "Select column";
    CmdNameSelectRow "cmd_name.select_row": "行を選ぶ" | "Select row";
    CmdNameSelectTable "cmd_name.select_table": "表の全体を選ぶ" | "Select all";
    CmdNameClearSelection "cmd_name.clear_selection": "選択を解く" | "Clear selection";
    CmdNameEditCell "cmd_name.edit_cell": "セルを編集" | "Edit cell";
    CmdNameClearAndType "cmd_name.clear_and_type": "空にして入力" | "Clear and type";
    CmdNameClearCells "cmd_name.clear_cells": "セルの値を消す" | "Clear cells";
    CmdNameSelectLine "cmd_name.select_line": "1 行選択" | "Select line";
    CmdNameCopyFolderName "cmd_name.copy_folder_name":
        "このファイルのフォルダー名をコピー" | "Copy folder name of this file";
    CmdNameGoToSearchBox "cmd_name.go_to_search_box": "検索ボックスへ" | "Go to search box";
    CmdNameAutoScroll "cmd_name.auto_scroll": "オートスクロール" | "Auto scroll";
    CmdNameWheelUp "cmd_name.wheel_up": "ホイール上" | "Wheel up";
    CmdNameWheelDown "cmd_name.wheel_down": "ホイール下" | "Wheel down";
    CmdNameWheelLeft "cmd_name.wheel_left": "ホイール左" | "Wheel left";
    CmdNameWheelRight "cmd_name.wheel_right": "ホイール右" | "Wheel right";
    CmdNameWheelPageUp "cmd_name.wheel_page_up": "ホイールでページ上" | "Wheel page up";
    CmdNameWheelPageDown "cmd_name.wheel_page_down": "ホイールでページ下" | "Wheel page down";
    CmdNameWheelPageLeft "cmd_name.wheel_page_left": "ホイールでページ左" | "Wheel page left";
    CmdNameWheelPageRight "cmd_name.wheel_page_right": "ホイールでページ右" | "Wheel page right";
    CmdNameCloseAndTagJump "cmd_name.close_and_tag_jump":
        "閉じてタグジャンプ" | "Close and tag jump";
    CmdNameLargerFont "cmd_name.larger_font": "フォントを大きく" | "Larger font";
    CmdNameSmallerFont "cmd_name.smaller_font": "フォントを小さく" | "Smaller font";
    CmdNameToggleOutline "cmd_name.toggle_outline": "アウトライン(切り替え)" | "Toggle outline";
    CmdNameOpenList "cmd_name.open_list": "開く(一覧)" | "Open (list)";
    CmdNameContextMenu "cmd_name.context_menu": "右クリックメニュー" | "Context menu";
    CmdNameTabMenu "cmd_name.tab_menu": "タブメニュー" | "Tab menu";
    MenuNameTableContext "cmd_name.table_context_menu": "表の右クリックメニュー" | "Table context menu";
    // `{0}` はメニューの番号
    CmdNameUserMenu "cmd_name.user_menu": "メニュー{0}" | "Menu {0}";
}

impl Id {
    /// ID の名前(`"menu.file.new"` など)
    pub fn name(self) -> &'static str {
        NAMES[self as usize]
    }

    /// 名前から ID を検索する(設定項目の `label_id` など。該当しなければ None)
    pub fn from_name(name: &str) -> Option<Id> {
        NAMES.iter().position(|n| *n == name).map(|i| IDS[i])
    }
}

/// 言語 `lang` の組み込み文字列を返す(差し込み前。言語ファイルの文言は参照しない)
pub fn builtin_text(lang: Lang, id: Id) -> &'static str {
    match lang {
        Lang::Ja => JA[id as usize],
        Lang::En => EN[id as usize],
    }
}

/// 言語ファイルから渡された文言テーブル。起動時にプロファイルマネージャと本体から順に渡されるため、
/// 後続のテーブルを `next` で連結し、末尾のテーブルを参照する
struct FileTexts {
    /// 渡されたときの言語
    lang: Lang,
    /// `Id` の並びと同じ順。渡されていない文言は None
    texts: Box<[Option<Box<str>>]>,
    next: OnceLock<Box<FileTexts>>,
}

static FILE_TEXTS: OnceLock<Box<FileTexts>> = OnceLock::new();

/// 言語ファイルの文言を現在の言語用として登録する。空であっても、既存テーブルがある場合は空テーブルで置き換える。
/// 登録した文言はプロセス終了まで保持される
pub fn set_file_texts(texts: Vec<(Id, String)>) {
    if texts.is_empty() && FILE_TEXTS.get().is_none() {
        return;
    }
    let mut table: Vec<Option<Box<str>>> = vec![None; ID_COUNT];
    for (id, text) in texts {
        table[id as usize] = Some(text.into_boxed_str());
    }
    let mut new = Box::new(FileTexts {
        lang: language(),
        texts: table.into_boxed_slice(),
        next: OnceLock::new(),
    });
    let mut slot = &FILE_TEXTS;
    while let Err(back) = slot.set(new) {
        new = back;
        let Some(current) = slot.get() else {
            return;
        };
        slot = &current.next;
    }
}

/// 現在の言語に対応する、言語ファイルから渡された文言(未登録なら None)
pub fn file_text(id: Id) -> Option<&'static str> {
    let mut last: &'static FileTexts = FILE_TEXTS.get()?;
    while let Some(next) = last.next.get() {
        last = next;
    }
    if last.lang != language() {
        return None;
    }
    last.texts[id as usize].as_deref()
}

/// 言語 `lang` の文字列を返す(差し込み前)。現在の言語では言語ファイルの文言を優先する
pub fn text(lang: Lang, id: Id) -> &'static str {
    if lang == language()
        && let Some(text) = file_text(id)
    {
        return text;
    }
    builtin_text(lang, id)
}

/// 現在の言語の文字列を返す
pub fn tr(id: Id) -> &'static str {
    let lang = language();
    file_text(id).unwrap_or_else(|| builtin_text(lang, id))
}

/// `{` 直後の部分文字列 `after` が差し込み指定であれば、その番号と `}` の位置を返す
fn placeholder(after: &str) -> Option<(usize, usize)> {
    after
        .find('}')
        .and_then(|end| after[..end].parse::<usize>().ok().map(|n| (n, end)))
}

/// `template` に含まれる差し込み指定(`{0}` 形式)の番号を列挙する
pub fn placeholder_numbers(template: &str) -> impl Iterator<Item = usize> + '_ {
    template
        .split('{')
        .skip(1)
        .filter_map(|after| placeholder(after).map(|(n, _)| n))
}

/// `{0}` `{1}` ... を `args` で置換する(範囲外の番号はそのまま残す)
pub fn format_template(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match placeholder(after) {
            Some((n, end)) if n < args.len() => {
                out.push_str(args[n]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 現在の言語の文字列に `args` を差し込んで返す
pub fn trf(id: Id, args: &[&str]) -> String {
    format_template(tr(id), args)
}

/// 項目の表示名からアクセスキー記号と末尾の「:」「...」を除いた文字列を返す(エラーメッセージなどに使用)。
/// 「タブ幅(&T):」→「タブ幅」、「Fo&nt...」→「Font」
pub fn plain_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(i) = rest.find('&') {
        let before = &rest[..i];
        let after = &rest[i + 1..];
        let mut chars = after.chars();
        let key = chars.next();
        // 「(&X)」の形は括弧ごと除く
        if before.ends_with('(') && key.is_some() && chars.as_str().starts_with(')') {
            out.push_str(&before[..before.len() - 1]);
            rest = &chars.as_str()[1..];
        } else {
            out.push_str(before);
            rest = after;
        }
    }
    out.push_str(rest);
    out.trim_end_matches([':', '：'])
        .trim_end_matches("...")
        .trim()
        .to_string()
}

/// すべての ID の数
pub const ID_COUNT: usize = NAMES.len();

/// すべての ID の名前(定義順)
pub fn all_names() -> &'static [&'static str] {
    NAMES
}

/// 言語 `lang` の全文字列(定義順)
pub fn all_texts(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Ja => JA,
        Lang::En => EN,
    }
}
