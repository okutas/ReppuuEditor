//! タイプの定義

/// タイプごとに上書き可能な設定項目。`types.toml` のキー名は設定側の表で定義する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    WrapMode,
    WrapColumn,
    TabWidth,
    InsertSpaces,
    AutoIndent,
    AutoIndentZenkakuSpace,
    LineNumbers,
    Ruler,
    ShowSpace,
    ShowZenkakuSpace,
    ShowTab,
    ShowEol,
    ShowEof,
    CursorLineUnderline,
    CursorLineBackground,
    BracketHighlight,
    NewEncoding,
    NewCodePage,
    PreferCesu8,
    NewBom,
    NewEol,
    ConfirmMixedEol,
    TsvMode,
    CsvDelimiter,
    CsvQuote,
    CsvColumnColors,
    CsvHeader,
    SmartIndent,
    IndentChars,
    TrimOnNewline,
    WordFile,
    CompleteIgnoreCase,
    CompleteFromFile,
    CompleteKeywords,
    LineNumberDigits,
    LineNumberSeparator,
    LineNumberSeparatorChar,
    SmartIndentIgnoreStrings,
    SmartIndentIgnoreComments,
    SmartIndentSplitUndo,
    DetectIndentStyle,
    ImeSwitch,
    ImeState,
    DocIcon,
    WordWrap,
    KinsokuHead,
    KinsokuHeadChars,
    KinsokuTail,
    KinsokuTailChars,
    HangPunctuation,
    HangEol,
    HideHangingMargin,
    WrapIndent,
    LineNumberUnit,
    ShowWrapMark,
    UseTypeFont,
    TypeFontFace,
    TypeFontSize,
    CharSpacing,
    LineSpacing,
    TabMark,
    TabMarkText,
    VerticalLines,
    ShowCursorColumn,
    ShowEvenLines,
    ShowControlCodes,
    ShowVerticalLines,
    ShowNoteLines,
    Heredoc,
    ShowMinimapView,
    BackgroundImage,
    BackgroundPosition,
    BackgroundOffsetX,
    BackgroundOffsetY,
    BackgroundRepeatX,
    BackgroundRepeatY,
    BackgroundScrollX,
    BackgroundScrollY,
    BackgroundOpacity,
    ExtHelp,
    ExtHtmlHelp,
    HtmlHelpSingle,
    KeywordHelp,
    KeywordHelpAll,
    KeywordHelpShowWord,
    KeywordHelpPrefix,
    KeywordHelpMenu,
}

/// `Field::KeywordHelpMenu` の値: 説明表示中の右クリックメニュー項目を非表示・先頭・末尾のいずれにするか
pub const KEYWORD_HELP_MENU_NONE: &str = "none";
pub const KEYWORD_HELP_MENU_TOP: &str = "top";
pub const KEYWORD_HELP_MENU_BOTTOM: &str = "bottom";

/// タイプに登録できるキーワードヘルプ辞書数の上限
pub const KEYWORD_DICTS_MAX: usize = 20;

/// ヒアドキュメントの書式(`Field::Heredoc` の値)
pub const HEREDOC_NONE: &str = "none";
pub const HEREDOC_PHP: &str = "php";
pub const HEREDOC_SHELL: &str = "shell";

/// `Field` の数
pub const FIELD_COUNT: usize = 87;

impl Field {
    /// 定義順の一覧
    pub const ALL: [Field; FIELD_COUNT] = [
        Field::WrapMode,
        Field::WrapColumn,
        Field::TabWidth,
        Field::InsertSpaces,
        Field::AutoIndent,
        Field::AutoIndentZenkakuSpace,
        Field::LineNumbers,
        Field::Ruler,
        Field::ShowSpace,
        Field::ShowZenkakuSpace,
        Field::ShowTab,
        Field::ShowEol,
        Field::ShowEof,
        Field::CursorLineUnderline,
        Field::CursorLineBackground,
        Field::BracketHighlight,
        Field::NewEncoding,
        Field::NewCodePage,
        Field::PreferCesu8,
        Field::NewBom,
        Field::NewEol,
        Field::ConfirmMixedEol,
        Field::TsvMode,
        Field::CsvDelimiter,
        Field::CsvQuote,
        Field::CsvColumnColors,
        Field::CsvHeader,
        Field::SmartIndent,
        Field::IndentChars,
        Field::TrimOnNewline,
        Field::WordFile,
        Field::CompleteIgnoreCase,
        Field::CompleteFromFile,
        Field::CompleteKeywords,
        Field::LineNumberDigits,
        Field::LineNumberSeparator,
        Field::LineNumberSeparatorChar,
        Field::SmartIndentIgnoreStrings,
        Field::SmartIndentIgnoreComments,
        Field::SmartIndentSplitUndo,
        Field::DetectIndentStyle,
        Field::ImeSwitch,
        Field::ImeState,
        Field::DocIcon,
        Field::WordWrap,
        Field::KinsokuHead,
        Field::KinsokuHeadChars,
        Field::KinsokuTail,
        Field::KinsokuTailChars,
        Field::HangPunctuation,
        Field::HangEol,
        Field::HideHangingMargin,
        Field::WrapIndent,
        Field::LineNumberUnit,
        Field::ShowWrapMark,
        Field::UseTypeFont,
        Field::TypeFontFace,
        Field::TypeFontSize,
        Field::CharSpacing,
        Field::LineSpacing,
        Field::TabMark,
        Field::TabMarkText,
        Field::VerticalLines,
        Field::ShowCursorColumn,
        Field::ShowEvenLines,
        Field::ShowControlCodes,
        Field::ShowVerticalLines,
        Field::ShowNoteLines,
        Field::Heredoc,
        Field::ShowMinimapView,
        Field::BackgroundImage,
        Field::BackgroundPosition,
        Field::BackgroundOffsetX,
        Field::BackgroundOffsetY,
        Field::BackgroundRepeatX,
        Field::BackgroundRepeatY,
        Field::BackgroundScrollX,
        Field::BackgroundScrollY,
        Field::BackgroundOpacity,
        Field::ExtHelp,
        Field::ExtHtmlHelp,
        Field::HtmlHelpSingle,
        Field::KeywordHelp,
        Field::KeywordHelpAll,
        Field::KeywordHelpShowWord,
        Field::KeywordHelpPrefix,
        Field::KeywordHelpMenu,
    ];
}

/// タイプごとの設定値
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

/// 行コメント定義。`column` が 0 のときは桁不問(1 始まりで、指定桁から始まるときのみ一致)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineComment {
    pub start: String,
    pub column: u32,
}

/// ブロックコメント(始まりと終わり)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockComment {
    pub start: String,
    pub end: String,
}

/// 文字列エスケープのルール
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StringEscape {
    #[default]
    C,
    Plsql,
    Html,
    Csharp,
    Python,
}

impl StringEscape {
    pub const ALL: [(StringEscape, &'static str); 5] = [
        (StringEscape::C, "c"),
        (StringEscape::Plsql, "plsql"),
        (StringEscape::Html, "html"),
        (StringEscape::Csharp, "csharp"),
        (StringEscape::Python, "python"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(e, _)| *e == self)
            .map_or("c", |(_, n)| n)
    }

    pub fn from_name(name: &str) -> Option<StringEscape> {
        Self::ALL
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(name.trim()))
            .map(|(e, _)| *e)
    }
}

/// 色分け対象項目の有効・無効フラグ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSwitches {
    pub comment: bool,
    pub single_quote: bool,
    pub double_quote: bool,
    pub number: bool,
    pub url: bool,
    pub keywords: bool,
    pub regex: bool,
    /// `#if 0` 範囲(既定はオフ)
    pub if0: bool,
    /// ヒアドキュメント(既定はオフ。書式は `Field::Heredoc`)
    pub heredoc: bool,
}

impl Default for ColorSwitches {
    fn default() -> Self {
        Self {
            comment: true,
            single_quote: true,
            double_quote: true,
            number: true,
            url: true,
            keywords: true,
            regex: true,
            if0: false,
            heredoc: false,
        }
    }
}

/// タイプ 1 つの定義
#[derive(Clone, Debug, PartialEq)]
pub struct TypeDef {
    /// 識別名(英小文字・数字・`_`)
    pub id: String,
    pub name: String,
    /// 英語 UI で表示する名前(未設定なら `name`)
    pub name_en: Option<String>,
    /// 拡張子欄(カンマ区切り、ドットなし。`*`・`?` を含む場合はファイル名全体と照合)
    pub extensions: String,
    pub line_comments: [LineComment; 3],
    pub block_comments: [Option<BlockComment>; 2],
    pub string_escape: StringEscape,
    pub string_single_line: bool,
    pub string_to_eol: bool,
    /// 使用するキーワードセット名(1 つ目が「強調キーワード1」の色)
    pub keywords: Vec<String>,
    /// 正規表現キーワード(`色項目名 /パターン/k` 形式の文字列)
    pub regex_keywords: Vec<String>,
    /// ファイルツリー設定: 各フォルダの設定ファイルを読むか、既定の設定ファイル名、項目リスト(1 項目 1 文字列)
    pub file_tree_load_folder_files: bool,
    pub file_tree_default_file: String,
    pub file_tree_items: Vec<String>,
    /// キーワードヘルプの辞書ファイル(設定に書かれたパスのまま。先頭から優先検索)
    pub keyword_help_dicts: Vec<String>,
    pub colors: ColorSwitches,
    /// アウトライン解析方式の識別名
    pub outline: String,
    pub outline_rule_file: Option<String>,
    /// タイプ固有の設定値(`Field` と同じ順。未設定の項目は None で共通設定を使用)
    pub fields: Vec<Option<Setting>>,
    /// 組み込みのタイプか
    pub builtin: bool,
}

impl TypeDef {
    /// 未設定状態の空のタイプ定義を生成する
    pub fn blank(id: &str, name: &str) -> TypeDef {
        TypeDef {
            id: id.to_string(),
            name: name.to_string(),
            name_en: None,
            extensions: String::new(),
            line_comments: Default::default(),
            block_comments: [None, None],
            string_escape: StringEscape::C,
            string_single_line: true,
            string_to_eol: false,
            keywords: Vec::new(),
            regex_keywords: Vec::new(),
            file_tree_load_folder_files: false,
            file_tree_default_file: String::new(),
            file_tree_items: Vec::new(),
            keyword_help_dicts: Vec::new(),
            colors: ColorSwitches::default(),
            outline: "text".to_string(),
            outline_rule_file: None,
            fields: vec![None; FIELD_COUNT],
            builtin: false,
        }
    }

    /// 画面表示名(英語モードで英語名があればそちらを返す)
    pub fn display_name(&self, english: bool) -> &str {
        match (&self.name_en, english) {
            (Some(en), true) if !en.is_empty() => en,
            _ => &self.name,
        }
    }

    pub fn field(&self, field: Field) -> Option<&Setting> {
        self.fields.get(field as usize).and_then(Option::as_ref)
    }

    pub fn set_field(&mut self, field: Field, value: Option<Setting>) {
        if self.fields.len() < FIELD_COUNT {
            self.fields.resize(FIELD_COUNT, None);
        }
        self.fields[field as usize] = value;
    }
}

/// 識別名として妥当か(英小文字・数字・`_` のみで非空)
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}
