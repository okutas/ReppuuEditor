//! 可視状態ビットマップ: レコードごとの 1 ビットと、4,096 レコード単位の可視数プレフィックス和を保持する。
//!
//! 表示行番号(可視レコードのみを数えた番号)とレコード番号を、件数によらず高速に相互変換する。
//! 逆引きは 4,096 件単位のプレフィックス和を二分探索したのち、該当ブロック内のビットを数える。

use std::ops::Range;

/// プレフィックス和を集計するブロックサイズ(レコード数)
const BLOCK_RECORDS: usize = 4096;
const WORDS_PER_BLOCK: usize = BLOCK_RECORDS / 64;

/// レコードごとの可視状態ビットマップ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visibility {
    /// レコード番号に対応するビット列。可視なら 1。レコード数以上の末尾ビットは 0
    bits: Vec<u64>,
    /// `prefix[i]` はレコード `0..i * 4096` の可視数。長さはブロック数 + 1
    prefix: Vec<u32>,
    len: usize,
}

impl Default for Visibility {
    fn default() -> Self {
        Self {
            bits: Vec::new(),
            prefix: vec![0],
            len: 0,
        }
    }
}

/// `pos` から `n`(1〜64)ビットを取り出す
fn get_bits(bits: &[u64], pos: usize, n: usize) -> u64 {
    let (w, o) = (pos / 64, pos % 64);
    let mut v = bits[w] >> o;
    if o + n > 64 {
        v |= bits[w + 1] << (64 - o);
    }
    if n < 64 { v & ((1u64 << n) - 1) } else { v }
}

/// `pos` から `n`(1〜64)ビットに `v` の下位 `n` ビットを書き込む
fn put_bits(bits: &mut [u64], pos: usize, n: usize, v: u64) {
    let (w, o) = (pos / 64, pos % 64);
    let mask = if n < 64 { (1u64 << n) - 1 } else { u64::MAX };
    bits[w] = (bits[w] & !(mask << o)) | (v << o);
    if o + n > 64 {
        let high = o + n - 64;
        let high_mask = (1u64 << high) - 1;
        bits[w + 1] = (bits[w + 1] & !high_mask) | (v >> (64 - o));
    }
}

/// `src` の `from` から `n` ビットを `dst` の `to` へコピーする
fn copy_bits(src: &[u64], dst: &mut [u64], from: usize, to: usize, n: usize) {
    let mut done = 0;
    while done < n {
        let chunk = (n - done).min(64);
        put_bits(dst, to + done, chunk, get_bits(src, from + done, chunk));
        done += chunk;
    }
}

/// ワード内で下位から `k` 番目(0 始まり)の 1 ビット位置を返す
fn select_in_word(mut word: u64, mut k: usize) -> usize {
    while k > 0 {
        word &= word - 1;
        k -= 1;
    }
    word.trailing_zeros() as usize
}

impl Visibility {
    /// `len` 件のレコードすべてが可視の状態を生成する
    pub fn all_visible(len: usize) -> Self {
        let mut bits = vec![u64::MAX; len.div_ceil(64)];
        if !len.is_multiple_of(64)
            && let Some(last) = bits.last_mut()
        {
            *last = (1u64 << (len % 64)) - 1;
        }
        let mut v = Self {
            bits,
            prefix: vec![0],
            len,
        };
        v.rebuild_from(0);
        v
    }

    /// レコードごとの bool 配列から生成する
    pub fn from_flags(flags: &[bool]) -> Self {
        let mut b = VisibilityBuilder::new();
        for &f in flags {
            b.push(f);
        }
        b.finish()
    }

    /// ブロック `block` 以降の可視数プレフィックス和をビット列から再計算する(それ以前は不変の前提)
    fn rebuild_from(&mut self, block: usize) {
        let blocks = self.len.div_ceil(BLOCK_RECORDS);
        self.prefix.resize(blocks + 1, 0);
        for i in block.min(blocks)..blocks {
            let from = i * WORDS_PER_BLOCK;
            let to = (from + WORDS_PER_BLOCK).min(self.bits.len());
            let count: u32 = self.bits[from..to].iter().map(|w| w.count_ones()).sum();
            self.prefix[i + 1] = self.prefix[i] + count;
        }
    }

    /// 総レコード数
    pub fn record_count(&self) -> usize {
        self.len
    }

    /// 可視レコード数(表示行数)
    pub fn visible_count(&self) -> usize {
        self.prefix.last().copied().unwrap_or(0) as usize
    }

    /// レコード `record` が可視か(範囲外は false)
    pub fn is_visible(&self, record: usize) -> bool {
        record < self.len && (self.bits[record / 64] >> (record % 64)) & 1 == 1
    }

    /// レコード `0..record` 内の可視数。可視レコード `record` の表示行番号にも等しい。
    /// `record` は総レコード数を超えてよい(超えた場合は全件数基準)
    pub fn visible_before(&self, record: usize) -> usize {
        let record = record.min(self.len);
        let block = record / BLOCK_RECORDS;
        let mut count = self.prefix[block] as usize;
        let full_end = record / 64;
        count += self.bits[block * WORDS_PER_BLOCK..full_end]
            .iter()
            .map(|w| w.count_ones() as usize)
            .sum::<usize>();
        let rest = record % 64;
        if rest > 0 {
            count += (self.bits[full_end] & ((1u64 << rest) - 1)).count_ones() as usize;
        }
        count
    }

    /// 表示行番号 → レコード番号。範囲外なら None
    pub fn record_of_row(&self, row: usize) -> Option<usize> {
        if row >= self.visible_count() {
            return None;
        }
        // 可視数が行番号を超える最初の境界の、一つ手前のブロック
        let block = self
            .prefix
            .partition_point(|&c| (c as usize) <= row)
            .saturating_sub(1);
        let mut rest = row - self.prefix[block] as usize;
        let from = block * WORDS_PER_BLOCK;
        for (i, &w) in self.bits[from..].iter().enumerate() {
            let n = w.count_ones() as usize;
            if rest < n {
                return Some((from + i) * 64 + select_in_word(w, rest));
            }
            rest -= n;
        }
        None
    }

    /// レコード番号 → 表示行番号。非表示・範囲外なら None
    pub fn row_of_record(&self, record: usize) -> Option<usize> {
        self.is_visible(record).then(|| self.visible_before(record))
    }

    /// `record` 以降で最初に見えるレコード番号(`record` 自身を含む)。無ければ None
    pub fn first_visible_from(&self, record: usize) -> Option<usize> {
        if record >= self.len {
            return None;
        }
        let mut word = record / 64;
        let mut w = self.bits[word] & (u64::MAX << (record % 64));
        loop {
            if w != 0 {
                return Some(word * 64 + w.trailing_zeros() as usize);
            }
            word += 1;
            if word >= self.bits.len() {
                return None;
            }
            // ブロック先頭で可視レコードが 0 件ならブロック丸ごとスキップする
            if word.is_multiple_of(WORDS_PER_BLOCK) {
                let mut block = word / WORDS_PER_BLOCK;
                while block * WORDS_PER_BLOCK < self.bits.len() && block_empty(&self.prefix, block)
                {
                    block += 1;
                }
                word = block * WORDS_PER_BLOCK;
                if word >= self.bits.len() {
                    return None;
                }
            }
            w = self.bits[word];
        }
    }

    /// レコード `record` の可視フラグを更新する。範囲外は何もしない
    pub fn set(&mut self, record: usize, visible: bool) {
        if record >= self.len || self.is_visible(record) == visible {
            return;
        }
        self.bits[record / 64] ^= 1u64 << (record % 64);
        let block = record / BLOCK_RECORDS;
        for p in &mut self.prefix[block + 1..] {
            if visible {
                *p += 1;
            } else {
                *p -= 1;
            }
        }
    }

    /// レコード範囲 `range`(旧番号)を新しい `flags.len()` 件の可視フラグに置換する。
    /// 挿入(空範囲)・削除(空 `flags`)・置換のいずれにも使用できる。範囲はレコード数内にクランプする
    pub fn replace(&mut self, range: Range<usize>, flags: &[bool]) {
        let a = range.start.min(self.len);
        let b = range.end.clamp(a, self.len);
        let k = flags.len();
        if k == b - a {
            for (i, &f) in flags.iter().enumerate() {
                let (w, m) = ((a + i) / 64, 1u64 << ((a + i) % 64));
                if f {
                    self.bits[w] |= m;
                } else {
                    self.bits[w] &= !m;
                }
            }
            self.rebuild_from(a / BLOCK_RECORDS);
            return;
        }
        let new_len = self.len - (b - a) + k;
        let mut bits = vec![0u64; new_len.div_ceil(64)];
        copy_bits(&self.bits, &mut bits, 0, 0, a);
        for (i, &f) in flags.iter().enumerate() {
            if f {
                bits[(a + i) / 64] |= 1u64 << ((a + i) % 64);
            }
        }
        copy_bits(&self.bits, &mut bits, b, a + k, self.len - b);
        self.bits = bits;
        self.len = new_len;
        self.rebuild_from(a / BLOCK_RECORDS);
    }
}

/// ブロック `block` 内に可視レコードが存在しないか(範囲外ブロックは空扱い)
fn block_empty(prefix: &[u32], block: usize) -> bool {
    match (prefix.get(block), prefix.get(block + 1)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// 可視フラグを先頭から順に追加して `Visibility` を構築するビルダー
#[derive(Debug, Default)]
pub struct VisibilityBuilder {
    bits: Vec<u64>,
    len: usize,
}

impl VisibilityBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// 次のレコードの可視フラグを追加する
    pub fn push(&mut self, visible: bool) {
        if self.len.is_multiple_of(64) {
            self.bits.push(0);
        }
        if visible && let Some(last) = self.bits.last_mut() {
            *last |= 1u64 << (self.len % 64);
        }
        self.len += 1;
    }

    pub fn finish(self) -> Visibility {
        let mut v = Visibility {
            bits: self.bits,
            prefix: vec![0],
            len: self.len,
        };
        v.rebuild_from(0);
        v
    }
}
