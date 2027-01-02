//! 外部ヘルプ・外部 HTML ヘルプの UI 非依存ロジック: 使用するヘルプファイルと起動方法の決定、検索語抽出、
//! パス解決と `..` 検査。HTML ヘルプや関連付けの実際の起動はウィンドウ側(`assist_ui.rs`)が行う。

use std::path::{Component, Path, PathBuf};

use reppuu_platform::{HelpViewer, NativeWindow};

use crate::complete_ui::config_relative_path;

/// HTML ヘルプとして開くファイルの拡張子(大文字小文字は区別しない)
const HTML_HELP_EXTENSIONS: [&str; 3] = ["chm", "chi", "col"];

/// 2 つのコマンド
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HelpKind {
    /// 外部ヘルプ(Ctrl+F1)
    External,
    /// 外部 HTML ヘルプ(F1)
    Html,
}

/// ヘルプの設定 1 組(共通設定か、タイプ別設定)の値
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HelpSetting {
    /// 外部ヘルプのファイル(設定に書いたまま。前後の空白は除く)
    pub ext_help: String,
    /// 外部 HTML ヘルプのファイル(同)
    pub ext_html_help: String,
    /// ビューアを 1 つにするか
    pub html_single: bool,
}

/// 実際に何をするか
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HelpPlan {
    /// ファイルが設定されていない(相対パスで、設定のフォルダーが無いときも)
    NotSet,
    /// 設定のパスに `..` がある
    ParentRef,
    /// HTML ヘルプで開く(`single` はビューアを 1 つにするか)
    Html { file: PathBuf, single: bool },
    /// OS の関連付けで開く(語は渡さない)
    Associate { file: PathBuf },
}

/// パスに `..` の部分があるか(`a..b` のような名前の一部は、`..` ではない)
pub(crate) fn has_parent_ref(path: &str) -> bool {
    Path::new(path)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
}

/// ファイルの拡張子が HTML ヘルプ(chm・chi・col。大文字小文字は区別しない)か
pub(crate) fn is_html_help_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        HTML_HELP_EXTENSIONS
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

/// 使うファイルの設定(書いたまま)とビューアを 1 つにするか。タイプ別のファイルが空でなければタイプ別、
/// 空なら共通(ビューアを 1 つにするも、ファイルを使う側の値)。どちらも空なら None
fn pick_file<'a>(
    kind: HelpKind,
    type_setting: &'a HelpSetting,
    common: &'a HelpSetting,
) -> Option<(&'a str, bool)> {
    let file_of = |s: &'a HelpSetting| match kind {
        HelpKind::External => s.ext_help.trim(),
        HelpKind::Html => s.ext_html_help.trim(),
    };
    [type_setting, common]
        .into_iter()
        .map(|s| (file_of(s), s.html_single))
        .find(|(file, _)| !file.is_empty())
}

/// `kind` のコマンドで、何をするかを決める。`settings_dir` は設定のフォルダー(相対パスの基準)。
/// 外部 HTML ヘルプは、拡張子によらず HTML ヘルプで開く。外部ヘルプは、拡張子が chm・chi・col なら HTML ヘルプ、
/// それ以外は OS の関連付け
pub(crate) fn plan_help(
    kind: HelpKind,
    type_setting: &HelpSetting,
    common: &HelpSetting,
    settings_dir: Option<&Path>,
) -> HelpPlan {
    let Some((text, single)) = pick_file(kind, type_setting, common) else {
        return HelpPlan::NotSet;
    };
    if has_parent_ref(text) {
        return HelpPlan::ParentRef;
    }
    let Some(file) = config_relative_path(settings_dir, text) else {
        return HelpPlan::NotSet;
    };
    if kind == HelpKind::Html || is_html_help_file(&file) {
        HelpPlan::Html { file, single }
    } else {
        HelpPlan::Associate { file }
    }
}

/// HTML ヘルプのファイル `file` を、語 `word` があれば索引から引いて、無ければ目次で開く。開けたか
pub(crate) fn show_html_help(
    viewer: &dyn HelpViewer,
    owner: NativeWindow,
    file: &Path,
    word: Option<&str>,
    single: bool,
) -> bool {
    match word {
        Some(word) => viewer.lookup(owner, file, word, single),
        None => viewer.contents(owner, file, single),
    }
    .is_ok()
}

/// 引く語。選択があれば、選択の 1 行目(行の終わりの CR は除く。空なら None)、無ければキャレットの位置の単語
/// (空なら None)。None のときは、目次を開く
pub(crate) fn lookup_word(selection: &str, caret_word: &str) -> Option<String> {
    let word = if selection.is_empty() {
        caret_word
    } else {
        selection
            .split('\n')
            .next()
            .unwrap_or_default()
            .trim_end_matches('\r')
    };
    (!word.is_empty()).then(|| word.to_string())
}

#[cfg(test)]
#[path = "../../../test/app/unit/exthelp/tests.rs"]
mod tests;
