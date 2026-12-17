//! Apple / iCloud 照片切回复查的延迟提示：只延后遮挡层「正在检查…」文字出现，
//! 不改变遮挡、授权探测或任何核验结果。

use std::time::Duration;

use crate::*;

/// 切回复查：核验持续超过该时长才显示遮挡层的检查文字，快核验不闪现。
pub(crate) const APPLE_RECHECK_HINT_DELAY: Duration = Duration::from_millis(250);

impl AppView {
    /// 为当前切回复查排一次延迟提示计时；同一检查代次只排一次。
    pub(super) fn arm_apple_recheck_hint(&mut self, cx: &mut Context<Self>) {
        let Some((epoch, generation)) = self.quiet.apple.checking else {
            return;
        };
        let Some(token) = self.quiet.apple.arm_recheck_hint(epoch, generation) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(APPLE_RECHECK_HINT_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.apple_recheck_hint_after_delay(token, epoch, generation, cx);
            });
        })
        .detach();
    }

    /// 延迟回调只更新提示呈现：当前激活代际、检查代次或令牌变化一律丢弃。
    fn apple_recheck_hint_after_delay(
        &mut self,
        token: u64,
        epoch: u64,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.is_apple_repo_active() || !self.apple_content_unverified() {
            return;
        }
        let active_epoch = crate::platform::apple_photos::active_foreground_epoch();
        if self
            .quiet
            .apple
            .reveal_recheck_hint(token, epoch, generation, active_epoch)
        {
            cx.notify();
        }
    }
}
