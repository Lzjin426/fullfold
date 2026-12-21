//! 资料库切换屏障：未完成媒体标注队列安全延后与提交门禁。
//! 关闭/退出由 `app::exit_guard` 的统一异步协调器处理。

use std::path::PathBuf;

use fullfold_core::media_notes::clean_note_text;

use crate::state::media_notes::{MediaNotesState, NoteDraft};
use crate::*;

/// 切库入口裁决：立即发送、等待队列落盘后发送、或明确阻止并给出原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LibrarySwitchPlan {
    SendNow(PathBuf),
    Deferred(PathBuf),
    Blocked(String),
}

/// 队列清空后放行延后切库的步骤。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeferredSwitchStep {
    None,
    Send(PathBuf),
    Blocked(String),
}

pub(crate) fn media_notes_has_unsaved_drafts(state: &MediaNotesState) -> bool {
    let non_empty = |draft: &NoteDraft| !clean_note_text(&draft.text).is_empty();
    state.drafts.values().any(non_empty)
        || state
            .deferred_drafts
            .iter()
            .any(|(_, draft)| non_empty(draft))
}

/// 所有切库入口共用的纯状态机（真实 UI 与隔离测试调用同一函数）。
pub(crate) fn plan_library_switch(
    state: &mut MediaNotesState,
    path: PathBuf,
) -> LibrarySwitchPlan {
    if state.library_switch_in_flight {
        return LibrarySwitchPlan::Blocked(
            crate::i18n::t("正在切换储存库，请稍候").to_string(),
        );
    }
    if state.video_overlay_flush_inflight.is_some() {
        // 页内草稿冲刷 ACK 尚未返回：先延后切库，等 ACK 后由统一出口继续。
        state.deferred_library_switch = Some(path.clone());
        return LibrarySwitchPlan::Deferred(path);
    }
    if state.video_overlay_needs_flush() {
        return LibrarySwitchPlan::Blocked(
            crate::i18n::t("页内标注草稿尚未同步，请先关闭编辑或稍后重试切换储存库").to_string(),
        );
    }
    if state.has_pending_ops() {
        // 队列尚未排空：不阻塞 UI、不丢操作，等所有请求成功后自动发起切库；
        // 等待期间再次请求以最新目标为准。
        state.deferred_library_switch = Some(path.clone());
        return LibrarySwitchPlan::Deferred(path);
    }
    if media_notes_has_unsaved_drafts(state) {
        return LibrarySwitchPlan::Blocked(
            crate::i18n::t("有未保存的标注草稿，请先保存或取消后再切换储存库").to_string(),
        );
    }
    state.deferred_library_switch = None;
    state.library_switch_in_flight = true;
    LibrarySwitchPlan::SendNow(path)
}

pub(crate) fn take_deferred_library_switch(state: &mut MediaNotesState) -> DeferredSwitchStep {
    if state.has_pending_ops()
        || state.library_switch_in_flight
        || state.video_overlay_flush_inflight.is_some()
    {
        return DeferredSwitchStep::None;
    }
    let Some(path) = state.deferred_library_switch.take() else {
        return DeferredSwitchStep::None;
    };
    if state.video_overlay_needs_flush() {
        return DeferredSwitchStep::Blocked(
            crate::i18n::t("页内标注草稿尚未同步，切换已取消；内容已保留，请重试。").to_string(),
        );
    }
    if media_notes_has_unsaved_drafts(state) {
        return DeferredSwitchStep::Blocked(
            crate::i18n::t("有未保存的标注草稿，切换已取消；请先保存或取消草稿。").to_string(),
        );
    }
    state.library_switch_in_flight = true;
    DeferredSwitchStep::Send(path)
}

/// `Opened(Err)`：切库失败，释放门禁；原库与草稿均保持不变。
pub(crate) fn library_switch_open_failed(state: &mut MediaNotesState) {
    state.library_switch_in_flight = false;
}

/// 切换时禁止任何新的媒体标注修改/编辑（保存、删除、撤销、打开草稿）。
pub(crate) fn media_note_edit_block_reason(state: &MediaNotesState) -> Option<String> {
    state
        .library_switch_in_flight
        .then(|| crate::i18n::t("正在切换储存库，请稍候再操作标注").to_string())
}

impl AppView {
    /// 所有切库 UI 入口（欢迎页/最近库/默认位置）统一调用。
    pub(crate) fn request_library_switch(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> LibrarySwitchPlan {
        self.sync_media_note_editor_text(cx);
        let plan = if self.exit.has_pending() {
            LibrarySwitchPlan::Blocked(
                crate::i18n::t("正在保存标注并退出，请稍候再切换储存库").to_string(),
            )
        } else if self.video_overlay_flush_desired()
            && self.media_notes.video_overlay_flush_inflight.is_none()
        {
            if self.ensure_video_overlay_flush_started(cx) {
                plan_library_switch(&mut self.media_notes, path)
            } else {
                LibrarySwitchPlan::Blocked(
                    crate::i18n::t(
                        "页内标注草稿尚未同步到主窗口，请先关闭编辑或稍后重试切换储存库",
                    )
                    .to_string(),
                )
            }
        } else {
            plan_library_switch(&mut self.media_notes, path)
        };
        match &plan {
            LibrarySwitchPlan::SendNow(path) => {
                self.bg.send(Job::Open { path: path.clone() });
            }
            LibrarySwitchPlan::Deferred(_) => {
                if self.media_notes.video_overlay_flush_inflight.is_some() {
                    self.show_notice(
                        crate::i18n::t("正在同步页内标注草稿，完成后切换储存库…").into(),
                    );
                } else {
                    self.show_notice(crate::i18n::t("正在保存标注，保存完成后切换储存库…").into());
                }
            }
            LibrarySwitchPlan::Blocked(reason) => {
                self.notify_important(
                    "media-note-switch",
                    crate::i18n::t("未能切换储存库"),
                    reason.clone(),
                    true,
                    None,
                );
            }
        }
        if let Some(welcome) = &mut self.welcome {
            match &plan {
                LibrarySwitchPlan::Blocked(reason) => {
                    welcome.busy = false;
                    welcome.error = Some(reason.clone());
                }
                _ => {
                    welcome.busy = true;
                    welcome.error = None;
                }
            }
        }
        cx.notify();
        plan
    }

    pub(crate) fn maybe_dispatch_deferred_library_switch(&mut self) {
        if self.exit.has_pending() {
            return;
        }
        match take_deferred_library_switch(&mut self.media_notes) {
            DeferredSwitchStep::Send(path) => {
                self.bg.send(Job::Open { path });
                if let Some(welcome) = &mut self.welcome {
                    welcome.busy = true;
                    welcome.error = None;
                }
            }
            DeferredSwitchStep::Blocked(reason) => {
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
            DeferredSwitchStep::None => {}
        }
    }

}
