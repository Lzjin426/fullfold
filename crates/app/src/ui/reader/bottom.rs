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
            crate::i18n::t("未分类").to_string()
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
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.divider)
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
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.divider)
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(if tags_expanded {
                        crate::i18n::t("收起").to_string()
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

        let article_like = matches!(item.kind, ItemKind::Article | ItemKind::Video);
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

            if article_like && item_folders.len() > 1 {
                pop = pop.child(
                    div()
                        .px(px(8.))
                        .py(px(5.))
                        .text_size(px(11.))
                        .line_height(relative(1.45))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("原有多个文件夹，选择后将只保留一个")),
                );
            }
            if article_like {
                // 单选模式：可选「未分类」清空归属；点当前文件夹不会反向取消。
                let checked = item_folders.is_empty();
                let id_clear = id.clone();
                pop = pop.child(
                    h_flex()
                        .id("rp:fpick:none")
                        .h(px(28.))
                        .flex_shrink_0()
                        .px(px(8.))
                        .gap(px(7.))
                        .rounded(px(6.))
                        .bg(if checked { p.accent_soft } else { transparent() })
                        .hover(|s| s.bg(p.hover))
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::Folder, 13., p.text_tertiary))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(p.text)
                                .text_ellipsis()
                                .child(crate::i18n::t("未分类")),
                        )
                        .when(checked, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::Patch {
                                id: id_clear.clone(),
                                patch: crate::app::folder_assign::folder_clear_article_patch(),
                            });
                            if let Some(c) = &mut this.clip_reader {
                                c.bottom_folder_open = false;
                            }
                            cx.notify();
                        })),
                );
            }
            if folders.is_empty() {
                pop = pop.child(
                    div()
                        .p(px(8.))
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("暂无文件夹，可在左侧栏新建")),
                );
            } else {
                for f in folders {
                    let has = item_folders.contains(&f.id);
                    let already_single = has && item_folders.len() == 1;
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
                                if article_like {
                                    if !already_single {
                                        this.bg.send(Job::Patch {
                                            id: id_f.clone(),
                                            patch: crate::app::folder_assign::folder_assign_patch(
                                                Some(ItemKind::Article),
                                                &fid,
                                            ),
                                        });
                                    }
                                    if let Some(c) = &mut this.clip_reader {
                                        c.bottom_folder_open = false;
                                    }
                                } else {
                                    let patch = if has {
                                        Patch {
                                            remove_folders: vec![fid.clone()],
                                            ..Default::default()
                                        }
                                    } else {
                                        crate::app::folder_assign::folder_assign_patch(None, &fid)
                                    };
                                    this.bg.send(Job::Patch {
                                        id: id_f.clone(),
                                        patch,
                                    });
                                }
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
        use crate::ui::settings_modal::{ink_switch, neutral_seg, neutral_seg_option, SettingsStyle};

        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let fs = self.settings.reader_font_size;
        let lh = fullfold_core::config::typography::clamp_reader_line_height(
            self.settings.reader_line_height,
        );
        let rw = self.settings.reader_width.clone();
        let font = self.settings.reader_font.clone();
        let indent = self.settings.reader_indent;

        // 026：弹层挂在阅读区自己的相对容器里，必须用阅读区本地宽度定位；
        // 抽屉并排展开时阅读区已收窄（reader_pane_base_width 已扣抽屉）。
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
        let pane_w = self.reader_pane_base_width();
        let controls = crate::platform::caps::topbar_right_inset(14.0);
        const TYPO_POPOVER_W: f32 = 316.0;
        let pane_left = sidebar + feed;
        let btn_anchor = self
            .navigation
            .tile_rects
            .get_visible("rp:typo", self.viewport_w, vh);
        let (desired_x, desired_y) = if let Some(r) = btn_anchor {
            (r.right() - pane_left - TYPO_POPOVER_W, r.bottom() + 6.0)
        } else {
            let x = self
                .navigation
                .typo_anchor_x
                .map(|wx| wx - pane_left - TYPO_POPOVER_W + 18.0)
                .unwrap_or_else(|| pane_w - controls - 90.0 - TYPO_POPOVER_W);
            (x, 56.0)
        };
        let view = crate::overlay_pos::Rect::new(
            0.0,
            52.0,
            pane_w,
            (vh - 52.0 - 72.0).max(120.0),
        );
        let placed = crate::overlay_pos::clamp_into(
            (desired_x.max(16.0), desired_y),
            (TYPO_POPOVER_W, 340.0),
            view,
        );
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(120.0)
        });
        let inner_max = (max_h - 14.0).max(120.0);

        let reset_h = self.hover_value("rp:typo:reset");
        let header = h_flex()
            .w_full()
            .h(px(29.))
            .px(px(3.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(crate::i18n::t("阅读排版")),
            )
            .child(
                div()
                    .id("rp:typo:reset")
                    .h(px(24.))
                    .px(px(4.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(s.hover, reset_h))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(crate::palette::mix(s.text2, s.text_strong, reset_h))
                    .child(crate::i18n::t("恢复默认"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("rp:typo:reset", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.reset_reader_typography(cx);
                    })),
            );

        let mut rows: Vec<AnyElement> = Vec::with_capacity(5);

        // 1. 正文字号：轨道内的 − / 数值 / + 步进器。
        let step_btn = |key: &'static str, icon: IconName| -> Stateful<Div> {
            let hover_bg = s.control_bg;
            div()
                .id(key)
                .w(px(25.))
                .h(px(24.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon_el(icon, 13., s.text2))
        };
        let stepper = h_flex()
            .h(px(28.))
            .p(px(2.))
            .gap(px(1.))
            .rounded(px(8.))
            .bg(s.seg_bg)
            .items_center()
            .child(step_btn("rp:fs-dec", IconName::Minus).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.settings.reader_font_size = this
                        .settings
                        .reader_font_size
                        .saturating_sub(1)
                        .max(fullfold_core::config::typography::READER_FONT_SIZE_MIN);
                    this.save_preferences();
                    cx.notify();
                },
            )))
            .child(
                div()
                    .min_w(px(29.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text_strong)
                    .child(fs.to_string()),
            )
            .child(step_btn("rp:fs-inc", IconName::Plus).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.settings.reader_font_size = (this.settings.reader_font_size + 1)
                        .min(fullfold_core::config::typography::READER_FONT_SIZE_MAX);
                    this.save_preferences();
                    cx.notify();
                },
            )));
        rows.push(typo_control_row(
            crate::i18n::t("正文字号"),
            stepper.into_any_element(),
            false,
            &p,
        )
        .into_any_element());

        // 2. 行距（中性灰槽 + 白色滑块）。
        {
            let presets = fullfold_core::config::typography::READER_LINE_HEIGHT_PRESETS;
            let mut seg = neutral_seg(&s);
            for (v, lbl) in presets.into_iter() {
                let active = (lh as i32 - v as i32).abs() <= 10;
                let key = format!("rp:lh:{v}");
                let hover = self.hover_value(&key);
                seg = seg.child(
                    neutral_seg_option(&s, key.clone(), crate::i18n::t(lbl), active, hover)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.settings.reader_line_height = v;
                            this.save_preferences();
                            cx.notify();
                        })),
                );
            }
            rows.push(typo_control_row(
                crate::i18n::t("行距"),
                seg.into_any_element(),
                true,
                &p,
            )
            .into_any_element());
        }

        // 3. 版心宽度（窄 / 适中 / 宽）。
        {
            let presets = [
                ("narrow", crate::i18n::t("窄")),
                ("medium", crate::i18n::t("适中")),
                ("wide", crate::i18n::t("宽")),
            ];
            let mut seg = neutral_seg(&s);
            for (v, lbl) in presets.into_iter() {
                let active = rw == v;
                let key = format!("rp:rw:{v}");
                let hover = self.hover_value(&key);
                seg = seg.child(
                    neutral_seg_option(&s, key.clone(), lbl, active, hover)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.settings.reader_width = v.to_string();
                            this.save_preferences();
                            cx.notify();
                        })),
                );
            }
            rows.push(typo_control_row(
                crate::i18n::t("版心宽度"),
                seg.into_any_element(),
                true,
                &p,
            )
            .into_any_element());
        }

        // 4. 正文字体（黑体 / 宋体 / 楷体 / 圆体）。
        {
            let mut seg = neutral_seg(&s);
            for (v, lbl) in READER_FONT_PRESETS.into_iter() {
                let active = font == v;
                let key = format!("rp:font:{v}");
                let hover = self.hover_value(&key);
                seg = seg.child(
                    neutral_seg_option(&s, key.clone(), crate::i18n::t(lbl), active, hover)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_reader_font(v, cx);
                        })),
                );
            }
            rows.push(typo_control_row(
                crate::i18n::t("正文字体"),
                seg.into_any_element(),
                true,
                &p,
            )
            .into_any_element());
        }

        // 5. 首行缩进两字：与设置页同一墨色开关（ink_switch）。
        rows.push(
            h_flex()
                .id("rp:indent")
                .w_full()
                .min_h(px(39.))
                .py(px(4.))
                .gap(px(10.))
                .border_t_1()
                .border_color(s.divider)
                .justify_between()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_indent(!indent, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(s.text)
                        .child(crate::i18n::t("首行缩进两字")),
                )
                .child(ink_switch(&s, indent))
                .into_any_element(),
        );

        let card = v_flex()
            .w_full()
            .px(px(10.))
            .rounded(px(10.))
            .bg(s.group_bg)
            .border_1()
            .border_color(p.divider)
            .children(rows);

        let open_set_h = self.hover_value("rp:typo:settings");
        let settings_row = h_flex()
            .id("rp:typo:settings")
            .w_full()
            .h(px(29.))
            .px(px(4.))
            .mt(px(1.))
            .justify_between()
            .items_center()
            .rounded(px(crate::palette::RADIUS_CHIP))
            .bg(alpha_mul(s.hover, open_set_h))
            .cursor_pointer()
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon_el(
                        IconName::Settings,
                        14.,
                        crate::palette::mix(s.text2, s.text_strong, open_set_h),
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(crate::palette::mix(s.text2, s.text_strong, open_set_h))
                            .child(crate::i18n::t("阅读器设置")),
                    ),
            )
            .child(icon_el(IconName::ChevronRight, 12., s.text3))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:typo:settings", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(c) = &mut this.clip_reader {
                    c.typography_open = false;
                }
                this.open_settings(crate::ui::settings_modal::SettingsTab::Reader, cx);
            }));

        let content = v_flex()
            .w_full()
            .gap(px(5.))
            .child(header)
            .child(card)
            .child(settings_row);

        // 浅灰圆角外壳（modal_bg）+ 白卡分组；滚动视口只包内容，外壳圆角与阴影不被裁平。
        let panel = v_flex()
            .w_full()
            .max_h(px(max_h))
            .px(px(11.))
            .pt(px(8.))
            .pb(px(6.))
            .rounded(px(crate::palette::RADIUS_POPOVER))
            .bg(s.modal_bg)
            .border_1()
            .border_color(s.border_soft)
            .shadow(s.popover_shadow.clone())
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                content
                    .max_h(px(inner_max))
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

/// 排版弹层单行：左侧标签 + 右侧控件，39px 行高内垂直居中；非首行顶部细分割线。
fn typo_control_row(label: &str, control: AnyElement, divider: bool, p: &crate::palette::Palette) -> Div {
    h_flex()
        .w_full()
        .min_h(px(39.))
        .py(px(4.))
        .gap(px(10.))
        .items_center()
        .justify_between()
        .when(divider, |d| d.border_t_1().border_color(p.divider))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_color(p.text)
                .child(label.to_string()),
        )
        .child(control)
}
