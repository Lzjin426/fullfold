//! 外部 Folder 视图的筛选浮层：沿用主筛选面板标签控件，只绑定跨文件夹标签筛选。

use super::filter_popup::{
    section_head_with, soft_chip, FILTER_PANEL_W, SEC_HEAD_TOTAL, TAG_MAX_H,
};
use super::*;
use crate::state::quiet_folder_filter::mounted_folder_filter_sources;
use gpui_kit::component::scroll::ScrollableElement;

impl AppView {
    pub(super) fn fill_quiet_folder_filter_popup(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let avail_w = (FILTER_PANEL_W - menu_metrics::PANEL_PAD * 2.0 - metrics::SPACE_8).max(80.0);
        let selected_tags = self.quiet.folder_filter.selected_tags.clone();
        let sources = mounted_folder_filter_sources(&self.quiet.repos);
        let names: Vec<String> = sources
            .iter()
            .filter_map(|source| {
                self.quiet
                    .repos
                    .iter()
                    .find(|repo| repo.id == source.repo_id)
                    .map(crate::ui::quiet_gallery_view::quiet_repo_display_name)
            })
            .collect();

        menu.block();
        let clear = if selected_tags.is_empty() {
            div().into_any_element()
        } else {
            let key = "qpop:clear";
            let hover = self.hover_value(key);
            div()
                .id(key)
                .h(px(18.))
                .px(px(5.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, 0.55 + 0.45 * hover))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(mix(p.text_secondary, p.text, hover))
                .child(crate::i18n::t("清除筛选"))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_popup();
                    this.clear_quiet_folder_filter(cx);
                }))
                .into_any_element()
        };
        menu.push(
            section_head_with(crate::i18n::t("跨文件夹标签筛选"), clear, &p),
            SEC_HEAD_TOTAL,
        );

        menu.block();
        let scope_label = crate::i18n::tf(
            "范围：已挂载的 {n} 个本机文件夹",
            &[("n", format!("{}", names.len()))],
        );
        menu.push(
            v_flex()
                .w_full()
                .px(px(metrics::SPACE_4))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child(scope_label),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(if names.is_empty() {
                            crate::i18n::t("没有可筛选的已挂载文件夹").to_string()
                        } else {
                            names.join(" · ")
                        }),
                ),
            42.0,
        );
        menu.block();
        menu.push(
            div()
                .px(px(menu_metrics::PANEL_PAD + 2.0))
                .text_size(px(10.5))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("只筛选已挂载的本机文件夹；多标签需同时满足，未挂载来源不会参与。")),
            30.0,
        );

        if self.collection.tags.is_empty() {
            menu.block();
            menu.push(
                crate::ui::empty_state::empty_compact_hint(
                    crate::i18n::t("当前图库还没有标签，请在主图库新建后再筛选").to_string(),
                    p.text_tertiary,
                )
                .px(px(menu_metrics::ROW_PAD_X))
                .pb(px(6.)),
                26.0,
            );
            return;
        }
        menu.block();
        menu.push(
            section_head_with(
                crate::i18n::t("标签"),
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(if selected_tags.is_empty() {
                        String::new()
                    } else {
                        crate::i18n::tf(
                            "已选 {selected_n}",
                            &[("selected_n", format!("{}", selected_tags.len()))],
                        )
                    }),
                &p,
            ),
            SEC_HEAD_TOTAL,
        );
        let mut wrap = h_flex()
            .w_full()
            .px(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_4))
            .flex_wrap()
            .flex_shrink_0();
        let mut widths = Vec::new();
        for tc in self.collection.tags.iter().take(24) {
            let name = tc.name.clone();
            let selected = selected_tags.iter().any(|tag| tag == &name.to_lowercase());
            let key = format!("qpop:tag:{name}");
            let hover = self.hover_value(&key);
            widths.push(est_text_width(&format!("#{name}"), 11.5) + metrics::SPACE_20);
            wrap = wrap.child(
                soft_chip(&key, &format!("#{name}"), selected, hover, &p)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_quiet_folder_filter_tag(&name, cx);
                    })),
            );
        }
        let natural = wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
        let h = natural.min(TAG_MAX_H);
        let wrap: AnyElement = if natural > TAG_MAX_H + 0.5 {
            wrap.max_h(px(TAG_MAX_H))
                .overflow_y_scrollbar()
                .id("qpop:tags-scroll")
                .into_any_element()
        } else {
            wrap.into_any_element()
        };
        menu.push(wrap, h);
    }
}

impl AppView {
    /// Eagle 只读视图的文件夹浏览入口：复用外部图库筛选弹层与现有控件，
    /// 展示内存目录中的可见文件夹层次；不读盘、不创建索引。
    pub(super) fn fill_quiet_eagle_filter_popup(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let selected = self
            .quiet
            .folder_filter
            .eagle_folder
            .as_ref()
            .map(|scope| scope.id.clone());
        menu.block();
        let clear = if selected.is_some() {
            let key = "qpop:eagle:clear";
            let hover = self.hover_value(key);
            div()
                .id(key)
                .h(px(18.))
                .px(px(5.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, 0.55 + 0.45 * hover))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(mix(p.text_secondary, p.text, hover))
                .child(crate::i18n::t("全部素材"))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.clear_quiet_folder_filter(cx);
                }))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        menu.push(
            section_head_with(crate::i18n::t("Eagle 文件夹"), clear, &p),
            SEC_HEAD_TOTAL,
        );
        let Some(nav) = self.quiet.eagle_folders.clone() else {
            menu.block();
            menu.push(
                div()
                    .px(px(menu_metrics::ROW_PAD_X))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("正在载入可见文件夹…")),
                28.0,
            );
            return;
        };
        let total = self
            .quiet
            .folder_filter
            .saved
            .as_ref()
            .map(|saved| saved.flat.len())
            .unwrap_or(self.quiet.flat.len());
        let all_selected = selected.is_none();
        let all_key = "qpop:eagle:all";
        let all_hover = self.hover_value(all_key);
        menu.block();
        menu.push(
            h_flex()
                .pl(px(4.))
                .child(
                    soft_chip(
                        all_key,
                        &crate::i18n::tf(
                            "全部素材 · {n} 张",
                            &[("n", format!("{total}"))],
                        ),
                        all_selected,
                        all_hover,
                        &p,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(all_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.select_eagle_folder(None, cx);
                    })),
                ),
            26.0,
        );
        let rows = nav.flatten();
        if rows.is_empty() {
            menu.block();
            menu.push(
                crate::ui::empty_state::empty_compact_hint(
                    crate::i18n::t("这个 Eagle 图库还没有可见文件夹").to_string(),
                    p.text_tertiary,
                )
                .px(px(menu_metrics::ROW_PAD_X))
                .py(px(6.)),
                28.0,
            );
            return;
        }
        menu.block();
        for (depth, scope) in rows {
            let active = selected.as_deref() == Some(scope.id.as_str());
            let key = format!("qpop:eagle:folder:{}", scope.id);
            let hover = self.hover_value(&key);
            let folder_id = scope.id.clone();
            let indent = 4.0 + depth as f32 * 14.0;
            menu.push(
                h_flex()
                    .pl(px(indent))
                    .child(
                        soft_chip(&key, &scope.name, active, hover, &p)
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select_eagle_folder(Some(folder_id.clone()), cx);
                            })),
                    ),
                26.0,
            );
        }
        menu.block();
        menu.push(
            div()
                .px(px(menu_metrics::PANEL_PAD + 2.0))
                .text_size(px(10.5))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("只读浏览 Eagle 内存目录中的可见文件夹；受保护文件夹不会显示。")),
            30.0,
        );
    }
}
