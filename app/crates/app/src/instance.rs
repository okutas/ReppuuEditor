//! 多重起動制御: 既に起動中のインスタンス(先発)があれば、後発プロセスは起動引数のファイル等を先発へ転送して
//! ウィンドウを出さずに終了する。先発が無ければ自身が先発として待ち受ける。
//!
//! - 転送の OS 依存部分(名前付きパイプ)は `platform` の `InstanceChannel`。ここは参加判定、
//!   電文のエンコード／デコード(OS 非依存の純粋関数)、エントリーポイント(`enter`)を担う。
//! - 電文は UTF-8 の行形式: 1 行目はヘッダー(識別子と版数)、2 行目以降は 1 行 1 依頼(タブ区切り。先頭フィールドが種別)。
//!   種別は `L`(起動指定。0〜1 行)・`F`(ファイル。複数行可)・`G`(Grep 開始。0〜1 行)・
//!   `P`(Grep パネル表示。0〜1 行)・`O`(アウトプットウィンドウ表示。0〜1 行。種別のみ)。
//!   指定が無ければ依頼行は無し(空の新規ウィンドウを開く)。
//!   受信側は単なるデータとして解析し、サイズ上限・形式・版数・絶対パスを検証して、不適合なら電文全体を破棄する
//!   (文字列をコマンドとして解釈しない)。
//! - 転送に失敗した場合(接続不可・別ユーザー・応答タイムアウト)は独立プロセスとして通常起動する。

use std::fmt::{Display, Write as _};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use reppuu_config::Location;
use reppuu_core::{CharCode, OpenMode};
use reppuu_platform::{Claim, INSTANCE_MESSAGE_MAX, InstanceListener};

use crate::args::Args;
use crate::grepargs::{GrepLaunch, GrepStartup, absolute_places};
use crate::recent::{RestoreTarget, start_target};
use crate::save::OpenRequest;
use crate::startup::{Delivery, ScrollOrigin, Startup, WindowGeometry};

/// 後発プロセスが先発プロセスの応答を待つタイムアウト上限
const SEND_TIMEOUT: Duration = Duration::from_secs(3);
/// 電文 1 行目(識別子と版数)
const HEADER: &str = "reppuu-open 2";
/// 行種別: 起動指定・ファイル・Grep 開始・Grep パネル表示・アウトプットウィンドウ表示
const KIND_LAUNCH: &str = "L";
const KIND_FILE: &str = "F";
const KIND_GREP: &str = "G";
const KIND_PANEL: &str = "P";
const KIND_OUTPUT: &str = "O";
/// 欄の区切り(行の欄は、種類のあとに、起動の指定ならグループ・幅・高さ・X・Y・タイプ、
/// ファイルなら文字コード・明示・ビューモード・行・桁・左端の桁・上端の行・パス、
/// Grep なら条件・置換後・対象ファイル・検索場所・文字コードの数・オプションの文字)
const FIELD_SEPARATOR: char = '\t';
/// 「指定なし」を表す欄
const NONE_FIELD: &str = "-";
/// 文字の欄で、値の前に付ける印(値が `-` のときと取り違えないため)
const TEXT_MARK: char = '=';
/// 受ける依頼(ファイル)の数の上限(上限を超えるものは、形が壊れたものとして捨てる)
const REQUESTS_MAX: usize = 256;

/// この起動における役割
pub(crate) enum Role {
    /// 先発インスタンスになった(リスナーを保持)
    First(Box<dyn InstanceListener>),
    /// 後発インスタンスとして先発へ転送成功(ウィンドウを出さずに終了する)
    Delivered,
    /// 先発が動作中かつ `-NOWIN` のため、転送せず終了する(ウィンドウを出さない)
    AlreadyRunning,
    /// 転送せず／できず、独立インスタンスとして起動する
    Independent,
}

/// 設定の置き場所から、パイプの名前に混ぜる文字列を作る(絶対パスを小文字にしたもの)
pub(crate) fn location_key(dir: &Path) -> String {
    let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    abs.to_string_lossy().to_lowercase()
}

/// 起動引数のファイルから、渡す(開く)依頼の並びを作る(書いた順)。`-R`・`--encoding`・`-TYPE` は全部に、
/// `-X`・`-Y`・`-VX`・`-VY` は 1 つ目だけに当てる。パスは、今のフォルダーで絶対パスにする
pub(crate) fn launch_requests(args: &Args) -> Vec<OpenRequest> {
    let mode = args.encoding.map_or(OpenMode::Auto, OpenMode::Code);
    let caret = start_target(args.start_col, args.start_line);
    let scroll = args.scroll_origin();
    args.path
        .iter()
        .chain(&args.more_paths)
        .enumerate()
        .map(|(i, path)| OpenRequest {
            path: std::path::absolute(path).unwrap_or_else(|_| path.clone()),
            mode,
            explicit: args.encoding.is_some(),
            view: args.view.then_some(true),
            caret: if i == 0 { caret } else { None },
            scroll: if i == 0 { scroll } else { None },
            type_ext: args.startup.type_ext.clone(),
        })
        .collect()
}

/// 起動引数から、渡す依頼の中身を作る。ファイルのパスと Grep の検索場所は、今のフォルダー `cwd` で絶対パスにする
/// (受ける側の今のフォルダーは違うため)。Grep を始める(`-GREPMODE`)ときは、ファイルは開かない。
/// パネルを開く(`-GREPDLG`)ときは、`-GREPMODE` があっても Grep は始めない
pub(crate) fn delivery_from_args(args: &Args, cwd: Option<&Path>) -> Delivery {
    let mut launch = args.grep_launch.clone();
    if let (Some(base), Some(folder)) = (cwd, launch.folder.as_mut()) {
        *folder = absolute_places(folder, base);
    }
    let (grep, panel) = match args.grep_startup() {
        GrepStartup::None => (None, None),
        GrepStartup::Start => (Some(launch), None),
        GrepStartup::Panel => (None, Some(launch)),
    };
    // Grep を始めるとき・アウトプットを出すときは、ファイルは開かない
    let requests = if grep.is_some() || args.debug_mode {
        Vec::new()
    } else {
        launch_requests(args)
    };
    Delivery {
        startup: args.startup.clone(),
        requests,
        grep,
        panel,
        output: args.debug_mode,
    }
}

/// 数の欄(無しは `-`)
fn number_field<T: Display>(value: Option<T>) -> String {
    value.map_or_else(|| NONE_FIELD.to_string(), |v| v.to_string())
}

/// 文字の欄(無しは `-`、有りは `=` に続けて値。値に制御文字(タブ・改行を含む)があるときはエラー)
fn text_field(value: Option<&str>) -> Result<String, String> {
    match value {
        None => Ok(NONE_FIELD.to_string()),
        Some(v) if v.chars().any(char::is_control) => Err("値に制御文字がある".to_string()),
        Some(v) => Ok(format!("{TEXT_MARK}{v}")),
    }
}

/// ファイルの依頼の行
fn file_line(r: &OpenRequest) -> Result<String, String> {
    let path = r.path.to_str().ok_or("パスが UTF-8 にならない")?;
    if path.chars().any(char::is_control) {
        return Err("パスに制御文字がある".to_string());
    }
    let mode = match r.mode {
        OpenMode::Auto => NONE_FIELD.to_string(),
        OpenMode::Code(c) => c.status_name().to_string(),
    };
    let view = match r.view {
        None => NONE_FIELD,
        Some(true) => "1",
        Some(false) => "0",
    };
    let (line, col) = match r.caret {
        Some(t) => (number_field(Some(t.line)), number_field(Some(t.col))),
        None => (NONE_FIELD.to_string(), NONE_FIELD.to_string()),
    };
    let (left, top) = match r.scroll {
        Some(s) => (number_field(s.left_col), number_field(s.top_line)),
        None => (NONE_FIELD.to_string(), NONE_FIELD.to_string()),
    };
    Ok(format!(
        "{KIND_FILE}\t{mode}\t{}\t{view}\t{line}\t{col}\t{left}\t{top}\t{path}\n",
        u8::from(r.explicit)
    ))
}

/// Grep の依頼の行(`kind` は `G` か `P`)
fn grep_line(kind: &str, g: &GrepLaunch) -> Result<String, String> {
    let options = g.options.as_deref().unwrap_or_default();
    if options.chars().any(char::is_control) {
        return Err("値に制御文字がある".to_string());
    }
    Ok(format!(
        "{kind}\t{}\t{}\t{}\t{}\t{}\t{options}\n",
        text_field(g.key.as_deref())?,
        text_field(g.replace.as_deref())?,
        text_field(g.files.as_deref())?,
        text_field(g.folder.as_deref())?,
        number_field(g.code),
    ))
}

/// 渡す中身にする。値にタブ・改行・制御文字がある・パスが UTF-8 にならない・中身が上限を超えるときはエラー(理由つき)
pub(crate) fn encode_message(delivery: &Delivery) -> Result<Vec<u8>, String> {
    let mut out = String::from(HEADER);
    out.push('\n');
    let s = &delivery.startup;
    if !s.is_empty() {
        let _ = writeln!(
            out,
            "{KIND_LAUNCH}\t{}\t{}\t{}\t{}\t{}\t{}",
            number_field(s.group),
            number_field(s.geometry.width),
            number_field(s.geometry.height),
            number_field(s.geometry.x),
            number_field(s.geometry.y),
            text_field(s.type_ext.as_deref())?,
        );
    }
    for r in &delivery.requests {
        out.push_str(&file_line(r)?);
    }
    if let Some(g) = &delivery.grep {
        out.push_str(&grep_line(KIND_GREP, g)?);
    }
    if let Some(p) = &delivery.panel {
        out.push_str(&grep_line(KIND_PANEL, p)?);
    }
    if delivery.output {
        out.push_str(KIND_OUTPUT);
        out.push('\n');
    }
    if out.len() > INSTANCE_MESSAGE_MAX {
        return Err("渡す中身が大きすぎる".to_string());
    }
    Ok(out.into_bytes())
}

/// 数の欄を読む(無しは None)。数でなければ Err
fn parse_number_field<T: FromStr>(field: &str) -> Result<Option<T>, ()> {
    if field == NONE_FIELD {
        Ok(None)
    } else {
        field.parse().map(Some).map_err(|_| ())
    }
}

/// 文字の欄を読む(無しは None、`=` に続く値は Some)。どちらでもなければ Err
fn parse_text_field(field: &str) -> Result<Option<String>, ()> {
    if field == NONE_FIELD {
        Ok(None)
    } else {
        field
            .strip_prefix(TEXT_MARK)
            .map(|v| Some(v.to_string()))
            .ok_or(())
    }
}

/// 受信電文をデコードする。サイズ上限超過・不正 UTF-8・ヘッダー／版数不一致・未知種別・フィールド数不一致・
/// 数値変換失敗・ファイル行上限超過・`L`/`G`/`P`/`O` の重複・`O` への余剰フィールド・相対パス、
/// のいずれかに該当した場合は全体を破棄する(理由付きエラー)。版 1 の電文も破棄する(同一 EXE 同士で通信するため)
pub(crate) fn decode_message(bytes: &[u8]) -> Result<Delivery, String> {
    if bytes.len() > INSTANCE_MESSAGE_MAX {
        return Err("中身が大きすぎる".to_string());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "UTF-8 でない".to_string())?;
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err("印か版が違う".to_string());
    }
    let mut delivery = Delivery::default();
    let (mut launch_seen, mut grep_seen, mut panel_seen) = (false, false, false);
    let mut output_seen = false;
    for line in lines.filter(|l| !l.is_empty()) {
        let bad = || format!("形が壊れている: {line:.40}");
        let fields: Vec<&str> = line.split(FIELD_SEPARATOR).collect();
        match fields[0] {
            KIND_LAUNCH if !launch_seen => {
                launch_seen = true;
                delivery.startup = decode_launch(&fields).map_err(|()| bad())?;
            }
            KIND_FILE => {
                if delivery.requests.len() >= REQUESTS_MAX {
                    return Err("依頼が多すぎる".to_string());
                }
                delivery.requests.push(decode_request(&fields, &bad)?);
            }
            KIND_GREP if !grep_seen => {
                grep_seen = true;
                delivery.grep = Some(decode_grep(&fields).map_err(|()| bad())?);
            }
            KIND_PANEL if !panel_seen => {
                panel_seen = true;
                delivery.panel = Some(decode_grep(&fields).map_err(|()| bad())?);
            }
            KIND_OUTPUT if !output_seen && fields.len() == 1 => {
                output_seen = true;
                delivery.output = true;
            }
            _ => return Err(bad()),
        }
    }
    // 一時適用するタイプ(`-TYPE`)は、開くすべてのファイルに当てる
    for request in &mut delivery.requests {
        request.type_ext.clone_from(&delivery.startup.type_ext);
    }
    Ok(delivery)
}

/// 画素の欄(外側の幅・高さ)を読む(無しは None。0 は誤り)
fn parse_pixels_field(field: &str) -> Result<Option<u32>, ()> {
    match parse_number_field::<u32>(field)? {
        Some(0) => Err(()),
        value => Ok(value),
    }
}

/// 起動の指定の行(`L`)を読む
fn decode_launch(fields: &[&str]) -> Result<Startup, ()> {
    let [_, group, width, height, x, y, type_ext] = fields[..] else {
        return Err(());
    };
    Ok(Startup {
        group: parse_number_field(group)?,
        geometry: WindowGeometry {
            width: parse_pixels_field(width)?,
            height: parse_pixels_field(height)?,
            x: parse_number_field(x)?,
            y: parse_number_field(y)?,
        },
        type_ext: parse_text_field(type_ext)?,
    })
}

/// Grep の行(`G`・`P`)を読む
fn decode_grep(fields: &[&str]) -> Result<GrepLaunch, ()> {
    let [_, key, replace, files, folder, code, options] = fields[..] else {
        return Err(());
    };
    Ok(GrepLaunch {
        key: parse_text_field(key)?,
        replace: parse_text_field(replace)?,
        files: parse_text_field(files)?,
        folder: parse_text_field(folder)?,
        code: parse_number_field(code)?,
        options: (!options.is_empty()).then(|| options.to_string()),
    })
}

/// ファイルの依頼の行(`F`)を読む。`bad` は形が壊れているときの理由の文
fn decode_request(fields: &[&str], bad: &dyn Fn() -> String) -> Result<OpenRequest, String> {
    let [_, mode, explicit, view, line_no, col, left, top, path] = fields[..] else {
        return Err(bad());
    };
    let mode = match mode {
        NONE_FIELD => OpenMode::Auto,
        name => OpenMode::Code(CharCode::from_name(name).ok_or_else(bad)?),
    };
    let explicit = match explicit {
        "0" => false,
        "1" => true,
        _ => return Err(bad()),
    };
    let view = match view {
        NONE_FIELD => None,
        "1" => Some(true),
        "0" => Some(false),
        _ => return Err(bad()),
    };
    let caret = match (line_no, col) {
        (NONE_FIELD, NONE_FIELD) => None,
        (l, c) => Some(RestoreTarget {
            line: l.parse().map_err(|_| bad())?,
            col: c.parse().map_err(|_| bad())?,
            top_line: None,
        }),
    };
    let scroll = match (left, top) {
        (NONE_FIELD, NONE_FIELD) => None,
        (l, t) => Some(ScrollOrigin {
            left_col: parse_number_field(l).map_err(|()| bad())?,
            top_line: parse_number_field(t).map_err(|()| bad())?,
        }),
    };
    let path = PathBuf::from(path);
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return Err("パスが絶対パスでない".to_string());
    }
    Ok(OpenRequest {
        path,
        mode,
        explicit,
        view,
        caret,
        scroll,
        // 一時適用するタイプは、起動の指定(`L`)のもの(`decode_message` が全部のファイルに入れる)
        type_ext: None,
    })
}

/// 起動時の多重起動チェック入り口: 転送・待ち受け・独立起動のどれで進むか判定する(ウィンドウやイベントループ生成前に呼ぶ)。
/// 転送成功時は `Role::Delivered`(呼び出し側はウィンドウを出さず終了する)。
/// `location` は起動時に 1 度だけ決定した設定配置先(プロファイル適用済み)。通信相手はこの値で分離される
pub(crate) fn enter(args: &Args, location: Option<&Location>) -> Role {
    let Some(location) = location else {
        return Role::Independent;
    };
    let channel = reppuu_platform_win::create_instance_channel();
    let Ok(name) = channel.pipe_name(&location_key(location.dir())) else {
        return Role::Independent;
    };
    match channel.claim(&name) {
        Ok(Claim::First(listener)) => Role::First(listener),
        // `-NOWIN`: 先の烈風がいれば、何もせずに終わる(起動引数も渡さない)
        Ok(Claim::Taken) if args.no_window => Role::AlreadyRunning,
        Ok(Claim::Taken) => {
            let cwd = std::env::current_dir().ok();
            let delivery = delivery_from_args(args, cwd.as_deref());
            let Ok(payload) = encode_message(&delivery) else {
                return Role::Independent;
            };
            match channel.send(&name, &payload, SEND_TIMEOUT) {
                Ok(()) => Role::Delivered,
                Err(_) => Role::Independent,
            }
        }
        Err(_) => Role::Independent,
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/instance/tests.rs"]
mod tests;
