//! 独立阅读窗的 app 层落盘与启动收尾（ui/ 不直接持有后端句柄或写设置）。

use crate::*;

#[cfg(not(target_family = "wasm"))]
thread_local! {
    static PENDING_POPOUT_START: std::cell::RefCell<Option<(ItemId, crate::bg::SharedBackend)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn set_pending_popout_start(clip_id: ItemId, backend: crate::bg::SharedBackend) {
    PENDING_POPOUT_START.with(|slot| *slot.borrow_mut() = Some((clip_id, backend)));
}

#[cfg(target_family = "wasm")]
pub(crate) fn set_pending_popout_start(_clip_id: ItemId, _backend: crate::bg::SharedBackend) {}

/// `AppView::new` 启动壳据此决定：有待开独立窗时共享主窗后端（不二次开库/占桥）。
pub(crate) fn start_bg_for_pending_popout() -> crate::bg::Bg {
    #[cfg(not(target_family = "wasm"))]
    {
        let backend =
            PENDING_POPOUT_START.with(|slot| slot.borrow().as_ref().map(|(_, backend)| backend.clone()));
        match backend {
            Some(backend) => crate::bg::Bg::start_with_backend(backend),
            None => crate::bg::Bg::start(),
        }
    }
    #[cfg(target_family = "wasm")]
    {
        crate::bg::Bg::start()
    }
}

pub(crate) fn take_pending_popout_clip() -> Option<ItemId> {
    #[cfg(not(target_family = "wasm"))]
    {
        PENDING_POPOUT_START.with(|slot| slot.borrow_mut().take().map(|(clip_id, _)| clip_id))
    }
    #[cfg(target_family = "wasm")]
    {
        None
    }
}


impl AppView {
    /// 主窗当前打开的共享后端句柄（独立阅读窗共享同一 Backend，不二次开库）。
    pub(crate) fn reader_popout_backend(&self) -> Option<crate::bg::SharedBackend> {
        self.bg
            .shared_backend
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// 后台消息唤醒监听（主窗与独立阅读窗共用）：收到唤醒即 notify，空闲零轮询。
    pub(crate) fn spawn_bg_wake_listener_here(&mut self, cx: &mut Context<Self>) {
        spawn_bg_wake_listener(cx, self.bg.wake_rx.clone());
    }

    /// 独立窗保存设置：以磁盘最新设置为底，只覆盖相对打开快照真正改过的字段。
    pub(crate) fn sync_popout_settings(&mut self) {
        let disk = crate::settings::load();
        let base = self
            .reader_popout
            .as_ref()
            .map(|pop| pop.base_settings.clone())
            .unwrap_or_else(|| disk.clone());
        let merged = fullfold_core::config::settings::merge_three_way_settings(
            &disk,
            &base,
            &self.settings,
        );
        crate::settings::save(&merged);
        if let Some(pop) = &mut self.reader_popout {
            pop.base_settings = merged.clone();
        }
        self.settings = merged;
    }

    /// 记忆独立阅读窗最近一次尺寸：增量合并进磁盘最新设置，不覆盖主窗并发改动。
    pub(crate) fn persist_reader_popout_size(&mut self, w: u32, h: u32) {
        let disk = crate::settings::load();
        let base = self
            .reader_popout
            .as_ref()
            .map(|pop| pop.base_settings.clone())
            .unwrap_or_else(|| disk.clone());
        let mut local = self.settings.clone();
        local.reader_popout_w = Some(w);
        local.reader_popout_h = Some(h);
        let merged = fullfold_core::config::settings::merge_three_way_settings(&disk, &base, &local);
        if !self.is_fake {
            crate::settings::save(&merged);
        }
        if let Some(pop) = &mut self.reader_popout {
            pop.base_settings = merged.clone();
        }
        self.settings = merged;
    }

    /// 独立阅读窗启动收尾：切到剪藏阅读态、登记会话、接通窗口生命周期与 bg 唤醒并加载正文。
    pub(crate) fn setup_reader_popout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        clip_id: ItemId,
        mut subs: Vec<Subscription>,
    ) {
        self.space = AppSpace::Clips;
        self.clip_focus_mode = true;
        let vp = window.viewport_size();
        self.reader_popout = Some(ui::reader_popout::PopoutWindowState::new(
            &clip_id,
            (vp.width.as_f32(), vp.height.as_f32()),
            self.settings.reader_popout_w.zip(self.settings.reader_popout_h),
            self.settings.clone(),
        ));
        // 窗口生命周期：系统关窗/退出时清理登记、取消翻译并释放本窗资源；不碰主窗退出保护。
        let entity = cx.weak_entity();
        window.on_window_should_close(cx, move |_window, cx| {
            entity
                .update(cx, |this, cx| this.finish_popout_window_close(cx))
                .unwrap_or(true)
        });
        subs.push(cx.on_app_quit(|this, cx| {
            this.prepare_popout_app_quit(cx);
            async {}
        }));
        self.subscriptions = subs;
        // bg 回包唤醒：首帧未就绪或后续批注/翻译/图片回包都靠它驱动重绘。
        spawn_bg_wake_listener(cx, self.bg.wake_rx.clone());
        #[cfg(feature = "devtools")]
        crate::devtools::popout_probe::init_popout_window(self, window, cx);
        self.open_clip_in_pane_unflushed(clip_id, cx);
    }

    fn finish_popout_window_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.translation.reader.cancel_in_flight();
        let key = self.reader_popout.take().map(|pop| pop.key);
        #[cfg(not(target_family = "wasm"))]
        if let Some(key) = key {
            self.release_reader_popout_entry_in_main(&key, cx);
        }
        #[cfg(target_family = "wasm")]
        let _ = key;
        Self::restore_main_focus_after_popout_close(cx);
        true
    }

    /// 独立窗关闭后，把同应用主窗的键盘焦点还给根层，主窗快捷键立即可用。
    /// 只恢复应用内焦点句柄，不调用 `activate_window` / `SetForegroundWindow` 抢宿主前台。
    pub(crate) fn restore_main_focus_after_popout_close(cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        if let Some(main) = crate::app::run::main_window(cx) {
            let _ = main.handle.update(cx, |_, window, cx| {
                let _ = main
                    .view
                    .update(cx, |main, cx| main.grid_focus.focus(window, cx));
            });
        }
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }

    fn prepare_popout_app_quit(&mut self, cx: &mut Context<Self>) {
        self.translation.reader.cancel_in_flight();
        self.stash_active_annotation_draft(cx);
    }

    /// 创建独立阅读窗的 `AppView`（复用同一启动壳；后端由主窗共享）。
    pub(crate) fn new_popout(
        window: &mut Window,
        cx: &mut Context<Self>,
        clip_id: ItemId,
        backend: crate::bg::SharedBackend,
    ) -> Self {
        set_pending_popout_start(clip_id, backend);
        Self::new(window, cx)
    }

    /// 彻底删除后把正在阅读的独立窗置入安全态。
    pub(crate) fn broadcast_reader_purged(&mut self, ids: &[ItemId], cx: &mut Context<Self>) {
        for id in ids {
            self.broadcast_reader_event(
                ui::reader_popout::ReaderSyncEvent::Purged(id.clone()),
                None,
                cx,
            );
        }
    }

    /// 独立窗写入回包的跨窗交付：主窗更新阅读态、跑 Quiet 待推 / 云同步标记 / 统计，
    /// 并广播给其它独立窗；无主窗时退化为直接扇出。
    pub(crate) fn sync_popout_patch_to_main(
        &mut self,
        item: &Item,
        prev_highlights: &[Highlight],
        delta: ui::reader_popout::ReaderItemDelta,
        cx: &mut Context<Self>,
    ) {
        let event = ui::reader_popout::ReaderSyncEvent::ItemUpdated(delta);
        let skip = self.reader_popout.as_ref().map(|pop| pop.key.clone());
        #[cfg(not(target_family = "wasm"))]
        if let Some(main) = crate::app::run::main_window(cx) {
            let _ = main.handle.update(cx, |_, window, cx| {
                let _ = main.view.update(cx, |main, cx| {
                    main.apply_reader_sync_event(event.clone(), window, cx);
                    main.apply_external_reader_patch_hooks(item, prev_highlights, cx);
                    main.broadcast_reader_event(event.clone(), skip.as_deref(), cx);
                });
            });
            return;
        }
        let _ = (item, prev_highlights, skip);
        self.emit_reader_event_from_popout(event, cx);
    }

    /// 独立窗批注写入落库后的主窗副作用（与主窗自己的 patch 回包同口径）。
    pub(crate) fn apply_external_reader_patch_hooks(
        &mut self,
        item: &Item,
        prev_highlights: &[Highlight],
        cx: &mut Context<Self>,
    ) {
        self.maybe_queue_quiet_notes(item, prev_highlights, cx);
        self.refresh_stats();
        self.refresh_clip_images_if_active(cx);
        cloud_note_local_change!(self, cx);
    }
}

/// 后台消息唤醒监听：收到唤醒即重绘本窗并消费消息；空闲时不轮询。
pub(crate) fn spawn_bg_wake_listener(cx: &mut Context<AppView>, wake: async_channel::Receiver<()>) {
    cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
        while wake.recv().await.is_ok() {
            let alive = this
                .update(cx, |this, cx| {
                    // 官网 iframe 离屏休眠时不重绘：消息留在通道里，回屏统一补帧。
                    if this.web_demo_visible {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        }
    })
    .detach();
}
