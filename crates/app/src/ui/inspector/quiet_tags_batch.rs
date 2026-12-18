//! 外部 Folder 图片本地标签批次：串行队列、失败断点重试与部分成功撤回。

use super::*;
use crate::state::quiet_external_tags::ExternalTagKey;
use super::quiet_tags::external_tags_supported;

impl AppView {
    /// 顺序执行一批外部单图本地标签修改（避免 `pending_edit` 丢弃第 2 项起），
    /// 回包后统一确认与入撤回栈；失败时把失败项与剩余队列保存到独立重试队列。
    pub(crate) fn start_quiet_external_tag_batch(
        &mut self,
        ops: Vec<(String, bool)>,
        is_undo: bool,
        cx: &mut Context<Self>,
    ) {
        if ops.is_empty()
            || self.quiet.external_tags.pending_edit
            || !self.quiet_gallery_active()
            || !external_tags_supported(self)
            || !self.quiet.external_tags.view.can_edit()
        {
            return;
        }
        let Some(key) = self.quiet.external_tags.current_key.clone() else {
            return;
        };
        let Some(repo_id) = self.quiet.external_tags.current_repo_id.clone() else {
            return;
        };
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let Some((first_tag, first_remove)) = ops.first().cloned() else {
            return;
        };
        let batch_id = self.next_tag_batch_id();
        let mut q: std::collections::VecDeque<(String, bool)> = ops.into_iter().collect();
        q.pop_front();
        {
            let state = &mut self.quiet.external_tags;
            state.edit_queue = q;
            state.batch_succeeded.clear();
            state.batch_is_undo = is_undo;
            state.batch_id = batch_id;
            state.batch_library_root = Some(library_root);
            state.batch_key = Some(key);
            state.batch_repo_id = Some(repo_id);
            state.batch_current = None;
        }
        self.send_quiet_external_tag_op(first_tag, first_remove, cx);
    }

    /// 发送当前批次的一个外部本地标签操作；严格核对当前选区/批次绑定，只写库内元数据。
    pub(super) fn send_quiet_external_tag_op(&mut self, tag: String, remove: bool, cx: &mut Context<Self>) {
        if self.quiet.external_tags.pending_edit
            || !self.quiet_gallery_active()
            || !external_tags_supported(self)
        {
            return;
        }
        let Some(batch_id) = (self.quiet.external_tags.batch_id > 0)
            .then_some(self.quiet.external_tags.batch_id)
        else {
            return;
        };
        let Some(batch_key) = self.quiet.external_tags.batch_key.clone() else {
            return;
        };
        let Some(batch_repo) = self.quiet.external_tags.batch_repo_id.clone() else {
            return;
        };
        let Some(library_root) = self.quiet.external_tags.batch_library_root.clone() else {
            return;
        };
        if self.lib.as_ref().map(|lib| &lib.root) != Some(&library_root) {
            return;
        }
        let expected_sha256 = if remove {
            let Some(sha) = self.quiet.external_tags.view.expected_sha256() else {
                self.quiet.external_tags.reset_batch_runtime();
                cx.notify();
                return;
            };
            Some(sha.to_string())
        } else {
            self.quiet.external_tags.view.expected_sha256().map(str::to_string)
        };
        let Some(ix) = self.quiet.selected_single_index() else {
            return;
        };
        let Some(image) = self.quiet.flat.get(ix).cloned() else {
            return;
        };
        if image.is_video {
            return;
        }
        let Some(owner) = self.quiet.item_owner(ix) else {
            return;
        };
        let repo_mounted_taggable = owner.taggable()
            && self.quiet.repos.iter().any(|repo| {
                repo.id == owner.repo_id
                    && crate::state::external_search::source_kind_for_repo(repo.kind).is_some()
            });
        if !repo_mounted_taggable {
            return;
        }
        let key = ExternalTagKey {
            source_id: owner.source_id.clone(),
            rel: image.rel.clone(),
        };
        if key != batch_key
            || owner.repo_id != batch_repo
            || self.quiet.external_tags.current_key.as_ref() != Some(&key)
            || self.quiet.external_tags.current_repo_id.as_deref() != Some(owner.repo_id.as_str())
        {
            return;
        }
        let generation = self.quiet.external_tags.generation;
        let scope = self.space.scope();
        let state = &mut self.quiet.external_tags;
        state.pending_edit = true;
        state.batch_current = Some((tag.clone(), remove));
        self.bg.send(Job::ExternalFolderTagEdit {
            batch_id,
            library_root,
            repo_id: owner.repo_id,
            source_id: owner.source_id,
            root: owner.root,
            rel: image.rel,
            tag,
            remove,
            expected_sha256,
            scope,
            generation,
        });
        cx.notify();
    }

    /// 通知卡重试外部标签失败队列：仅同库、同图、核对可编辑时从断点继续剩余操作。
    pub(crate) fn retry_failed_external_tag_batch(
        &mut self,
        batch_id: u64,
        library_root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.lib.as_ref().map(|lib| &lib.root) != Some(&library_root) {
            self.show_notice(crate::i18n::t("已切换资料库，无法重试该标签修改").into());
            cx.notify();
            return;
        }
        if self.quiet.external_tags.pending_edit {
            self.show_notice(crate::i18n::t("正在修改标签，请稍候").into());
            cx.notify();
            return;
        }
        let Some(entry) = self
            .navigation
            .failed_external_tag_batches
            .iter()
            .find(|f| f.batch_id == batch_id && f.library_root == library_root)
            .cloned()
        else {
            return;
        };
        let (current_key, current_repo) = {
            let state = &self.quiet.external_tags;
            (state.current_key.clone(), state.current_repo_id.clone())
        };
        if current_key.as_ref() != Some(&entry.key)
            || current_repo.as_deref() != Some(entry.repo_id.as_str())
        {
            self.show_notice(crate::i18n::t("已切换图片，无法重试该外部标签修改").into());
            cx.notify();
            return;
        }
        if !self.quiet.external_tags.view.can_edit() {
            self.show_notice(crate::i18n::t("标签尚在核对，请稍候").into());
            cx.notify();
            return;
        }
        if !self.quiet_gallery_active() || !external_tags_supported(self) {
            return;
        }
        let Some(taken) = super::tag_batch::take_failed_external_tag_batch(
            &mut self.navigation.failed_external_tag_batches,
            &library_root,
            batch_id,
        ) else {
            return;
        };
        self.notices
            .remove_card(&super::tag_batch::external_tag_batch_notice_key(
                &library_root,
                batch_id,
            ));
        let ops: Vec<(String, bool)> = taken.remaining.into_iter().collect();
        self.start_quiet_external_tag_batch(ops, taken.is_undo, cx);
        cx.notify();
    }

}
