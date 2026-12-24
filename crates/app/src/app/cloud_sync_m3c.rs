//! M3c 阅读器联动：冲突解决/撤销/恢复后重载正文保留滚动、历史预览按需读取与撤销倒计时。

use crate::bg::cloud_sync_msgs::CloudSyncJob;
use crate::state::cloud_sync::cloud_now_ms;
use crate::*;
use std::time::Duration;

impl AppView {
    pub(crate) fn reduce_motion_or_ui_off(&self, cx: &Context<Self>) -> bool {
        cx.reduce_motion() || !crate::motion::ui_motion_enabled()
    }

    /// 冲突解决 / 撤销 / 恢复版本后重载当前正文，并保留原滚动锚避免整页跳顶。
    pub(crate) fn reload_reader_article_after_sync(
        &mut self,
        item_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        if clip.id != item_id {
            return;
        }
        let anchor = clip.tv_state.as_ref().and_then(|tv| {
            let top = tv.read(cx).list_state().logical_scroll_top();
            Some((top.item_ix, top.offset_in_item.as_f32()))
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_scroll_restore = anchor;
        }
        self.bg.send(Job::ArticleFull(item_id.to_string()));
    }

    /// 只读预览当前选中历史版本正文（同一提交只请求一次）。
    pub(crate) fn request_selected_history_preview(&mut self, cx: &mut Context<Self>) {
        let Some(commit) = self.cloud_sync.history_selected.clone() else {
            return;
        };
        self.request_history_preview_if_needed(commit, cx);
    }

    /// 按选中提交请求正文预览；已缓存/在飞时跳过。
    pub(crate) fn request_history_preview_if_needed(
        &mut self,
        commit: String,
        cx: &mut Context<Self>,
    ) {
        let Some(item_id) = self.cloud_sync.history_article_dir.clone() else {
            return;
        };
        if self.cloud_sync.history_previews.contains_key(&commit) {
            return;
        }
        if !self
            .cloud_sync
            .history
            .iter()
            .any(|entry| entry.commit == commit)
        {
            return;
        }
        self.cloud_sync.history_previews.insert(
            commit.clone(),
            crate::state::cloud_sync::VersionPreviewState::Loading,
        );
        self.cloud_sync_request_version_preview(commit, item_id, cx);
    }

    /// 预览失败后手动重试：清掉失败态再请求。
    pub(crate) fn retry_history_preview(&mut self, commit: String, cx: &mut Context<Self>) {
        if matches!(
            self.cloud_sync.history_previews.get(&commit),
            Some(crate::state::cloud_sync::VersionPreviewState::Failed(_))
        ) {
            self.cloud_sync.history_previews.remove(&commit);
            self.request_history_preview_if_needed(commit, cx);
        }
    }

    /// 10 秒撤销倒计时驱动：到期自动隐藏并清理本地撤销显示。
    pub(crate) fn start_conflict_undo_countdown(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.last_conflict_resolution.is_none() {
            return;
        }
        self.cloud_sync.undo_tick_gen = self.cloud_sync.undo_tick_gen.wrapping_add(1).max(1);
        let generation = self.cloud_sync.undo_tick_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let keep = this.update(cx, |this, cx| {
                if this.cloud_sync.undo_tick_gen != generation {
                    return false;
                }
                let Some(resolution) = this.cloud_sync.last_conflict_resolution.as_ref() else {
                    return false;
                };
                if cloud_now_ms() >= resolution.undo_expires_ms {
                    this.cloud_sync.clear_conflict_undo();
                    cx.notify();
                    return false;
                }
                cx.notify();
                true
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

}
