//! インクリメンタルサーチ(1 文字入力ごとに検索するモード)の状態と判定ロジック。`Win` 非依存(UI なしでテスト可能)。
//!
//! 保持項目: 検索語、方向、種別(通常・正規表現・MIGEMO)、MIGEMO 生成パターン、現在の起点(次の一致移動ごとに更新)、
//! 初期起点(開始位置。移動履歴用)、結果状態、IME 変換中文字列、開始前の検索マーク。
//! 純粋関数: キー振り分け(`classify_key`)、ステータスバー表示(`ISearch::status_text`)、書記素単位削除(`pop_grapheme`)、
//! 検索リクエスト生成(`typing_request`・`next_request`)、結果適用(`apply_step`)。
//! 一致検索には通常検索と同じ `FindJob` を使用する。
//! `Win` との接続は `isearch_ui.rs` にある。

use std::ops::Range;
use std::sync::Arc;

use reppuu_core::{EolMode, TextBuffer, prev_boundary};
use reppuu_platform::RegexLibrary;
use reppuu_search::{Direction, FindRequest, Matcher, PatternError, SearchOptions, Step};
use reppuu_view::strings;
pub(crate) use reppuu_view::strings::ISearchKind;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::extlib::MigemoPattern;
use crate::keytable::app_alt_keys;

/// 探した結果の状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// 語が空(まだ探していない)
    Idle,
    /// 裏で探している途中
    Searching,
    Found,
    NotFound,
    /// 書きかけで正しくない正規表現
    BadRegex,
}

/// インクリメンタルサーチの状態
pub(crate) struct ISearch {
    pub word: String,
    pub dir: Direction,
    /// 種類(そのまま・正規表現・MIGEMO)
    pub kind: ISearchKind,
    /// MIGEMO のとき、最後に語から作ったパターン(まだ作っていない・作れなかったときは None)
    pub migemo: Option<MigemoPattern>,
    /// 今の起点。文字を足す・消すときは、ここから探し直す
    pub origin: usize,
    /// 最初の起点(始めたときのキャレットの位置)
    pub first_origin: usize,
    /// 今選んでいる一致(見つかったとき)
    pub found: Option<Range<usize>>,
    pub outcome: Outcome,
    /// IME の変換中の文字列
    pub preedit: Option<String>,
    /// 始める前の検索マーク(語が空のまま終えたときに戻す)
    pub saved_marks: Option<Arc<Matcher>>,
    /// 何回目の探しか(裏の結果が古いかの目印)
    pub serial: u64,
    /// 今の探しが見つかったとき、起点をそこへ移すか(次の一致へ移る探しだけ)
    pub move_origin: bool,
}

impl ISearch {
    /// キャレットの位置 `caret` を起点にして始める
    pub fn new(
        backward: bool,
        kind: ISearchKind,
        caret: usize,
        saved_marks: Option<Arc<Matcher>>,
    ) -> Self {
        Self {
            word: String::new(),
            dir: direction(backward),
            kind,
            migemo: None,
            origin: caret,
            first_origin: caret,
            found: None,
            outcome: Outcome::Idle,
            preedit: None,
            saved_marks,
            serial: 0,
            move_origin: false,
        }
    }

    pub fn is_backward(&self) -> bool {
        self.dir == Direction::Backward
    }

    /// ステータスバー左側における変換中文字列の直前部分(「I-Search(↓): 語」)。IME 候補ウィンドウの位置計算に使用
    pub fn typed_text(&self) -> String {
        let mut s = String::from(strings::isearch_prefix(self.is_backward(), self.kind));
        s.push_str(&self.word);
        s
    }

    /// ステータスバーの左に出す文字: 「I-Search(↓): 語」に、変換中の文字列と、見つからない・正規表現の誤りを続ける
    pub fn status_text(&self) -> String {
        let mut s = self.typed_text();
        if let Some(p) = &self.preedit {
            s.push_str(p);
        }
        match self.outcome {
            Outcome::NotFound => s.push_str(strings::isearch_no_match()),
            Outcome::BadRegex => s.push_str(strings::isearch_bad_regex()),
            _ => {}
        }
        s
    }

    /// 語の後ろに文字列を足す
    pub fn push(&mut self, text: &str) {
        self.word.push_str(text);
    }

    /// 語の最後の書記素を 1 つ消す。消したら true(語が空なら false)
    pub fn pop(&mut self) -> bool {
        pop_grapheme(&mut self.word)
    }

    /// 向きと種類を、呼ばれたコマンドに合わせる(種類が変わったら、MIGEMO で作ったパターンは捨てる)
    pub fn set_command(&mut self, backward: bool, kind: ISearchKind) {
        self.dir = direction(backward);
        if self.kind != kind {
            self.migemo = None;
        }
        self.kind = kind;
    }

    /// 文字を足す・消すときの探し方: 今の起点から、今の向きで(回らない)。
    /// 前方は起点以降で最初の一致、後方は起点より前で始まる最後の一致
    pub fn typing_request(&self) -> FindRequest {
        FindRequest {
            from: self.origin,
            dir: self.dir,
            wrap: false,
            skip_empty_at_from: false,
        }
    }

    /// 同じ(違う)コマンドをもう一度呼んだときの、次の一致の探し方。`backward` は呼ばれたコマンドの向き。
    /// 見つかっているときは、前方は今の一致の終わりから、後方は今の一致の始めより前で始まる一致
    /// (長さ 0 の一致では、同じ所に留まらない)。見つからない状態なら、前方は先頭から・後方は末尾から探す
    /// まだ探していない(語を入れたばかり)なら、文字を打ったときと同じ
    pub fn next_request(&self, backward: bool) -> FindRequest {
        let dir = direction(backward);
        match (&self.found, self.outcome) {
            (Some(r), Outcome::Found) => FindRequest {
                from: if backward { r.start } else { r.end },
                dir,
                wrap: false,
                skip_empty_at_from: !backward && r.is_empty(),
            },
            // 見つからない状態: 前方は先頭から、後方は末尾から(`from` は本文の長さで切られる)
            (_, Outcome::NotFound) => FindRequest {
                from: if backward { usize::MAX } else { 0 },
                dir,
                wrap: false,
                skip_empty_at_from: false,
            },
            _ => FindRequest {
                from: self.origin,
                dir,
                wrap: false,
                skip_empty_at_from: false,
            },
        }
    }

    /// 開始時の検索シリアルを進める(状態は「検索中」)。戻り値が結果照合用シリアル番号
    pub fn begin_search(&mut self, move_origin: bool) -> u64 {
        self.serial += 1;
        self.outcome = Outcome::Searching;
        self.move_origin = move_origin;
        self.serial
    }

    /// 終えるときに行うこと。キャレットの今の位置 `caret` が、最初の起点から動いているかで移動履歴が決まる
    pub fn end_effects(&self, caret: usize) -> EndEffects {
        if self.word.is_empty() {
            return EndEffects {
                query: None,
                jump_origin: None,
                restore_marks: true,
            };
        }
        // MIGEMO のときは、最後に作ったパターン(正規表現なら正規表現が入、そのままの語なら切)を「今の検索」にし、
        // 検索の履歴には入れない(長い正規表現で履歴が埋まらないように)。作ったパターンが無ければ、今の検索を変えない
        let query = match self.kind {
            ISearchKind::Plain | ISearchKind::Regex => Some(EndQuery {
                word: self.word.clone(),
                regex: self.kind == ISearchKind::Regex,
                remember: true,
            }),
            ISearchKind::Migemo => self.migemo.as_ref().map(|pattern| match pattern {
                MigemoPattern::Regex(re) => EndQuery {
                    word: re.clone(),
                    regex: true,
                    remember: false,
                },
                MigemoPattern::Plain(word) => EndQuery {
                    word: word.clone(),
                    regex: false,
                    remember: false,
                },
            }),
        };
        EndEffects {
            query,
            jump_origin: (caret != self.first_origin).then_some(self.first_origin),
            restore_marks: false,
        }
    }

    /// 語が空になった(または空のまま)ときの状態
    pub fn clear_result(&mut self) {
        self.found = None;
        self.outcome = Outcome::Idle;
    }

    /// 探しの結果を当てる。見つかったら、その一致(選ぶ範囲)を返す。
    /// `move_origin` の探しなら、起点を一致の始めへ移す。見つからなければ選択は動かさない
    pub fn apply_step(&mut self, step: Step) -> Option<Range<usize>> {
        match step {
            Step::Found { range, .. } => {
                self.outcome = Outcome::Found;
                if self.move_origin {
                    self.origin = range.start;
                }
                self.found = Some(range.clone());
                Some(range)
            }
            Step::NotFound => {
                self.outcome = Outcome::NotFound;
                self.found = None;
                None
            }
            // 続きの結果を待つ・中止
            Step::Pending | Step::Canceled => None,
        }
    }

    /// 現在の検索語の照合器を生成する(通常・正規表現用。MIGEMO は `migemo_matcher`)。
    /// 大小文字区別は検索パネル設定(`case_sensitive`)に従い、単語単位は無効。
    /// 改行モード(現在文書の指定)と正規表現ライブラリ指定を適用する(正規表現時のみライブラリを使用)
    pub fn matcher_with(
        &self,
        case_sensitive: bool,
        mode: EolMode,
        library: Option<&Arc<dyn RegexLibrary>>,
    ) -> Result<Arc<Matcher>, PatternError> {
        Matcher::new_with_library(
            &self.word,
            SearchOptions {
                case_sensitive,
                whole_word: false,
                regex: self.kind == ISearchKind::Regex,
            },
            mode,
            library,
        )
        .map(Arc::new)
    }

    /// MIGEMO で作ったパターンの照合器。英大文字と小文字は区別しない。正規表現は、正規表現が入で作る
    /// (`library` は今の正規表現ライブラリ)。そのままの語は、正規表現でない検索
    pub fn migemo_matcher(
        pattern: &MigemoPattern,
        mode: EolMode,
        library: Option<&Arc<dyn RegexLibrary>>,
    ) -> Result<Arc<Matcher>, PatternError> {
        let (text, regex) = match pattern {
            MigemoPattern::Regex(re) => (re, true),
            MigemoPattern::Plain(word) => (word, false),
        };
        Matcher::new_with_library(
            text,
            SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex,
            },
            mode,
            library,
        )
        .map(Arc::new)
    }
}

/// 終えたあと「今の検索」にする語と正規表現か
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EndQuery {
    pub word: String,
    pub regex: bool,
    /// 語を検索の履歴にも入れるか(MIGEMO で作ったパターンは入れない)
    pub remember: bool,
}

/// インクリメンタルサーチを終えるときに行うこと
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EndEffects {
    /// 「今の検索」にする語と正規表現か(語が空なら None で、何も記録しない)
    pub query: Option<EndQuery>,
    /// 移動履歴に記録する位置(キャレットが最初の起点から動いていれば、最初の起点)
    pub jump_origin: Option<usize>,
    /// 検索マークを始める前のものに戻すか(語が空のとき)
    pub restore_marks: bool,
}

fn direction(backward: bool) -> Direction {
    if backward {
        Direction::Backward
    } else {
        Direction::Forward
    }
}

/// 文字列の最後の書記素を 1 つ消す。消したら true
pub(crate) fn pop_grapheme(s: &mut String) -> bool {
    if s.is_empty() {
        return false;
    }
    let buf = TextBuffer::from_text(s);
    let at = prev_boundary(&buf, s.len());
    s.truncate(at);
    true
}

/// インクリメンタルサーチの間のキーの扱い
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyAction {
    /// 語に足す(空白・タブを含む)
    Add(String),
    /// 語の最後の書記素を消す
    Backspace,
    /// 終える(Enter・Esc。キー自身は何もしない)
    Finish,
    /// 何もしない(Shift など修飾キーだけ、IME が扱うキー)
    Ignore,
    /// 終えてから、そのキーを普通に行う
    EndAndPass,
}

/// 修飾キー・ロックキー・IME の状態を替えるキーなど、押しただけでは何も起こさないキーか
fn is_passive_key(key: &Key) -> bool {
    match key {
        Key::Named(n) => matches!(
            n,
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::CapsLock
                | NamedKey::NumLock
                | NamedKey::ScrollLock
                | NamedKey::Fn
                | NamedKey::FnLock
                | NamedKey::Symbol
                | NamedKey::SymbolLock
                | NamedKey::Process
                | NamedKey::Compose
                | NamedKey::Convert
                | NamedKey::NonConvert
                | NamedKey::KanaMode
                | NamedKey::KanjiMode
                | NamedKey::Hiragana
                | NamedKey::Katakana
                | NamedKey::HiraganaKatakana
                | NamedKey::Romaji
                | NamedKey::Zenkaku
                | NamedKey::Hankaku
                | NamedKey::ZenkakuHankaku
                | NamedKey::Eisu
                | NamedKey::Alphanumeric
                | NamedKey::CodeInput
                | NamedKey::ModeChange
        ),
        Key::Dead(_) | Key::Unidentified(_) => true,
        Key::Character(_) => false,
    }
}

/// キー(`key`、そのキーで入る文字 `text`、修飾キー `mods`)を、インクリメンタルサーチの間の動きにする。
/// 文字(空白・タブを含む。Ctrl・Alt が付かないもの。Shift は可)は語に足す。Backspace は語から消す。
/// Enter・Esc は終える。それ以外(矢印、Ctrl・Alt 付き、F キー、Delete など)は、終えてから普通に行う
pub(crate) fn classify_key(key: &Key, text: Option<&str>, mods: ModifiersState) -> KeyAction {
    if is_passive_key(key) {
        return KeyAction::Ignore;
    }
    // メニューをキーボードで開くキー(Alt+文字、F10)は、メニューが開くだけで終えない
    // (インクリメンタルサーチのコマンドはメニューからしか呼べない)。選んだコマンドが
    // インクリメンタルサーチのものなら続き、ほかのコマンドなら `run_command` で終える。
    // アプリが自分のキーに使う Alt+文字(Alt+P・Alt+N)は、メニューを開かないので、終えて普通に行う
    if mods.alt_key()
        && !mods.control_key()
        && let Key::Character(s) = key
    {
        let c = s.chars().next().map(|c| c.to_ascii_lowercase());
        if c.is_some_and(|c| !app_alt_keys().contains(&c)) {
            return KeyAction::Ignore;
        }
    }
    if matches!(key, Key::Named(NamedKey::F10))
        && !mods.control_key()
        && !mods.alt_key()
        && !mods.shift_key()
    {
        return KeyAction::Ignore;
    }
    let plain = !mods.control_key() && !mods.alt_key();
    match key {
        Key::Named(NamedKey::Enter | NamedKey::Escape) if plain => KeyAction::Finish,
        Key::Named(NamedKey::Backspace) if plain => KeyAction::Backspace,
        _ => match text {
            Some(t)
                if plain && !t.is_empty() && t.chars().all(|c| !c.is_control() || c == '\t') =>
            {
                KeyAction::Add(t.to_string())
            }
            _ => KeyAction::EndAndPass,
        },
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/isearch/tests.rs"]
mod tests;
