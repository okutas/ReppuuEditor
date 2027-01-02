//! テーブル列の絞り込みダイアログ(`TableFilterDialog`)インターフェースと、値一覧のチェック状態管理(`TableFilterList`)。
//! OS に依存するコードは持たない。実装は platform-win が行う。
//!
//! 値一覧はダイアログ表示後に呼び出し側がバックグラウンドで収集し、ダイアログのタイマーで受け取る(1 回のみ)。

use crate::types::{NativeWindow, Result};

/// 呼び出し側の結果を受け取る間隔(ミリ秒)
pub const TABLE_FILTER_POLL_MS: u32 = 50;

/// 比べ方の数
pub const TABLE_FILTER_OPS: usize = 10;

/// 開いたときの選び方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableFilterMode {
    /// 値を選ぶ
    Values,
    /// 比べ方で選ぶ
    Condition,
}

/// ダイアログの指定。文言は呼び出し側(app)が決める(`&` がアクセスキー)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableFilterSpec {
    pub title: String,
    /// ダイアログの左上の角を置く画面の位置(はみ出すときは、ダイアログが画面の作業領域の中へ寄せる)
    pub anchor: (i32, i32),
    /// 並べ替えの 2 つのボタンの文言と、使えるか
    pub sort_asc_text: String,
    pub sort_desc_text: String,
    pub sort_enabled: bool,
    /// 「値を選ぶ」の文言
    pub by_values_text: String,
    /// 検索の欄の名前
    pub search_label: String,
    /// 一覧の先頭の行と、空の値の行の文言
    pub select_all_text: String,
    pub blank_text: String,
    /// 値収集中のメッセージと上限超過時のメッセージ(件数は呼び出し側が埋め込んで渡す)
    pub collecting_text: String,
    pub too_many_text: String,
    /// 「比べ方で選ぶ」の文言と、比べ方の `TABLE_FILTER_OPS` 個の文言(一覧にこの順で並べる)
    pub by_condition_text: String,
    pub op_texts: [String; TABLE_FILTER_OPS],
    /// 「この列の絞り込みを解除」の文言と、使えるか
    pub clear_text: String,
    pub clear_enabled: bool,
    pub ok_text: String,
    pub cancel_text: String,
    /// 開いたときの選び方と、比べ方の番号・比べる値
    pub mode: TableFilterMode,
    pub op: usize,
    pub operand: String,
}

/// 集めた値(1 回だけ届く)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableFilterValues {
    /// 一覧に出す文字(表示用に整えたもの。違う値ごとに 1 つ)
    pub items: Vec<String>,
    /// `items` の初めのチェック
    pub checked: Vec<bool>,
    /// 空の値があれば、その初めのチェック
    pub blank: Option<bool>,
    /// 違う値が上限を超えたか
    pub overflow: bool,
}

/// ダイアログが呼ぶ処理
pub struct TableFilterHandlers<'a> {
    /// `TABLE_FILTER_POLL_MS` ごとに呼ぶ。値が届いていれば返す。届いたあとは呼ばない
    pub receive: &'a dyn Fn() -> Option<TableFilterValues>,
}

/// ダイアログを閉じたときの答え
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableFilterClosed {
    /// 何も変えずに閉じた
    Cancel,
    /// 並べ替えのボタン
    Sort { descending: bool },
    /// この列の絞り込みを解除
    ClearColumn,
    /// 値を選ぶで OK: 検索の欄が空で、一覧の値と空がすべてチェック(列の条件を外す)
    AllValues,
    /// 値を選ぶで OK: チェックした値(渡した `items` の番号)と、空をチェックしたか
    Values { items: Vec<usize>, blank: bool },
    /// 比べ方で選ぶで OK: 比べ方の番号(`op_texts` の番号)と比べる値
    Condition { op: usize, operand: String },
}

pub trait TableFilterDialog {
    /// 列の絞り込みダイアログ(モーダル。サイズ変更不可)。
    /// モーダルループを回すため、イベントハンドラー内からは呼ばないこと(app の `Notice` 経由で表示する)
    fn show_table_filter(
        &self,
        owner: NativeWindow,
        spec: &TableFilterSpec,
        handlers: &TableFilterHandlers<'_>,
    ) -> Result<TableFilterClosed>;
}

/// 一覧の 1 行の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterRow {
    /// 先頭の「(すべて選択)」
    SelectAll,
    /// 値(渡された `items` の番号)
    Value(usize),
    /// 最後の「(空白)」
    Blank,
}

/// 値一覧のチェック状態管理。表示行・チェック状態・検索フィルタおよび OK 時の戻り値を決定する
#[derive(Clone, Debug, Default)]
pub struct TableFilterList {
    items: Vec<String>,
    checked: Vec<bool>,
    blank: Option<bool>,
    overflow: bool,
    received: bool,
    /// 検索の語(小文字に読み替えたもの)。空なら絞らない
    term: String,
    /// いま出している値の番号(`items` の中)
    shown: Vec<usize>,
    /// 検索を始める前のチェック
    saved: Option<(Vec<bool>, Option<bool>)>,
}

impl TableFilterList {
    pub fn new() -> Self {
        Self::default()
    }

    /// 集めた値を受け取る(受け取ったあとは、一覧に出す)
    pub fn receive(&mut self, values: TableFilterValues) {
        let mut checked = values.checked;
        checked.resize(values.items.len(), true);
        self.items = values.items;
        self.checked = checked;
        self.blank = values.blank;
        self.overflow = values.overflow;
        self.received = true;
        self.term.clear();
        self.saved = None;
        self.refresh_shown();
    }

    /// 値を受け取り済みか
    pub fn received(&self) -> bool {
        self.received
    }

    /// 違う値が上限を超えたか
    pub fn overflow(&self) -> bool {
        self.overflow
    }

    fn refresh_shown(&mut self) {
        self.shown = if self.term.is_empty() {
            (0..self.items.len()).collect()
        } else {
            (0..self.items.len())
                .filter(|&i| self.items[i].to_lowercase().contains(&self.term))
                .collect()
        };
    }

    /// 空の行を出しているか(空があり、検索の語が無いとき)
    fn blank_shown(&self) -> bool {
        self.blank.is_some() && self.term.is_empty()
    }

    /// 出す行の数(先頭の「(すべて選択)」を含む。値を受け取るまでは 0)
    pub fn row_count(&self) -> usize {
        if !self.received {
            return 0;
        }
        1 + self.shown.len() + usize::from(self.blank_shown())
    }

    /// 行 `row` の種類
    pub fn row_kind(&self, row: usize) -> Option<FilterRow> {
        if row >= self.row_count() {
            return None;
        }
        if row == 0 {
            return Some(FilterRow::SelectAll);
        }
        match self.shown.get(row - 1) {
            Some(&i) => Some(FilterRow::Value(i)),
            None => Some(FilterRow::Blank),
        }
    }

    /// 行 `row` の文字。先頭の行と空の行は、渡された文言
    pub fn row_text<'a>(&'a self, row: usize, select_all: &'a str, blank: &'a str) -> &'a str {
        match self.row_kind(row) {
            Some(FilterRow::SelectAll) => select_all,
            Some(FilterRow::Value(i)) => &self.items[i],
            Some(FilterRow::Blank) => blank,
            None => "",
        }
    }

    /// 出している値と空が、すべてチェックされているか(何も出していなければ false)
    pub fn all_checked(&self) -> bool {
        let values_empty = self.shown.is_empty() && !self.blank_shown();
        !values_empty
            && self.shown.iter().all(|&i| self.checked[i])
            && (!self.blank_shown() || self.blank == Some(true))
    }

    /// 行 `row` のチェック。先頭の行は、出している値と空がすべてチェックされているときだけ付く
    pub fn row_checked(&self, row: usize) -> bool {
        match self.row_kind(row) {
            Some(FilterRow::SelectAll) => self.all_checked(),
            Some(FilterRow::Value(i)) => self.checked[i],
            Some(FilterRow::Blank) => self.blank == Some(true),
            None => false,
        }
    }

    /// 行 `row` のチェックを切り替える。先頭の行は、出している値と空がすべてチェックなら全部外し、そうでなければ全部付ける
    pub fn toggle_row(&mut self, row: usize) {
        match self.row_kind(row) {
            Some(FilterRow::SelectAll) => {
                let on = !self.all_checked();
                for i in self.shown.clone() {
                    self.checked[i] = on;
                }
                if self.blank_shown() {
                    self.blank = Some(on);
                }
            }
            Some(FilterRow::Value(i)) => self.checked[i] = !self.checked[i],
            Some(FilterRow::Blank) => self.blank = self.blank.map(|b| !b),
            None => {}
        }
    }

    /// 検索の語を決める。語があれば、大小を区別せず、その文字を含む値だけを出し、出た値をすべてチェックにする
    /// (空は語を含まないので出さない)。語を空に戻したら、検索の前のチェックに戻す
    pub fn set_search(&mut self, term: &str) {
        let term = term.to_lowercase();
        if term == self.term {
            return;
        }
        if term.is_empty() {
            if let Some((checked, blank)) = self.saved.take() {
                self.checked = checked;
                self.blank = blank;
            }
            self.term = term;
            self.refresh_shown();
            return;
        }
        if self.saved.is_none() {
            self.saved = Some((self.checked.clone(), self.blank));
        }
        self.term = term;
        self.refresh_shown();
        for i in self.shown.clone() {
            self.checked[i] = true;
        }
    }

    /// 検索の語が空か
    pub fn search_is_empty(&self) -> bool {
        self.term.is_empty()
    }

    /// 値を選ぶ側の OK を押せるか: 値を受け取り済みで、出している値か空のどれか 1 つはチェック
    pub fn can_ok(&self) -> bool {
        self.received
            && (self.shown.iter().any(|&i| self.checked[i])
                || (self.blank_shown() && self.blank == Some(true)))
    }

    /// OK の答え(押せないときは None)
    pub fn answer(&self) -> Option<TableFilterClosed> {
        if !self.can_ok() {
            return None;
        }
        if self.term.is_empty() && self.checked.iter().all(|&c| c) && self.blank != Some(false) {
            return Some(TableFilterClosed::AllValues);
        }
        let items = self
            .shown
            .iter()
            .copied()
            .filter(|&i| self.checked[i])
            .collect();
        Some(TableFilterClosed::Values {
            items,
            blank: self.blank_shown() && self.blank == Some(true),
        })
    }
}

#[cfg(test)]
#[path = "../../../test/platform/unit/table_filter/tests.rs"]
mod tests;
