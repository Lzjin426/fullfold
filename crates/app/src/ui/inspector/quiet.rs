//! Quiet 图片的右侧信息栏：与主图库同一 308px 原生分栏，只读展示图片元信息，
//! 提供「导入到图库」与「在文件管理器显示」。

use super::*;
use crate::bg::Job;
use crate::palette::inner_border_radius;
use crate::ui::skeleton;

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
        if width < 0.5 {
            return outer;
        }

        let selected = self.quiet.selection.len();
        let header_title = if selected > 1 {
            format!("已选 {selected} 项")
        } else {
            "信息".to_string()
        };
        outer = outer.child(
            h_flex()
                .h(px(52.))
                .px(px(16.))
                .when(crate::platform::caps().window_controls_on_right, |d| {
                    d.pr(px(crate::platform::caps::topbar_right_inset(16.)))
                })
                .flex_shrink_0()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .window_control_area(WindowControlArea::Drag)
                        .text_size(px(metrics::TEXT_TITLE_M))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(metrics::LH_TITLE))
                        .text_color(p.text)
                        .child(header_title),
                ),
        );

        let mut col = v_flex()
            .id("quiet-insp-scroll")
            .px(px(16.))
            .pb(px(20.))
            .gap(px(metrics::SPACE_12))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();

        if selected == 0 {
            col = col.child(
                div()
                    .pt(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child("选择图片以查看详细信息"),
            );
            return outer.child(col);
        }

        let rels = self.quiet.selection.clone();
        let images: Vec<fullfold_core::quiet_gallery::QuietImage> = self
            .quiet
            .flat
            .iter()
            .filter(|image| rels.iter().any(|rel| rel == &image.rel))
            .cloned()
            .collect();
        if images.is_empty() {
            return outer.child(col);
        }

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
            let total: u64 = images.iter().map(|image| image.size).sum();
            col = col.child(row(
                "所选图片",
                value_style(format!(
                    "{selected} 张 · 共 {}",
                    crate::fake::fmt_size(total)
                ))
                .into_any_element(),
            ));
        } else if let Some(image) = images.first() {
            // 预览卡：真实缩略图，未就绪给骨架底色。
            let flat_ix = self
                .quiet
                .flat
                .iter()
                .position(|candidate| candidate.rel == image.rel)
                .unwrap_or(0);
            let root = self.quiet.root.clone().unwrap_or_default();
            let thumb = self
                .quiet
                .thumbs
                .thumb(image, flat_ix, &root, &self.bg, 512);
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
                    this.open_quiet_quicklook(flat_ix, window, cx);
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
            col = col.child(preview);
            col = col.child(
                div()
                    .min_w(px(0.))
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(metrics::LH_OBJECT))
                    .text_color(p.text)
                    .child(image.name.clone()),
            );
            let dims = if image.width > 0 && image.height > 0 {
                format!("{} × {} px", image.width, image.height)
            } else {
                "尺寸未知".to_string()
            };
            col = col.child(row(
                "尺寸",
                value_style(dims).into_any_element(),
            ));
            col = col.child(row(
                "大小",
                value_style(crate::fake::fmt_size(image.size)).into_any_element(),
            ));
            // Quiet 仓库按「图片 → 所属文档」展示；Obsidian / 本机文件夹没有文档语义，
            // 只说明来源类型，避免误导成「未归类文档」。
            let source_kind = self
                .active_quiet_repo()
                .map(|repo| repo.kind)
                .unwrap_or(fullfold_core::config::settings::ExternalRepoKind::Quiet);
            if source_kind == fullfold_core::config::settings::ExternalRepoKind::Quiet {
                let owner = self.quiet.owners.get(&image.rel).cloned();
                let owner_value = match owner.as_deref() {
                    Some(doc) => {
                        let title = std::path::Path::new(doc)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| doc.to_string());
                        let doc = doc.to_string();
                        let hover = self.hover_value("qi:owner");
                        div()
                            .id("qi:owner")
                            .min_w(px(0.))
                            .rounded(px(5.))
                            .px(px(4.))
                            .mx(px(-4.))
                            .cursor_pointer()
                            .bg(crate::palette::alpha_mul(p.hover, hover))
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.accent)
                            .child(title)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("qi:owner", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(root) = this.quiet.root.clone() {
                                    let mut path = root;
                                    for part in doc.split('/') {
                                        if !part.is_empty() {
                                            path.push(part);
                                        }
                                    }
                                    this.bg.send(Job::RevealPath { path });
                                }
                            }))
                            .into_any_element()
                    }
                    None => {
                        value_style("未归类（没有文档引用）".to_string()).into_any_element()
                    }
                };
                col = col.child(row("所在文档", owner_value));
            } else {
                let source = match source_kind {
                    fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                        "Obsidian 仓库（默认素材/附件目录）"
                    }
                    _ => "本机文件夹（只读）",
                };
                col = col.child(row(
                    "来源",
                    value_style(source.to_string()).into_any_element(),
                ));
            }
            let abs = if root.as_os_str().is_empty() {
                String::new()
            } else {
                image.abs_path(&root).display().to_string()
            };
            col = col.child(row("本地路径", value_style(abs).into_any_element()));
        }

        // ---- 操作 ----
        let actions = wrapped_action_rows(vec![
            self.insp_action_btn("qi:import", IconName::Download, "导入到图库", false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qi:import", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    if this.quiet.selection.len() > 1 {
                        this.open_quiet_batch_menu(ev.position(), cx);
                    } else if let Some(image) = this
                        .quiet
                        .flat
                        .iter()
                        .find(|image| this.quiet.selection.iter().any(|rel| rel == &image.rel))
                        .cloned()
                    {
                        let Some(root) = this.quiet.root.clone() else {
                            return;
                        };
                        let abs = image.abs_path(&root);
                        this.open_quiet_import_menu(abs, image.name, ev.position(), cx);
                    }
                })),
            self.insp_action_btn("qi:reveal", IconName::FolderOpen, "在文件夹中显示", false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qi:reveal", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let Some(root) = this.quiet.root.clone() else {
                        return;
                    };
                    for image in this
                        .quiet
                        .flat
                        .iter()
                        .filter(|image| this.quiet.selection.iter().any(|rel| rel == &image.rel))
                        .take(1)
                    {
                        this.bg.send(Job::RevealPath {
                            path: image.abs_path(&root),
                        });
                    }
                    cx.notify();
                })),
        ]);
        col = col.child(h_flex().gap(px(6.)).children(actions));
        outer.child(col)
    }
}
