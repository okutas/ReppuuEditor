//! 保存時のバックアップ: ファイル名の生成・保存先決定(OS 非依存の純粋関数)と、元ファイルのコピー処理。
//!
//! 名前は `backup_path` が、形(`BackupKind`)・元のパス・保存先・日時から決める。日時は呼び出し側が現地時刻にして渡す。
//! 不正な名前(使えない文字、長すぎる、元ファイルと同じ)は `BackupNameError` で返す。
//! コピー処理(`write_backup`)は、保存先と同じフォルダーの一時ファイルへ書き終えてから本来のファイル名にリネームする。
//! 途中で中止・失敗した場合は一時ファイルを削除するため、不完全なバックアップは残らない。

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reppuu_platform::{FileStore, LocalTime};

/// 連番のバックアップの世代数の範囲
pub const GENERATIONS_MIN: u32 = 1;
pub const GENERATIONS_MAX: u32 = 99;
/// コピー時の読み書き単位(バイト)。単位ごとに中止フラグと進捗を確認する
const COPY_UNIT: usize = 1 << 20;
/// 名前の 1 つの部分の長さの上限(UTF-16 の単位)
const NAME_PART_MAX: usize = 255;
/// 使えない名前(拡張子の前の部分)
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// バックアップの名前の付け方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupKind {
    /// 拡張子を `.bak` に替える
    Bak,
    /// 拡張子を `.b00`〜 に替える(`.b00` が新しい)
    Numbered,
    /// ファイル名の後ろに日付・時刻を付ける
    Date,
    /// 詳細の書式
    Format,
}

/// 日付・時刻の基準
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateBase {
    /// 保存したとき
    Save,
    /// 前回の更新日時(保存の前のファイルの最終更新日時)
    Modified,
}

/// 日付・時刻のうち、名前に付ける項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateParts {
    pub year: bool,
    pub month: bool,
    pub day: bool,
    pub hour: bool,
    pub minute: bool,
    pub second: bool,
}

impl DateParts {
    /// 年月日
    pub const DEFAULT: Self = Self {
        year: true,
        month: true,
        day: true,
        hour: false,
        minute: false,
        second: false,
    };

    /// `Y` `M` `D` `h` `m` `s` を並べた文字から作る(ほかの字は無視。1 つも無ければ年月日)
    pub fn parse(spec: &str) -> Self {
        let mut p = Self {
            year: false,
            month: false,
            day: false,
            hour: false,
            minute: false,
            second: false,
        };
        for c in spec.chars() {
            match c {
                'Y' => p.year = true,
                'M' => p.month = true,
                'D' => p.day = true,
                'h' => p.hour = true,
                'm' => p.minute = true,
                's' => p.second = true,
                _ => {}
            }
        }
        if p.year || p.month || p.day || p.hour || p.minute || p.second {
            p
        } else {
            Self::DEFAULT
        }
    }

    /// 年・月・日・時・分・秒の順に、選んだ項目だけを区切りなしでつなぐ(年は 4 桁、ほかは 2 桁)
    pub fn render(&self, t: &LocalTime) -> String {
        let mut out = String::new();
        if self.year {
            let _ = write!(out, "{:04}", t.year);
        }
        for (on, v) in [
            (self.month, t.month),
            (self.day, t.day),
            (self.hour, t.hour),
            (self.minute, t.minute),
            (self.second, t.second),
        ] {
            if on {
                let _ = write!(out, "{v:02}");
            }
        }
        out
    }
}

/// 保存時のバックアップの指示(設定から作る)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupOptions {
    pub kind: BackupKind,
    /// `Bak` のとき、元の拡張子を残す(`readme.txt.bak`)
    pub retain_extension: bool,
    /// `Numbered` のときの世代数(`GENERATIONS_MIN`〜`GENERATIONS_MAX`)
    pub generations: u32,
    pub date_base: DateBase,
    pub date_parts: DateParts,
    /// `Format` のときの書式
    pub format: String,
    /// バックアップを作るフォルダー(None なら元のファイルと同じフォルダー)
    pub folder: Option<PathBuf>,
    /// `folder` を、元のファイルがリムーバブルのドライブにあるときだけ使う
    pub folder_removable_only: bool,
    /// 作ったバックアップをごみ箱へ送る
    pub recycle: bool,
    /// コピー前に確認する
    pub confirm: bool,
}

/// バックアップの名前が正しくない。原因の文を持つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupNameError(pub String);

impl std::fmt::Display for BackupNameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// バックアップを置くフォルダー。既定は元のファイルと同じフォルダー。`folder` があればそこ
/// (相対パスは元のファイルのフォルダーから)。`folder_removable_only` のときは、`removable`
/// (元のファイルがリムーバブルのドライブにある)ときだけ
pub fn backup_folder(source: &Path, opts: &BackupOptions, removable: bool) -> PathBuf {
    let own = match source.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    match &opts.folder {
        Some(f) if !opts.folder_removable_only || removable => {
            if f.is_absolute() {
                f.clone()
            } else {
                own.join(f)
            }
        }
        _ => own,
    }
}

/// バックアップのパス(保存先 `folder` を含む)。`time` は現地時刻
pub fn backup_path(
    source: &Path,
    folder: &Path,
    opts: &BackupOptions,
    time: &LocalTime,
) -> Result<PathBuf, BackupNameError> {
    let bad = |what: &str| BackupNameError(what.to_string());
    let file_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| bad("元のファイルの名前が無い"))?;
    let stem = source
        .file_stem()
        .map_or_else(|| file_name.clone(), |s| s.to_string_lossy().into_owned());
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .filter(|e| !e.is_empty());
    let name = match opts.kind {
        BackupKind::Bak if opts.retain_extension => format!("{file_name}.bak"),
        BackupKind::Bak => format!("{stem}.bak"),
        BackupKind::Numbered => format!("{stem}.b00"),
        BackupKind::Date => {
            let d = opts.date_parts.render(time);
            match &ext {
                Some(e) => format!("{stem}_{d}.{e}"),
                None => format!("{stem}_{d}"),
            }
        }
        BackupKind::Format => {
            let expanded = expand_format(&opts.format, source, &stem, ext.as_deref(), time)?;
            if expanded.trim().is_empty() {
                return Err(bad("書式から作った名前が空"));
            }
            expanded
        }
    };
    let relative = PathBuf::from(&name);
    check_name(&relative)?;
    Ok(normalize(&folder.join(&relative)))
}

/// 書式の展開。`$0` ファイル名(拡張子なし)、`$1`〜`$9` 1〜9 個上のフォルダーの名前(無ければ空)、
/// `*` 拡張子(ドットなし。拡張子が無ければ直前のドットも削除する)、`%Y` `%y` `%m` `%d` `%H` `%M` `%S` 日時、`%%` は `%`
fn expand_format(
    format: &str,
    source: &Path,
    stem: &str,
    ext: Option<&str>,
    t: &LocalTime,
) -> Result<String, BackupNameError> {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' => match chars.peek().copied().and_then(|d| d.to_digit(10)) {
                Some(0) => {
                    chars.next();
                    out.push_str(stem);
                }
                Some(n) => {
                    chars.next();
                    out.push_str(&ancestor_name(source, n as usize));
                }
                None => out.push('$'),
            },
            '*' => match ext {
                Some(e) => out.push_str(e),
                None => {
                    if out.ends_with('.') {
                        out.pop();
                    }
                }
            },
            '%' => {
                let Some(k) = chars.next() else {
                    return Err(BackupNameError("書式の最後の「%」の後ろが無い".into()));
                };
                match k {
                    'Y' => {
                        let _ = write!(out, "{:04}", t.year);
                    }
                    'y' => {
                        let _ = write!(out, "{:02}", t.year.rem_euclid(100));
                    }
                    'm' => {
                        let _ = write!(out, "{:02}", t.month);
                    }
                    'd' => {
                        let _ = write!(out, "{:02}", t.day);
                    }
                    'H' => {
                        let _ = write!(out, "{:02}", t.hour);
                    }
                    'M' => {
                        let _ = write!(out, "{:02}", t.minute);
                    }
                    'S' => {
                        let _ = write!(out, "{:02}", t.second);
                    }
                    '%' => out.push('%'),
                    other => {
                        return Err(BackupNameError(format!("書式の「%{other}」は使えない")));
                    }
                }
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// 元のファイルの `level` 個上のフォルダーの名前(1 が、ファイルのあるフォルダー)。無ければ空
fn ancestor_name(source: &Path, level: usize) -> String {
    source
        .ancestors()
        .nth(level)
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 名前(書式から作った相対パスか絶対パス)の各部分が、ファイル名として使えるか
fn check_name(path: &Path) -> Result<(), BackupNameError> {
    let mut last_is_name = false;
    for comp in path.components() {
        last_is_name = false;
        match comp {
            Component::Normal(os) => {
                last_is_name = true;
                let part = os.to_string_lossy();
                if part
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
                {
                    return Err(BackupNameError(format!("名前に使えない文字がある: {part}")));
                }
                if part.ends_with(' ') || part.ends_with('.') {
                    return Err(BackupNameError(format!(
                        "名前の最後が空白かドットになっている: {part}"
                    )));
                }
                if part.encode_utf16().count() > NAME_PART_MAX {
                    return Err(BackupNameError(format!("名前が長すぎる: {part}")));
                }
                let base = part.split('.').next().unwrap_or("").to_ascii_uppercase();
                if RESERVED_NAMES.contains(&base.as_str()) {
                    return Err(BackupNameError(format!("名前に使えない語: {part}")));
                }
            }
            Component::ParentDir
            | Component::CurDir
            | Component::Prefix(_)
            | Component::RootDir => {}
        }
    }
    if last_is_name {
        Ok(())
    } else {
        Err(BackupNameError("ファイルの名前になっていない".into()))
    }
}

/// `.` と `..` を字面で畳む(ファイルシステムには触れない)
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

/// 連番のバックアップの `index` 番目(0 が新しい)のパス。`newest` は `.b00` のパス
pub fn generation_path(newest: &Path, index: u32) -> PathBuf {
    newest.with_extension(format!("b{index:02}"))
}

/// 同じ場所とみなせるか(大文字小文字を区別しない)
fn same_name(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// 立てたバックアップの計画
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupPlan {
    /// 元のファイル(リンクを解決した実体)
    pub source: PathBuf,
    /// バックアップのパス(連番なら、新しい `.b00` のパス)
    pub path: PathBuf,
    /// 連番の世代数(連番でなければ None)
    pub generations: Option<u32>,
    /// 元ファイルのサイズ(進捗表示用)
    pub source_len: u64,
    /// 作ったあと、ごみ箱へ送る
    pub recycle: bool,
}

/// バックアップ計画を作成する。保存先はリムーバブル判定、日時は `store` の現地時刻変換で決める。
/// `previous_modified` は保存前のファイルの最終更新日時、`now` は現在時刻
pub fn plan_backup(
    store: &dyn FileStore,
    opts: &BackupOptions,
    source: &Path,
    previous_modified: Option<SystemTime>,
    now: SystemTime,
) -> Result<BackupPlan, BackupNameError> {
    let removable =
        opts.folder.is_some() && opts.folder_removable_only && store.is_removable(source);
    let folder = backup_folder(source, opts, removable);
    let based = match opts.date_base {
        DateBase::Save => now,
        DateBase::Modified => previous_modified.unwrap_or(now),
    };
    let time = store.local_time(based);
    let path = backup_path(source, &folder, opts, &time)?;
    // 元ファイルへ上書きコピーすると内容が失われる。連番の場合、リネーム・削除対象のいずれかの世代が
    // 元ファイルと同一でも内容が失われる
    let source_id = store.file_id(source).ok().flatten();
    let is_source = |p: &Path| {
        same_name(p, source)
            || source_id
                .as_ref()
                .is_some_and(|b| matches!(store.file_id(p), Ok(Some(a)) if a == *b))
    };
    let same_file = if opts.kind == BackupKind::Numbered {
        (0..GENERATIONS_MAX).any(|i| is_source(&generation_path(&path, i)))
    } else {
        is_source(&path)
    };
    if same_file {
        return Err(BackupNameError(
            "バックアップの名前が元のファイルと同じ".into(),
        ));
    }
    let source_len = store.disk_stamp(source).ok().flatten().map_or(0, |s| s.len);
    Ok(BackupPlan {
        source: source.to_path_buf(),
        path,
        generations: (opts.kind == BackupKind::Numbered)
            .then(|| opts.generations.clamp(GENERATIONS_MIN, GENERATIONS_MAX)),
        source_len,
        recycle: opts.recycle,
    })
}

/// コピー失敗
#[derive(Debug)]
pub enum CopyFailure {
    Cancelled,
    /// 原因の文
    Failed(String),
}

fn failed(what: &str, e: &std::io::Error) -> CopyFailure {
    CopyFailure::Failed(format!("{what}: {e}"))
}

/// 一時ファイルの名前(バックアップを置くフォルダーの中)
fn temp_path(dest: &Path) -> PathBuf {
    let dir = match dest.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    dir.join(format!(
        ".~reppuu-bak-{:x}-{nanos:x}.tmp",
        std::process::id()
    ))
}

/// 連番を 1 つずつ古い番号へずらし、世代数を超えた分を消す。`.b00` は空く
fn rotate_generations(newest: &Path, generations: u32) -> std::io::Result<()> {
    let ignore_missing = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    // 世代数を減らしたあとに残っている、超えた分(番号が続いているので、見つからなかった所で止める)
    for i in generations..GENERATIONS_MAX {
        if std::fs::remove_file(generation_path(newest, i)).is_err() {
            break;
        }
    }
    ignore_missing(std::fs::remove_file(generation_path(
        newest,
        generations - 1,
    )))?;
    for i in (0..generations - 1).rev() {
        ignore_missing(std::fs::rename(
            generation_path(newest, i),
            generation_path(newest, i + 1),
        ))?;
    }
    Ok(())
}

/// 計画に従って元ファイルの内容をバックアップへコピーする。保存先フォルダーが無ければ作成する。
/// `progress` にはコピー済みバイト数を通知する。元ファイルを開けない場合(自身のロックが読み込みを拒否する場合)、
/// `release` でロックを解除してから再オープンする。中止フラグはコピー単位ごとに確認する
pub fn write_backup(
    plan: &BackupPlan,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
    release: &mut dyn FnMut(),
) -> Result<(), CopyFailure> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CopyFailure::Cancelled);
    }
    if let Some(dir) = plan.path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)
            .map_err(|e| failed("バックアップのフォルダーを作れない", &e))?;
    }
    let mut src = if let Ok(f) = File::open(&plan.source) {
        f
    } else {
        release();
        File::open(&plan.source).map_err(|e| failed("元のファイルを開けない", &e))?
    };
    let temp = temp_path(&plan.path);
    let mut dst = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| failed("バックアップを作れない", &e))?;
    let copied = copy_all(&mut src, &mut dst, cancel, progress);
    drop(dst);
    drop(src);
    let result = copied.and_then(|()| {
        if let Some(gens) = plan.generations {
            rotate_generations(&plan.path, gens)
                .map_err(|e| failed("バックアップの世代をずらせない", &e))?;
        }
        std::fs::rename(&temp, &plan.path)
            .map_err(|e| failed("バックアップの名前を付けられない", &e))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn copy_all(
    src: &mut File,
    dst: &mut File,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), CopyFailure> {
    let mut buf = vec![0u8; COPY_UNIT];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CopyFailure::Cancelled);
        }
        let n = src
            .read(&mut buf)
            .map_err(|e| failed("元のファイルを読めない", &e))?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])
            .map_err(|e| failed("バックアップに書けない", &e))?;
        done += n as u64;
        progress(done);
    }
    dst.sync_all()
        .map_err(|e| failed("バックアップを書き終えられない", &e))
}

#[cfg(test)]
#[path = "../../../test/core/unit/backup/tests.rs"]
mod tests;
