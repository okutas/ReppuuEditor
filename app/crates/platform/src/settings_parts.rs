//! 設定ダイアログの拡張コントロール(一覧編集・色テーブル・強調キーワード)および子ダイアログのデータ型と純粋関数。
//! ウィンドウを作らずにテストできるロジックのみをここに置き、UI 実装(`platform-win`)はこれを呼び出すだけにする。

use crate::palette::{ColorItem, Theme};
use crate::services::{
    COLUMN_LEFT, FileFilter, SettingsDialogSpec, SettingsField, SettingsGroup, SettingsPage,
    SettingsValue,
};
use crate::types::{Color, NativeWindow, Result};

// ---- 一覧の編集 ----

/// 一覧の列。幅は一覧の幅に対する割合(%)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListColumn {
    pub title: String,
    pub width_pct: u8,
}

/// 一覧の列を編集する欄(列と同じ数・同じ順に並べる)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListInput {
    /// 文字の入力欄
    Text { label: String, max_len: usize },
    /// コンボ。その列のセルは、選んだ番号の 10 進の文字列で持つ(一覧には選択肢の表示名を出す)
    Choice { label: String, options: Vec<String> },
    /// ファイルの参照: 文字の入力欄と、押すと `FileDialog` で選ぶ「...」のボタン(選んだパスが入力欄に入る)。
    /// `title` は「...」で出すダイアログの題、`filters` は選ぶファイルの種類(先頭が既定。空なら絞らない)。
    /// 「...」のボタンを持てるのは、入力欄の先頭から `LIST_BROWSE_MAX` 個まで
    File {
        label: String,
        max_len: usize,
        title: String,
        filters: Vec<FileFilter>,
    },
    /// 入力欄を持たない列(一覧に出すだけ。挿入・追加・更新で入る値は空の文字)
    ReadOnly,
}

/// 「...」のボタンを持てる、一覧の入力欄の数(入力欄の先頭から数える)
pub const LIST_BROWSE_MAX: usize = 5;

/// 一覧の横に並べるボタンの種類(並べる順)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListButton {
    First,
    Up,
    Down,
    Last,
    Insert,
    Append,
    Update,
    Delete,
}

impl ListButton {
    /// 並べる順
    pub const ALL: [ListButton; 8] = [
        ListButton::First,
        ListButton::Up,
        ListButton::Down,
        ListButton::Last,
        ListButton::Insert,
        ListButton::Append,
        ListButton::Update,
        ListButton::Delete,
    ];
}

/// 使うボタンと、その文言(`None` は使わない)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListButtons {
    pub first: Option<String>,
    pub up: Option<String>,
    pub down: Option<String>,
    pub last: Option<String>,
    pub insert: Option<String>,
    pub append: Option<String>,
    pub update: Option<String>,
    pub delete: Option<String>,
}

impl ListButtons {
    /// ボタン `button` の文言(使わないなら None)
    pub fn label(&self, button: ListButton) -> Option<&str> {
        match button {
            ListButton::First => &self.first,
            ListButton::Up => &self.up,
            ListButton::Down => &self.down,
            ListButton::Last => &self.last,
            ListButton::Insert => &self.insert,
            ListButton::Append => &self.append,
            ListButton::Update => &self.update,
            ListButton::Delete => &self.delete,
        }
        .as_deref()
    }

    /// 使うボタンを、並べる順に
    pub fn used(&self) -> Vec<(ListButton, &str)> {
        ListButton::ALL
            .into_iter()
            .filter_map(|b| self.label(b).map(|t| (b, t)))
            .collect()
    }
}

/// 入力行から一覧行に変換する際の検査。部品の通し番号と行データを受け取り、不正ならエラーメッセージを返す
pub type SettingsRowCheck<'a> = &'a dyn Fn(usize, &[String]) -> Option<String>;

/// 行を追加・更新する際に既存行一覧も参照する検査。部品の通し番号・既存行一覧・更新対象行番号
/// (挿入・追加時は None)・入力内容を受け取り、不正ならエラーメッセージを返す。`SettingsRowCheck` の前に実行する
pub type SettingsListCheck<'a> =
    &'a dyn Fn(usize, &[Vec<String>], Option<usize>, &[String]) -> Option<String>;

/// ボタンが使えるか。行が無い・選んでいない・端にいるとき使えない。`max_rows` に達したら挿入・追加は使えない
pub fn list_button_flags(
    rows: usize,
    selected: Option<usize>,
    max_rows: usize,
    button: ListButton,
) -> bool {
    let sel = selected.filter(|&i| i < rows);
    match button {
        ListButton::Insert | ListButton::Append => rows < max_rows,
        ListButton::Update | ListButton::Delete => sel.is_some(),
        ListButton::First | ListButton::Up => sel.is_some_and(|i| i > 0),
        ListButton::Down | ListButton::Last => sel.is_some_and(|i| i + 1 < rows),
    }
}

/// 一覧の中身と、選んでいる行
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListEdit {
    pub rows: Vec<Vec<String>>,
    pub selected: Option<usize>,
}

impl ListEdit {
    pub fn new(rows: Vec<Vec<String>>) -> Self {
        Self {
            rows,
            selected: None,
        }
    }

    /// ボタンを押したときの動き。`input` は入力欄の内容(列と同じ並び)。挿入・追加・更新は `check` で検査し、
    /// 誤りならその文を返して何も変えない。使えないボタンは何もせず Ok(false)。変えたら Ok(true)
    pub fn press(
        &mut self,
        button: ListButton,
        input: &[String],
        max_rows: usize,
        check: &dyn Fn(&[String]) -> Option<String>,
    ) -> std::result::Result<bool, String> {
        if !list_button_flags(self.rows.len(), self.selected, max_rows, button) {
            return Ok(false);
        }
        let sel = self.selected.unwrap_or(0);
        match button {
            ListButton::Insert | ListButton::Append | ListButton::Update => {
                if let Some(message) = check(input) {
                    return Err(message);
                }
                match button {
                    ListButton::Insert => {
                        let at = self.selected.unwrap_or(0).min(self.rows.len());
                        self.rows.insert(at, input.to_vec());
                        self.selected = Some(at);
                    }
                    ListButton::Append => {
                        self.rows.push(input.to_vec());
                        self.selected = Some(self.rows.len() - 1);
                    }
                    _ => self.rows[sel] = input.to_vec(),
                }
            }
            ListButton::Delete => {
                self.rows.remove(sel);
                self.selected = if self.rows.is_empty() {
                    None
                } else {
                    Some(sel.min(self.rows.len() - 1))
                };
            }
            ListButton::First => {
                let row = self.rows.remove(sel);
                self.rows.insert(0, row);
                self.selected = Some(0);
            }
            ListButton::Up => {
                self.rows.swap(sel, sel - 1);
                self.selected = Some(sel - 1);
            }
            ListButton::Down => {
                self.rows.swap(sel, sel + 1);
                self.selected = Some(sel + 1);
            }
            ListButton::Last => {
                let row = self.rows.remove(sel);
                self.rows.push(row);
                self.selected = Some(self.rows.len() - 1);
            }
        }
        Ok(true)
    }
}

/// 一覧に出す文字: 行のセルを列ごとに。コンボの列は選択肢の表示名にする(範囲の外・数字でないセルはそのまま)
pub fn list_display(inputs: &[ListInput], row: &[String]) -> Vec<String> {
    row.iter()
        .enumerate()
        .map(|(i, cell)| match inputs.get(i) {
            Some(ListInput::Choice { options, .. }) => cell
                .parse::<usize>()
                .ok()
                .and_then(|k| options.get(k))
                .cloned()
                .unwrap_or_else(|| cell.clone()),
            _ => cell.clone(),
        })
        .collect()
}

// ---- 色テーブル ----

/// 色の側(文字色・背景色)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSide {
    Fg,
    Bg,
}

/// 色テーブルの行 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorRow {
    /// 色の項目名(`Palette::NAMES` の 1 つ)
    pub name: String,
    /// 一覧表示名
    pub label: String,
    /// 色分け/表示チェック(有効・無効キーが無い行は None)
    pub toggle: Option<bool>,
    /// 同じ番号の行同士でチェック状態を共有する(変更時は同じ番号の全行が連動)
    pub share: Option<u8>,
}

/// 色テーブルの編集状態。ライト・ダークの 2 テーブルを保持し、表示テーマを切り替えても編集内容は失われない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorsEdit {
    pub rows: Vec<ColorRow>,
    pub light: Vec<ColorItem>,
    pub dark: Vec<ColorItem>,
    /// いま見せている(編集する)テーマ
    pub theme: Theme,
    original_light: Vec<ColorItem>,
    original_dark: Vec<ColorItem>,
    original_toggles: Vec<Option<bool>>,
}

impl ColorsEdit {
    /// `light`・`dark` は `rows` と同じ並び・同じ数。その時点の中身が「変えていない状態」になる
    pub fn new(
        rows: Vec<ColorRow>,
        light: Vec<ColorItem>,
        dark: Vec<ColorItem>,
        theme: Theme,
    ) -> Self {
        debug_assert!(light.len() == rows.len() && dark.len() == rows.len());
        Self {
            original_light: light.clone(),
            original_dark: dark.clone(),
            original_toggles: rows.iter().map(|r| r.toggle).collect(),
            rows,
            light,
            dark,
            theme,
        }
    }

    fn table_of(&self, theme: Theme) -> &[ColorItem] {
        match theme {
            Theme::Light => &self.light,
            Theme::Dark => &self.dark,
        }
    }

    fn table_mut(&mut self) -> &mut Vec<ColorItem> {
        match self.theme {
            Theme::Light => &mut self.light,
            Theme::Dark => &mut self.dark,
        }
    }

    /// 見せているテーマの表(行と同じ並び)
    pub fn table(&self) -> &[ColorItem] {
        self.table_of(self.theme)
    }

    /// 見せているテーマの行 `row` の項目
    pub fn item(&self, row: usize) -> Option<ColorItem> {
        self.table_of(self.theme).get(row).copied()
    }

    /// 行のチェックを `on` にする。同じ共有の番号の行すべてが同じになる。チェックの無い行は何もしない
    pub fn set_toggle(&mut self, row: usize, on: bool) {
        let Some(share) = self
            .rows
            .get(row)
            .filter(|r| r.toggle.is_some())
            .map(|r| r.share)
        else {
            return;
        };
        for (i, r) in self.rows.iter_mut().enumerate() {
            if r.toggle.is_some() && (i == row || (share.is_some() && r.share == share)) {
                r.toggle = Some(on);
            }
        }
    }

    pub fn set_bold(&mut self, row: usize, on: bool) {
        if let Some(item) = self.table_mut().get_mut(row) {
            item.bold = on;
        }
    }

    pub fn flip_bold(&mut self, row: usize) {
        if let Some(item) = self.item(row) {
            self.set_bold(row, !item.bold);
        }
    }

    pub fn set_underline(&mut self, row: usize, on: bool) {
        if let Some(item) = self.table_mut().get_mut(row) {
            item.underline = on;
        }
    }

    pub fn flip_underline(&mut self, row: usize) {
        if let Some(item) = self.item(row) {
            self.set_underline(row, !item.underline);
        }
    }

    /// 行の色を差し替える
    pub fn set_color(&mut self, row: usize, side: ColorSide, color: Color) {
        if let Some(item) = self.table_mut().get_mut(row) {
            match side {
                ColorSide::Fg => item.fg = color,
                ColorSide::Bg => item.bg = color,
            }
        }
    }

    /// 統一: `rows` で真の行の `side` の色を `color` にそろえる。見せているテーマの表だけを変える
    pub fn unify(&mut self, side: ColorSide, color: Color, rows: &[bool]) {
        for (i, on) in rows.iter().enumerate() {
            if *on {
                self.set_color(i, side, color);
            }
        }
    }

    /// 開いたときの表と違う項目だけを、(色の項目の名前, 項目)の並びにする。`theme` の表
    pub fn changed(&self, theme: Theme) -> Vec<(String, ColorItem)> {
        let (now, before) = match theme {
            Theme::Light => (&self.light, &self.original_light),
            Theme::Dark => (&self.dark, &self.original_dark),
        };
        self.rows
            .iter()
            .zip(now.iter().zip(before))
            .filter(|(_, (a, b))| a != b)
            .map(|(r, (a, _))| (r.name.clone(), *a))
            .collect()
    }

    /// 開いたときと違うチェックの行(行の番号, 今の値)。共有する行は、変わった行がすべて入る
    pub fn changed_toggles(&self) -> Vec<(usize, bool)> {
        self.rows
            .iter()
            .zip(&self.original_toggles)
            .enumerate()
            .filter_map(|(i, (r, before))| match (r.toggle, before) {
                (Some(now), Some(b)) if now != *b => Some((i, now)),
                _ => None,
            })
            .collect()
    }

    /// 統一の小さなダイアログの指定。`rows` は一覧の全行(見せているテーマの色で出す)。`color` は最初の統一色
    pub fn unify_spec(
        &self,
        side: ColorSide,
        color: Color,
        texts: &ColorUnifyTexts,
    ) -> ColorUnifySpec {
        let table = self.table_of(self.theme);
        ColorUnifySpec {
            title: match side {
                ColorSide::Fg => texts.title_fg.clone(),
                ColorSide::Bg => texts.title_bg.clone(),
            },
            prompt: texts.prompt.clone(),
            unified_label: texts.unified_label.clone(),
            color,
            rows: self
                .rows
                .iter()
                .zip(table)
                .map(|(r, item)| ColorUnifyRow {
                    label: r.label.clone(),
                    item: *item,
                })
                .collect(),
            fg_label: texts.fg_label.clone(),
            bg_label: texts.bg_label.clone(),
            check_all_text: texts.check_all_text.clone(),
            uncheck_all_text: texts.uncheck_all_text.clone(),
            ok_text: texts.ok_text.clone(),
            cancel_text: texts.cancel_text.clone(),
        }
    }
}

/// `#RRGGBB`
pub fn color_hex(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// 色テーブルコントロールの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorsTexts {
    /// 一覧の列の題(項目・文字色・背景色)
    pub name_column: String,
    pub fg_column: String,
    pub bg_column: String,
    /// 一覧の下の部品
    pub toggle_label: String,
    pub bold_label: String,
    pub underline_label: String,
    pub fg_button: String,
    pub bg_button: String,
    /// 「文字色統一」「背景色統一」のボタン
    pub unify_fg_button: String,
    pub unify_bg_button: String,
    pub unify: ColorUnifyTexts,
}

/// 統一の小さなダイアログの文言(題は側ごと)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorUnifyTexts {
    pub title_fg: String,
    pub title_bg: String,
    pub prompt: String,
    pub unified_label: String,
    pub fg_label: String,
    pub bg_label: String,
    pub check_all_text: String,
    pub uncheck_all_text: String,
    pub ok_text: String,
    pub cancel_text: String,
}

/// 統一の小さなダイアログの一覧の行
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorUnifyRow {
    pub label: String,
    /// 名前を描く色・太字・下線(一覧の下の表示にも使う)
    pub item: ColorItem,
}

/// 統一の小さなダイアログの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorUnifySpec {
    pub title: String,
    pub prompt: String,
    pub unified_label: String,
    /// 最初の統一色
    pub color: Color,
    pub rows: Vec<ColorUnifyRow>,
    /// 一覧の下に選んでいる行の色を出すときの見出し
    pub fg_label: String,
    pub bg_label: String,
    pub check_all_text: String,
    pub uncheck_all_text: String,
    pub ok_text: String,
    pub cancel_text: String,
}

impl ColorUnifySpec {
    /// 一覧の下に出す、選んでいる行の今の文字色・背景色(`文字色: #RRGGBB   背景色: #RRGGBB`)。行が無ければ空
    pub fn current_text(&self, row: Option<usize>) -> String {
        match row.and_then(|r| self.rows.get(r)) {
            Some(r) => format!(
                "{}: {}   {}: {}",
                self.fg_label,
                color_hex(r.item.fg),
                self.bg_label,
                color_hex(r.item.bg)
            ),
            None => String::new(),
        }
    }
}

/// 統一の小さなダイアログの結果(OK のとき)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorUnifyOutcome {
    /// 選んだ統一色
    pub color: Color,
    /// 行ごとのチェック
    pub checks: Vec<bool>,
}

/// 文字色統一・背景色統一ダイアログ(モーダル)。イベントハンドラー内からは呼ばないこと
pub trait ColorUnifyDialog {
    /// OK なら統一色と行ごとのチェック、キャンセルなら None
    fn show_unify(
        &self,
        owner: NativeWindow,
        spec: &ColorUnifySpec,
    ) -> Result<Option<ColorUnifyOutcome>>;
}

// ---- 1 行入力 ----

/// 1 行入力のダイアログの指定
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextInputSpec {
    pub title: String,
    pub prompt: String,
    pub initial: String,
    /// 入力できる文字数の上限(UTF-16 の単位)
    pub max_len: usize,
    pub ok_text: String,
    pub cancel_text: String,
}

/// 1 行入力ダイアログ(モーダル)。イベントハンドラー内からは呼ばないこと
pub trait TextInputDialog {
    /// OK 時に `validate` がエラーメッセージを返したらそれを表示して入力欄に戻る。OK なら入力文字列、キャンセルなら None
    fn ask(
        &self,
        owner: NativeWindow,
        spec: &TextInputSpec,
        validate: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<String>>;
}

// ---- 強調キーワード ----

/// 強調キーワードの上限(`syntax` の定数を、呼び出し側が渡す)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeywordLimits {
    /// 1 語の文字数
    pub word_len_max: usize,
    /// 1 セットの語の数
    pub words_per_set_max: usize,
    /// セットの数(組み込みを含む)
    pub sets_max: usize,
    /// セットの名前の文字数
    pub name_len_max: usize,
}

/// 語・セットの操作を断る理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeywordError {
    /// 語が空
    EmptyWord,
    /// 語に空白がある
    SpaceInWord,
    /// 語が長すぎる
    WordTooLong,
    /// 同じ語がある
    DuplicateWord,
    /// 1 セットの語の数が上限
    WordsFull,
    /// 語の番号が範囲の外
    NoSuchWord,
    /// 名前が空
    EmptyName,
    /// 名前が長すぎる
    NameTooLong,
    /// 同じ名前のセットがある
    DuplicateName,
    /// セットの数が上限
    SetsFull,
}

/// 強調キーワードのセット 1 つの編集中の姿
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetEdit {
    /// 開いたときの名前(新しく足したセットは None)
    pub original: Option<String>,
    pub name: String,
    /// 組み込みのセットか
    pub builtin: bool,
    /// 半角英字の大小を区別しない(語は小文字で持つ)
    pub ignore_case: bool,
    /// 語(昇順・重なりなし)
    pub words: Vec<String>,
}

impl SetEdit {
    /// 新しい空のセット
    pub fn new_empty(name: &str) -> Self {
        Self {
            original: None,
            name: name.to_string(),
            builtin: false,
            ignore_case: false,
            words: Vec::new(),
        }
    }

    /// 入力された語をそろえた形(前後の空白を除き、区別しないセットなら半角英字を小文字にする)
    pub fn normalize(&self, word: &str) -> String {
        let w = word.trim();
        if self.ignore_case {
            w.to_ascii_lowercase()
        } else {
            w.to_string()
        }
    }

    fn check_word(word: &str, limits: &KeywordLimits) -> std::result::Result<(), KeywordError> {
        if word.is_empty() {
            Err(KeywordError::EmptyWord)
        } else if word.contains(char::is_whitespace) {
            Err(KeywordError::SpaceInWord)
        } else if word.chars().count() > limits.word_len_max {
            Err(KeywordError::WordTooLong)
        } else {
            Ok(())
        }
    }

    /// 語の入力の検査(何も変えない)。`edit` は編集する語の番号(足すなら None)。通ればそろえた語を返す。
    /// 入力の途中の検査にも使う
    pub fn validate_word(
        &self,
        word: &str,
        edit: Option<usize>,
        limits: &KeywordLimits,
    ) -> std::result::Result<String, KeywordError> {
        if edit.is_some_and(|i| i >= self.words.len()) {
            return Err(KeywordError::NoSuchWord);
        }
        let w = self.normalize(word);
        Self::check_word(&w, limits)?;
        match (self.words.binary_search(&w), edit) {
            (Ok(at), Some(i)) if at == i => Ok(w),
            (Ok(_), _) => Err(KeywordError::DuplicateWord),
            (Err(_), None) if self.words.len() >= limits.words_per_set_max => {
                Err(KeywordError::WordsFull)
            }
            (Err(_), _) => Ok(w),
        }
    }

    /// 語を足す。並びの正しい位置に入り、その位置を返す
    pub fn add_word(
        &mut self,
        word: &str,
        limits: &KeywordLimits,
    ) -> std::result::Result<usize, KeywordError> {
        let w = self.validate_word(word, None, limits)?;
        let at = self.words.binary_search(&w).unwrap_or_else(|p| p);
        self.words.insert(at, w);
        Ok(at)
    }

    /// 語 `index` を `word` に替える。入る位置を返す(同じ語に替えるなら何も変えない)
    pub fn edit_word(
        &mut self,
        index: usize,
        word: &str,
        limits: &KeywordLimits,
    ) -> std::result::Result<usize, KeywordError> {
        let w = self.validate_word(word, Some(index), limits)?;
        if self.words[index] == w {
            return Ok(index);
        }
        self.words.remove(index);
        let at = self.words.binary_search(&w).unwrap_or_else(|p| p);
        self.words.insert(at, w);
        Ok(at)
    }

    /// 語 `index` を消す。消したら true
    pub fn remove_word(&mut self, index: usize) -> bool {
        if index < self.words.len() {
            self.words.remove(index);
            true
        } else {
            false
        }
    }

    /// 整理: 使えない語(空・空白を含む・長すぎる)を消し、区別しないなら半角英字を小文字にし、並べて重なりを除く。
    /// 消した使えない語の数を返す
    pub fn tidy(&mut self, limits: &KeywordLimits) -> usize {
        let before = self.words.len();
        let ignore_case = self.ignore_case;
        self.words.retain(|w| Self::check_word(w, limits).is_ok());
        let removed = before - self.words.len();
        if ignore_case {
            for w in &mut self.words {
                *w = w.to_ascii_lowercase();
            }
        }
        self.words.sort();
        self.words.dedup();
        removed
    }
}

/// セットの名前を検査する(何も変えない。`skip` の番号のセットは同じ名前を許す)。そろえた名前を返す。
/// 入力の途中の検査にも使う
pub fn check_set_name(
    sets: &[SetEdit],
    skip: Option<usize>,
    name: &str,
    limits: &KeywordLimits,
) -> std::result::Result<String, KeywordError> {
    let n = name.trim();
    if n.is_empty() {
        Err(KeywordError::EmptyName)
    } else if n.chars().count() > limits.name_len_max {
        Err(KeywordError::NameTooLong)
    } else if sets
        .iter()
        .enumerate()
        .any(|(i, s)| Some(i) != skip && s.name == n)
    {
        Err(KeywordError::DuplicateName)
    } else {
        Ok(n.to_string())
    }
}

/// 空のセットを最後に足す。足した番号を返す
pub fn add_set(
    sets: &mut Vec<SetEdit>,
    name: &str,
    limits: &KeywordLimits,
) -> std::result::Result<usize, KeywordError> {
    if sets.len() >= limits.sets_max {
        return Err(KeywordError::SetsFull);
    }
    let n = check_set_name(sets, None, name, limits)?;
    sets.push(SetEdit::new_empty(&n));
    Ok(sets.len() - 1)
}

/// セット `index` の名前を替える(組み込みも替えられる)
pub fn rename_set(
    sets: &mut [SetEdit],
    index: usize,
    name: &str,
    limits: &KeywordLimits,
) -> std::result::Result<(), KeywordError> {
    if index >= sets.len() {
        return Ok(());
    }
    let n = check_set_name(sets, Some(index), name, limits)?;
    sets[index].name = n;
    Ok(())
}

/// セット `index` を消す(組み込みも消せる)。消したセットを返す
pub fn remove_set(sets: &mut Vec<SetEdit>, index: usize) -> Option<SetEdit> {
    (index < sets.len()).then(|| sets.remove(index))
}

/// セットを足せるか(上限に達していないか)
pub fn can_add_set(sets: &[SetEdit], limits: &KeywordLimits) -> bool {
    sets.len() < limits.sets_max
}

/// 語を足せるか
pub fn can_add_word(set: &SetEdit, limits: &KeywordLimits) -> bool {
    set.words.len() < limits.words_per_set_max
}

/// 強調キーワードコントロールの文言とエラーメッセージ(`{max}` は上限値に置換される)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeywordTexts {
    /// セット名のコンボの前のラベル
    pub set_label: String,
    pub change_button: String,
    pub add_set_button: String,
    pub remove_set_button: String,
    pub add_word_button: String,
    pub edit_word_button: String,
    pub delete_word_button: String,
    pub tidy_button: String,
    pub case_label: String,
    /// 件数の表示: `{max}`(語の文字数の上限)・`{count}`(登録数)・`{limit}`(1 セットの上限)
    pub count_format: String,
    /// セットの削除の確認: `{name}`
    pub remove_set_confirm: String,
    /// 整理の結果: `{count}`(削除した語の数)
    pub tidy_result: String,
    pub add_set_title: String,
    pub rename_set_title: String,
    pub set_name_prompt: String,
    pub add_word_title: String,
    pub edit_word_title: String,
    pub word_prompt: String,
    pub ok_text: String,
    pub cancel_text: String,
    pub empty_word: String,
    pub space_in_word: String,
    pub word_too_long: String,
    pub duplicate_word: String,
    pub words_full: String,
    pub empty_name: String,
    pub name_too_long: String,
    pub duplicate_name: String,
    pub sets_full: String,
}

impl KeywordTexts {
    /// 断る理由の文
    pub fn message(&self, error: KeywordError, limits: &KeywordLimits) -> String {
        let (text, max) = match error {
            KeywordError::EmptyWord | KeywordError::NoSuchWord => (&self.empty_word, 0),
            KeywordError::SpaceInWord => (&self.space_in_word, 0),
            KeywordError::WordTooLong => (&self.word_too_long, limits.word_len_max),
            KeywordError::DuplicateWord => (&self.duplicate_word, 0),
            KeywordError::WordsFull => (&self.words_full, limits.words_per_set_max),
            KeywordError::EmptyName => (&self.empty_name, 0),
            KeywordError::NameTooLong => (&self.name_too_long, limits.name_len_max),
            KeywordError::DuplicateName => (&self.duplicate_name, 0),
            KeywordError::SetsFull => (&self.sets_full, limits.sets_max),
        };
        text.replace("{max}", &max.to_string())
    }

    /// 件数の表示の文
    pub fn count_text(&self, count: usize, limits: &KeywordLimits) -> String {
        self.count_format
            .replace("{max}", &limits.word_len_max.to_string())
            .replace("{count}", &count.to_string())
            .replace("{limit}", &limits.words_per_set_max.to_string())
    }
}

/// 強調キーワードの選択の欄の数(強調キーワード 1〜10)
pub const KEYWORD_PICK_COUNT: usize = 10;

/// 選んだセットの名前の並びから、空きを前に詰めた並びを作る(空きは None)
pub fn pack_names(slots: &[Option<String>]) -> Vec<String> {
    slots.iter().flatten().cloned().collect()
}

/// 名前の並びを、`count` 個の欄に置く(足りない欄は None。多い分は捨てる)
pub fn names_to_slots(names: &[String], count: usize) -> Vec<Option<String>> {
    (0..count).map(|i| names.get(i).cloned()).collect()
}

/// 1 つ目の欄を替えた並び(空きは前に詰める)。`first` が None なら 1 つ目を空にする
pub fn set_first_name(names: &[String], first: Option<String>) -> Vec<String> {
    let mut slots = names_to_slots(names, KEYWORD_PICK_COUNT);
    slots[0] = first;
    pack_names(&slots)
}

/// 強調キーワードの選択の小さなダイアログの文言
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeywordPickDialog {
    pub title: String,
    pub ok_text: String,
    pub cancel_text: String,
    /// 欄のラベル(`KEYWORD_PICK_COUNT` 個)
    pub labels: Vec<String>,
}

/// 強調キーワードの設定の小さなダイアログの指定: 1 ページ・枠なしで、欄ごとのコンボ(「なし」と `sets`)を並べる。
/// 欄は `names` の順に埋まる(`sets` に無い名前の欄は「なし」)
pub fn keyword_pick_spec(
    dialog: &KeywordPickDialog,
    none_text: &str,
    sets: &[String],
    names: &[String],
) -> SettingsDialogSpec {
    let mut options = vec![none_text.to_string()];
    options.extend(sets.iter().cloned());
    let fields = (0..KEYWORD_PICK_COUNT)
        .map(|i| SettingsField::Choice {
            label: dialog.labels.get(i).cloned().unwrap_or_default(),
            options: options.clone(),
            selected: names
                .get(i)
                .and_then(|n| sets.iter().position(|s| s == n))
                .map_or(0, |p| p + 1),
        })
        .collect();
    SettingsDialogSpec {
        title: dialog.title.clone(),
        search_hint: String::new(),
        pages: vec![SettingsPage::untitled(vec![SettingsGroup {
            title: String::new(),
            column: COLUMN_LEFT,
            fields,
        }])],
        ok_text: dialog.ok_text.clone(),
        cancel_text: dialog.cancel_text.clone(),
        open_file_text: String::new(),
        open_file_enabled: false,
        footer_button: None,
        help_text: String::new(),
        enables: Vec::new(),
        page: Default::default(),
    }
}

/// 強調キーワードの設定の小さなダイアログの値から、選んだセットの名前の並びを作る(空きは前に詰める)
pub fn keyword_pick_names(values: &[SettingsValue], sets: &[String]) -> Vec<String> {
    let slots: Vec<Option<String>> = values
        .iter()
        .map(|v| match v {
            SettingsValue::Choice(k) if *k > 0 => sets.get(k - 1).cloned(),
            _ => None,
        })
        .collect();
    pack_names(&slots)
}

#[cfg(test)]
#[path = "../../../test/platform/unit/settings_parts/tests.rs"]
mod tests;
