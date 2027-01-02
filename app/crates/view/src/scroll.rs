//! スクロールバーのつまみの計算とクリックの判定。縦は行単位、横は桁単位

/// つまみの最小の長さ(ピクセル)
const MIN_THUMB: i32 = 16;

/// スクロールバー1本の状態
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scroll {
    /// いまの位置(先頭の行・桁)
    pub pos: usize,
    /// 位置の最大
    pub max: usize,
    /// 1画面ぶんの行数・桁数
    pub page: usize,
}

/// バーの上でクリックした場所
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarHit {
    /// つまみ。`grab` はつまみの先頭からつかんだ位置までの距離
    Thumb { grab: i32 },
    /// つまみより前(上・左)の溝: 1画面ぶん戻る
    Before,
    /// つまみより後(下・右)の溝: 1画面ぶん進む
    After,
}

impl Scroll {
    /// 動かせるか(動かせないときはつまみが溝いっぱいになる)
    pub fn scrollable(&self) -> bool {
        self.max > 0
    }

    /// 長さ `track` の溝の中のつまみ (先頭の位置, 長さ)
    pub fn thumb(&self, track: i32) -> (i32, i32) {
        let track = track.max(0);
        if !self.scrollable() {
            return (0, track);
        }
        let total = (self.max + self.page.max(1)) as f64;
        let len = ((f64::from(track) * self.page.max(1) as f64 / total).round() as i32)
            .max(MIN_THUMB)
            .min(track);
        let free = (track - len).max(0);
        let start =
            (f64::from(free) * self.pos.min(self.max) as f64 / self.max as f64).round() as i32;
        (start, len)
    }

    /// つまみの先頭を溝の `offset` に置いたときの位置
    pub fn pos_for_thumb_start(&self, track: i32, offset: i32) -> usize {
        let (_, len) = self.thumb(track);
        let free = (track - len).max(1);
        let ratio = f64::from(offset.clamp(0, free)) / f64::from(free);
        (ratio * self.max as f64).round() as usize
    }

    /// 溝の `at`(溝の先頭からの距離)をクリックしたときの判定
    pub fn hit(&self, track: i32, at: i32) -> BarHit {
        let (start, len) = self.thumb(track);
        if at < start {
            BarHit::Before
        } else if at >= start + len {
            BarHit::After
        } else {
            BarHit::Thumb { grab: at - start }
        }
    }
}

#[cfg(test)]
#[path = "../../../test/view/unit/scroll/tests.rs"]
mod tests;
