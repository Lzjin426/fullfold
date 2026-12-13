//! Reader pane selection video.

use super::*;

impl AppView {
    /// 窗口根层悬浮划词标注条（Cubox 风格双层紧凑胶囊：上层 5 色点 + 下层高亮/批注/复制，零页面抖动）。
    pub fn render_selection_popover(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips {
            return None;
        }
        if self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode == ReaderViewMode::Snapshot {
            return None;
        }
        let sel_snap = clip.pending_sel.clone()?;
        let active_color = clip.active_hl_color.clone();
        let active_dot = highlight_dot_hsla(&active_color);
        let p = self.palette;

        let pop_w = 176.0f32;
        let pop_h = 78.0f32;
        let sb = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let reader_left = sb + feed;
        let fallback_x = reader_left + ((self.viewport_w - reader_left) * 0.5).max(120.0);
        let anchor = clip
            .sel_popover_pos
            .unwrap_or_else(|| point(px(fallback_x), px(150.0)));

        // 026：优先放在选区上方，放不下自动翻到下方，并避开阅读顶栏与底部快捷栏。
        let view = crate::overlay_pos::Rect::new(
            reader_left,
            52.0,
            (self.viewport_w - reader_left).max(1.0),
            (self.viewport_h - 52.0 - 72.0).max(90.0),
        );
        let placed = crate::overlay_pos::place(
            crate::overlay_pos::Rect::new(anchor.x.as_f32(), anchor.y.as_f32(), 0.0, 20.0),
            (pop_w, pop_h),
            view,
            crate::overlay_pos::Side::Top,
        );
        let left = placed.x;
        let top = placed.y;

        let sel_hl = sel_snap.clone();
        let sel_note = sel_snap.clone();
        let active_for_hl = active_color.clone();
        let active_for_note = active_color.clone();
        let quote_copy = sel_snap.quote.clone();

        // 上层：5 色圆点胶囊
        let color_pill = h_flex()
            .h(px(34.))
            .px(px(10.))
            .gap(px(9.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .children(HL_COLORS.iter().map(|(key, _label, hex)| {
                let color_key = *key;
                let is_active = active_color == color_key;
                let sel_c = sel_snap.clone();
                div()
                    .id(format!("rp:hl-pick:{color_key}"))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded(px(9.))
                    .bg(rgb(*hex))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(is_active, |d| {
                        d.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(p.raised),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_c.clone(),
                                color_key,
                                false,
                                window,
                                cx,
                            );
                        }),
                    )
            }));

        // 下层：高亮 / 批注 / 复制 / 关闭 图标胶囊
        let action_pill = h_flex()
            .h(px(36.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .child(
                div()
                    .id("rp:hl-quick")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Highlighter, 15., active_dot))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_hl.clone(),
                                &active_for_hl,
                                false,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-note")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Pencil, 14.5, p.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_note.clone(),
                                &active_for_note,
                                true,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(p.divider))
            .child(
                div()
                    .id("rp:hl-copy")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Copy, 14., p.text_secondary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(ClipboardItem::new_string(quote_copy.clone()));
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                            }
                            this.show_notice("已复制选中文本".into());
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-dismiss")
                    .w(px(28.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 13., p.text_tertiary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                                if let Some(tv) = c.tv_state.clone() {
                                    tv.update(cx, |s, cx| s.clear_selection(cx));
                                }
                            }
                            cx.notify();
                        }),
                    ),
            );

        Some(
            v_flex()
                .absolute()
                .left(px(left))
                .top(px(top))
                .gap(px(5.))
                .items_start()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(color_pill)
                .child(action_pill),
        )
    }

    /// 视频条目的阅读区：已下载走内嵌播放器（Windows WebView2），未下载显示封面与下载四态。
    pub(super) fn render_video_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let id = item.id.clone();
        let ready_state = self.clip_reader.as_ref().and_then(|c| c.video.clone());
        let ready = ready_state.as_ref().is_some_and(|video| video.ready);
        let ready_file = ready_state.as_ref().and_then(|video| video.file.clone());
        // 拷出渲染所需的全部下载态，避免与后续 `&mut self` 取缩略图冲突。
        let dl_state = self
            .video.downloads
            .get(&id)
            .map(|dl| (dl.percent(), dl.phase, dl.cancelling, dl.downloaded, dl.total));
        let fail = self.video.failures.get(&id).cloned();
        let platform = video_platform_label(item);
        let session_platform = item
            .source_url
            .as_deref()
            .and_then(fullfold_core::video::detect_platform)
            .filter(|platform| fullfold_core::sites::video_platform_needs_session(platform));
        let platform_label = session_platform
            .as_deref()
            .and_then(fullfold_core::sites::video_platform_display_name)
            .unwrap_or("该平台");
        let has_session = session_platform.as_deref().is_some_and(|platform| {
            self.bridge
                .as_ref()
                .is_some_and(|bridge| bridge.has_video_session(platform))
        });
        let needs_session = session_platform.is_some() && !has_session;
        let source_url = item.source_url.clone();
        let thumb = self.thumb_for(&id, 1024);

        // 播放区高度跟随阅读栏宽度（16:9），窗口再大也不铺满整页。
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
        let player_h = ((pane_w - 56.0).min(880.0) * 9.0 / 16.0).clamp(200.0, 500.0);

        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(28.))
            .gap(px(14.))
            .items_center()
            .overflow_y_scrollbar();

        // 标题 + 来源 + 元信息
        let mut head = v_flex()
            .w_full()
            .max_w(px(900.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(platform) = platform.clone() {
            meta_parts.push(platform);
        }
        if item.duration_ms > 0 {
            meta_parts.push(duration_label(item.duration_ms));
        }
        if ready && item.width > 0 && item.height > 0 {
            meta_parts.push(format!("{}×{}", item.width, item.height));
        }
        if ready && item.bytes > 0 {
            meta_parts.push(crate::video_intake::bytes_label(item.bytes));
        }
        if !meta_parts.is_empty() {
            head = head.child(
                div()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary)
                    .child(meta_parts.join(" · ")),
            );
        }
        if let Some(url) = source_url {
            let site = site_name(Some(&url)).unwrap_or_else(|| url.clone());
            head = head.child(
                h_flex()
                    .id("rp:video-origin")
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(p.accent)
                    .child(site)
                    .child(icon_el(IconName::ExternalLink, 11., p.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // ---------- 播放区 ----------
        let mut player = div()
            .id("rp:video-player")
            .w_full()
            .max_w(px(900.))
            .h(px(player_h))
            .relative()
            .rounded(px(crate::snapshot_webview::PLAYER_CORNER_RADIUS))
            .bg(hsla(0., 0., 0.03, 1.))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden();

        // 封面帧垫底：播放器创建/遮挡/未下载时都靠它保持画面稳定。
        if let Some(path) = thumb.clone() {
            player = player.child(
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(crate::palette::inner_border_radius(
                        crate::snapshot_webview::PLAYER_CORNER_RADIUS,
                        1.0,
                    )))
                    .object_fit(ObjectFit::Cover),
            );
        } else {
            player = player.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::Video, 30., hsla(0., 0., 1., 0.45))),
            );
        }

        if ready && crate::snapshot_webview::video_webview_supported() {
            // 原生播放器子窗口覆盖在 canvas 探针上；GPUI 只负责量尺寸。
            let sink = self.snapshot_webview.viewport_sink();
            let scale = window.scale_factor();
            let probe_sink = sink.clone();
            let probe = canvas(
                move |bounds, window, _cx| {
                    let next = (
                        bounds.origin.x.as_f32(),
                        bounds.origin.y.as_f32(),
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                        scale,
                    );
                    if probe_sink.get() != next {
                        probe_sink.set(next);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .size_full();
            player = player.child(probe);
            match self.snapshot_webview.state() {
                crate::snapshot_webview::SnapshotState::Ready => {}
                crate::snapshot_webview::SnapshotState::Creating => {
                    player = player.child(video_scrim_text(&p, "正在准备播放器…", false));
                }
                crate::snapshot_webview::SnapshotState::Failed(message) => {
                    player = player.child(video_scrim_text(
                        &p,
                        &format!("无法内嵌播放：{message}"),
                        true,
                    ));
                }
                crate::snapshot_webview::SnapshotState::Idle => {
                    player = player.child(video_scrim_text(&p, "准备播放器…", false));
                }
            }
        } else if ready {
            // Linux 等暂无内嵌播放器的平台：明确给出系统播放器兜底。
            player = player.child(video_scrim_text(
                &p,
                "当前平台暂不支持内置播放，可用系统播放器打开",
                false,
            ));
        } else if let Some((percent, phase, cancelling, downloaded, total)) = dl_state {
            let text = if cancelling {
                "正在取消…".to_string()
            } else if phase == "remux" {
                "封装转码中…".to_string()
            } else {
                match percent {
                    Some(percent) => format!(
                        "{percent}% · {} / {}",
                        crate::video_intake::bytes_label(downloaded),
                        total
                            .map(crate::video_intake::bytes_label)
                            .unwrap_or_else(|| "未知大小".to_string())
                    ),
                    None => format!(
                        "下载中 · {}",
                        crate::video_intake::bytes_label(downloaded)
                    ),
                }
            };
            player = player.child(video_scrim_text(&p, &text, false));
        } else {
            // 未下载：封面中央给唯一主操作，状态条里不再重复。
            let hover = self.hover_value("video:dl-main");
            let main_id = id.clone();
            player = player.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        text_button(&p, "video:dl-main", TextButtonKind::Primary, hover)
                            .h(px(34.))
                            .px(px(16.))
                            .text_size(px(13.))
                            .cursor_pointer()
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("video:dl-main", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_video_download(main_id.clone(), cx);
                            }))
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(icon_el(IconName::Download, 13., hsla(0., 0., 1., 0.95)))
                                    .child("下载视频"),
                            ),
                    ),
            );
        }
        col = col.child(player);

        // ---------- 状态条：左状态文本，右动作 ----------
        let status_text = if let Some((percent, phase, cancelling, downloaded, total)) = dl_state {
            if cancelling {
                "正在取消下载…".to_string()
            } else if phase == "remux" {
                "下载完成，正在封装转码…".to_string()
            } else {
                match percent {
                    Some(percent) => format!(
                        "下载中 {percent}% · {}{}",
                        crate::video_intake::bytes_label(downloaded),
                        total
                            .map(|total| format!(
                                " / {}",
                                crate::video_intake::bytes_label(total)
                            ))
                            .unwrap_or_default()
                    ),
                    None => format!(
                        "下载中 · {}",
                        crate::video_intake::bytes_label(downloaded)
                    ),
                }
            }
        } else if ready {
            "已下载，可离线播放".to_string()
        } else if fail.is_some() {
            "下载失败".to_string()
        } else {
            "尚未下载 · 下载后可在本机离线观看".to_string()
        };
        let mut actions = h_flex().gap(px(6.)).items_center();
        if let Some((_, _, cancelling, ..)) = dl_state {
            if !cancelling {
                let cancel_id = id.clone();
                let hover = self.hover_value("video:cancel");
                actions = actions.child(
                    text_button(&p, "video:cancel", TextButtonKind::Secondary, hover)
                        .h(px(28.))
                        .px(px(11.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("video:cancel", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.cancel_video_download(&cancel_id, cx);
                        }))
                        .child("取消下载"),
                );
            }
        } else if let Some(_reason) = &fail {
            let hover = self.hover_value("video:retry");
            let retry_id = id.clone();
            actions = actions.child(
                text_button(&p, "video:retry", TextButtonKind::Primary, hover)
                    .h(px(28.))
                    .px(px(11.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("video:retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_video_download(retry_id.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(icon_el(IconName::RefreshCw, 12., hsla(0., 0., 1., 0.95)))
                            .child("重试"),
                    ),
            );
        }
        if ready {
            if let Some(file) = ready_file {
                let hover = self.hover_value("video:system");
                actions = actions.child(
                    text_button(&p, "video:system", TextButtonKind::Secondary, hover)
                        .h(px(28.))
                        .px(px(11.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("video:system", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::OpenPath(file.clone()));
                            cx.notify();
                        }))
                        .child("用系统播放器打开"),
                );
            }
        }
        col = col.child(
            h_flex()
                .w_full()
                .max_w(px(900.))
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(status_text),
                )
                .child(actions),
        );

        // 失败原因留在原处（重要错误不用会消失的提示）。
        if let Some(reason) = &fail {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(900.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(alpha_mul(p.danger, if p.is_dark { 0.14 } else { 0.08 }))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(p.danger)
                    .child(reason.clone()),
            );
        }

        // 需要登录态的平台（X / 微博 / 小红书 / 哔哩哔哩）说明：只在未下载且确有需要时出现。
        if needs_session {
            col = col.child(
                h_flex()
                    .w_full()
                    .max_w(px(900.))
                    .gap(px(7.))
                    .items_start()
                    .child(
                        div()
                            .mt(px(4.))
                            .w(px(7.))
                            .h(px(7.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(hsla(38. / 360., 0.85, 0.50, 1.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .line_height(relative(1.5))
                            .text_color(p.text_secondary)
                            .child(format!(
                                "{platform_label}视频通常需要登录态：在浏览器登录后，用扩展重新「存视频」并同意临时借用登录状态（仅本机、用过即清空），再回来下载。"
                            )),
                    ),
            );
        } else if session_platform.is_some() && !ready {
            col = col.child(
                h_flex()
                    .w_full()
                    .max_w(px(900.))
                    .gap(px(7.))
                    .items_start()
                    .child(
                        div()
                            .mt(px(4.))
                            .w(px(7.))
                            .h(px(7.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(hsla(142. / 360., 0.65, 0.45, 1.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .line_height(relative(1.5))
                            .text_color(p.text_secondary)
                            .child("已收到浏览器登录态：下载时临时使用，结束后立即清空、不落盘。"),
                    ),
            );
        }

        if !item.note.trim().is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(900.))
                    .p(px(12.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.subtle)
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(item.note.clone()),
            );
        }

        col.into_any_element()
    }
}
