//! タイプ(ファイル種類)の決定・適用と、タイプ別設定の 2 つのダイアログ(Ctrl+4・Ctrl+5)。
//!
//! 文書を開いたとき・パスが変わったとき・新規作成時にファイル名からタイプを決定し、そのタイプの設定値
//! (折り返し・タブ幅・表示・新規作成時の文字コードなど)を適用する。タイプ別設定一覧の「一時適用」は、
//! 再読み込みまたはパス変更まで維持される。ダイアログのページ・グループ・項目定義は `TYPE_PAGES` に集約し、
//! ダイアログ生成・検証・差分抽出が同じテーブルを参照する。`Field` 項目の型・範囲は `reppuu_config` の
//! `TYPE_ITEMS` から生成する。
//! OK 時は変更項目のみを `types.toml` の該当タイプへ書き込み、全ウィンドウへ適用する。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use reppuu_config::{
    self as cfg, ColorSwitch, Id, Kind, Lang, SEPARATOR_CHAR, TYPE_ITEMS, TypeChange, TypeItem,
    TypeValues, language, plain_label, regex_keyword_ok, tr, trf, valid_separator_char,
};
use reppuu_core::{CharCode, Document, OpenMode};
use reppuu_platform::{
    COLUMN_FULL, COLUMN_LEFT, COLUMN_RIGHT, ColorItem, ColorUnifyTexts, ColorsTexts, EnableCond,
    EnableRule, FileFilter, FontChoice, KEYWORD_PICK_COUNT, KeywordPickDialog, ListAction,
    ListButtons, ListColumn, ListDialogSpec, ListHandlers, ListInput, ListRowControls,
    ListRowHandlers, NativeWindow, PathKind, SettingsAction, SettingsChecks, SettingsDialogSpec,
    SettingsField, SettingsGroup, SettingsInvalid, SettingsPage, SettingsValue, Theme,
};
use reppuu_syntax::{
    COMMENT_COLUMN_MAX, DEFAULT_ID, Field, Hue, KEYWORD_DICTS_MAX, OUTLINE_METHODS,
    REGEX_PER_TYPE_MAX, Setting, StringEscape, TypeDef,
};
use reppuu_view::strings;

use crate::alignstate::AlignPlan;
use crate::app::Win;
use crate::assoc;
use crate::colors::{ColorChanges, ColorSource, color_changes, colors_edit, toggle_changes};
use crate::complete_ui::config_relative_path;
use crate::config::TypeView;
use crate::edit::Notice;
use crate::exthelp::has_parent_ref;
use crate::importexport::ImportExport;
use crate::keyhelp;
use crate::manual::{self, HelpDialog};
use crate::recent::RestoreTarget;
use crate::save::{OpenRequest, OpenTarget};
use crate::settings_ui::{self, path_field, text_field, value_from_field};
use crate::typeexchange::{self, TypeExchange};
use crate::typefile_ui::TypeFiles;
use crate::typelist::{self, ListWork};

/// 今の文書のタイプ
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DocType {
    /// タイプの識別名(空なら「基本」)
    pub id: String,
    /// 一時適用か(開き直すか、名前が変わるまで続く)
    pub temp: bool,
}

/// 拡張子から今の決まり(ファイル名からタイプを引く決まり)でタイプを引くときの、仮のファイル名の幹
const TYPE_PROBE_STEM: &str = "file";

/// 起動引数 `-TYPE` の拡張子 `ext`(ドットなし)に当たるタイプの番号(どれにも当たらなければ「基本」)
pub(crate) fn type_index_for_ext(types: &reppuu_syntax::TypeTable, ext: &str) -> usize {
    types.index_for_name(&format!("{TYPE_PROBE_STEM}.{ext}"))
}

/// 起動引数 `-TYPE` の拡張子 `ext` に当たるタイプの、一時適用(どれにも当たらなければ「基本」の一時適用)
pub(crate) fn temp_type_for_ext(types: &reppuu_syntax::TypeTable, ext: &str) -> DocType {
    DocType {
        id: types.types()[type_index_for_ext(types, ext)].id.clone(),
        temp: true,
    }
}

/// ダイアログの部品 1 つ(ページの表の項目)。`Field` でない項目は、`TypeChange` で書く
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Field(Field),
    /// 設定の名前
    Name,
    /// 英語の画面で出す名前
    NameEn,
    /// ファイル拡張子
    Extensions,
    /// アウトライン解析方法のラジオ(標準ルール / ルールファイル)
    OutlineKind,
    /// 標準ルールの方式のコンボ
    OutlineMethod,
    /// ルールファイルの参照
    OutlineRuleFile,
    /// 正規表現キーワードの色分けの入り切り
    ColorRegex,
    /// 正規表現キーワードの一覧の編集
    RegexList,
    /// キーワードヘルプの辞書の一覧の編集(パス・説明)
    KeywordDicts,
    /// 正規表現キーワードは内蔵の正規表現で照らすことを伝える文(読み取りだけ)
    RegexEngineNote,
    /// 色指定の「URL」でクリッカブル URL になることを伝える文(読み取りだけ)
    RegexUrlNote,
    /// 色の表(編集するテーマ・色の一覧・一覧の下の部品・統一のボタン。表示の入り切りも持つ)
    Colors,
    /// 強調キーワードのセットの選択(1 つ目のコンボと「&2～10...」)
    KeywordPick,
    /// 「共通設定(&S)...」(書いて閉じて、共通設定を開く)
    KeywordCommon,
    /// タイプ別のフォントの選択(名前 `TypeFontFace` と大きさ `TypeFontSize` の 2 項目をまとめた部品)
    TypeFont,
    /// ブロック型のコメント(0・1)の始まり・終わり
    BlockStart(u8),
    BlockEnd(u8),
    /// 行型のコメント(0〜2)の文字・「桁」のチェック・桁
    LineStart(u8),
    LineColumnCheck(u8),
    LineColumn(u8),
    /// 文字列エスケープのコンボ・行内のみ・終了文字が無い場合行末まで
    StringEscape,
    StringSingleLine,
    StringToEol,
}

/// 「共通設定(&S)...」のボタンの番号(押すと書いて閉じ、共通設定を開く)
pub(crate) const ACTION_COMMON_KEYWORDS: u32 = 1;

/// 枠: (題。無ければ枠なし, 列, 項目)
pub(crate) struct GroupDef {
    pub(crate) title: Option<Id>,
    pub(crate) column: usize,
    pub(crate) items: &'static [Item],
}

/// ページ 1 つ
pub(crate) struct PageDef {
    pub(crate) title: Id,
    pub(crate) groups: &'static [GroupDef],
}

const fn field(f: Field) -> Item {
    Item::Field(f)
}

/// タイプ別設定のダイアログのページ。カラーのページは、スクリーンとウィンドウの間に入る
pub(crate) const TYPE_PAGES: &[PageDef] = &[
    PageDef {
        title: Id::TypePageScreen,
        groups: &[
            GroupDef {
                title: None,
                column: COLUMN_FULL,
                items: &[Item::Name, Item::NameEn, Item::Extensions],
            },
            GroupDef {
                title: Some(Id::TypeGroupLayout),
                column: COLUMN_LEFT,
                items: &[
                    field(Field::WrapMode),
                    field(Field::WrapColumn),
                    field(Field::TabWidth),
                    field(Field::TsvMode),
                    field(Field::InsertSpaces),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupOutline),
                column: COLUMN_RIGHT,
                items: &[
                    Item::OutlineKind,
                    Item::OutlineMethod,
                    Item::OutlineRuleFile,
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupCsv),
                column: COLUMN_RIGHT,
                items: &[
                    field(Field::CsvDelimiter),
                    field(Field::CsvQuote),
                    field(Field::CsvColumnColors),
                    field(Field::CsvHeader),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupLineBreaking),
                column: COLUMN_RIGHT,
                items: &[
                    field(Field::WordWrap),
                    field(Field::KinsokuHead),
                    field(Field::KinsokuHeadChars),
                    field(Field::KinsokuTail),
                    field(Field::KinsokuTailChars),
                    field(Field::HangPunctuation),
                    field(Field::HangEol),
                    field(Field::HideHangingMargin),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupIndent),
                column: COLUMN_LEFT,
                items: &[
                    field(Field::AutoIndent),
                    field(Field::AutoIndentZenkakuSpace),
                    field(Field::SmartIndent),
                    field(Field::IndentChars),
                    field(Field::WrapIndent),
                    field(Field::TrimOnNewline),
                    field(Field::DetectIndentStyle),
                ],
            },
        ],
    },
    PageDef {
        title: Id::TypePageColor,
        groups: &[
            GroupDef {
                title: Some(Id::TypeGroupColors),
                column: COLUMN_LEFT,
                items: &[Item::Colors],
            },
            GroupDef {
                title: Some(Id::TypeGroupKeywords),
                column: COLUMN_RIGHT,
                items: &[Item::KeywordPick, Item::KeywordCommon],
            },
            GroupDef {
                title: Some(Id::TypeGroupComments),
                column: COLUMN_RIGHT,
                items: &[
                    Item::BlockStart(0),
                    Item::BlockEnd(0),
                    Item::BlockStart(1),
                    Item::BlockEnd(1),
                    Item::LineStart(0),
                    Item::LineColumnCheck(0),
                    Item::LineColumn(0),
                    Item::LineStart(1),
                    Item::LineColumnCheck(1),
                    Item::LineColumn(1),
                    Item::LineStart(2),
                    Item::LineColumnCheck(2),
                    Item::LineColumn(2),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupEscape),
                column: COLUMN_RIGHT,
                items: &[
                    Item::StringEscape,
                    Item::StringSingleLine,
                    Item::StringToEol,
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupHeredoc),
                column: COLUMN_RIGHT,
                items: &[field(Field::Heredoc)],
            },
        ],
    },
    PageDef {
        title: Id::TypePageWindow,
        groups: &[
            GroupDef {
                title: Some(Id::TypeGroupEncoding),
                column: COLUMN_LEFT,
                items: &[
                    field(Field::NewEol),
                    field(Field::NewBom),
                    field(Field::NewEncoding),
                    field(Field::NewCodePage),
                    field(Field::PreferCesu8),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupIme),
                column: COLUMN_RIGHT,
                items: &[field(Field::ImeSwitch), field(Field::ImeState)],
            },
            GroupDef {
                title: Some(Id::TypeGroupLineNumber),
                column: COLUMN_LEFT,
                items: &[field(Field::LineNumberUnit), field(Field::LineNumberDigits)],
            },
            GroupDef {
                title: Some(Id::TypeGroupSeparator),
                column: COLUMN_LEFT,
                items: &[
                    field(Field::LineNumberSeparator),
                    field(Field::LineNumberSeparatorChar),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupDisplay),
                column: COLUMN_RIGHT,
                items: &[
                    field(Field::UseTypeFont),
                    Item::TypeFont,
                    field(Field::CharSpacing),
                    field(Field::LineSpacing),
                    field(Field::TabMark),
                    field(Field::TabMarkText),
                    field(Field::VerticalLines),
                ],
            },
            GroupDef {
                title: Some(Id::TypeGroupWindow),
                column: COLUMN_FULL,
                items: &[field(Field::DocIcon)],
            },
        ],
    },
    PageDef {
        title: Id::TypePageBackground,
        groups: &[GroupDef {
            title: Some(Id::TypeGroupBackground),
            column: COLUMN_FULL,
            items: &[
                field(Field::BackgroundImage),
                field(Field::BackgroundPosition),
                field(Field::BackgroundOffsetX),
                field(Field::BackgroundOffsetY),
                field(Field::BackgroundRepeatX),
                field(Field::BackgroundRepeatY),
                field(Field::BackgroundScrollX),
                field(Field::BackgroundScrollY),
                field(Field::BackgroundOpacity),
            ],
        }],
    },
    PageDef {
        title: Id::TypePageSupport,
        groups: &[
            GroupDef {
                title: Some(Id::TypeGroupComplete),
                column: COLUMN_FULL,
                items: &[
                    field(Field::WordFile),
                    field(Field::CompleteIgnoreCase),
                    field(Field::CompleteFromFile),
                    field(Field::CompleteKeywords),
                ],
            },
            GroupDef {
                title: Some(Id::GroupExtHelp),
                column: COLUMN_FULL,
                items: &[field(Field::ExtHelp)],
            },
            GroupDef {
                title: Some(Id::GroupExtHtmlHelp),
                column: COLUMN_FULL,
                items: &[field(Field::ExtHtmlHelp), field(Field::HtmlHelpSingle)],
            },
            GroupDef {
                title: Some(Id::TypeGroupSmartIndent),
                column: COLUMN_FULL,
                items: &[
                    field(Field::SmartIndentIgnoreStrings),
                    field(Field::SmartIndentIgnoreComments),
                    field(Field::SmartIndentSplitUndo),
                ],
            },
            GroupDef {
                title: Some(Id::GroupSaving),
                column: COLUMN_FULL,
                items: &[field(Field::ConfirmMixedEol)],
            },
        ],
    },
    PageDef {
        title: Id::TypePageRegex,
        groups: &[GroupDef {
            title: Some(Id::TypeGroupRegex),
            column: COLUMN_FULL,
            items: &[
                Item::ColorRegex,
                Item::RegexEngineNote,
                Item::RegexList,
                Item::RegexUrlNote,
            ],
        }],
    },
    PageDef {
        title: Id::TypePageKeywordHelp,
        groups: &[GroupDef {
            title: Some(Id::TypeGroupKeywordHelp),
            column: COLUMN_FULL,
            items: &[
                field(Field::KeywordHelp),
                Item::KeywordDicts,
                field(Field::KeywordHelpAll),
                field(Field::KeywordHelpShowWord),
                field(Field::KeywordHelpPrefix),
                field(Field::KeywordHelpMenu),
            ],
        }],
    },
];

/// ダイアログの部品の並び(`type_dialog_spec` の部品の通し番号と同じ)
pub(crate) fn dialog_items() -> Vec<Item> {
    TYPE_PAGES
        .iter()
        .flat_map(|p| p.groups.iter())
        .flat_map(|g| g.items.iter().copied())
        .collect()
}

thread_local! {
    /// タイプ別設定のダイアログで最後に見たページ(タイプによらず 1 つ。同じプロセスの中だけ。
    /// 共通設定のダイアログのものとは別で、設定ファイルにも履歴にも書かない)
    static LAST_PAGE: Rc<Cell<usize>> = Rc::default();
}

/// 次にタイプ別設定のダイアログを開くときのページを、『支援』にする(外部ヘルプの設定を促すとき)
pub(crate) fn set_first_type_page_support() {
    if let Some(index) = TYPE_PAGES
        .iter()
        .position(|p| p.title == Id::TypePageSupport)
    {
        LAST_PAGE.with(|p| p.set(index));
    }
}

/// 名前・英語名の入力欄の文字数上限、拡張子、その他のインデント対象文字、行番号区切りの文字、正規表現
const NAME_MAX_LEN: usize = 64;
const EXTENSIONS_MAX_LEN: usize = 256;
const INDENT_CHARS_MAX_LEN: usize = 63;
const SEPARATOR_CHAR_MAX_LEN: usize = 1;
const REGEX_MAX_LEN: usize = 1000;

fn label_of(item: &TypeItem) -> String {
    tr(item.label).to_string()
}

/// 選択肢の値の表示名(`<元>.<値>` の ID が表にあればそれ、無ければ値そのまま)
fn option_label(item: &TypeItem, option: &str) -> String {
    let base = cfg::option_label_base(item);
    if base.is_empty() {
        return option.to_string();
    }
    Id::from_name(&format!("{base}.{option}"))
        .map_or_else(|| option.to_string(), |id| tr(id).to_string())
}

fn text_input(label: String, value: &str, max_len: usize) -> SettingsField {
    SettingsField::Text {
        label,
        value: value.to_string(),
        max_len,
    }
}

fn field_of(values: &TypeValues, field: Field) -> SettingsField {
    let item = &TYPE_ITEMS[field as usize];
    let label = label_of(item);
    match item.kind {
        Kind::Int { min, max } => SettingsField::Number {
            label,
            value: values.int(field),
            min,
            max,
            unit: String::new(),
        },
        Kind::Choice(options) => {
            let selected = options
                .iter()
                .position(|o| *o == values.text(field))
                .unwrap_or(0);
            let labels = options.iter().map(|o| option_label(item, o)).collect();
            if field == Field::LineNumberSeparator {
                SettingsField::Radio {
                    label: String::new(),
                    options: labels,
                    selected,
                }
            } else if field == Field::LineNumberUnit {
                SettingsField::Radio {
                    label,
                    options: labels,
                    selected,
                }
            } else {
                SettingsField::Choice {
                    label,
                    options: labels,
                    selected,
                }
            }
        }
        Kind::Text | Kind::TextOrEmpty => match field {
            Field::WordFile | Field::BackgroundImage => {
                path_field(label, values.text(field), PathKind::File)
            }
            Field::ExtHelp => path_field(label, values.text(field), PathKind::HelpFile),
            Field::ExtHtmlHelp => path_field(label, values.text(field), PathKind::HtmlHelpFile),
            Field::IndentChars => text_input(label, values.text(field), INDENT_CHARS_MAX_LEN),
            Field::TabMarkText => text_input(label, values.text(field), cfg::TAB_MARK_TEXT_MAX),
            Field::VerticalLines => {
                text_input(label, values.text(field), cfg::VERTICAL_LINES_TEXT_MAX)
            }
            // 禁則の文字の欄は、ラベルを出さない(チェックの次に置く)
            Field::KinsokuHeadChars | Field::KinsokuTailChars => text_input(
                String::new(),
                values.text(field),
                cfg::KINSOKU_CHARS_MAX_LEN,
            ),
            Field::LineNumberSeparatorChar => {
                text_input(label, values.text(field), SEPARATOR_CHAR_MAX_LEN)
            }
            _ => text_field(label, values.text(field)),
        },
        _ => {
            let value = values.bool(field);
            // 入力補完の候補の 3 つは、枠の幅に収まる限り同じ行に並べる
            if matches!(
                field,
                Field::CompleteIgnoreCase | Field::CompleteFromFile | Field::CompleteKeywords
            ) {
                SettingsField::InlineCheck { label, value }
            } else {
                SettingsField::Check { label, value }
            }
        }
    }
}

/// 標準ルールの方式(`rule` 以外の方式。コンボの並び)
fn standard_outlines() -> Vec<&'static str> {
    OUTLINE_METHODS
        .iter()
        .copied()
        .filter(|m| *m != "rule")
        .collect()
}

/// 方式の表示名(`type.outline_method.<名前>`)
fn outline_label(method: &str) -> String {
    Id::from_name(&format!("type.outline_method.{method}"))
        .map_or_else(|| method.to_string(), |id| tr(id).to_string())
}

/// 色の項目の表示名(`color.<名前>`)
fn hue_label(hue: Hue) -> String {
    Id::from_name(&format!("color.{}", hue.name()))
        .map_or_else(|| hue.name().to_string(), |id| tr(id).to_string())
}

/// 設定ファイルの 1 項目 `色名 /パターン/k` を、一覧の 1 行(正規表現の書き方・色の番号)にする
pub(crate) fn regex_row(entry: &str) -> Option<Vec<String>> {
    let entry = entry.trim();
    let split = entry.find(char::is_whitespace)?;
    let hue = Hue::from_name(&entry[..split])?;
    Some(vec![
        entry[split..].trim().to_string(),
        hue.index().to_string(),
    ])
}

/// 一覧の 1 行を、設定ファイルの 1 項目にする(色の番号が正しくなければ None)
pub(crate) fn regex_entry(row: &[String]) -> Option<String> {
    let pattern = row.first()?.trim();
    let hue = Hue::from_index(row.get(1)?.trim().parse().ok()?)?;
    Some(format!("{} {pattern}", hue.name()))
}

/// 一覧の 1 行が、正規表現キーワードの項目にできるか(書き方・色の番号・正規表現が組めること)
pub(crate) fn regex_row_ok(row: &[String]) -> bool {
    regex_entry(row).is_some_and(|e| regex_keyword_ok(&e))
}

/// 一覧の編集で行にするときの検査(部品の通し番号 `n`、行の内容)。誤りならエラーメッセージを返す
pub(crate) fn check_type_row(n: usize, row: &[String]) -> Option<String> {
    if dialog_items().get(n) != Some(&Item::RegexList) {
        return None;
    }
    (!regex_row_ok(row)).then(|| tr(Id::TypeInvalidRegex).to_string())
}

/// 辞書のパスの入力欄の文字数の上限
const DICT_PATH_MAX_LEN: usize = 1024;

/// キーワードヘルプの辞書の一覧の部品。行は パス・説明(説明は、ページを開くときに `fill_dict_descriptions` が入れる)
fn keyword_dict_list(def: &TypeDef) -> SettingsField {
    let button = |id: Id| Some(tr(id).to_string());
    SettingsField::List {
        label: tr(Id::TypeKeywordHelpDicts).to_string(),
        columns: vec![
            ListColumn {
                title: tr(Id::KeywordDictColumnPath).to_string(),
                width_pct: 55,
            },
            ListColumn {
                title: tr(Id::KeywordDictColumnDescription).to_string(),
                width_pct: 45,
            },
        ],
        inputs: vec![
            ListInput::File {
                label: tr(Id::KeywordDictInputPath).to_string(),
                max_len: DICT_PATH_MAX_LEN,
                title: keyhelp::browse_title(),
                filters: vec![
                    FileFilter {
                        name: tr(Id::FilterKeywordDict).to_string(),
                        pattern: KEYWORD_DICT_PATTERN.to_string(),
                    },
                    FileFilter {
                        name: tr(Id::FilterAllFiles).to_string(),
                        pattern: ALL_FILES_PATTERN.to_string(),
                    },
                ],
            },
            ListInput::ReadOnly,
        ],
        rows: def
            .keyword_help_dicts
            .iter()
            .map(|p| vec![p.clone(), String::new()])
            .collect(),
        buttons: ListButtons {
            first: button(Id::TypeRegexFirst),
            up: button(Id::TypeRegexUp),
            down: button(Id::TypeRegexDown),
            last: button(Id::TypeRegexLast),
            insert: button(Id::TypeRegexInsert),
            append: button(Id::TypeRegexAppend),
            update: button(Id::TypeRegexUpdate),
            delete: button(Id::TypeRegexDelete),
        },
        // 20 個に達したあとの追加も押せるようにし、「これ以上登録できません」と通知する
        max_rows: KEYWORD_DICTS_MAX + 1,
        exchange: Some(typeexchange::dicts_buttons()),
    }
}

/// 辞書を選ぶときの種類のパターン
const KEYWORD_DICT_PATTERN: &str = "*.khp;*.txt";
/// すべてのファイルのパターン
const ALL_FILES_PATTERN: &str = "*.*";

/// ダイアログにある辞書の一覧の説明列に、辞書 1 行目の説明を入れる(`describe` は、パス設定の文字から説明を作る)。
/// ページを開くときに行う(ダイアログの中で足した・替えた行の説明は、空のまま)
pub(crate) fn fill_dict_descriptions(
    spec: &mut SettingsDialogSpec,
    describe: &dyn Fn(&str) -> String,
) {
    let at = index_of_item(Item::KeywordDicts);
    let field = at.and_then(|n| {
        spec.pages
            .iter_mut()
            .flat_map(|p| p.groups.iter_mut())
            .flat_map(|g| g.fields.iter_mut())
            .nth(n)
    });
    if let Some(SettingsField::List { rows, .. }) = field {
        for row in rows {
            if let Some(path) = row.first().cloned() {
                row.resize(keyhelp::COL_DESCRIPTION + 1, String::new());
                row[keyhelp::COL_DESCRIPTION] = describe(&path);
            }
        }
    }
}

/// 辞書の一覧で行を足す・更新するときに、今の行の並びも見る検査(部品の通し番号 `n`、今の行の並び、
/// 更新する行の番号(挿入・追加は None)、入力欄の内容)。追加できなければエラーメッセージを返す
pub(crate) fn check_type_list(
    n: usize,
    rows: &[Vec<String>],
    updating: Option<usize>,
    row: &[String],
) -> Option<String> {
    if dialog_items().get(n) != Some(&Item::KeywordDicts) {
        return None;
    }
    keyhelp::check_row(rows, row, updating)
}

fn regex_list(def: &TypeDef) -> SettingsField {
    let button = |id: Id| Some(tr(id).to_string());
    SettingsField::List {
        label: String::new(),
        columns: vec![
            ListColumn {
                title: tr(Id::TypeRegexColumnPattern).to_string(),
                width_pct: 62,
            },
            ListColumn {
                title: tr(Id::TypeRegexColumnColor).to_string(),
                width_pct: 38,
            },
        ],
        inputs: vec![
            ListInput::Text {
                label: tr(Id::TypeRegexPattern).to_string(),
                max_len: REGEX_MAX_LEN,
            },
            ListInput::Choice {
                label: tr(Id::TypeRegexColor).to_string(),
                options: (0..).map_while(Hue::from_index).map(hue_label).collect(),
            },
        ],
        rows: def
            .regex_keywords
            .iter()
            .filter_map(|e| regex_row(e))
            .collect(),
        buttons: ListButtons {
            first: button(Id::TypeRegexFirst),
            up: button(Id::TypeRegexUp),
            down: button(Id::TypeRegexDown),
            last: button(Id::TypeRegexLast),
            insert: button(Id::TypeRegexInsert),
            append: button(Id::TypeRegexAppend),
            update: button(Id::TypeRegexUpdate),
            delete: button(Id::TypeRegexDelete),
        },
        max_rows: REGEX_PER_TYPE_MAX,
        exchange: Some(typeexchange::regex_buttons()),
    }
}

/// ブロック型のコメントの文言(始まり・終わり)
const BLOCK_LABELS: [(Id, Id); 2] = [
    (Id::TypeBlockStart1, Id::TypeBlockEnd1),
    (Id::TypeBlockStart2, Id::TypeBlockEnd2),
];
/// 行型のコメントの文言(文字・桁)
const LINE_LABELS: [(Id, Id); 3] = [
    (Id::TypeLineComment1, Id::TypeLineColumn1),
    (Id::TypeLineComment2, Id::TypeLineColumn2),
    (Id::TypeLineComment3, Id::TypeLineColumn3),
];
/// 文字列エスケープの選択肢の文言(`StringEscape::ALL` の並び)
const ESCAPE_LABELS: [Id; 5] = [
    Id::TypeEscapeC,
    Id::TypeEscapePlsql,
    Id::TypeEscapeHtml,
    Id::TypeEscapeCsharp,
    Id::TypeEscapePython,
];
/// コメントの入力欄の文字数の上限
const COMMENT_MAX_LEN: usize = 16;

/// 色の表の部品の文言
fn colors_texts() -> ColorsTexts {
    let s = |id: Id| tr(id).to_string();
    ColorsTexts {
        name_column: s(Id::TypeColorColumnName),
        fg_column: s(Id::TypeColorColumnFg),
        bg_column: s(Id::TypeColorColumnBg),
        toggle_label: s(Id::TypeColorToggle),
        bold_label: s(Id::TypeColorBold),
        underline_label: s(Id::TypeColorUnderline),
        fg_button: s(Id::TypeColorFgButton),
        bg_button: s(Id::TypeColorBgButton),
        unify_fg_button: s(Id::TypeColorUnifyFg),
        unify_bg_button: s(Id::TypeColorUnifyBg),
        unify: ColorUnifyTexts {
            title_fg: s(Id::TypeColorUnifyTitleFg),
            title_bg: s(Id::TypeColorUnifyTitleBg),
            prompt: s(Id::TypeColorUnifyPrompt),
            unified_label: s(Id::TypeColorUnifyColor),
            fg_label: s(Id::TypeColorUnifyFg1),
            bg_label: s(Id::TypeColorUnifyBg1),
            check_all_text: s(Id::TypeColorUnifyCheckAll),
            uncheck_all_text: s(Id::TypeColorUnifyUncheckAll),
            ok_text: s(Id::DialogOk),
            cancel_text: s(Id::DialogCancel),
        },
    }
}

/// 強調キーワードの設定の小さなダイアログの文言。欄のラベルの番号は、最後の桁をアクセスキーにする(1〜9 は `&1`、10 は `1&0`)
fn keyword_pick_dialog() -> KeywordPickDialog {
    KeywordPickDialog {
        title: tr(Id::TypeKeywordPickTitle).to_string(),
        ok_text: tr(Id::DialogOk).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        labels: (1..=KEYWORD_PICK_COUNT)
            .map(|n| {
                let number = if n < 10 {
                    format!("&{n}")
                } else {
                    format!("{}&{}", n / 10, n % 10)
                };
                trf(Id::TypeKeywordPickLabel, &[&number])
            })
            .collect(),
    }
}

/// 項目 `item` の部品。`def` はそのタイプの定義、`values` は今効いている値、`colors` は色の表の元
fn item_field(
    item: Item,
    def: &TypeDef,
    values: &TypeValues,
    colors: &ColorSource,
) -> SettingsField {
    match item {
        Item::Field(f) => field_of(values, f),
        Item::Name => text_input(tr(Id::TypeName).to_string(), &def.name, NAME_MAX_LEN),
        Item::NameEn => text_input(
            tr(Id::TypeNameEn).to_string(),
            def.name_en.as_deref().unwrap_or_default(),
            NAME_MAX_LEN,
        ),
        Item::Extensions => text_input(
            tr(Id::TypeExtensions).to_string(),
            &def.extensions,
            EXTENSIONS_MAX_LEN,
        ),
        // ファイルの方式が `rule` のときは、ラジオをルールファイルにし、方式のコンボは先頭を選ぶ
        Item::OutlineKind => SettingsField::Radio {
            label: String::new(),
            options: vec![
                tr(Id::TypeOutlineStandard).to_string(),
                tr(Id::TypeOutlineRuleFile).to_string(),
            ],
            selected: usize::from(def.outline == "rule"),
        },
        Item::OutlineMethod => {
            let methods = standard_outlines();
            SettingsField::Choice {
                label: String::new(),
                options: methods.iter().map(|m| outline_label(m)).collect(),
                selected: methods.iter().position(|m| *m == def.outline).unwrap_or(0),
            }
        }
        Item::OutlineRuleFile => {
            let value = def.outline_rule_file.as_deref().unwrap_or_default();
            let SettingsField::Path {
                value, kind, title, ..
            } = path_field(
                tr(Id::TypeOutlineRuleFile).to_string(),
                value,
                PathKind::File,
            )
            else {
                unreachable!("path_field は参照の部品を返す")
            };
            SettingsField::Path {
                label: String::new(),
                value,
                kind,
                title,
            }
        }
        Item::ColorRegex => SettingsField::Check {
            label: tr(Id::TypeColorRegex).to_string(),
            value: def.colors.regex,
        },
        Item::RegexList => regex_list(def),
        Item::KeywordDicts => keyword_dict_list(def),
        Item::RegexEngineNote => SettingsField::Note {
            text: tr(Id::TypeRegexEngineNote).to_string(),
        },
        Item::RegexUrlNote => SettingsField::Note {
            text: tr(Id::TypeRegexUrlNote).to_string(),
        },
        Item::Colors => SettingsField::Colors {
            theme_label: tr(Id::TypeColorTheme).to_string(),
            theme_labels: vec![
                tr(Id::TypeColorThemeLight).to_string(),
                tr(Id::TypeColorThemeDark).to_string(),
            ],
            edit: colors_edit(def, values, colors),
            texts: colors_texts(),
            exchange: typeexchange::colors_buttons(),
        },
        Item::KeywordPick => SettingsField::KeywordPick {
            label: tr(Id::TypeKeywordFirst).to_string(),
            button: tr(Id::TypeKeywordMore).to_string(),
            none_text: tr(Id::TypeKeywordNone).to_string(),
            sets: colors.sets.clone(),
            selected: def.keywords.clone(),
            dialog: keyword_pick_dialog(),
        },
        Item::KeywordCommon => SettingsField::Button {
            label: tr(Id::TypeKeywordCommon).to_string(),
            action: ACTION_COMMON_KEYWORDS,
            confirm: None,
            closes: true,
        },
        Item::TypeFont => SettingsField::Font {
            label: tr(Id::SettingsFontLabel).to_string(),
            button: tr(Id::TypeFontButton).to_string(),
            current: shown_font(values, &colors.font),
            reset: None,
        },
        Item::BlockStart(n) => {
            let block = def.block_comments[usize::from(n)].as_ref();
            text_input(
                tr(BLOCK_LABELS[usize::from(n)].0).to_string(),
                block.map_or("", |b| &b.start),
                COMMENT_MAX_LEN,
            )
        }
        Item::BlockEnd(n) => {
            let block = def.block_comments[usize::from(n)].as_ref();
            text_input(
                tr(BLOCK_LABELS[usize::from(n)].1).to_string(),
                block.map_or("", |b| &b.end),
                COMMENT_MAX_LEN,
            )
        }
        Item::LineStart(n) => text_input(
            tr(LINE_LABELS[usize::from(n)].0).to_string(),
            &def.line_comments[usize::from(n)].start,
            COMMENT_MAX_LEN,
        ),
        Item::LineColumnCheck(n) => SettingsField::Check {
            label: tr(LINE_LABELS[usize::from(n)].1).to_string(),
            value: def.line_comments[usize::from(n)].column > 0,
        },
        Item::LineColumn(n) => SettingsField::Number {
            label: String::new(),
            value: i64::from(def.line_comments[usize::from(n)].column.max(1)),
            min: 1,
            max: i64::from(COMMENT_COLUMN_MAX),
            unit: String::new(),
        },
        Item::StringEscape => SettingsField::Choice {
            label: String::new(),
            options: ESCAPE_LABELS.iter().map(|id| tr(*id).to_string()).collect(),
            selected: StringEscape::ALL
                .iter()
                .position(|(e, _)| *e == def.string_escape)
                .unwrap_or(0),
        },
        Item::StringSingleLine => SettingsField::Check {
            label: tr(Id::TypeStringSingleLine).to_string(),
            value: def.string_single_line,
        },
        Item::StringToEol => SettingsField::Check {
            label: tr(Id::TypeStringToEol).to_string(),
            value: def.string_to_eol,
        },
    }
}

/// 文字コードの選択肢のうち、BOM を付けられるものの番号
fn bom_encodings() -> Vec<usize> {
    let Kind::Choice(options) = TYPE_ITEMS[Field::NewEncoding as usize].kind else {
        return Vec::new();
    };
    options
        .iter()
        .enumerate()
        .filter(|(_, o)| CharCode::from_name(o).is_some_and(CharCode::bom_allowed))
        .map(|(i, _)| i)
        .collect()
}

/// 背景画像のファイルが空のとき、使えなくする項目
const BACKGROUND_DETAILS: [Field; 8] = [
    Field::BackgroundPosition,
    Field::BackgroundOffsetX,
    Field::BackgroundOffsetY,
    Field::BackgroundRepeatX,
    Field::BackgroundRepeatY,
    Field::BackgroundScrollX,
    Field::BackgroundScrollY,
    Field::BackgroundOpacity,
];

/// 部品の使える・使えないの条件(部品の通し番号は `dialog_items` の並び)
pub(crate) fn type_enables(def: &TypeDef) -> Vec<EnableRule> {
    let items = dialog_items();
    let at = |i: Item| items.iter().position(|x| *x == i);
    let mut rules = Vec::new();
    let mut add = |target: Item, source: Option<Item>, set: Vec<usize>| {
        // 元の部品が無いときは、規則も作らない
        if let (Some(field), Some(src)) = (at(target), source.and_then(at)) {
            rules.push(EnableRule {
                field,
                when: vec![EnableCond::Among(src, set)],
            });
        }
    };
    add(Item::OutlineMethod, Some(Item::OutlineKind), vec![0]);
    add(Item::OutlineRuleFile, Some(Item::OutlineKind), vec![1]);
    let separator_char = match TYPE_ITEMS[Field::LineNumberSeparator as usize].kind {
        Kind::Choice(options) => options.iter().position(|o| *o == SEPARATOR_CHAR),
        _ => None,
    };
    if let Some(c) = separator_char {
        add(
            field(Field::LineNumberSeparatorChar),
            Some(field(Field::LineNumberSeparator)),
            vec![c],
        );
    }
    // 入力モードは、IME を「常に OFF」にするときは使えない(OFF のとき入力モードは意味が無い)
    let ime_not_off: Vec<usize> = match TYPE_ITEMS[Field::ImeSwitch as usize].kind {
        Kind::Choice(options) => (0..options.len())
            .filter(|i| options[*i] != cfg::IME_SWITCH_OFF)
            .collect(),
        _ => Vec::new(),
    };
    add(
        field(Field::ImeState),
        Some(field(Field::ImeSwitch)),
        ime_not_off,
    );
    add(
        field(Field::NewBom),
        Some(field(Field::NewEncoding)),
        bom_encodings(),
    );
    // コードページの番号は、文字コードが「CP」のときだけ使える
    let code_page: Vec<usize> = match TYPE_ITEMS[Field::NewEncoding as usize].kind {
        Kind::Choice(options) => options
            .iter()
            .position(|o| *o == cfg::NEW_ENCODING_CODE_PAGE)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    add(
        field(Field::NewCodePage),
        Some(field(Field::NewEncoding)),
        code_page,
    );
    // TAB 表示の文字は、TAB の表示が「文字」のときだけ使える
    let tab_text: Vec<usize> = match TYPE_ITEMS[Field::TabMark as usize].kind {
        Kind::Choice(options) => (0..options.len())
            .filter(|i| options[*i] == cfg::TAB_MARK_TEXT)
            .collect(),
        _ => Vec::new(),
    };
    add(
        field(Field::TabMarkText),
        Some(field(Field::TabMark)),
        tab_text,
    );
    let cpp = match TYPE_ITEMS[Field::SmartIndent as usize].kind {
        Kind::Choice(options) => options.iter().position(|o| *o == cfg::SMART_INDENT_CPP),
        _ => None,
    };
    if let Some(c) = cpp {
        for detail in [
            Field::SmartIndentIgnoreStrings,
            Field::SmartIndentIgnoreComments,
            Field::SmartIndentSplitUndo,
        ] {
            add(field(detail), Some(field(Field::SmartIndent)), vec![c]);
        }
    }
    // 行型のコメントの桁は、「桁」のチェックが入っているときだけ使える
    for n in 0..3u8 {
        if let (Some(field), Some(src)) = (at(Item::LineColumn(n)), at(Item::LineColumnCheck(n))) {
            rules.push(EnableRule {
                field,
                when: vec![EnableCond::Checked(src)],
            });
        }
    }
    // タイプ別のフォントの選択は、「使う」のチェックが入っているときだけ使える
    if let (Some(target), Some(src)) = (at(Item::TypeFont), at(field(Field::UseTypeFont))) {
        rules.push(EnableRule {
            field: target,
            when: vec![EnableCond::Checked(src)],
        });
    }
    // 背景画像の位置・ずらし・繰り返し・スクロール・不透明度は、画像ファイルが空でないときだけ使える
    if let Some(src) = at(field(Field::BackgroundImage)) {
        for detail in BACKGROUND_DETAILS {
            if let Some(target) = at(field(detail)) {
                rules.push(EnableRule {
                    field: target,
                    when: vec![EnableCond::NotEmpty(src)],
                });
            }
        }
    }
    // 禁則の文字の欄は、チェックが入っているときだけ使える
    for (chars, check) in [
        (Field::KinsokuHeadChars, Field::KinsokuHead),
        (Field::KinsokuTailChars, Field::KinsokuTail),
    ] {
        if let (Some(target), Some(src)) = (at(field(chars)), at(field(check))) {
            rules.push(EnableRule {
                field: target,
                when: vec![EnableCond::Checked(src)],
            });
        }
    }
    // 「基本」のタイプには拡張子が無い(照らす対象にならない)ので、欄は使えない
    if def.id == DEFAULT_ID
        && let Some(f) = at(Item::Extensions)
    {
        rules.push(EnableRule {
            field: f,
            when: vec![EnableCond::Never],
        });
    }
    rules
}

/// タイプ別設定のダイアログの指定。`values` はそのタイプで今効いている値、`colors` は色の表とセットの名前の元
pub(crate) fn type_dialog_spec(
    def: &TypeDef,
    values: &TypeValues,
    english: bool,
    open_file_enabled: bool,
    colors: &ColorSource,
) -> SettingsDialogSpec {
    let pages = TYPE_PAGES
        .iter()
        .map(|page| SettingsPage {
            title: tr(page.title).to_string(),
            groups: page
                .groups
                .iter()
                .map(|g| SettingsGroup {
                    title: g.title.map_or_else(String::new, |id| tr(id).to_string()),
                    column: g.column,
                    fields: g
                        .items
                        .iter()
                        .map(|i| item_field(*i, def, values, colors))
                        .collect(),
                })
                .collect(),
        })
        .collect();
    SettingsDialogSpec {
        title: trf(Id::TypeTitle, &[def.display_name(english)]),
        search_hint: tr(Id::SettingsSearchHint).to_string(),
        pages,
        ok_text: tr(Id::DialogOk).to_string(),
        cancel_text: tr(Id::DialogCancel).to_string(),
        open_file_text: tr(Id::TypeOpenFile).to_string(),
        open_file_enabled,
        footer_button: None,
        help_text: tr(Id::SettingsHelp).to_string(),
        enables: type_enables(def),
        page: LAST_PAGE.with(Rc::clone),
    }
}

/// 項目の部品の通し番号
fn index_of_item(item: Item) -> Option<usize> {
    dialog_items().iter().position(|i| *i == item)
}

/// 数字の欄の入力(前後の空白は無視)を整数にする。数字でなければ None
fn parse_number(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

fn invalid(field: usize, message: String) -> SettingsInvalid {
    SettingsInvalid {
        field,
        message,
        title: strings::error_title().to_string(),
    }
}

/// OK を押したときの検証。数字の範囲・名前の空・拡張子の空(`extensions_required` のとき)・行番号区切りの文字を、
/// 先頭のコントロールから順に検証する。誤りがあれば、その通し番号とエラーメッセージを返す
pub(crate) fn validate_type_values(
    values: &[SettingsValue],
    extensions_required: bool,
) -> Option<SettingsInvalid> {
    for (i, (item, value)) in dialog_items().into_iter().zip(values).enumerate() {
        match (item, value) {
            (Item::Field(field), SettingsValue::Number(text)) => {
                let item = &TYPE_ITEMS[field as usize];
                let Kind::Int { min, max } = item.kind else {
                    continue;
                };
                if !parse_number(text).is_some_and(|n| (min..=max).contains(&n)) {
                    return Some(invalid(
                        i,
                        strings::settings_invalid_number(&plain_label(&label_of(item)), min, max),
                    ));
                }
            }
            (Item::Field(Field::LineNumberSeparatorChar), SettingsValue::Text(text))
                if !valid_separator_char(text) =>
            {
                return Some(invalid(i, tr(Id::TypeInvalidSeparatorChar).to_string()));
            }
            // TAB 表示の文字は半角の文字だけ(8 文字まで)。指定桁縦線の桁は書き方に誤りが無いこと
            (Item::Field(Field::TabMarkText), SettingsValue::Text(text))
                if !cfg::valid_tab_mark_text(text) =>
            {
                return Some(invalid(i, tr(Id::TypeInvalidTabMarkText).to_string()));
            }
            (Item::Field(Field::VerticalLines), SettingsValue::Text(text))
                if cfg::parse_vertical_lines(text).is_err() =>
            {
                return Some(invalid(i, tr(Id::TypeInvalidVerticalLines).to_string()));
            }
            // ルールファイルを選んだのにパスが空: 方式が `rule` でファイルが無いと、アウトラインが何も出ない
            (Item::OutlineKind, SettingsValue::Choice(1)) => {
                let at = index_of_item(Item::OutlineRuleFile);
                if let Some(SettingsValue::Text(path)) = at.and_then(|n| values.get(n))
                    && path.trim().is_empty()
                {
                    return Some(invalid(
                        at.unwrap_or(i),
                        tr(Id::TypeInvalidRuleFile).to_string(),
                    ));
                }
            }
            // ブロック型のコメントは、始まりと終わりの両方を入れるか、両方を空にする
            (Item::BlockStart(n), SettingsValue::Text(start)) => {
                let end = index_of_item(Item::BlockEnd(n)).and_then(|k| values.get(k));
                if let Some(SettingsValue::Text(end)) = end
                    && start.is_empty() != end.is_empty()
                {
                    return Some(invalid(i, tr(Id::TypeInvalidBlockComment).to_string()));
                }
            }
            // 「桁」のチェックが入っているのに、桁が空か範囲の外
            (Item::LineColumnCheck(n), SettingsValue::Check(true)) => {
                let at = index_of_item(Item::LineColumn(n));
                if let Some(SettingsValue::Number(text)) = at.and_then(|k| values.get(k))
                    && !parse_number(text)
                        .is_some_and(|c| (1..=i64::from(COMMENT_COLUMN_MAX)).contains(&c))
                {
                    return Some(invalid(
                        at.unwrap_or(i),
                        trf(
                            Id::TypeInvalidLineColumn,
                            &["1", COMMENT_COLUMN_MAX.to_string().as_str()],
                        ),
                    ));
                }
            }
            (Item::Name, SettingsValue::Text(text)) if text.trim().is_empty() => {
                return Some(invalid(i, tr(Id::TypeInvalidName).to_string()));
            }
            (Item::Extensions, SettingsValue::Text(text))
                if extensions_required && text.trim().is_empty() =>
            {
                return Some(invalid(i, tr(Id::TypeInvalidExtensions).to_string()));
            }
            _ => {}
        }
    }
    None
}

/// 背景画像のファイルの検証: 空でないときは、そのファイルがあること(相対パスは設定のフォルダー `config_dir` から)。
/// 無ければ、その欄の通し番号とエラーメッセージを返す
pub(crate) fn validate_background_image(
    values: &[SettingsValue],
    config_dir: Option<&Path>,
) -> Option<SettingsInvalid> {
    let at = index_of_item(field(Field::BackgroundImage))?;
    let SettingsValue::Text(text) = values.get(at)? else {
        return None;
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let found = config_relative_path(config_dir, text).is_some_and(|path| path.is_file());
    (!found).then(|| invalid(at, tr(Id::TypeInvalidBackgroundImage).to_string()))
}

/// 外部ヘルプ・外部 HTML ヘルプのファイルの検証: `..` を含むパスは使えない。
/// 使えなければ、その欄の通し番号とエラーメッセージを返す
pub(crate) fn validate_help_paths(values: &[SettingsValue]) -> Option<SettingsInvalid> {
    [Field::ExtHelp, Field::ExtHtmlHelp]
        .into_iter()
        .find_map(|f| {
            let at = index_of_item(field(f))?;
            let SettingsValue::Text(text) = values.get(at)? else {
                return None;
            };
            has_parent_ref(text.trim()).then(|| invalid(at, tr(Id::HelpParentRef).to_string()))
        })
}

/// フォントの大きさの違いとみなさない差(ポイント)
const FONT_SIZE_EPSILON: f32 = 0.001;

/// タイプ別のフォントの部品に最初に出すフォント。名前が空なら共通設定の名前、大きさが 0 なら共通設定の大きさ
fn shown_font(values: &TypeValues, global: &FontChoice) -> FontChoice {
    let face = values.text(Field::TypeFontFace);
    let size = values.float(Field::TypeFontSize) as f32;
    FontChoice {
        face: if face.is_empty() {
            global.face.clone()
        } else {
            face.to_string()
        },
        size_pt: if size > 0.0 { size } else { global.size_pt },
    }
}

/// ダイアログの値から、今効いている値と違う項目を、部品の並びの順に求める(正しい値だけ)。
/// `def` はそのタイプの定義、`current` は今効いている `Field` の値、`global_font` は、タイプ別のフォントの
/// 名前・大きさが未指定のときに最初に出した共通設定のフォント
pub(crate) fn type_changes_with_font(
    def: &TypeDef,
    current: &TypeValues,
    values: &[SettingsValue],
    global_font: &FontChoice,
) -> Vec<TypeChange> {
    let items = dialog_items();
    let value_of = |item: Item| {
        items
            .iter()
            .position(|x| *x == item)
            .and_then(|i| values.get(i))
    };
    let text_of = |item: Item| match value_of(item) {
        Some(SettingsValue::Text(t)) => Some(t.trim().to_string()),
        _ => None,
    };
    let mut out = Vec::new();
    for (item, value) in items.iter().zip(values) {
        match (item, value) {
            (Item::Field(field), _) => {
                let ti = &TYPE_ITEMS[*field as usize];
                if let Some(v) = value_from_field(ti.kind, value).and_then(|n| ti.validate(&n))
                    && &v != current.get(*field)
                    && let Some(s) = cfg::value_to_setting(&v)
                {
                    out.push(TypeChange::Field(*field, s));
                }
            }
            // 最初に出していたフォントと違うときだけ、選んだ名前・大きさを書く
            (Item::TypeFont, SettingsValue::Font(f)) => {
                let shown = shown_font(current, global_font);
                if f.face != shown.face && !f.face.is_empty() {
                    out.push(TypeChange::Field(
                        Field::TypeFontFace,
                        Setting::Text(f.face.clone()),
                    ));
                }
                if (f.size_pt - shown.size_pt).abs() > FONT_SIZE_EPSILON {
                    out.push(TypeChange::Field(
                        Field::TypeFontSize,
                        Setting::Float(f64::from(f.size_pt)),
                    ));
                }
            }
            (Item::Name, _) => {
                if let Some(t) =
                    text_of(Item::Name).filter(|t| !t.is_empty() && *t != def.name.trim())
                {
                    out.push(TypeChange::Name(t));
                }
            }
            (Item::NameEn, _) => {
                if let Some(t) = text_of(Item::NameEn)
                    && t != def.name_en.as_deref().unwrap_or_default().trim()
                {
                    out.push(TypeChange::NameEn(t));
                }
            }
            (Item::Extensions, _) => {
                // 「基本」の拡張子の欄は使えない(値を変えない)
                if def.id != DEFAULT_ID
                    && let Some(t) = text_of(Item::Extensions)
                    && !t.is_empty()
                    && t != def.extensions.trim()
                {
                    out.push(TypeChange::Extensions(t));
                }
            }
            (Item::OutlineKind, SettingsValue::Choice(kind)) => {
                if *kind == 1 {
                    if def.outline != "rule" {
                        out.push(TypeChange::Outline("rule".to_string()));
                    }
                    let want = text_of(Item::OutlineRuleFile).filter(|t| !t.is_empty());
                    let had = def
                        .outline_rule_file
                        .as_deref()
                        .map(str::trim)
                        .map(str::to_string);
                    if want != had {
                        out.push(TypeChange::OutlineRuleFile(want));
                    }
                } else if let Some(SettingsValue::Choice(m)) = value_of(Item::OutlineMethod)
                    && let Some(method) = standard_outlines().get(*m)
                    && *method != def.outline
                {
                    out.push(TypeChange::Outline((*method).to_string()));
                }
            }
            (Item::ColorRegex, SettingsValue::Check(on)) => {
                if *on != def.colors.regex {
                    out.push(TypeChange::Color(ColorSwitch::Regex, *on));
                }
            }
            (Item::RegexList, SettingsValue::List(rows)) => {
                let entries: Vec<String> = rows.iter().filter_map(|r| regex_entry(r)).collect();
                if entries != def.regex_keywords {
                    out.push(TypeChange::RegexKeywords(entries));
                }
            }
            (Item::KeywordDicts, SettingsValue::List(rows)) => {
                let paths = keyhelp::paths_of_rows(rows);
                if paths != def.keyword_help_dicts {
                    out.push(TypeChange::KeywordHelpDicts(paths));
                }
            }
            (Item::Colors, SettingsValue::Colors(edit)) => out.extend(toggle_changes(edit)),
            (Item::KeywordPick, SettingsValue::KeywordNames(names)) => {
                if *names != def.keywords {
                    out.push(TypeChange::Keywords(names.clone()));
                }
            }
            (Item::BlockStart(n), SettingsValue::Text(start)) => {
                let Some(SettingsValue::Text(end)) = value_of(Item::BlockEnd(*n)) else {
                    continue;
                };
                // 片方だけは検証で断る(ここには来ない)
                let pair = match (start.is_empty(), end.is_empty()) {
                    (false, false) => Some((start.clone(), end.clone())),
                    (true, true) => None,
                    _ => continue,
                };
                let now = def.block_comments[usize::from(*n)]
                    .as_ref()
                    .map(|b| (b.start.clone(), b.end.clone()));
                if pair != now {
                    out.push(TypeChange::BlockComment {
                        index: usize::from(*n),
                        pair,
                    });
                }
            }
            (Item::LineStart(n), SettingsValue::Text(start)) => {
                let on = matches!(
                    value_of(Item::LineColumnCheck(*n)),
                    Some(SettingsValue::Check(true))
                );
                let column = if on {
                    match value_of(Item::LineColumn(*n)) {
                        Some(SettingsValue::Number(t)) => parse_number(t)
                            .filter(|c| (1..=i64::from(COMMENT_COLUMN_MAX)).contains(c))
                            .map(|c| c as u32),
                        _ => None,
                    }
                } else {
                    Some(0)
                };
                let Some(column) = column else {
                    continue;
                };
                let now = &def.line_comments[usize::from(*n)];
                if *start != now.start || column != now.column {
                    out.push(TypeChange::LineComment {
                        index: usize::from(*n),
                        start: start.clone(),
                        column,
                    });
                }
            }
            (Item::StringEscape, SettingsValue::Choice(i)) => {
                if let Some((escape, _)) = StringEscape::ALL.get(*i)
                    && *escape != def.string_escape
                {
                    out.push(TypeChange::StringEscape(*escape));
                }
            }
            (Item::StringSingleLine, SettingsValue::Check(on)) if *on != def.string_single_line => {
                out.push(TypeChange::StringSingleLine(*on));
            }
            (Item::StringToEol, SettingsValue::Check(on)) if *on != def.string_to_eol => {
                out.push(TypeChange::StringToEol(*on));
            }
            _ => {}
        }
    }
    out
}

/// ダイアログの値の、強調キーワードの選択の 1 つ目のセットの名前(無ければ None)
fn first_keyword(values: &[SettingsValue]) -> Option<String> {
    dialog_items()
        .iter()
        .zip(values)
        .find_map(|(item, value)| match (item, value) {
            (Item::KeywordPick, SettingsValue::KeywordNames(names)) => names.first().cloned(),
            _ => None,
        })
}

/// ダイアログの値から、変えた色の項目(ライト・ダークの順)を取り出す。色の表の部品が無ければ、どちらも空
pub(crate) fn type_color_changes(values: &[SettingsValue]) -> ColorChanges {
    dialog_items()
        .iter()
        .zip(values)
        .find_map(|(item, value)| match (item, value) {
            (Item::Colors, SettingsValue::Colors(edit)) => Some(color_changes(edit)),
            _ => None,
        })
        .unwrap_or_default()
}

impl Win {
    // ---- 今の文書のタイプ ----

    /// 今の文書のタイプの番号(表に無い識別名なら「基本」)
    pub(crate) fn type_index(&self) -> usize {
        self.prefs
            .types
            .index_of_id(&self.doc_type.id)
            .unwrap_or_else(|| self.prefs.types.default_index())
    }

    /// 現在の文書タイプの実効値
    pub(crate) fn tview(&self) -> &TypeView {
        self.prefs.view(self.type_index())
    }

    /// 名前(パス)から決めたタイプ。起動引数 `-TYPE` があれば、それの一時適用。
    /// `output` は Grep の結果のウィンドウ
    fn pick_type(&self, path: Option<&Path>, output: bool) -> DocType {
        let types = &self.prefs.types;
        // 起動引数 `-TYPE`(ファイルを開く間だけ)が先
        if !output
            && let Some(id) = self.open_type.as_ref()
            && types.index_of_id(id).is_some()
        {
            return DocType {
                id: id.clone(),
                temp: true,
            };
        }
        let index = if output {
            types.index_for_output()
        } else {
            match path.and_then(Path::file_name) {
                Some(name) => types.index_for_name(&name.to_string_lossy()),
                None => types.default_index(),
            }
        };
        DocType {
            id: types.types()[index].id.clone(),
            temp: false,
        }
    }

    /// 新しい文書のタイプを決める(文書を差し替えるとき)
    pub(crate) fn choose_doc_type(&mut self, path: Option<&Path>, output: bool) {
        self.doc_type = self.pick_type(path, output);
    }

    /// 新しい文書(そのタイプの文字コード・BOM・改行コード)。`path` は無題なら None
    pub(crate) fn new_doc_for(&self, path: Option<PathBuf>, output: bool) -> Document {
        let picked = self.pick_type(path.as_deref(), output);
        let index = self
            .prefs
            .types
            .index_of_id(&picked.id)
            .unwrap_or_else(|| self.prefs.types.default_index());
        self.prefs
            .view(index)
            .new_document_with(path, self.prefs.eol_mode())
    }

    /// タイプテーブルが変更されたため、現在の文書タイプを再決定する(一時適用中のタイプが表に残っていれば維持する)
    pub(crate) fn refresh_doc_type(&mut self) {
        if self.doc_type.temp && self.prefs.types.index_of_id(&self.doc_type.id).is_some() {
            return;
        }
        let path = self.editor.doc.path.clone();
        let output = self.result_title.is_some();
        self.choose_doc_type(path.as_deref(), output);
    }

    /// ファイルパス変更に伴い、タイプをパスから再決定する(一時適用はここで終了する)
    pub(crate) fn retype_by_path(&mut self) {
        let path = self.editor.doc.path.clone();
        let output = self.result_title.is_some();
        let old_id = self.doc_type.id.clone();
        self.choose_doc_type(path.as_deref(), output);
        // 名前が変わってもタイプが同じなら、IME は触らない
        self.type_changed(old_id != self.doc_type.id);
    }

    /// 復元した文書のタイプ(識別名と一時適用か)を当てる。タイプの表に無い識別名なら、名前から決めたままにする
    pub(crate) fn restore_type(&mut self, id: &str, temp: bool) {
        if id.is_empty()
            || self.prefs.types.index_of_id(id).is_none()
            || (self.doc_type.id == id && self.doc_type.temp == temp)
        {
            return;
        }
        self.doc_type = DocType {
            id: id.to_string(),
            temp,
        };
        self.type_changed(true);
    }

    /// 起動引数 `-TYPE` の拡張子 `ext` に当たるタイプを、今の文書に一時適用する(当たらなければ「基本」)
    pub(crate) fn apply_launch_type(&mut self, ext: &str) {
        let index = type_index_for_ext(&self.prefs.types, ext);
        self.apply_temp_type(index);
    }

    /// 一覧で選んだタイプを、今の文書に一時適用する
    pub(crate) fn apply_temp_type(&mut self, index: usize) {
        let Some(def) = self.prefs.types.get(index) else {
            return;
        };
        self.doc_type = DocType {
            id: def.id.clone(),
            temp: true,
        };
        self.type_changed(true);
    }

    /// 現在の文書タイプ変更後の反映: 新タイプの値を適用して再描画する。
    /// `ime` が true なら起動時 IME 設定も適用する(別タイプへ切り替えたとき)
    fn type_changed(&mut self, ime: bool) {
        self.sync_type_values();
        // タイプのフォント使用有無が変わったら、フォント変更時と同じ経路で適用する
        // (文字間隔・行間隔は下の `sync_wrap` で適用する)
        self.apply_type_font();
        if ime {
            self.apply_doc_ime();
        }
        self.indent_redetect();
        // 折り返し方式もそのタイプの設定へ切り替える
        self.wrap_mode = self.default_wrap;
        self.table_type_changed();
        // 桁計算(タブ幅・列の桁そろえ)も新タイプで再構築する
        self.rebuild_columns(AlignPlan::Decide);
        self.sync_wrap();
        self.clamp_viewport();
        self.relayout_panel();
        self.ensure_caret_visible();
        self.update_title();
        // CSV の読み方は新タイプで再判定する
        self.csv_redetect();
        self.sync_csv_state();
        self.paint_all();
    }

    // ---- タイプ別設定一覧のダイアログ(Ctrl+4) ----

    /// ツール(T)の「タイプ別設定一覧...」。一時適用か、選んだタイプの設定変更
    pub(crate) fn type_list_dialog(&mut self) {
        let english = language() == Lang::En;
        let spec = ListDialogSpec {
            title: tr(Id::TypeListTitle).to_string(),
            caption: tr(Id::TypeListCaption).to_string(),
            items: typelist::list_items(&self.prefs.types, english),
            selected: self.type_index(),
            change_text: tr(Id::TypeListChange).to_string(),
            apply_text: tr(Id::TypeListTempApply).to_string(),
            cancel_text: tr(Id::TypeListCancel).to_string(),
            actions: typelist::action_buttons(),
            check: None,
            wide_buttons: false,
            row_controls: Some(ListRowControls {
                checks: vec![
                    tr(Id::TypeListAssocMenu).to_string(),
                    tr(Id::TypeListAssocCandidate).to_string(),
                ],
                button_text: tr(Id::TypeListAssocOpenSettings).to_string(),
            }),
        };
        // 作業中の `types.toml` の中身。読めないときは、書き換えない(ボタンはすべて使えない)
        let loc = self.config_loc.clone();
        let (text, usable, file_exists) =
            match loc.as_ref().map(|l| cfg::read_text(&l.types_path())) {
                Some(Ok(Some(text))) => (text, true, true),
                Some(Ok(None)) => (
                    cfg::new_types_file_text(&self.prefs.types, &self.settings_values),
                    true,
                    false,
                ),
                _ => (String::new(), false, false),
            };
        let has_file = loc.is_some() && usable;
        let loc_for_write = loc.filter(|_| usable);
        let work = RefCell::new(ListWork {
            text,
            table: (*self.prefs.types).clone(),
            pressed: false,
            file_exists,
        });
        let (store, settings) = (&*self.file_store, &self.settings_values);
        // インポート・エクスポートはこのダイアログをオーナーウィンドウにして、ファイルと読み込み先を選ぶ
        let import_export = ImportExport::new(&self.history, self.config_loc.as_ref());
        let type_files = TypeFiles {
            work: &work,
            file_dialog: &*self.file_dialog,
            choice_dialog: &*self.choice_dialog,
            files: &import_export,
            store,
            loc: loc_for_write.as_ref(),
            settings,
            english,
        };
        let press = |owner: NativeWindow, action: u32, row: usize| {
            let mut update = match action {
                typelist::ACTION_IMPORT => type_files.import(owner, row),
                typelist::ACTION_EXPORT => type_files.export(owner, row),
                _ => work.borrow_mut().press(
                    store,
                    loc_for_write.as_ref(),
                    settings,
                    english,
                    action,
                    row,
                ),
            };
            update.enabled = typelist::dialog_buttons(&update.enabled, has_file);
            update
        };
        let confirm = |action: u32, row: usize| {
            typelist::confirm_text(&work.borrow().table, action, row, english)
        };
        let enabled = |row: usize| {
            let w = work.borrow();
            let six = typelist::type_list_buttons(&w.table, w.written(), row, has_file);
            typelist::dialog_buttons(&six, has_file)
        };
        // 選んだ行のタイプの関連付け(拡張子は、作業中の表のその場の値から読む)
        let classes = &*self.user_classes;
        let exe = assoc::registrable_exe(
            std::env::current_exe().ok(),
            reppuu_platform_win::is_packaged(),
        );
        let extensions_of = |row: usize| work.borrow().table.get(row).map(|d| d.extensions.clone());
        let row_state =
            |row: usize| assoc::row_state(classes, extensions_of(row).as_deref(), exe.as_deref());
        let row_check = |row: usize, which: usize, on: bool| {
            let (Some(ext), Some(exe)) = (extensions_of(row), exe.as_deref()) else {
                return None;
            };
            match which {
                0 => assoc::set_menu(classes, &ext, exe, tr(Id::AssocMenuName), on),
                _ => assoc::set_candidate(classes, &ext, exe, tr(Id::AppName), on),
            }
        };
        let row_button = |_row: usize| assoc::open_settings(classes);
        let row_handlers = ListRowHandlers {
            state: &row_state,
            check: &row_check,
            button: &row_button,
        };
        let handlers = ListHandlers {
            press: &press,
            confirm: &confirm,
            enabled: &enabled,
            row: Some(&row_handlers),
        };
        let result = manual::with_dialog(HelpDialog::TypeList, || {
            self.dlg_list.show_list(self.owner(), &spec, &handlers)
        });
        // ボタンで書いた変更は、キャンセルしても戻らない。すべてのウィンドウに、1 回で当てる
        let pressed = work.borrow().pressed;
        if pressed {
            self.reload_types();
        }
        match result {
            Ok(Some(o)) => match o.action {
                ListAction::Apply => self.apply_temp_type(o.selected),
                ListAction::Change => self.notices.push(Notice::TypeSettings(Some(o.selected))),
            },
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    // ---- タイプ別設定のダイアログ(Ctrl+5) ----

    /// ツール(T)の「タイプ別設定...」(今の文書のタイプ。一時適用中はそのタイプ)と、
    /// 一覧の「設定変更」(選んだタイプ)
    pub(crate) fn type_settings_dialog(&mut self, index: Option<usize>) {
        let index = index.unwrap_or_else(|| self.type_index());
        let Some(def) = self.prefs.types.get(index).cloned() else {
            return;
        };
        let values = cfg::resolve_type(&def, &self.settings_values);
        let english = language() == Lang::En;
        let colors = ColorSource::new(&self.settings_values, self.theme, &self.prefs.types);
        let mut spec = type_dialog_spec(&def, &values, english, self.config_loc.is_some(), &colors);
        // 辞書の一覧の説明の列は、ページを開くときに、辞書の 1 行目から入れる
        fill_dict_descriptions(&mut spec, &|setting| self.keyword_dict_description(setting));
        let extensions_required = def.id != DEFAULT_ID;
        let config_dir = self.config_loc.as_ref().map(|loc| loc.dir().to_path_buf());
        let validate = |v: &[SettingsValue]| {
            validate_type_values(v, extensions_required)
                .or_else(|| validate_background_image(v, config_dir.as_deref()))
                .or_else(|| validate_help_paths(v))
        };
        // インポート・エクスポートのファイルのダイアログの決まりと、中身の読み書き
        let import_export = ImportExport::new(&self.history, self.config_loc.as_ref());
        let describe = |setting: &str| self.keyword_dict_description(setting);
        let type_exchange = TypeExchange {
            store: &*self.file_store,
            describe: &describe,
        };
        let help = HelpDialog::TypeSettings(Rc::clone(&spec.page));
        let result = manual::with_dialog(help, || {
            self.dlg_settings.show(
                self.owner(),
                &spec,
                &validate,
                &|_| None,
                &|_, _| String::new(),
                SettingsChecks {
                    row: &check_type_row,
                    list: &check_type_list,
                    sub: &|_, _| None,
                    key_bindings: None,
                    custom_menus: None,
                    toolbar: None,
                    main_menu: None,
                    files: Some(&import_export),
                    exchange: Some(&type_exchange),
                },
            )
        });
        match result {
            Ok(Some(o)) => match o.action {
                SettingsAction::Ok | SettingsAction::OkAnd(_) => {
                    let changes = type_changes_with_font(&def, &values, &o.values, &colors.font);
                    self.commit_type(&def.id, &changes, type_color_changes(&o.values));
                    // 「共通設定」: 書いたあとで、共通設定のダイアログを強調キーワードのページで開く
                    if o.action == SettingsAction::OkAnd(ACTION_COMMON_KEYWORDS) {
                        settings_ui::set_first_page_named(settings_ui::KEYWORD_PAGE);
                        settings_ui::set_first_keyword_set(first_keyword(&o.values));
                        self.notices.push(Notice::SettingsDialog);
                    }
                }
                SettingsAction::OpenFile => self.open_types_file(Some(&def.id)),
            },
            Ok(None) => {}
            Err(e) => self.notices.push(Notice::Error(e.to_string())),
        }
    }

    /// 変えた項目を、タイプ別設定ファイルのそのタイプに、変えた色を設定ファイルの色の表に書き(設定を使わないときは書かない)、
    /// すべてのウィンドウに 1 回で適用する。どちらかが書けなければエラー通知し、もう片方は適用する(書けなかった分は今回のみ)
    pub(crate) fn commit_type(&mut self, id: &str, changes: &[TypeChange], colors: ColorChanges) {
        let colors_changed = colors.iter().any(|c| !c.is_empty());
        if changes.is_empty() && !colors_changed {
            return;
        }
        let loc = self.config_loc.clone();
        let table = if changes.is_empty() {
            self.prefs.types.clone()
        } else {
            let edit = |text: &str| cfg::edit_type_changes(text, id, changes);
            Arc::new(self.types_after(loc.as_ref(), &edit))
        };
        let mut settings = self.settings_values.clone();
        if colors_changed {
            if let Some(loc) = &loc
                && let Err((path, reason)) = self.write_colors(loc, &colors)
            {
                self.notices
                    .push(Notice::Error(strings::settings_dialog_save_failed(
                        &path, &reason,
                    )));
            }
            for (theme, list) in [Theme::Light, Theme::Dark].into_iter().zip(colors) {
                for (name, item) in list {
                    settings.set_color(theme, &name, item);
                }
            }
        }
        self.settings_values = settings;
        let prefs = crate::config::Prefs::with_types(&self.settings_values, table);
        self.apply_prefs(prefs);
        self.settings_changed();
    }

    /// `types.toml` の内容を `edit` で書き換えた後のタイプテーブルを返す。書き込み成功時は再読み込みした結果、
    /// 設定不使用時・書き込み失敗時は現在のタイプテーブルを `types.toml` 形式へ直して同じ編集を適用し再読込した結果を返す
    /// (ファイル書き込み時と同一結果になる。書き込み失敗時はエラー通知する)
    pub(crate) fn types_after(
        &mut self,
        loc: Option<&cfg::Location>,
        edit: &dyn Fn(&str) -> String,
    ) -> reppuu_syntax::TypeTable {
        if let Some(loc) = loc {
            match self.write_types_with(loc, edit) {
                Ok(()) => {
                    if let Some(table) = self.read_types_table() {
                        return table;
                    }
                }
                Err((path, reason)) => {
                    self.notices
                        .push(Notice::Error(strings::settings_dialog_save_failed(
                            &path, &reason,
                        )));
                }
            }
        }
        let base = cfg::new_types_file_text(&self.prefs.types, &self.settings_values);
        cfg::parse_types(&edit(&base)).table()
    }

    /// `types.toml` の中身を `edit` で書き換えて書く(無ければ、今の表から作ってから)。書けなければ (パス, 原因)
    fn write_types_with(
        &self,
        loc: &cfg::Location,
        edit: &dyn Fn(&str) -> String,
    ) -> Result<(), (String, String)> {
        let path = loc.types_path();
        let fail = |reason: String| (path.display().to_string(), reason);
        let current = cfg::read_text(&path).map_err(|e| fail(e.to_string()))?;
        let base = current
            .unwrap_or_else(|| cfg::new_types_file_text(&self.prefs.types, &self.settings_values));
        let text = edit(&base);
        cfg::save_types_text(&*self.file_store, loc, &text).map_err(|e| fail(e.to_string()))
    }

    /// 設定ファイルの `[color_light]`・`[color_dark]` に、変えた色を 1 回の書き込みで書く(無ければ、新しく作ってから)。
    /// 書けなければ (パス, 原因)
    fn write_colors(
        &self,
        loc: &cfg::Location,
        colors: &ColorChanges,
    ) -> Result<(), (String, String)> {
        let path = loc.settings_path();
        let fail = |reason: String| (path.display().to_string(), reason);
        let current = cfg::read_text(&path).map_err(|e| fail(e.to_string()))?;
        let mut text = current.unwrap_or_else(cfg::new_file_text);
        for (theme, list) in [Theme::Light, Theme::Dark].into_iter().zip(colors) {
            let changes: Vec<(&str, ColorItem)> = list
                .iter()
                .map(|(name, item)| (name.as_str(), *item))
                .collect();
            if !changes.is_empty() {
                text = cfg::edit_color_text(&text, theme, &changes);
            }
        }
        cfg::save_settings_text(&*self.file_store, loc, &text).map_err(|e| fail(e.to_string()))
    }

    /// 「設定ファイルを開く」: タイプ別設定ファイルが無ければ作ってから、烈風で開き、
    /// タイプ `id` の `[[type]]` の行にキャレットを置く
    fn open_types_file(&mut self, id: Option<&str>) {
        let Some(loc) = self.config_loc.clone() else {
            return;
        };
        let path: PathBuf = loc.types_path();
        if !path.exists() {
            let text = cfg::new_types_file_text(&self.prefs.types, &self.settings_values);
            if let Err(e) = cfg::save_types_text(&*self.file_store, &loc, &text) {
                self.notices
                    .push(Notice::Error(strings::settings_create_failed(
                        &path.display().to_string(),
                        &e.to_string(),
                    )));
                return;
            }
        }
        let line = id.and_then(|id| {
            let text = cfg::read_text(&path).ok().flatten()?;
            cfg::type_block_line(&text, id)
        });
        let mut request = OpenRequest::new(path, OpenMode::Code(CharCode::Utf8));
        request.caret = line.map(|line| RestoreTarget {
            line,
            col: 0,
            top_line: None,
        });
        self.notices.push(Notice::Open(OpenTarget::File(request)));
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/filetype/tests.rs"]
pub(crate) mod tests;
