//! Reader pane bottom.

use super::*;

impl AppView {
    pub(super) fn render_reader_bottom_bar(
        &mut self,
        item: &Item,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let id = item.id.clone();
        let tag_input = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tag_input.as_ref().map(|(inp, _)| inp.clone()));
        let folder_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.bottom_folder_open)
            .unwrap_or(false);

        let folder_label = if item.folders.is_empty() {
            "未分类".to_string()
        } else {
            item.folders
                .iter()
                .filter_map(|fid| self.collection.folders.iter().find(|f| &f.id == fid))
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join("、")
        };

        let tags_expanded = self
            .clip_reader
            .as_ref()
            .map(|c| c.bottom_tags_expanded)
            .unwrap_or(false);
        let mut tags_row = h_flex().flex_1().min_w(px(0.)).gap(px(5.)).items_center();
        let visible_tags: Vec<String> = if tags_expanded {
            item.tags.clone()
        } else {
            item.tags.iter().take(6).cloned().collect()
        };
        for tag in visible_tags {
            let t = tag.clone();
            let id_rm = id.clone();
            tags_row = tags_row.child(
                h_flex()
                    .id(format!("rp:btag:{t}"))
                    .h(px(22.))
                    .px(px(7.))
                    .gap(px(4.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(p.subtle)
                    .items_center()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .child(format!("#{t}"))
                    .child(
                        div()
                            .id(format!("rp:btag-x:{t}"))
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 10., p.text_tertiary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::Patch {
                                    id: id_rm.clone(),
                                    patch: Patch {
                                        remove_tags: vec![t.clone()],
                                        ..Default::default()
                                    },
                                });
                                cx.notify();
                            })),
                    ),
            );
        }
        // 超过 6 个标签：收拢成 +N 胶囊，点开显示全部（再点收起）。
        if item.tags.len() > 6 {
            let hidden = item.tags.len() - 6;
            tags_row = tags_row.child(
                div()
                    .id("rp:btag-more")
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(if tags_expanded {
                        "收起".to_string()
                    } else {
                        format!("+{hidden}")
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(c) = &mut this.clip_reader {
                            c.bottom_tags_expanded = !c.bottom_tags_expanded;
                        }
                        cx.notify();
                    })),
            );
        }

        if let Some(inp) = tag_input {
            tags_row = tags_row.child(div().w(px(150.)).child(Input::new(&inp).small()));
        } else {
            // 与检查器标签区的「+」胶囊钮同形态，不再单独用文字链。
            tags_row = tags_row.child(
                div()
                    .id("rp:add-tag-btn")
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(12.))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::Plus, 12., p.text_secondary))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_bottom_tag_input(window, cx);
                    })),
            );
        }

        let mut bar = h_flex()
            .relative()
            .h(px(38.))
            .px(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(p.divider)
            .bg(p.canvas)
            .child(tags_row)
            .child(
                h_flex()
                    .id("rp:folder-btn")
                    .h(px(24.))
                    .px(px(8.))
                    .gap(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .items_center()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::Folder, 13., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(folder_label),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(c) = &mut this.clip_reader {
                            c.bottom_folder_open = !c.bottom_folder_open;
                        }
                        cx.notify();
                    })),
            );

        if folder_open {
            let item_folders = item.folders.clone();
            let folders = self.collection.folders.clone();
            let folder_rows = folders.len();
            let mut pop = v_flex()
                .w_full()
                .p(px(6.))
                .gap(px(2.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            if folders.is_empty() {
                pop = pop.child(
                    div()
                        .p(px(8.))
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child("暂无文件夹，可在左侧栏新建"),
                );
            } else {
                for f in folders {
                    let has = item_folders.contains(&f.id);
                    let fid = f.id.clone();
                    let id_f = id.clone();
                    pop = pop.child(
                        h_flex()
                            .id(format!("rp:fpick:{}", f.id))
                            .h(px(28.))
                            .flex_shrink_0()
                            .px(px(8.))
                            .gap(px(7.))
                            .rounded(px(6.))
                            .bg(if has { p.accent_soft } else { transparent() })
                            .hover(|s| s.bg(p.hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, 13., folder_color(&f.id)))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .text_color(p.text)
                                    .text_ellipsis()
                                    .child(f.name.clone()),
                            )
                            .when(has, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let patch = if has {
                                    Patch {
                                        remove_folders: vec![fid.clone()],
                                        ..Default::default()
                                    }
                                } else {
                                    Patch {
                                        add_folders: vec![fid.clone()],
                                        ..Default::default()
                                    }
                                };
                                this.bg.send(Job::Patch {
                                    id: id_f.clone(),
                                    patch,
                                });
                                cx.notify();
                            })),
                    );
                }
            }
            // 绝对定位必须留在 Scrollable 外层：滚动层在文档流里，直接挂绝对定位会被裁掉。
            // 短列表不挂滚动，只有内容超过 260px 才限高。
            let natural = 12.0 + list_natural_height(folder_rows.max(1), 28.0, 2.0);
            let body: AnyElement = if natural > 260.0 {
                pop.max_h(px(260.))
                    .overflow_y_scrollbar()
                    .id(SharedString::from("rp:fpick-scroll"))
                    .into_any_element()
            } else {
                pop.into_any_element()
            };
            bar = bar.child(
                div()
                    .absolute()
                    .right(px(12.))
                    .bottom(px(42.))
                    .w(px(220.))
                    .child(body),
            );
        }

        bar
    }

    pub(super) fn render_typography_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let fs = self.settings.reader_font_size;
        let lh = self.settings.reader_line_height;
        let rw = self.settings.reader_width.clone();
        let font = self.settings.reader_font.clone();
        let indent = self.settings.reader_indent;

        // 026：弹层挂在阅读区自己的相对容器里，必须用阅读区本地宽度定位；
        // 三栏模式下若误用整窗宽度会飞出 overflow_hidden 右侧。
        let vh = self.viewport_h;
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let inspector = if self.chrome.inspector_state.collapsed() {
            0.0
        } else {
            self.chrome.inspector_spring.value.max(0.0)
        };
        let pane_w = crate::overlay_pos::pane_width(
            self.viewport_w,
            sidebar,
            feed,
            inspector,
        );
        let controls = crate::platform::caps::topbar_right_inset(14.0);
        const TYPO_POPOVER_W: f32 = 248.0;
        let desired_x = (pane_w - controls - 90.0 - TYPO_POPOVER_W).max(16.0);
        let view = crate::overlay_pos::Rect::new(
            0.0,
            52.0,
            pane_w,
            (vh - 52.0 - 72.0).max(120.0),
        );
        let placed = crate::overlay_pos::clamp_into((desired_x, 56.0), (TYPO_POPOVER_W, 340.0), view);
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(120.0)
        });

        let now = Instant::now();
        let lh_slide = self.presentation.settings_lh_slide.value(now);
        let rw_slide = self.presentation.settings_rw_slide.value(now);
        let font_slide = self.presentation.settings_font_slide.value(now);
        let inner_r = crate::palette::concentric_radius(crate::palette::RADIUS_TROUGH, 2.0);

        // 圆角壳只负责外壳（圆角 / 边框 / 阴影 / 内边距）；内容超高时由内层视口滚动。
        // 直接把 `overflow_y_scrollbar` 挂在圆角壳上会让 Scrollable 的矩形视口
        // 把外壳自身的底边圆角与阴影裁平（menu_panel 同款修法）。
        let inner_max = (max_h - 24.0).max(120.0);
        let mut rows = v_flex().w_full().gap(px(10.)).child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child("字号"),
                )
                .child(
                    seg_trough_shell(&p)
                        .items_center()
                        .child(
                            div()
                                .id("rp:fs-dec")
                                .w(px(30.))
                                .h(px(24.))
                                .rounded(px(inner_r))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .hover(|s| {
                                    s.bg(crate::palette::seg_thumb(&p))
                                        .text_color(p.text)
                                        .shadow(seg_thumb_shadow(p.is_dark))
                                })
                                .child("A-")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.settings.reader_font_size = this
                                        .settings
                                        .reader_font_size
                                        .saturating_sub(1)
                                        .max(fullfold_core::config::typography::READER_FONT_SIZE_MIN);
                                    this.save_preferences();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .w(px(30.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(fs.to_string()),
                        )
                        .child(
                            div()
                                .id("rp:fs-inc")
                                .w(px(30.))
                                .h(px(24.))
                                .rounded(px(inner_r))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .hover(|s| {
                                    s.bg(crate::palette::seg_thumb(&p))
                                        .text_color(p.text)
                                        .shadow(seg_thumb_shadow(p.is_dark))
                                })
                                .child("A+")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.settings.reader_font_size = (this.settings.reader_font_size + 1)
                                        .min(fullfold_core::config::typography::READER_FONT_SIZE_MAX);
                                    this.save_preferences();
                                    cx.notify();
                                })),
                        ),
                ),
        );

        // 行距（紧凑 / 舒适 / 宽松）：统一凹槽瓷片分段滑块。
        {
            let presets = fullfold_core::config::typography::READER_LINE_HEIGHT_PRESETS;
            let count = presets.len();
            let mut seg = seg_trough_shell(&p).w(px(156.));
            for (ix, (v, lbl)) in presets.into_iter().enumerate() {
                let active = (lh as i32 - v as i32).abs() <= 10;
                let mut tab = div()
                    .id(format!("rp:lh:{v}"))
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(24.))
                    .rounded(px(inner_r))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(seg_label_tint(
                        p.text,
                        p.text_secondary,
                        ix,
                        lh_slide,
                        count,
                    ));
                if ix == 0 {
                    tab = tab.child(seg_slide_thumb(
                        &p,
                        lh_slide,
                        count,
                        2.0,
                        crate::palette::RADIUS_TROUGH,
                    ));
                }
                tab = tab.child(lbl).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.settings.reader_line_height = v;
                    this.presentation.settings_lh_slide.set(
                        ix as f32 / count.saturating_sub(1).max(1) as f32,
                        cx.reduce_motion(),
                        Instant::now(),
                    );
                    this.save_preferences();
                    cx.notify();
                }));
                seg = seg.child(tab);
            }
            rows = rows.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("行距"),
                    )
                    .child(seg),
            );
        }

        // 版宽（窄 / 中 / 宽）：统一凹槽瓷片分段滑块。
        {
            let presets = [("narrow", "窄"), ("medium", "中"), ("wide", "宽")];
            let count = presets.len();
            let mut seg = seg_trough_shell(&p).w(px(156.));
            for (ix, (v, lbl)) in presets.into_iter().enumerate() {
                let active = rw == v;
                let mut tab = div()
                    .id(format!("rp:rw:{v}"))
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(24.))
                    .rounded(px(inner_r))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(seg_label_tint(
                        p.text,
                        p.text_secondary,
                        ix,
                        rw_slide,
                        count,
                    ));
                if ix == 0 {
                    tab = tab.child(seg_slide_thumb(
                        &p,
                        rw_slide,
                        count,
                        2.0,
                        crate::palette::RADIUS_TROUGH,
                    ));
                }
                tab = tab.child(lbl).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.settings.reader_width = v.to_string();
                    this.presentation.settings_rw_slide.set(
                        ix as f32 / count.saturating_sub(1).max(1) as f32,
                        cx.reduce_motion(),
                        Instant::now(),
                    );
                    this.save_preferences();
                    cx.notify();
                }));
                seg = seg.child(tab);
            }
            rows = rows.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("版宽"),
                    )
                    .child(seg),
            );
        }

        // 字体预设（黑体 / 宋体 / 楷体 / 圆体）：统一四段凹槽瓷片滑块。
        {
            let count = READER_FONT_PRESETS.len();
            let mut seg = seg_trough_shell(&p).w(px(180.));
            for (ix, (v, lbl)) in READER_FONT_PRESETS.into_iter().enumerate() {
                let active = font == v;
                let mut tab = div()
                    .id(format!("rp:font:{v}"))
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(24.))
                    .rounded(px(inner_r))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(seg_label_tint(
                        p.text,
                        p.text_secondary,
                        ix,
                        font_slide,
                        count,
                    ));
                if ix == 0 {
                    tab = tab.child(seg_slide_thumb(
                        &p,
                        font_slide,
                        count,
                        2.0,
                        crate::palette::RADIUS_TROUGH,
                    ));
                }
                tab = tab.child(lbl).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_font(v, cx);
                }));
                seg = seg.child(tab);
            }
            rows = rows.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("字体"),
                    )
                    .child(seg),
            );
        }

        // 首行缩进开关：顶部极细分隔线拉开呼吸感；默认关，与排版配置同组持久化。
        rows = rows.child(sep(&p)).child(
            h_flex()
                .id("rp:indent")
                .justify_between()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_indent(!indent, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child("首行缩进"),
                )
                .child(toggle_switch(&p, indent)),
        );

        let panel = v_flex()
            .w_full()
            .max_h(px(max_h))
            .p(px(12.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                rows.max_h(px(inner_max))
                    .overflow_y_scrollbar()
                    .id(SharedString::from("rp:typo-scroll")),
            );

        // overflow_y_scrollbar 会包一层 Scrollable；绝对定位必须放在外层包装上，
        // 否则滚动层本身仍在文档流里，弹层会被裁成不可见。
        div()
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .w(px(TYPO_POPOVER_W))
            .child(panel)
    }
}
