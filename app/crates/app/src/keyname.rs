//! キー定義: 修飾キー(Shift・Ctrl・Alt)とキーの組み合わせ(`KeyStroke`)。
//! キー押下イベントから `KeyStroke` を一意に決める規則と、文字列表記(画面表示用・設定ファイル用の 2 種類)。
//! 修飾キーは Shift・Ctrl・Alt の順で表記する(`Shift+Ctrl+Alt+F5`)。

use reppuu_config::{Id, tr};
use reppuu_platform::{OsKey, OsKeyBase};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

/// ファンクションキーの数(F1〜F12)
pub(crate) const FUNCTION_KEY_COUNT: u8 = 12;

/// 名前に使う記号のキー(修飾を外して届く文字)
const SYMBOL_KEYS: [char; 14] = [
    '-', '^', '\\', '@', '[', ']', ';', ':', ',', '.', '/', '\'', '=', '`',
];
/// 日本語の配列の ¥ のキーは、`\` と同じキーにする
const YEN_SIGN: char = '¥';

const SHIFT_NAME: &str = "Shift";
const CTRL_NAME: &str = "Ctrl";
const ALT_NAME: &str = "Alt";
/// 名前の中の、修飾とキーの区切り
const MODIFIER_SEPARATOR: char = '+';

/// キー(修飾を除く)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum KeyBase {
    DoubleClick,
    RightClick,
    MiddleClick,
    Side1Click,
    Side2Click,
    TripleClick,
    QuadClick,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    /// F1〜F12(1〜12)
    F(u8),
    Tab,
    Esc,
    Backspace,
    Insert,
    Delete,
    Home,
    End,
    Left,
    Up,
    Right,
    Down,
    PageUp,
    PageDown,
    Space,
    Enter,
    Apps,
    /// 数字(0〜9)
    Digit(u8),
    /// 英字(大文字)
    Letter(char),
    /// 記号(`SYMBOL_KEYS` のどれか)
    Symbol(char),
    /// テンキーの +
    NumPlus,
    /// テンキーの -
    NumMinus,
}

/// キーの数
pub(crate) const BASE_COUNT: usize = 91;

const MOUSE_BASES: [KeyBase; 11] = [
    KeyBase::DoubleClick,
    KeyBase::RightClick,
    KeyBase::MiddleClick,
    KeyBase::Side1Click,
    KeyBase::Side2Click,
    KeyBase::TripleClick,
    KeyBase::QuadClick,
    KeyBase::WheelUp,
    KeyBase::WheelDown,
    KeyBase::WheelLeft,
    KeyBase::WheelRight,
];

const NAMED_BASES: [KeyBase; 16] = [
    KeyBase::Tab,
    KeyBase::Esc,
    KeyBase::Backspace,
    KeyBase::Insert,
    KeyBase::Delete,
    KeyBase::Home,
    KeyBase::End,
    KeyBase::Left,
    KeyBase::Up,
    KeyBase::Right,
    KeyBase::Down,
    KeyBase::PageUp,
    KeyBase::PageDown,
    KeyBase::Space,
    KeyBase::Enter,
    KeyBase::Apps,
];

/// 英字の数
const LETTER_COUNT: u8 = 26;
/// 数字の数
const DIGIT_COUNT: u8 = 10;

/// すべてのキー(マウス・F キー・名前のあるキー・数字・英字・記号・テンキーの順)
pub(crate) const ALL_BASES: [KeyBase; BASE_COUNT] = all_bases();

const fn all_bases() -> [KeyBase; BASE_COUNT] {
    let mut out = [KeyBase::Tab; BASE_COUNT];
    let mut n = 0;
    let mut i = 0;
    while i < MOUSE_BASES.len() {
        out[n] = MOUSE_BASES[i];
        n += 1;
        i += 1;
    }
    let mut f = 1;
    while f <= FUNCTION_KEY_COUNT {
        out[n] = KeyBase::F(f);
        n += 1;
        f += 1;
    }
    i = 0;
    while i < NAMED_BASES.len() {
        out[n] = NAMED_BASES[i];
        n += 1;
        i += 1;
    }
    let mut d = 0;
    while d < DIGIT_COUNT {
        out[n] = KeyBase::Digit(d);
        n += 1;
        d += 1;
    }
    let mut l = 0;
    while l < LETTER_COUNT {
        out[n] = KeyBase::Letter((b'A' + l) as char);
        n += 1;
        l += 1;
    }
    i = 0;
    while i < SYMBOL_KEYS.len() {
        out[n] = KeyBase::Symbol(SYMBOL_KEYS[i]);
        n += 1;
        i += 1;
    }
    out[n] = KeyBase::NumPlus;
    n += 1;
    out[n] = KeyBase::NumMinus;
    n += 1;
    assert!(n == BASE_COUNT);
    out
}

/// 修飾の組み合わせの数(Shift・Ctrl・Alt のそれぞれの有無)
const MODIFIER_COMBOS: usize = 8;

impl KeyBase {
    /// マウスのキー(クリック・ホイール)か
    pub(crate) fn is_mouse(self) -> bool {
        MOUSE_BASES.contains(&self)
    }

    /// キーの名前。`config` が偽なら画面の表示、真なら設定ファイルの名前(違うのは矢印だけ)
    pub(crate) fn name(self, config: bool) -> String {
        let fixed = match self {
            KeyBase::DoubleClick => "DoubleClick",
            KeyBase::RightClick => "RightClick",
            KeyBase::MiddleClick => "MiddleClick",
            KeyBase::Side1Click => "Side1Click",
            KeyBase::Side2Click => "Side2Click",
            KeyBase::TripleClick => "TripleClick",
            KeyBase::QuadClick => "QuadClick",
            KeyBase::WheelUp => "WheelUp",
            KeyBase::WheelDown => "WheelDown",
            KeyBase::WheelLeft => "WheelLeft",
            KeyBase::WheelRight => "WheelRight",
            KeyBase::Tab => "Tab",
            KeyBase::Esc => "Esc",
            KeyBase::Backspace => "Backspace",
            KeyBase::Insert => "Insert",
            KeyBase::Delete => "Delete",
            KeyBase::Home => "Home",
            KeyBase::End => "End",
            KeyBase::Left if config => "Left",
            KeyBase::Left => "←",
            KeyBase::Up if config => "Up",
            KeyBase::Up => "↑",
            KeyBase::Right if config => "Right",
            KeyBase::Right => "→",
            KeyBase::Down if config => "Down",
            KeyBase::Down => "↓",
            KeyBase::PageUp => "PageUp",
            KeyBase::PageDown => "PageDown",
            KeyBase::Space => "Space",
            KeyBase::Enter => "Enter",
            KeyBase::Apps => "Apps",
            KeyBase::NumPlus => "Num +",
            KeyBase::NumMinus => "Num -",
            KeyBase::F(n) => return format!("F{n}"),
            KeyBase::Digit(d) => return d.to_string(),
            KeyBase::Letter(c) | KeyBase::Symbol(c) => return c.to_string(),
        };
        fixed.to_string()
    }
}

/// 1 つのキー(修飾 + キー)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct KeyStroke {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub base: KeyBase,
}

/// キーが割り当てられない理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyBlock {
    /// 文字の入力になる(修飾なし・Shift だけの数字・英字・記号)
    TypesCharacter,
    /// Alt+F4(OS がウィンドウを閉じる)
    AltF4,
    /// Alt+Space(OS がウィンドウメニューを開く)
    AltSpace,
    /// Alt の付いたダブル・トリプル・クアドラプルクリック(矩形選択に使う)
    AltMultiClick,
    /// 表形式表示の表のマウスのキー
    TableMouse,
}

/// 修飾ごとの作り方(名前は付いている修飾の頭文字: s=Shift、c=Ctrl、a=Alt。表を短く書くため)
impl KeyStroke {
    pub(crate) const fn new(shift: bool, ctrl: bool, alt: bool, base: KeyBase) -> Self {
        KeyStroke {
            shift,
            ctrl,
            alt,
            base,
        }
    }

    pub(crate) const fn plain(base: KeyBase) -> Self {
        Self::new(false, false, false, base)
    }

    pub(crate) const fn s(base: KeyBase) -> Self {
        Self::new(true, false, false, base)
    }

    pub(crate) const fn c(base: KeyBase) -> Self {
        Self::new(false, true, false, base)
    }

    pub(crate) const fn sc(base: KeyBase) -> Self {
        Self::new(true, true, false, base)
    }

    pub(crate) const fn a(base: KeyBase) -> Self {
        Self::new(false, false, true, base)
    }

    pub(crate) const fn sa(base: KeyBase) -> Self {
        Self::new(true, false, true, base)
    }

    pub(crate) const fn ca(base: KeyBase) -> Self {
        Self::new(false, true, true, base)
    }

    pub(crate) const fn sca(base: KeyBase) -> Self {
        Self::new(true, true, true, base)
    }

    /// 一覧表示時の並び順。修飾の組み合わせ(なし・Shift・Ctrl・Shift+Ctrl・Alt・Shift+Alt・Ctrl+Alt・Shift+Ctrl+Alt)ごとに、
    /// キー 91 種(`ALL_BASES`)の順
    pub(crate) fn list_rank(&self) -> usize {
        let mods =
            usize::from(self.shift) | (usize::from(self.ctrl) << 1) | (usize::from(self.alt) << 2);
        let base = ALL_BASES
            .iter()
            .position(|b| *b == self.base)
            .unwrap_or(BASE_COUNT);
        mods * BASE_COUNT + base
    }

    /// すべてのキー(`list_rank` の順。修飾の 8 通り × キーの 91 個)
    pub(crate) fn all_in_order() -> impl Iterator<Item = KeyStroke> {
        (0..MODIFIER_COMBOS).flat_map(|mods| {
            ALL_BASES
                .iter()
                .map(move |base| KeyStroke::new(mods & 1 != 0, mods & 2 != 0, mods & 4 != 0, *base))
        })
    }

    /// 画面の表示の名前(例 `Shift+Ctrl+F3`、`Ctrl+Num +`、`Shift+Ctrl+Alt+↑`)
    pub(crate) fn label(&self) -> String {
        self.render(false)
    }

    /// 設定ファイルの名前(表示と同じで、矢印だけ `Left`・`Up`・`Right`・`Down`)
    pub(crate) fn config_name(&self) -> String {
        self.render(true)
    }

    /// 画面表示および一覧コピー用の名前。修飾は `label` と同じで、マウス操作のみ UI 言語の名称を使う
    pub(crate) fn display_label(&self) -> String {
        self.render_with(|base| match base {
            KeyBase::DoubleClick => tr(Id::BindingsKeyDoubleClick).to_string(),
            KeyBase::RightClick => tr(Id::BindingsKeyRightClick).to_string(),
            KeyBase::MiddleClick => tr(Id::BindingsKeyMiddleClick).to_string(),
            KeyBase::Side1Click => tr(Id::BindingsKeySide1Click).to_string(),
            KeyBase::Side2Click => tr(Id::BindingsKeySide2Click).to_string(),
            KeyBase::TripleClick => tr(Id::BindingsKeyTripleClick).to_string(),
            KeyBase::QuadClick => tr(Id::BindingsKeyQuadClick).to_string(),
            KeyBase::WheelUp => tr(Id::BindingsKeyWheelUp).to_string(),
            KeyBase::WheelDown => tr(Id::BindingsKeyWheelDown).to_string(),
            KeyBase::WheelLeft => tr(Id::BindingsKeyWheelLeft).to_string(),
            KeyBase::WheelRight => tr(Id::BindingsKeyWheelRight).to_string(),
            other => other.name(false),
        })
    }

    fn render(&self, config: bool) -> String {
        self.render_with(|base| base.name(config))
    }

    fn render_with(&self, base_name: impl Fn(KeyBase) -> String) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.shift, SHIFT_NAME),
            (self.ctrl, CTRL_NAME),
            (self.alt, ALT_NAME),
        ] {
            if on {
                out.push_str(name);
                out.push(MODIFIER_SEPARATOR);
            }
        }
        out.push_str(&base_name(self.base));
        out
    }

    /// 一覧に出すキーか。OS が先に取る Alt だけの Tab・Alt だけの Esc・Ctrl だけの Esc は出さない
    pub(crate) fn listed(self) -> bool {
        let Self {
            shift,
            ctrl,
            alt,
            base,
        } = self;
        let only_alt = alt && !shift && !ctrl;
        let only_ctrl = ctrl && !shift && !alt;
        !((only_alt && matches!(base, KeyBase::Tab | KeyBase::Esc))
            || (only_ctrl && base == KeyBase::Esc))
    }

    /// 一覧に出すキー(`listed`)が割り当てられない理由。`table` は表形式表示の表への割り当て。
    /// 当てはまる最初のもの。割り当てられるキーは None
    pub(crate) fn block_reason(self, table: bool) -> Option<KeyBlock> {
        let Self {
            shift,
            ctrl,
            alt,
            base,
        } = self;
        let typed = matches!(
            base,
            KeyBase::Digit(_) | KeyBase::Letter(_) | KeyBase::Symbol(_)
        );
        if typed && !ctrl && !alt {
            return Some(KeyBlock::TypesCharacter);
        }
        let only_alt = alt && !shift && !ctrl;
        if only_alt && base == KeyBase::F(4) {
            return Some(KeyBlock::AltF4);
        }
        if only_alt && base == KeyBase::Space {
            return Some(KeyBlock::AltSpace);
        }
        if alt
            && matches!(
                base,
                KeyBase::DoubleClick | KeyBase::TripleClick | KeyBase::QuadClick
            )
        {
            return Some(KeyBlock::AltMultiClick);
        }
        (table && base.is_mouse()).then_some(KeyBlock::TableMouse)
    }

    /// 割り当てられるキーか(一覧に出すキーで、割り当てられない理由が無い)。`table` は表形式表示の表への割り当て
    pub(crate) fn assignable(self, table: bool) -> bool {
        self.listed() && self.block_reason(table).is_none()
    }

    /// OS が先に取るキー(Alt を押した F4・F10)なら、その `OsKey`
    pub(crate) fn os_key(self) -> Option<OsKey> {
        let base = match self.base {
            KeyBase::F(4) if self.alt => OsKeyBase::F4,
            KeyBase::F(10) => OsKeyBase::F10,
            _ => return None,
        };
        Some(OsKey {
            base,
            shift: self.shift,
            ctrl: self.ctrl,
            alt: self.alt,
        })
    }

    /// OS が先に取るキーからキーにする
    pub(crate) fn of_os_key(key: OsKey) -> KeyStroke {
        let base = match key.base {
            OsKeyBase::F4 => KeyBase::F(4),
            OsKeyBase::F10 => KeyBase::F(10),
        };
        KeyStroke::new(key.shift, key.ctrl, key.alt, base)
    }

    /// 設定ファイルの名前からキーにする。修飾の順・英字の大文字小文字は問わない。読めなければ None
    pub(crate) fn parse_config(text: &str) -> Option<KeyStroke> {
        let mut rest = text.trim();
        let (mut shift, mut ctrl, mut alt) = (false, false, false);
        // 先頭から修飾の名前を取り除く(`Num +` の `+` は、修飾の名前ではないので取り除かない)
        while let Some((head, tail)) = rest.split_once(MODIFIER_SEPARATOR) {
            let head = head.trim();
            if head.eq_ignore_ascii_case(SHIFT_NAME) {
                shift = true;
            } else if head.eq_ignore_ascii_case(CTRL_NAME) {
                ctrl = true;
            } else if head.eq_ignore_ascii_case(ALT_NAME) {
                alt = true;
            } else {
                break;
            }
            rest = tail.trim_start();
        }
        let base = ALL_BASES
            .iter()
            .find(|b| b.name(true).eq_ignore_ascii_case(rest))?;
        Some(KeyStroke::new(shift, ctrl, alt, *base))
    }
}

/// 文字からキーを求める。英字は大文字の英字、数字、記号(`¥` は `\`)、空白は Space。
/// `plus_is_num` が真なら `+` はテンキーの + にする。それ以外の文字は None
pub(crate) fn base_of_char(c: char, plus_is_num: bool) -> Option<KeyBase> {
    match c {
        'a'..='z' | 'A'..='Z' => Some(KeyBase::Letter(c.to_ascii_uppercase())),
        '0'..='9' => Some(KeyBase::Digit(c as u8 - b'0')),
        YEN_SIGN => Some(KeyBase::Symbol('\\')),
        ' ' => Some(KeyBase::Space),
        '+' if plus_is_num => Some(KeyBase::NumPlus),
        _ if SYMBOL_KEYS.contains(&c) => Some(KeyBase::Symbol(c)),
        _ => None,
    }
}

/// 名前のあるキー(F キーを含む)からキーを求める。名前に無いキーは None
fn base_of_named(named: NamedKey) -> Option<KeyBase> {
    let f = |n| Some(KeyBase::F(n));
    match named {
        NamedKey::F1 => f(1),
        NamedKey::F2 => f(2),
        NamedKey::F3 => f(3),
        NamedKey::F4 => f(4),
        NamedKey::F5 => f(5),
        NamedKey::F6 => f(6),
        NamedKey::F7 => f(7),
        NamedKey::F8 => f(8),
        NamedKey::F9 => f(9),
        NamedKey::F10 => f(10),
        NamedKey::F11 => f(11),
        NamedKey::F12 => f(12),
        NamedKey::Tab => Some(KeyBase::Tab),
        NamedKey::Escape => Some(KeyBase::Esc),
        NamedKey::Backspace => Some(KeyBase::Backspace),
        NamedKey::Insert => Some(KeyBase::Insert),
        NamedKey::Delete => Some(KeyBase::Delete),
        NamedKey::Home => Some(KeyBase::Home),
        NamedKey::End => Some(KeyBase::End),
        NamedKey::ArrowLeft => Some(KeyBase::Left),
        NamedKey::ArrowUp => Some(KeyBase::Up),
        NamedKey::ArrowRight => Some(KeyBase::Right),
        NamedKey::ArrowDown => Some(KeyBase::Down),
        NamedKey::PageUp => Some(KeyBase::PageUp),
        NamedKey::PageDown => Some(KeyBase::PageDown),
        NamedKey::Space => Some(KeyBase::Space),
        NamedKey::Enter => Some(KeyBase::Enter),
        NamedKey::ContextMenu => Some(KeyBase::Apps),
        _ => None,
    }
}

/// キー押下イベントから `KeyStroke` を一意に決める。`logical` は論理キー、`bare` は修飾を外したキー
/// (`key_without_modifiers`)、`physical` は物理キー位置。未対応のキーや文字入力になるキーは None。
/// Shift・Ctrl・Alt 以外の修飾は無視する。優先順位は上から順に:
/// 1. Ctrl+テンキーの + / -(物理キー位置で判定)
/// 2. Ctrl 単独の I(制御文字 Tab として届くことがあるため物理キー位置で判定)
/// 3. Alt なしの Ctrl+文字は修飾を外した文字で判定(配列差を吸収)
/// 4. 名前付きキー(ファンクションキーを含む)
/// 5. Alt+文字は論理キーで判定(AltGr で別文字が出る配列ではその文字になるため一致しない)
pub(crate) fn stroke_of_event(
    logical: &Key,
    bare: &Key,
    physical: PhysicalKey,
    mods: ModifiersState,
) -> Option<KeyStroke> {
    let (shift, ctrl, alt) = (mods.shift_key(), mods.control_key(), mods.alt_key());
    let stroke = |base| Some(KeyStroke::new(shift, ctrl, alt, base));
    if ctrl {
        match physical {
            PhysicalKey::Code(KeyCode::NumpadAdd) => return stroke(KeyBase::NumPlus),
            PhysicalKey::Code(KeyCode::NumpadSubtract) => return stroke(KeyBase::NumMinus),
            _ => {}
        }
    }
    if ctrl && !shift && !alt && physical == PhysicalKey::Code(KeyCode::KeyI) {
        return stroke(KeyBase::Letter('I'));
    }
    if ctrl
        && !alt
        && let Key::Character(s) = bare
    {
        return base_of_char(s.chars().next()?, true).and_then(stroke);
    }
    if let Key::Named(named) = logical {
        return base_of_named(*named).and_then(stroke);
    }
    if alt && let Key::Character(s) = logical {
        return base_of_char(s.chars().next()?, false).and_then(stroke);
    }
    None
}

#[cfg(test)]
#[path = "../../../test/app/unit/keyname/tests.rs"]
mod tests;
