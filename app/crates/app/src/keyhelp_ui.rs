//! キーワードヘルプのウィンドウ側処理: 辞書のバックグラウンド読み込みと共有、300ms 静止後の検索、
//! 説明枠の表示・非表示、右クリックメニュー項目の処理、自動表示の切り替え。
//!
//! 辞書仕様・検索・表示行の組み立て・メニュー項目の追加は `keyhelp.rs`(UI 非依存)、
//! 枠のレイアウトと描画は `reppuu_ui` の純粋なコンポーネントが担う。本ファイルは状態とタイミングを管理する。
//! 「キーワードヘルプを使う」が無効なタイプでは、イベント処理後の確認(`keyhelp_tick`)も
//! 単語切り出し・タイマー待機も行わない(有効フラグの判定のみ)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reppuu_config::{Id, Key, Value, tr, trf};
use reppuu_core::word_range_at;
use reppuu_platform::{DiskStamp, FileStore, Rect, UiFont};
use reppuu_ui::{
    Env, HelpLayout, HelpMeasure, HelpPlace, help_contains, help_layout, help_scrolled,
};
use reppuu_view::{Viewport, caret_rect_at};
use winit::event::MouseScrollDelta;
use winit::event_loop::EventLoopProxy;

use crate::app::{UserEvent, Win, WinKey};
use crate::complete_ui::config_relative_path;
use crate::edit::Notice;
use crate::keyhelp::{
    Dict, DictHit, LookupKind, MenuPlace, copy_text, decode_dict_bytes, description_of,
    dict_file_name, help_lines, lookup,
};
use crate::tabbar_ui::{measure_with, panel_measure};
use crate::tagjump_ui::open_request_for;

/// 選択・キャレットが止まってから引くまでの時間
pub(crate) const SETTLE: Duration = Duration::from_millis(300);
/// 辞書の更新日時を前回確認してからこの時間以上経過していれば、検索時にバックグラウンドで再確認する
const RECHECK: Duration = Duration::from_secs(3);
/// 説明枠上のホイール 1 目盛りでスクロールする行数
const WHEEL_STEP: i64 = 3;
/// 辞書の説明(1 行目)を読み取る際に、ページオープン時に読む最大バイト数
const DESCRIPTION_READ_BYTES: u64 = 64 * 1024;
/// 文字高さを測定できない描画層で使う、説明枠フォントの高さ推定値(DIP)
const ESTIMATE_HELP_HEIGHT_DIP: f32 = 15.0;

// ---- 辞書の共有 ----

/// 辞書 1 つの今の状態
#[derive(Clone)]
pub(crate) enum DictState {
    /// 裏で読んでいる
    Loading,
    /// 読めた
    Ready(Arc<Dict>),
    /// 読めない
    Unreadable,
}

/// パスごとの辞書
struct Slot {
    state: DictState,
    /// 読み込み時のファイル情報(更新日時・サイズ。読めなかった場合は確認時点の情報)
    stamp: Option<DiskStamp>,
    /// 更新日時を前回確認した時刻
    checked: Instant,
    /// 更新日時をバックグラウンドで確認し、再読み込み中か
    refreshing: bool,
    /// 「辞書を読めません」を通知済みか
    warned: bool,
    /// 読み込み完了時に通知するウィンドウ
    waiters: Vec<WinKey>,
}

/// 辞書の読み込みに使う依存オブジェクト(バックグラウンドスレッドへ渡す)
pub(crate) struct DictLoader {
    pub files: Arc<dyn FileStore>,
    pub proxy: EventLoopProxy<UserEvent>,
}

/// プロセスで共有する、パスごとの辞書
#[derive(Default)]
pub(crate) struct DictStore {
    slots: Mutex<HashMap<PathBuf, Slot>>,
}

/// 共有ストアのハンドル(ハブと各ウィンドウが保持する)
pub(crate) type SharedDictStore = Arc<DictStore>;

/// ファイル `path` を読み込んで辞書を作成する。読めなければ None。ファイル情報は読み込み前に取得する
fn load_dict(files: &dyn FileStore, path: &Path) -> (Option<Dict>, Option<DiskStamp>) {
    let stamp = files.disk_stamp(path).ok().flatten();
    let dict = std::fs::read(path)
        .ok()
        .map(|bytes| Dict::parse(&decode_dict_bytes(&bytes)));
    (dict, stamp)
}

impl DictStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 辞書 `path` の現在の状態。未読み込みならバックグラウンド読み込みを開始する(`Loading`)。
    /// 前回の更新日時確認から `RECHECK` 以上経過していれば、バックグラウンドで更新を確認して変更時のみ再読み込みする
    /// (再読み込み中は既存の辞書を返す)。完了時は `who` に `UserEvent::KeywordDicts` を送る
    pub(crate) fn query(
        self: &Arc<Self>,
        path: &Path,
        who: WinKey,
        now: Instant,
        loader: &DictLoader,
    ) -> DictState {
        let mut slots = self.lock();
        let Some(slot) = slots.get_mut(path) else {
            slots.insert(
                path.to_path_buf(),
                Slot {
                    state: DictState::Loading,
                    stamp: None,
                    checked: now,
                    refreshing: false,
                    warned: false,
                    waiters: vec![who],
                },
            );
            drop(slots);
            self.spawn(path, loader, false);
            return DictState::Loading;
        };
        if !slot.waiters.contains(&who) {
            slot.waiters.push(who);
        }
        let due = !matches!(slot.state, DictState::Loading)
            && !slot.refreshing
            && now.duration_since(slot.checked) >= RECHECK;
        if due {
            slot.checked = now;
            slot.refreshing = true;
        }
        let state = slot.state.clone();
        drop(slots);
        if due {
            self.spawn(path, loader, true);
        }
        state
    }

    /// バックグラウンドスレッドで読み込む(`refresh` が真なら更新日時の変化時のみ)
    fn spawn(self: &Arc<Self>, path: &Path, loader: &DictLoader, refresh: bool) {
        let (store, files, proxy) = (self.clone(), loader.files.clone(), loader.proxy.clone());
        let owned = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("keyword-dict".to_string())
            .spawn(move || store.run_load(&*files, &owned, refresh, &proxy));
        if spawned.is_err() {
            // スレッドを作れなかったときは、読めなかった扱いにする
            self.finish(path, None, None, &loader.proxy);
        }
    }

    /// 読み込み処理の本体(バックグラウンドスレッドで実行する)
    fn run_load(
        &self,
        files: &dyn FileStore,
        path: &Path,
        refresh: bool,
        proxy: &EventLoopProxy<UserEvent>,
    ) {
        if refresh {
            let now_stamp = files.disk_stamp(path).ok().flatten();
            let same = self.lock().get(path).is_some_and(|s| s.stamp == now_stamp);
            if same {
                if let Some(slot) = self.lock().get_mut(path) {
                    slot.refreshing = false;
                }
                return;
            }
        }
        let (dict, stamp) = load_dict(files, path);
        self.finish(path, dict, stamp, proxy);
    }

    /// 読み込み結果を格納し、待機中のウィンドウへ通知する
    fn finish(
        &self,
        path: &Path,
        dict: Option<Dict>,
        stamp: Option<DiskStamp>,
        proxy: &EventLoopProxy<UserEvent>,
    ) {
        let waiters = {
            let mut slots = self.lock();
            let Some(slot) = slots.get_mut(path) else {
                return;
            };
            let failed = dict.is_none();
            let was_failed = matches!(slot.state, DictState::Unreadable);
            slot.state = match dict {
                Some(d) => DictState::Ready(Arc::new(d)),
                None => DictState::Unreadable,
            };
            slot.stamp = stamp;
            slot.refreshing = false;
            // 新たに読み込み不能になった場合は再通知を許可する
            if failed && !was_failed {
                slot.warned = false;
            }
            std::mem::take(&mut slot.waiters)
        };
        for win in waiters {
            let _ = proxy.send_event(UserEvent::KeywordDicts(win));
        }
    }

    /// 「辞書を読めません」が未通知なら通知済みにマークして true を返す(同じ辞書で重複通知しない)
    pub(crate) fn take_warning(&self, path: &Path) -> bool {
        let mut slots = self.lock();
        match slots.get_mut(path) {
            Some(slot) if matches!(slot.state, DictState::Unreadable) && !slot.warned => {
                slot.warned = true;
                true
            }
            _ => false,
        }
    }
}

// ---- ウィンドウ側 ----

/// 引く問い
#[derive(Clone, Debug, PartialEq, Eq)]
struct Query {
    /// 引く文字
    text: String,
    kind: LookupKind,
    /// 検索語(選択範囲)の本文内バイト範囲。入力補完候補で検索するときは None
    span: Option<(usize, usize)>,
    /// 入力補完ポップアップの矩形(あればその脇に表示する)
    beside: Option<Rect>,
}

/// 「何かが動いた」を見分ける印
#[derive(Clone, Debug, PartialEq)]
struct Signature {
    /// 選択(起点・キャレット)
    selection: (usize, usize),
    /// 変化したら説明枠を消去する画面状態
    fixed: Fixed,
}

/// 動くと枠を消す、画面の状態
#[derive(Clone, Debug, PartialEq)]
struct Fixed {
    /// 本文の世代(書き換えると変わる)
    generation: u64,
    viewport: Viewport,
    /// 本文の領域
    area: Rect,
    /// 入力補完ポップアップ表示中なら、選択中候補の番号と候補数
    completion: Option<(usize, usize)>,
}

/// 何かが動いたあと、出している枠(その画面の状態 `fixed` と問い `query`)を残すか。
/// 引ける状態で、画面の状態(本文の世代・表示位置・本文の領域・入力補完ポップアップの選択状態)が同じで、検索クエリも同じときだけ残す。
/// キャレットが同じ語の中で動いただけなら残り、文字を打った・スクロールした・語が替わった・引けなくなったなら消す
fn keeps_shown(
    shown: Option<(&Fixed, &Query)>,
    sig: Option<&Signature>,
    query: Option<&Query>,
) -> bool {
    match (shown, sig, query) {
        (Some((fixed, shown_query)), Some(sig), Some(query)) => {
            *fixed == sig.fixed && shown_query == query
        }
        _ => false,
    }
}

/// 出している説明の枠
struct Shown {
    layout: HelpLayout,
    /// 先頭に出している行の番号(折り返したあと)
    top: usize,
    query: Query,
    fixed: Fixed,
    hits: Vec<DictHit>,
    /// 一致した辞書のパス(`hits` の `dict` インデックスと対応)
    paths: Vec<PathBuf>,
    menu: MenuPlace,
}

/// 右クリック時点で表示していた説明の内容(メニューを閉じて選択コマンドを実行するまで保持)
pub(crate) struct MenuSnapshot {
    place: MenuPlace,
    /// 「説明をコピー」でコピーする文字列
    copy: String,
    /// 先頭の一致結果が属する辞書パスと行番号(1 始まり)
    dict: Option<(PathBuf, usize)>,
}

impl MenuSnapshot {
    /// 説明を出している間に足す項目の位置
    pub(crate) fn place(&self) -> MenuPlace {
        self.place
    }
}

/// キーワードヘルプの、ウィンドウごとの状態
#[derive(Default)]
pub(crate) struct KeyHelp {
    /// 前回確認時のシグネチャ(利用不可のときは None)
    last: Option<Signature>,
    /// 検索実行待ちのリクエスト
    due: Option<(Instant, Query)>,
    /// 辞書の読み込み完了を待機中の問い合わせ
    waiting: Option<Query>,
    shown: Option<Shown>,
    menu: Option<MenuSnapshot>,
}

impl KeyHelp {
    /// 次に起こしてほしい時刻
    pub(crate) fn next_wakeup(&self) -> Option<Instant> {
        self.due.as_ref().map(|(due, _)| *due)
    }

    /// 出している枠の描画の材料(折り返したあとの配置と、先頭の行の番号)
    pub(crate) fn drawn(&self) -> Option<(&HelpLayout, usize)> {
        self.shown.as_ref().map(|s| (&s.layout, s.top))
    }

    /// アイドル状態か(無効なタイプへ切り替わった際に破棄が必要か判定する)
    fn is_idle(&self) -> bool {
        self.last.is_none() && self.due.is_none() && self.waiting.is_none() && self.shown.is_none()
    }

    /// 現在表示中の説明から、右クリックメニュー用のスナップショットを作る
    pub(crate) fn snapshot(&self) -> Option<MenuSnapshot> {
        self.shown.as_ref().map(|s| MenuSnapshot {
            place: s.menu,
            copy: copy_text(&s.hits),
            dict: s
                .hits
                .first()
                .and_then(|h| s.paths.get(h.dict).map(|p| (p.clone(), h.line))),
        })
    }

    /// 右クリック時の説明内容をメニュー終了まで保持する(非表示なら破棄する)
    pub(crate) fn hold_for_menu(&mut self) {
        self.menu = self.snapshot();
    }

    /// メニューに足す項目の位置(右クリックのとき出していた説明があるときだけ)
    pub(crate) fn menu_place(&self) -> Option<MenuPlace> {
        self.menu.as_ref().map(MenuSnapshot::place)
    }

    /// 保持していたメニュー用スナップショットを取り出す(メニュー終了時)
    pub(crate) fn take_menu(&mut self) -> Option<MenuSnapshot> {
        self.menu.take()
    }
}

impl Win {
    // ---- 時機の判断 ----

    /// 今のタイプでキーワードヘルプを使うか
    fn keyhelp_enabled(&self) -> bool {
        self.tview().keyword_help.enabled
    }

    /// 引ける状態か(表形式表示・読み込み中・変換中・矩形選択・フォーカスが無いときは引かない)
    fn keyhelp_usable(&self) -> bool {
        self.focused
            && !self.table_active()
            && !self.editor.doc.is_loading()
            && self.preedit.is_none()
            && self.editor.box_sel().is_none()
    }

    fn keyhelp_fixed(&self, area: Rect) -> Fixed {
        Fixed {
            generation: self.generation,
            viewport: self.viewport,
            area,
            completion: self
                .completion
                .as_ref()
                .map(|c| (c.selected, c.words.len())),
        }
    }

    /// 現在の状態から検索クエリを生成する。入力補完ポップアップ表示中なら選択中の候補(前方一致なし)。
    /// そうでなければ、自動表示が有効ならキャレット位置の単語、無効なら選択文字列(1 行内のみ。設定に応じて前方一致)。
    /// 検索対象の文字列がなければ None
    fn keyhelp_query(&self) -> Option<Query> {
        let buf = &self.editor.doc.buffer;
        if let Some(c) = &self.completion {
            let word = c.words.get(c.selected)?.clone();
            return Some(Query {
                text: word,
                kind: LookupKind::Exact,
                span: None,
                beside: Some(c.geom.rect),
            });
        }
        let sel = self.editor.selection();
        if self.prefs.keyword_help_auto {
            let (a, b) = word_range_at(buf, sel.caret);
            let text = buf.slice(a..b);
            return (!text.trim().is_empty()).then_some(Query {
                text,
                kind: LookupKind::Exact,
                span: Some((a, b)),
                beside: None,
            });
        }
        if sel.is_empty() {
            return None;
        }
        let text = buf.slice(sel.start()..sel.end());
        if text.trim().is_empty() || text.contains(['\n', '\r']) {
            return None;
        }
        let kind = if self.tview().keyword_help.prefix {
            LookupKind::Prefix
        } else {
            LookupKind::Exact
        };
        Some(Query {
            text,
            kind,
            span: Some((sel.start(), sel.end())),
            beside: None,
        })
    }

    /// 語の範囲 `a..b`(バイト)の画面上の矩形(同じ行の左端から右端まで)。画面の外なら None
    fn keyhelp_anchor(&self, a: usize, b: usize) -> Option<Rect> {
        self.with_params(|p| {
            let first = caret_rect_at(p, a)?;
            Some(match caret_rect_at(p, b) {
                Some(last) if last.y == first.y && last.x > first.x => {
                    Rect::new(first.x, first.y, last.x - first.x, first.h)
                }
                _ => first,
            })
        })
        .flatten()
    }

    /// 次に起こしてほしい時刻(引く順番を待っているとき)
    pub(crate) fn keyhelp_next_wakeup(&self) -> Option<Instant> {
        self.keyhelp.next_wakeup()
    }

    /// イベントを処理し終えるたびに呼ぶ。無効なタイプでは保持状態を破棄するだけ。
    /// 有効なタイプでは選択・キャレット・本文・表示位置・入力補完ポップアップの変化を調べ、検索語が変わっていなければ枠を維持し、
    /// 変化・スクロール・編集・フォーカス喪失があれば枠を消して `SETTLE` 後に検索を再予約する
    pub(crate) fn keyhelp_tick(&mut self, now: Instant) {
        if !self.keyhelp_enabled() {
            if !self.keyhelp.is_idle() {
                self.keyhelp_hide();
                self.keyhelp.last = None;
                self.keyhelp.due = None;
                self.keyhelp.waiting = None;
            }
            return;
        }
        let area = self.geometry().map(|g| g.text_area());
        let sig = match (self.keyhelp_usable(), area) {
            (true, Some(area)) => {
                let sel = self.editor.selection();
                Some(Signature {
                    selection: (sel.anchor, sel.caret),
                    fixed: self.keyhelp_fixed(area),
                })
            }
            _ => None,
        };
        if sig != self.keyhelp.last {
            let query = sig.as_ref().and_then(|_| self.keyhelp_query());
            let shown = self.keyhelp.shown.as_ref().map(|s| (&s.fixed, &s.query));
            let keep = keeps_shown(shown, sig.as_ref(), query.as_ref());
            if !keep {
                self.keyhelp_hide();
            }
            self.keyhelp.waiting = None;
            self.keyhelp.due = query.filter(|_| !keep).map(|q| (now + SETTLE, q));
            self.keyhelp.last = sig;
        }
        let due_now = matches!(&self.keyhelp.due, Some((due, _)) if now >= *due);
        if due_now && let Some((_, query)) = self.keyhelp.due.take() {
            self.keyhelp_lookup(query, now);
        }
    }

    // ---- 引く・出す ----

    /// 辞書の読み込みに必要な依存オブジェクト(バックグラウンドスレッド用)
    fn dict_loader(&self) -> DictLoader {
        DictLoader {
            files: self.file_store.clone(),
            proxy: self.proxy.clone(),
        }
    }

    /// 辞書の設定のパスをフルパスにする(相対パスは設定のフォルダーから)
    fn keyword_dict_path(&self, setting: &str) -> Option<PathBuf> {
        config_relative_path(
            self.config_loc.as_ref().map(reppuu_config::Location::dir),
            setting.trim(),
        )
    }

    /// `query` を辞書で引いて、当たれば枠を出す。辞書を読んでいる間は出さず、読み終えたときに引き直す
    fn keyhelp_lookup(&mut self, query: Query, now: Instant) {
        let view = self.tview().keyword_help.clone();
        let loader = self.dict_loader();
        let store = self.dict_store.clone();
        let mut loading = false;
        let mut ready: Vec<(PathBuf, Arc<Dict>)> = Vec::new();
        for setting in &view.dicts {
            let Some(path) = self.keyword_dict_path(setting) else {
                continue;
            };
            match store.query(&path, self.key, now, &loader) {
                DictState::Loading => loading = true,
                DictState::Ready(dict) => ready.push((path, dict)),
                DictState::Unreadable => {
                    if store.take_warning(&path) {
                        let name = dict_file_name(&path.to_string_lossy());
                        self.show_status_notice(trf(Id::KeywordDictUnreadable, &[&name]));
                    }
                }
            }
        }
        if loading {
            self.keyhelp.waiting = Some(query);
            return;
        }
        if ready.is_empty() {
            return;
        }
        let dicts: Vec<&Dict> = ready.iter().map(|(_, d)| d.as_ref()).collect();
        let hits = lookup(&dicts, &query.text, query.kind, view.all);
        if hits.is_empty() {
            return;
        }
        let names: Vec<String> = ready
            .iter()
            .map(|(p, _)| dict_file_name(&p.to_string_lossy()))
            .collect();
        let lines = help_lines(&hits, &names, view.show_word, view.all);
        let place = match (query.beside, query.span) {
            (Some(rect), _) => Some(HelpPlace::Beside(rect)),
            (None, Some((a, b))) => self.keyhelp_anchor(a, b).map(HelpPlace::Below),
            (None, None) => None,
        };
        let Some(place) = place else {
            return;
        };
        let Some(layout) = self.keyhelp_layout(&lines, place) else {
            return;
        };
        let Some(area) = self.geometry().map(|g| g.text_area()) else {
            return;
        };
        let rect = layout.geom.rect;
        self.keyhelp.shown = Some(Shown {
            layout,
            top: 0,
            query,
            fixed: self.keyhelp_fixed(area),
            hits,
            paths: ready.into_iter().map(|(p, _)| p).collect(),
            menu: view.menu,
        });
        self.paint(&[rect]);
    }

    /// 説明枠のレイアウト(キーワードヘルプ用フォントを使う。未指定ならパネルのフォント)
    fn keyhelp_layout(
        &self,
        lines: &[reppuu_ui::HelpLine],
        place: HelpPlace,
    ) -> Option<HelpLayout> {
        let gfx = self.gfx.as_ref()?;
        let bounds = self.geometry()?.text_area();
        let normal = measure_with(gfx, UiFont::Help);
        let bold = measure_with(gfx, UiFont::HelpBold);
        let width = move |text: &str, is_bold: bool| {
            if is_bold { bold(text) } else { normal(text) }
        };
        let height = gfx
            .renderer
            .ui_font_height(UiFont::Help)
            .unwrap_or_else(|| (ESTIMATE_HELP_HEIGHT_DIP * gfx.scale as f32).ceil() as i32);
        let panel = panel_measure(gfx);
        let env = Env {
            columns: gfx.columns.plain(),
            metrics: gfx.metrics,
            scale: gfx.scale,
            palette: &self.palette,
            ui: panel.ui(),
        };
        let measure = HelpMeasure {
            width: &width,
            height,
        };
        Some(help_layout(&env, &measure, lines, place, bounds))
    }

    /// 辞書の読み込み完了時(バックグラウンドスレッドから通知)。待機中の問い合わせが現在と同じなら再検索する。
    /// 読めなかった辞書はステータスバーに 1 回だけ通知する
    pub(crate) fn pump_keyword_dicts(&mut self) {
        let Some(query) = self.keyhelp.waiting.take() else {
            return;
        };
        if !self.keyhelp_enabled() || !self.keyhelp_usable() {
            return;
        }
        if self.keyhelp_query().as_ref() == Some(&query) {
            self.keyhelp_lookup(query, Instant::now());
        }
    }

    // ---- 消す・動かす ----

    /// 枠を消す(出していれば、本文を描き直す)。引く順番を待っているものも取りやめる
    pub(crate) fn keyhelp_hide(&mut self) {
        self.keyhelp.due = None;
        self.keyhelp.waiting = None;
        if let Some(shown) = self.keyhelp.shown.take() {
            self.paint(&[shown.layout.geom.rect]);
        }
    }

    /// 説明枠上でのホイール操作で枠内をスクロールする。枠外なら false
    pub(crate) fn keyhelp_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
        let Some(shown) = &mut self.keyhelp.shown else {
            return false;
        };
        if !help_contains(&shown.layout.geom, x, y) {
            return false;
        }
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, dy) => -(dy.signum() as i64),
            MouseScrollDelta::PixelDelta(p) => -(p.y.signum() as i64),
        };
        let total = shown.layout.rows.len();
        let top = help_scrolled(&shown.layout.geom, total, shown.top, notches * WHEEL_STEP);
        if top != shown.top {
            shown.top = top;
            let rect = shown.layout.geom.rect;
            self.paint(&[rect]);
        }
        true
    }

    // ---- 右クリックのメニューの項目 ----

    /// 「説明をコピー」: 右クリックのとき出していた訳語の文字を、クリップボードへ(今のコピーの道)
    pub(crate) fn copy_keyword_help(&mut self) {
        let Some(snapshot) = self.keyhelp.take_menu() else {
            return;
        };
        if snapshot.copy.is_empty() {
            return;
        }
        if let Err(e) = self.clipboard.set_text(self.owner(), &snapshot.copy) {
            self.notices
                .push(Notice::Error(reppuu_view::strings::copy_failed(
                    &e.to_string(),
                )));
        }
    }

    /// 「辞書を開く」: 最初に出していた当たりの辞書を、その語の行へ移って開く(「開く(O)」と同じ道)
    pub(crate) fn open_keyword_dict(&mut self) {
        let Some(snapshot) = self.keyhelp.take_menu() else {
            return;
        };
        let Some((path, line)) = snapshot.dict else {
            return;
        };
        let target = reppuu_search::grep::TagTarget {
            path,
            line: Some(line),
            col: None,
            charset: None,
        };
        let (request, _) = open_request_for(&target);
        self.request_open(vec![request], true);
    }

    // ---- 自動で表示 ----

    /// 表示(V) の「キーワードヘルプを自動で表示」の切り替え。設定ファイルのその行だけを書き換え、ほかのウィンドウにも当てる
    pub(crate) fn toggle_keyword_help_auto(&mut self) {
        let on = !self.prefs.keyword_help_auto;
        self.prefs.keyword_help_auto = on;
        self.settings_values
            .set(Key::AssistKeywordHelpAuto, &Value::Bool(on));
        self.settings_changed();
        self.save_view_flag(Key::AssistKeywordHelpAuto, on);
        // 引く語の決め方が替わるので、出している枠は消し、今の状態で引き直す
        self.keyhelp_hide();
        self.keyhelp.last = None;
    }

    // ---- キーワードヘルプのフォント ----

    /// 説明枠のフォント設定(名前・サイズ)を描画層に渡す(ウィンドウ作成直後と設定変更時)
    pub(crate) fn send_keyword_help_font(&mut self) {
        let (face, size) = (
            self.prefs.keyword_help_font_face.clone(),
            self.prefs.keyword_help_font_size_pt,
        );
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer.set_help_font(&face, size);
        }
    }

    // ---- タイプ別設定のページ ----

    /// 辞書の設定のパス `setting` の 1 行目の説明(ページを開いたときに入れる)。読めなければ「(開けません)」
    pub(crate) fn keyword_dict_description(&self, setting: &str) -> String {
        self.keyword_dict_path(setting)
            .and_then(|path| read_description(&path))
            .unwrap_or_else(|| tr(Id::KeywordDictCannotOpen).to_string())
    }
}

/// 辞書のファイルの先頭から 1 行目の説明を読む(読めなければ None)
fn read_description(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(DESCRIPTION_READ_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(description_of(&decode_dict_bytes(&bytes)))
}

#[cfg(test)]
#[path = "../../../test/app/unit/keyhelp_ui/tests.rs"]
mod tests;
