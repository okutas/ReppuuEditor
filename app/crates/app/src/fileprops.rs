//! ファイルのプロパティに出す「項目: 値」の行を作る(画面を持たない関数)。
//! 値は、開いた・保存したときに覚えた印と、文書がすでに持っている数だけから作る
//! (本文を走査しない。文字の数は出さない)。値が分からない項目は出さない。

use std::path::PathBuf;

use reppuu_config::{Id, Lang, format_template, text};
use reppuu_core::{CharCode, EolCounts, EolKind};
use reppuu_platform::{DiskStamp, LocalTime};
use reppuu_search::grep::group_digits;
use reppuu_view::eol_name;

/// 行をつなぐ区切り(複数行の欄とクリップボードのため)
const LINE_BREAK: &str = "\r\n";
/// 項目の名前と値の間
const LABEL_SEP: &str = ": ";

/// 行に出す材料
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileProps {
    /// ファイルのパス。無題・Grep の結果は None
    pub path: Option<PathBuf>,
    /// 開いた・保存したときに覚えたファイルの印(無題と、取れなかったときは None)
    pub disk: Option<DiskStamp>,
    /// `disk` の更新日時を現地時刻にしたもの
    pub modified_local: Option<LocalTime>,
    pub code: CharCode,
    pub bom: bool,
    /// 文書が NEL・LS・PS を改行として扱うか
    pub unicode_eol: bool,
    pub input_eol: EolKind,
    /// 改行の種類ごとの数
    pub eol_counts: EolCounts,
    /// 論理行の数
    pub lines: usize,
    /// メモリの上の本文のバイト数(UTF-8)
    pub text_bytes: usize,
    pub type_name: String,
    /// タイプは一時的に適用しているか
    pub type_temp: bool,
    /// 本文か文字コードに変更がある
    pub modified: bool,
    pub view_mode: bool,
    pub forbidden: bool,
    pub loading: bool,
}

/// 「項目: 値」の 1 行
fn row(lang: Lang, label: Id, value: &str) -> String {
    format!("{}{LABEL_SEP}{value}", text(lang, label))
}

fn yes_no(lang: Lang, yes: bool) -> &'static str {
    text(
        lang,
        if yes {
            Id::FilePropsYes
        } else {
            Id::FilePropsNo
        },
    )
}

/// バイト数を 3 桁区切りにして、単位(`unit`)を付ける
fn bytes_text(lang: Lang, unit: Id, n: u64) -> String {
    format_template(text(lang, unit), &[&group_digits(n as usize)])
}

/// 現地時刻 `t` を `2026/11/19 12:34:56` の形にする(日英とも同じ)
fn time_text(t: &LocalTime) -> String {
    format!(
        "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// 改行の数の欄の値: 0 でない種類を `CRLF 120、LF 3` の形に。全部 0 なら「なし」
fn eol_counts_text(lang: Lang, c: &EolCounts) -> String {
    let parts: Vec<String> = [
        (EolKind::Crlf, c.crlf),
        (EolKind::Lf, c.lf),
        (EolKind::Cr, c.cr),
        (EolKind::Nel, c.nel),
        (EolKind::Ls, c.ls),
        (EolKind::Ps, c.ps),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(kind, n)| format!("{} {}", eol_name(kind), group_digits(n as usize)))
    .collect();
    if parts.is_empty() {
        text(lang, Id::FilePropsNone).to_string()
    } else {
        parts.join(text(lang, Id::FilePropsListSep))
    }
}

/// 状態の欄の値: 当たるものを区切ってつなぐ。無ければ「なし」
fn state_text(lang: Lang, p: &FileProps) -> String {
    let parts: Vec<&str> = [
        (p.modified, Id::FilePropsStateModified),
        (p.view_mode, Id::FilePropsStateView),
        (p.forbidden, Id::FilePropsStateForbidden),
        (p.loading, Id::FilePropsStateLoading),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, id)| text(lang, id))
    .collect();
    if parts.is_empty() {
        text(lang, Id::FilePropsNone).to_string()
    } else {
        parts.join(text(lang, Id::FilePropsListSep))
    }
}

/// 文字コードの欄の値: ステータスバーと同じ名前。BOM を持てる文字コードは、BOM の有無を添える
fn encoding_text(lang: Lang, p: &FileProps) -> String {
    let name = p.code.status_name();
    if p.code.bom_allowed() {
        let bom = if p.bom {
            Id::FilePropsBomWith
        } else {
            Id::FilePropsBomNone
        };
        format!("{name}{}", text(lang, bom))
    } else {
        name.to_string()
    }
}

/// 項目の行の並び(言語 `lang`)。無題・Grep の結果は、ファイル名の行(「(無題)」)のあと、
/// フォルダー・大きさ・更新日時・読み取り専用の行を出さない
pub(crate) fn file_properties_lines(p: &FileProps, lang: Lang) -> Vec<String> {
    let mut rows = Vec::new();
    match &p.path {
        Some(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            rows.push(row(lang, Id::FilePropsName, &name));
            if let Some(dir) = path.parent() {
                rows.push(row(lang, Id::FilePropsFolder, &dir.to_string_lossy()));
            }
            if let Some(disk) = &p.disk {
                rows.push(row(
                    lang,
                    Id::FilePropsSize,
                    &bytes_text(lang, Id::FilePropsBytes, disk.len),
                ));
                if let Some(t) = &p.modified_local {
                    rows.push(row(lang, Id::FilePropsModified, &time_text(t)));
                }
                rows.push(row(
                    lang,
                    Id::FilePropsReadOnly,
                    yes_no(lang, disk.read_only),
                ));
            }
        }
        None => rows.push(row(lang, Id::FilePropsName, text(lang, Id::Untitled))),
    }
    rows.push(row(lang, Id::FilePropsEncoding, &encoding_text(lang, p)));
    rows.push(row(
        lang,
        Id::FilePropsUnicodeEol,
        text(
            lang,
            if p.unicode_eol {
                Id::FilePropsOn
            } else {
                Id::FilePropsOff
            },
        ),
    ));
    rows.push(row(lang, Id::FilePropsInputEol, eol_name(p.input_eol)));
    rows.push(row(
        lang,
        Id::FilePropsEolCounts,
        &eol_counts_text(lang, &p.eol_counts),
    ));
    rows.push(row(lang, Id::FilePropsLines, &group_digits(p.lines)));
    rows.push(row(
        lang,
        Id::FilePropsTextSize,
        &bytes_text(lang, Id::FilePropsTextBytes, p.text_bytes as u64),
    ));
    let temp = if p.type_temp {
        text(lang, Id::FilePropsTempApplied)
    } else {
        ""
    };
    rows.push(row(
        lang,
        Id::FilePropsType,
        &format!("{}{temp}", p.type_name),
    ));
    rows.push(row(lang, Id::FilePropsState, &state_text(lang, p)));
    rows
}

/// ダイアログの欄とクリップボードに出す文字列(行を CRLF でつなぐ)
pub(crate) fn file_properties_text(p: &FileProps, lang: Lang) -> String {
    file_properties_lines(p, lang).join(LINE_BREAK)
}

#[cfg(test)]
#[path = "../../../test/app/unit/fileprops/tests.rs"]
mod tests;
