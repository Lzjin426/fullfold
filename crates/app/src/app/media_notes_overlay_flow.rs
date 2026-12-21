//! 页内标注浮层的冲刷握手、直接卸载收口与就绪判定。
//!
//! 退出/关窗/切库前由宿主下发 `overlay:flush:<id>`，页面以 `video-note-flush`
//! 回传当前输入并带超时兜底；灯箱被直接关闭/视频被卸载时统一发送 `overlay:teardown`
//! 并保留旧目标以接纳迟到的暂存消息，避免任何输入文字丢失。

use fullfold_core::media_notes::normalized_video_id;

use crate::app::exit_guard::ExitGate;
use crate::app::media_notes_overlay::overlay_draft_stash;
use crate::state::media_notes::*;
use crate::*;

impl AppView {
    /// 当前灯箱目标是否已真正具备页内浮层能力（Ready + 脚本就绪 + 目标匹配）。
    pub(crate) fn video_overlay_target_usable(&self, target: &MediaNoteTarget) -> bool {
        let MediaNoteTarget::Video { item_id, video_id } = target else {
            return false;
        };
        self.video
            .lightbox
            .as_ref()
            .is_some_and(|(light_item, light_vid)| light_item == item_id && light_vid == video_id)
            && self.media_notes_current_target().as_ref() == Some(target)
            && self.media_notes_video_ready_error(target).is_ok()
    }

    /// 灯箱内的标注是否应交给页内 `#ffnote`；未就绪/失败时返回 false，保留 GPUI 兜底。
    pub(crate) fn video_overlay_usable(&self) -> bool {
        self.video
            .lightbox
            .as_ref()
            .map(|(item_id, video_id)| MediaNoteTarget::video(item_id.clone(), video_id.clone()))
            .is_some_and(|target| self.video_overlay_target_usable(&target))
    }

    /// 直接收起灯箱/卸载视频前的统一收口：发 `overlay:teardown`、归还焦点、清编辑态，
    /// 并记住旧目标以接纳页面同步产生的迟到暂存消息。
    pub(crate) fn teardown_video_lightbox_overlay(&mut self, old: Option<(ItemId, String)>) {
        let target = old
            .or_else(|| self.video.lightbox.clone())
            .map(|(item_id, video_id)| MediaNoteTarget::video(item_id, video_id));
        if let Some(target) = target {
            if self.media_notes.video_overlay_editing
                || self.media_notes.panel_open_for(&target)
            {
                self.media_notes.video_overlay_teardown_target = Some(target.clone());
            }
            if self.media_notes.panel_open_for(&target) {
                self.media_notes.panel_target = None;
                self.media_notes.panel_bounds.set(None);
            }
        }
        self.snapshot_webview.hide_video_overlay();
        self.media_notes.reset_video_overlay_runtime();
    }

    /// 取出当前灯箱目标并执行统一卸载收口（直接清空 `video.lightbox` 的路径共用）。
    pub(crate) fn teardown_current_video_lightbox(&mut self) {
        let old = self.video.lightbox.take();
        self.teardown_video_lightbox_overlay(old);
    }

    /// 是否需要在退出/切库前向页内浮层发一次冲刷握手：已登记的未同步输入，
    /// 或灯箱浮层处于打开且可用态（覆盖“刚进入编辑、NoteEditing IPC 尚未处理”的竞态）。
    pub(crate) fn video_overlay_flush_desired(&self) -> bool {
        if self.media_notes.video_overlay_needs_flush() {
            return true;
        }
        let Some((item_id, video_id)) = self.video.lightbox.clone() else {
            return false;
        };
        let target = MediaNoteTarget::video(item_id, video_id);
        self.media_notes.panel_open_for(&target) && self.video_overlay_target_usable(&target)
    }

    /// 确保页内未同步输入已发出冲刷请求；无需冲刷或已在途返回 true，无法联系页面返回 false。
    pub(crate) fn ensure_video_overlay_flush_started(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.video_overlay_flush_desired() {
            return true;
        }
        if self.media_notes.video_overlay_flush_inflight.is_some() {
            return true;
        }
        let Some((item_id, video_id)) = self.video.lightbox.clone() else {
            return false;
        };
        let target = MediaNoteTarget::video(item_id.clone(), video_id.clone());
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return false;
        }
        if !self
            .snapshot_webview
            .video_overlay_ready(&item_id, &video_id)
        {
            return false;
        }
        let flush_id = self.media_notes.next_request_id();
        if !self
            .snapshot_webview
            .request_video_overlay_flush(&item_id, &video_id, flush_id)
        {
            return false;
        }
        self.media_notes.video_overlay_flush_inflight = Some(flush_id);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(VIDEO_OVERLAY_FLUSH_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.on_video_overlay_flush_timeout(flush_id, cx);
            });
        })
        .detach();
        true
    }

    pub(crate) fn on_video_overlay_flush_timeout(
        &mut self,
        flush_id: u64,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes.video_overlay_flush_inflight != Some(flush_id) {
            return;
        }
        self.media_notes.video_overlay_flush_inflight = None;
        self.media_notes.video_overlay_draft_synced = false;
        if self.exit.gate() == Some(ExitGate::WaitOverlayFlush) {
            self.abort_exit_for_overlay_flush_timeout(cx);
        }
        if self.media_notes.deferred_library_switch.take().is_some()
            && !self.media_notes.library_switch_in_flight
        {
            let reason = crate::i18n::t(
                "同步页内标注草稿超时，已取消切换储存库；内容已保留，请重试。",
            )
            .to_string();
            if let Some(welcome) = &mut self.welcome {
                welcome.busy = false;
                welcome.error = Some(reason.clone());
            }
            self.notify_important(
                "media-note-switch",
                crate::i18n::t("未能切换储存库"),
                reason,
                true,
                None,
            );
        }
        cx.notify();
    }

    /// 把一条页内暂存文本写入目标草稿；冲突/恢复时给反馈，绝不静默覆盖或丢字。
    pub(crate) fn apply_overlay_stash_text(
        &mut self,
        target: MediaNoteTarget,
        note_id: Option<&str>,
        at_ms: u64,
        text: &str,
        cx: &mut Context<Self>,
    ) -> OverlayStashOutcome {
        let item = self.media_notes_item(target.item_id()).cloned();
        let note = note_id.and_then(|id| {
            let want_vid = target.video_id().unwrap_or("v0");
            item.as_ref().and_then(|item| {
                item.video_notes
                    .iter()
                    .filter(|note| normalized_video_id(&note.video_id) == want_vid)
                    .find(|note| note.id == id)
            })
        });
        let draft = overlay_draft_stash(
            note,
            at_ms,
            text,
            crate::app::media_notes::media_notes_now_ms(),
        );
        let outcome = apply_overlay_stash_draft(&mut self.media_notes, target, draft);
        match outcome {
            OverlayStashOutcome::ConflictDeferred => {
                self.notify_important(
                    "media-note-overlay-conflict",
                    crate::i18n::t("标注草稿冲突"),
                    crate::i18n::t(
                        "检测到另一条未保存草稿，已保留两份；请分别保存或取消后再继续编辑。",
                    )
                    .to_string(),
                    true,
                    None,
                );
            }
            OverlayStashOutcome::PreservedExisting => {
                self.notify_important(
                    "media-note-overlay-conflict",
                    crate::i18n::t("标注草稿冲突"),
                    crate::i18n::t("已保留另一条未保存的草稿，未覆盖当前编辑内容。").to_string(),
                    true,
                    None,
                );
            }
            OverlayStashOutcome::RestoredDeferred => {}
            OverlayStashOutcome::Stored | OverlayStashOutcome::Cleared => {}
        }
        if matches!(
            outcome,
            OverlayStashOutcome::ConflictDeferred
                | OverlayStashOutcome::PreservedExisting
                | OverlayStashOutcome::RestoredDeferred
        ) {
            self.sync_video_notes_overlay();
        }
        cx.notify();
        outcome
    }

    /// 接收页面冲刷 ACK：落入最新草稿、清理在途并推进退出/切库闸门。
    pub(crate) fn handle_overlay_flush(
        &mut self,
        video_id: String,
        flush_id: u64,
        editing: bool,
        pending_save: bool,
        note_id: Option<String>,
        at_ms: u64,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normal = self.video_notes_overlay_target(&video_id).ok();
        let teardown = if normal.is_none() {
            self.media_notes
                .video_overlay_teardown_target
                .clone()
                .filter(|target| target.video_id() == Some(video_id.as_str()))
        } else {
            None
        };
        let Some(target) = normal.clone().or(teardown) else {
            return;
        };
        let is_teardown = normal.is_none();
        if !is_teardown && self.media_notes.video_overlay_flush_inflight != Some(flush_id) {
            return;
        }
        if is_teardown {
            self.media_notes.video_overlay_teardown_target = None;
        }
        if editing && !pending_save {
            self.apply_overlay_stash_text(target, note_id.as_deref(), at_ms, &text, cx);
        }
        if is_teardown {
            return;
        }
        self.media_notes.video_overlay_flush_inflight = None;
        self.media_notes.video_overlay_editing = editing;
        self.media_notes.video_overlay_draft_synced = true;
        self.advance_exit_gate(false, window, cx);
        self.maybe_dispatch_deferred_library_switch();
        cx.notify();
    }

    /// 页内操作回传的冲突错误文案（保存已被另一条草稿保护时阻止静默覆盖）。
    pub(crate) fn overlay_conflict_error() -> String {
        crate::i18n::t("已有另一条未保存的标注草稿，已保留；请先保存或取消当前草稿").to_string()
    }
}
