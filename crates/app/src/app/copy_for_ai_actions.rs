//! 一键「复制给 Agent」动作：从图库 / 剪藏阅读器 / 文件夹 / 标签 / 外部只读图库
//! 生成引用文本、写入剪贴板并弹出底部轻 Toast。

use crate::copy_for_ai::{
    apple_readonly_ref, format_item, format_read_only, format_tag, item_ref_from_detail,
    item_ref_from_summary, library_ref, read_only_ref_from_path, read_only_ref_from_quiet,
    read_only_ref_from_summary, CopyAiSummary,
};
use crate::*;
use fullfold_core::Backend;
use fullfold_core::ai_ref::{AiItemRef, AiLibraryRef, AiReadOnlyImageRef};

impl AppView {
    fn copy_ai_quarantine_reason(
        &self,
        id: &str,
        kind: ItemKind,
    ) -> Option<fullfold_core::QuarantineReason> {
        if kind != ItemKind::Article {
            return None;
        }
        let backend = self
            .bg
            .shared_backend
            .lock()
            .ok()
            .and_then(|guard| guard.clone())?;
        backend
            .article(&id.to_string())
            .ok()
            .and_then(|doc| doc.quarantine)
    }

    fn ai_library(&self) -> Option<AiLibraryRef> {
        self.lib.as_ref().map(|lib| library_ref(&lib.root))
    }

    fn ai_library_or_notice(&mut self, cx: &mut Context<Self>) -> Option<AiLibraryRef> {
        let library = self.ai_library();
        if library.is_none() {
            self.show_notice(crate::i18n::t("请先打开一个图库").into());
            cx.notify();
        }
        library
    }

    fn copy_ai_text(&mut self, text: String, notice: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
            cx.notify();
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_notice(notice);
        cx.notify();
    }

    pub(crate) fn copy_ai_notice_for_internal(summary: CopyAiSummary, primary: Option<&AiItemRef>) -> String {
        let total = summary.images + summary.clips + summary.readonly;
        if summary.readonly == total && total > 0 {
            return crate::i18n::tf(
                "已复制 {} 项只读图片引用给 Agent",
                &[("0", total.to_string())],
            );
        }
        if summary.images == total && total > 0 {
            return crate::i18n::tf(
                "已复制 {} 项图片引用给 Agent",
                &[("0", total.to_string())],
            );
        }
        if summary.clips == total && total > 0 {
            if total == 1 {
                return crate::i18n::t("已复制剪藏引用给 Agent").to_string();
            }
            return crate::i18n::tf(
                "已复制 {} 项剪藏引用给 Agent",
                &[("0", total.to_string())],
            );
        }
        let _ = primary;
        crate::i18n::tf("已复制 {} 项引用给 Agent", &[("0", total.to_string())])
    }

    /// 快捷键命令 `item.copy_ai` 的分发入口。
    pub(crate) fn dispatch_copy_ai_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        self.copy_for_ai_current(cx);
        true
    }

    /// 快捷键 / 菜单：复制当前上下文的 AI 引用（剪藏阅读器 > 只读图库 > 图库选区 / 预览）。
    pub(crate) fn copy_for_ai_current(&mut self, cx: &mut Context<Self>) {
        if self.reader_scope_open() && self.clip_reader.is_some() {
            self.copy_ai_clip(cx);
            return;
        }
        if self.quiet_gallery_active() {
            self.copy_ai_quiet_selection(cx);
            return;
        }
        if self.modal.overlay.is_some() {
            self.copy_ai_detail_preview(cx);
            return;
        }
        let ids = self.collection.selection.clone();
        if !ids.is_empty() {
            self.copy_ai_selection(&ids, cx);
            return;
        }
        if let Some(ix) = self.gallery_target_index() {
            if let Some(item) = self.collection.items.get(ix).cloned() {
                self.copy_ai_selection(&[item.id], cx);
                return;
            }
        }
        self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
        cx.notify();
    }

    /// 图库单图 / 多选（含融合搜索里的外部只读命中）。
    pub(crate) fn copy_ai_selection(&mut self, ids: &[ItemId], cx: &mut Context<Self>) {
        let library = if ids
            .iter()
            .any(|id| self.collection.items.iter().any(|item| &item.id == id && item.origin.is_none()))
        {
            self.ai_library_or_notice(cx)
        } else {
            self.ai_library()
        };
        let trashed = self.navigation.nav == NavSel::Trash;
        let mut blocks: Vec<String> = Vec::new();
        let mut summary = CopyAiSummary::default();
        for id in ids {
            let summary_item = self.collection.items.iter().find(|item| &item.id == id).cloned();
            if let Some(item) = summary_item {
                if let Some(readonly) = read_only_ref_from_summary(&item) {
                    blocks.push(format_read_only(&readonly));
                    summary.add_readonly();
                    continue;
                }
                let Some(library) = library.as_ref() else { continue };
                let mut item_ref = item_ref_from_summary(&item, trashed);
                item_ref.quarantine = self.copy_ai_quarantine_reason(&item.id, item.kind);
                summary.add_internal(item.kind);
                blocks.push(format_item(library, &item_ref));
                continue;
            }
            // 详情接口已取回完整条目但列表还未刷新时兜底。
            if let Some(item) = self.collection.sel_items.iter().find(|item| &item.id == id).cloned() {
                let Some(library) = library.as_ref() else { continue };
                let quarantine = self.copy_ai_quarantine_reason(&item.id, item.kind);
                let item_ref = item_ref_from_detail(&item, trashed, quarantine);
                summary.add_internal(item.kind);
                blocks.push(format_item(library, &item_ref));
            }
        }
        let notice = Self::copy_ai_notice_for_internal(summary, None);
        self.copy_ai_text(blocks.join("\n\n"), notice, cx);
    }

    /// 剪藏阅读器当前文章（`…` 菜单与阅读器快捷键）。
    pub(crate) fn copy_ai_clip(&mut self, cx: &mut Context<Self>) {
        let Some((item, quarantine)) = self.clip_reader.as_ref().and_then(|clip| {
            clip.item
                .clone()
                .map(|item| (item, clip.quarantine))
        }) else {
            self.show_notice(crate::i18n::t("条目还在加载，稍后再试").into());
            cx.notify();
            return;
        };
        let Some(library) = self.ai_library_or_notice(cx) else {
            return;
        };
        let item_ref = item_ref_from_detail(&item, false, quarantine);
        let text = format_item(&library, &item_ref);
        let mut summary = CopyAiSummary::default();
        summary.add_internal(item.kind);
        let notice = Self::copy_ai_notice_for_internal(summary, Some(&item_ref));
        self.copy_ai_text(text, notice, cx);
    }

    /// 侧栏文件夹右键：固定带 `--folder-id`，同名文件夹不查串。
    pub(crate) fn copy_ai_folder(
        &mut self,
        id: &FolderId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(library) = self.ai_library_or_notice(cx) else {
            return;
        };
        let folder = self.collection.folders.iter().find(|folder| &folder.id == id);
        let count = folder.map(|folder| folder.item_count).unwrap_or(0);
        let name = folder.map(|folder| folder.name.clone()).unwrap_or_else(|| name.to_string());
        let text = fullfold_core::ai_ref::folder_reference(&library, id, &name, count);
        let notice = crate::i18n::tf(
            "已复制文件夹「{name}」引用给 Agent",
            &[("name", name)],
        );
        self.copy_ai_text(text, notice, cx);
    }

    /// 侧栏标签右键：`--tag` 含特殊字符自动安全转义。
    pub(crate) fn copy_ai_tag(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(library) = self.ai_library_or_notice(cx) else {
            return;
        };
        let count = self
            .collection
            .tags
            .iter()
            .find(|tag| tag.name.eq_ignore_ascii_case(name))
            .map(|tag| tag.count)
            .or_else(|| {
                self.collection
                    .base_tags
                    .iter()
                    .find(|tag| tag.name.eq_ignore_ascii_case(name))
                    .map(|tag| tag.count)
            })
            .unwrap_or(0);
        let text = format_tag(&library, name, count);
        let notice = crate::i18n::tf("已复制标签「{name}」引用给 Agent", &[("name", name.to_string())]);
        self.copy_ai_text(text, notice, cx);
    }

    /// 外部只读图库菜单：只复制真实只读路径与来源说明。
    pub(crate) fn copy_ai_readonly_path(
        &mut self,
        path: PathBuf,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let (kind, repo_name) = self
            .active_quiet_repo()
            .map(|repo| (repo.kind, Some(repo.name.clone())))
            .unwrap_or((fullfold_core::config::settings::ExternalRepoKind::Folder, None));
        let image = read_only_ref_from_path(kind, repo_name.as_deref(), name, Some(path));
        let text = format_read_only(&image);
        let notice = crate::i18n::t("已复制只读图片引用给 Agent").to_string();
        self.copy_ai_text(text, notice, cx);
    }

    /// iCloud / Apple 照片：系统照片库无普通磁盘路径，保留资源 ID 与来源说明。
    pub(crate) fn copy_ai_apple_image(
        &mut self,
        local_id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let repo_name = self.active_quiet_repo().map(|repo| repo.name.clone());
        let image = apple_readonly_ref(repo_name.as_deref(), name, local_id);
        let text = format_read_only(&image);
        let notice = crate::i18n::t("已复制只读图片引用给 Agent").to_string();
        self.copy_ai_text(text, notice, cx);
    }

    /// 外部只读图库（Quiet / Obsidian / Folder / Eagle / Apple 照片）当前选区。
    pub(crate) fn copy_ai_quiet_selection(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_quiet_repo().cloned();
        let kind = repo
            .as_ref()
            .map(|repo| repo.kind)
            .unwrap_or(fullfold_core::config::settings::ExternalRepoKind::Folder);
        let repo_name = repo.as_ref().map(|repo| repo.name.clone());
        let keys = if self.quiet.selection.is_empty() {
            self.quiet
                .selected_flat_index()
                .and_then(|ix| self.quiet.item_key(ix))
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            self.quiet.selection.clone()
        };
        let mut refs: Vec<AiReadOnlyImageRef> = Vec::new();
        for ix in 0..self.quiet.flat.len() {
            let Some(key) = self.quiet.item_key(ix) else { continue };
            if !keys.iter().any(|selected| selected == &key) {
                continue;
            }
            let Some(image) = self.quiet.flat.get(ix) else { continue };
            let root = self.quiet.item_root(ix).or_else(|| self.quiet.root.clone());
            let image = if self.quiet.folder_filter_results_applied() {
                // 筛选视图的条目下标与 flat 可能不同：优先按 rel 找回真实图片。
                let rel = key.rsplit('|').next().unwrap_or(&key);
                self.quiet
                    .flat
                    .iter()
                    .find(|candidate| candidate.rel == rel)
                    .cloned()
                    .unwrap_or_else(|| image.clone())
            } else {
                image.clone()
            };
            refs.push(read_only_ref_from_quiet(
                &image,
                Some(kind),
                repo_name.as_deref(),
                root.as_deref(),
            ));
        }
        if refs.is_empty() {
            self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
            cx.notify();
            return;
        }
        let text = refs
            .iter()
            .map(format_read_only)
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut summary = CopyAiSummary::default();
        for _ in &refs {
            summary.add_readonly();
        }
        let notice = Self::copy_ai_notice_for_internal(summary, None);
        self.copy_ai_text(text, notice, cx);
    }

    /// 详情 / 快看当前预览对象（主图库内部条目或外部只读图库图片）。
    pub(crate) fn copy_ai_detail_preview(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.modal.overlay.as_ref().map(|ov| ov.index) else {
            return;
        };
        match self.preview_source() {
            PreviewSource::Gallery => {
                let Some(item) = self.collection.items.get(index).cloned() else {
                    self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
                    cx.notify();
                    return;
                };
                self.copy_ai_selection(&[item.id], cx);
            }
            PreviewSource::Quiet => {
                let Some(image) = self.quiet.flat.get(index).cloned() else {
                    self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
                    cx.notify();
                    return;
                };
                let repo = self.active_quiet_repo().cloned();
                let kind = repo
                    .as_ref()
                    .map(|repo| repo.kind)
                    .unwrap_or(fullfold_core::config::settings::ExternalRepoKind::Folder);
                let repo_name = repo.as_ref().map(|repo| repo.name.clone());
                let root = self.quiet.item_root(index).or_else(|| self.quiet.root.clone());
                let image = read_only_ref_from_quiet(
                    &image,
                    Some(kind),
                    repo_name.as_deref(),
                    root.as_deref(),
                );
                let text = format_read_only(&image);
                self.copy_ai_text(
                    text,
                    crate::i18n::t("已复制只读图片引用给 Agent").to_string(),
                    cx,
                );
            }
        }
    }

    /// 复制当前选区（单张）的真实文件路径（菜单「复制文件路径」）。
    pub(crate) fn copy_item_file_paths(&mut self, ids: &[ItemId], cx: &mut Context<Self>) {
        let Some(library) = self.ai_library_or_notice(cx) else {
            return;
        };
        let trashed = self.navigation.nav == NavSel::Trash;
        let mut paths: Vec<String> = Vec::new();
        for id in ids {
            if let Some(item) = self.collection.items.iter().find(|item| &item.id == id) {
                if let Some(readonly) = read_only_ref_from_summary(item) {
                    if let Some(path) = readonly.path {
                        paths.push(path.display().to_string());
                    }
                    continue;
                }
                let item_ref = item_ref_from_summary(item, trashed);
                paths.push(fullfold_core::ai_ref::item_file_path(&item_ref, &library).display().to_string());
            }
        }
        if paths.is_empty() {
            self.show_notice(crate::i18n::t("当前没有可复制的条目").into());
            cx.notify();
            return;
        }
        self.copy_ai_text(
            paths.join("\n"),
            crate::i18n::t("已复制文件路径").to_string(),
            cx,
        );
    }
}
