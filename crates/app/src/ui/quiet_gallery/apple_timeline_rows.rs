//! iCloud 照片时间线虚拟行渲染：只构建视口附近行，并按真实几何做有限预取与自动观察。

use std::ops::Range;

use fullfold_core::quiet_gallery::QuietImage;

use crate::masonry::owner_band;
use crate::{GRID_PAD_X, MASONRY_BAND};

use super::apple_timeline::{
    APPLE_DAY_HEADER_H, APPLE_PREFETCH_MAX_CARDS, AppleCoverRect, AppleDateGroup, AppleDateKey,
    AppleDateMode, AppleRowKind, AppleScrollAnchor, AppleTimelineLayout,
};
use super::*;

impl AppView {
    pub(super) fn render_apple_timeline_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(layout) = self.quiet.apple.timeline.layout() else {
            return (range.start..range.end)
                .map(|_| div().into_any_element())
                .collect();
        };
        let layout_builds = self.quiet.apple.timeline.layout_builds;
        let groups = self.quiet.apple.timeline.groups();
        let flat = self.quiet.flat.clone();
        let mode = self.quiet.apple.date_mode;
        let scope_year = self.quiet.apple.scope_year;
        let latest_year = self.quiet.apple.timeline.latest_year();
        let root = self.quiet.root.clone().unwrap_or_else(|| PathBuf::from("."));
        let avail_w = layout.avail_w;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());

        for row_ix in range.clone() {
            let Some(row) = layout.rows.get(row_ix) else {
                out.push(div().into_any_element());
                continue;
            };
            match &row.kind {
                AppleRowKind::Spacer => {
                    out.push(div().w_full().h(px(row.h)).into_any_element());
                }
                AppleRowKind::DayHeader { group_ix } => {
                    let Some(group) = groups.get(*group_ix) else {
                        out.push(div().w_full().h(px(row.h)).into_any_element());
                        continue;
                    };
                    out.push(
                        self.render_apple_day_header(
                            group,
                            *group_ix,
                            latest_year,
                            scope_year,
                            row.h,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                AppleRowKind::Covers { cards } => {
                    let mut inner = div()
                        .relative()
                        .ml(px(GRID_PAD_X))
                        .w(px(avail_w))
                        .h(px(row.h));
                    for cover in cards {
                        inner = inner.child(self.render_apple_cover(
                            &cover,
                            &groups,
                            &flat,
                            &root,
                            mode,
                            scope_year,
                            cx,
                        ));
                    }
                    out.push(
                        div().w_full().h(px(row.h)).child(inner).into_any_element(),
                    );
                }
                AppleRowKind::Cards { cards } => {
                    let mut inner = div()
                        .relative()
                        .ml(px(GRID_PAD_X))
                        .w(px(avail_w))
                        .h(px(row.h));
                    for card in cards {
                        let Some(image) = flat.get(card.flat_ix) else {
                            continue;
                        };
                        let card_el = self.quiet_card(image, card.flat_ix, card.w, card.h, cx);
                        inner = inner.child(
                            div()
                                .absolute()
                                .left(px(card.x))
                                .top(px(card.y))
                                .w(px(card.w))
                                .h(px(card.h))
                                .child(card_el),
                        );
                    }
                    out.push(
                        div().w_full().h(px(row.h)).child(inner).into_any_element(),
                    );
                }
                AppleRowKind::MasonryBand {
                    cards,
                    local_band,
                    band_row_start,
                } => {
                    let first_band = if range.start > *band_row_start {
                        range.start - *band_row_start
                    } else {
                        0
                    };
                    let mut inner = div()
                        .relative()
                        .ml(px(GRID_PAD_X))
                        .w(px(avail_w))
                        .h(px(row.h));
                    for card in cards {
                        if owner_band(card.y, card.h, first_band) != Some(*local_band) {
                            continue;
                        }
                        let Some(image) = flat.get(card.flat_ix) else {
                            continue;
                        };
                        let top = card.y - *local_band as f32 * MASONRY_BAND;
                        let card_el = self.quiet_card(image, card.flat_ix, card.w, card.h, cx);
                        inner = inner.child(
                            div()
                                .absolute()
                                .left(px(card.x))
                                .top(px(top))
                                .w(px(card.w))
                                .h(px(card.h))
                                .child(card_el),
                        );
                    }
                    out.push(
                        div().w_full().h(px(row.h)).child(inner).into_any_element(),
                    );
                }
            }
        }
        // 虚拟列表会用首项（轻量 Spacer）测量宽度；该测量回调不触发观察/预取。
        let measure_only = range.start == 0
            && range.len() == 1
            && matches!(layout.rows.first().map(|r| &r.kind), Some(AppleRowKind::Spacer));
        if !measure_only {
            self.apple_timeline_after_row_render(&layout, layout_builds, &flat, cx);
        }
        out
    }

    fn render_apple_day_header(
        &self,
        group: &AppleDateGroup,
        group_ix: usize,
        latest_year: Option<i32>,
        scope_year: Option<i32>,
        row_h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let title = match group.key {
            AppleDateKey::Known(y, m, d) => {
                if latest_year == Some(y) || scope_year.is_some() {
                    format!("{m}/{d}")
                } else {
                    format!("{y}年{m}/{d}")
                }
            }
            AppleDateKey::Unknown => crate::i18n::t("未知日期").to_string(),
        };
        let day_keys: Vec<String> = group
            .indices
            .iter()
            .filter_map(|&ix| self.quiet.item_key(ix))
            .collect();
        let all_selected = !day_keys.is_empty()
            && day_keys.iter().all(|k| self.quiet.selection.contains(k));
        let select_label = if all_selected {
            crate::i18n::t("取消选择")
        } else {
            crate::i18n::t("选择")
        };
        let day_keys_for_click = day_keys.clone();
        h_flex()
            .w_full()
            .h(px(row_h))
            .px(px(GRID_PAD_X))
            .items_center()
            .justify_between()
            .child(
                h_flex().items_baseline().gap(px(8.))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(format!("{} 项", group.indices.len())),
                    ),
            )
            .child(
                div()
                    .id(("apple:day-sel", group_ix))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(if all_selected { p.text } else { p.text_secondary })
                    .hover(|h| h.bg(p.hover).text_color(p.text))
                    .child(select_label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if all_selected {
                            this.quiet.selection.retain(|k| !day_keys_for_click.contains(k));
                        } else {
                            for k in &day_keys_for_click {
                                if !this.quiet.selection.contains(k) {
                                    this.quiet.selection.push(k.clone());
                                }
                            }
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_apple_cover(
        &mut self,
        cover: &AppleCoverRect,
        groups: &[AppleDateGroup],
        flat: &[QuietImage],
        root: &std::path::Path,
        mode: AppleDateMode,
        scope_year: Option<i32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let Some(group) = groups.get(cover.group_ix) else {
            return div().into_any_element();
        };
        let Some(image) = flat.get(cover.flat_ix) else {
            return div().into_any_element();
        };
        let thumb = self
            .quiet
            .thumbs
            .thumb(image, cover.flat_ix, root, &self.bg, 512, false);
        let label = match group.key {
            AppleDateKey::Known(y, _, _) if mode == AppleDateMode::Year => format!("{y}年"),
            AppleDateKey::Known(y, m, _) => {
                if scope_year.is_some() {
                    format!("{m}月")
                } else {
                    format!("{y}年{m}月")
                }
            }
            AppleDateKey::Unknown => crate::i18n::t("未知日期").to_string(),
        };
        let count = group.indices.len();
        let key_copy = group.key;
        let first_ix = cover.flat_ix;
        let r_inner = inner_border_radius(12.0, 1.0);
        let tile = div()
            .id(("apple:cover", first_ix))
            .absolute()
            .left(px(cover.x))
            .top(px(cover.y))
            .w(px(cover.w))
            .h(px(cover.h))
            .rounded(px(12.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .overflow_hidden()
            .cursor_pointer()
            .children(thumb.map(|path| {
                crate::ui::widgets::asset_img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(r_inner))
            }))
            .child(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px(px(14.))
                    .py(px(12.))
                    .items_end()
                    .justify_between()
                    .bg(hsla(0., 0., 0., 0.42))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(white())
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(0., 0., 1., 0.85))
                            .child(format!("{} 项", count)),
                    ),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let AppleDateKey::Known(y, m, _) = key_copy {
                    if mode == AppleDateMode::Year {
                        this.quiet.apple.scope_year = Some(y);
                        this.quiet.apple.scope_month = None;
                        this.quiet.apple.date_mode = AppleDateMode::Month;
                        this.apple_timeline_anchor_to(first_ix, 0.0);
                    } else {
                        this.quiet.apple.scope_year = Some(y);
                        this.quiet.apple.scope_month = Some((y, m));
                        this.quiet.apple.date_mode = AppleDateMode::Day;
                        this.apple_timeline_anchor_to(first_ix, APPLE_DAY_HEADER_H);
                    }
                    cx.notify();
                }
            }));
        tile.into_any_element()
    }

    fn apple_timeline_after_row_render(
        &mut self,
        layout: &AppleTimelineLayout,
        layout_builds: u64,
        flat: &[QuietImage],
        cx: &mut Context<Self>,
    ) {
        let scroll_top = self.apple_timeline_scroll_top();
        let viewport_h = self.quiet.apple.timeline_scroll.bounds().size.height.as_f32();
        if viewport_h > 0.0 && viewport_h.is_finite() {
            let visible = layout.visible_hits(scroll_top, viewport_h);
            if let Some(first) = visible.first() {
                let anchor = AppleScrollAnchor {
                    flat_ix: first.flat_ix,
                    offset_in_viewport: first.y - scroll_top,
                };
                let anchor_changed = self.quiet.apple.timeline.last_anchor != Some(anchor);
                self.quiet.apple.timeline.set_anchor(Some(anchor));
                if anchor_changed {
                    // 顶部年月日期导航跟随首张可见卡片；仅锚点真的变化时多排一帧。
                    cx.notify();
                }
                // 平铺下标不等于视觉日期顺序：按真实像素滚动方向预取一屏。
                let dir = self.quiet.thumbs.observe_timeline_scroll(scroll_top);
                let prefetch = layout.prefetch_hits(
                    scroll_top,
                    viewport_h,
                    dir,
                    APPLE_PREFETCH_MAX_CARDS,
                );
                let mut keep = std::collections::HashSet::with_capacity(visible.len() + prefetch.len());
                for hit in &visible {
                    keep.insert(hit.flat_ix);
                }
                if let Some(root) = self.quiet.root.clone() {
                    for hit in &prefetch {
                        keep.insert(hit.flat_ix);
                        let Some(image) = flat.get(hit.flat_ix) else {
                            continue;
                        };
                        let source = image.thumb_source(&root);
                        self.quiet.thumbs.request(
                            &(source, hit.px),
                            hit.flat_ix,
                            &self.bg,
                            QuietThumbPriority::Prefetch,
                        );
                    }
                }
                self.quiet.thumbs.retain_flat_indices(&keep);
                self.apple_auto_observe_timeline_visible(layout, layout_builds, &visible, cx);
                return;
            }
        }
        self.apple_auto_observe_screen(cx);
    }
}
