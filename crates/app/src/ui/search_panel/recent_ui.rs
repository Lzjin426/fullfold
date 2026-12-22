//! 「最近搜索 / 最近打开」视图（空态收起的最近搜索与手动展开历史共用）。

use gpui_kit::prelude::FluentBuilder;

use super::model::RecentOpenedEntry;
use super::grid::single_line_text;
use super::render::split_snippet;
use super::sources::{item_source_marker, item_subtitle, result_doc_icon};
use super::*;

const RECENT_CHIP_H: f32 = 29.0;
const RECENT_CHIP_GAP: f32 = 7.0;
const RECENTS_HEADER_H: f32 = 29.0;
const RECENTS_HEADER_NEXT_H: f32 = 35.0;

/// 「最近打开」保留并展示的条数。
pub const RECENT_OPENED_SHOW: usize = 4;
pub const RECENT_OPENED_KEEP: usize = 5;

/// 最近搜索/最近打开视图的估算内容高度（用于整框高度补间与预算）。
pub fn estimate_search_recents_height(recents: &[String], opened: usize, width: f32) -> f32 {
    let mut h = 8.0 + 10.0 + RECENTS_HEADER_H;
    if recents.is_empty() {
        h += 46.0;
    } else {
        let avail = (width - 20.0 - 14.0).max(120.0);
        let widths: Vec<f32> = recents
            .iter()
            .map(|t| 20.0 + 13.0 + 5.0 + crate::ui::menu::est_text_width(t, 12.))
            .collect();
        h += 18.0 + crate::ui::menu::wrapped_height(widths.into_iter(), avail, RECENT_CHIP_H, RECENT_CHIP_GAP, RECENT_CHIP_GAP);
    }
    h += RECENTS_HEADER_NEXT_H;
    let shown = opened.min(RECENT_OPENED_SHOW);
    if shown == 0 {
        h += 46.0;
    } else {
        h += shown as f32 * 62.0 + 4.0;
    }
    h
}

impl AppView {
    /// 从输入栏「最近搜索」或底栏「最近搜索」进入历史视图（清空当前词与筛选）。
    pub fn open_search_panel_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        panel.query.clear();
        panel.text.clear();
        panel.queried_text.clear();
        panel.debounce_at = None;
        panel.selected = 0;
        panel.reset_results_scroll();
        panel.error = None;
        panel.internal_title_hits.clear();
        panel.internal_title_total = 0;
        panel.external_hits.clear();
        panel.external_total = 0;
        panel.external_pending = false;
        panel.external_error = None;
        panel.offline_repos.clear();
        panel.failed_repos.clear();
        panel.title_hits.clear();
        panel.title_total = 0;
        panel.body_hits.clear();
        panel.body_total = 0;
        panel.annotation_hits.clear();
        panel.annotation_total = 0;
        panel.folder_hits.clear();
        panel.folder_total = 0;
        panel.source_filter = PanelSourceFilter::All;
        panel.scope = PanelScope::All;
        panel.type_tab = PanelType::All;
        panel.v3.history_open = true;
        panel.v3.filters.clear();
        panel.v3.filters_open = false;
        panel.v3.source_menu_open = false;
        panel.v3.batch_popup = None;
        panel.v3.multi_mode = false;
        panel.v3.checked_ids.clear();
        panel.v3.preview_open = false;
        sync_search_panel_expand(&mut panel.v3, true, reduce_motion, Instant::now());
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.request_panel_external_search("");
        cx.notify();
    }

    /// 记录最近打开（去重、置顶、限长）。
    pub(super) fn record_recent_opened(&mut self, entry: RecentOpenedEntry) {
        let id = entry.id().to_string();
        self.navigation
            .panel_recent_opened
            .retain(|e| e.id() != id);
        self.navigation.panel_recent_opened.insert(0, entry);
        self.navigation
            .panel_recent_opened
            .truncate(RECENT_OPENED_KEEP);
    }

    fn open_recent_opened_entry(
        &mut self,
        entry: RecentOpenedEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_recent_opened(entry.clone());
        // 最近打开是新的导航意图：不保留旧查询的「返回搜索」胶囊。
        self.navigation.last_search_return = None;
        self.navigation.search_panel = None;
        self.grid_focus.focus(window, cx);
        match entry {
            RecentOpenedEntry::Item(item) => {
                self.open_search_title_item(item, "", window, cx);
            }
            RecentOpenedEntry::Body(body) => {
                self.open_search_body_hit(body, "", window, cx);
            }
            RecentOpenedEntry::Annotation(hit) => {
                self.open_search_annotation_hit(hit, window, cx);
            }
            RecentOpenedEntry::Folder(folder) => {
                self.open_search_folder_hit(folder, window, cx);
            }
        }
        cx.notify();
    }

    /// 「最近搜索」+ 词条 chips +「最近打开」行（最多 4 条；无时给空提示）。
    pub(super) fn render_search_recents_view(
        &mut self,
        p: &crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let recents = self.navigation.panel_recents.clone();
        let opened = self
            .navigation
            .panel_recent_opened
            .iter()
            .take(RECENT_OPENED_SHOW)
            .cloned()
            .collect::<Vec<_>>();

        let mut col = v_flex().w_full().px(px(10.)).pt(px(8.)).pb(px(10.));
        col = col.child(
            h_flex()
                .w_full()
                .px(px(8.))
                .pt(px(5.))
                .pb(px(6.))
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("最近搜索")),
                )
                .child(
                    div()
                        .id("sp:recents:clear")
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .hover(|h| h.text_color(p.text))
                        .child(crate::i18n::t("清空记录"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.navigation.panel_recents.clear();
                            cx.notify();
                        })),
                ),
        );
        if recents.is_empty() {
            col = col.child(
                crate::ui::empty_state::empty_compact_hint(
                    crate::i18n::t("暂无最近搜索").to_string(),
                    p.text_tertiary,
                )
                .px(px(8.))
                .py(px(14.)),
            );
        } else {
            let mut chips = h_flex().flex_wrap().gap(px(RECENT_CHIP_GAP)).px(px(7.)).py(px(9.));
            for (ix, term) in recents.into_iter().enumerate() {
                let t = term.clone();
                chips = chips.child(
                    h_flex()
                        .id(("sp:rec", ix))
                        .h(px(RECENT_CHIP_H))
                        .px(px(11.))
                        .gap(px(5.))
                        .rounded(px(7.))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.divider)
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(p.text)
                        .hover(|h| h.bg(p.subtle))
                        .child(icon_el(IconName::Clock3, 13., p.text_tertiary))
                        .child(term)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.search_panel_set_query(&t, window, cx);
                        })),
                );
            }
            col = col.child(chips);
        }
        col = col.child(
            h_flex()
                .w_full()
                .px(px(8.))
                .pt(px(11.))
                .pb(px(6.))
                .items_center()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("最近打开")),
                ),
        );
        if opened.is_empty() {
            col = col.child(
                crate::ui::empty_state::empty_compact_hint(
                    crate::i18n::t("暂无最近打开").to_string(),
                    p.text_tertiary,
                )
                .px(px(8.))
                .py(px(14.)),
            );
        } else {
            for (ix, entry) in opened.into_iter().enumerate() {
                let title = entry.title().to_string();
                let (subtitle, marker, thumb_path, icon) = match &entry {
                    RecentOpenedEntry::Item(item) => {
                        let thumb = match item.kind {
                            ItemKind::Image => {
                                if item.origin.is_some() {
                                    self.external_thumb_for(item, 256)
                                } else {
                                    self.thumb_for(&item.id, 256)
                                }
                            }
                            ItemKind::Article => self.thumb_for(&item.id, 256),
                            _ => None,
                        };
                        let icon = if item.kind == ItemKind::Video {
                            IconName::Video
                        } else {
                            IconName::BookOpen
                        };
                        (item_subtitle(item), item_source_marker(item), thumb, icon)
                    }
                    RecentOpenedEntry::Body(body) => {
                        let snippet = split_snippet(&body.snippet).0;
                        (
                            snippet,
                            crate::i18n::t("剪藏").to_string(),
                            None,
                            IconName::BookOpen,
                        )
                    }
                    RecentOpenedEntry::Annotation(hit) => {
                        let subtitle = if hit.note.trim().is_empty() {
                            hit.item_title.clone()
                        } else if hit.quote.trim().is_empty() {
                            hit.item_title.clone()
                        } else {
                            format!("{} · {}", hit.quote.trim(), hit.item_title)
                        };
                        (
                            subtitle,
                            crate::i18n::t("批注").to_string(),
                            None,
                            IconName::Highlighter,
                        )
                    }
                    RecentOpenedEntry::Folder(folder) => {
                        let count = crate::i18n::tf(
                            "{images} 张图片",
                            &[("images", folder.item_count.to_string())],
                        );
                        let subtitle = if folder.path.trim().is_empty() {
                            count
                        } else {
                            format!("{} · {}", folder.path.trim(), count)
                        };
                        (
                            subtitle,
                            crate::i18n::t("文件夹").to_string(),
                            None,
                            IconName::Folder,
                        )
                    }
                };
                let media = if let Some(path) = thumb_path {
                    let placeholder = match &entry {
                        RecentOpenedEntry::Item(item) => item
                            .palette
                            .first()
                            .map(|hex| crate::palette::hex_to_hsla(hex))
                            .unwrap_or(p.subtle),
                        _ => p.subtle,
                    };
                    let mut thumb = div()
                        .w(px(50.))
                        .h(px(42.))
                        .flex_shrink_0()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.divider)
                        .overflow_hidden()
                        .bg(placeholder);
                    thumb = thumb.child(
                        crate::ui::widgets::asset_img(path)
                            .size_full()
                            .rounded(px(crate::palette::inner_border_radius(8.0, 1.0)))
                            .object_fit(ObjectFit::Cover),
                    );
                    thumb
                } else if matches!(&entry, RecentOpenedEntry::Item(item) if item.kind == ItemKind::Image) {
                    let placeholder = match &entry {
                        RecentOpenedEntry::Item(item) => item
                            .palette
                            .first()
                            .map(|hex| crate::palette::hex_to_hsla(hex))
                            .unwrap_or(p.subtle),
                        _ => p.subtle,
                    };
                    div()
                        .w(px(50.))
                        .h(px(42.))
                        .flex_shrink_0()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.divider)
                        .bg(placeholder)
                } else {
                    super::sources::result_icon_box(p, icon)
                };
                let entry_c = entry.clone();
                col = col.child(
                    h_flex()
                        .id(("sp:recent-open", ix))
                        .w_full()
                        .px(px(12.))
                        .py(px(10.))
                        .gap(px(12.))
                        .rounded(px(12.))
                        .items_center()
                        .cursor_pointer()
                        .hover(|h| h.bg(p.subtle))
                        .child(media)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .line_height(relative(22. / 14.))
                                        .text_color(p.text)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(single_line_text(&title).into_owned()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(12.))
                                        .line_height(relative(19. / 12.))
                                        .text_color(p.text_tertiary)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(single_line_text(&subtitle).into_owned()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(marker),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_recent_opened_entry(entry_c.clone(), window, cx);
                        })),
                );
            }
        }
        col
    }
}
