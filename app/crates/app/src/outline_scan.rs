//! アウトライン解析方式の指定とバックグラウンドスレッドでの実行。
//!
//! 言語ごとの方式では、本文を先頭から論理行(CR・LF・CRLF)ごとに `OutlineScanner` へ渡して項目を収集する。
//! 64KB を超える行は 64KB 以下のチャンクに分割して渡す。ルールファイルは解析のたびにここで読み込む。

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reppuu_config::{Id, tr, trf};
use reppuu_core::{
    Heading, OUTLINE_MAX_HEADINGS, Outline, TextBuffer, collect_outline, find_eol_with,
    heading_text, read_chunks,
};
use reppuu_platform::RegexLibrary;
use reppuu_syntax::{OutlineMethod, OutlineScanner, RuleSet, ScanOptions, TypeDef, TypeTable};

use crate::extlib::library_rule_regex;

/// 行を `OutlineScanner` へ渡す 1 回あたりの最大長(バイト)
const PIECE_MAX_BYTES: usize = 64 * 1024;
/// ルールファイルの読み込み上限サイズ(バイト)
const RULE_FILE_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// ルールファイルの参照先
#[derive(Clone, Debug)]
pub(crate) enum RuleSource {
    /// 指定なし
    Unset,
    /// 読み込むファイルパス
    Path(PathBuf),
    /// 解決できない相対パス(設定フォルダがない場合)。指定どおりの文字列
    Unresolved(String),
}

/// 解析方式。UI スレッドで決定してバックグラウンドスレッドへ渡す。`title` はウィンドウタイトル
#[derive(Clone, Debug)]
pub(crate) enum OutlineSpec {
    /// テキストの見出し(共通設定の記号・番号)
    Text {
        marks: String,
        numbered: bool,
        title: String,
    },
    /// 言語ごとの方式
    Method {
        method: OutlineMethod,
        def: Box<TypeDef>,
        types: Arc<TypeTable>,
        c_only: bool,
        title: String,
    },
    /// ルールファイル。`library` は正規表現ライブラリ(指定があればルールファイルの正規表現生成に使用。
    /// 解析開始時に UI スレッドで設定する)
    Rule {
        source: RuleSource,
        title: String,
        library: Option<Arc<dyn RegexLibrary>>,
    },
}

/// 解析方式を決める入力データ
pub(crate) struct SpecInput<'a> {
    /// 現在の文書タイプ(表に無ければ None)
    pub def: Option<&'a TypeDef>,
    pub types: &'a Arc<TypeTable>,
    /// 共通設定の見出し記号・番号設定
    pub marks: &'a str,
    pub numbered: bool,
    /// 文書パスの拡張子が `c` か
    pub is_c: bool,
    /// 設定フォルダ(設定を使用しない場合は None)
    pub config_dir: Option<&'a Path>,
    /// 方式に応じたウィンドウタイトル
    pub title: String,
}

/// タイプの `outline` から解析方式を決定する。`text` および未知の値はテキスト見出し扱い
pub(crate) fn choose_spec(input: &SpecInput) -> OutlineSpec {
    let text = || OutlineSpec::Text {
        marks: input.marks.to_string(),
        numbered: input.numbered,
        title: input.title.clone(),
    };
    let Some(def) = input.def else {
        return text();
    };
    match OutlineMethod::from_name(&def.outline) {
        None => text(),
        Some(OutlineMethod::Rule) => OutlineSpec::Rule {
            source: rule_source(def.outline_rule_file.as_deref(), input.config_dir),
            title: input.title.clone(),
            library: None,
        },
        Some(method) => OutlineSpec::Method {
            method,
            def: Box::new(def.clone()),
            types: input.types.clone(),
            c_only: input.is_c,
            title: input.title.clone(),
        },
    }
}

/// ルールファイルの参照先を解決する。相対パスは設定フォルダ基準
pub(crate) fn rule_source(rule_file: Option<&str>, config_dir: Option<&Path>) -> RuleSource {
    let Some(text) = rule_file.filter(|t| !t.is_empty()) else {
        return RuleSource::Unset;
    };
    let path = PathBuf::from(text);
    if path.is_absolute() {
        return RuleSource::Path(path);
    }
    match config_dir {
        Some(dir) => RuleSource::Path(dir.join(path)),
        None => RuleSource::Unresolved(text.to_string()),
    }
}

/// 解析の結果
#[derive(Debug)]
pub(crate) enum Analysis {
    /// 見出しツリーとウィンドウタイトル
    Tree { outline: Outline, title: String },
    /// ツリー化できなかった際の通知文(ウィンドウに表示)
    Notice(String),
}

/// 解析を実行する。キャンセルフラグ `cancel` が立っていたら None
pub(crate) fn analyze(
    buf: &TextBuffer,
    spec: OutlineSpec,
    cancel: &AtomicBool,
) -> Option<Analysis> {
    let options = ScanOptions {
        max_items: OUTLINE_MAX_HEADINGS,
        c_only: false,
    };
    match spec {
        OutlineSpec::Text {
            marks,
            numbered,
            title,
        } => collect_outline(buf, &marks, numbered, cancel)
            .map(|outline| Analysis::Tree { outline, title }),
        OutlineSpec::Method {
            method,
            def,
            types,
            c_only,
            title,
        } => {
            let scanner =
                OutlineScanner::new(method, &def, &types, &ScanOptions { c_only, ..options });
            scan_buffer(buf, scanner, cancel).map(|outline| Analysis::Tree { outline, title })
        }
        OutlineSpec::Rule {
            source,
            title,
            library,
        } => match load_rules(&source, library.as_ref()) {
            Ok(rules) => {
                let title = rules.title().map_or(title, str::to_string);
                let scanner = OutlineScanner::for_rules(rules, &options);
                scan_buffer(buf, scanner, cancel).map(|outline| Analysis::Tree { outline, title })
            }
            Err(message) => Some(Analysis::Notice(message)),
        },
    }
}

/// ルールファイルを読み込む。正規表現ライブラリがあればそれを用いて正規表現を構築する(`;RegexOption=` の値をそのまま渡し、
/// 構築できない行はスキップする)。読み込み失敗時はウィンドウに表示する通知文を返す
fn load_rules(
    source: &RuleSource,
    library: Option<&Arc<dyn RegexLibrary>>,
) -> Result<RuleSet, String> {
    let unreadable = |path: &str| trf(Id::OutlineRuleUnreadable, &[path]);
    match source {
        RuleSource::Unset => Err(tr(Id::OutlineRuleNone).to_string()),
        RuleSource::Unresolved(path) => Err(unreadable(path)),
        RuleSource::Path(path) => read_rule_text(path)
            .map(|text| match library {
                Some(lib) => {
                    // 正規表現生成クロージャは 'static が必要なため DLL を所有させる
                    let lib = lib.clone();
                    RuleSet::parse_with(&text, &move |pattern, options| {
                        library_rule_regex(&lib, pattern, options)
                    })
                }
                None => RuleSet::parse(&text),
            })
            .ok_or_else(|| unreadable(&path.display().to_string())),
    }
}

/// ファイルを開くときと同じ自動文字コード判定で読み込んだ文字列を返す
fn read_rule_text(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?.take(RULE_FILE_MAX_BYTES);
    let mut text = String::new();
    read_chunks(
        file,
        |_| {},
        |chunk, _| {
            text.push_str(chunk.as_str());
            true
        },
    )
    .ok()?;
    Some(text)
}

/// 行を `OutlineScanner` へ供給するヘルパー
struct Feeder {
    scanner: OutlineScanner,
    line: usize,
    /// 現在の行の `begin_line` を呼び済みか
    started: bool,
}

impl Feeder {
    /// 現在の行の一部を渡す(長い場合は UTF-8 文字境界で分割して渡す)
    fn feed(&mut self, mut text: &str) {
        self.start();
        while !text.is_empty() {
            let mut end = text.len().min(PIECE_MAX_BYTES);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let (piece, rest) = text.split_at(end);
            self.scanner.piece(piece);
            text = rest;
        }
    }

    fn start(&mut self) {
        if !self.started {
            self.scanner.begin_line(self.line);
            self.started = true;
        }
    }

    /// 現在の行を終了し、次の行へ進む
    fn end_line(&mut self) {
        self.start();
        self.scanner.end_line();
        self.line += 1;
        self.started = false;
    }
}

/// 本文 `buf` を先頭から `scanner` へ渡し、見出しツリーを構築する。チャンクごとに `cancel` を確認し、中止されたら None
fn scan_buffer(buf: &TextBuffer, scanner: OutlineScanner, cancel: &AtomicBool) -> Option<Outline> {
    let mut feeder = Feeder {
        scanner,
        line: 0,
        started: false,
    };
    // 行区切りは本文の指定(改行として扱う範囲)に従う
    let eol_mode = buf.eol_mode();
    // チャンク境界をまたぐ行の未送信部分
    let mut carry = String::new();
    for ci in 0..buf.chunk_count() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Some(text) = buf.chunk_str(ci) else {
            break;
        };
        let bytes = text.as_bytes();
        let mut off = 0;
        while off < bytes.len() {
            if let Some((p, n)) = find_eol_with(&bytes[off..], eol_mode) {
                let part = &text[off..off + p];
                if carry.is_empty() {
                    feeder.feed(part);
                } else {
                    carry.push_str(part);
                    feeder.feed(&carry);
                    carry.clear();
                }
                feeder.end_line();
                off += p + n;
            } else {
                // 行の続きが次のチャンクにある。長い行は溜め込まずに先行して渡す
                carry.push_str(&text[off..]);
                if carry.len() >= PIECE_MAX_BYTES {
                    feeder.feed(&carry);
                    carry.clear();
                }
                break;
            }
        }
    }
    // 最終行(改行で終わっていない場合)
    if !carry.is_empty() || feeder.started {
        feeder.feed(&carry);
        feeder.end_line();
    }
    let items = feeder.scanner.finish();
    Some(Outline {
        headings: items
            .items
            .into_iter()
            .map(|item| Heading {
                line: item.line,
                depth: item.depth,
                text: heading_text(&item.text),
            })
            .collect(),
        more: items.more,
    })
}

#[cfg(test)]
#[path = "../../../test/app/unit/outline_scan/tests.rs"]
mod tests;
