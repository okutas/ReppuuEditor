//! タグファイル利用の非 UI ロジック。
//!
//! 語の取得、タグジャンプからダイレクトタグジャンプへ移るかの判定、遅れて届いた結果を破棄する判定、
//! 一覧ダイアログの行文字列・ステータス行文字列、検索条件(完全一致・前方一致・部分一致)、バックグラウンドでの検索・行解決スレッド、
//! タグファイル作成の初期値・検証・完了通知・ctags 出力の保持方法。OS 呼び出しは `reppuu_platform` のトレイトに任せる。
//! ウィンドウ・ハブとの受け渡しは `tagfile_ui.rs`・`hub/tagmakehub.rs`。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use reppuu_config::{Id, TagSettings, tr, trf};
use reppuu_core::{CharCode, Decoder, Encoder, system_ansi_code_page};
use reppuu_platform::{
    TAG_LIST_COLUMNS, TagListDialogSpec, TagListQuery, TagMakeDialogSpec, TagMakeValues,
};
use reppuu_search::grep::TagTarget;
use reppuu_search::tags::{
    FolderEntry, FsTagFiles, TAG_HITS_MAX, TagHit, TagMatch, TagQuery, TagRange, TagSearch,
    TagSearchSummary, search_tags,
};

/// タグファイルを作るプログラム
pub(crate) const CTAGS_PROGRAM: &str = "ctags.exe";
/// ctags の出力を通知に出す量(文字)
pub(crate) const MAKE_OUTPUT_CHARS: usize = 4000;
/// ctags の出力として覚えるバイト数(1 文字は 4 バイトまで。これを超える分は読み捨てる)
pub(crate) const MAKE_OUTPUT_KEEP_BYTES: usize = MAKE_OUTPUT_CHARS * 4;
/// タグジャンプの呼ばれ方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagJumpSource {
    /// コマンド(キー・メニュー)
    Command,
    /// 結果のウィンドウの Enter・ダブルクリック
    ResultClick,
}

// ---- 語の取り方・移るかの判定・古い結果を捨てる判定 ----

/// ダイレクトタグジャンプの語。`picked` は、選択の 1 行目、選択が無ければキャレットの位置の単語
/// (検索パネルの初期値と同じ取り方)。前後の空白を除き、空なら None
pub(crate) fn tag_word(picked: &str) -> Option<String> {
    let word = picked.trim();
    (!word.is_empty()).then(|| word.to_string())
}

/// タグジャンプで先を読めなかったとき、ダイレクトタグジャンプに移るか。
/// コマンドから呼ばれ、文書にパスがあり、キーマクロの実行中でないときだけ移る
/// (結果のウィンドウの Enter・ダブルクリックは、結果の行でない行の単語を引かないので移らない)
pub(crate) fn falls_back_to_direct(
    source: TagJumpSource,
    has_path: bool,
    macro_running: bool,
) -> bool {
    source == TagJumpSource::Command && has_path && !macro_running
}

/// 表のセルの本文の始まり: フィールドの始まり `start` の 1 バイト目 `first` が囲み文字 `quote` なら、その次(囲みの内側)
pub(crate) fn cell_body_start(start: usize, first: Option<u8>, quote: Option<u8>) -> usize {
    match (first, quote) {
        (Some(f), Some(q)) if f == q => start + 1,
        _ => start,
    }
}

/// バックグラウンド処理開始時点の本文の世代とキャレット位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TagStart {
    pub generation: u64,
    pub caret: usize,
}

/// 届いた結果を破棄するか: ウィンドウが前面に無い(`visible` が偽)、本文が変化した、キャレットが移動した、のいずれか
pub(crate) fn is_stale(start: TagStart, now: TagStart, visible: bool) -> bool {
    !visible || start != now
}

// ---- 検索の指定 ----

/// ダイレクトタグジャンプの検索: 名前が語と完全に一致する(大文字小文字を区別する)
pub(crate) fn direct_query(word: &str) -> TagQuery {
    TagQuery {
        keyword: word.to_string(),
        mode: TagMatch::Exact,
        case_sensitive: true,
    }
}

/// 一覧のダイアログの検索: 名前が語で始まる(「名前の途中にも一致する」が入なら、語を含む)
pub(crate) fn list_query(query: &TagListQuery) -> TagQuery {
    TagQuery {
        keyword: query.keyword.clone(),
        mode: if query.anywhere {
            TagMatch::Contains
        } else {
            TagMatch::Prefix
        },
        case_sensitive: query.case_sensitive,
    }
}

// ---- 一覧の行・ステータス行 ----

/// 一覧の 1 行(名前・階層・行・種類・ファイル・備考)。行が無ければ空
pub(crate) fn hit_cells(hit: &TagHit) -> [String; TAG_LIST_COLUMNS] {
    [
        hit.name.clone(),
        hit.level.to_string(),
        hit.line.map_or_else(String::new, |n| n.to_string()),
        hit.kind.clone(),
        hit.file.clone(),
        hit.remarks.clone(),
    ]
}

/// 一覧下部のステータス行。検索中は「探しています...」、完了後は件数・見つからない・タグファイルが無い・
/// 上限超過の通知。`files_read` は読めたタグファイル数
pub(crate) fn list_status(
    count: usize,
    finished: bool,
    exceeded: bool,
    files_read: usize,
) -> String {
    if !finished {
        return tr(Id::TagsSearching).to_string();
    }
    if exceeded {
        return trf(Id::TagsTooMany, &[&TAG_HITS_MAX.to_string()]);
    }
    if count > 0 {
        return trf(Id::TagsCount, &[&count.to_string()]);
    }
    if files_read == 0 {
        tr(Id::TagsNoFile).to_string()
    } else {
        tr(Id::TagsNoneFound).to_string()
    }
}

/// ダイレクトタグジャンプでヒットしなかったときの通知。タグジャンプから移行時は「タグジャンプできません」、
/// タグファイルが 1 つも無ければ「タグファイルが見つかりません」、あれば「タグファイルに「{語}」が見つかりません」
pub(crate) fn no_hit_text(word: &str, files_read: usize, from_tag_jump: bool) -> String {
    if from_tag_jump {
        tr(Id::TagJumpFailed).to_string()
    } else if files_read == 0 {
        tr(Id::TagJumpNoFile).to_string()
    } else {
        trf(Id::TagJumpNotFound, &[word])
    }
}

/// 一覧のダイアログの指定を作る
pub(crate) fn tag_list_spec(
    query: TagListQuery,
    history: Vec<String>,
    base_folder: &Path,
    hits: &[TagHit],
    status: String,
    search_on_open: bool,
) -> TagListDialogSpec {
    TagListDialogSpec {
        title: tr(Id::TagsListTitle).to_string(),
        keyword_label: tr(Id::TagsKeyword).to_string(),
        case_label: tr(Id::TagsCase).to_string(),
        anywhere_label: tr(Id::TagsAnywhere).to_string(),
        columns: [
            tr(Id::TagsColName).to_string(),
            tr(Id::TagsColDepth).to_string(),
            tr(Id::TagsColLine).to_string(),
            tr(Id::TagsColKind).to_string(),
            tr(Id::TagsColFile).to_string(),
            tr(Id::TagsColNote).to_string(),
        ],
        jump_text: tr(Id::TagsJump).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        base_folder_text: trf(Id::TagsBaseFolder, &[&base_folder.display().to_string()]),
        query,
        history,
        rows: hits.iter().map(hit_cells).collect(),
        status,
        search_on_open,
    }
}

/// 開く先: 当たり `hit` のファイルの `line` 行(1 から)の頭
pub(crate) fn hit_target(hit: &TagHit, line: usize) -> TagTarget {
    TagTarget {
        path: hit.path.clone(),
        line: Some(line),
        col: Some(1),
        charset: None,
    }
}

// ---- ANSI のコードページ ----

/// OS の既定の文字コード(ANSI のコードページ)。取れなければ None
pub(crate) fn ansi_code() -> Option<CharCode> {
    system_ansi_code_page().map(CharCode::from_code_page)
}

/// タグファイルのパスなどのバイトを、ANSI のコードページ `code` で読む。`code` が無ければ UTF-8(誤りは置き換える)
pub(crate) fn ansi_decode(code: Option<CharCode>, bytes: &[u8]) -> String {
    match code {
        Some(code) => {
            let mut out = String::with_capacity(bytes.len());
            Decoder::new(code).decode(bytes, true, &mut out);
            out
        }
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// ファイルの名前を、ANSI のコードページ `code` のバイトにする。表せない文字があれば None。
/// `code` が無ければ UTF-8
pub(crate) fn ansi_encode(code: Option<CharCode>, name: &str) -> Option<Vec<u8>> {
    let Some(code) = code else {
        return Some(name.as_bytes().to_vec());
    };
    let mut out = Vec::with_capacity(name.len());
    let lost = Encoder::new(code, false).encode(name, true, &mut out);
    (lost.count == 0).then_some(out)
}

// ---- バックグラウンドスレッド ----

/// バックグラウンドスレッドから UI スレッドへの通知
#[derive(Debug)]
pub(crate) enum TagMsg {
    /// 見つけた当たり(読んだ順)
    Hits(Vec<TagHit>),
    /// 検索完了(最後の通知。中止時も送られる)
    Done(TagSearchSummary),
    /// 開く行の解決完了(中止時は None)
    Located(Option<usize>),
}

/// ドロップするとバックグラウンドスレッドに中止を通知するガード
#[derive(Debug)]
pub(crate) struct CancelOnDrop(pub Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// 裏で探す指定
#[derive(Clone, Debug)]
pub(crate) struct SearchPlan {
    /// 探し始めるフォルダー(文書のフォルダー)
    pub start_dir: PathBuf,
    pub query: TagQuery,
    pub range: TagRange,
}

/// バックグラウンド検索を開始する。ヒットを読んだ順に `Hits` で逐次渡し(UI スレッドは起こさない)、完了時に `Done` を送る。
/// `wake` は完了通知後に呼ぶ(UI スレッドを起こす)。開始できなければ None
pub(crate) fn spawn_tag_search(
    plan: SearchPlan,
    wake: impl Fn() + Send + 'static,
) -> Option<(CancelOnDrop, Receiver<TagMsg>)> {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("tag-search".to_string())
        .spawn(move || {
            let code = ansi_code();
            let ansi = move |bytes: &[u8]| ansi_decode(code, bytes);
            let req = TagSearch {
                start_dir: &plan.start_dir,
                query: &plan.query,
                range: plan.range,
                default_code: CharCode::DEFAULT,
            };
            // ヒットは見つけ次第渡す(UI スレッドは起こさない。受信側はタイマーか完了通知で受ける)
            let mut on_hit = |hit: TagHit| {
                let _ = tx.send(TagMsg::Hits(vec![hit]));
            };
            let summary = search_tags(&req, &FsTagFiles, &ansi, &flag, &mut on_hit);
            send(&tx, &wake, TagMsg::Done(summary));
        })
        .ok()?;
    Some((CancelOnDrop(cancel), rx))
}

/// バックグラウンドスレッドを開始し、ヒット `hit` の開く行を解決する(検索形式なら定義ファイルから)。完了時に `Located` を送る
pub(crate) fn spawn_tag_locate(
    hit: TagHit,
    wake: impl Fn() + Send + 'static,
) -> Option<(CancelOnDrop, Receiver<TagMsg>)> {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("tag-locate".to_string())
        .spawn(move || {
            let line = hit.resolve_line(&FsTagFiles, &flag);
            send(&tx, &wake, TagMsg::Located(line));
        })
        .ok()?;
    Some((CancelOnDrop(cancel), rx))
}

fn send(tx: &Sender<TagMsg>, wake: &impl Fn(), msg: TagMsg) {
    if tx.send(msg).is_ok() {
        wake();
    }
}

// ---- タグファイルの作成 ----

/// 作成の依頼(ダイアログで決めた値)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagMakePlan {
    pub folder: PathBuf,
    pub subfolders: bool,
    pub options: String,
}

/// ダイアログの初めの値。フォルダーは文書のフォルダー、パスが無ければ前回のフォルダー、それも無ければ空。
/// サブフォルダーとオプションは前回の値(初めは 切・空)
pub(crate) fn make_initial(
    doc_folder: Option<&Path>,
    saved: Option<&TagSettings>,
) -> TagMakeValues {
    let last = saved.map(|s| s.make_folder.as_str()).unwrap_or_default();
    let folder = doc_folder.map_or_else(|| last.to_string(), |p| p.display().to_string());
    TagMakeValues {
        folder,
        subfolders: saved.is_some_and(|s| s.make_subfolders),
        options: saved.map(|s| s.make_options.clone()).unwrap_or_default(),
    }
}

/// 「作成」のときの検査: 欄のフォルダーが無ければ通知メッセージ(「フォルダーがありません。」とパス)を返す。
/// 欄の前後の空白は除いて調べる
pub(crate) fn make_check(values: &TagMakeValues, is_dir: impl Fn(&Path) -> bool) -> Option<String> {
    let folder = values.folder.trim();
    (folder.is_empty() || !is_dir(Path::new(folder))).then(|| trf(Id::TagsMakeNoFolder, &[folder]))
}

/// ダイアログの値から作成の依頼を作る(フォルダーの欄は前後の空白を除く)
pub(crate) fn make_plan(values: &TagMakeValues) -> TagMakePlan {
    TagMakePlan {
        folder: PathBuf::from(values.folder.trim()),
        subfolders: values.subfolders,
        options: values.options.clone(),
    }
}

/// 作成のダイアログで決めた値を、覚える選択に入れる(一覧のダイアログの選択は `base` のまま)
pub(crate) fn make_settings(values: &TagMakeValues, base: Option<TagSettings>) -> TagSettings {
    TagSettings {
        make_folder: values.folder.trim().to_string(),
        make_subfolders: values.subfolders,
        make_options: values.options.clone(),
        ..base.unwrap_or_default()
    }
}

/// 一覧のダイアログのチェックを、覚える選択に入れる(作成のダイアログの選択は `base` のまま)
pub(crate) fn keyword_settings(query: &TagListQuery, base: Option<TagSettings>) -> TagSettings {
    TagSettings {
        keyword_case: query.case_sensitive,
        keyword_anywhere: query.anywhere,
        ..base.unwrap_or_default()
    }
}

/// 作成のダイアログの指定を作る
pub(crate) fn tag_make_spec(values: TagMakeValues) -> TagMakeDialogSpec {
    TagMakeDialogSpec {
        title: tr(Id::TagsMakeTitle).to_string(),
        folder_label: tr(Id::TagsMakeFolder).to_string(),
        browse_text: tr(Id::TagsMakeBrowse).to_string(),
        up_text: tr(Id::TagsMakeUp).to_string(),
        subfolders_label: tr(Id::TagsMakeSubfolders).to_string(),
        options_label: tr(Id::TagsMakeOptions).to_string(),
        create_text: tr(Id::TagsMakeCreate).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        pick_folder_title: tr(Id::TagsMakePickFolder).to_string(),
        values,
    }
}

/// フォルダーの中の項目(ファイルとフォルダー)。読めなければ空。名前が文字にならない項目は除く
pub(crate) fn read_folder_entries(folder: &Path) -> Vec<FolderEntry> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let is_dir = entry.file_type().ok()?.is_dir();
            Some(FolderEntry { name, is_dir })
        })
        .collect()
}

/// ctags の出力バイト列を通知表示用の文字列に変換する(ANSI コードページでデコード。ctags は渡されたファイル名を ANSI バイトのまま出力する)。
/// 先頭 `MAKE_OUTPUT_CHARS` 文字までを切り出し、前後の空白を除く
pub(crate) fn output_text(bytes: &[u8], code: Option<CharCode>) -> String {
    let text = ansi_decode(code, bytes);
    text.trim().chars().take(MAKE_OUTPUT_CHARS).collect()
}

/// 作成完了時の通知
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MakeResult {
    /// 終了コードが 0: ステータスバーに出す文
    Made(String),
    /// 0 でない・終了コードが取れない: メッセージボックスに出す文
    Failed(String),
}

/// 作成完了時の通知を決める。`exit` は終了コード、`output` は ctags 出力(先頭部分)。
/// 失敗文は出力があればそれを使い、無ければ終了コード(取得不能なら「?」)を使う
pub(crate) fn make_result(folder: &Path, exit: Option<i32>, output: &str) -> MakeResult {
    if exit == Some(0) {
        let tags = folder.join(reppuu_search::tags::TAG_FILE_NAME);
        return MakeResult::Made(trf(Id::TagJumpMade, &[&tags.display().to_string()]));
    }
    let detail = if output.is_empty() {
        let code = exit.map_or_else(|| "?".to_string(), |c| c.to_string());
        trf(Id::TagsMakeExitCode, &[&code])
    } else {
        output.to_string()
    };
    MakeResult::Failed(trf(Id::TagsMakeFailed, &[&detail]))
}

#[cfg(test)]
#[path = "../../../test/app/unit/tagfile/tests.rs"]
mod tests;
