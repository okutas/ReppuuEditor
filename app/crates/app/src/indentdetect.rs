//! インデントスタイル自動検出の、現在文書のみに効かせる状態と適用ロジック。
//! 設定が ON のタイプで文書読込時(先頭サンプル範囲が揃った時)に、先頭行群の字下げから
//! タブ／スペース種別と幅を判定し、その文書の「Tab キー挿入文字」と字下げ 1 段幅のみに適用する。
//! 設定ファイルは書き換えず、表示上のタブ幅も変更しない。

use reppuu_core::{IndentOptions, IndentStyle, detect_indent_style_in};

use crate::app::Win;
use crate::config::TsvMode;

/// 現在文書の検出結果と検出待ちフラグ
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct IndentDetect {
    /// 検出の結果(検出していない・決まらなかったときは None で、タイプの値のまま)
    pub(crate) style: Option<IndentStyle>,
    /// 検出を待っている(本文の先頭の範囲がそろったとき、または読み終えたときに検出する)
    pub(crate) due: bool,
}

impl IndentDetect {
    /// 新しい文書: 結果は無く、検出を待つ
    pub(crate) fn pending() -> Self {
        Self {
            style: None,
            due: true,
        }
    }
}

/// タイプの字下げの設定 `base` に、検出の結果を当てる(タブで字下げするなら Tab キーはタブ、
/// 半角空白なら空白。幅が決まっていれば、字下げ 1 段の幅も)
pub(crate) fn with_style(mut base: IndentOptions, style: Option<IndentStyle>) -> IndentOptions {
    if let Some(s) = style {
        base.replace_tabs = !s.use_tabs;
        if let Some(width) = s.width {
            base.tab_width = width;
        }
    }
    base
}

impl Win {
    /// 今の文書に効かせる字下げの設定(タイプの値に、検出の結果を重ねたもの)
    pub(crate) fn indent_options(&self) -> IndentOptions {
        with_style(self.tview().indent.clone(), self.indent_detect.style)
    }

    /// 検出の対象か: そのタイプで設定が ON・ファイルを開いた文書(無題の新規でない)・Grep の結果のウィンドウでない・
    /// 表の読み方(TSV/CSV のテキスト表)でない
    fn indent_detect_wanted(&self) -> bool {
        let view = self.tview();
        view.detect_indent_style
            && self.editor.doc.path.is_some()
            && self.result_title.is_none()
            && view.tsv_mode == TsvMode::Normal
    }

    /// 検出を待っていて、対象の文書で、本文の先頭の範囲がそろっていれば検出して当てる。当てたら true
    pub(crate) fn indent_detect_if_due(&mut self) -> bool {
        if !self.indent_detect.due {
            return false;
        }
        if !self.indent_detect_wanted() {
            // 対象でない文書は、待たない(タイプや設定が変わったら、`indent_redetect` がまた待つ)
            self.indent_detect.due = false;
            return false;
        }
        if !self.sample_ready() {
            return false;
        }
        self.indent_detect.due = false;
        let style = detect_indent_style_in(&self.editor.doc.buffer);
        self.indent_detect.style = style;
        if style.is_some() {
            self.editor.set_indent_options(self.indent_options());
        }
        style.is_some()
    }

    /// タイプや設定が変更された: 検出結果を破棄してタイプ値へ戻し、先頭サンプルが揃っていれば再検出する
    /// (対象外になったタイプはタイプ値のまま)
    pub(crate) fn indent_redetect(&mut self) {
        self.indent_detect = IndentDetect::pending();
        self.editor.set_indent_options(self.indent_options());
        self.indent_detect_if_due();
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/indentdetect/tests.rs"]
mod tests;
