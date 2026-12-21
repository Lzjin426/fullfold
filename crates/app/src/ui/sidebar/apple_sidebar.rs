//! 侧栏 iCloud 照片子节点（可收起的「我的相簿」与展开相簿列表）。
//! 仅在当前选中 iCloud 照片且已通过权限/代际核验时展示，绝不泄露未授权或陈旧相簿。

use super::*;
use fullfold_core::apple_photos::ApplePhotosView;
use crate::ui::quiet_gallery_view::{APPLE_TIMELINE_PAGE_SIZE, QuietRepo};

/// 相簿清单默认最多直接展示的条数；其余收进「展开其余」行，避免大清单挤占其它来源。
const APPLE_SIDEBAR_ALBUM_CAP: usize = 6;

impl AppView {
    /// 「iCloud 照片」行的整块折叠开关：与文件夹箭头同一热区/图标尺度；失联仓库不显示。
    pub(super) fn apple_sidebar_toggle(
        &self,
        expanded: bool,
        available: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !available {
            return None;
        }
        let p = self.palette;
        let key = "nav:apple:section-toggle";
        let hover = self.hover_value(key);
        Some(
            div()
                .id(key)
                .w(px(18.))
                .h(px(20.))
                .flex_shrink_0()
                .rounded(px(4.))
                .bg(alpha_mul(p.hover, hover))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    metrics::ICON_INLINE,
                    crate::palette::sidebar_section_text(&p),
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("nav:apple:section-toggle", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.quiet.apple.sidebar_expanded = !this.quiet.apple.sidebar_expanded;
                    cx.notify();
                })),
        )
    }

    pub(super) fn render_apple_sidebar_children(
        &mut self,
        repo: &QuietRepo,
        selected: bool,
        fullscreen: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let can_read = self.quiet.apple.permission.can_read();
        let unverified = self.apple_display_unverified();
        if repo.kind != fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            || !self
                .quiet
                .apple
                .sidebar_children_visible(selected, can_read, unverified)
        {
            return Vec::new();
        }
        let p = self.palette;
        let row_text = crate::palette::sidebar_row_text(&p);
        let mut out: Vec<AnyElement> = Vec::new();

        // 与相簿并列且互斥。授权校验走上面的统一入口，避免未核验数据闪现。
        for (view, key, icon, label) in [
            (ApplePhotosView::All, "nav:apple:all", IconName::Images, "全部照片"),
            (ApplePhotosView::Favorites, "nav:apple:favorites", IconName::Heart, "个人收藏"),
        ] {
            let active = self.quiet.apple.view == view && self.quiet.apple.selected_album_id.is_none();
            let fg = if active { p.text } else { row_text };
            out.push(
                self.row_shell(key, 18., active, self.hover_value(key), fullscreen)
                    .child(row_icon(icon, metrics::ICON_ROW, fg))
                    .child(row_label(active, fg).child(crate::i18n::t(label)))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_apple_menus();
                        this.quiet.apple.selected_album_id = None;
                        this.switch_apple_view(view, cx);
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        // 我的相簿（可收起展开；按需加载；大清单默认折叠其余项）
        let expanded = self.quiet.apple.albums_expanded;
        let toggle_key = "nav:apple:albums-toggle";
        let toggle_hover = self.hover_value(toggle_key);
        out.push(
            h_flex()
                .id(toggle_key)
                .ml(px(18.))
                .mr(px(6.))
                .mt(px(6.))
                .mb(px(2.))
                .h(px(22.))
                .px(px(6.))
                .gap(px(4.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .bg(crate::palette::alpha_mul(p.hover, toggle_hover))
                .items_center()
                .cursor_pointer()
                .child(icon_el(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    11.,
                    crate::palette::sidebar_section_text(&p),
                ))
                .child(sidebar_section_label(crate::i18n::t("我的相簿"), &p))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(toggle_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.quiet.apple.albums_expanded = !this.quiet.apple.albums_expanded;
                    cx.notify();
                }))
                .into_any_element(),
        );
        if !expanded {
            return out;
        }
        if self.quiet.apple.albums_loading {
            out.push(
                div()
                    .pl(px(34.))
                    .py(px(4.))
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("正在读取相簿…"))
                    .into_any_element(),
            );
            return out;
        }
        if let Some(err) = self.quiet.apple.albums_error.clone() {
            out.push(
                div()
                    .pl(px(34.))
                    .pr(px(8.))
                    .py(px(4.))
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(crate::i18n::tf("读取相簿失败：{e}", &[("e", err)]))
                    .into_any_element(),
            );
            let retry_key = "nav:apple:albums-retry";
            let retry_hover = self.hover_value(retry_key);
            out.push(
                self.row_shell(retry_key, 18., false, retry_hover, fullscreen)
                    .child(row_icon(
                        IconName::RotateCcw,
                        metrics::ICON_ROW,
                        p.text_tertiary,
                    ))
                    .child(
                        row_label(false, p.text_secondary)
                            .text_size(px(metrics::TEXT_CAPTION))
                            .child(crate::i18n::t("重试")),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(retry_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_apple_albums(true);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            return out;
        }
        if !self.quiet.apple.albums_loaded {
            let load_key = "nav:apple:albums-load";
            let load_hover = self.hover_value(load_key);
            out.push(
                self.row_shell(load_key, 18., false, load_hover, fullscreen)
                    .child(row_icon(
                        IconName::Folder,
                        metrics::ICON_ROW,
                        p.text_tertiary,
                    ))
                    .child(
                        row_label(false, p.text_secondary)
                            .text_size(px(metrics::TEXT_CAPTION))
                            .child(crate::i18n::t("加载相簿")),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(load_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_apple_albums(true);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            return out;
        }
        let rows = self.quiet.apple_album_rows();
        if rows.is_empty() {
            out.push(
                div()
                    .pl(px(34.))
                    .py(px(4.))
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("当前授权范围内没有相簿"))
                    .into_any_element(),
            );
            return out;
        }
        let total_rows = rows.len();
        let show_all = self.quiet.apple.albums_show_all || total_rows <= APPLE_SIDEBAR_ALBUM_CAP;
        let shown = if show_all {
            total_rows
        } else {
            APPLE_SIDEBAR_ALBUM_CAP
        };
        for (ix, row) in rows.iter().take(shown).enumerate() {
            let aid = row.id.clone();
            let title = row.title.clone();
            let count = row.count;
            let active = self.quiet.apple.selected_album_id.as_deref() == Some(aid.as_str());
            let key = format!("nav:apple:album:{ix}");
            let hover = self.hover_value(&key);
            let key_hover = key.clone();
            out.push(
                self.row_shell(&key, 18., active, hover, fullscreen)
                    .child(row_icon(
                        IconName::Folder,
                        metrics::ICON_ROW,
                        if active { p.text } else { p.text_secondary },
                    ))
                    .child(
                        row_label(active, if active { p.text } else { row_text })
                            .text_size(px(metrics::CONTROL_FONT))
                            .child(title),
                    )
                    .child(row_count(&p, count))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_apple_menus();
                        this.switch_apple_view(ApplePhotosView::All, cx);
                        this.grid_focus.focus(window, cx);
                        this.quiet.apple.selected_album_id =
                            if active { None } else { Some(aid.clone()) };
                        this.quiet.apple.imported_only = false;
                        this.quiet.apple.recently_added_only = false;
                        this.quiet.apple.timeline_limit = APPLE_TIMELINE_PAGE_SIZE;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if total_rows > APPLE_SIDEBAR_ALBUM_CAP {
            let more_key = "nav:apple:albums-more";
            let more_hover = self.hover_value(more_key);
            let label = if show_all {
                crate::i18n::t("收起相簿").to_string()
            } else {
                crate::i18n::tf(
                    "展开其余 {n} 个相簿…",
                    &[("n", (total_rows - APPLE_SIDEBAR_ALBUM_CAP).to_string())],
                )
            };
            out.push(
                self.row_shell(more_key, 18., false, more_hover, fullscreen)
                    .child(row_icon(
                        if show_all {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        metrics::ICON_ROW,
                        p.text_tertiary,
                    ))
                    .child(
                        row_label(false, p.text_secondary)
                            .text_size(px(metrics::TEXT_CAPTION))
                            .child(label),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(more_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.quiet.apple.albums_show_all = !this.quiet.apple.albums_show_all;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}
