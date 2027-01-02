//! タイプ別設定のカラーページ用色一覧: 行定義(色項目名・表示名・色分け/表示の切り替えキー)、
//! ダイアログへ渡す色テーブル生成、変更された切り替え項目の抽出。ダイアログと変更抽出で同じ表を参照する。

use reppuu_config::{ColorSwitch, Id, Key, Settings, TypeChange, TypeValues, tr};
use reppuu_platform::{COLOR_NAMES, ColorItem, ColorRow, ColorsEdit, FontChoice, Palette, Theme};
use reppuu_syntax::{Field, Setting, TypeDef, TypeTable};

/// 行の色分け/表示チェックで切り替えるタイプ別設定項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toggle {
    /// `Field` 項目(表示オン/オフ)
    Field(Field),
    /// 色分けオン/オフ
    Switch(ColorSwitch),
}

/// 色一覧の 1 行定義
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowDef {
    /// 色項目名(`Palette::NAMES` の 1 つ)
    pub(crate) name: &'static str,
    /// 表示名
    pub(crate) label: Id,
    /// 色分け/表示の切り替えキー(None の行はチェックを表示しない)
    pub(crate) toggle: Option<Toggle>,
    /// 同一番号の行同士でチェック状態を共有する
    pub(crate) share: Option<u8>,
}

const fn plain(name: &'static str, label: Id) -> RowDef {
    RowDef {
        name,
        label,
        toggle: None,
        share: None,
    }
}

const fn shown(name: &'static str, label: Id, field: Field, share: Option<u8>) -> RowDef {
    RowDef {
        name,
        label,
        toggle: Some(Toggle::Field(field)),
        share,
    }
}

const fn colored(name: &'static str, label: Id, switch: ColorSwitch, share: Option<u8>) -> RowDef {
    RowDef {
        name,
        label,
        toggle: Some(Toggle::Switch(switch)),
        share,
    }
}

/// 強調キーワード 1〜10 の行でチェックを共有するグループ番号
const SHARE_KEYWORDS: Option<u8> = Some(1);
/// ルーラーの 2 行(線と数字・キャレット印)でチェックを共有するグループ番号
const SHARE_RULER: Option<u8> = Some(3);
/// 行番号の 2 行(欄・区切り線)でチェックを共有するグループ番号
const SHARE_LINE_NUMBER: Option<u8> = Some(4);

/// 色一覧の行定義(表示順)。テキスト〜表示範囲(ミニマップ)、本文まわり(補完ポップアップ〜CSV 列色 8)、UI 部品(パネル〜一覧選択)
/// の順(ルーラーと行番号は色が 2 つあるため各 2 行)
pub(crate) const COLOR_ROWS: &[RowDef] = &[
    plain(COLOR_NAMES.text, Id::ColorText),
    shown(COLOR_NAMES.ruler, Id::ColorRuler, Field::Ruler, SHARE_RULER),
    shown(
        COLOR_NAMES.ruler_caret,
        Id::ColorRulerCaret,
        Field::Ruler,
        SHARE_RULER,
    ),
    plain(COLOR_NAMES.caret, Id::ColorCaret),
    plain(COLOR_NAMES.caret_ime_on, Id::ColorCaretImeOn),
    shown(
        COLOR_NAMES.cursor_line_background,
        Id::ColorCursorLineBackground,
        Field::CursorLineBackground,
        None,
    ),
    shown(
        COLOR_NAMES.cursor_line_underline,
        Id::ColorCursorLineUnderline,
        Field::CursorLineUnderline,
        None,
    ),
    shown(
        COLOR_NAMES.cursor_column,
        Id::ColorCursorColumn,
        Field::ShowCursorColumn,
        None,
    ),
    shown(
        COLOR_NAMES.line_number,
        Id::ColorLineNumber,
        Field::LineNumbers,
        SHARE_LINE_NUMBER,
    ),
    shown(
        COLOR_NAMES.line_number_border,
        Id::ColorLineNumberBorder,
        Field::LineNumbers,
        SHARE_LINE_NUMBER,
    ),
    plain(
        COLOR_NAMES.line_number_modified,
        Id::ColorLineNumberModified,
    ),
    shown(
        COLOR_NAMES.even_line,
        Id::ColorEvenLine,
        Field::ShowEvenLines,
        None,
    ),
    shown(COLOR_NAMES.tab, Id::ColorTab, Field::ShowTab, None),
    shown(COLOR_NAMES.space, Id::ColorSpace, Field::ShowSpace, None),
    shown(
        COLOR_NAMES.control_code,
        Id::ColorControlCode,
        Field::ShowControlCodes,
        None,
    ),
    shown(COLOR_NAMES.eol, Id::ColorEol, Field::ShowEol, None),
    shown(
        COLOR_NAMES.wrap_mark,
        Id::ColorWrapMark,
        Field::ShowWrapMark,
        None,
    ),
    shown(
        COLOR_NAMES.vertical_line,
        Id::ColorVerticalLine,
        Field::ShowVerticalLines,
        None,
    ),
    shown(
        COLOR_NAMES.bracket,
        Id::ColorBracket,
        Field::BracketHighlight,
        None,
    ),
    plain(COLOR_NAMES.selection, Id::ColorSelection),
    plain(COLOR_NAMES.search, Id::ColorSearch),
    plain(COLOR_NAMES.search2, Id::ColorSearch2),
    plain(COLOR_NAMES.search3, Id::ColorSearch3),
    plain(COLOR_NAMES.search4, Id::ColorSearch4),
    plain(COLOR_NAMES.search5, Id::ColorSearch5),
    colored(
        COLOR_NAMES.comment,
        Id::ColorComment,
        ColorSwitch::Comment,
        None,
    ),
    colored(COLOR_NAMES.if0, Id::ColorIf0, ColorSwitch::If0, None),
    colored(
        COLOR_NAMES.single_quote,
        Id::ColorSingleQuote,
        ColorSwitch::SingleQuote,
        None,
    ),
    colored(
        COLOR_NAMES.double_quote,
        Id::ColorDoubleQuote,
        ColorSwitch::DoubleQuote,
        None,
    ),
    colored(
        COLOR_NAMES.heredoc,
        Id::ColorHeredoc,
        ColorSwitch::Heredoc,
        None,
    ),
    colored(COLOR_NAMES.url, Id::ColorUrl, ColorSwitch::Url, None),
    colored(
        COLOR_NAMES.keyword1,
        Id::ColorKeyword1,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword2,
        Id::ColorKeyword2,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword3,
        Id::ColorKeyword3,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword4,
        Id::ColorKeyword4,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword5,
        Id::ColorKeyword5,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword6,
        Id::ColorKeyword6,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword7,
        Id::ColorKeyword7,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword8,
        Id::ColorKeyword8,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword9,
        Id::ColorKeyword9,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    colored(
        COLOR_NAMES.keyword10,
        Id::ColorKeyword10,
        ColorSwitch::Keywords,
        SHARE_KEYWORDS,
    ),
    // 正規表現キーワードの色分けオン/オフ(`color_regex`)は、正規表現キーワードページの「使用する」のみで切り替える
    plain(COLOR_NAMES.regex1, Id::ColorRegex1),
    plain(COLOR_NAMES.regex2, Id::ColorRegex2),
    plain(COLOR_NAMES.regex3, Id::ColorRegex3),
    plain(COLOR_NAMES.regex4, Id::ColorRegex4),
    plain(COLOR_NAMES.regex5, Id::ColorRegex5),
    plain(COLOR_NAMES.regex6, Id::ColorRegex6),
    plain(COLOR_NAMES.regex7, Id::ColorRegex7),
    plain(COLOR_NAMES.regex8, Id::ColorRegex8),
    plain(COLOR_NAMES.regex9, Id::ColorRegex9),
    plain(COLOR_NAMES.regex10, Id::ColorRegex10),
    plain(COLOR_NAMES.diff_add, Id::ColorDiffAdd),
    plain(COLOR_NAMES.diff_change, Id::ColorDiffChange),
    plain(COLOR_NAMES.diff_delete, Id::ColorDiffDelete),
    plain(COLOR_NAMES.bookmark, Id::ColorBookmark),
    shown(
        COLOR_NAMES.note_line,
        Id::ColorNoteLine,
        Field::ShowNoteLines,
        None,
    ),
    colored(
        COLOR_NAMES.number,
        Id::ColorNumber,
        ColorSwitch::Number,
        None,
    ),
    shown(
        COLOR_NAMES.zenkaku_space,
        Id::ColorZenkakuSpace,
        Field::ShowZenkakuSpace,
        None,
    ),
    shown(COLOR_NAMES.eof, Id::ColorEof, Field::ShowEof, None),
    shown(
        COLOR_NAMES.minimap_view,
        Id::ColorMinimapView,
        Field::ShowMinimapView,
        None,
    ),
    // ---- 烈風固有の色: 本文まわり ----
    plain(COLOR_NAMES.completion, Id::ColorCompletion),
    plain(COLOR_NAMES.completion_border, Id::ColorCompletionBorder),
    plain(COLOR_NAMES.status_bar, Id::ColorStatusBar),
    plain(COLOR_NAMES.status_bar_border, Id::ColorStatusBarBorder),
    plain(COLOR_NAMES.scroll_bar, Id::ColorScrollBar),
    plain(COLOR_NAMES.table_grid, Id::ColorTableGrid),
    plain(COLOR_NAMES.table_band, Id::ColorTableBand),
    plain(COLOR_NAMES.table_header, Id::ColorTableHeader),
    plain(COLOR_NAMES.table_cursor, Id::ColorTableCursor),
    plain(COLOR_NAMES.csv_column1, Id::ColorCsvColumn1),
    plain(COLOR_NAMES.csv_column2, Id::ColorCsvColumn2),
    plain(COLOR_NAMES.csv_column3, Id::ColorCsvColumn3),
    plain(COLOR_NAMES.csv_column4, Id::ColorCsvColumn4),
    plain(COLOR_NAMES.csv_column5, Id::ColorCsvColumn5),
    plain(COLOR_NAMES.csv_column6, Id::ColorCsvColumn6),
    plain(COLOR_NAMES.csv_column7, Id::ColorCsvColumn7),
    plain(COLOR_NAMES.csv_column8, Id::ColorCsvColumn8),
    // ---- 烈風固有の色: 画面の部品 ----
    plain(COLOR_NAMES.panel, Id::ColorPanel),
    plain(COLOR_NAMES.panel_border, Id::ColorPanelBorder),
    plain(COLOR_NAMES.field, Id::ColorField),
    plain(COLOR_NAMES.field_disabled, Id::ColorFieldDisabled),
    plain(COLOR_NAMES.control_border, Id::ColorControlBorder),
    plain(
        COLOR_NAMES.control_border_disabled,
        Id::ColorControlBorderDisabled,
    ),
    plain(COLOR_NAMES.focus_border, Id::ColorFocusBorder),
    plain(COLOR_NAMES.button, Id::ColorButton),
    plain(COLOR_NAMES.text_disabled, Id::ColorTextDisabled),
    plain(COLOR_NAMES.check_mark, Id::ColorCheckMark),
    plain(COLOR_NAMES.check_mark_disabled, Id::ColorCheckMarkDisabled),
    plain(COLOR_NAMES.toolbar, Id::ColorToolbar),
    plain(COLOR_NAMES.toolbar_border, Id::ColorToolbarBorder),
    plain(
        COLOR_NAMES.toolbar_icon_disabled,
        Id::ColorToolbarIconDisabled,
    ),
    plain(COLOR_NAMES.toolbar_hover, Id::ColorToolbarHover),
    plain(COLOR_NAMES.toolbar_pressed, Id::ColorToolbarPressed),
    plain(COLOR_NAMES.toolbar_separator, Id::ColorToolbarSeparator),
    plain(COLOR_NAMES.tab_bar, Id::ColorTabBar),
    plain(COLOR_NAMES.tab_hover, Id::ColorTabHover),
    plain(COLOR_NAMES.tab_current, Id::ColorTabCurrent),
    plain(COLOR_NAMES.tab_separator, Id::ColorTabSeparator),
    plain(COLOR_NAMES.tab_close_hover, Id::ColorTabCloseHover),
    plain(COLOR_NAMES.tab_drop_mark, Id::ColorTabDropMark),
    plain(COLOR_NAMES.menu, Id::ColorMenu),
    plain(COLOR_NAMES.menu_selected, Id::ColorMenuSelected),
    plain(COLOR_NAMES.menu_disabled, Id::ColorMenuDisabled),
    plain(COLOR_NAMES.menu_separator, Id::ColorMenuSeparator),
    plain(COLOR_NAMES.dialog, Id::ColorDialog),
    plain(COLOR_NAMES.dialog_field, Id::ColorDialogField),
    plain(COLOR_NAMES.dialog_border, Id::ColorDialogBorder),
    plain(COLOR_NAMES.dialog_disabled, Id::ColorDialogDisabled),
    plain(COLOR_NAMES.list_selected, Id::ColorListSelected),
];

/// 指定タイプのトグル項目の現在値
fn toggle_value(toggle: Toggle, def: &TypeDef, values: &TypeValues) -> bool {
    match toggle {
        Toggle::Field(f) => values.bool(f),
        Toggle::Switch(s) => match s {
            ColorSwitch::Comment => def.colors.comment,
            ColorSwitch::SingleQuote => def.colors.single_quote,
            ColorSwitch::DoubleQuote => def.colors.double_quote,
            ColorSwitch::Number => def.colors.number,
            ColorSwitch::Url => def.colors.url,
            ColorSwitch::Keywords => def.colors.keywords,
            ColorSwitch::Regex => def.colors.regex,
            ColorSwitch::If0 => def.colors.if0,
            ColorSwitch::Heredoc => def.colors.heredoc,
        },
    }
}

/// ダイアログ起動時の色テーブル生成元
#[derive(Clone, Debug)]
pub(crate) struct ColorSource {
    /// 設定ファイルの上書きを適用したライト・ダーク各パレット
    pub(crate) light: Palette,
    pub(crate) dark: Palette,
    /// 初期編集対象(現在有効)のテーマ
    pub(crate) theme: Theme,
    /// 強調キーワードセット名一覧
    pub(crate) sets: Vec<String>,
    /// 共通設定フォント(タイプ別のフォント名・サイズが未指定時の表示用)
    pub(crate) font: FontChoice,
}

impl ColorSource {
    pub(crate) fn new(settings: &Settings, theme: Theme, table: &TypeTable) -> Self {
        Self {
            light: settings.palette(Theme::Light).clone(),
            dark: settings.palette(Theme::Dark).clone(),
            theme,
            sets: table.sets().iter().map(|s| s.name.clone()).collect(),
            font: FontChoice {
                face: settings.text(Key::FontFace).to_string(),
                size_pt: settings.float(Key::FontSize) as f32,
            },
        }
    }
}

/// 色テーブル UI 用のデータ(行・ライト/ダーク各パレット・編集対象テーマ)
pub(crate) fn colors_edit(def: &TypeDef, values: &TypeValues, source: &ColorSource) -> ColorsEdit {
    let rows = COLOR_ROWS
        .iter()
        .map(|r| ColorRow {
            name: r.name.to_string(),
            label: tr(r.label).to_string(),
            toggle: r.toggle.map(|t| toggle_value(t, def, values)),
            share: r.share,
        })
        .collect();
    let table = |p: &Palette| -> Vec<ColorItem> {
        COLOR_ROWS
            .iter()
            .map(|r| p.item(r.name).copied().unwrap_or(p.text))
            .collect()
    };
    ColorsEdit::new(
        rows,
        table(&source.light),
        table(&source.dark),
        source.theme,
    )
}

/// 変更された切り替え項目を `types.toml` 用の変更リストに変換する(共有行は重複排除)
pub(crate) fn toggle_changes(edit: &ColorsEdit) -> Vec<TypeChange> {
    let mut out: Vec<TypeChange> = Vec::new();
    for (row, on) in edit.changed_toggles() {
        let Some(toggle) = COLOR_ROWS.get(row).and_then(|r| r.toggle) else {
            continue;
        };
        let change = match toggle {
            Toggle::Field(f) => TypeChange::Field(f, Setting::Bool(on)),
            Toggle::Switch(s) => TypeChange::Color(s, on),
        };
        if !out.contains(&change) {
            out.push(change);
        }
    }
    out
}

/// 変更された色項目(名前と変更後の値)。ライト・ダークの順
pub(crate) type ColorChanges = [Vec<(String, ColorItem)>; 2];

/// 変更された色をライト・ダーク別に抽出する
pub(crate) fn color_changes(edit: &ColorsEdit) -> ColorChanges {
    [edit.changed(Theme::Light), edit.changed(Theme::Dark)]
}

#[cfg(test)]
#[path = "../../../test/app/unit/colors/tests.rs"]
mod tests;
