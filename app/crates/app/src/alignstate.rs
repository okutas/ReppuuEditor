//! 桁計算テーブルの再構築と、列の桁そろえ(タイプ別設定の TSV/CSV モード)の幅を決定するタイミング。
//!
//! 幅は本文の先頭(判定と同じ範囲)から算出する。決定するのは、判定範囲がそろったとき、開き直したとき、
//! タイプが替わったとき、タイプ別設定の TSV/CSV モードやタブ幅を変更したとき、文字幅(フォント・あいまい幅)が
//! 替わったときであり、通常の編集では再決定しない。桁そろえなしの桁計算は `Columns::plain` で取得できる。

use reppuu_core::TextBuffer;
use reppuu_csv::{Delimiter, column_starts, sample};
use reppuu_view::{AlignKind, Columns};

use crate::app::Win;
use crate::config::TsvMode;

impl TsvMode {
    /// そろえる区切り: 広げる字の種類と、幅を求めるときに本文を分ける文字。通常は None
    fn align(self) -> Option<(AlignKind, u8)> {
        match self {
            TsvMode::Normal => None,
            TsvMode::Tsv => Some((AlignKind::Tab, Delimiter::Tab.byte())),
            TsvMode::Csv => Some((AlignKind::Comma, Delimiter::Comma.byte())),
        }
    }
}

/// 桁計算テーブルを再構築する際の、桁そろえ幅の扱い
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlignPlan {
    /// まだ決定しない(文書を切り替えた直後。本文の先頭がそろうのを待つ)
    Wait,
    /// 現在の本文の先頭から決定する(まだそろっていなければ待つ)
    Decide,
    /// 文字幅(桁そろえなしの桁計算)が変わった場合のみ、現在の本文の先頭から再決定する。
    /// 変わらなければ現在の幅を維持する(フォントのみ変更時。編集後に拡大縮小しても列の並びが変わらないようにするため)
    OnWidthChange,
}

/// 桁計算テーブルの再構築結果
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ColumnsChange {
    /// 桁そろえなしの桁計算(タブ幅・あいまい幅)が変わった。長い行の区間を再構築する
    pub plain: bool,
    /// 桁計算が変わった(桁そろえのみの変更を含む)。表示行を再構築する
    pub any: bool,
}

/// 桁そろえ幅を現状のまま維持するか(フォントのみ変更時、文字幅が変わっていなければ維持)
fn keeps_width(plan: AlignPlan, plain_changed: bool) -> bool {
    plan == AlignPlan::OnWidthChange && !plain_changed
}

/// 桁そろえなしの桁計算 `plain` に `mode` の桁そろえを適用する。`ready` は幅決定用の範囲(`buf` の先頭)が
/// そろっているか。戻り値の bool は、範囲がそろうのを待っているか(TSV/CSV モードでまだ幅を決定できない状態)
fn align_columns(
    plain: Columns,
    mode: TsvMode,
    plan: AlignPlan,
    ready: bool,
    buf: &TextBuffer,
) -> (Columns, bool) {
    let Some((kind, separator)) = mode.align() else {
        return (plain, false);
    };
    if plan == AlignPlan::Wait || !ready {
        return (plain, true);
    }
    let starts = column_starts(&sample(buf), separator, &plain);
    (plain.with_align(kind, starts), false)
}

impl Win {
    /// 桁計算テーブル(現在のタイプのタブ幅・あいまい幅・桁そろえ)を再構築する。
    /// 長い行の区間と表示行は呼び出し側が再構築する
    pub(crate) fn refresh_columns(&mut self, plan: AlignPlan) -> ColumnsChange {
        let tab_width = self.tview().tab_width;
        let Some(gfx) = self.gfx.as_ref() else {
            return ColumnsChange::default();
        };
        let plain = self.prefs.columns(tab_width, &*gfx.measurer, &gfx.font);
        let plain_changed = plain != *gfx.columns.plain();
        if keeps_width(plan, plain_changed) {
            return ColumnsChange::default();
        }
        let (columns, waiting) = align_columns(
            plain,
            self.tview().tsv_mode,
            plan,
            self.sample_ready(),
            &self.editor.doc.buffer,
        );
        self.align_due = waiting;
        let Some(gfx) = self.gfx.as_mut() else {
            return ColumnsChange::default();
        };
        if columns == gfx.columns {
            return ColumnsChange::default();
        }
        gfx.columns = columns;
        // 桁計算が変わると括弧の表示桁も変わる
        self.brackets.invalidate();
        ColumnsChange {
            plain: plain_changed,
            any: true,
        }
    }

    /// 桁計算テーブルを再構築し、変化があれば長い行の区間と表示行も再構築する。変化があれば true(再描画は呼び出し側)
    pub(crate) fn rebuild_columns(&mut self, plan: AlignPlan) -> bool {
        let change = self.refresh_columns(plan);
        if !change.any {
            return false;
        }
        // 長い行の区間は、桁そろえなしの桁計算から構築されている
        if change.plain {
            let cfg = self.segment_config();
            self.editor.doc.buffer.set_segments(cfg);
        }
        self.rewrap();
        true
    }

    /// 幅決定用の範囲がそろうのを待っていて、そろっていれば幅を決定する(読み込み途中でも可)。
    /// 桁計算が変わったら true(再描画は呼び出し側)
    pub(crate) fn align_decide_if_due(&mut self) -> bool {
        if !(self.align_due && self.sample_ready()) {
            return false;
        }
        self.rebuild_columns(AlignPlan::Decide)
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/alignstate/tests.rs"]
mod tests;
