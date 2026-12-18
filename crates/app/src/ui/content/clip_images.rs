//! 图库侧栏「剪藏配图」独立视图：派生浏览全部剪藏正文配图，不占用主图库条目。
//! 搜索、筛选与排序在 `clip_images_controls`，卡片在 `clip_images_tiles`。

use super::*;
use gpui_kit::component::scroll::ScrollableElement;
use crate::palette::Palette;

use crate::state::clip_images::{ClipImageKey, PendingClipOpen};

impl AppView {
    pub(crate) fn render_clip_images_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut root = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden();

        root = root.child(self.render_clip_images_header(&p, cx));
        root = root.child(self.render_clip_images_controls(&p, cx));
        root = root.child(self.render_clip_images_batch_bar(&p, cx));

        let entries = self.clip_images.visible_entries();
        let body = if self.clip_images.loading && !self.clip_images.loaded {
            self.clip_images_placeholder(
                window,
                cx,
                &p,
                IconName::Image,
                crate::i18n::t("正在读取剪藏配图…"),
                None,
                "",
            )
        } else if let Some(error) = self.clip_images.error.clone() {
            self.clip_images_placeholder(
                window,
                cx,
                &p,
                IconName::Image,
                crate::i18n::t("读取剪藏配图失败"),
                Some(crate::error_copy::humanize(&error)),
                "retry",
            )
        } else if self.clip_images.catalog.entries.is_empty()
            && (self.clip_images.pending_articles > 0 || self.clip_images.backfill_inflight)
        {
            self.clip_images_placeholder(
                window,
                cx,
                &p,
                IconName::Image,
                crate::i18n::t("正在读取剪藏配图…"),
                None,
                "",
            )
        } else if self.clip_images.catalog.entries.is_empty() {
            self.clip_images_placeholder(
                window,
                cx,
                &p,
                IconName::Image,
                crate::i18n::t("还没有剪藏正文配图"),
                Some(
                    crate::i18n::t("剪藏文章保存正文配图后，会自动出现在这里，不会占用主图库。")
                        .to_string(),
                ),
                "",
            )
        } else if entries.is_empty() {
            self.clip_images_placeholder(
                window,
                cx,
                &p,
                IconName::Search,
                crate::i18n::t("没有匹配的剪藏配图"),
                None,
                "clear",
            )
        } else {
            let gap = GRID_GAP;
            let avail = (self.collection.content_w - 32.0).max(240.0);
            let cols = ((avail + gap) / (196.0 + gap)).round().clamp(2.0, 6.0) as usize;
            let tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(140.0);
            let mut grid = h_flex()
                .w_full()
                .items_start()
                .flex_wrap()
                .gap(px(gap));
            for entry in entries.iter() {
                grid = grid.child(self.render_clip_image_tile(entry, tile_w, &p, cx));
            }
            v_flex()
                .id("clip-images-scroll")
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .px(px(16.))
                .pt(px(10.))
                .pb(px(72.))
                .overflow_y_scrollbar()
                .child(grid)
                .into_any_element()
        };
        root = root.child(body);
        root
    }

    fn render_clip_images_header(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let total = self.clip_images.total.max(self.clip_images.catalog.entries.len());
        let loaded = self.clip_images.catalog.entries.len();
        let all_loaded = self.clip_images.all_loaded();
        let in_gallery = self.clip_images.in_gallery_count();
        let trashed = self.clip_images.trashed_count();
        let unconfirmed = self.clip_images.unconfirmed_count();
        let articles = self.clip_images.article_count();
        let unreadable = self.clip_images.unreadable_articles;
        let mut summary = if !self.clip_images.loaded && self.clip_images.loading {
            crate::i18n::t("正在读取剪藏配图…").to_string()
        } else if all_loaded && unreadable == 0 {
            crate::i18n::tf(
                "全部 {total} 张 · 已入库 {in_gallery} 张 · 来自 {articles} 篇剪藏",
                &[
                    ("total", format!("{total}")),
                    ("in_gallery", format!("{in_gallery}")),
                    ("articles", format!("{articles}")),
                ],
            )
        } else if all_loaded {
            crate::i18n::tf(
                "已加载 {loaded} 张 · 已入库 {in_gallery} 张 · 来自 {articles} 篇剪藏",
                &[
                    ("loaded", format!("{loaded}")),
                    ("in_gallery", format!("{in_gallery}")),
                    ("articles", format!("{articles}")),
                ],
            )
        } else if self.clip_images.pending_articles > 0 || self.clip_images.backfill_inflight {
            crate::i18n::tf(
                "已加载 {loaded} 张 · 正在整理旧剪藏…",
                &[("loaded", format!("{loaded}"))],
            )
        } else {
            crate::i18n::tf(
                "已加载 {loaded} / {total} 张",
                &[("loaded", format!("{loaded}")), ("total", format!("{total}"))],
            )
        };
        if all_loaded {
            if trashed > 0 {
                summary.push_str(&crate::i18n::tf(
                    " · 回收站 {trashed} 张",
                    &[("trashed", format!("{trashed}"))],
                ));
            }
            if unconfirmed > 0 {
                summary.push_str(&crate::i18n::tf(
                    " · 未确认 {unconfirmed} 张",
                    &[("unconfirmed", format!("{unconfirmed}"))],
                ));
            }
        }
        if unreadable > 0 {
            summary.push_str(&crate::i18n::tf(
                " · {unreadable} 篇剪藏读取失败",
                &[("unreadable", format!("{unreadable}"))],
            ));
        }
        let visible = self.clip_images.visible_entries();
        let selectable = visible.iter().filter(|e| e.unavailable.is_none()).count();
        let all_selected = selectable > 0
            && visible
                .iter()
                .filter(|e| e.unavailable.is_none())
                .all(|e| self.clip_images.is_selected(&ClipImageKey::of(e)));
        let select_label = if all_selected {
            crate::i18n::t("取消全选").to_string()
        } else if all_loaded {
            crate::i18n::tf("全选 {count} 张", &[("count", format!("{selectable}"))])
        } else {
            crate::i18n::tf(
                "全选已加载 {count} 张",
                &[("count", format!("{selectable}"))],
            )
        };
        let retry_label = if self.clip_images.retry_inflight {
            crate::i18n::t("正在重试…")
        } else {
            crate::i18n::t("重试读取")
        };
        h_flex()
            .relative()
            .flex_shrink_0()
            .h(px(52.))
            .px(px(16.))
            .gap(px(10.))
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon_el(IconName::Image, metrics::ICON_TOOLBAR, p.text_secondary))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::TEXT_TITLE_M))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(metrics::LH_TITLE))
                            .text_color(p.text)
                            .child(crate::i18n::t("剪藏配图")),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .text_ellipsis()
                            .child(summary),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .items_center()
                    .when(unreadable > 0, |row| {
                        row.child(self.clip_images_text_btn(
                            "clip-img:retry-unreadable",
                            &retry_label,
                            false,
                            cx,
                            |this, cx| this.retry_unreadable_clip_images(cx),
                        ))
                    })
                    .child(self.clip_images_text_btn(
                        "clip-img:refresh",
                        crate::i18n::t("刷新"),
                        false,
                        cx,
                        |this, cx| this.request_clip_images(true, true, cx),
                    ))
                    .child(self.clip_images_text_btn(
                        "clip-img:select-all",
                        &select_label,
                        false,
                        cx,
                        move |this, cx| {
                            if this.clip_images.batch_inflight.is_some() {
                                return;
                            }
                            if all_selected {
                                this.clip_images.clear_selection();
                            } else {
                                let visible = this.clip_images.visible_entries();
                                this.clip_images.select_all_visible(&visible);
                            }
                            cx.notify();
                        },
                    )),
            )
    }

    fn render_clip_images_batch_bar(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.clip_images.batch_inflight.is_some();
        let selected: Vec<ClipImageKey> = self.clip_images.selected.clone();
        if selected.is_empty() && !busy {
            return div();
        }
        let submitted = self.clip_images.batch_submitted;
        let entries = self.clip_images.catalog.entries.clone();
        let single = (selected.len() == 1)
            .then(|| {
                selected.first().and_then(|key| {
                    entries.iter().find(|entry| {
                        entry.article_id == key.article_id && entry.dest == key.dest
                    })
                })
            })
            .flatten()
            .cloned();
        let mut right = h_flex().gap(px(6.)).items_center();
        if let Some(entry) = single {
            if entry.unavailable.is_none() {
                let article_id = entry.article_id.clone();
                let dest = entry.dest.clone();
                right = right.child(self.clip_images_text_btn(
                    "clip-img:open-origin",
                    crate::i18n::t("回到原文"),
                    false,
                    cx,
                    move |this, cx| {
                        this.clip_images.pending_open = Some(PendingClipOpen {
                            article_id: article_id.clone(),
                            dest: dest.clone(),
                        });
                        cx.notify();
                    },
                ));
            }
            if let Some(gid) = entry.gallery_id.clone().filter(|_| !entry.gallery_trashed) {
                right = right.child(self.clip_images_text_btn(
                    "clip-img:show-gallery",
                    crate::i18n::t("在图库中查看"),
                    false,
                    cx,
                    move |this, cx| {
                        this.leave_clip_images_view();
                        this.request_locate_gallery_item(gid.clone(), cx);
                    },
                ));
            }
        }
        let add_label = if busy {
            crate::i18n::tf("正在加入 {count} 张…", &[("count", format!("{submitted}"))])
        } else {
            crate::i18n::t("加入图库").to_string()
        };
        let mut add_btn = self.clip_images_text_btn(
            "clip-img:adopt",
            &add_label,
            true,
            cx,
            move |this, cx| this.adopt_selected_clip_images(cx),
        );
        if busy {
            add_btn = add_btn.opacity(0.55);
        }
        right = right
            .child(add_btn)
            .child(self.clip_images_text_btn(
                "clip-img:clear-selection",
                crate::i18n::t("取消选择"),
                false,
                cx,
                |this, cx| {
                    this.clip_images.clear_selection();
                    cx.notify();
                },
            ));
        h_flex()
            .flex_shrink_0()
            .mx(px(16.))
            .mt(px(6.))
            .px(px(12.))
            .h(px(40.))
            .gap(px(10.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(alpha_mul(p.accent, 0.10))
            .border_1()
            .border_color(alpha_mul(p.accent, 0.35))
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(if busy {
                        crate::i18n::tf(
                            "正在加入 {count} 张…",
                            &[("count", format!("{submitted}"))],
                        )
                    } else {
                        crate::i18n::tf(
                            "已选 {count} 张",
                            &[("count", format!("{}", selected.len()))],
                        )
                    }),
            )
            .child(right)
    }

    fn clip_images_placeholder(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        p: &Palette,
        icon: IconName,
        title: &str,
        detail: Option<String>,
        action: &'static str,
    ) -> AnyElement {
        let mut col = v_flex()
            .flex_1()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .pt(px(48.))
            .child(icon_el(icon, 30., p.text_tertiary))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(title.to_string()),
            );
        if let Some(detail) = detail.filter(|d| !d.is_empty()) {
            col = col.child(
                div()
                    .max_w(px(360.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .text_align(TextAlign::Center)
                    .child(detail),
            );
        }
        if action == "retry" {
            col = col.child(self.clip_images_text_btn(
                "clip-img:retry",
                crate::i18n::t("重试"),
                false,
                cx,
                |this, cx| this.request_clip_images(true, true, cx),
            ));
        } else if action == "clear" {
            let search = self.clip_images.search.clone();
            col = col.child(
                text_button(
                    p,
                    "clip-img:clear-filters",
                    TextButtonKind::Secondary,
                    self.hover_value("clip-img:clear-filters"),
                )
                .h(px(28.))
                .px(px(10.))
                .text_size(px(12.))
                .cursor_pointer()
                .child(crate::i18n::t("清除筛选"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("clip-img:clear-filters", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.clip_images.query.clear();
                    this.clip_images.author = None;
                    this.clip_images.site = None;
                    this.clip_images.year = None;
                    this.clip_images.article = None;
                    if let Some(input) = &search {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                    }
                    cx.notify();
                })),
            );
        }
        col.into_any_element()
    }

    pub(super) fn clip_images_text_btn(
        &self,
        key: &str,
        label: &str,
        primary: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let kind = if primary {
            TextButtonKind::Primary
        } else {
            TextButtonKind::Secondary
        };
        let key_s = key.to_string();
        text_button(&p, key, kind, hover)
            .h(px(28.))
            .px(px(10.))
            .text_size(px(12.))
            .cursor_pointer()
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key_s, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on_click(this, cx);
            }))
    }

    /// 勾选交互：单击单选，⌘/Ctrl 切换，Shift 连选；不可用项一律排除。
    pub(super) fn handle_clip_tile_click(
        &mut self,
        key: ClipImageKey,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.clip_images.batch_inflight.is_some() {
            return;
        }
        let visible = self.clip_images.visible_entries();
        let Some(ix) = visible.iter().position(|e| ClipImageKey::of(e) == key) else {
            return;
        };
        if visible[ix].unavailable.is_some() {
            return;
        }
        if modifiers.shift {
            let anchor = self.clip_images.anchor;
            self.clip_images.select_range_visible(anchor, ix, &visible);
        } else if modifiers.control || modifiers.platform {
            self.clip_images.toggle_selected(key, &visible);
        } else if self.clip_images.selected.len() == 1
            && self.clip_images.selected.first() == Some(&key)
        {
            self.clip_images.clear_selection();
        } else {
            self.clip_images.select_single_visible(ix, &visible);
        }
        cx.notify();
    }

    /// 批量操作栏只登记目标，实际跳转需要窗口上下文，在渲染前统一发起。
    pub(super) fn flush_pending_clip_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.clip_images.pending_open.take() else {
            return;
        };
        if self.clip_images.active {
            self.open_clip_image_at(pending.article_id, pending.dest, window, cx);
        }
    }
}
