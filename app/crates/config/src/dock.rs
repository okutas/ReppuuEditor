//! アウトラインウィンドウのドッキング配置(配置場所・各辺のサイズ・表示状態)と、
//! 共通配置・タイプ別配置・同期フラグの保持および参照。OS に依存しない。履歴ファイルの読み書きは `history.rs`。

use reppuu_platform::{
    DOCK_DEFAULT_ROW_DIP, DOCK_DEFAULT_SIDE_DIP, DOCK_MAX_DIP, DOCK_MIN_DIP, DockPlace, DockSide,
};

/// ドッキング配置 1 件
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockLayout {
    pub place: DockPlace,
    /// 左右ドッキング時の幅、上下ドッキング時の高さ(DIP)
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
    /// ドッキングウィンドウを表示しているか
    pub shown: bool,
}

impl Default for DockLayout {
    fn default() -> Self {
        Self {
            place: DockPlace::Float,
            left: DOCK_DEFAULT_SIDE_DIP,
            right: DOCK_DEFAULT_SIDE_DIP,
            top: DOCK_DEFAULT_ROW_DIP,
            bottom: DOCK_DEFAULT_ROW_DIP,
            shown: false,
        }
    }
}

impl DockLayout {
    /// 辺 `side` にドッキングしたときのサイズ(DIP)
    pub fn size_of(&self, side: DockSide) -> u32 {
        match side {
            DockSide::Left => self.left,
            DockSide::Right => self.right,
            DockSide::Top => self.top,
            DockSide::Bottom => self.bottom,
        }
    }

    /// 辺 `side` のサイズを `dip` に変更した配置を返す
    pub fn with_size(mut self, side: DockSide, dip: u32) -> Self {
        match side {
            DockSide::Left => self.left = dip,
            DockSide::Right => self.right = dip,
            DockSide::Top => self.top = dip,
            DockSide::Bottom => self.bottom = dip,
        }
        self
    }

    /// ドッキング状態で表示中か(ドッキング可能な配置であり、かつ表示されている)
    pub fn is_docked(&self) -> bool {
        self.place.side().is_some() && self.shown
    }
}

/// 履歴ファイルで許容するサイズか(最小〜上限)
pub fn dock_size_valid(dip: u32) -> bool {
    (DOCK_MIN_DIP as u32..=DOCK_MAX_DIP).contains(&dip)
}

/// 配置場所の、履歴ファイル保存用の名前
pub fn place_name(place: DockPlace) -> &'static str {
    match place {
        DockPlace::Float => "float",
        DockPlace::NoDock => "nodock",
        DockPlace::Left => "left",
        DockPlace::Right => "right",
        DockPlace::Top => "top",
        DockPlace::Bottom => "bottom",
    }
}

/// 履歴ファイル上の名前から配置場所を返す(未知の名前は None)
pub fn place_from_name(name: &str) -> Option<DockPlace> {
    Some(match name {
        "float" => DockPlace::Float,
        "nodock" => DockPlace::NoDock,
        "left" => DockPlace::Left,
        "right" => DockPlace::Right,
        "top" => DockPlace::Top,
        "bottom" => DockPlace::Bottom,
        _ => return None,
    })
}

/// ドッキング配置設定: 共通配置 1 つ、タイプ別継承のタイプごとの配置、同期フラグ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockSettings {
    pub common: DockLayout,
    /// ドッキング配置を同期するか(プロセス全体で 1 つ)
    pub sync: bool,
    /// `(タイプ ID, そのタイプの配置)`
    pub types: Vec<(String, DockLayout)>,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            common: DockLayout::default(),
            sync: true,
            types: Vec::new(),
        }
    }
}

impl DockSettings {
    /// タイプ `type_id` に適用される配置(タイプ別配置があればそれ、無ければ共通配置)
    pub fn effective(&self, type_id: &str) -> DockLayout {
        self.types
            .iter()
            .find(|(id, _)| id == type_id)
            .map_or(self.common, |(_, l)| *l)
    }

    /// タイプ `type_id` がタイプ別継承か(タイプ別配置を持つか)
    pub fn is_type_level(&self, type_id: &str) -> bool {
        self.types.iter().any(|(id, _)| id == type_id)
    }

    /// タイプ `type_id` に適用される配置を `layout` に更新する(タイプ別か共通かの継承先は変えない)
    pub fn set_effective(&mut self, type_id: &str, layout: DockLayout) {
        match self.types.iter_mut().find(|(id, _)| id == type_id) {
            Some((_, l)) => *l = layout,
            None => self.common = layout,
        }
    }

    /// 「共通継承」に切り替える: タイプ `type_id` の個別配置を削除し、現在の `layout` を共通配置にする
    pub fn inherit_common(&mut self, type_id: &str, layout: DockLayout) {
        self.types.retain(|(id, _)| id != type_id);
        self.common = layout;
    }

    /// 「タイプ別継承」に切り替える: タイプ `type_id` に `layout` をコピーした個別配置を作成する
    pub fn inherit_type(&mut self, type_id: &str, layout: DockLayout) {
        match self.types.iter_mut().find(|(id, _)| id == type_id) {
            Some((_, l)) => *l = layout,
            None => self.types.push((type_id.to_string(), layout)),
        }
    }

    /// 「継承情報を統一」: 共通配置とすべてのタイプ別配置を `layout` に揃える
    pub fn unify(&mut self, layout: DockLayout) {
        self.common = layout;
        for (_, l) in &mut self.types {
            *l = layout;
        }
    }

    /// 未知のタイプ ID の個別配置を破棄する
    pub fn retain_known(&mut self, known: impl Fn(&str) -> bool) {
        self.types.retain(|(id, _)| known(id));
    }
}

#[cfg(test)]
#[path = "../../../test/config/unit/dock/tests.rs"]
mod tests;
