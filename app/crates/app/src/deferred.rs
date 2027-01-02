//! 後で表示する通知(エラー、確認など)を保持するキュー。
//!
//! メッセージボックスはモーダルループを回すため、winit のイベント処理中(ウィンドウプロシージャの
//! 呼び出し中。キー入力やマウス処理を含む)に表示すると、見えないまま操作不能になることがある。
//! そのため、通知はその場で出さず、ウィンドウ表示後かつイベント処理を抜けた後(`about_to_wait`)に表示する。

#[derive(Debug)]
pub struct DeferredQueue<T> {
    queue: Vec<T>,
    /// ウィンドウが表示された(最初の描画要求を受けた)か
    ready: bool,
    /// これまでに積んだ件数(取り出しても減らない。ハブが要求を処理する間に新規追加されたかを判定するために使う)
    pushed: u64,
}

impl<T> Default for DeferredQueue<T> {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            ready: false,
            pushed: 0,
        }
    }
}

impl<T> DeferredQueue<T> {
    pub fn push(&mut self, item: T) {
        self.queue.push(item);
        self.pushed += 1;
    }

    /// これまでに積んだ件数
    pub fn pushed(&self) -> u64 {
        self.pushed
    }

    /// ウィンドウが表示されたことを記録する。これ以降、キュー内の通知を取り出せる
    pub fn set_ready(&mut self) {
        self.ready = true;
    }

    /// 未表示の通知が残っているか(ウィンドウ表示前のものを含む)
    pub fn is_pending(&self) -> bool {
        !self.queue.is_empty()
    }

    /// 表示可能な通知があるか(ウィンドウ表示前は false)
    pub fn has_ready(&self) -> bool {
        self.ready && !self.queue.is_empty()
    }

    /// 表示可能な通知を 1 件取り出す(ウィンドウ表示前は取り出さない)
    pub fn take(&mut self) -> Option<T> {
        self.has_ready().then(|| self.queue.remove(0))
    }
}

#[cfg(test)]
#[path = "../../../test/app/unit/deferred/tests.rs"]
mod tests;
