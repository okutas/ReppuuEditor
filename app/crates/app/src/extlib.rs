//! 正規表現ライブラリ・MIGEMO(外部 DLL)の状態管理。全ウィンドウで 1 インスタンスずつ共有し、UI スレッドのみからアクセスする。
//! 初回使用時に読み込み、ロード済み DLL は解放しない(作成済みのマッチャが参照しているため)。
//! 設定変更時は、次回使用時に再決定する。

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use reppuu_config::{Id, tr, trf};
use reppuu_core::{CharCode, Decoder, Encoder, is_escaped};
use reppuu_platform::{
    ExternalLibraries, LibraryError, MIGEMO_OP_NEST_IN, MIGEMO_OP_NEST_OUT, MIGEMO_OP_NEWLINE,
    MIGEMO_OP_OR, MIGEMO_OP_SELECT_IN, MIGEMO_OP_SELECT_OUT, MigemoDict, MigemoLibrary,
    MigemoOpenError, RegexLibrary,
};
use reppuu_search::LibraryRegex;
use reppuu_syntax::RuleRegex;

use crate::app::Win;

/// 設定が空のときに、EXE のフォルダーから探すファイルの名前
const REGEX_LIBRARY_FILE: &str = "bregonig.dll";

/// 設定のパスを決める。空(空白だけも)なら EXE のフォルダーの `default_name`、相対なら EXE のフォルダーから、
/// 絶対ならそのまま。2 つ目は、設定にパスを書いたか
fn resolve_setting_path(setting: &str, exe_dir: &Path, default_name: &str) -> (PathBuf, bool) {
    let setting = setting.trim();
    if setting.is_empty() {
        return (exe_dir.join(default_name), false);
    }
    let path = Path::new(setting);
    if path.is_absolute() {
        (path.to_path_buf(), true)
    } else {
        (exe_dir.join(path), true)
    }
}

/// 正規表現ライブラリのパス。空(空白だけも)なら EXE のフォルダーの既定のファイル、相対なら EXE のフォルダーから、
/// 絶対ならそのまま。2 つ目は、設定にパスを書いたか
pub(crate) fn regex_library_path(setting: &str, exe_dir: &Path) -> (PathBuf, bool) {
    resolve_setting_path(setting, exe_dir, REGEX_LIBRARY_FILE)
}

/// 今の設定で決まった、正規表現ライブラリの使い方
#[derive(Clone, Debug)]
pub(crate) enum RegexChoice {
    /// 読めた DLL を使う(版の文字つき)
    Library {
        lib: Arc<dyn RegexLibrary>,
        version: String,
    },
    /// DLL が無いので、内蔵の正規表現を使う(理由は出さない)
    Builtin,
    /// DLL を使えないので、内蔵の正規表現を使う(`file` はファイルの名前)
    Unavailable { file: String, reason: String },
}

/// DLL を読めなかった理由の文(`missing` は、関数が無いときの文)
fn library_failure_text(error: &LibraryError, missing: Id) -> String {
    match error {
        LibraryError::NotFound => tr(Id::ExtLibNotFound).to_string(),
        LibraryError::Not64Bit => tr(Id::ExtLibNot64Bit).to_string(),
        LibraryError::MissingFunctions => tr(missing).to_string(),
        // OS の文は、終わりの空白と「。」「.」を除く(文に続けて「。」を付ける所があるため)
        LibraryError::Os(message) => message
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '。' | '.'))
            .to_string(),
    }
}

/// 正規表現ライブラリを使えなかった理由の文
fn regex_failure_text(error: &LibraryError) -> String {
    library_failure_text(error, Id::ExtLibRegexMissingFunctions)
}

/// 共通設定『検索』に出す、状態の 1 行
pub(crate) fn regex_status_text(choice: &RegexChoice) -> String {
    match choice {
        RegexChoice::Library { version, .. } => trf(Id::RegexStatusInUse, &[version]),
        RegexChoice::Builtin => tr(Id::RegexStatusBuiltin).to_string(),
        RegexChoice::Unavailable { file, reason } => {
            trf(Id::RegexStatusUnavailable, &[file, reason])
        }
    }
}

/// 正規表現ライブラリの状態
pub(crate) struct RegexLibraryState {
    /// DLL ロード用インターフェース
    libs: Arc<dyn ExternalLibraries>,
    /// EXE フォルダ(取得できなければ空パスとし、DLL は見つからない扱い)
    exe_dir: PathBuf,
    /// 現在の設定文字列
    setting: String,
    /// 現在の設定での決定結果(未決定なら None)
    choice: Option<RegexChoice>,
    /// ロード済み DLL(パス → DLL)。解放せず、同一パスは再読み込みしない
    loaded: HashMap<PathBuf, Arc<dyn RegexLibrary>>,
}

/// すべてのウィンドウで共有する正規表現ライブラリの状態
pub(crate) type SharedRegexLibrary = Rc<RefCell<RegexLibraryState>>;

impl RegexLibraryState {
    pub(crate) fn new(libs: Arc<dyn ExternalLibraries>, exe_dir: PathBuf, setting: &str) -> Self {
        Self {
            libs,
            exe_dir,
            setting: setting.to_string(),
            choice: None,
            loaded: HashMap::new(),
        }
    }

    /// 共有の状態を作る
    pub(crate) fn shared(
        libs: Arc<dyn ExternalLibraries>,
        exe_dir: PathBuf,
        setting: &str,
    ) -> SharedRegexLibrary {
        Rc::new(RefCell::new(Self::new(libs, exe_dir, setting)))
    }

    /// 設定文字列を変更する。変更があれば決定済み結果を破棄し、次回使用時に再決定する
    /// (作成済みのマッチャは元の DLL を継続使用する)
    pub(crate) fn set_setting(&mut self, setting: &str) {
        if self.setting != setting {
            self.setting = setting.to_string();
            self.choice = None;
        }
    }

    /// 今の設定の結果。決めていなければ、ここで決める(DLL を読む)
    pub(crate) fn choice(&mut self) -> &RegexChoice {
        if self.choice.is_none() {
            let decided = self.decide();
            self.choice = Some(decided);
        }
        self.choice.as_ref().expect("決めたばかり")
    }

    /// 使う DLL(内蔵を使うときは None)
    pub(crate) fn current(&mut self) -> Option<Arc<dyn RegexLibrary>> {
        match self.choice() {
            RegexChoice::Library { lib, .. } => Some(lib.clone()),
            _ => None,
        }
    }

    /// 共通設定『検索』に表示するステータス行。DLL 未使用時(内蔵・利用不可)は決定済み結果を破棄して再決定する
    /// (DLL 配置後に再起動せず確認できるようにするため。マッチャ作成時の `current` では毎回ファイル確認しない)
    pub(crate) fn status_text(&mut self) -> String {
        if !matches!(self.choice, Some(RegexChoice::Library { .. })) {
            self.choice = None;
        }
        regex_status_text(self.choice())
    }

    /// 設定からパスを決め、DLL を読んで、使い方を決める
    fn decide(&mut self) -> RegexChoice {
        let (path, written) = regex_library_path(&self.setting, &self.exe_dir);
        let lib = match self.loaded.get(&path) {
            Some(lib) => lib.clone(),
            None => match self.libs.load_regex(&path) {
                Ok(lib) => {
                    self.loaded.insert(path, lib.clone());
                    lib
                }
                // 設定が空で、EXE のフォルダーに無いときは、理由を出さない
                Err(LibraryError::NotFound) if !written => return RegexChoice::Builtin,
                Err(e) => {
                    let file = path
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    return RegexChoice::Unavailable {
                        file,
                        reason: regex_failure_text(&e),
                    };
                }
            },
        };
        let version = lib.version();
        RegexChoice::Library { lib, version }
    }
}

// ---- MIGEMO ----

/// 設定が空のときに、EXE のフォルダーから探す DLL のファイルの名前と、辞書のフォルダーの名前
const MIGEMO_LIBRARY_FILE: &str = "migemo.dll";
const MIGEMO_DICT_FOLDER: &str = "dict";
/// 辞書のファイルの名前
const MIGEMO_DICT_FILE: &str = "migemo-dict";
/// 辞書フォルダー内で、辞書ファイルを探す場所(この順。空は、フォルダーそのもの)
const MIGEMO_DICT_PLACES: [&str; 3] = ["", "utf-8", "cp932"];
/// 辞書の文字コードを決めるために読む、辞書のファイルの大きさの上限(バイト。全体を読み、これを超えるときは頭のここまで)
const MIGEMO_DICT_READ_BYTES: u64 = 32 * 1024 * 1024;
/// 辞書に渡す演算子(番号, 字)。照合器が読める書き方にする(改行は、行をまたがないので空)
const MIGEMO_OPERATORS: [(i32, &[u8]); 6] = [
    (MIGEMO_OP_OR, b"|"),
    (MIGEMO_OP_NEST_IN, b"(?:"),
    (MIGEMO_OP_NEST_OUT, b")"),
    (MIGEMO_OP_SELECT_IN, b"["),
    (MIGEMO_OP_SELECT_OUT, b"]"),
    (MIGEMO_OP_NEWLINE, b""),
];

/// MIGEMO の DLL パス(空なら EXE のフォルダーにある既定のファイル、相対なら EXE のフォルダーから、絶対ならそのまま)
pub(crate) fn migemo_library_path(setting: &str, exe_dir: &Path) -> PathBuf {
    resolve_setting_path(setting, exe_dir, MIGEMO_LIBRARY_FILE).0
}

/// 辞書のフォルダー(空なら EXE のフォルダーの既定のフォルダー、相対なら EXE のフォルダーから、絶対ならそのまま)
pub(crate) fn migemo_dict_folder(setting: &str, exe_dir: &Path) -> PathBuf {
    resolve_setting_path(setting, exe_dir, MIGEMO_DICT_FOLDER).0
}

/// 辞書のファイルを探す: フォルダーの辞書、無ければ `utf-8` の下、次に `cp932` の下。`exists` は、ファイルがあるかを答える
pub(crate) fn find_dict_file(folder: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    MIGEMO_DICT_PLACES.iter().find_map(|place| {
        let file = if place.is_empty() {
            folder.join(MIGEMO_DICT_FILE)
        } else {
            folder.join(place).join(MIGEMO_DICT_FILE)
        };
        exists(&file).then_some(file)
    })
}

/// 辞書の文字コード
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DictEncoding {
    Utf8,
    Cp932,
}

impl DictEncoding {
    fn code(self) -> CharCode {
        match self {
            Self::Utf8 => CharCode::Utf8,
            Self::Cp932 => CharCode::Sjis,
        }
    }
}

/// 辞書のファイルの中身(全体。大きいときは頭の上限まで)から、辞書の文字コードを決める: UTF-8 として正しく
/// (終わりで切れた 1 文字は数えない)、ASCII でない字を含めば UTF-8、でなければ CP932
pub(crate) fn dict_encoding(head: &[u8]) -> DictEncoding {
    let valid = match std::str::from_utf8(head) {
        Ok(_) => head,
        // 終わりで切れた 1 文字だけが足りないなら、そこまでを見る
        Err(e) if e.error_len().is_none() => &head[..e.valid_up_to()],
        Err(_) => return DictEncoding::Cp932,
    };
    if valid.is_ascii() {
        DictEncoding::Cp932
    } else {
        DictEncoding::Utf8
    }
}

/// 語を辞書の文字コードのバイト列にする。表せない字があれば None
pub(crate) fn encode_word(word: &str, encoding: DictEncoding) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let lost = Encoder::new(encoding.code(), false).encode(word, true, &mut out);
    (lost.count == 0).then_some(out)
}

/// 辞書が返した文字列を読む(読めない並びは、置き換えの字にする)
pub(crate) fn decode_reply(bytes: &[u8], encoding: DictEncoding) -> String {
    let mut text = String::new();
    Decoder::new(encoding.code()).decode(bytes, true, &mut text);
    text.chars()
        .map(|c| if is_escaped(c) { '\u{FFFD}' } else { c })
        .collect()
}

/// 語から作った探すパターン
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MigemoPattern {
    /// 辞書が返した正規表現
    Regex(String),
    /// 語を辞書の文字コードに直せなかったので、語そのまま(正規表現でない検索で探す)
    Plain(String),
}

/// 語から探すパターンを作る。語を辞書の文字コードに直せなければ、語そのまま。
/// 辞書が何も返さない(空のポインター・空の文字列)ときは None(一致なしと同じ)
pub(crate) fn migemo_pattern(
    dict: &dyn MigemoDict,
    encoding: DictEncoding,
    word: &str,
) -> Option<MigemoPattern> {
    let Some(bytes) = encode_word(word, encoding) else {
        return Some(MigemoPattern::Plain(word.to_string()));
    };
    let regex = decode_reply(&dict.query(&bytes)?, encoding);
    (!regex.is_empty()).then_some(MigemoPattern::Regex(regex))
}

/// 開いた辞書と、その文字コード
pub(crate) struct MigemoSession {
    dict: Box<dyn MigemoDict>,
    encoding: DictEncoding,
}

impl MigemoSession {
    /// 語から探すパターンを作る(`migemo_pattern`)
    pub(crate) fn pattern(&self, word: &str) -> Option<MigemoPattern> {
        migemo_pattern(&*self.dict, self.encoding, word)
    }
}

/// 辞書を開けなかった理由の文
fn migemo_open_failure_text(error: MigemoOpenError) -> String {
    tr(match error {
        MigemoOpenError::PathChars => Id::MigemoPathChars,
        MigemoOpenError::CannotLoad => Id::MigemoCannotLoad,
    })
    .to_string()
}

/// MIGEMO の DLL と辞書を読み込んで開く。
/// DLL パス解決 → ロード → 辞書フォルダ解決 → 辞書ファイル探索 → 文字コード判定 → オープン → 演算子設定(戻り値は無視)の順。
/// 失敗時はエラー文言を返す。`loaded` はロード済み DLL のキャッシュ(同一パスは再読み込みしない)
pub(crate) fn open_migemo_session(
    libs: &dyn ExternalLibraries,
    exe_dir: &Path,
    dll_setting: &str,
    dict_setting: &str,
    loaded: &mut HashMap<PathBuf, Arc<dyn MigemoLibrary>>,
) -> Result<MigemoSession, String> {
    let dll = migemo_library_path(dll_setting, exe_dir);
    let lib = if let Some(lib) = loaded.get(&dll) {
        lib.clone()
    } else {
        let lib = libs
            .load_migemo(&dll)
            .map_err(|e| library_failure_text(&e, Id::ExtLibMigemoMissingFunctions))?;
        loaded.insert(dll, lib.clone());
        lib
    };
    let folder = migemo_dict_folder(dict_setting, exe_dir);
    let file = find_dict_file(&folder, &|p| p.is_file())
        .ok_or_else(|| tr(Id::MigemoDictNotFound).to_string())?;
    let cannot_load = || tr(Id::MigemoCannotLoad).to_string();
    // 文字コードは、辞書のファイルの全体(大きいときは頭の上限まで)を見て決める(頭が ASCII だけの辞書でも間違えないため)
    let mut content = Vec::new();
    std::fs::File::open(&file)
        .and_then(|f| f.take(MIGEMO_DICT_READ_BYTES).read_to_end(&mut content))
        .map_err(|_| cannot_load())?;
    let encoding = dict_encoding(&content);
    drop(content);
    let dict = lib.open(&file).map_err(migemo_open_failure_text)?;
    for (index, op) in MIGEMO_OPERATORS {
        // 戻り値は見ない(既定の演算子も、照合器が読める書き方のため)
        dict.set_operator(index, op);
    }
    Ok(MigemoSession { dict, encoding })
}

/// MIGEMO の状態
pub(crate) struct MigemoState {
    /// DLL ロード用インターフェース
    libs: Arc<dyn ExternalLibraries>,
    /// EXE フォルダ(取得できなければ空パスとし、DLL は見つからない扱い)
    exe_dir: PathBuf,
    /// 現在の設定文字列(DLL・辞書フォルダ)
    dll_setting: String,
    dict_setting: String,
    /// ロード済み DLL(パス → DLL)。解放せず、同一パスは再読み込みしない
    loaded: HashMap<PathBuf, Arc<dyn MigemoLibrary>>,
    /// 開いている辞書(未オープンまたは設定変更後は None)
    session: Option<MigemoSession>,
}

/// すべてのウィンドウで共有する MIGEMO の状態
pub(crate) type SharedMigemo = Rc<RefCell<MigemoState>>;

impl MigemoState {
    /// 共有の状態を作る
    pub(crate) fn shared(
        libs: Arc<dyn ExternalLibraries>,
        exe_dir: PathBuf,
        dll_setting: &str,
        dict_setting: &str,
    ) -> SharedMigemo {
        Rc::new(RefCell::new(Self {
            libs,
            exe_dir,
            dll_setting: dll_setting.to_string(),
            dict_setting: dict_setting.to_string(),
            loaded: HashMap::new(),
            session: None,
        }))
    }

    /// 設定文字列を変更する。DLL または辞書フォルダが変わったら開いている辞書を破棄し、次回使用時に再読み込みする
    pub(crate) fn set_settings(&mut self, dll_setting: &str, dict_setting: &str) {
        if self.dll_setting != dll_setting || self.dict_setting != dict_setting {
            self.dll_setting = dll_setting.to_string();
            self.dict_setting = dict_setting.to_string();
            self.session = None;
        }
    }

    /// 開いた辞書。開いていなければ、ここで読む(MIGEMO のインクリメンタルサーチを始めるとき)。
    /// 失敗は覚えない(次に使うときに、また読む)。読めたら、設定が変わるまで持つ。失敗は理由の文
    pub(crate) fn session(&mut self) -> Result<&MigemoSession, String> {
        if self.session.is_none() {
            let opened = open_migemo_session(
                &*self.libs,
                &self.exe_dir,
                &self.dll_setting,
                &self.dict_setting,
                &mut self.loaded,
            )?;
            self.session = Some(opened);
        }
        match &self.session {
            Some(session) => Ok(session),
            None => Err(tr(Id::MigemoCannotLoad).to_string()),
        }
    }
}

/// アウトラインのルールファイルの正規表現(正規表現ライブラリで作ったもの)
struct LibraryRuleRegex(LibraryRegex);

impl RuleRegex for LibraryRuleRegex {
    fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        let parts = self.0.captures_from(text, 0)?;
        Some(
            parts
                .into_iter()
                .map(|part| part.map(|r| (r.start, r.end)))
                .collect(),
        )
    }

    /// 正規表現ライブラリでは、名前を番号に引けない
    fn group_index(&self, _name: &str) -> Option<usize> {
        None
    }
}

/// ルールファイルの正規表現を、正規表現ライブラリで作る(`options` は、その行に効いている `;RegexOption=` の値で、
/// そのままライブラリに渡す)。作れなければ None
pub(crate) fn library_rule_regex(
    lib: &Arc<dyn RegexLibrary>,
    pattern: &str,
    options: &str,
) -> Option<Box<dyn RuleRegex>> {
    LibraryRegex::new(lib, pattern, options)
        .ok()
        .map(|re| Box::new(LibraryRuleRegex(re)) as Box<dyn RuleRegex>)
}

impl Win {
    /// 正規表現が入のときだけ、使う正規表現ライブラリを引く(切のときは、DLL を読まない。内蔵を使うときも None)
    pub(crate) fn regex_library_for(&self, regex: bool) -> Option<Arc<dyn RegexLibrary>> {
        regex_library_if(&self.regex_lib, regex)
    }
}

/// `regex_library_for` の、共有の状態を直接渡す形
pub(crate) fn regex_library_if(
    shared: &SharedRegexLibrary,
    regex: bool,
) -> Option<Arc<dyn RegexLibrary>> {
    if regex {
        shared.borrow_mut().current()
    } else {
        None
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/extlib/tests.rs"]
mod tests;
