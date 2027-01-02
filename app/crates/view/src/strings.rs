//! UI の文字列。ID と文字列の表(`reppuu_config` の `lang`。日本語と英語)から、今の言語の文字列を引く
//! ここは、画面の各所が使う文字列を引きやすい名前にまとめる薄い層。
//! 文字コードの名前(SJIS、UTF-8 など)と改行コードの名前は、言語で変えない。

use reppuu_config::{Id, tr, trf};

pub const EOL_CRLF: &str = "CRLF";
pub const EOL_LF: &str = "LF";
pub const EOL_CR: &str = "CR";
pub const EOL_NEL: &str = "NEL";
pub const EOL_LS: &str = "LS";
pub const EOL_PS: &str = "PS";

pub fn app_name() -> &'static str {
    tr(Id::AppName)
}

pub fn untitled() -> &'static str {
    tr(Id::Untitled)
}

pub fn eol_mixed_suffix() -> &'static str {
    tr(Id::EolMixedSuffix)
}

/// 文字コードの名前の後ろに付ける、BOM ありの印
pub fn bom_suffix() -> &'static str {
    tr(Id::BomSuffix)
}

pub fn mode_insert() -> &'static str {
    tr(Id::ModeInsert)
}

pub fn mode_overwrite() -> &'static str {
    tr(Id::ModeOverwrite)
}

/// ステータスバーの、キーマクロの記録中の欄の文字
pub fn status_macro_rec() -> &'static str {
    tr(Id::StatusMacroRec)
}

/// 単語補完候補をバックグラウンド検索中のステータスバーメッセージ
pub fn words_searching() -> &'static str {
    tr(Id::StatusSearchingWords)
}

/// 選択のロックのステータスバーの表示(範囲選択・矩形選択)
pub fn lock_name(boxed: bool) -> &'static str {
    tr(if boxed {
        Id::StatusBoxSelecting
    } else {
        Id::StatusSelecting
    })
}

pub fn loading_progress(percent: u32) -> String {
    trf(Id::LoadingProgress, &[&percent.to_string()])
}

pub fn error_title() -> &'static str {
    tr(Id::AppName)
}

/// 開き直しの確認
pub fn confirm_reopen() -> &'static str {
    tr(Id::ConfirmReopen)
}

/// 「開く」のダイアログの文字コードの項目
pub fn dialog_charset_label() -> &'static str {
    tr(Id::DialogCharsetLabel)
}

pub fn charset_auto() -> &'static str {
    tr(Id::CharsetAuto)
}

/// 文字コードの一覧の最後の項目(選ぶと、コードページを選ぶダイアログを出す)
pub fn charset_code_page_item() -> &'static str {
    tr(Id::CharsetCodePageItem)
}

/// 1 文字が 3 バイト以上または状態を持つコードページで開いたときの通知(`name` は `CP54936` 形式)
pub fn unchecked_code_page(name: &str) -> String {
    trf(Id::UncheckedCodePage, &[name])
}

pub fn error_open_failed(path: &str, reason: &str) -> String {
    trf(Id::ErrorOpenFailed, &[path, reason])
}

/// 既に開いているファイルを、違う文字コードの指定で開こうとしたとき(`path` はパス、`current`・`new` は文字コードの名前)
pub fn opened_other_encoding(path: &str, current: &str, new: &str) -> String {
    trf(Id::OpenedOtherEncoding, &[path, current, new])
}

/// 名前を付けて保存で、ほかのウィンドウで開いているファイルを選んだとき
pub fn save_open_elsewhere(path: &str) -> String {
    trf(Id::SaveOpenElsewhere, &[path])
}

/// 2 つ目以降のウィンドウ作成に失敗したとき(`reason` は詳細理由)
pub fn error_new_window_failed(reason: &str) -> String {
    trf(Id::ErrorNewWindowFailed, &[reason])
}

/// ステータスバーのキャレットの位置(どちらも1から)
pub fn caret_position(line: usize, col: u32) -> String {
    trf(Id::CaretPosition, &[&line.to_string(), &col.to_string()])
}

/// 題の書式で、ファイルの更新日時を引けないときの文
pub fn title_not_saved() -> &'static str {
    tr(Id::TitleNotSaved)
}

/// ステータスバーの選択の欄(通常の選択)。`count` は文字数かバイト数(数え終わるまでは「…」)
pub fn selection_size(lines: usize, count: &str, bytes: bool) -> String {
    trf(
        if bytes {
            Id::StatusSelectionBytes
        } else {
            Id::StatusSelectionChars
        },
        &[&lines.to_string(), count],
    )
}

/// ステータスバーの選択の欄(矩形選択)
pub fn box_selection_size(lines: usize, cols: u32) -> String {
    trf(Id::StatusBoxSize, &[&lines.to_string(), &cols.to_string()])
}

/// ステータスバーの選択の欄(カーソルが 2 つ以上のときの、カーソルの数)
pub fn cursor_count(count: usize) -> String {
    trf(Id::StatusCursors, &[&count.to_string()])
}

/// カーソル数が上限に達しているときの通知
pub fn cursor_limit(max: usize) -> String {
    trf(Id::StatusCursorLimit, &[&max.to_string()])
}

/// 同一語句の次選択で他に一致が無いときの通知
pub fn no_more_matches() -> &'static str {
    tr(Id::StatusNoMoreMatches)
}

/// 表形式表示のステータスバーの今のセルの位置(レコードの番号, 列の番号。どちらも1から)
pub fn table_position(row: usize, col: usize) -> String {
    trf(
        Id::TableCaretPosition,
        &[&row.to_string(), &col.to_string()],
    )
}

/// 表の行・列操作をバックグラウンド実行中のステータスバー通知(処理済みレコード数)
pub fn table_editing(records: usize) -> String {
    trf(Id::TableEditing, &[&records.to_string()])
}

/// 検索
pub fn find_empty() -> &'static str {
    tr(Id::FindEmpty)
}

pub fn regex_error_title() -> &'static str {
    tr(Id::RegexErrorTitle)
}

pub fn regex_error() -> &'static str {
    tr(Id::RegexError)
}

/// 検索・移動が端を回り込んだときのステータスバー通知(`forward` は下向き)
pub fn wrapped(forward: bool) -> &'static str {
    if forward {
        tr(Id::WrappedForward)
    } else {
        tr(Id::WrappedBackward)
    }
}

pub fn not_found_forward() -> &'static str {
    tr(Id::NotFoundForward)
}

pub fn not_found_backward() -> &'static str {
    tr(Id::NotFoundBackward)
}

pub fn searching() -> &'static str {
    tr(Id::Searching)
}

/// 対括弧検索で対が見つからないときのステータスバー通知
pub fn bracket_not_found() -> &'static str {
    tr(Id::BracketNotFound)
}

/// 対括弧をバックグラウンド検索中のステータスバー通知
pub fn bracket_searching() -> &'static str {
    tr(Id::BracketSearching)
}

/// 次(前)のブックマークが見つからないときのステータスバー通知
pub fn bookmark_not_found(forward: bool) -> &'static str {
    if forward {
        tr(Id::BookmarkNextNotFound)
    } else {
        tr(Id::BookmarkPrevNotFound)
    }
}

pub fn replacing(count: usize) -> String {
    trf(Id::Replacing, &[&count.to_string()])
}

/// 該当行マークをバックグラウンド検索中のステータスバー通知(検出行数)
pub fn bookmarking(lines: usize) -> String {
    trf(Id::BookmarkingLines, &[&lines.to_string()])
}

/// 該当行マーク完了後の通知(一致行数)
pub fn bookmarked(lines: usize) -> String {
    trf(Id::BookmarkedLines, &[&lines.to_string()])
}

/// アウトラインツリーの末尾に表示する、収集対象外の見出し数
pub fn outline_more(count: usize) -> String {
    trf(Id::OutlineMore, &[&count.to_string()])
}

/// インクリメンタルサーチの種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ISearchKind {
    /// 打った文字そのまま
    Plain,
    /// 正規表現
    Regex,
    /// MIGEMO(打ったローマ字から、辞書で正規表現を作る)
    Migemo,
}

impl ISearchKind {
    /// 探すときに正規表現を使う種類か(正規表現・MIGEMO)
    pub fn uses_regex(self) -> bool {
        self != Self::Plain
    }
}

/// インクリメンタルサーチの、ステータスバーの語の前に出す文字列(向きと、種類で決まる)
pub fn isearch_prefix(backward: bool, kind: ISearchKind) -> &'static str {
    tr(match (backward, kind) {
        (false, ISearchKind::Plain) => Id::ISearchNext,
        (true, ISearchKind::Plain) => Id::ISearchPrev,
        (false, ISearchKind::Regex) => Id::ISearchRegexNext,
        (true, ISearchKind::Regex) => Id::ISearchRegexPrev,
        (false, ISearchKind::Migemo) => Id::ISearchMigemoNext,
        (true, ISearchKind::Migemo) => Id::ISearchMigemoPrev,
    })
}

/// MIGEMO インクリメンタルサーチを開始できなかったときのステータスバー通知
pub fn migemo_unavailable(reason: &str) -> String {
    trf(Id::MigemoUnavailable, &[reason])
}

/// インクリメンタルサーチの語が見つからないとき、語の後ろに付ける文字列
pub fn isearch_no_match() -> &'static str {
    tr(Id::ISearchNoMatch)
}

/// インクリメンタルサーチの正規表現が正しくないとき、語の後ろに付ける文字列
pub fn isearch_bad_regex() -> &'static str {
    tr(Id::ISearchBadRegex)
}

/// 該当行マークで一致行が無かったときの通知
pub fn no_matching_lines() -> &'static str {
    tr(Id::NoMatchingLines)
}

/// 行数の多い矩形・字下げ操作をバックグラウンド実行中のステータスバー通知(操作名)
pub fn box_copying() -> &'static str {
    tr(Id::BoxCopying)
}

pub fn box_cutting() -> &'static str {
    tr(Id::BoxCutting)
}

pub fn box_deleting() -> &'static str {
    tr(Id::BoxDeleting)
}

pub fn box_typing() -> &'static str {
    tr(Id::BoxTyping)
}

pub fn box_pasting() -> &'static str {
    tr(Id::BoxPasting)
}

pub fn indenting() -> &'static str {
    tr(Id::Indenting)
}

/// 行操作・整形・変換をバックグラウンド実行中のステータスバー通知
pub fn sorting() -> &'static str {
    tr(Id::Sorting)
}

pub fn converting() -> &'static str {
    tr(Id::Converting)
}

pub fn editing_lines() -> &'static str {
    tr(Id::EditingLines)
}

/// 文字コード変換で、Shift_JIS に無い文字があったとき
pub fn code_convert_not_in_sjis() -> &'static str {
    tr(Id::CodeConvertNotInSjis)
}

/// 文字コード変換で、変換先の文字コード `code` に無い文字があったとき
pub fn code_convert_not_in_code(code: &str) -> String {
    trf(Id::CodeConvertNotInCode, &[code])
}

pub fn not_base64() -> &'static str {
    tr(Id::NotBase64)
}

pub fn not_uuencode() -> &'static str {
    tr(Id::NotUuencode)
}

pub fn decode_save_failed(reason: &str) -> String {
    trf(Id::DecodeSaveFailed, &[reason])
}

pub fn html_copy_too_large() -> &'static str {
    tr(Id::HtmlCopyTooLarge)
}

/// 複数カーソルへの貼り付けが上限量を超えるときの通知
pub fn cursor_paste_too_large() -> &'static str {
    tr(Id::CursorPasteTooLarge)
}

/// 置換
pub fn replace_empty() -> &'static str {
    tr(Id::ReplaceEmpty)
}

pub fn replace_reached_end() -> &'static str {
    tr(Id::ReplaceReachedEnd)
}

pub fn replaced_count(count: usize) -> String {
    trf(Id::ReplacedCount, &[&count.to_string()])
}

/// 行ジャンプ
pub fn jump_invalid() -> &'static str {
    tr(Id::JumpInvalid)
}

/// 検索語を、メッセージの中に入れるときの最大の文字数
const NOT_FOUND_QUERY_MAX: usize = 260;

/// 「見つからないときにメッセージを表示」のメッセージ
pub fn not_found_message(forward: bool, query: &str) -> String {
    let q: String = if query.chars().count() > NOT_FOUND_QUERY_MAX {
        let head: String = query.chars().take(NOT_FOUND_QUERY_MAX).collect();
        format!("{head}...")
    } else {
        query.to_string()
    };
    let id = if forward {
        Id::NotFoundMessageForward
    } else {
        Id::NotFoundMessageBackward
    };
    trf(id, &[&q])
}

pub fn confirm_title() -> &'static str {
    tr(Id::AppName)
}

pub fn confirm_no_undo() -> &'static str {
    tr(Id::ConfirmNoUndo)
}

pub fn saving_progress(percent: u32) -> String {
    trf(Id::SavingProgress, &[&percent.to_string()])
}

pub fn confirm_save() -> &'static str {
    tr(Id::ConfirmSave)
}

pub fn error_save_read_only(path: &str) -> String {
    trf(Id::ErrorSaveReadOnly, &[path])
}

pub fn error_save_failed(
    path: &str,
    reason: &str,
    backup: Option<&str>,
    kept: Option<&str>,
) -> String {
    let kept = kept.map_or_else(String::new, |k| trf(Id::ErrorSaveKept, &[k]));
    let backup = backup.map_or_else(String::new, |b| trf(Id::ErrorSaveBackup, &[b]));
    // 差し込みの中の `{` を、もう一度置き換えないよう、4 つを 1 回で差し込む
    trf(Id::ErrorSaveFailed, &[path, reason, &backup, &kept])
}

/// 「名前を付けて保存」の追加の項目と「文字コードの指定」のダイアログ
pub fn dialog_bom_label() -> &'static str {
    tr(Id::DialogBomLabel)
}

pub fn dialog_eol_label() -> &'static str {
    tr(Id::DialogEolLabel)
}

/// 改行コードの一覧: 変換なし、CR+LF、LF (UNIX)、CR (Mac)(この順)
pub fn save_eol_options() -> [&'static str; 4] {
    [tr(Id::SaveEolAsIs), "CR+LF", "LF (UNIX)", "CR (Mac)"]
}

pub fn charset_dialog_title() -> &'static str {
    tr(Id::CharsetDialogTitle)
}

/// 保存の前の確認(改行コードの混在)。`eol` は今の入力改行コードの名前
pub fn confirm_mixed_eol(eol: &str) -> String {
    trf(Id::ConfirmMixedEol, &[eol])
}

/// 保存の前の確認(失われる文字): 保存する文字コードで表せない文字がある。`first` は最初の文字
pub fn confirm_lossy_save(code: &str, line: usize, col: u32, first: char) -> String {
    trf(
        Id::ConfirmLossySave,
        &[
            code,
            &line.to_string(),
            &col.to_string(),
            &first.to_string(),
            &format!("{:04X}", first as u32),
        ],
    )
}

/// 文字コードだけを変えて、本文の変更が無いまま、閉じる・新規・開くをするときの確認
pub fn confirm_save_charset_changed() -> &'static str {
    tr(Id::ConfirmSaveCharsetChanged)
}

/// ビューモード。タイトルの後ろに付ける
pub fn view_mode_suffix() -> &'static str {
    tr(Id::ViewModeSuffix)
}

/// 上書き禁止(タイトルの後ろに付ける)
pub fn read_only_suffix() -> &'static str {
    tr(Id::ReadOnlySuffix)
}

/// 復元した文書(タイトルの後ろに付ける)
pub fn recovered_suffix() -> &'static str {
    tr(Id::RecoveredSuffix)
}

/// ビューモードで、いま開いているファイルと同じファイルへ保存しようとしたとき
pub fn view_mode_same_file() -> &'static str {
    tr(Id::ViewModeSameFile)
}

/// バージョン情報(アプリの名前と版だけ)
pub fn about_title() -> &'static str {
    tr(Id::AboutTitle)
}

pub fn about_text(version: &str) -> String {
    trf(Id::AboutText, &[app_name(), version])
}

pub fn dialog_open_title() -> &'static str {
    tr(Id::DialogOpenTitle)
}

pub fn dialog_save_title() -> &'static str {
    tr(Id::DialogSaveTitle)
}

pub fn filter_user() -> &'static str {
    tr(Id::FilterUser)
}

pub fn filter_text() -> &'static str {
    tr(Id::FilterText)
}

pub fn filter_all() -> &'static str {
    tr(Id::FilterAll)
}

/// 設定ファイル(settings.toml)に読み込めない箇所があったときの通知
pub fn settings_problem_head() -> &'static str {
    tr(Id::SettingsProblemHead)
}

pub fn types_problem_head() -> &'static str {
    tr(Id::TypesProblemHead)
}

pub fn settings_unreadable(line: usize) -> String {
    trf(Id::SettingsUnreadable, &[&line.to_string()])
}

pub fn settings_invalid_value(line: usize, name: &str) -> String {
    trf(Id::SettingsInvalidValue, &[&line.to_string(), name])
}

pub fn settings_unknown_key(line: usize, name: &str) -> String {
    trf(Id::SettingsUnknownKey, &[&line.to_string(), name])
}

pub fn settings_duplicate_key(line: usize, name: &str) -> String {
    trf(Id::SettingsDuplicateKey, &[&line.to_string(), name])
}

pub fn settings_read_failed(reason: &str) -> String {
    trf(Id::SettingsReadFailed, &[reason])
}

pub fn settings_more(count: usize) -> String {
    trf(Id::SettingsMore, &[&count.to_string()])
}

/// メニューでツールバー・ステータスバー表示を切り替えた際、設定ファイル書き込みに失敗した通知
/// (表示切り替え自体は反映済み)
pub fn settings_write_failed(path: &str, reason: &str) -> String {
    trf(Id::SettingsToggleWriteFailed, &[path, reason])
}

/// 共通設定ダイアログの OK 時、設定ファイル書き込みに失敗した通知(設定は今回のみ反映)
pub fn settings_dialog_save_failed(path: &str, reason: &str) -> String {
    trf(Id::SettingsWriteFailed, &[path, reason])
}

/// 「設定ファイルを開く」で設定ファイルを作成できなかった通知
pub fn settings_create_failed(path: &str, reason: &str) -> String {
    trf(Id::SettingsCreateFailed, &[path, reason])
}

/// 表示言語を変更したときの通知(次回起動から反映)
pub fn settings_language_note() -> &'static str {
    tr(Id::SettingsLanguageNote)
}

/// 数値入力欄の値が不正なときの通知。`label` は欄名、有効範囲は `min`〜`max`
pub fn settings_invalid_number(label: &str, min: i64, max: i64) -> String {
    trf(
        Id::SettingsInvalidNumber,
        &[label, &min.to_string(), &max.to_string()],
    )
}

/// バックアップ名に付与する日時項目が 1 つも選ばれていないときの通知
pub fn settings_invalid_date_parts() -> &'static str {
    tr(Id::SettingsInvalidDateParts)
}

/// 共通設定の指定フォルダーが存在しないときの通知
pub fn settings_invalid_dialog_folder(path: &str) -> String {
    trf(Id::SettingsInvalidDialogFolder, &[path])
}

/// 「設定フォルダー」ボタンでエクスプローラーを開けなかった通知
pub fn settings_folder_failed(reason: &str) -> String {
    trf(Id::SettingsFolderFailed, &[reason])
}

/// 履歴をクリアしたが履歴ファイルへの書き込みに失敗した通知
pub fn history_clear_failed(path: &str, reason: &str) -> String {
    trf(Id::HistoryClearFailed, &[path, reason])
}

/// 開こうとしたファイルが存在しないときの警告(新しいファイルとして開く前に出す)
pub fn open_missing(path: &str) -> String {
    trf(Id::OpenMissing, &[path])
}

pub fn copy_failed(reason: &str) -> String {
    trf(Id::CopyFailed, &[reason])
}

pub fn paste_failed(reason: &str) -> String {
    trf(Id::PasteFailed, &[reason])
}

pub fn menu_failed(reason: &str) -> String {
    trf(Id::MenuFailed, &[reason])
}

pub fn clipboard_read_failed(reason: &str) -> String {
    trf(Id::ClipboardReadFailed, &[reason])
}

pub fn replace_too_large() -> &'static str {
    tr(Id::ReplaceTooLarge)
}

/// 最近使ったファイルのメニューの「(なし)」
pub fn recent_none() -> &'static str {
    tr(Id::MenuRecentNone)
}

/// 最近使ったファイルを選んだが、そのファイルが無い
pub fn recent_file_missing(path: &str) -> String {
    trf(Id::RecentFileMissing, &[path])
}

/// 最近使ったフォルダーを選んだが、そのフォルダーが無い
pub fn recent_folder_missing(path: &str) -> String {
    trf(Id::RecentFolderMissing, &[path])
}

/// 「開く」のダイアログの追加の項目
pub fn dialog_read_only_label() -> &'static str {
    tr(Id::DialogReadOnly)
}

pub fn dialog_recent_file_label() -> &'static str {
    tr(Id::DialogRecentFile)
}

pub fn dialog_recent_folder_label() -> &'static str {
    tr(Id::DialogRecentFolder)
}

/// ドラッグ&ドロップで複数ファイルをドロップしたときのステータスバー通知
pub fn drop_others_ignored(count: usize) -> String {
    trf(Id::DropOthersIgnored, &[&count.to_string()])
}

/// ドラッグ&ドロップでフォルダーのみドロップしたときのステータスバー通知
pub fn drop_folder_only() -> &'static str {
    tr(Id::DropFolderOnly)
}

/// 前回と違う文字コードの確認(題と文)
pub fn encoding_mismatch_title() -> &'static str {
    tr(Id::EncodingMismatchTitle)
}

/// 本文の差し込みは、パス・今回の文字コード・前回の文字コード・「はい」の文字コード(前回)・「いいえ」の文字コード(今回)
pub fn encoding_mismatch(path: &str, now: &str, last: &str) -> String {
    trf(Id::EncodingMismatch, &[path, now, last, last, now])
}

#[cfg(test)]
#[path = "../../../test/view/unit/strings/tests.rs"]
mod tests;
