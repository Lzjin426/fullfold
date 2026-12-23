//! Background cold image-cache shrink (desktop only): when the window stays
//! inactive / minimized for 30 seconds, gently trim off-screen decoded images.

use crate::*;

impl AppView {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn handle_window_activation_change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 剪贴板图片识别：仅切回前台（获得焦点）时检测一次，不做后台轮询。
        self.handle_clipboard_prompt_activation(window, cx);
        if window.is_window_active() {
            self.library.cold_shrink.on_active();
            self.cloud_sync_on_foreground(cx);
            return;
        }
        // 窗口失活 / 切后台：立刻撤销自动补图队列与在途任务，不偷偷继续联网。
        self.cloud_sync_on_background(cx);
        self.cancel_apple_auto_requests();
        let Some(generation) = self.library.cold_shrink.on_inactive(Instant::now()) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(crate::state::library::COLD_SHRINK_DELAY)
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this
                    .library
                    .cold_shrink
                    .complete_if_due(generation, Instant::now())
                {
                    return;
                }
                let cache = this.library.image_cache.clone();
                let reader_cache = this.library.reader_image_cache.clone();
                let mut freed = 0;
                let mut retained_revisit = Vec::new();
                cache.update(cx, |cache, cx| {
                    freed = cache.shrink_cold(window, cx);
                    retained_revisit = cache.revisit_paths_present();
                });
                this.library
                    .image_surface
                    .retain_gallery_revisit_only(&retained_revisit);
                let reader_freed = reader_cache.update(cx, |cache, cx| {
                    cache.shrink_cold(window, cx)
                });
                if freed > 0 {
                    // 冷收缩可能回收了保留区纹理：标记脏位，下一帧按当前可见集合重新登记。
                    this.library.gallery_protection_dirty = true;
                    crate::logging::line(
                        "info",
                        &format!("cold image cache shrunk freed_entries={freed}"),
                    );
                }
                if reader_freed > 0 {
                    crate::logging::line(
                        "info",
                        &format!("cold reader image cache shrunk freed_entries={reader_freed}"),
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn handle_window_activation_change(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
