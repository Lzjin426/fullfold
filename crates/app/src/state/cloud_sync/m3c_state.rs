//! M3c 界面状态方法：冲突卡差异/退出/撤销、版本历史选择/预览/恢复。

use super::*;
use super::format::{
    cloud_history_key_action, history_default_selection, history_restore_enabled,
    CloudHistoryFocus, CloudHistoryKeyAction, UNDO_EXPIRED_MESSAGE,
};
use fullfold_core::sync::{ConflictDetail, ConflictRecordDraft, VersionEntry, VersionPreview};

impl CloudSyncState {
    /// 历史列表落地后确定默认选中项（恢复后优先选中新的当前版本）。
    pub fn settle_history_selection(&mut self, now_ms: i64) {
        let _ = now_ms;
        let select_current = self.history_select_current_pending;
        self.history_select_current_pending = false;
        self.history_selected = history_default_selection(
            &self.history,
            self.history_selected.as_deref(),
            select_current,
        );
    }

    /// 选中某个历史版本。
    pub fn select_history_version(&mut self, commit: String) {
        if self.history.iter().any(|entry| entry.commit == commit) {
            self.history_selected = Some(commit);
            self.history_action_error = None;
            self.history_action_message = None;
        }
    }

    /// 当前选中的历史条目。
    pub fn selected_history_entry(&self) -> Option<&VersionEntry> {
        let selected = self.history_selected.as_deref()?;
        self.history.iter().find(|entry| entry.commit == selected)
    }

    /// 「恢复到此版本」是否可点。
    pub fn history_restore_enabled(&self) -> bool {
        history_restore_enabled(
            &self.history,
            self.history_selected.as_deref(),
            self.history_loading,
            self.history_restoring,
        )
    }

    /// 记录一次版本历史预览结果（只接受当前库代次）。
    pub fn apply_version_preview(
        &mut self,
        library_gen: u64,
        commit: String,
        result: Result<Option<VersionPreview>, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        let state = match result {
            Ok(Some(preview)) => VersionPreviewState::Ready(preview),
            Ok(None) => VersionPreviewState::Failed("该版本里没有找到这篇文章的正文。".to_string()),
            Err(message) => VersionPreviewState::Failed(message),
        };
        self.history_previews.insert(commit, state);
        true
    }

    /// 版本历史弹窗按键裁决（纯状态前置检查，实际动作由 AppView 执行）。
    pub fn history_key_action(
        &self,
        ev: &gpui_kit::KeyDownEvent,
    ) -> CloudHistoryKeyAction {
        let mods = ev.keystroke.modifiers;
        cloud_history_key_action(
            ev.keystroke.key.as_str(),
            mods.shift,
            mods.control || mods.platform || mods.alt,
            ev.is_held,
            self.history_focus,
            self.history_restore_enabled(),
        )
    }

    /// 弹窗内 Tab / Shift+Tab 后的焦点位置。
    pub fn cycle_history_focus(&mut self, backwards: bool) -> CloudHistoryFocus {
        self.history_focus = self
            .history_focus
            .cycle(!self.history.is_empty(), backwards);
        self.history_focus
    }

    /// 标记开始加载某条冲突详情；清空旧详情与差异展开态。
    pub fn mark_conflict_detail_started(&mut self, id: String) {
        self.conflict_detail = None;
        self.conflict_detail_for = Some(id);
        self.conflict_detail_loading = true;
        self.last_conflict_error = None;
        self.conflict_diff_expanded = false;
        self.conflict_diff_anim.jump(0.0);
        self.conflict_diff_anim_running = false;
    }

    /// 应用冲突详情结果（只接受当前库代次且丢弃旧条目的迟到回包）。
    pub fn apply_conflict_detail_for(
        &mut self,
        library_gen: u64,
        id: &str,
        result: Result<Option<ConflictDetail>, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        if self.conflict_detail_for.as_deref() != Some(id) {
            return false;
        }
        self.conflict_detail_loading = false;
        match result {
            Ok(detail) => {
                self.conflict_detail = detail.filter(|detail| detail.open);
                self.last_conflict_error = None;
            }
            Err(message) => {
                self.conflict_detail = None;
                self.last_conflict_error = Some(message);
            }
        }
        true
    }

    /// 兼容旧入口：直接应用冲突详情。
    pub fn apply_conflict_detail(
        &mut self,
        library_gen: u64,
        result: Result<Option<ConflictDetail>, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.conflict_detail_loading = false;
        match result {
            Ok(detail) => {
                self.conflict_detail = detail;
                self.last_conflict_error = None;
            }
            Err(message) => self.last_conflict_error = Some(message),
        }
        true
    }

    /// 标记开始解决一条冲突（busy 时三按钮禁用）。
    pub fn mark_conflict_resolving(&mut self, id: String, item_id: Option<String>) {
        self.conflict_resolving = Some(id);
        self.conflict_resolving_item = item_id;
        self.last_conflict_error = None;
    }

    /// 应用冲突解决结果。
    pub fn apply_resolve_result(
        &mut self,
        library_gen: u64,
        result: Result<fullfold_core::sync::ConflictResolution, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.conflict_resolving = None;
        match result {
            Ok(resolution) => {
                self.last_conflict_resolution = Some(resolution);
                self.last_conflict_error = None;
            }
            Err(message) => {
                self.conflict_resolving_item = None;
                self.last_conflict_error = Some(message);
            }
        }
        true
    }

    /// 解决成功：捕获当前详情做收起动画并清空详情，准备加载同条目下一条冲突。
    pub fn begin_conflict_card_exit(
        &mut self,
        detail: ConflictDetail,
        now: web_time::Instant,
        reduce_motion: bool,
    ) {
        self.conflict_diff_anim_running = false;
        self.conflict_detail = None;
        self.conflict_detail_for = None;
        self.conflict_detail_loading = false;
        if reduce_motion {
            self.conflict_exit_detail = None;
            self.conflict_exit_anim.jump(0.0);
            return;
        }
        self.conflict_exit_detail = Some(detail);
        self.conflict_exit_anim.jump(1.0);
        self.conflict_exit_anim.retarget(
            0.0,
            180.0,
            crate::motion::Curve::Panel,
            now,
        );
    }

    /// 切换差异面板展开/收起并驱动高度+透明度补间。
    pub fn toggle_conflict_diff(&mut self, now: web_time::Instant, reduce_motion: bool) {
        self.conflict_diff_expanded = !self.conflict_diff_expanded;
        let target = if self.conflict_diff_expanded { 1.0 } else { 0.0 };
        if reduce_motion {
            self.conflict_diff_anim.jump(target);
            self.conflict_diff_anim_running = false;
        } else {
            let duration = if self.conflict_diff_expanded { 220.0 } else { 180.0 };
            self.conflict_diff_anim
                .retarget(target, duration, crate::motion::Curve::Panel, now);
            self.conflict_diff_anim_running = true;
        }
    }

    /// 推进冲突卡动画时钟；返回是否需要继续请求动画帧。
    pub fn tick_cloud_conflict(&mut self, now: web_time::Instant) -> bool {
        let mut active = false;
        let diff_running = !self.conflict_diff_anim.done(now);
        if diff_running {
            active = true;
        }
        if self.conflict_diff_anim_running && !diff_running {
            active = true;
        }
        self.conflict_diff_anim_running = diff_running;
        if self.conflict_exit_detail.is_some() {
            if self.conflict_exit_anim.done(now) {
                self.conflict_exit_detail = None;
                self.conflict_diff_expanded = false;
                self.conflict_diff_anim.jump(0.0);
                active = true;
            } else {
                active = true;
            }
        }
        active
    }

    /// 撤销失败/过期时收掉本地撤销显示（不伪造可撤销）。
    pub fn clear_conflict_undo(&mut self) {
        self.last_conflict_resolution = None;
        self.conflict_undo_item = None;
        self.conflict_undoing = false;
    }

    /// 应用撤销冲突解决结果。
    pub fn apply_undo_result(&mut self, library_gen: u64, result: Result<bool, String>) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.conflict_undoing = false;
        match result {
            Ok(true) => {
                self.clear_conflict_undo();
                self.last_conflict_error = None;
            }
            Ok(false) => {
                self.clear_conflict_undo();
                self.last_conflict_error = Some(super::format::UNDO_EXPIRED_MESSAGE.to_string());
            }
            Err(message) => {
                self.clear_conflict_undo();
                self.last_conflict_error = Some(message);
            }
        }
        true
    }

    /// 应用恢复历史版本结果。
    pub fn apply_restore_result(
        &mut self,
        library_gen: u64,
        commit: String,
        result: Result<String, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.history_restoring = false;
        self.last_restore_result = Some((commit, result.clone()));
        match result {
            Ok(message) => {
                self.history_action_error = None;
                self.history_action_message = Some(message);
                self.history_select_current_pending = true;
            }
            Err(message) => {
                self.history_action_error = Some(message);
                self.history_action_message = None;
            }
        }
        true
    }

}
