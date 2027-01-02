//! シンタックスハイライト行頭状態のチェックポイント表と、そのバックグラウンド再計算。
//!
//! テーブルは文書(ウィンドウ)ごとに保持し、行をまたぐ状態を持つタイプ(`Highlighter::spans_lines`)のみ生成する。
//! 読み込み中は読込済み位置まで、編集後は未検証のチェックポイント以降をバックグラウンドスレッドで前方スキャンする。
//! 検索などのバックグラウンド処理(`BgJob`)や表示行の再計算とは別スレッドで並列動作できる。
//! 結果は `UserEvent` で UI スレッドへ通知する。テーブルと再計算の仕組みは `marktable.rs`(CSV 用と共通)。

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use reppuu_core::LineChange;
use reppuu_syntax::{Highlighter, Scan, StateTable};

use crate::app::{PUMP_BUDGET, UserEvent, Win};
use crate::highlight::repaint_due;
use crate::marktable::{MarkState, Pumped};

/// チェックポイント表とバックグラウンド再計算ジョブ
pub(crate) type HlState = MarkState<Arc<Highlighter>>;

impl Win {
    /// チェックポイント表を現在の色分けルールに合わせる(タイプ変更・設定再読み込み時は再構築する)。
    /// 未計算領域があればバックグラウンドジョブを起動する
    pub(crate) fn sync_hl_state(&mut self) {
        let hl = self.highlighter().filter(|h| h.spans_lines());
        match (hl, self.hl_state.as_ref()) {
            (None, None) => return,
            (None, Some(_)) => self.drop_hl_state(),
            (Some(h), Some(st)) if Arc::ptr_eq(&h, &st.scanner) => {}
            (Some(h), _) => {
                self.drop_hl_state();
                self.hl_state = Some(HlState::new(h, StateTable::<Scan>::edit));
            }
        }
        self.kick_hl_job();
    }

    /// チェックポイント表を破棄する(実行中ジョブは中止する)。CSV レコード表も破棄する
    pub(crate) fn drop_hl_state(&mut self) {
        if let Some(mut st) = self.hl_state.take() {
            st.cancel();
        }
        self.hl_provisional = None;
        self.drop_csv_state();
    }

    /// 本文が書き換わった(1 件の書き換え・元に戻す・やり直し)。区切りの表を直す(CSV のレコードの表も)。
    /// `bytes_before` は書き換える前の本文のバイト数。`first_changed` は、全体を入れ替えた書き換えで、
    /// 最初に変わった位置(これより前の区切りは残す)。分からなければ None
    pub(crate) fn hl_edited(
        &mut self,
        change: LineChange,
        bytes_before: usize,
        first_changed: Option<usize>,
    ) {
        if let Some(st) = self.hl_state.as_mut() {
            st.edited(&self.editor.doc.buffer, change, bytes_before, first_changed);
            self.kick_hl_job();
        }
        // 絞り込みの印の直し方は、書き換える前のレコードの区切りの表から決める(表を直す前に)
        let plan = self.filter_plan_edit();
        self.csv_edited(change, bytes_before, first_changed);
        self.filter_finish_edit(plan);
    }

    /// 未計算箇所(未検証チェックポイント、読み込みで増えた本文)がありジョブ未実行なら、バックグラウンドで開始する
    pub(crate) fn kick_hl_job(&mut self) {
        let Some(st) = self.hl_state.as_mut() else {
            return;
        };
        let (proxy, flag, key) = (self.proxy.clone(), self.hl_wake_pending.clone(), self.key);
        st.kick(&self.editor.doc.buffer, move || {
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = proxy.send_event(UserEvent::Highlight(key));
            }
        });
    }

    /// バックグラウンド再計算の結果を反映する(時間予算まで。残りは次の通知で継続)。
    /// 仮状態で描画していた箇所が確定したら再描画する
    pub(crate) fn pump_hl(&mut self) {
        self.hl_wake_pending.store(false, Ordering::Release);
        let Pumped {
            changed,
            done,
            more,
        } = match self.hl_state.as_mut() {
            Some(st) => st.pump(Instant::now(), PUMP_BUDGET),
            None => Pumped::default(),
        };
        if more && !self.hl_wake_pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::Highlight(self.key));
        }
        if done {
            // 仕事の間に増えた本文(読み込み)や、確かめていない区切りがあれば、続けて始める
            self.kick_hl_job();
        }
        // 仮状態で描画していた箇所は、計算完了したチェックポイントから再取得して再描画する
        // (検証済み位置が正しく描画できる位置に届いたときに 1 回のみ)
        if changed
            && let Some(st) = self.hl_state.as_ref()
            && repaint_due(self.hl_provisional, st.table.verified_to())
        {
            self.hl_provisional = None;
            // ミニマップのキャッシュ行には仮状態で作られたものがあるため、再構築する
            self.minimap_invalidate();
            self.paint_all();
        }
    }
}
