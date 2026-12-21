//! Content banners.

use super::*;

impl AppView {
    pub(super) fn render_empty_state(&self, cx: &mut Context<Self>) -> Div {
        let filter_count = self.navigation.conds.count();
        let ctx = EmptyContext {
            space: self.space,
            nav: &self.navigation.nav,
            total_in_space: self.collection.counts.all + self.collection.counts.archived + self.collection.counts.trashed,
            search_text: &self.navigation.search_text,
            filter_count,
            load_error: self.presentation.load_error.as_deref(),
        };
        let scene = classify_empty_state(&ctx);
        let mut spec = EmptyStateSpec::page(scene, &ctx);
        if scene == crate::ui::empty_state::EmptyScene::FirstRun && self.space == AppSpace::Clips && self.pair_connected {
            spec.description = crate::i18n::t("打开一篇网页，点浏览器里的 Fullfold 保存到这里。受浏览器限制，桌面端无法代点插件，可查看下方引导或插件设置。").to_string();
            spec.primary = Some(crate::i18n::t("试试剪藏网页"));
            spec.secondary = Some(crate::i18n::t("插件设置"));
        }
        let hover = (
            self.hover_value("empty:primary"),
            self.hover_value("empty:secondary"),
        );
        crate::ui::empty_state::render_empty_state(&self.palette, &spec, hover, cx)
    }

    /// 017：与真实卡片同形的骨架层。仅在“超过 300ms 且当前没有旧数据”时由调用方挂载。
    /// 相位以骨架首次展示的稳定时间点为原点，首行位置与 `rebuild_rows` 的顶部安全区一致。
    pub(super) fn render_skeleton(&self, now: Instant, reduced: bool) -> Div {
        let p = self.palette;
        let origin = self.presentation.loading.shown_at().unwrap_or(now);
        let phase = if reduced { 0. } else { skeleton::shimmer_phase(origin, now) };
        let is_clips = self.space == AppSpace::Clips;
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let top_h = if is_clips {
            self.clips_top_h()
        } else {
            TOP_SAFE_H + self.top_banner_extra()
        };
        let mut layer = v_flex()
            .absolute()
            .inset_0()
            .px(px(pad_x))
            .pt(px(top_h))
            .overflow_hidden()
            .gap(px(if is_clips { CLIP_CARD_GAP } else { GRID_GAP }))
            .occlude();
        if is_clips {
            let w = self.collection.avail_w.max(120.0);
            let cover_h = Self::clip_cover_h(w);
            let card_h = cover_h + 64.0;
            for _ in 0..3 {
                layer = layer.child(skeleton::skeleton_feed_card(&p, w, cover_h, card_h, phase));
            }
        } else {
            match self.navigation.view_mode {
                ViewMode::List => {
                    for _ in 0..8 {
                        layer = layer
                            .child(skeleton::skeleton_list_row(&p, self.collection.avail_w, 46.0, phase));
                    }
                }
                _ => {
                    let cols = self.collection.cols.max(1);
                    let tile_w = self.collection.tile_w;
                    let tile_h = if self.navigation.view_mode == ViewMode::Rows {
                        tile_w
                    } else {
                        (self.navigation.tile_scale * 0.84).clamp(130.0, 260.0)
                    };
                    for _ in 0..4 {
                        let mut row = h_flex().w_full().gap(px(GRID_GAP));
                        for _ in 0..cols {
                            row = row.child(skeleton::skeleton_tile(&p, tile_w, tile_h, phase));
                        }
                        layer = layer.child(row);
                    }
                }
            }
        }
        layer
    }

    /// 顶部动态上下文横幅：已选筛选条件条（优先于收件箱提示） / 收件箱处理条
    pub(super) fn render_top_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let is_clips = self.space == AppSpace::Clips;
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };

        // 回收站横幅与条件条可以上下叠放；剪辑搜索栏展开时整体下移一行。
        let search_row = is_clips && self.navigation.search_open;
        let banner_top = if search_row { 92.0 } else { 52.0 };
        let mut rows = v_flex()
            .absolute()
            .top(px(banner_top))
            .left(px(pad_x))
            .right(px(pad_x))
            .gap(px(6.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let mut has_rows = false;

        // 2. 已选条件条（唯一）：搜索词 + 文件夹/标签/类型/颜色/格式/整理状态芯片。
        //    所有入口都写同一份 `conds`；清除只有一处（连同搜索词一起清空）。
        if self.has_active_filters() {
            let mut bar = h_flex()
                .w_full()
                .h(px(30.))
                .gap(px(6.))
                .items_center()
                .overflow_hidden();

            if !self.navigation.search_text.trim().is_empty() {
                let text = self.navigation.search_text.trim().to_string();
                bar = bar.child(
                    condition_chip(&p, "chip:search")
                        .child(icon_el(IconName::Search, 11., p.text_tertiary))
                        .child(format!("“{text}”"))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.clear_search(window, cx);
                        })),
                );
            }

            for folder_id in &self.navigation.conds.folders {
                let id = folder_id.clone();
                let name = self
                    .collection.folders
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| f.name.clone())
                    .unwrap_or_else(|| id.clone());
                let tint = crate::folder_tint_for(&self.collection.folders, &id);
                bar = bar.child(
                    condition_chip(&p, format!("chip:folder:{id}"))
                        .child(icon_el(IconName::Folder, 11., tint))
                        .child(name)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_folder(&id);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for tag in &self.navigation.conds.tags {
                let t = tag.clone();
                bar = bar.child(
                    condition_chip(&p, format!("chip:tag:{t}"))
                        .child(format!("#{t}"))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_tag(&t);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for source in &self.navigation.conds.sources {
                let source = *source;
                let label = crate::state::external_search::source_label(source);
                bar = bar.child(
                    condition_chip(&p, format!("chip:source:{}", source.as_str()))
                        .child(label)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_source(source);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for kind in &self.navigation.conds.kinds {
                let kind = *kind;
                let label = match kind {
                    ItemKind::Image => crate::i18n::t("图像"),
                    ItemKind::Article => crate::i18n::t("剪藏"),
                    ItemKind::Video => crate::i18n::t("视频"),
                };
                bar = bar.child(
                    condition_chip(&p, format!("chip:kind:{label}"))
                        .child(icon_el(IconName::Type, 11., p.text_tertiary))
                        .child(label)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_kind(kind);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for hex in &self.navigation.conds.colors {
                let h = hex.clone();
                let sw = hex_to_hsla(&h);
                let label = super::color_filter_label(&h);
                bar = bar.child(
                    condition_chip(&p, format!("chip:color:{h}"))
                        .px(px(8.))
                        .child(
                            div()
                                .w(px(10.))
                                .h(px(10.))
                                .rounded(px(5.))
                                .bg(sw)
                                .border_1()
                                .border_color(p.card_border),
                        )
                        .child(div().text_size(px(11.)).child(label))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_color(&h);
                            this.forget_filter_custom_color_if_removed(&h);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for ext in &self.navigation.conds.exts {
                let e = ext.clone();
                bar = bar.child(
                    condition_chip(&p, format!("chip:ext:{e}"))
                        .text_size(px(11.))
                        .child(e.to_uppercase())
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_ext(&e);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for (key_suffix, label, active, is_untagged) in [
                ("uncategorized", crate::i18n::t("未分类"), self.navigation.conds.uncategorized, false),
                ("untagged", crate::i18n::t("未标签"), self.navigation.conds.untagged, true),
            ] {
                if !active {
                    continue;
                }
                bar = bar.child(
                    condition_chip(&p, format!("chip:{key_suffix}"))
                        .child(label)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if is_untagged {
                                this.navigation.conds.untagged = false;
                            } else {
                                this.navigation.conds.uncategorized = false;
                            }
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            if let Some(rating) = self.navigation.conds.rating {
                bar = bar.child(
                    condition_chip(&p, "chip:rating")
                        .child(icon_el(IconName::Star, 11., p.text_tertiary))
                        .child(super::rating_filter::rating_filter_label(rating))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.rating = None;
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            #[allow(unused_mut)]
            let mut clear_btn = div()
                .id("chip:clear-all")
                .ml(px(2.))
                .px(px(6.))
                .h(px(22.))
                .rounded(px(11.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(crate::i18n::t("清除筛选"))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.clear_all_filters(window, cx);
                }));
            #[cfg(feature = "devtools")]
            {
                clear_btn = clear_btn.relative().child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.chip_clear_all.clone(),
                ));
            }
            bar = bar.child(clear_btn);

            rows = rows.child(bar);
            has_rows = true;
        }

        has_rows.then_some(rows)
    }
}
