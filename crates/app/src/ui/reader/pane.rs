//! Reader pane pane.

use super::*;

impl AppView {
    pub fn render_reader_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // 信息栏展开时阅读区被并排挤窄：下限同步放宽，保证最小窗口也不把面板顶出屏幕。
        let inspector_open = self.chrome.inspector_spring.value > 0.5;
        let mut outer = v_flex()
            .relative()
            .flex_1()
            .min_w(px(if inspector_open { 300. } else { 360. }))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden()
            // 阅读区所有图片（含 TextView 正文内联图）统一走有界图片缓存；
            // 切文章 / 关闭阅读时由 tick_animations 释放旧纹理。
            .image_cache(self.library.reader_image_cache.clone());

        let Some(clip_id) = self.clip_reader.as_ref().map(|c| c.id.clone()) else {
            // 场景 58：剪藏空库主区引导 —— book-open + 「还没有剪藏」+ 说明 + 主按钮。
            let clips_empty = self.space == crate::AppSpace::Clips
                && self.collection.counts.all == 0
                && self.collection.counts.archived == 0
                && self.collection.counts.trashed == 0;
            if clips_empty {
                let hover = self.hover_value("empty:primary");
                return outer.child(
                    crate::ui::empty_clips::empty_clips_cta(&p, self.pair_connected, hover, cx),
                );
            }
            return outer.child(crate::ui::empty_state::empty_page_body(
                crate::ui::empty_state::empty_icon_glyph(IconName::BookOpen, &p),
                crate::ui::empty_state::empty_page_text(
                    &p,
                    crate::i18n::t("选择一篇剪藏开始阅读").to_string(),
                    crate::i18n::tf(
                        "点击中间列表即点即读 · 浏览器按 {} 一键剪藏",
                        &[("0", format!("{}", crate::ui::shortcuts::alt_shift_label("S")))],
                    ),
                    p.text_secondary,
                ),
            ));
        };

        let item_opt = self.clip_reader.as_ref().and_then(|c| c.item.clone());
        let is_article = item_opt
            .as_ref()
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(true);
        let hl_count = item_opt.as_ref().map(|i| i.highlights.len()).unwrap_or(0);
        let has_snapshot = self
            .clip_reader
            .as_ref()
            .map(|c| c.snapshot.is_some())
            .unwrap_or(false);
        let snapshot_mode = is_article
            && has_snapshot
            && self
                .clip_reader
                .as_ref()
                .map(|c| c.view_mode == ReaderViewMode::Snapshot)
                .unwrap_or(false);
        let annotations_visible = self.settings.reader_show_annotations
            && annotations::margin::margin_toggle_visible(
                is_article,
                snapshot_mode,
                hl_count,
            );
        // 页内查找在纯净阅读与网页快照都可用（快照由内嵌 WebView 内部查找；无内嵌能力平台隐藏）。
        let find_visible = is_article
            && (!snapshot_mode || crate::snapshot_webview::supported());
        let is_archived = item_opt
            .as_ref()
            .map(|i| i.status == ItemStatus::Archived)
            .unwrap_or(false);
        let focus_mode = self.clip_focus_mode;
        let typo_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.typography_open)
            .unwrap_or(false);
        let archive_confirm_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.archive_confirm_open)
            .unwrap_or(false);
        // 标注层：宽屏走右侧留白随文边注；窄窗纯净阅读走右侧滑出抽屉，绝不堆到正文底部。
        // drawer_open 与 Esc / 遮罩 / 关闭共用 annotation_drawer_visible 同一判定。
        self.sync_annotation_layout(snapshot_mode);
        let pane_w_base = self.reader_pane_base_width();
        let drawer_open = self.annotation_drawer_visible();
        let find_open = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.find.open);
        let more_open = self.navigation.popup == Some(crate::PopupKind::ReaderMore);
        let platform = crate::platform::caps();
        let mac = platform.is_macos;
        let focus_tip = crate::i18n::tf(
            "专注阅读（{k}）",
            &[("k", crate::ui::shortcuts::command_combo_label("reader.focus"))],
        );
        let find_tip = crate::i18n::tf(
            "在文章中查找（{k}）",
            &[("k", crate::ui::shortcuts::command_combo_label("search.find"))],
        );
        let typo_tip = crate::i18n::tf(
            "排版与字号（{k}）",
            &[(
                "k",
                format!(
                    "{} / {}",
                    crate::ui::shortcuts::command_combo_label("view.zoom_in"),
                    crate::ui::shortcuts::command_combo_label("view.zoom_out")
                ),
            )],
        );
        let archive_tip = if is_archived {
            crate::i18n::tf(
                "取消归档（{k}）",
                &[("k", crate::ui::shortcuts::command_combo_label("item.archive"))],
            )
        } else {
            crate::i18n::tf(
                "归档（{k}）",
                &[("k", crate::ui::shortcuts::command_combo_label("item.archive"))],
            )
        };
        let inspector_tip = crate::i18n::tf(
            "信息面板（{k}）",
            &[("k", crate::ui::shortcuts::command_combo_label("panel.inspector"))],
        );
        let more_tip = crate::i18n::tf(
            "更多（{k}）",
            &[("k", crate::ui::shortcuts::command_combo_label("reader.share"))],
        );
        let annotations_tip = format!(
            "{}（{}）",
            crate::i18n::t("划词标注"),
            crate::ui::shortcuts::command_combo_label("reader.annotations"),
        );
        let annotations_label = crate::i18n::tf("标注 ({n})", &[("n", hl_count.to_string())]);
        let clean_label = crate::i18n::t("纯净阅读");
        let snapshot_label = crate::i18n::t("网页快照");
        // 窗口控制区连续避让：信息栏并排展开后阅读栏不再贴窗右缘，
        // 右簇按钮随之收回，与图库顶栏 window_controls_avoid 同一规则。
        let controls_avoid = if !platform.window_controls_on_right {
            0.0
        } else {
            (crate::WINDOW_CONTROLS_W - self.chrome.inspector_spring.value.max(0.0)).max(0.0)
        };

        let (tools, history_label) = super::cloud_history_ui::reader_header_tools(is_article, find_visible, annotations_visible, self.cloud_history_header_available(is_article));
        let chrome_plan = self.reader_chrome_plan(header_layout::ReaderHeaderInput {
            pane_w: pane_w_base,
            focus_mac: focus_mode && mac,
            controls_avoid,
            tools: &tools,
            annotations_label: &annotations_label,
            translate_label: self.translate_button_label(),
            clean_label: &clean_label,
            snapshot_label: &snapshot_label,
            show_view_toggle: is_article && has_snapshot,
            history_label: (!history_label.is_empty()).then_some(history_label.as_str()),
            has_update_badge: (self.chrome.sidebar_collapsed || focus_mode)
                && crate::update::badge_model(&self.updates.status).is_some(),
        });
        let header_plan = chrome_plan.header;
        let margin_panel_plan = chrome_plan.margin_panel;
        // 与悬停气泡、归档确认同一份几何：顶栏浮层的真实矩形探针缺失时
        // 用它兜底锚定，保证信息栏展开/收起与窗口控制避让始终同源。
        self.navigation.reader_typo_right_inset =
            header_plan.tooltip_offset(&tools, "rp:typo", controls_avoid);
        self.navigation.reader_more_right_inset =
            header_plan.tooltip_offset(&tools, "rp:more", controls_avoid);

        // ---------- 顶部 52px 工具栏：统一纯图标，低频操作收进「··· 更多」 ----------
        let mut header = h_flex()
            .relative()
            .h(px(header_layout::READER_HEADER_H))
            .pl(px(header_plan.pad_l))
            .gap(px(header_plan.gap))
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .bg(p.canvas);
        header = header.pr(px(header_plan.pad_r_base + controls_avoid));

        // 左：全屏专注阅读（最高频的沉浸开关，保留独立位置）
        header = header.child(
            self.reader_tool_btn(
                "rp:focus",
                if focus_mode {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                },
                &focus_tip,
                focus_mode,
                None,
                None,
                header_plan.btn_w,
            )
            .relative()
            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "rp:focus".into()))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:focus", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:focus");
                } else {
                    this.tip_leave("reader-top", "rp:focus");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:focus");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_clip_focus(cx);
            })),
        );

        // 左二：纯净阅读 | 网页快照（仅文章且存在离线快照时出现）。
        if is_article
            && has_snapshot
            && header_plan.view_toggle != header_layout::ViewToggleMode::Hidden
        {
            header = header.child(self.reader_view_mode_toggle(
                header_plan.view_toggle,
                header_plan.view_toggle_w,
                cx,
            ));
        }

        // 中间空白区可拖窗
        header = header.child(
            div()
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        );

        // 右：高频入口 —— 页内查找 / 排版 / 批注 / 归档 / 更多 / 信息面板。
        // 原文、复制、分享导出一律收进「更多」，每种功能与快捷键保持原样。

        // 页内查找入口：仅纯净阅读显示；网页快照由内嵌 WebView 接管，不给入口。
        // 打开查找条时按钮保持柔和激活态，点击再次关闭。
        if find_visible {
            header = header.child(
                self.reader_tool_btn(
                    "rp:find",
                    IconName::Search,
                    &find_tip,
                    find_open,
                    None,
                    None,
                    header_plan.btn_w,
                )
                .relative()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "rp:find".into()))
                .track_focus(&self.reader_find_focus)
                .border_1()
                .border_color(crate::palette::transparent())
                .focus_visible(move |style| style.border_color(p.accent))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:find", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:find");
                    } else {
                        this.tip_leave("reader-top", "rp:find");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:find");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.clip_reader.as_ref().is_some_and(|c| c.find.open) {
                        this.close_reader_find(window, cx);
                    } else {
                        this.open_reader_find(window, cx);
                    }
                })),
            );
        }

        if is_article {
            header = header.child(
                self.reader_tool_btn(
                    "rp:typo",
                    IconName::Type,
                    &typo_tip,
                    typo_open,
                    None,
                    None,
                    header_plan.btn_w,
                )
                .relative()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "rp:typo".into()))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:typo", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:typo");
                    } else {
                        this.tip_leave("reader-top", "rp:typo");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:typo");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    let opening = this
                        .clip_reader
                        .as_ref()
                        .map(|c| !c.typography_open)
                        .unwrap_or(false);
                    // 排版弹层与查找条共享右上角，开排版时静默收起查找条，避免叠压。
                    if opening {
                        this.close_reader_find_silent(cx);
                    }
                    if let Some(c) = &mut this.clip_reader {
                        c.typography_open = !c.typography_open;
                    }
                    this.dismiss_transient_overlays();
                    this.navigation.typo_anchor_x = if opening {
                        Some(f32::from(ev.position().x))
                    } else {
                        None
                    };
                    cx.notify();
                })),
            );
        }

        if is_article { header = header.child(self.render_reader_translate_button(&header_plan, cx)); }

        if let Some(toggle) =
            self.render_margin_toggle(is_article, snapshot_mode, hl_count, &annotations_label, &header_plan, cx)
        {
            header = header.child(toggle);
        }

        header = header.child(
            self.reader_tool_btn(
                "rp:archive",
                if is_archived {
                    IconName::ArchiveRestore
                } else {
                    IconName::Archive
                },
                &archive_tip,
                false,
                None,
                None,
                header_plan.btn_w,
            )
            .relative()
            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "rp:archive".into()))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:archive", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:archive");
                } else {
                    this.tip_leave("reader-top", "rp:archive");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:archive");
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                // 归档不可一眼撤销：先弹锚定按钮的轻量确认；取消归档保持一步直达。
                // 重复点击不在这里收气泡（mouse_down_out 已先收起再被点开属预期），
                // 关闭走 Esc / 取消 / 点其他位置。
                if is_archived {
                    this.toggle_clip_archive(cx);
                } else if this.clip_reader.is_some() {
                    // 确认气泡与查找条同角显示：先静默收起查找条，避免叠压。
                    this.close_reader_find_silent(cx);
                    if let Some(clip) = &mut this.clip_reader {
                        clip.archive_confirm_open = true;
                    }
                    this.dismiss_transient_overlays();
                    cx.notify();
                }
            })),
        );

        header = header.child(
            self.reader_dots_btn("rp:more", more_open, header_plan.btn_w)
                .relative()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(
                    &self.navigation.tile_rects,
                    "rp:more".into(),
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:more", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:more");
                    } else {
                        this.tip_leave("reader-top", "rp:more");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:more");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.navigation.popup == Some(crate::PopupKind::ReaderMore) {
                        this.close_popup();
                    } else {
                        // 菜单弹层与查找条同在右上角：开弹层前静默收起查找条。
                        this.close_reader_find_silent(cx);
                        this.open_popup(crate::PopupKind::ReaderMore, false);
                    }
                    cx.notify();
                })),
        );

        // 信息面板开关：顶栏最右按钮，位于「更多」右侧；窗口控制区避让由顶栏
        // 统一的右侧留白（WINDOW_CONTROLS_W）保证。再次点击本按钮收起面板。
        let inspector_open = !self.chrome.inspector_state.collapsed();
        let mut inspector_btn = self
            .reader_tool_btn(
                "rp:inspector",
                IconName::PanelRight,
                &inspector_tip,
                inspector_open,
                None,
                None,
                header_plan.btn_w,
            )
            .relative()
            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "rp:inspector".into()))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:inspector", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:inspector");
                } else {
                    this.tip_leave("reader-top", "rp:inspector");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:inspector");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_inspector();
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        {
            inspector_btn = inspector_btn.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.inspector_toggle.clone(),
            ));
        }
        header = header.child(inspector_btn);
        #[cfg(not(target_family = "wasm"))]
        if let Some(btn) = self.render_reader_cloud_history_btn(header_plan.show_history, header_plan.history_w, &history_label, cx) { header = header.child(btn); }
        // 侧栏收起（或专注阅读隐藏侧栏）时，20px 更新圆徽无缝接管到主窗口顶栏最右。
        if header_plan.show_update_badge {
            if let Some(badge) = self.render_update_badge(
                "update:badge:top",
                crate::ui::widgets::TipPlacement::BelowRight,
                cx,
            ) {
                header = header.child(badge);
            }
        }

        #[cfg(feature = "devtools")]
        {
            header = header.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_header.clone(),
            ));
        }
        // 视频放大灯箱打开时隐藏底层顶栏按钮，避免与灯箱右上关闭键重叠。
        if self.video.lightbox.is_some() { header = div().h(px(header_layout::READER_HEADER_H)).w_full().flex_shrink_0().bg(p.canvas); }
        outer = outer.child(header);
        // 活跃原位视频播放期原生子窗口存在：顶栏气泡同样收在 52px 顶栏带内。
        let video_mode = !snapshot_mode
            && self.video.active_video.as_ref().is_some_and(|(aid, _)| {
                item_opt.as_ref().is_some_and(|item| item.id == *aid)
            });

        // 纯图标顶栏的悬停说明：自绘轻量气泡，避免依赖未挂载的全局 tooltip 宿主。
        // 网页快照 / 视频播放模式下抑制向下伸入内容区的气泡，避免鼠标移过顶栏按钮触发闪烁。
        let tool_tips = header_layout::ReaderToolTips {
            focus: &focus_tip,
            find: &find_tip,
            typo: &typo_tip,
            translate: crate::i18n::t("全文翻译"),
            annotations: &annotations_tip,
            archive: &archive_tip,
            inspector: &inspector_tip,
            more: &more_tip,
            history: &history_label,
        };
        let hover_tip = self.reader_hover_tip(
            &tools,
            &tool_tips,
            &header_plan,
            controls_avoid,
            snapshot_mode || video_mode,
            typo_open,
        );

        // ---------- 中间正文区（主阅读 + 可选右侧标注抽屉） ----------
        let mut main_row = h_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_hidden();

        // 切换条目时优先保留上一篇已加载的展示；只有「首屏还没有任何内容」才显示载入态，
        // 避免每次切文章都闪一次「正在载入内容…」并把底部归类栏挤掉。
        let loading = self
            .clip_reader
            .as_ref()
            .map(|c| c.loading)
            .unwrap_or(false);
        // 整页加载失败时从列表摘要里取原文地址，给恢复按钮用（失败态 item 已清空）。
        let error_source_url = self
            .clip_reader
            .as_ref()
            .and_then(|c| self.collection.items.iter().find(|i| i.id == c.id))
            .and_then(|i| i.source_url.clone());
        let main_body: AnyElement = if loading && item_opt.is_none() {
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("正在载入内容…"))
                .into_any_element()
        } else if let Some(err) = self.clip_reader.as_ref().and_then(|c| c.error.clone()) {
            let retry_hover = self.hover_value("rp:error-retry");
            let origin_hover = self.hover_value("rp:error-origin");
            let mut actions = h_flex().gap(px(8.)).child(
                text_button(&p, "rp:error-retry", TextButtonKind::Secondary, retry_hover)
                    .h(px(28.))
                    .px(px(12.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .child(crate::i18n::t("重试"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("rp:error-retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.retry_clip_reader(cx);
                    })),
            );
            if let Some(url) = error_source_url.clone() {
                actions = actions.child(
                    text_button(&p, "rp:error-origin", TextButtonKind::Secondary, origin_hover)
                        .h(px(28.))
                        .px(px(12.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .child(crate::i18n::t("在浏览器中打开原网页"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("rp:error-origin", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        })),
                );
            }
            v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(
                    div()
                        .max_w(px(460.))
                        .text_size(px(13.))
                        .line_height(relative(1.5))
                        .text_color(p.danger)
                        .child(crate::i18n::tf("加载失败：{err}", &[("err", format!("{}", err))])),
                )
                .child(actions)
                .into_any_element()
        } else if let Some(item) = item_opt.clone() {
            if item.kind == ItemKind::Article || item.kind == ItemKind::Video {
                if item.kind == ItemKind::Article && snapshot_mode {
                    self.render_snapshot_body(&item, window, cx).into_any_element()
                } else {
                    self.render_article_body(&item, window, cx).into_any_element()
                }
            } else {
                self.render_clipped_image_body(&item, window, cx)
            }
        } else {
            div().flex_1().h_full().into_any_element()
        };

        main_row = main_row.child(main_body);

        // 窄窗右侧标注抽屉：覆盖正文右侧 + 轻遮罩，不挤压正文宽度、不占布局高度。
        if drawer_open
            && let Some(item) = item_opt.as_ref()
            && let Some(layer) = self.render_annotation_drawer(item, cx)
        {
            main_row = main_row.child(layer);
        }
        main_row = self.attach_reader_cloud_undo_receipt(main_row, &clip_id, pane_w_base, cx);
        outer = outer.child(main_row);

        // 宽屏标注面板只在顶栏底线以下的内容区展开；顶栏永远全宽通栏、原地不动。
        if let Some(panel_plan) = margin_panel_plan
            && let Some(item) = item_opt.as_ref()
            && let Some(panel) = self.render_annotation_margin_panel(item, &panel_plan, cx)
        {
            outer = outer.child(panel);
        }

        // 页内查找条：悬浮在阅读区右上角，绝对定位不挤动正文版面。
        if let Some(find_bar) = self.render_reader_find_bar(cx) {
            outer = outer.child(find_bar);
        }

        // 切条目但仍在预处理图片时，保留上一篇正文并压一条 2px 进度线，
        // 让用户知道点击已生效；绝对定位不占布局高度，不会引发二次跳动。
        if loading && item_opt.is_some() {
            outer = outer.child(
                div()
                    .absolute()
                    .top(px(header_layout::READER_HEADER_H))
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(p.accent),
            );
        }

        // ---------- 底部常驻快捷归类栏（标签 + 文件夹） ----------
        if let Some(item) = item_opt {
            outer = outer.child(self.render_reader_bottom_bar(&item, window, cx));
        }

        if let Some((text, offset, left_side, slot_w)) = hover_tip {
            // 共享气泡按真实按钮矩形锚定，实测文字宽度并在可用视口内翻侧/限宽换行。
            // 快照 / 视频原生 WebView 从 52px 起盖住正文区：把原生层避让作为可用区域输入，
            // 气泡只能落在顶栏带内。层级：晚于正文与查找条挂载，向下伸出不被压住。
            let anchor_x = if left_side {
                offset
            } else {
                (pane_w_base - offset - slot_w).max(0.0)
            };
            let anchor =
                crate::overlay_pos::Rect::new(anchor_x, 0.0, slot_w.max(1.0), header_layout::READER_HEADER_H);
            let native_avoid = snapshot_mode || video_mode;
            let usable_h = if native_avoid {
                header_layout::READER_HEADER_H + crate::overlay_pos::SAFE_MARGIN
            } else {
                self.viewport_h.max(1.0)
            };
            let viewport =
                crate::overlay_pos::Rect::new(0.0, 0.0, pane_w_base.max(1.0), usable_h);
            outer = outer.child(crate::ui::tooltip::tip_bubble_at(
                &p,
                window,
                &text,
                anchor,
                viewport,
                crate::overlay_pos::Side::Bottom,
            ));
        }

        // ---------- 归档二次确认气泡（锚定顶栏归档按钮） ----------
        if archive_confirm_open && !is_archived {
            let tip_y = header_plan.tooltip_offset(&tools, "rp:archive", controls_avoid);
            let pane_w = crate::overlay_pos::pane_width(
                self.viewport_w,
                if self.clip_focus_mode {
                    0.0
                } else {
                    self.chrome.sidebar_spring.value.max(0.0)
                },
                if self.clip_focus_mode {
                    0.0
                } else {
                    self.collection.content_w
                },
                if self.chrome.inspector_state.collapsed() {
                    0.0
                } else {
                    self.chrome.inspector_spring.value.max(0.0)
                },
            );
            let right = tip_y.min(pane_w - 216.0 - 8.0).max(8.0);
            let cancel_hover = self.hover_value("rp:archive-cancel");
            let ok_hover = self.hover_value("rp:archive-ok");
            let bubble = v_flex()
                .id("rp:archive-confirm")
                .absolute()
                .top(px(56.))
                .right(px(right))
                .w(px(216.))
                .p(px(12.))
                .gap(px(10.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                // 点外即取消：气泡开着时绝不以任何隐式路径归档。
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        clip.archive_confirm_open = false;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child(crate::i18n::t("归档这篇？")),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            text_button(&p, "rp:archive-cancel", TextButtonKind::Secondary, cancel_hover)
                                .h(px(26.))
                                .px(px(10.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("rp:archive-cancel", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(clip) = &mut this.clip_reader {
                                        clip.archive_confirm_open = false;
                                    }
                                    cx.notify();
                                }))
                                .child(crate::i18n::t("取消")),
                        )
                        .child(
                            text_button(&p, "rp:archive-ok", TextButtonKind::Primary, ok_hover)
                                .h(px(26.))
                                .px(px(10.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("rp:archive-ok", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.toggle_clip_archive(cx);
                                }))
                                .child(crate::i18n::t("归档")),
                        ),
                );
            outer = outer.child(bubble);
        }

        // ---------- 排版设置弹层 ----------
        if is_article && typo_open {
            outer = outer.child(self.render_typography_popover(cx));
        }
        if let Some(menu) = self.render_translate_menu(cx) { outer = outer.child(menu); }

        #[cfg(feature = "devtools")]
        {
            outer = outer.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_pane.clone(),
            ));
        }

        outer
    }
}
