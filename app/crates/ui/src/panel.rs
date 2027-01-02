//! パネル(コントロールのコンテナ): 配置順、フォーカス、Tab 移動、アクセスキー、入力の振り分け。
//!
//! 使い方: コントロールを `add_*` で見た目の順(= Tab 順)に追加し、`set_layout` で行構成を渡す。
//! パネルの位置と幅が変わるたびに `layout` を呼ぶ(高さが返る)。
//! 入力は `handle` に渡し、返った `Response` に従う。描画は `draw`(draw.rs)。

use std::ops::Range;

use reppuu_core::{EolMode, Outcome};
use reppuu_platform::Rect;

use crate::field::TextField;
use crate::grid::{PanelLayout, Slot};
use crate::input::{
    ControlId, Env, FieldHistory, Input, Key, Mods, NamedKey, PanelEvent, Response,
};
use crate::theme::Dims;

pub(crate) enum Kind {
    Field(Box<TextField>),
    Check(bool),
    /// 選んでいる番号
    Radio(usize),
    Button {
        default: bool,
    },
    /// テキストのみのコントロール(ラベル)。フォーカスも操作も受けない
    Label,
}

pub(crate) struct Control {
    pub id: ControlId,
    /// ラベル。ラジオは選択肢ごと、ほかは1つ
    pub labels: Vec<String>,
    /// アクセスキー(ラベルの終わりの「(N)」の文字)。ラベルと同じ並び
    pub access: Vec<Option<char>>,
    pub enabled: bool,
    pub kind: Kind,
    pub slots: Vec<Slot>,
}

impl Control {
    fn is_stop(&self) -> bool {
        self.enabled && !matches!(self.kind, Kind::Label)
    }
}

/// ラベルの終わりの「(N)」から、アクセスキーの文字を取り出す。
/// 終わりに無ければ、途中の最後の「(N)」(1 文字を括弧で囲んだもの)から取る
/// (「文字コードセット(A): 自動選択」のように、アクセスキーの後ろに文字が続くラベル)
fn access_of(label: &str) -> Option<char> {
    let chars: Vec<char> = label.chars().collect();
    (2..chars.len()).rev().find_map(|i| {
        (chars[i] == ')' && chars[i - 2] == '(' && chars[i - 1] != '(' && chars[i - 1] != ')')
            .then_some(chars[i - 1])
    })
}

pub(crate) fn norm(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// 履歴付き入力欄で履歴操作となるキー: ↑(修飾キーなし)、↓(修飾キーなし)、Alt+↓
pub fn history_key(key: Key, mods: Mods) -> Option<FieldHistory> {
    match key {
        Key::Named(NamedKey::ArrowUp) if !mods.ctrl && !mods.alt && !mods.shift => {
            Some(FieldHistory::Up)
        }
        Key::Named(NamedKey::ArrowDown) if !mods.ctrl && !mods.shift => Some(if mods.alt {
            FieldHistory::List
        } else {
            FieldHistory::Down
        }),
        _ => None,
    }
}

/// 入力欄の枠の内側の、文字を置く範囲(縦は枠の真ん中)
pub(crate) fn field_inner(boxr: Rect, d: &Dims) -> Rect {
    Rect::new(
        boxr.x + d.line + d.pad_x,
        boxr.y + (boxr.h - d.lh) / 2,
        (boxr.w - 2 * (d.line + d.pad_x)).max(1),
        d.lh,
    )
}

pub struct Panel {
    pub(crate) controls: Vec<Control>,
    /// フォーカスのあるコントロールのインデックス(`controls` 内)
    pub(crate) focus: Option<usize>,
    /// パネル領域の矩形(`layout` で決定)
    pub(crate) band: Rect,
    /// ドラッグで選択している入力欄
    drag: Option<usize>,
    /// マウスで押下中のコントロールと、その内部スロット番号(同じ位置で離したときに実行する)
    pressed: Option<(usize, usize)>,
    /// レイアウト指定(`set_layout`)
    pub(crate) layout: PanelLayout,
    /// 再レイアウト結果の区切り線矩形
    pub(crate) rules: Vec<Rect>,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    pub fn new() -> Self {
        Self {
            controls: Vec::new(),
            focus: None,
            band: Rect::new(0, 0, 0, 0),
            drag: None,
            pressed: None,
            layout: PanelLayout::default(),
            rules: Vec::new(),
        }
    }

    // ---- コントロールの追加 ----

    fn push(&mut self, id: ControlId, labels: Vec<String>, kind: Kind) -> &mut Self {
        let access = labels.iter().map(|l| access_of(l)).collect();
        self.controls.push(Control {
            id,
            labels,
            access,
            enabled: true,
            kind,
            slots: Vec::new(),
        });
        self
    }

    /// 入力欄。`label` は「条件(N)」のように (文字) を付けた形。`cols` は欄の幅(半角の桁数)
    pub fn add_field(
        &mut self,
        id: ControlId,
        label: &str,
        cols: u32,
        ime: bool,
        digits_only: bool,
    ) -> &mut Self {
        self.push(
            id,
            vec![label.to_string()],
            Kind::Field(Box::new(TextField::new(cols, ime, digits_only))),
        )
    }

    pub fn add_check(&mut self, id: ControlId, label: &str, checked: bool) -> &mut Self {
        self.push(id, vec![label.to_string()], Kind::Check(checked))
    }

    /// ラジオの組。`labels` は選択肢のラベル。Tab の止まり場所は組で1つ
    pub fn add_radio(&mut self, id: ControlId, labels: &[&str], selected: usize) -> &mut Self {
        let labels: Vec<String> = labels.iter().map(ToString::to_string).collect();
        let sel = selected.min(labels.len().saturating_sub(1));
        self.push(id, labels, Kind::Radio(sel))
    }

    /// ボタン。`is_default` は Enter で押される既定のボタン(1つだけにする)
    pub fn add_button(&mut self, id: ControlId, label: &str, is_default: bool) -> &mut Self {
        self.push(
            id,
            vec![label.to_string()],
            Kind::Button {
                default: is_default,
            },
        )
    }

    /// テキストのみのコントロール(ラベル)。フォーカスも操作も受けない。`label` に「(N)」形式のアクセスキーは付けない
    pub fn add_label(&mut self, id: ControlId, label: &str) -> &mut Self {
        self.push(id, vec![label.to_string()], Kind::Label)
    }

    /// コントロールのレイアウトを設定する。各コントロールは `add_*` で見た目順(= Tab 順)に追加し、ここで行構成を渡す。
    /// 構成に含まれないコントロールは配置されない(当たり判定も描画も無し)。再レイアウト(`layout`)は呼び出し側が行う
    pub fn set_layout(&mut self, layout: PanelLayout) {
        self.layout = layout;
    }

    /// チェックボックス格子の列数上限(各グループの最大要素数)の解除/復元。解除時は幅に収まるだけ並べる。
    /// 再レイアウト(`layout`)は呼び出し側が行う
    pub fn set_check_columns_unlimited(&mut self, unlimited: bool) {
        self.layout.check_columns_unlimited = unlimited;
    }

    /// ボタン・チェック・ラベルの表示文字列を書き換える(アクセスキーも再設定する)。幅が変わるため再レイアウト(`layout`)が必要。
    /// ラジオグループ・入力欄には使えない
    pub fn set_label(&mut self, id: ControlId, label: &str) {
        let Some(i) = self.index(id) else { return };
        let c = &mut self.controls[i];
        if matches!(c.kind, Kind::Button { .. } | Kind::Check(_) | Kind::Label) {
            c.labels = vec![label.to_string()];
            c.access = vec![access_of(label)];
        }
    }

    // ---- 値の読み書き ----

    fn index(&self, id: ControlId) -> Option<usize> {
        self.controls.iter().position(|c| c.id == id)
    }

    fn field(&self, id: ControlId) -> Option<&TextField> {
        match &self.controls[self.index(id)?].kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    fn field_mut(&mut self, id: ControlId) -> Option<&mut TextField> {
        let i = self.index(id)?;
        match &mut self.controls[i].kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    /// すべての入力欄に、改行として見る範囲(今の文書の指定)を伝える
    pub fn set_eol_mode(&mut self, mode: EolMode) {
        for c in &mut self.controls {
            if let Kind::Field(f) = &mut c.kind {
                f.set_eol_mode(mode);
            }
        }
    }

    /// 入力欄の文字列
    pub fn text(&self, id: ControlId) -> Option<String> {
        self.field(id).map(TextField::text)
    }

    /// 入力欄の文字列を置き換える(`select_all` なら全体を選ぶ)
    pub fn set_text(&mut self, id: ControlId, text: &str, select_all: bool) {
        if let Some(f) = self.field_mut(id) {
            f.set_text(text, select_all);
        }
    }

    /// 入力欄の選択(バイト範囲。`start` が起点、`end` がキャレット)
    pub fn selection(&self, id: ControlId) -> Option<Range<usize>> {
        self.field(id).map(TextField::selection)
    }

    pub fn set_selection(&mut self, id: ControlId, range: Range<usize>) {
        if let Some(f) = self.field_mut(id) {
            f.set_selection(range);
        }
    }

    /// 入力欄を履歴付きに設定する(↑ ↓ と Alt+↓ を `PanelEvent::History` で通知する)
    pub fn enable_history(&mut self, id: ControlId) {
        if let Some(f) = self.field_mut(id) {
            f.set_history(true);
        }
    }

    pub fn checked(&self, id: ControlId) -> Option<bool> {
        match self.controls[self.index(id)?].kind {
            Kind::Check(v) => Some(v),
            _ => None,
        }
    }

    pub fn set_checked(&mut self, id: ControlId, value: bool) {
        if let Some(i) = self.index(id)
            && let Kind::Check(v) = &mut self.controls[i].kind
        {
            *v = value;
        }
    }

    /// ラジオの組で選んでいる番号
    pub fn selected(&self, id: ControlId) -> Option<usize> {
        match self.controls[self.index(id)?].kind {
            Kind::Radio(v) => Some(v),
            _ => None,
        }
    }

    pub fn set_selected(&mut self, id: ControlId, value: usize) {
        if let Some(i) = self.index(id) {
            let n = self.controls[i].labels.len();
            if let Kind::Radio(v) = &mut self.controls[i].kind
                && value < n
            {
                *v = value;
            }
        }
    }

    pub fn enabled(&self, id: ControlId) -> bool {
        self.index(id).is_some_and(|i| self.controls[i].enabled)
    }

    /// 有効/無効(グレーアウト)を切り替える。無効化されたコントロールがフォーカスを持っていたら次へ移す
    pub fn set_enabled(&mut self, id: ControlId, enabled: bool) {
        let Some(i) = self.index(id) else { return };
        self.controls[i].enabled = enabled;
        if !enabled && self.focus == Some(i) {
            if let Kind::Field(f) = &mut self.controls[i].kind {
                f.clear_preedit();
            }
            self.focus = None;
            self.move_focus(false, i);
        }
    }

    /// フォーカスのあるコントロール
    pub fn focused(&self) -> Option<ControlId> {
        self.focus.map(|i| self.controls[i].id)
    }

    /// 指定コントロールへフォーカスを移す(入力欄で `select_all` なら全選択)。無効なコントロール・ラベルへは移せない
    pub fn focus_control(&mut self, id: ControlId, select_all: bool) -> bool {
        match self.index(id) {
            Some(i) if self.controls[i].is_stop() => {
                self.set_focus_index(i, select_all);
                true
            }
            _ => false,
        }
    }

    /// フォーカスのある部品が、IME を使う入力欄か
    pub fn focus_uses_ime(&self) -> bool {
        self.focus_field().is_some_and(TextField::uses_ime)
    }

    fn focus_field(&self) -> Option<&TextField> {
        let c = &self.controls[self.focus?];
        match &c.kind {
            Kind::Field(f) if c.enabled => Some(f),
            _ => None,
        }
    }

    // ---- フォーカス ----

    fn set_focus_index(&mut self, i: usize, select_all: bool) {
        if self.focus != Some(i)
            && let Some(old) = self.focus
            && let Kind::Field(f) = &mut self.controls[old].kind
        {
            f.clear_preedit();
        }
        self.focus = Some(i);
        if select_all && let Kind::Field(f) = &mut self.controls[i].kind {
            f.select_all();
        }
    }

    /// `from` の次(`back` なら前)の止まれる部品へ。端で反対の端へ回る。移せたら true
    fn move_focus(&mut self, back: bool, from: usize) -> bool {
        let stops: Vec<usize> = (0..self.controls.len())
            .filter(|&i| self.controls[i].is_stop())
            .collect();
        if stops.is_empty() {
            return false;
        }
        let next = if back {
            stops
                .iter()
                .rev()
                .find(|&&i| i < from)
                .or(stops.last())
                .copied()
        } else {
            stops.iter().find(|&&i| i > from).or(stops.first()).copied()
        };
        let Some(next) = next else { return false };
        self.set_focus_index(next, true);
        true
    }

    // ---- 入力 ----

    /// 入力を振り分ける。`env` は `layout` に渡したものと同じ設定
    pub fn handle(&mut self, input: Input, env: &Env) -> Response {
        let r = match input {
            Input::Key { key, mods } => self.on_key(key, mods, env),
            Input::Text(s) => self.on_text(&s),
            Input::Preedit(p) => match self.focus_field_mut() {
                Some(f) => {
                    f.set_preedit(p);
                    Response::redraw()
                }
                None => Response::default(),
            },
            Input::Commit(s) => match self.focus_field_mut() {
                Some(f) => {
                    let out = f.commit_text(&s);
                    self.edit_response(&out)
                }
                None => Response::default(),
            },
            Input::Paste(s) => match self.focus_field_mut() {
                Some(f) => {
                    let out = f.paste(&s);
                    self.edit_response(&out)
                }
                None => Response::default(),
            },
            Input::DeleteSelection => match self.focus_field_mut() {
                Some(f) => {
                    let out = f.delete_selection();
                    self.edit_response(&out)
                }
                None => Response::default(),
            },
            Input::MouseDown { x, y, shift } => self.on_mouse_down(x, y, shift, env),
            Input::MouseMove { x, y } => self.on_mouse_move(x, y, env),
            Input::MouseUp { x, y } => self.on_mouse_up(x, y),
        };
        // キャレットが見えるように、欄の中でずらす
        if let Some(i) = self.focus {
            let d = Dims::new(env);
            let inner_w = self.controls[i]
                .slots
                .first()
                .map(|s| field_inner(s.boxr, &d).w);
            if let (Kind::Field(f), Some(w)) = (&mut self.controls[i].kind, inner_w) {
                f.sync_scroll(env, w);
            }
        }
        r
    }

    fn focus_field_mut(&mut self) -> Option<&mut TextField> {
        let i = self.focus?;
        let c = &mut self.controls[i];
        if !c.enabled {
            return None;
        }
        match &mut c.kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    /// フォーカスのある入力欄の編集結果を `Response` にする
    fn edit_response(&self, out: &Outcome) -> Response {
        let mut r = Response::handled();
        r.redraw = out.moved || out.edited;
        if out.edited
            && let Some(i) = self.focus
        {
            r.events.push(PanelEvent::Text(self.controls[i].id));
        }
        r
    }

    fn on_text(&mut self, s: &str) -> Response {
        match self.focus_field_mut() {
            Some(f) => {
                let out = f.type_text(s);
                self.edit_response(&out)
            }
            None => Response::default(),
        }
    }

    fn on_key(&mut self, key: Key, mods: Mods, env: &Env) -> Response {
        let in_field = self.focus_field().is_some();
        match key {
            Key::Named(NamedKey::Escape) => Response::default(),
            Key::Named(NamedKey::Tab) => {
                if mods.ctrl || mods.alt {
                    return Response::default();
                }
                // フォーカスが無いときは、先頭(逆向きなら末尾)の部品へ
                let from = self.focus.unwrap_or(if mods.shift {
                    self.controls.len()
                } else {
                    usize::MAX
                });
                if self.move_focus(mods.shift, from) {
                    Response::redraw()
                } else {
                    Response::default()
                }
            }
            Key::Named(NamedKey::Enter) => self.on_enter(),
            Key::Char(c) => {
                if (mods.alt || (!in_field && !mods.ctrl))
                    && let Some(r) = self.access(c)
                {
                    return r;
                }
                if in_field {
                    return self.field_key(key, mods, env);
                }
                if c == ' ' && !mods.alt && !mods.ctrl {
                    return self.on_space();
                }
                Response::default()
            }
            Key::Named(_) => {
                if in_field {
                    self.field_key(key, mods, env)
                } else {
                    self.nav_key(key)
                }
            }
        }
    }

    /// 入力欄にフォーカスがあるときのキー
    fn field_key(&mut self, key: Key, mods: Mods, env: &Env) -> Response {
        // 履歴付き入力欄の ↑ ↓ Alt+↓ は履歴操作として通知する(欄のテキストは app が差し替える)
        if let Some(h) = history_key(key, mods)
            && let Some(i) = self.focus
            && let Kind::Field(f) = &self.controls[i].kind
            && f.has_history()
        {
            let mut r = Response::handled();
            r.events.push(PanelEvent::History(self.controls[i].id, h));
            return r;
        }
        let Some(f) = self.focus_field_mut() else {
            return Response::default();
        };
        let k = f.key(key, mods, env);
        if !k.handled {
            return Response::default();
        }
        let mut r = self.edit_response(&k.outcome);
        r.copy = k.copy;
        r.cut = k.cut;
        r.paste = k.paste;
        r
    }

    /// 入力欄以外にフォーカスがあるときの矢印キー(ラジオの組の中で選ぶ)
    fn nav_key(&mut self, key: Key) -> Response {
        let Some(i) = self.focus else {
            return Response::default();
        };
        let n = self.controls[i].labels.len();
        let id = self.controls[i].id;
        let Kind::Radio(cur) = &mut self.controls[i].kind else {
            return Response::default();
        };
        let next = match key {
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => (*cur + n - 1) % n,
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => (*cur + 1) % n,
            _ => return Response::default(),
        };
        let mut r = Response::handled();
        if next != *cur {
            *cur = next;
            r.redraw = true;
            r.events.push(PanelEvent::Radio(id, next));
        }
        r
    }

    /// Space(フォーカスがチェックなら切り替え、ボタンなら押す)
    fn on_space(&mut self) -> Response {
        match self.focus {
            Some(i) if self.controls[i].enabled => match self.controls[i].kind {
                Kind::Check(_) | Kind::Button { .. } => self.activate(i, 0, true),
                _ => Response::default(),
            },
            _ => Response::default(),
        }
    }

    /// Enter: フォーカスがボタンならそのボタン、それ以外なら既定のボタン
    fn on_enter(&mut self) -> Response {
        if let Some(i) = self.focus
            && self.controls[i].enabled
            && matches!(self.controls[i].kind, Kind::Button { .. })
        {
            return self.activate(i, 0, true);
        }
        let default = (0..self.controls.len()).find(|&i| {
            self.controls[i].enabled
                && matches!(self.controls[i].kind, Kind::Button { default: true })
        });
        match default {
            Some(i) => self.activate(i, 0, false),
            None => Response::default(),
        }
    }

    /// 部品 `i` の `slot` 番目を操作する(クリック・Space・アクセスキー・Enter)。
    /// `move_focus` ならフォーカスも移す。Enter で既定のボタンを押すときと、ボタンのアクセスキーでは
    /// 移さない(Windows のダイアログと同じ。入力欄にフォーカスが残る)
    fn activate(&mut self, i: usize, slot: usize, move_focus: bool) -> Response {
        if !self.controls[i].enabled {
            return Response::default();
        }
        if move_focus {
            self.set_focus_index(i, true);
        }
        let id = self.controls[i].id;
        let mut r = Response::redraw();
        match &mut self.controls[i].kind {
            Kind::Field(_) | Kind::Label => {}
            Kind::Check(v) => {
                *v = !*v;
                r.events.push(PanelEvent::Check(id, *v));
            }
            Kind::Radio(v) => {
                if *v != slot {
                    *v = slot;
                    r.events.push(PanelEvent::Radio(id, slot));
                }
            }
            Kind::Button { .. } => r.events.push(PanelEvent::Button(id)),
        }
        r
    }

    /// アクセスキー `c` を持つ部品を操作する
    fn access(&mut self, c: char) -> Option<Response> {
        let c = norm(c);
        for i in 0..self.controls.len() {
            if !self.controls[i].is_stop() {
                continue;
            }
            if let Some(slot) = self.controls[i]
                .access
                .iter()
                .position(|a| a.map(norm) == Some(c))
            {
                let is_button = matches!(self.controls[i].kind, Kind::Button { .. });
                return Some(self.activate(i, slot, !is_button));
            }
        }
        None
    }

    // ---- マウス ----

    fn hit(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        for (i, c) in self.controls.iter().enumerate() {
            if matches!(c.kind, Kind::Label) {
                continue;
            }
            for (s, slot) in c.slots.iter().enumerate() {
                if slot.hit.contains_point(x, y) {
                    return Some((i, s));
                }
            }
        }
        None
    }

    /// 入力欄 `i` の、画面の x に近い文字の境目
    fn field_pos(&self, i: usize, x: i32, env: &Env) -> Option<usize> {
        let d = Dims::new(env);
        let Kind::Field(f) = &self.controls[i].kind else {
            return None;
        };
        let inner = field_inner(self.controls[i].slots.first()?.boxr, &d);
        let scroll = f.scroll_for(env, inner.w);
        Some(f.pos_at_x(env, x - inner.x + scroll))
    }

    /// パネル領域内か(外側のマウス操作はパネルで扱わない)
    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        self.band.contains_point(x, y)
    }

    fn on_mouse_down(&mut self, x: i32, y: i32, shift: bool, env: &Env) -> Response {
        if !self.contains_point(x, y) {
            return Response::default();
        }
        let Some((i, s)) = self.hit(x, y) else {
            return Response::handled();
        };
        if !self.controls[i].enabled {
            return Response::handled();
        }
        self.set_focus_index(i, false);
        if matches!(self.controls[i].kind, Kind::Field(_)) {
            if let Some(pos) = self.field_pos(i, x, env)
                && let Kind::Field(f) = &mut self.controls[i].kind
            {
                f.set_caret(pos, shift);
            }
            self.drag = Some(i);
        } else {
            self.pressed = Some((i, s));
        }
        Response::redraw()
    }

    fn on_mouse_move(&mut self, x: i32, _y: i32, env: &Env) -> Response {
        let Some(i) = self.drag else {
            return Response::default();
        };
        if let Some(pos) = self.field_pos(i, x, env)
            && let Kind::Field(f) = &mut self.controls[i].kind
        {
            f.set_caret(pos, true);
        }
        Response::redraw()
    }

    fn on_mouse_up(&mut self, x: i32, y: i32) -> Response {
        let was_drag = self.drag.take().is_some();
        let Some(p) = self.pressed.take() else {
            return if was_drag {
                Response::handled()
            } else {
                Response::default()
            };
        };
        if self.hit(x, y) == Some(p) {
            self.activate(p.0, p.1, true)
        } else {
            Response::handled()
        }
    }

    /// フォーカスのある入力欄のキャレット矩形(物理ピクセル)。IME 候補ウィンドウの位置決めに使う。
    /// 入力欄にフォーカスが無ければ None
    pub fn caret_rect(&self, env: &Env) -> Option<Rect> {
        let c = &self.controls[self.focus?];
        let Kind::Field(f) = &c.kind else { return None };
        let d = Dims::new(env);
        let inner = field_inner(c.slots.first()?.boxr, &d);
        let scroll = f.scroll_for(env, inner.w);
        let v = f.view();
        let caret_col =
            i32::try_from(env.columns.col_at_byte(&v.display, v.caret)).unwrap_or(i32::MAX);
        let cx = caret_col * d.cw;
        Some(Rect::new(inner.x + cx - scroll, inner.y, d.caret_w, d.lh))
    }
}
