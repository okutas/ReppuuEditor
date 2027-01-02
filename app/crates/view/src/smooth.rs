//! 滑らかなスクロール: 残りの行数(桁数)を、時間に分けて進めるときの 1 回の進み方。OS に依らない純粋な関数。

/// 残り `remaining`(符号つき)のうち、次の 1 回で進める量。残りの 1/3(切り上げ、最低 1)。
/// 残りを超えて進めない。残りが 0 なら 0
pub fn smooth_step(remaining: i64) -> i64 {
    if remaining == 0 {
        return 0;
    }
    let step = remaining.unsigned_abs().div_ceil(3).max(1) as i64;
    step * remaining.signum()
}

#[cfg(test)]
#[path = "../../../test/view/unit/smooth/tests.rs"]
mod tests;
