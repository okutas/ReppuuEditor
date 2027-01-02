//! ファイルダイアログの指定。
//! 画面に出すのは platform の `FileDialog`。ここは、何を出すか(種類、最初のフォルダ・名前)を決める。

use std::path::{Path, PathBuf};

use reppuu_core::{CharCode, CodePageItem, EolKind};
use reppuu_platform::{
    CheckLink, CheckRule, ChoiceDialogSpec, DialogExtra, DialogSpec, ExtraValue, FileFilter,
    PickListDialogSpec,
};
use reppuu_view::strings;

use crate::config::DialogStart;

/// 文字コードの一覧で選んだもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharsetPick {
    /// 「自動選択」(開くと Grep の一覧だけにある)
    Auto,
    Code(CharCode),
    /// 「コードページ...」(このあと、コードページを選ぶダイアログを出す)
    CodePageDialog,
}

/// 文字コードの一覧(開く・名前を付けて保存・文字コードの指定・Grep パネルで共通)。
/// 並びは、必要に応じて先頭に「自動選択」を置き、`CharCode::ALL_LISTED`、
/// 現在の文字コードがコードページであればその行、最後に「コードページ...」の順
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharsetList {
    /// 先頭に「自動選択」を置くか
    auto: bool,
    /// 今の文字コードがコードページのときの、その番号
    current_code_page: Option<u16>,
}

impl CharsetList {
    /// `current` は現在の文字コード(コードページのときだけ、その行を追加する)
    pub fn new(auto: bool, current: Option<CharCode>) -> CharsetList {
        let current_code_page = match current {
            Some(CharCode::CodePage(n)) => Some(n),
            _ => None,
        };
        CharsetList {
            auto,
            current_code_page,
        }
    }

    /// 一覧の項目(並びのとおり)
    fn picks(self) -> Vec<CharsetPick> {
        let mut picks = Vec::new();
        if self.auto {
            picks.push(CharsetPick::Auto);
        }
        picks.extend(CharCode::ALL_LISTED.iter().map(|&c| CharsetPick::Code(c)));
        if let Some(n) = self.current_code_page {
            picks.push(CharsetPick::Code(CharCode::CodePage(n)));
        }
        picks.push(CharsetPick::CodePageDialog);
        picks
    }

    /// 一覧に出す名前(並びのとおり。コードページの行は `CP1251` の形)
    pub fn names(self) -> Vec<String> {
        self.picks()
            .into_iter()
            .map(|p| match p {
                CharsetPick::Auto => strings::charset_auto().to_string(),
                CharsetPick::Code(c) => c.recorded_dialog_name().into_owned(),
                CharsetPick::CodePageDialog => strings::charset_code_page_item().to_string(),
            })
            .collect()
    }

    /// 選んだ番号から、選んだもの(範囲外は `None`)
    pub fn pick(self, index: usize) -> Option<CharsetPick> {
        self.picks().get(index).copied()
    }

    /// `current`(`None` は自動選択)を選んだ状態にするときの番号(一覧に無ければ先頭)
    pub fn index_of(self, current: Option<CharCode>) -> usize {
        let want = current.map_or(CharsetPick::Auto, CharsetPick::Code);
        self.picks().iter().position(|&p| p == want).unwrap_or(0)
    }

    /// 一覧の各項目に対する BOM チェックボックスの制御ルール(`names` と同じ並び・件数)。
    /// BOM 非対応の文字コード・自動選択・「コードページ...」では無効化する。
    /// 項目を選び直したときは、その文字コードの既定 BOM 状態にする
    pub fn bom_rules(self) -> Vec<CheckRule> {
        self.picks()
            .into_iter()
            .map(|p| match p {
                CharsetPick::Code(c) => CheckRule {
                    enabled: c.bom_allowed(),
                    default: c.bom_on_by_default(),
                },
                CharsetPick::Auto | CharsetPick::CodePageDialog => CheckRule {
                    enabled: false,
                    default: false,
                },
            })
            .collect()
    }
}

/// コードページの名前を、一覧の「名前」の列に出す形にする。OS の名前は番号で始まり、残りが丸括弧で囲まれている
/// (`932 (ANSI/OEM - 日本語 Shift-JIS)`)ので、番号の列と重ならないように、頭の番号と全体を囲む丸括弧を取る
/// (`ANSI/OEM - 日本語 Shift-JIS`)。頭が番号でない・括弧で全体が囲まれていない名前は、そのまま返す
pub fn code_page_display_name(name: &str) -> &str {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() == name.len() {
        return name;
    }
    let Some(inner) = rest
        .trim_start()
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
    else {
        return name;
    };
    // 先頭の「(」が、最後の「)」と対になっていること(`(a) b (c)` のような名前は囲まれていない)
    let mut depth = 0usize;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                let Some(d) = depth.checked_sub(1) else {
                    return name;
                };
                depth = d;
            }
            _ => {}
        }
    }
    let inner = inner.trim();
    if depth != 0 || inner.is_empty() {
        return name;
    }
    inner
}

/// コードページを選ぶダイアログの指定。`items` は OS のコードページの一覧、`current` は今の文字コード、
/// `ansi` は OS の既定の ANSI のコードページ。最初に選ぶ行は、今の文字コードがコードページならその番号、
/// そうでなければ `ansi`、どちらも無ければ先頭
pub fn code_page_spec(
    items: &[CodePageItem],
    current: Option<CharCode>,
    ansi: Option<u16>,
) -> PickListDialogSpec {
    let wanted = match current {
        Some(CharCode::CodePage(n)) => Some(n),
        _ => ansi,
    };
    let selected = wanted
        .and_then(|n| items.iter().position(|i| i.number == n))
        .unwrap_or(0);
    PickListDialogSpec {
        title: reppuu_config::tr(reppuu_config::Id::CodePageTitle).to_string(),
        filter_label: reppuu_config::tr(reppuu_config::Id::CodePageFilterLabel).to_string(),
        columns: [
            reppuu_config::tr(reppuu_config::Id::CodePageColNumber).to_string(),
            reppuu_config::tr(reppuu_config::Id::CodePageColName).to_string(),
        ],
        rows: items
            .iter()
            .map(|i| {
                [
                    i.number.to_string(),
                    code_page_display_name(&i.name).to_string(),
                ]
            })
            .collect(),
        selected,
        ok_text: reppuu_config::tr(reppuu_config::Id::DialogOk).to_string(),
        cancel_text: reppuu_config::tr(reppuu_config::Id::DialogCancel).to_string(),
        buttons: Vec::new(),
    }
}

/// 種類「ユーザー指定」のパターン: 開いているファイルの拡張子から `*.拡張子`。
/// 拡張子の無いファイル、無題の文書(`None`)、パターンにできない拡張子は `*.txt`。
/// `all_types` が真なら、拡張子に関わらず `*.*`(すべて)
pub fn user_pattern(current: Option<&Path>, all_types: bool) -> String {
    if all_types {
        return "*.*".to_string();
    }
    current
        .and_then(Path::extension)
        .and_then(|e| e.to_str())
        // ドットだけ(`memo.`)、空白・ワイルドカード・区切り(;)を含むものは、パターンにしない
        .filter(|e| {
            !e.is_empty() && !e.contains(|c: char| c.is_whitespace() || "*?;:/\\".contains(c))
        })
        .map_or_else(|| "*.txt".to_string(), |e| format!("*.{e}"))
}

fn filter(label: &str, pattern: &str) -> FileFilter {
    FileFilter {
        name: format!("{label} ({pattern})"),
        pattern: pattern.to_string(),
    }
}

/// 開いているファイルのフォルダ。無題なら None(OS の既定)
fn folder_of(current: Option<&Path>) -> Option<PathBuf> {
    current
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// 「開く」「名前を付けて保存」ダイアログの初期フォルダを返す(None は OS の既定)。
/// - `Current`: 開いているファイルのフォルダ
/// - `Recent`: 最近使ったフォルダの先頭(`recent`。無ければ開いているファイルのフォルダ)
/// - `Fixed`: 指定フォルダ(`fixed`。空または `exists` が false なら開いているファイルのフォルダ)
pub fn start_folder(
    start: DialogStart,
    current: Option<&Path>,
    recent: Option<&Path>,
    fixed: &str,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let chosen = match start {
        DialogStart::Current => None,
        DialogStart::Recent => recent.map(Path::to_path_buf),
        DialogStart::Fixed => {
            let fixed = Path::new(fixed.trim());
            (!fixed.as_os_str().is_empty() && exists(fixed)).then(|| fixed.to_path_buf())
        }
    };
    chosen.or_else(|| folder_of(current))
}

/// 開く: 「すべてのファイル」「テキストファイル」の順(先頭が既定)。最初のフォルダは `folder`。
/// 文字コードセットの一覧を追加する(`CharsetList`。先頭は「自動選択」で、既定)
pub fn open_spec(folder: Option<&Path>) -> DialogSpec {
    let options = CharsetList::new(true, None).names();
    DialogSpec {
        title: strings::dialog_open_title().to_string(),
        filters: vec![
            filter(strings::filter_all(), "*.*"),
            filter(strings::filter_text(), "*.txt"),
        ],
        folder: folder.map(Path::to_path_buf),
        file_name: None,
        default_ext: None,
        extras: vec![DialogExtra::Choice {
            label: strings::dialog_charset_label().to_string(),
            options,
            selected: 0,
        }],
    }
}

/// 「開く」ダイアログに、`open_spec` の項目に加えて最近のファイル・フォルダなどを追加したもの。
/// 並び: 読み取り専用チェック(初期状態は `view_mode`)、文字コードセット、最近のファイル(`files`)、最近のフォルダ(`folders`)。
/// 一覧は空でも追加する。初期フォルダは `folder`
pub fn open_spec_full(
    folder: Option<&Path>,
    view_mode: bool,
    files: &[String],
    folders: &[String],
) -> DialogSpec {
    let mut spec = open_spec(folder);
    spec.extras.insert(
        0,
        DialogExtra::Check {
            label: strings::dialog_read_only_label().to_string(),
            checked: view_mode,
            link: None,
        },
    );
    spec.extras.push(DialogExtra::PickFile {
        label: strings::dialog_recent_file_label().to_string(),
        options: files.to_vec(),
    });
    spec.extras.push(DialogExtra::PickFolder {
        label: strings::dialog_recent_folder_label().to_string(),
        options: folders.to_vec(),
    });
    spec
}

/// 「開く」のダイアログの結果(`open_spec_full`)から、「読み取り専用ファイルとして開く」のチェックの状態を求める
pub fn open_view_mode(extras: &[ExtraValue]) -> bool {
    matches!(
        extras.iter().find(|e| matches!(e, ExtraValue::Check(_))),
        Some(ExtraValue::Check(true))
    )
}

/// 「開く」ダイアログの結果(`open_spec`・`open_spec_full` の追加項目)から文字コードの選択結果を求める。
/// 項目の並びに依らず、最初の選択リスト項目(文字コードセット)を読む。読めなければ自動選択
pub fn open_pick(extras: &[ExtraValue]) -> CharsetPick {
    match extras.iter().find(|e| matches!(e, ExtraValue::Choice(_))) {
        Some(ExtraValue::Choice(i)) => CharsetList::new(true, None)
            .pick(*i)
            .unwrap_or(CharsetPick::Auto),
        _ => CharsetPick::Auto,
    }
}

/// 名前を付けて保存: 「ユーザー指定」「テキストファイル」「すべてのファイル」の順(先頭が既定)。
/// 最初の名前は開いているファイルの名前(無題なら空欄)。既定の拡張子は txt。
/// 最初のフォルダーは `folder`。`all_types` が真なら、種類「ユーザー指定」を `*.*` にする
pub fn save_spec(current: Option<&Path>, folder: Option<&Path>, all_types: bool) -> DialogSpec {
    DialogSpec {
        title: strings::dialog_save_title().to_string(),
        filters: vec![
            filter(strings::filter_user(), &user_pattern(current, all_types)),
            filter(strings::filter_text(), "*.txt"),
            filter(strings::filter_all(), "*.*"),
        ],
        folder: folder.map(Path::to_path_buf),
        file_name: current
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned()),
        default_ext: Some("txt".to_string()),
        extras: Vec::new(),
    }
}

/// 「名前を付けて保存」の指定に、文字コード・BOM・改行コードの項目を追加する。
/// 初期値は現在の文書の文字コード・BOM、改行は「変換なし」。
/// 追加項目の並び: [文字コード(自動選択なし)、BOM(文字コードに連動)、改行コード]
pub fn save_spec_with_charset(
    current: Option<&Path>,
    folder: Option<&Path>,
    all_types: bool,
    code: CharCode,
    bom: bool,
) -> DialogSpec {
    let mut spec = save_spec(current, folder, all_types);
    let list = CharsetList::new(false, Some(code));
    spec.extras = vec![
        DialogExtra::Choice {
            label: strings::dialog_charset_label().to_string(),
            options: list.names(),
            selected: list.index_of(Some(code)),
        },
        DialogExtra::Check {
            label: strings::dialog_bom_label().to_string(),
            checked: bom && code.bom_allowed(),
            link: Some(CheckLink {
                choice: 0,
                rules: list.bom_rules(),
            }),
        },
        DialogExtra::Choice {
            label: strings::dialog_eol_label().to_string(),
            options: strings::save_eol_options()
                .iter()
                .map(ToString::to_string)
                .collect(),
            selected: 0,
        },
    ];
    spec
}

/// 「名前を付けて保存」のダイアログで選んだ、文字コード・BOM・改行コード
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveChoice {
    pub code: CharCode,
    pub bom: bool,
    /// None は「変換なし」
    pub eol: Option<EolKind>,
}

/// 「名前を付けて保存」のダイアログで選んだもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveReply {
    pub choice: SaveChoice,
    /// 「コードページ...」が選ばれた(`choice.code` は今の文書の値のまま。コードページを選んで、入れ替える)
    pub code_page_dialog: bool,
}

/// `save_spec_with_charset` の結果から、選んだ値を求める。読めないときは `fallback`(今の文書の値)
pub fn save_choice(extras: &[ExtraValue], fallback: SaveChoice) -> SaveReply {
    let pick = match extras.first() {
        Some(ExtraValue::Choice(i)) => CharsetList::new(false, Some(fallback.code)).pick(*i),
        _ => None,
    };
    let code_page_dialog = pick == Some(CharsetPick::CodePageDialog);
    let code = match pick {
        Some(CharsetPick::Code(c)) => c,
        _ => fallback.code,
    };
    let bom = match extras.get(1) {
        Some(ExtraValue::Check(b)) => *b && code.bom_allowed(),
        _ => fallback.bom,
    };
    let eol = match extras.get(2) {
        // 0 は「変換なし」。1〜3 は CR+LF、LF、CR
        Some(ExtraValue::Choice(1)) => Some(EolKind::Crlf),
        Some(ExtraValue::Choice(2)) => Some(EolKind::Lf),
        Some(ExtraValue::Choice(3)) => Some(EolKind::Cr),
        Some(ExtraValue::Choice(_)) => None,
        _ => fallback.eol,
    };
    SaveReply {
        choice: SaveChoice { code, bom, eol },
        code_page_dialog,
    }
}

/// 「文字コードの指定」のダイアログ。最初は今の文書の文字コードと BOM
pub fn charset_dialog_spec(code: CharCode, bom: bool) -> ChoiceDialogSpec {
    let list = CharsetList::new(false, Some(code));
    ChoiceDialogSpec {
        title: strings::charset_dialog_title().to_string(),
        choice_label: strings::dialog_charset_label().to_string(),
        options: list.names(),
        selected: list.index_of(Some(code)),
        check_label: strings::dialog_bom_label().to_string(),
        checked: bom && code.bom_allowed(),
        rules: list.bom_rules(),
        ok_text: reppuu_config::tr(reppuu_config::Id::DialogOk).to_string(),
        cancel_text: reppuu_config::tr(reppuu_config::Id::DialogCancel).to_string(),
    }
}

/// 「文字コードの指定」ダイアログの選択インデックス `choice` から選択結果を求める。
/// `current` はダイアログ表示時の文字コード(一覧にコードページの行が含まれるかをこれで判定する)
pub fn charset_dialog_pick(current: CharCode, choice: usize) -> CharsetPick {
    CharsetList::new(false, Some(current))
        .pick(choice)
        .unwrap_or(CharsetPick::Code(current))
}

#[cfg(test)]
#[path = "../../../test/app/unit/dialogs/tests.rs"]
mod tests;
