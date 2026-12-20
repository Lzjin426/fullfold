//! Quiet 图片的右侧信息栏：与主图库同一 308px 原生分栏，只读展示图片元信息，
//! 提供「导入到图库」与「在文件管理器显示」。

use super::*;
use crate::bg::Job;
use crate::palette::inner_border_radius;
use crate::ui::skeleton;
use std::path::PathBuf;

impl AppView {
    pub(crate) fn render_quiet_inspector(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = self.chrome.inspector_spring.value.max(0.0);
        let mut outer = v_flex()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .when(width > 0.5, |d| d.border_l_1().border_color(p.divider))
            .overflow_hidden();
        if width < 0.5 || self.apple_display_unverified() {
            return outer;
        }

        let selected = self.quiet.selection.len();
        let header_title = if selected > 1 {
            crate::i18n::tf("已选 {selected} 项", &[("selected", format!("{}", selected))])
        } else {
            crate::i18n::t("信息").to_string()
        };
        let mut header = h_flex()
            .h(px(52.))
            .px(px(16.))
            .gap(px(6.))
            .when(crate::platform::caps().window_controls_on_right, |d| {
                d.pr(px(crate::platform::caps::topbar_right_inset(16.)))
            })
            .flex_shrink_0()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(metrics::LH_TITLE))
                    .text_color(p.text)
                    .child(header_title),
            );
        if selected > 1 {
            header = header.child(
                self.inspector_header_icon_btn("qi:hdr:clear-multi", IconName::X, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.quiet.selection.clear();
                        this.quiet.anchor_rel = None;
                        this.quiet.external_tags.clear();
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    })),
            );
        }
        outer = outer.child(header);

        let mut col = v_flex()
            .id("quiet-insp-scroll")
            .px(px(16.))
            .pb(px(20.))
            .gap(px(metrics::SPACE_12))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();

        if selected == 0 {
            self.quiet.external_tags.clear();
            if crate::ui::quiet_gallery_view::apple_limited_hint_visible(
                self.is_apple_repo_active(),
                self.quiet.apple.permission,
            ) {
                outer = outer.child(div().px(px(16.)).child(self.apple_limited_access_hint(cx)));
            }
            col = col.child(
                div()
                    .pt(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("选择图片以查看详细信息")),
            );
            return outer.child(col);
        }

        let selected_indices = self.quiet.selected_indices();
        let items: Vec<(
            usize,
            fullfold_core::quiet_gallery::QuietImage,
            PathBuf,
            Option<crate::ui::quiet_gallery_view::QuietItemOwner>,
        )> = selected_indices
            .iter()
            .filter_map(|&ix| {
                let image = self.quiet.flat.get(ix)?.clone();
                let root = self.quiet.item_root(ix)?;
                let owner = self.quiet.item_owner(ix);
                Some((ix, image, root, owner))
            })
            .collect();
        if items.is_empty() {
            self.quiet.external_tags.clear();
            return outer.child(col);
        }
        let selected = items.len();

        if selected == 1 {
            if let Some((_, image, _, Some(owner))) = items.first() {
                self.ensure_quiet_external_tags(image, owner, cx);
            } else {
                self.quiet.external_tags.clear();
            }
        } else {
            self.quiet.external_tags.clear();
        }

        let source_kind = items
            .first()
            .and_then(|(_, _, _, owner)| owner.as_ref())
            .and_then(|owner| {
                self.quiet
                    .repos
                    .iter()
                    .find(|repo| repo.id == owner.repo_id)
                    .map(|repo| repo.kind)
            })
            .or_else(|| self.active_quiet_repo().map(|repo| repo.kind))
            .unwrap_or(fullfold_core::config::settings::ExternalRepoKind::Quiet);
        let source_readonly_label = match source_kind {
            fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
                crate::i18n::t("iCloud 照片 · 原件只读")
            }
            fullfold_core::config::settings::ExternalRepoKind::Quiet => {
                crate::i18n::t("Quiet 素材库 · 原件只读")
            }
            fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                crate::i18n::t("Obsidian 仓库 · 原件只读")
            }
            fullfold_core::config::settings::ExternalRepoKind::Eagle => {
                crate::i18n::t("Eagle 图库 · 原件只读")
            }
            _ => crate::i18n::t("本机文件夹 · 原件只读"),
        };

        if crate::ui::quiet_gallery_view::apple_limited_hint_visible(
            source_kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos,
            self.quiet.apple.permission,
        ) {
            outer = outer.child(div().px(px(16.)).child(self.apple_limited_access_hint(cx)));
        }

        // ---- 顶部固定操作条（与主图库信息栏对齐）----
        let import_label = if selected > 1 {
            crate::i18n::tf("导入 {selected} 张", &[("selected", format!("{selected}"))])
        } else {
            crate::i18n::t("导入到图库").to_string()
        };
        let mut pinned_btns = vec![
            self.insp_action_btn("qi:import", IconName::Download, &import_label, false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qi:import", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    if this.quiet.selection.len() > 1 {
                        this.open_quiet_batch_menu(ev.position(), cx);
                    } else if let Some(ix) = this.quiet.selected_single_index()
                        && let Some(image) = this.quiet.flat.get(ix).cloned()
                    {
                        let kind = this
                            .quiet
                            .item_owner(ix)
                            .and_then(|o| this.quiet.repos.iter().find(|r| r.id == o.repo_id).map(|r| r.kind))
                            .or_else(|| this.active_quiet_repo().map(|r| r.kind));
                        if kind == Some(fullfold_core::config::settings::ExternalRepoKind::ApplePhotos) {
                            this.open_apple_import_menu(
                                image.source_id,
                                image.name,
                                image.is_video,
                                ev.position(),
                                cx,
                            );
                        } else if let Some(root) = this.quiet.item_root(ix) {
                            let abs = image.abs_path(&root);
                            this.open_quiet_import_menu(abs, image.name, ev.position(), cx);
                        }
                    }
                })),
        ];
        if source_kind != fullfold_core::config::settings::ExternalRepoKind::ApplePhotos {
            pinned_btns.push(
                self.insp_action_btn("qi:reveal", IconName::FolderOpen, crate::i18n::t("定位"), false)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qi:reveal", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let target = this.quiet.selected_indices().into_iter().find_map(|ix| {
                            let root = this.quiet.item_root(ix)?;
                            this.quiet.flat.get(ix).map(|image| image.abs_path(&root))
                        });
                        if let Some(path) = target {
                            this.bg.send(Job::RevealPath { path });
                        }
                        cx.notify();
                    })),
            );
        }
        outer = outer.child(
            h_flex()
                .px(px(16.))
                .pb(px(12.))
                .gap(px(6.))
                .flex_shrink_0()
                .children(pinned_btns),
        );

        let row = |label: &str, value: AnyElement| {
            v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(metrics::TEXT_BADGE))
                        .text_color(p.text_tertiary)
                        .child(label.to_string()),
                )
                .child(value)
        };
        let value_style = |text: String| {
            div()
                .min_w(px(0.))
                .text_size(px(metrics::TEXT_CAPTION))
                .line_height(relative(metrics::LH_BODY))
                .text_color(p.text_secondary)
                .child(text)
        };

        if selected > 1 {
            let total: u64 = items.iter().map(|(_, image, _, _)| image.size).sum();
            let pile_items: Vec<(usize, fullfold_core::quiet_gallery::QuietImage, PathBuf)> = items
                .iter()
                .take(4)
                .map(|(ix, img, root, _)| (*ix, img.clone(), root.clone()))
                .collect();
            let count = pile_items.len();
            let card_size = 64.0f32;
            let step_x = if count >= 4 { 26.0f32 } else { 32.0f32 };
            let pile_w = card_size + count.saturating_sub(1) as f32 * step_x;
            let mut thumbs = div().relative().h(px(76.)).w(px(pile_w));
            for (i, (flat_ix, image, root)) in pile_items.into_iter().enumerate() {
                let eagle = self.quiet_image_is_eagle(flat_ix);
                let thumb = self.quiet.thumbs.thumb(&image, flat_ix, &root, &self.bg, 512, eagle);
                let has_thumb = thumb.is_some();
                let offset_y = if i % 2 == 0 { 6.0 } else { 2.0 };
                thumbs = thumbs.child(
                    div()
                        .absolute()
                        .left(px(i as f32 * step_x))
                        .top(px(offset_y))
                        .w(px(card_size))
                        .h(px(card_size))
                        .rounded(px(10.))
                        .when(!has_thumb, |d| d.bg(skeleton::skeleton_base(&p)))
                        .border_2()
                        .border_color(if p.is_dark {
                            crate::palette::with_alpha(0x4A4C51, 1.0)
                        } else {
                            white()
                        })
                        .shadow(pill_shadow(p.is_dark))
                        .overflow_hidden()
                        .children(thumb.map(|path| {
                            crate::ui::widgets::asset_img(path.as_path())
                                .size_full()
                                .rounded(px(inner_border_radius(10.0, 2.0)))
                                .object_fit(ObjectFit::Cover)
                                .image_cache(&self.library.image_cache)
                        })),
                );
            }
            col = col.child(
                v_flex()
                    .w_full()
                    .py(px(6.))
                    .gap(px(metrics::SPACE_6))
                    .items_center()
                    .child(thumbs)
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::tf(
                                "{selected} 张 · 共 {}",
                                &[
                                    ("selected", format!("{selected}")),
                                    ("0", crate::fake::fmt_size(total)),
                                ],
                            )),
                    )
                    .child(
                        div()
                            .id("qi:view-selected")
                            .px(px(8.))
                            .h(px(24.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, self.hover_value("qi:view-selected")))
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.accent)
                            .child(crate::i18n::tf("查看已选 {} 张", &[("0", selected.to_string())]))
                            .child(icon_el(IconName::ChevronRight, 12., p.accent))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("qi:view-selected", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                let pos = ev.position();
                                this.open_selection_list_popover(true, (pos.x.into(), pos.y.into()), cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_BADGE))
                            .text_color(p.text_tertiary)
                            .child(source_readonly_label),
                    ),
            );
        } else if let Some((flat_ix, image, root, _item_owner)) = items.first() {
            // 预览卡：真实缩略图；iCloud 云端 / 加载中 / 失败态改走主稿胶囊占位（可单张加载或重试）。
            let flat_ix = *flat_ix;
            let root = root.clone();
            let eagle = self.quiet_image_is_eagle(flat_ix);
            let thumb_key = image.thumb_source(&root);
            let cloud = self.quiet.thumbs.cloud(&(thumb_key.clone(), 512));
            let failed = self.quiet.thumbs.failed(&(thumb_key.clone(), 512));
            let thumb = self
                .quiet
                .thumbs
                .thumb(image, flat_ix, &root, &self.bg, 512, eagle);
            let has_thumb = thumb.is_some();
            let apple_placeholder = if source_kind
                == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            {
                self.apple_info_placeholder(image, &thumb_key, 512, has_thumb, cloud, failed, p, cx)
            } else {
                None
            };
            let placeholder_active = apple_placeholder.is_some();
            let preview_local_id = image.source_id.clone();
            let mut preview = div()
                .id("qi:preview")
                .relative()
                .w_full()
                .h(px(160.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .overflow_hidden()
                .border_1()
                .border_color(p.card_border)
                .cursor_pointer()
                .when(thumb.is_none(), |d| d.bg(skeleton::skeleton_base(&p)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if placeholder_active {
                        this.load_apple_card_preview(&preview_local_id, cx);
                    } else {
                        this.open_quiet_quicklook(flat_ix, window, cx);
                    }
                }));
            if let Some(path) = thumb {
                preview = preview.child(
                    img(path.as_path())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(inner_border_radius(
                            crate::palette::RADIUS_CARD,
                            1.0,
                        )))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.library.image_cache),
                );
            }
            preview = preview.children(apple_placeholder);
            col = col.child(preview);
            col = col.child(
                v_flex()
                    .mt(px(4.))
                    .gap(px(3.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(15.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(1.45))
                            .text_color(p.text)
                            .child(image.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(source_readonly_label),
                    ),
            );
            if source_kind != fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
                && source_kind != fullfold_core::config::settings::ExternalRepoKind::Eagle
                && !image.is_video
            {
                col = col.child(self.render_quiet_external_tags(cx));
            }
            let dims = if image.width > 0 && image.height > 0 {
                format!("{} × {} px", image.width, image.height)
            } else {
                crate::i18n::t("尺寸未知").to_string()
            };
            col = col.child(row(
                crate::i18n::t("尺寸"),
                value_style(dims).into_any_element(),
            ));
            col = col.child(row(
                crate::i18n::t("大小"),
                value_style(if image.size > 0 {
                    crate::fake::fmt_size(image.size)
                } else {
                    "—".to_string()
                })
                .into_any_element(),
            ));
            if image.is_video {
                col = col.child(row(
                    crate::i18n::t("时长"),
                    value_style(
                        fullfold_core::quiet_gallery::format_duration_ms(image.duration_ms)
                            .unwrap_or_else(|| "—".to_string()),
                    )
                    .into_any_element(),
                ));
            }
            // Quiet 仓库按「图片 → 所属文档」展示；Obsidian / 本机文件夹没有文档语义，
            // 只说明来源类型，避免误导成「未归类文档」。
            if source_kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos {
                col = col.child(row(
                    crate::i18n::t("来源"),
                    value_style(crate::i18n::t("iCloud 照片（只读）").to_string())
                        .into_any_element(),
                ));
            } else if source_kind == fullfold_core::config::settings::ExternalRepoKind::Quiet {
                let owner = self.quiet.owners.get(&image.rel).cloned();
                let owner_value = match owner.as_deref() {
                    Some(doc) => {
                        let path = std::path::Path::new(doc);
                        let title = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| doc.to_string());
                        let folder = path
                            .parent()
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_default();
                        let doc = doc.to_string();
                        let hover = self.hover_value("qi:owner");
                        let mut link = v_flex()
                            .id("qi:owner")
                            .relative()
                            .min_w(px(0.))
                            .gap(px(1.))
                            .rounded(px(5.))
                            .px(px(4.))
                            .mx(px(-4.))
                            .cursor_pointer()
                            .bg(crate::palette::alpha_mul(p.hover, hover))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("qi:owner", if *h { 1. } else { 0. });
                                if *h {
                                    this.tip_enter("inspector", "qi:owner");
                                } else {
                                    this.tip_leave("inspector", "qi:owner");
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.tip_press("inspector", "qi:owner");
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_quiet_owner_doc(doc.clone(), cx);
                            }));
                        let title_row = h_flex()
                            .min_w(px(0.))
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_ellipsis()
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .text_color(p.accent)
                                    .child(title),
                            )
                            .child(icon_el(
                                IconName::ExternalLink,
                                11.,
                                crate::palette::alpha_mul(p.accent, 0.62),
                            ));
                        if !folder.is_empty() {
                            link = link.child(
                                div()
                                    .min_w(px(0.))
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(folder),
                            );
                        }
                        link = with_icon_tip(
                            link,
                            &p,
                            self.active_tip(),
                            "qi:owner",
                            TipPlacement::AboveLeft,
                            crate::i18n::t("在 Quiet 中打开"),
                            None,
                        );
                        link.child(title_row).into_any_element()
                    }
                    None => {
                        value_style(crate::i18n::t("未归类（没有文档引用）").to_string()).into_any_element()
                    }
                };
                col = col.child(row(crate::i18n::t("所在文档"), owner_value));
            } else {
                let source = match source_kind {
                    fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                        crate::i18n::t("Obsidian 仓库（默认素材/附件目录）")
                    }
                    fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
                        crate::i18n::t("iCloud 照片（只读）")
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Eagle => {
                        crate::i18n::t("Eagle 图库（只读）")
                    }
                    _ => crate::i18n::t("本机文件夹（只读）"),
                };
                col = col.child(row(
                    crate::i18n::t("来源"),
                    value_style(source.to_string()).into_any_element(),
                ));
                if source_kind == fullfold_core::config::settings::ExternalRepoKind::Eagle {
                    if !image.source_folder.is_empty() {
                        col = col.child(row(
                            crate::i18n::t("来源文件夹"),
                            value_style(image.source_folder.clone()).into_any_element(),
                        ));
                    }
                    if !image.source_tags.is_empty() {
                        col = col.child(row(
                            crate::i18n::t("来源标签（只读）"),
                            value_style(image.source_tags.join("  ")).into_any_element(),
                        ));
                    }
                }
            }
            if source_kind != fullfold_core::config::settings::ExternalRepoKind::ApplePhotos {
                let abs = if root.as_os_str().is_empty() {
                    String::new()
                } else {
                    image.abs_path(&root).display().to_string()
                };
                col = col.child(row(crate::i18n::t("本地路径"), value_style(abs).into_any_element()));
            }
        }

        outer.child(col)
    }

    /// 「所在文档」链接：直接通过 `quiet open` 唤起 Quiet 对应文档标签页。
    ///
    /// 本机没有 CLI 或文档文件已失联时，温和提示并在系统文件管理器中兜底定位，
    /// 绝不静默无反应。传参规则见 `quiet_cli::open_doc_target`（去 `.xml`/`.md`）。
    pub(crate) fn open_quiet_owner_doc(&mut self, doc: String, cx: &mut Context<Self>) {
        let Some(root) = self.quiet.root.clone() else {
            return;
        };
        let mut path = root.clone();
        for part in doc.split('/') {
            if !part.is_empty() && part != "." {
                path.push(part);
            }
        }
        let title = std::path::Path::new(&doc)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc.clone());
        match crate::quiet_cli::quiet_open_plan(crate::quiet_cli::find_quiet_bin(), path.is_file()) {
            crate::quiet_cli::QuietOpenPlan::Open(bin) => {
                self.bg.send(Job::QuietOpenDoc {
                    bin,
                    library: Some(root),
                    doc: crate::quiet_cli::open_doc_target(&doc),
                    fallback_path: Some(path),
                });
                self.show_notice(crate::i18n::tf("正在 Quiet 中打开「{title}」…", &[("title", format!("{}", title))]));
            }
            crate::quiet_cli::QuietOpenPlan::Reveal(message) => {
                self.show_notice(message.to_string());
                let reveal = if path.is_file() {
                    path
                } else {
                    path.parent().map(std::path::Path::to_path_buf).unwrap_or(path)
                };
                self.bg.send(Job::RevealPath { path: reveal });
            }
        }
        cx.notify();
    }
}
