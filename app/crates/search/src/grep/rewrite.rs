//! Grep 置換: 読み込んだ本文の置換と、元の文字コード・BOM での書き戻し（OS 非依存。ファイル操作は `FileStore` と `std` のみ）。
//!
//! 1 ファイルあたりの手順: 置換箇所を算出 → 無ければ何もしない → スキップ理由（バックアップファイル、
//! 開いていて未保存の変更あり、読み込み後に他プロセスが変更、エンコード不能文字、書き込み不可）を判定 →
//! バックアップを作成 → 安全な保存処理で書き戻す。結果行は書き戻しに成功した場合のみ追加する。

use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use reppuu_core::{
    CharCode, EolKind, ExternalCheck, SaveFailure, SaveParams, TextBuffer, find_eol_with,
    write_file_checked,
};
use reppuu_encoding::scan_unmappable;
use reppuu_platform::{DiskStamp, FileStore};

use super::output::{FileWriter, OutputKind, SkipReason};
use super::run::{LineCursor, line_window};
use crate::find::{ScanEnd, for_each_match};
use crate::iterate::for_each_iterative;
use crate::matcher::Matcher;
use crate::replace::Replacement;
use crate::scan::WindowConfig;

/// バックアップファイル名の拡張子（大文字小文字を区別しない）
const BACKUP_SUFFIX: &str = ".bak";

/// 開いているファイルの有無と未保存変更の有無を返す関数。開いていなければ `None`、開いていれば変更の有無
pub type OpenState = Arc<dyn Fn(&Path) -> Option<bool> + Send + Sync>;

/// Grep 置換の設定
pub struct ReplaceSpec {
    /// 解析済みの置換後文字列
    pub replacement: Replacement,
    /// 見出しに出力する置換後文字列（クリップボード時は未使用）
    pub to_text: String,
    /// 置換後文字列をクリップボードから取得した（見出しには内容を書かない）
    pub from_clipboard: bool,
    /// 書き戻す前に、元ファイルを「元の名前.bak」へコピーする
    pub backup: bool,
    pub store: Arc<dyn FileStore>,
    /// 置換開始時点で開いていたファイルのスナップショットを参照する関数（未保存変更ありのファイルは置換しない）
    pub open_state: OpenState,
}

/// 1 ファイル分の置換結果
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Rewrite {
    /// 置換箇所が無かった（書き込まない）
    Unchanged,
    /// 書き戻した。`count` は置換箇所数、`was_open` は開いているウィンドウがあった（変更なし）
    Written { count: usize, was_open: bool },
    /// 置換せずにスキップした
    Skipped(SkipReason),
    /// 中止された
    Canceled,
}

/// 置換処理のコンテキスト
pub(super) struct Cx<'a> {
    pub rs: &'a ReplaceSpec,
    pub matcher: &'a Matcher,
    pub kind: OutputKind,
    pub first_only: bool,
    pub window: WindowConfig,
    pub cancel: &'a AtomicBool,
}

/// 置換箇所（置換前の本文範囲 → 挿入文字列）
struct Piece {
    range: Range<usize>,
    text: String,
}

/// 結果行 1 件分（書き戻し成功後に文書へ追加する）
struct Hit {
    line: usize,
    col: usize,
    content: String,
    anchor: usize,
    cut_left: bool,
    cut_right: bool,
}

/// Grep 置換を置換の繰返しモードで行うか（正規表現かつ置換後文字列をクリップボードから取得した場合）
pub fn is_iterative_replace(regex: bool, from_clipboard: bool) -> bool {
    regex && from_clipboard
}

/// バックアップファイル（`.bak`）か判定する
pub fn is_backup_name(path: &Path) -> bool {
    path.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(BACKUP_SUFFIX)
    })
}

/// バックアップファイルのパス（同じフォルダの「元の名前.bak」）
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_default();
    name.push(BACKUP_SUFFIX);
    path.with_file_name(name)
}

/// `path`（リンクは実体に解決）の現在のファイルスタンプを取得する。取得できない場合は `None`
pub(super) fn disk_stamp_of(store: &dyn FileStore, path: &Path) -> Option<DiskStamp> {
    let target = store.resolve_link(path).ok()?;
    store.disk_stamp(&target).ok().flatten()
}

/// 読み込んだ本文 `buf` を置換して `path` へ書き戻す。結果行は書き戻し成功時のみ `writer` に追加する。
/// `read_stamp` は読み込み前のファイルスタンプ（`Some` の場合、読み込み後に書き換えられたファイルはスキップする）
pub(super) fn rewrite(
    cx: &Cx<'_>,
    path: &Path,
    buf: &TextBuffer,
    code: CharCode,
    bom: bool,
    read_stamp: Option<DiskStamp>,
    writer: &mut FileWriter<'_>,
) -> Rewrite {
    let eol = buf.first_eol().unwrap_or(EolKind::Crlf);
    let Some(pieces) = plan(cx, buf, eol) else {
        return Rewrite::Canceled;
    };
    if pieces.is_empty() {
        return Rewrite::Unchanged;
    }
    let count = pieces.len();
    if cx.rs.backup && is_backup_name(path) {
        return Rewrite::Skipped(SkipReason::BakFile);
    }
    let open = (cx.rs.open_state)(path);
    if open == Some(true) {
        return Rewrite::Skipped(SkipReason::OpenModified);
    }
    let new_buf = buf.replaced(pieces.iter().map(|p| (p.range.clone(), p.text.as_str())));
    if has_unmappable(&new_buf, code) {
        return Rewrite::Skipped(SkipReason::Unencodable);
    }
    // 書き込めないファイルにバックアップだけ作成されないよう、先に確認する
    let store = &*cx.rs.store;
    let writable = store
        .resolve_link(path)
        .and_then(|target| store.file_info(&target))
        .is_ok_and(|info| info.is_some_and(|i| !i.read_only));
    if !writable {
        return Rewrite::Skipped(SkipReason::WriteFailed);
    }
    let hits = hit_lines(cx.kind, &new_buf, &pieces);
    // 読み込み後に外部で書き換えられていたら、バックアップも書き戻しも行わない
    if let Some(stamp) = read_stamp
        && disk_stamp_of(store, path).is_some_and(|now| now.content_differs(&stamp))
    {
        return Rewrite::Skipped(SkipReason::ChangedOutside);
    }
    if cx.rs.backup && std::fs::copy(path, backup_path(path)).is_err() {
        return Rewrite::Skipped(SkipReason::BackupFailed);
    }
    let params = SaveParams {
        path: path.to_path_buf(),
        snapshot: new_buf,
        code,
        bom,
        backup: None,
    };
    // エンコード不能文字は事前に検査済みのため、確認コールバックが呼ばれたら（本来呼ばれないはず）書き込まずにスキップする。
    // 書き戻し中に読み込み前のスタンプと不一致になった（外部変更された）場合も、書き込まずにスキップする
    let mut asked = false;
    let mut changed = false;
    let mut ask_changed = || {
        changed = true;
        false
    };
    let check = read_stamp.map(|expect| ExternalCheck {
        expect,
        ask: &mut ask_changed,
    });
    let written = write_file_checked(
        &*cx.rs.store,
        &params,
        cx.cancel,
        &mut |_, _| {},
        &mut |_| {
            asked = true;
            false
        },
        check,
    );
    match written {
        Ok(_) => {
            for h in &hits {
                writer.add_hit_in(h.line, h.col, &h.content, h.anchor, h.cut_left, h.cut_right);
            }
            Rewrite::Written {
                count,
                was_open: open.is_some(),
            }
        }
        Err(SaveFailure::Cancelled) if changed => Rewrite::Skipped(SkipReason::ChangedOutside),
        Err(SaveFailure::Cancelled) if asked => Rewrite::Skipped(SkipReason::Unencodable),
        Err(SaveFailure::Cancelled) => Rewrite::Canceled,
        Err(SaveFailure::Error(_)) => Rewrite::Skipped(SkipReason::WriteFailed),
    }
}

/// 置換箇所を先頭から順に算出する。中止された場合は `None`。
/// 「ファイル毎最初のみ」の場合は最初の 1 件のみ
fn plan(cx: &Cx<'_>, buf: &TextBuffer, eol: EolKind) -> Option<Vec<Piece>> {
    let total = buf.len_bytes();
    let mut pieces: Vec<Piece> = Vec::new();
    if is_iterative_replace(cx.matcher.options().regex, cx.rs.from_clipboard) {
        let end = for_each_iterative(
            buf,
            cx.matcher,
            0..total,
            cx.window,
            &cx.rs.replacement,
            eol,
            cx.cancel,
            |range, text| {
                pieces.push(Piece {
                    range,
                    text: text.to_string(),
                });
                if cx.first_only {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        return (end != ScanEnd::Canceled).then_some(pieces);
    }
    let end = for_each_match(
        buf,
        cx.matcher,
        0..total,
        cx.window,
        cx.rs.replacement.uses_groups(),
        cx.cancel,
        |m| {
            let mut text = String::new();
            cx.rs.replacement.expand(cx.matcher, m, buf, eol, &mut text);
            pieces.push(Piece {
                range: m.range.clone(),
                text,
            });
            if cx.first_only {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    );
    (end != ScanEnd::Canceled).then_some(pieces)
}

/// 書き戻す本文に、元の文字コードでエンコードできない文字が含まれるか
fn has_unmappable(buf: &TextBuffer, code: CharCode) -> bool {
    buf.chunks()
        .any(|c| scan_unmappable(code, c.as_str()).count > 0)
}

/// 結果行を算出する。置換後の本文における置換文字列開始位置の行・桁と、同じ行の内容
/// （該当部分なら置換文字列の 1 行目）。該当行では、同一行の 2 件目以降は出力しない
fn hit_lines(kind: OutputKind, new_buf: &TextBuffer, pieces: &[Piece]) -> Vec<Hit> {
    let part = kind == OutputKind::MatchedPart;
    let mut hits = Vec::new();
    let mut cursor = LineCursor::default();
    let (mut shift, mut last_line) = (0isize, None::<usize>);
    for p in pieces {
        let start = p.range.start.saturating_add_signed(shift);
        shift += p.text.len() as isize - p.range.len() as isize;
        let line = new_buf.line_of(start);
        if !part && last_line == Some(line) {
            continue;
        }
        last_line = Some(line);
        let at = cursor.locate(new_buf, line, start);
        if part {
            let (content, cut_right) = match find_eol_with(p.text.as_bytes(), new_buf.eol_mode()) {
                Some((i, _)) => (p.text[..i].to_string(), true),
                None => (p.text.clone(), false),
            };
            hits.push(Hit {
                line: line + 1,
                col: at.col,
                content,
                anchor: 0,
                cut_left: false,
                cut_right,
            });
        } else {
            // 行のうち置換文字列の前後のみ取得する（超長大行の全体は取り出さない。Grep と同じウィンドウ）
            let win = line_window(new_buf, &at, start);
            hits.push(Hit {
                line: line + 1,
                col: at.col,
                content: win.text,
                anchor: win.anchor,
                cut_left: win.cut_left,
                cut_right: win.cut_right,
            });
        }
    }
    hits
}
