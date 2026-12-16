//! 外部 Folder 图片信息栏标签区块：复用主图库标签选择与移除交互，不新增全局入口。

use super::*;
use crate::state::quiet_external_tags::{
    ExternalTagKey, ExternalTagReplyCheck, ExternalTagView, tag_reply_is_current,
};
use fullfold_core::config::settings::ExternalRepoKind;
use std::path::{Path, PathBuf};

#[cfg(not(target_family = "wasm"))]
fn external_source_id(root: &Path) -> String {
    fullfold_core::external_tags::source_id_for_root(root)
}

#[cfg(target_family = "wasm")]
fn external_source_id(_root: &Path) -> String {
    String::new()
}

#[cfg(target_family = "wasm")]
fn external_tags_supported(_app: &AppView) -> bool {
    false
}

#[cfg(not(target_family = "wasm"))]
fn external_tags_supported(app: &AppView) -> bool {
    app.lib.is_some() && !app.fake_backend
}

impl AppView {
    /// 选中 Folder 单图时按需核对标签（仅选区变化触发一次，不在每帧读盘）。
    pub(super) fn ensure_quiet_external_tags(
        &mut self,
        image: &fullfold_core::quiet_gallery::QuietImage,
        repo: &crate::ui::quiet_gallery_view::QuietRepo,
        cx: &mut Context<Self>,
    ) {
        let eligible = external_tags_supported(self)
            && repo.kind == ExternalRepoKind::Folder
            && !image.is_video;
        if !eligible {
            self.quiet.external_tags.clear();
            return;
        }
        let source_id = external_source_id(Path::new(&repo.path));
        let key = ExternalTagKey {
            source_id: source_id.clone(),
            rel: image.rel.clone(),
        };
        if self.quiet.external_tags.current_key.as_ref() == Some(&key)
            && self.quiet.external_tags.current_repo_id.as_deref() == Some(repo.id.as_str())
        {
            return;
        }
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let generation = self
            .quiet
            .external_tags
            .begin_resolve(key, repo.id.clone());
        self.bg.send(Job::ExternalFolderTagsResolve {
            library_root,
            repo_id: repo.id.clone(),
            source_id,
            root: PathBuf::from(&repo.path),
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
        let Some(repo) = self.active_quiet_repo() else {
            return false;
        };
        let active_source = external_source_id(Path::new(&repo.path));
        let is_video = self
            .quiet
            .flat
            .iter()
            .find(|image| image.rel == rel)
            .map(|image| image.is_video)
            .unwrap_or(true);
        if is_video {
            return false;
        }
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
            active_repo_id: Some(repo.id.as_str()),
            active_is_folder: repo.kind == ExternalRepoKind::Folder,
            active_source_id: Some(active_source.as_str()),
            reply_library_root: library_root,
            current_library_root: Some(lib.root.as_path()),
            selection: &self.quiet.selection,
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
                    Ok(write) => {
                        self.quiet.external_tags.view = ExternalTagView::Verified {
                            tags: write.tags,
                            sha256: write.sha256,
                        };
                    }
                    Err(e) => {
                        // 写入失败或原图变化：保留旧展示，不假报成功。
                        self.show_notice(e);
                    }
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
        let state = &self.quiet.external_tags;
        if state.pending_edit || !state.view.can_edit() {
            return;
        }
        let Some(key) = state.current_key.clone() else {
            return;
        };
        let Some(repo_id) = state.current_repo_id.clone() else {
            return;
        };
        let expected_sha256 = if remove {
            let Some(sha) = state.view.expected_sha256() else {
                return;
            };
            Some(sha.to_string())
        } else {
            state.view.expected_sha256().map(str::to_string)
        };
        let generation = state.generation;
        if !self.quiet_gallery_active() || !external_tags_supported(self) {
            return;
        }
        let Some(repo) = self.active_quiet_repo().cloned() else {
            return;
        };
        if repo.id != repo_id || repo.kind != ExternalRepoKind::Folder {
            return;
        }
        if external_source_id(Path::new(&repo.path)) != key.source_id {
            return;
        }
        if self.quiet.selection.len() != 1 || self.quiet.selection[0] != key.rel {
            return;
        }
        let Some(image) = self
            .quiet
            .flat
            .iter()
            .find(|image| image.rel == key.rel && !image.is_video)
        else {
            return;
        };
        let _ = image;
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let scope = self.space.scope();
        self.quiet.external_tags.pending_edit = true;
        self.bg.send(Job::ExternalFolderTagEdit {
            library_root,
            repo_id,
            source_id: key.source_id,
            root: PathBuf::from(&repo.path),
            rel: key.rel,
            tag: tag.to_string(),
            remove,
            expected_sha256,
            scope,
            generation,
        });
        cx.notify();
    }

    /// 信息栏标签区块：沿用主图库的药丸 + 移除 × + 「+」已有标签选择器。
    pub(super) fn render_quiet_external_tags(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let view = self.quiet.external_tags.view.clone();
        let pending = self.quiet.external_tags.pending_edit;
        let picker_open = self.quiet.external_tags.picker_open;
        let current = view.visible_tags().to_vec();
        let can_edit = view.can_edit();
        let mut sec = v_flex()
            .gap(px(metrics::SPACE_8))
            .child(section_label(crate::i18n::t("标签"), &p));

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
                    .pr(px(6.))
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
                    div()
                        .px(px(metrics::menu::ROW_PAD_X))
                        .py(px(metrics::menu::SEP_PAD_Y))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("当前图库还没有标签，请在主图库新建后再添加")),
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
