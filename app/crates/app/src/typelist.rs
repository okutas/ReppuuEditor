//! タイプ別設定一覧の、押しても閉じないボタン(インポート・エクスポート・初期化・複製・↑・↓・追加・削除)の規則。
//! ボタンの有効/無効、確認文、`types.toml` 内容への適用方法は、GUI 非依存の関数として分離し、
//! ダイアログ処理(`ListWork::press`)はそれらを呼んで書き込み、一覧を再構築する。
//! インポート・エクスポートのダイアログの流れは `typefile_ui.rs`。

use reppuu_config::{self as cfg, Id, Location, Settings, tr, trf};
use reppuu_platform::{FileStore, ListActionButton, ListUpdate};
use reppuu_syntax::TypeTable;
use reppuu_view::strings;

/// ボタンの番号。ダイアログの並びは `FILE_ACTIONS`、続けて `ACTIONS`(使える・使えないの並びも同じ)
pub(crate) const ACTION_IMPORT: u32 = 7;
pub(crate) const ACTION_EXPORT: u32 = 8;
pub(crate) const ACTION_RESET: u32 = 1;
pub(crate) const ACTION_DUPLICATE: u32 = 2;
pub(crate) const ACTION_UP: u32 = 3;
pub(crate) const ACTION_DOWN: u32 = 4;
pub(crate) const ACTION_ADD: u32 = 5;
pub(crate) const ACTION_DELETE: u32 = 6;
/// インポート・エクスポートのボタン(一覧の書き直しのボタンの上に置く)
const FILE_ACTIONS: [(u32, Id); 2] = [
    (ACTION_IMPORT, Id::TypeListImport),
    (ACTION_EXPORT, Id::TypeListExport),
];
const ACTIONS: [(u32, Id); 6] = [
    (ACTION_RESET, Id::TypeListReset),
    (ACTION_DUPLICATE, Id::TypeListDuplicate),
    (ACTION_UP, Id::TypeListUp),
    (ACTION_DOWN, Id::TypeListDown),
    (ACTION_ADD, Id::TypeListAdd),
    (ACTION_DELETE, Id::TypeListDelete),
];

/// ダイアログに出すボタン
pub(crate) fn action_buttons() -> Vec<ListActionButton> {
    FILE_ACTIONS
        .iter()
        .chain(&ACTIONS)
        .map(|(action, id)| ListActionButton {
            text: tr(*id).to_string(),
            action: *action,
        })
        .collect()
}

/// 選んでいる行 `selected` のときの、6 つのボタンの使える・使えない(`ACTIONS` の並び)。
/// `text` は作業中の `types.toml` の中身、`has_file` は設定ファイルを使うか(使わないときは、すべて使えない)
pub(crate) fn type_list_buttons(
    table: &TypeTable,
    text: &str,
    selected: usize,
    has_file: bool,
) -> [bool; 6] {
    let Some(def) = table.get(selected).filter(|_| has_file) else {
        return [false; 6];
    };
    let count = table.types().len();
    let can_add = cfg::can_add_type(table);
    [
        // 初期化: 組み込みのタイプで、書いた項目があるとき
        def.builtin && cfg::type_block_written(text, &def.id),
        // 複製・追加: 上限に達していないとき(使わないと書いた組み込みのタイプも数に入る)
        can_add,
        // ↑: 「基本」の次より下。↓: 最後でなく、「基本」でないとき
        selected >= 2,
        selected != 0 && selected + 1 < count,
        can_add,
        // 削除: 「基本」でないとき
        selected != 0,
    ]
}

/// ダイアログの全部のボタンの使える・使えない(`action_buttons` の並び)。`six` は書き直しのボタンの 6 つ。
/// インポートは書き直せるとき(`has_file`)、エクスポートはいつも使える
pub(crate) fn dialog_buttons(six: &[bool], has_file: bool) -> Vec<bool> {
    [has_file, true].iter().chain(six).copied().collect()
}

/// 一覧に出す名前の並び(表の並びのまま)
pub(crate) fn list_items(table: &TypeTable, english: bool) -> Vec<String> {
    table
        .types()
        .iter()
        .map(|t| t.display_name(english).to_string())
        .collect()
}

/// ボタンを押す前の確認の文(確認のあるボタンだけ。初期化・削除)
pub(crate) fn confirm_text(
    table: &TypeTable,
    action: u32,
    row: usize,
    english: bool,
) -> Option<String> {
    let def = table.get(row)?;
    let name = def.display_name(english);
    match action {
        ACTION_RESET => Some(trf(Id::TypeListResetConfirm, &[name])),
        ACTION_DELETE => {
            let mut text = trf(Id::TypeListDeleteConfirm, &[name]);
            if def.builtin {
                text.push_str(tr(Id::TypeListDeleteBuiltinNote));
            }
            Some(text)
        }
        _ => None,
    }
}

/// ボタンを押したあとに選ぶ行
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Select {
    /// その `id` のタイプ(複製・追加は新しい行、↑↓は動いた行、初期化は同じ行)
    Id(String),
    /// その番号の行(削除は同じ番号。最後なら一つ前)
    Row(usize),
}

/// ボタンの処理を `types.toml` の内容 `text` へ適用する。変更後の内容と選択行を返す。
/// 何も変えない(行が無い・番号が不正)ときは None
pub(crate) fn apply_action(
    text: &str,
    table: &TypeTable,
    settings: &Settings,
    action: u32,
    row: usize,
) -> Option<(String, Select)> {
    let def = table.get(row)?;
    let id = def.id.clone();
    match action {
        ACTION_RESET => Some((cfg::reset_type(text, &id), Select::Id(id))),
        ACTION_DUPLICATE => {
            let new_id = cfg::next_type_id(table, &format!("{id}_copy"));
            let name = format!("{}(コピー)", def.name);
            let name_en = format!("{} (copy)", def.name_en.as_deref().unwrap_or(&def.name));
            let out =
                cfg::duplicate_type(text, table, settings, &id, &new_id, &name, Some(&name_en));
            Some((out, Select::Id(new_id)))
        }
        ACTION_UP | ACTION_DOWN => {
            let out = cfg::move_type(text, table, &id, action == ACTION_UP);
            Some((out, Select::Id(id)))
        }
        ACTION_ADD => {
            let new_id = cfg::numbered_type_id(table, "type");
            let number = new_id.strip_prefix("type").unwrap_or("1");
            let name = trf(Id::TypeListNewName, &[number]);
            let out = cfg::add_type(text, table, &new_id, &name, &new_id);
            Some((out, Select::Id(new_id)))
        }
        ACTION_DELETE => Some((cfg::delete_type(text, &id, def.builtin), Select::Row(row))),
        _ => None,
    }
}

/// 表と作業中の中身から、ボタンを押したあと(または開いたとき)の一覧
pub(crate) fn list_update(
    table: &TypeTable,
    text: &str,
    select: &Select,
    english: bool,
    has_file: bool,
    message: Option<String>,
) -> ListUpdate {
    let last = table.types().len().saturating_sub(1);
    let selected = match select {
        Select::Id(id) => table.index_of_id(id).unwrap_or(0),
        Select::Row(row) => (*row).min(last),
    };
    ListUpdate {
        items: list_items(table, english),
        selected,
        enabled: type_list_buttons(table, text, selected, has_file).to_vec(),
        message,
    }
}

/// ダイアログを開いている間の、`types.toml` の作業中の中身と、それから作ったタイプの表
pub(crate) struct ListWork {
    pub(crate) text: String,
    pub(crate) table: TypeTable,
    /// ボタンが押された(ダイアログを閉じたあと、タイプ表を再読み込みする)
    pub(crate) pressed: bool,
    /// `types.toml` がある(無いとき `text` は、今の表から作った見本で、書いた項目は無いものとして扱う)
    pub(crate) file_exists: bool,
}

impl ListWork {
    /// ボタンの使える・使えないを決めるときの、`types.toml` に書いてある中身(ファイルが無ければ空)
    pub(crate) fn written(&self) -> &str {
        if self.file_exists { &self.text } else { "" }
    }

    /// ボタン `action` を選択行 `row` に適用し、`types.toml` に書く。書けなければ何も変えず通知文を返す。
    /// `loc` が無い(設定を使わない)ときは何もしない(ボタンはすべて無効)
    pub(crate) fn press(
        &mut self,
        store: &dyn FileStore,
        loc: Option<&Location>,
        settings: &Settings,
        english: bool,
        action: u32,
        row: usize,
    ) -> ListUpdate {
        let has_file = loc.is_some();
        let mut message = None;
        let mut select = Select::Row(row);
        if let (Some(loc), Some((text, after))) = (
            loc,
            apply_action(&self.text, &self.table, settings, action, row),
        ) && text != self.text
        {
            match self.write(store, loc, text) {
                Ok(()) => select = after,
                Err(failed) => message = Some(failed),
            }
        }
        self.update(&select, english, has_file, message)
    }

    /// 書き直した内容 `text` を `types.toml` に書き、表を再構築する。書けなければ何も変えず通知文を返す
    pub(crate) fn write(
        &mut self,
        store: &dyn FileStore,
        loc: &Location,
        text: String,
    ) -> Result<(), String> {
        cfg::save_types_text(store, loc, &text).map_err(|e| {
            strings::settings_dialog_save_failed(
                &loc.types_path().display().to_string(),
                &e.to_string(),
            )
        })?;
        self.table = cfg::parse_types(&text).table();
        self.text = text;
        self.file_exists = true;
        self.pressed = true;
        Ok(())
    }

    /// 今の表と中身から作る、ボタンを押したあとの一覧(ボタンは書き直しの 6 つの分)
    pub(crate) fn update(
        &self,
        select: &Select,
        english: bool,
        has_file: bool,
        message: Option<String>,
    ) -> ListUpdate {
        list_update(
            &self.table,
            self.written(),
            select,
            english,
            has_file,
            message,
        )
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/typelist/tests.rs"]
mod tests;
