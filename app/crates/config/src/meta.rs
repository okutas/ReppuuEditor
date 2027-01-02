//! メタ文字列(`%名前%`)の展開。OS に依存しない純粋関数で、値の解決先は `MetaEnv`。

use reppuu_platform::MetaEnv;

/// 別名と、それが指すシェルフォルダー名
const ALIASES: [(&str, &str); 9] = [
    ("MyDoc", "Personal"),
    ("MyPict", "My Pictures"),
    ("MyMusic", "My Music"),
    ("MyVideo", "Video"),
    ("ComDoc", "Common Documents"),
    ("ComPict", "CommonPictures"),
    ("ComMusic", "CommonMusic"),
    ("ComVideo", "CommonVideo"),
    ("ComDesktop", "Common Desktop"),
];

/// 実行ファイルフォルダー・設定ファイルフォルダーのメタ名
const APP_DIR_NAME: &str = "REPPUU";
const DATA_DIR_NAME: &str = "REPPUUDATA";

/// `%名前%` を対応する値に展開する。検索順は `%%`(`%` 1 文字)、実行ファイルフォルダー、
/// 設定ファイルフォルダー、シェルフォルダー(別名含む)、環境変数。名前の大文字小文字は区別しない。
/// 見つからない `%名前%` や閉じていない `%` はそのまま残す
pub fn expand_meta(text: &str, env: &dyn MetaEnv) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        if name.is_empty() {
            out.push('%');
        } else if let Some(value) = resolve(name, env) {
            out.push_str(&value);
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn resolve(name: &str, env: &dyn MetaEnv) -> Option<String> {
    if name.eq_ignore_ascii_case(APP_DIR_NAME) {
        return env.app_dir();
    }
    if name.eq_ignore_ascii_case(DATA_DIR_NAME) {
        return env.data_dir();
    }
    let shell = ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(name))
        .map_or(name, |(_, real)| real);
    env.shell_folder(shell).or_else(|| env.env_var(name))
}

#[cfg(test)]
#[path = "../../../test/config/unit/meta/tests.rs"]
mod tests;
