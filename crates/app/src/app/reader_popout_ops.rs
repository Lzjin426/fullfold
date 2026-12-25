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

    /// 记忆独立阅读窗最近一次尺寸（统一由 app 层落盘）。
    pub(crate) fn persist_reader_popout_size(&mut self, w: u32, h: u32) {
        self.settings.reader_popout_w = Some(w);
        self.settings.reader_popout_h = Some(h);
        if !self.is_fake {
            crate::settings::save(&self.settings);
        }
    }

    /// 独立阅读窗启动收尾：切到剪藏阅读态、登记会话并立即加载正文。
    pub(crate) fn setup_reader_popout(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        clip_id: ItemId,
        subs: Vec<Subscription>,
    ) {
        self.space = AppSpace::Clips;
        self.clip_focus_mode = true;
        let vp = window.viewport_size();
        self.reader_popout = Some(ui::reader_popout::PopoutWindowState::new(
            &clip_id,
            (vp.width.as_f32(), vp.height.as_f32()),
            self.settings.reader_popout_w.zip(self.settings.reader_popout_h),
        ));
        self.subscriptions = subs;
        self.open_clip_in_pane_unflushed(clip_id, cx);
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
}
