//! 色の項目と、ライト・ダークの色の表。`view`・`ui`・`platform-win` が同じ表を見る。
//!
//! 項目は文字色・背景色・太字・下線を持つ。項目によって使うのは一部だけ(各項目の説明に書く)。
//! 使わない側の色は、項目の意味に近い無難な色にしてある。

use crate::types::Color;

/// 色の項目 1 つ分
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorItem {
    /// 文字・線・印の色
    pub fg: Color,
    /// 背景の色
    pub bg: Color,
    pub bold: bool,
    pub underline: bool,
}

/// `0xRRGGBB` から色を作る
pub const fn hex(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl ColorItem {
    /// 文字色と背景色(どちらも `0xRRGGBB`)。太字・下線なし
    pub const fn new(fg: u32, bg: u32) -> Self {
        Self {
            fg: hex(fg),
            bg: hex(bg),
            bold: false,
            underline: false,
        }
    }

    /// 下線つきにしたもの
    pub const fn underlined(mut self) -> Self {
        self.underline = true;
        self
    }

    /// `base` から `self` にする上書きの書き方(違う部分だけ。`apply_spec` で `base` に当てると `self` になる)。
    /// 同じなら空の文字列
    pub fn spec_from(&self, base: &ColorItem) -> String {
        let rgb = |c: Color| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
        let mut words: Vec<String> = Vec::new();
        if self.fg != base.fg {
            words.push(rgb(self.fg));
        }
        if self.bg != base.bg {
            words.push(format!("bg:{}", rgb(self.bg)));
        }
        if self.bold != base.bold {
            words.push(if self.bold { "bold" } else { "nobold" }.to_string());
        }
        if self.underline != base.underline {
            words.push(
                if self.underline {
                    "underline"
                } else {
                    "nounderline"
                }
                .to_string(),
            );
        }
        words.join(" ")
    }

    /// 上書き指定文字列を適用する。空白区切りで、`#RRGGBB` は文字色、`bg:#RRGGBB` は背景色、
    /// `bold` は太字、`underline` は下線(`nobold`・`nounderline` は解除)。指定した項目のみ変更し、不正なトークンがあれば何も変更せず false
    pub fn apply_spec(&mut self, spec: &str) -> bool {
        let mut next = *self;
        let mut any = false;
        for word in spec.split_whitespace() {
            any = true;
            if word == "bold" {
                next.bold = true;
            } else if word == "nobold" {
                next.bold = false;
            } else if word == "underline" {
                next.underline = true;
            } else if word == "nounderline" {
                next.underline = false;
            } else if let Some(rest) = word.strip_prefix("bg:") {
                match parse_rgb(rest) {
                    Some(c) => next.bg = c,
                    None => return false,
                }
            } else {
                match parse_rgb(word) {
                    Some(c) => next.fg = c,
                    None => return false,
                }
            }
        }
        if any {
            *self = next;
        }
        any
    }
}

/// `#RRGGBB`
fn parse_rgb(s: &str) -> Option<Color> {
    let digits = s.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(hex)
}

/// 列ごとの色の数
pub const CSV_COLUMN_COLORS: usize = 8;

/// 検索文字列の色の数(`search`・`search2`〜`search5`。単語単位の検索で語ごとに使い分ける)
pub const SEARCH_COLORS: usize = 5;

macro_rules! palette {
    ($($field:ident = $name:literal : $light:expr, $dark:expr;)*) => {
        /// 1 つのテーマの色の表
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct Palette {
            $(pub $field: ColorItem,)*
        }

        impl Palette {
            /// ライトの表
            pub const LIGHT: Palette = Palette { $($field: $light,)* };
            /// ダークの表
            pub const DARK: Palette = Palette { $($field: $dark,)* };
            /// 色の項目の名前(設定ファイルのキー)
            pub const NAMES: &'static [&'static str] = &[$($name,)*];

            /// 名前の項目
            pub fn item(&self, name: &str) -> Option<&ColorItem> {
                match name {
                    $($name => Some(&self.$field),)*
                    _ => None,
                }
            }

            /// 名前の項目(書き換え用)
            pub fn item_mut(&mut self, name: &str) -> Option<&mut ColorItem> {
                match name {
                    $($name => Some(&mut self.$field),)*
                    _ => None,
                }
            }
        }

        /// 色の項目の名前(設定ファイルのキー)を、項目ごとのフィールドで引くための表
        #[derive(Clone, Copy, Debug)]
        pub struct ColorNames {
            $(pub $field: &'static str,)*
        }

        /// 色の項目の名前の表。項目の名前を文字列で書き写さず、ここから引く
        pub const COLOR_NAMES: ColorNames = ColorNames { $($field: $name,)* };
    };
}

palette! {
    // ---- 本文と枠 ----
    // 本文の文字(fg)と背景(bg)
    text = "text": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xD4D4D4, 0x1E1F22);
    // キャレット(fg)
    caret = "caret": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xE8E8E8, 0x1E1F22);
    // 行番号の文字(fg)と行番号の欄の背景(bg)
    line_number = "line_number": ColorItem::new(0x787878, 0xF3F3F3), ColorItem::new(0x6E7681, 0x26282C);
    // 行番号の欄と本文の間の線(fg)
    line_number_border = "line_number_border": ColorItem::new(0xCDCDCD, 0xF3F3F3), ColorItem::new(0x3A3D42, 0x26282C);
    // 変更した行の行番号(fg)と欄の背景(bg)
    line_number_modified = "line_number_modified": ColorItem::new(0x0060C0, 0xF3F3F3), ColorItem::new(0x4FA3FF, 0x26282C);
    // 単語補完候補ポップアップの文字(fg)・背景(bg)・枠(completion_border の fg)
    completion = "completion": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xD4D4D4, 0x26282C);
    completion_border = "completion_border": ColorItem::new(0xA0A0A0, 0xFFFFFF), ColorItem::new(0x4A4D52, 0x26282C);
    // ブックマークのある行の行番号(fg)と欄の背景(bg)
    bookmark = "bookmark": ColorItem::new(0x1F5FA8, 0xCCE4F7), ColorItem::new(0x9CC4F0, 0x1F3A57);
    // 差分の印の追加・変更・削除: 印と行番号の字(fg)と、印の欄・行番号の背景(bg)
    diff_add = "diff_add": ColorItem::new(0x006400, 0xDFF5DF), ColorItem::new(0x7EDC7E, 0x1E3A1E);
    diff_change = "diff_change": ColorItem::new(0x7A4F00, 0xFFF0C8), ColorItem::new(0xE8C060, 0x3A3418);
    diff_delete = "diff_delete": ColorItem::new(0xB00000, 0xFBE0E0), ColorItem::new(0xFF8080, 0x3E1E1E);
    // ルーラーの線と数字(fg)と背景(bg)
    ruler = "ruler": ColorItem::new(0x000000, 0xEFEFEF), ColorItem::new(0x7D838C, 0x26282C);
    // ルーラーのキャレットの桁の印(fg)
    ruler_caret = "ruler_caret": ColorItem::new(0xA0A0A0, 0xEFEFEF), ColorItem::new(0xD4D4D4, 0x26282C);
    // ステータスバーの文字(fg)と背景(bg)
    status_bar = "status_bar": ColorItem::new(0x3C3C3C, 0xECECEC), ColorItem::new(0xC8C8C8, 0x2B2D31);
    // ステータスバーの上の線(fg)
    status_bar_border = "status_bar_border": ColorItem::new(0xD2D2D2, 0xECECEC), ColorItem::new(0x3A3D42, 0x2B2D31);
    // スクロールバーのつまみ(fg)と溝(bg)
    scroll_bar = "scroll_bar": ColorItem::new(0xBEBEBE, 0xF0F0F0), ColorItem::new(0x4A4E55, 0x26282C);
    // 選択範囲の背景(bg)
    selection = "selection": ColorItem::new(0x000000, 0xADD6FF), ColorItem::new(0xD4D4D4, 0x264F78);
    // 検索文字列の背景(bg)
    search = "search": ColorItem::new(0x000000, 0xFFF096), ColorItem::new(0xD4D4D4, 0x5E4B12);
    // 単語単位の検索で、2 つ目から 5 つ目の語の検索文字列の背景(bg)
    search2 = "search2": ColorItem::new(0x000000, 0xC8F0C8), ColorItem::new(0xD4D4D4, 0x2F5A2F);
    search3 = "search3": ColorItem::new(0x000000, 0xFFC8A0), ColorItem::new(0xD4D4D4, 0x8C3F1C);
    search4 = "search4": ColorItem::new(0x000000, 0xFFD0E0), ColorItem::new(0xD4D4D4, 0x6A2F48);
    search5 = "search5": ColorItem::new(0x000000, 0xA0F0E0), ColorItem::new(0xD4D4D4, 0x1A6458);
    // 半角空白・全角空白・タブ・改行の記号(fg)
    space = "space": ColorItem::new(0xC0C0C0, 0xFFFFFF), ColorItem::new(0x4A4F57, 0x1E1F22);
    zenkaku_space = "zenkaku_space": ColorItem::new(0xC0C0C0, 0xFFFFFF), ColorItem::new(0x4A4F57, 0x1E1F22);
    tab = "tab": ColorItem::new(0x808080, 0xFFFFFF), ColorItem::new(0x5A6069, 0x1E1F22);
    eol = "eol": ColorItem::new(0x0080FF, 0xFFFFFF), ColorItem::new(0x4F7FB8, 0x1E1F22);
    // IME がオンのときのキャレット(fg)。既定はキャレットと同じ色
    caret_ime_on = "caret_ime_on": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xE8E8E8, 0x1E1F22);
    // カーソル位置縦線(fg)。既定はカーソル行のアンダーラインと同じ色
    cursor_column = "cursor_column": ColorItem::new(0x3C78D8, 0xFFFFFF), ColorItem::new(0x5B8DD9, 0x1E1F22);
    // 偶数行の背景色(bg)。文字の色は本文と同じ
    even_line = "even_line": ColorItem::new(0x000000, 0xF5F5F5), ColorItem::new(0xD4D4D4, 0x26282B);
    // コントロールコードの枠(fg)。既定は TAB 記号と同じ色
    control_code = "control_code": ColorItem::new(0x808080, 0xFFFFFF), ColorItem::new(0x5A6069, 0x1E1F22);
    // 指定桁縦線とノート線(fg)。既定は行番号の区切り線と同じ色
    vertical_line = "vertical_line": ColorItem::new(0xCDCDCD, 0xF3F3F3), ColorItem::new(0x3A3D42, 0x26282C);
    note_line = "note_line": ColorItem::new(0xCDCDCD, 0xF3F3F3), ColorItem::new(0x3A3D42, 0x26282C);
    // 折り返し記号(fg)。既定は改行の記号と同じ色
    wrap_mark = "wrap_mark": ColorItem::new(0x0080FF, 0xFFFFFF), ColorItem::new(0x4F7FB8, 0x1E1F22);
    // 「[EOF]」の文字(fg)と背景(bg)
    eof = "eof": ColorItem::new(0x00FFFF, 0x000000), ColorItem::new(0x9AA0A6, 0x3A3D42);
    // カーソル行のアンダーライン(fg)
    cursor_line_underline = "cursor_line_underline": ColorItem::new(0x3C78D8, 0xFFFFFF), ColorItem::new(0x5B8DD9, 0x1E1F22);
    // カーソル行の背景(bg)
    cursor_line_background = "cursor_line_background": ColorItem::new(0x000000, 0xEEF3FB), ColorItem::new(0xD4D4D4, 0x2A2D32);
    // 対括弧の強調(bg)
    bracket = "bracket": ColorItem::new(0x000000, 0xDCD4F5), ColorItem::new(0xD4D4D4, 0x45405E);
    // ミニマップの表示範囲(bg)。文字の色は使わない
    minimap_view = "minimap_view": ColorItem::new(0x000000, 0xDADDE2), ColorItem::new(0xD4D4D4, 0x3A3D42);
    // ---- 色分け ----
    comment = "comment": ColorItem::new(0x2E7D32, 0xFFFFFF), ColorItem::new(0x6A9F6A, 0x1E1F22);
    single_quote = "single_quote": ColorItem::new(0xA3341F, 0xFFFFFF), ColorItem::new(0xD69D85, 0x1E1F22);
    double_quote = "double_quote": ColorItem::new(0xA3341F, 0xFFFFFF), ColorItem::new(0xD69D85, 0x1E1F22);
    number = "number": ColorItem::new(0x9A5B00, 0xFFFFFF), ColorItem::new(0xA8C99A, 0x1E1F22);
    url = "url": ColorItem::new(0x0060C0, 0xFFFFFF).underlined(), ColorItem::new(0x5AA9F0, 0x1E1F22).underlined();
    keyword1 = "keyword1": ColorItem::new(0x0030B0, 0xFFFFFF), ColorItem::new(0x6FA8F5, 0x1E1F22);
    keyword2 = "keyword2": ColorItem::new(0x7B2FA0, 0xFFFFFF), ColorItem::new(0xC894E0, 0x1E1F22);
    keyword3 = "keyword3": ColorItem::new(0x00707A, 0xFFFFFF), ColorItem::new(0x4EC1B4, 0x1E1F22);
    keyword4 = "keyword4": ColorItem::new(0x8A5A00, 0xFFFFFF), ColorItem::new(0xE0B060, 0x1E1F22);
    keyword5 = "keyword5": ColorItem::new(0xB0204A, 0xFFFFFF), ColorItem::new(0xE07A8C, 0x1E1F22);
    keyword6 = "keyword6": ColorItem::new(0x3D7000, 0xFFFFFF), ColorItem::new(0x9AC86A, 0x1E1F22);
    keyword7 = "keyword7": ColorItem::new(0x4B3CB0, 0xFFFFFF), ColorItem::new(0xA89AF0, 0x1E1F22);
    keyword8 = "keyword8": ColorItem::new(0x006A9A, 0xFFFFFF), ColorItem::new(0x5FB8D8, 0x1E1F22);
    keyword9 = "keyword9": ColorItem::new(0x9A2A8A, 0xFFFFFF), ColorItem::new(0xD88AD0, 0x1E1F22);
    keyword10 = "keyword10": ColorItem::new(0x505A90, 0xFFFFFF), ColorItem::new(0xA0A8E0, 0x1E1F22);
    regex1 = "regex1": ColorItem::new(0xC45A00, 0xFFFFFF), ColorItem::new(0xE8A33D, 0x1E1F22);
    regex2 = "regex2": ColorItem::new(0x00838F, 0xFFFFFF), ColorItem::new(0x5FC4C4, 0x1E1F22);
    regex3 = "regex3": ColorItem::new(0xA0307A, 0xFFFFFF), ColorItem::new(0xD98ACB, 0x1E1F22);
    regex4 = "regex4": ColorItem::new(0x4E7A00, 0xFFFFFF), ColorItem::new(0x9FCB5E, 0x1E1F22);
    regex5 = "regex5": ColorItem::new(0xC02020, 0xFFFFFF), ColorItem::new(0xE07070, 0x1E1F22);
    regex6 = "regex6": ColorItem::new(0x2F5FC0, 0xFFFFFF), ColorItem::new(0x7EA7F2, 0x1E1F22);
    regex7 = "regex7": ColorItem::new(0x7A6A00, 0xFFFFFF), ColorItem::new(0xC7B25A, 0x1E1F22);
    regex8 = "regex8": ColorItem::new(0x00805A, 0xFFFFFF), ColorItem::new(0x66C28E, 0x1E1F22);
    regex9 = "regex9": ColorItem::new(0x7A3CC0, 0xFFFFFF), ColorItem::new(0xC58CF0, 0x1E1F22);
    regex10 = "regex10": ColorItem::new(0xB05030, 0xFFFFFF), ColorItem::new(0xE0905A, 0x1E1F22);
    // `#if 0` の範囲(既定はコメントと同じ色)とヒアドキュメント(既定はダブルクォート文字列と同じ色)
    if0 = "if0": ColorItem::new(0x2E7D32, 0xFFFFFF), ColorItem::new(0x6A9F6A, 0x1E1F22);
    heredoc = "heredoc": ColorItem::new(0xA3341F, 0xFFFFFF), ColorItem::new(0xD69D85, 0x1E1F22);
    // ---- CSV の列ごとの色分け(文字の色 fg だけを使う。8 色をくり返す) ----
    csv_column1 = "csv_column1": ColorItem::new(0x0000C0, 0xFFFFFF), ColorItem::new(0x6CB6FF, 0x1E1F22);
    csv_column2 = "csv_column2": ColorItem::new(0xA00000, 0xFFFFFF), ColorItem::new(0xFF8080, 0x1E1F22);
    csv_column3 = "csv_column3": ColorItem::new(0x007000, 0xFFFFFF), ColorItem::new(0x7EE787, 0x1E1F22);
    csv_column4 = "csv_column4": ColorItem::new(0x8000A0, 0xFFFFFF), ColorItem::new(0xD2A8FF, 0x1E1F22);
    csv_column5 = "csv_column5": ColorItem::new(0xA05000, 0xFFFFFF), ColorItem::new(0xFFB86C, 0x1E1F22);
    csv_column6 = "csv_column6": ColorItem::new(0x007080, 0xFFFFFF), ColorItem::new(0x56D4DD, 0x1E1F22);
    csv_column7 = "csv_column7": ColorItem::new(0xC00070, 0xFFFFFF), ColorItem::new(0xFF7AC6, 0x1E1F22);
    csv_column8 = "csv_column8": ColorItem::new(0x505050, 0xFFFFFF), ColorItem::new(0xB0B0B0, 0x1E1F22);
    // ---- 表形式表示 ----
    // 罫線(fg)
    table_grid = "table_grid": ColorItem::new(0xD4D4D4, 0xFFFFFF), ColorItem::new(0x3A3D42, 0x1E1F22);
    // 列番号・行番号の帯と左上の隅(fg が字、bg が背景)
    table_band = "table_band": ColorItem::new(0x505050, 0xEFEFEF), ColorItem::new(0xA0A0A0, 0x26282C);
    // 固定した見出し行(fg が字、bg が背景)
    table_header = "table_header": ColorItem::new(0x000000, 0xE6EEF8), ColorItem::new(0xD4D4D4, 0x1E2A38);
    // 今のセルの枠(fg)
    table_cursor = "table_cursor": ColorItem::new(0x3C78C8, 0xFFFFFF), ColorItem::new(0x4C8DFF, 0x1E1F22);
    // ---- パネル(検索・置換・行ジャンプ・Grep) ----
    // パネルの背景(bg)
    panel ="panel": ColorItem::new(0x000000, 0xF3F3F3), ColorItem::new(0xD4D4D4, 0x2B2D31);
    // パネルの下の線(fg)
    panel_border = "panel_border": ColorItem::new(0xCDCDCD, 0xF3F3F3), ColorItem::new(0x3A3D42, 0x2B2D31);
    // 入力欄の背景(bg)。無効時は field_disabled
    field = "field": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xD4D4D4, 0x1E1F22);
    field_disabled = "field_disabled": ColorItem::new(0x000000, 0xECECEC), ColorItem::new(0xD4D4D4, 0x26282C);
    // コントロールの枠(fg)。無効時は control_border_disabled
    control_border = "control_border": ColorItem::new(0x828282, 0xFFFFFF), ColorItem::new(0x4A4E55, 0x1E1F22);
    control_border_disabled = "control_border_disabled": ColorItem::new(0xBEBEBE, 0xFFFFFF), ColorItem::new(0x3A3D42, 0x1E1F22);
    // フォーカスのあるコントロールの枠(fg)
    focus_border = "focus_border": ColorItem::new(0x3C78C8, 0xFFFFFF), ColorItem::new(0x4C8DFF, 0x1E1F22);
    // ボタンの背景(bg)
    button = "button": ColorItem::new(0x000000, 0xE1E1E1), ColorItem::new(0xD4D4D4, 0x3A3D42);
    // 無効なコントロールの文字(fg)
    text_disabled = "text_disabled": ColorItem::new(0x969696, 0xFFFFFF), ColorItem::new(0x7A7F87, 0x1E1F22);
    // チェックボックスのレ点とラジオボタンの点(fg)
    check_mark = "check_mark": ColorItem::new(0x1E1E1E, 0xFFFFFF), ColorItem::new(0xD4D4D4, 0x1E1F22);
    check_mark_disabled = "check_mark_disabled": ColorItem::new(0xA0A0A0, 0xFFFFFF), ColorItem::new(0x6A6F77, 0x1E1F22);
    // ---- ツールバー ----
    // アイコン(fg)とバーの背景(bg)
    toolbar = "toolbar": ColorItem::new(0x1F1F1F, 0xFFFFFF), ColorItem::new(0xC8C8C8, 0x2B2D31);
    toolbar_border = "toolbar_border": ColorItem::new(0xE5E5E5, 0xFFFFFF), ColorItem::new(0x3A3D42, 0x2B2D31);
    toolbar_icon_disabled = "toolbar_icon_disabled": ColorItem::new(0xA6A6A6, 0xFFFFFF), ColorItem::new(0x6A6F77, 0x2B2D31);
    toolbar_hover = "toolbar_hover": ColorItem::new(0x1F1F1F, 0xEDEDED), ColorItem::new(0xC8C8C8, 0x3A3D42);
    toolbar_pressed = "toolbar_pressed": ColorItem::new(0x1F1F1F, 0xE2E2E2), ColorItem::new(0xC8C8C8, 0x45484E);
    toolbar_separator = "toolbar_separator": ColorItem::new(0xE0E0E0, 0xFFFFFF), ColorItem::new(0x45484E, 0x2B2D31);
    // ---- タブバー ----
    // バーの背景(bg)と通常タブの文字(fg)
    tab_bar = "tab_bar": ColorItem::new(0x3C3C3C, 0xE6E6E6), ColorItem::new(0xA8ACB3, 0x2B2D31);
    // ホバー中のタブの背景(bg)と文字(fg)
    tab_hover = "tab_hover": ColorItem::new(0x1F1F1F, 0xF2F2F2), ColorItem::new(0xD4D4D4, 0x35383D);
    // アクティブタブの文字(fg)。背景は本文の背景(text の bg)を使用
    tab_current = "tab_current": ColorItem::new(0x1F1F1F, 0xFFFFFF), ColorItem::new(0xE8E8E8, 0x1E1F22);
    // タブ間の区切り線と本文側の境界線(fg)
    tab_separator = "tab_separator": ColorItem::new(0xC8C8C8, 0xE6E6E6), ColorItem::new(0x45484E, 0x2B2D31);
    // 閉じるボタン等のホバー・押下時の背景(bg)と×アイコン(fg)
    tab_close_hover = "tab_close_hover": ColorItem::new(0x1F1F1F, 0xD2D2D2), ColorItem::new(0xE8E8E8, 0x4A4E55);
    // ドラッグ挿入位置のマーカー(fg)
    tab_drop_mark = "tab_drop_mark": ColorItem::new(0x3C78C8, 0xE6E6E6), ColorItem::new(0x4C8DFF, 0x2B2D31);
    // ---- メニュー(ダークテーマ時のみ自前描画) ----
    menu = "menu": ColorItem::new(0x000000, 0xF0F0F0), ColorItem::new(0xD4D4D4, 0x2B2D31);
    menu_selected = "menu_selected": ColorItem::new(0x000000, 0x91C9F7), ColorItem::new(0xD4D4D4, 0x264F78);
    menu_disabled = "menu_disabled": ColorItem::new(0x6D6D6D, 0xF0F0F0), ColorItem::new(0x7A7F87, 0x2B2D31);
    menu_separator = "menu_separator": ColorItem::new(0xA0A0A0, 0xF0F0F0), ColorItem::new(0x4A4E55, 0x2B2D31);
    // ---- ダイアログ・アウトラインウィンドウ ----
    // 背景(bg)と文字(fg)
    dialog = "dialog": ColorItem::new(0x000000, 0xF0F0F0), ColorItem::new(0xD4D4D4, 0x2B2D31);
    // 入力欄・一覧・ツリーの背景(bg)と文字(fg)
    dialog_field = "dialog_field": ColorItem::new(0x000000, 0xFFFFFF), ColorItem::new(0xD4D4D4, 0x1E1F22);
    // 枠線・ツリーの線(fg)
    dialog_border = "dialog_border": ColorItem::new(0x828282, 0xF0F0F0), ColorItem::new(0x4A4E55, 0x2B2D31);
    // 無効なコントロールの文字(fg)
    dialog_disabled = "dialog_disabled": ColorItem::new(0x6D6D6D, 0xF0F0F0), ColorItem::new(0x7A7F87, 0x2B2D31);
    // 一覧・ツリーの選択項目の文字(fg)と背景(bg)
    list_selected = "list_selected": ColorItem::new(0xFFFFFF, 0x0078D7), ColorItem::new(0xD4D4D4, 0x264F78);
}

impl Palette {
    /// 強調キーワード `n`(1〜10)の項目
    pub fn keyword(&self, n: usize) -> &ColorItem {
        match n {
            1 => &self.keyword1,
            2 => &self.keyword2,
            3 => &self.keyword3,
            4 => &self.keyword4,
            5 => &self.keyword5,
            6 => &self.keyword6,
            7 => &self.keyword7,
            8 => &self.keyword8,
            9 => &self.keyword9,
            _ => &self.keyword10,
        }
    }

    /// 検索文字列の色 `n`(0 から。0 は `search`、1 は `search2` …。5 色をくり返す)の項目
    pub fn search_item(&self, n: usize) -> &ColorItem {
        match n % SEARCH_COLORS {
            0 => &self.search,
            1 => &self.search2,
            2 => &self.search3,
            3 => &self.search4,
            _ => &self.search5,
        }
    }

    /// CSV の列ごとの色 `n`(0 から。8 色をくり返す)の項目
    pub fn csv_column(&self, n: usize) -> &ColorItem {
        match n % CSV_COLUMN_COLORS {
            0 => &self.csv_column1,
            1 => &self.csv_column2,
            2 => &self.csv_column3,
            3 => &self.csv_column4,
            4 => &self.csv_column5,
            5 => &self.csv_column6,
            6 => &self.csv_column7,
            _ => &self.csv_column8,
        }
    }

    /// 正規表現キーワード `n`(1〜10)の項目
    pub fn regex(&self, n: usize) -> &ColorItem {
        match n {
            1 => &self.regex1,
            2 => &self.regex2,
            3 => &self.regex3,
            4 => &self.regex4,
            5 => &self.regex5,
            6 => &self.regex6,
            7 => &self.regex7,
            8 => &self.regex8,
            9 => &self.regex9,
            _ => &self.regex10,
        }
    }
}

/// 選んだテーマ
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn base(self) -> &'static Palette {
        match self {
            Theme::Light => &Palette::LIGHT,
            Theme::Dark => &Palette::DARK,
        }
    }
}

#[cfg(test)]
#[path = "../../../test/platform/unit/palette/tests.rs"]
mod tests;
