//! 外部 Folder 图片信息栏标签区块：复用主图库标签选择与移除交互，不新增全局入口。

use super::*;
use crate::state::quiet_external_tags::{
    ExternalTagKey, ExternalTagReplyCheck, ExternalTagView, tag_reply_is_current,
};
use crate::ui::quiet_gallery_view::QuietItemOwner;
use std::path::Path;

#[cfg(target_family = "wasm")]
pub(super) fn external_tags_supported(_app: &AppView) -> bool {
    false
}

#[cfg(not(target_family = "wasm"))]
pub(super) fn external_tags_supported(app: &AppView) -> bool {
    app.lib.is_some() && !app.fake_backend
}

impl AppView {
    /// 选中 Folder 单图时按需核对标签（仅选区变化触发一次，不在每帧读盘）。
    /// `owner` 来自当前视图项自身（筛选模式下可属于另一个已挂载 Folder）。
    pub(super) fn ensure_quiet_external_tags(
        &mut self,
        image: &fullfold_core::quiet_gallery::QuietImage,
        owner: &QuietItemOwner,
        cx: &mut Context<Self>,
    ) {
        self.request_quiet_external_tag_resolve(image, owner, false, cx);
    }

    /// 强制重新核对当前选中外部图片的标签（编辑失败或全局删标后使用）：
    /// 立即隐藏旧展示并推进代次作废旧回包，再按实际文件与存储重新核对。
    pub(super) fn recheck_quiet_external_tags(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.quiet.selected_single_index() else {
            self.quiet.external_tags.clear();
            cx.notify();
            return;
        };
        let Some(image) = self.quiet.flat.get(ix).cloned() else {
            self.quiet.external_tags.clear();
            cx.notify();
            return;
        };
        let Some(owner) = self.quiet.item_owner(ix) else {
            self.quiet.external_tags.clear();
            cx.notify();
            return;
        };
        self.request_quiet_external_tag_resolve(&image, &owner, true, cx);
    }

    fn request_quiet_external_tag_resolve(
        &mut self,
        image: &fullfold_core::quiet_gallery::QuietImage,
        owner: &QuietItemOwner,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let repo_mounted_taggable = owner.taggable()
            && self.quiet.repos.iter().any(|repo| {
                repo.id == owner.repo_id
                    && crate::state::external_search::repo_kind_supports_local_tags(repo.kind)
            });
        let eligible = external_tags_supported(self) && repo_mounted_taggable && !image.is_video;
        if !eligible {
            self.quiet.external_tags.clear();
            return;
        }
        let key = ExternalTagKey {
            source_id: owner.source_id.clone(),
            rel: image.rel.clone(),
        };
        if !force
            && self.quiet.external_tags.current_key.as_ref() == Some(&key)
            && self.quiet.external_tags.current_repo_id.as_deref() == Some(owner.repo_id.as_str())
        {
            return;
        }
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let generation = self
            .quiet
            .external_tags
            .begin_resolve(key, owner.repo_id.clone());
        self.bg.send(Job::ExternalFolderTagsResolve {
            library_root,
            repo_id: owner.repo_id.clone(),
            source_id: owner.source_id.clone(),
            root: owner.root.clone(),
            rel: image.rel.clone(),
            generation,
        });
        cx.notify();
    }

    /// 严格校验迟到回包是否仍属于当前库 / 当前 Folder 来源 / 当前选中单图 / 当前代次。
    fn external_tag_reply_current(
        &self,
        library_root: &Path,
        repo_id: &str,
        source_id: &str,
        rel: &str,
        generation: u64,
    ) -> bool {
        let Some(lib) = &self.lib else {
            return false;
        };
        if self.fake_backend || !self.quiet_gallery_active() {
            return false;
        }
        let Some(ix) = self.quiet.selected_single_index() else {
            return false;
        };
        let Some(image) = self.quiet.flat.get(ix) else {
            return false;
        };
        if image.is_video || image.rel != rel {
            return false;
        }
        let Some(owner) = self.quiet.item_owner(ix) else {
            return false;
        };
        let repo_mounted_taggable = owner.taggable()
            && self.quiet.repos.iter().any(|repo| {
                repo.id == owner.repo_id
                    && crate::state::external_search::repo_kind_supports_local_tags(repo.kind)
            });
        let reply_key = ExternalTagKey {
            source_id: source_id.to_string(),
            rel: rel.to_string(),
        };
        let check = ExternalTagReplyCheck {
            reply_generation: generation,
            state_generation: self.quiet.external_tags.generation,
            reply_key: &reply_key,
            current_key: self.quiet.external_tags.current_key.as_ref(),
            reply_repo_id: repo_id,
            active_repo_id: Some(owner.repo_id.as_str()),
            active_is_folder: repo_mounted_taggable,
            active_source_id: Some(owner.source_id.as_str()),
            reply_library_root: library_root,
            current_library_root: Some(lib.root.as_path()),
            selected_rel: Some(image.rel.as_str()),
        };
        tag_reply_is_current(&check)
    }

    pub(crate) fn handle_external_tag_message(
        &mut self,
        msg: crate::bg::Msg,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match msg {
            crate::bg::Msg::ExternalFolderTagsResolved {
                library_root,
                repo_id,
                source_id,
                rel,
                generation,
                result,
            } => {
                if !self.external_tag_reply_current(
                    &library_root, &repo_id, &source_id, &rel, generation,
                ) {
                    return;
                }
                self.quiet.external_tags.pending_edit = false;
                match result {
                    Ok(crate::bg::ExternalTagLookupOutcome::Untagged) => {
                        self.quiet.external_tags.view = ExternalTagView::Untagged;
                    }
                    Ok(crate::bg::ExternalTagLookupOutcome::Verified { tags, sha256 }) => {
                        self.quiet.external_tags.view = ExternalTagView::Verified { tags, sha256 };
                    }
                    Ok(crate::bg::ExternalTagLookupOutcome::Replaced { sha256 }) => {
                        // 旧标签隐藏，仅保留当前摘要供显式重新打标校验。
                        self.quiet.external_tags.view = ExternalTagView::Replaced { sha256 };
                    }
                    Ok(crate::bg::ExternalTagLookupOutcome::Hidden) => {
                        self.quiet.external_tags.view = ExternalTagView::Hidden;
                    }
                    Err(e) => {
                        self.quiet.external_tags.view = ExternalTagView::Hidden;
                        self.show_notice(e);
                    }
                }
                cx.notify();
            }
            crate::bg::Msg::ExternalFolderTagsEdited {
                batch_id,
                library_root,
                repo_id,
                source_id,
                rel,
                tag,
                remove,
                generation,
                result,
            } => {
                if !self.external_tag_reply_current(
                    &library_root, &repo_id, &source_id, &rel, generation,
                ) {
                    return;
                }
                let batch_matches = {
                    let st = &self.quiet.external_tags;
                    st.pending_edit
                        && st.batch_id == batch_id
                        && st.batch_library_root.as_deref() == Some(library_root.as_path())
                };
                if !batch_matches {
                    return;
                }
                let mut rerun_filter = false;
                match result {
                    Ok(write) => {
                        self.quiet.external_tags.pending_edit = false;
                        self.quiet.external_tags.batch_current = None;
                        self.quiet.external_tags.view = ExternalTagView::Verified {
                            tags: write.tags,
                            sha256: write.sha256,
                        };
                        // 索引已增量更新：刷新统一标签计数（侧栏与标签选择器），只查索引不扫盘。
                        self.request_external_tag_counts();
                        cloud_note_local_change!(self, cx);
                        if remove && self.quiet.folder_filter.active() {
                            let normalized = tag.trim().trim_start_matches('#').trim().to_lowercase();
                            rerun_filter = self
                                .quiet
                                .folder_filter
                                .selected_tags
                                .iter()
                                .any(|selected| selected == &normalized);
                        }
                        let is_undo = self.quiet.external_tags.batch_is_undo;
                        // 无论普通批次还是撤回批次，成功项都要计入本批结果，
                        // 撤回中途失败时才能准确反馈「已撤回 ok 项、fail 项失败」。
                        self.quiet.external_tags.batch_succeeded.push((tag.clone(), remove));
                        if let Some((nt, nr)) = self.quiet.external_tags.edit_queue.pop_front() {
                            self.send_quiet_external_tag_op(nt, nr, cx);
                        } else {
                            let done_ops =
                                std::mem::take(&mut self.quiet.external_tags.batch_succeeded);
                            let key = self.quiet.external_tags.batch_key.clone();
                            self.quiet.external_tags.reset_batch_runtime();
                            let now = web_time::Instant::now();
                            if is_undo {
                                self.notices.resolve_undo(crate::i18n::t("已撤销标签修改"), now);
                                self.show_notice(crate::i18n::t("已撤销标签修改").into());
                            } else if !done_ops.is_empty() {
                                if let Some(key) = key.or_else(|| self.quiet.external_tags.current_key.clone()) {
                                    self.push_undo_action(crate::UndoAction::ExternalTagsRestore {
                                        library_root: library_root.clone(),
                                        key,
                                        ops: done_ops,
                                    });
                                    self.notices.push_undo(crate::i18n::t("已更新标签").to_string(), now);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let is_undo = self.quiet.external_tags.batch_is_undo;
                        let done_ops =
                            std::mem::take(&mut self.quiet.external_tags.batch_succeeded);
                        let key = self
                            .quiet
                            .external_tags
                            .batch_key
                            .clone()
                            .or_else(|| self.quiet.external_tags.current_key.clone());
                        let batch_repo = self
                            .quiet
                            .external_tags
                            .batch_repo_id
                            .clone()
                            .unwrap_or_else(|| repo_id.clone());
                        let remaining = super::tag_batch::external_remaining_ops(
                            (tag.clone(), remove),
                            self.quiet.external_tags.edit_queue.drain(..),
                        );
                        let fail_count = remaining.len();
                        let ok_count = done_ops.len();
                        // 已成功项照常可撤回；撤回批次本身失败不再反向生成新撤销项。
                        if let Some(ops) = super::tag_batch::external_partial_undo_ops(&done_ops, is_undo)
                            && let Some(key) = key.clone()
                        {
                            self.push_undo_action(crate::UndoAction::ExternalTagsRestore {
                                library_root: library_root.clone(),
                                key,
                                ops,
                            });
                        }
                        if let Some(key) = key {
                            let failed_batch = super::tag_batch::FailedExternalTagBatch {
                                batch_id,
                                library_root: library_root.clone(),
                                key,
                                repo_id: batch_repo,
                                is_undo,
                                remaining,
                            };
                            super::tag_batch::upsert_failed_external_tag_batch(
                                &mut self.navigation.failed_external_tag_batches,
                                failed_batch,
                            );
                            let title = if is_undo {
                                if ok_count > 0 {
                                    crate::i18n::t("部分标签未撤回")
                                } else {
                                    crate::i18n::t("标签修改未撤回")
                                }
                            } else if ok_count > 0 {
                                crate::i18n::t("部分标签未保存")
                            } else {
                                crate::i18n::t("标签未保存")
                            };
                            let body = if is_undo && ok_count > 0 {
                                crate::i18n::tf(
                                    "已撤回 {ok} 项，{fail} 项失败：{err}",
                                    &[
                                        ("ok", ok_count.to_string()),
                                        ("fail", fail_count.to_string()),
                                        ("err", e.clone()),
                                    ],
                                )
                            } else if !is_undo && ok_count > 0 {
                                crate::i18n::tf(
                                    "已保存 {ok} 项（可撤销），{fail} 项失败：{err}",
                                    &[
                                        ("ok", ok_count.to_string()),
                                        ("fail", fail_count.to_string()),
                                        ("err", e.clone()),
                                    ],
                                )
                            } else {
                                crate::i18n::tf(
                                    "{fail} 项失败：{err}",
                                    &[("fail", fail_count.to_string()), ("err", e.clone())],
                                )
                            };
                            let notice_key = super::tag_batch::external_tag_batch_notice_key(
                                &library_root,
                                batch_id,
                            );
                            self.notify_important(
                                notice_key,
                                title,
                                body,
                                true,
                                Some(crate::ui::notifications::NoticeAction::RetryExternalTagBatch {
                                    batch_id,
                                    library_root: library_root.clone(),
                                }),
                            );
                        }
                        self.quiet.external_tags.reset_batch_runtime();
                        self.recheck_quiet_external_tags(cx);
                    }
                }
                if rerun_filter {
                    self.rerun_quiet_folder_filter_preserve_scroll(cx);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// 对当前 Folder 图片增删单个已有图库标签（单图关联；不是全局删除标签）。
    pub(super) fn toggle_quiet_external_tag(
        &mut self,
        tag: &str,
        remove: bool,
        cx: &mut Context<Self>,
    ) {
        if self.quiet.external_tags.pending_edit {
            return;
        }
        self.start_quiet_external_tag_batch(vec![(tag.to_string(), remove)], false, cx);
    }

    /// 信息栏标签区块：沿用主图库的药丸 + 移除 × + 「+」已有标签选择器。
    pub(super) fn render_quiet_external_tags(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let view = self.quiet.external_tags.view.clone();
        let pending = self.quiet.external_tags.pending_edit;
        let picker_open = self.quiet.external_tags.picker_open;
        let current = view.visible_tags().to_vec();
        let can_edit = view.can_edit();
        let edit_h = self.hover_value("qi:tags:edit");
        let mut sec = v_flex()
            .pt(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .gap(px(metrics::SPACE_8))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_label(crate::i18n::t("Fullfold 标签"), &p))
                    .when(can_edit && !pending, |row| {
                        row.child(
                            div()
                                .id("qi:tags:edit").relative().child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "qi:tags:edit".into()))
                                .px(px(6.))
                                .h(px(20.))
                                .rounded(px(crate::palette::RADIUS_CHIP))
                                .bg(alpha_mul(p.hover, edit_h))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(mix(p.text_tertiary, p.accent, edit_h))
                                .child(crate::i18n::t("编辑标签"))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("qi:tags:edit", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    let pos = ev.position();
                                    this.open_tag_popover(false, true, Some("qi:tags:edit"), (pos.x.into(), pos.y.into()), window, cx);
                                })),
                        )
                    }),
            );

        let mut row = h_flex().gap(px(6.)).flex_wrap().items_center();
        if current.is_empty() {
            let placeholder = match view {
                ExternalTagView::Loading => crate::i18n::t("读取标签中…"),
                ExternalTagView::Hidden => crate::i18n::t("标签不可用"),
                _ => crate::i18n::t("无标签"),
            };
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(placeholder),
            );
        }
        for tag in &current {
            let tag_rm = tag.clone();
            let key = format!("qitag:{tag}");
            let rm_key = format!("qitag:rm:{tag}");
            let hover = self.hover_value(&key);
            let rm_hover = self.hover_value(&rm_key);
            row = row.child(
                h_flex()
                    .id(key.clone())
                    .h(px(26.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(mix(p.subtle, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, hover))
                    .items_center()
                    .opacity(if pending { 0.5 } else { 1.0 })
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_BODY))
                            .text_color(p.text_secondary)
                            .child(format!("#{tag}")),
                    )
                    .child(
                        div()
                            .id(rm_key.clone())
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(alpha_mul(p.hover, rm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!pending, |d| d.cursor_pointer())
                            .child(icon_el(IconName::X, metrics::ICON_INLINE, p.text_tertiary))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&rm_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_quiet_external_tag(&tag_rm, true, cx);
                            })),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    })),
            );
        }
        if can_edit {
            let key = "qitag:add";
            let hover = self.hover_value(key);
            row = row.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if picker_open {
                        p.accent_soft
                    } else {
                        mix(p.subtle, p.hover, hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!pending, |d| d.cursor_pointer())
                    .opacity(if pending { 0.5 } else { 1.0 })
                    .child(icon_el(
                        IconName::Plus,
                        metrics::ICON_ROW,
                        if picker_open { p.accent } else { p.text_secondary },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qitag:add", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.quiet.external_tags.pending_edit {
                            return;
                        }
                        this.quiet.external_tags.picker_open =
                            !this.quiet.external_tags.picker_open;
                        cx.notify();
                    })),
            );
        }
        sec = sec.child(row);
        if can_edit || !current.is_empty() {
            sec = sec.child(
                div()
                    .text_size(px(metrics::TEXT_BADGE))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("标签只存在 Fullfold，原文件不变。")),
            );
        }

        if picker_open && can_edit {
            let mut picker = v_flex()
                .p(px(metrics::menu::PANEL_PAD))
                .gap(px(metrics::menu::ITEM_GAP))
                .rounded(px(metrics::menu::PANEL_RADIUS))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider);
            let tags = self.collection.tags.clone();
            if tags.is_empty() {
                picker = picker.child(
                    crate::ui::empty_state::empty_compact_hint(
                        crate::i18n::t("当前图库还没有标签，请在主图库新建后再添加").to_string(),
                        p.text_tertiary,
                    )
                    .px(px(metrics::menu::ROW_PAD_X))
                    .py(px(metrics::menu::SEP_PAD_Y)),
                );
            } else {
                let mut list = v_flex().id("qitag-pick-scroll").gap(px(metrics::menu::ITEM_GAP));
                for tc in &tags {
                    let key = format!("qitag:pick:{}", tc.name);
                    let hover = self.hover_value(&key);
                    let checked = current.iter().any(|t| t == &tc.name);
                    let name = tc.name.clone();
                    let p2 = self.palette;
                    list = list.child(
                        h_flex()
                            .id(key.clone())
                            .flex_shrink_0()
                            .h(px(metrics::menu::ROW_H))
                            .px(px(metrics::menu::ROW_PAD_X))
                            .rounded(px(metrics::menu::ROW_RADIUS))
                            .gap(px(metrics::SPACE_6))
                            .items_center()
                            .bg(if hover > 0.001 {
                                alpha_mul(p2.hover, hover)
                            } else {
                                transparent()
                            })
                            .when(!pending, |d| d.cursor_pointer())
                            .opacity(if pending { 0.5 } else { 1.0 })
                            .text_size(px(metrics::menu::FONT))
                            .font_weight(if checked {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if checked {
                                p2.text
                            } else {
                                mix(p2.text_secondary, p2.text, hover)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!("#{}", tc.name)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(metrics::TEXT_BADGE))
                                    .text_color(p2.text_tertiary)
                                    .child(fmt_num(tc.count)),
                            )
                            .child(
                                div()
                                    .w(px(metrics::ICON_ROW))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(checked, |d| {
                                        d.child(icon_el(IconName::Check, metrics::ICON_ROW, p2.accent))
                                    }),
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_quiet_external_tag(&name, checked, cx);
                            })),
                    );
                }
                let natural =
                    list_natural_height(tags.len(), metrics::menu::ROW_H, metrics::menu::ITEM_GAP);
                picker = picker.child(if natural > 210.0 {
                    list.max_h(px(210.)).overflow_y_scrollbar().into_any_element()
                } else {
                    list.into_any_element()
                });
            }
            sec = sec.child(picker);
        }
        sec
    }
}
