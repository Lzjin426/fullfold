//! Reader pane snapshot.

use super::*;

impl AppView {
    /// 快照页回报命中总数与激活下标：只认当前打开查找条且查询词一致的回报。
    pub(crate) fn apply_snapshot_find_report(
        &mut self,
        query: String,
        total: usize,
        active: usize,
        cx: &mut Context<Self>,
    ) {
        let matched = {
            let Some(clip) = self.clip_reader.as_mut() else {
                return;
            };
            if clip.view_mode != ReaderViewMode::Snapshot
                || !clip.find.open
                || clip.find.run.query != query
            {
                return;
            }
            clip.find.run.set_snapshot_matches(total, active);
            true
        };
        if matched {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
        }
    }

    /// 与侧栏共用浅底槽、单层投影及缓出滑动，文字颜色与滑块同步。
    /// `mode` / `toggle_w` 来自顶栏自适应布局计划：窄窗可退化为紧凑文字或纯图标。
    pub(super) fn reader_view_mode_toggle(
        &self,
        mode: super::header_layout::ViewToggleMode,
        toggle_w: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        use super::header_layout::ViewToggleMode;
        let p = self.palette;
        let current = self
            .clip_reader
            .as_ref()
            .map(|c| c.view_mode)
            .unwrap_or(ReaderViewMode::Clean);
        let slide = self.presentation.reader_seg_slide.value(Instant::now());
        let radius = crate::palette::RADIUS_TROUGH;
        let gap = crate::ui::metrics::SPACE_2;
        let icon_mode = matches!(mode, ViewToggleMode::Icon | ViewToggleMode::IconSmall);
        let compact_text = mode == ViewToggleMode::CompactText;
        let icon_size = if mode == ViewToggleMode::IconSmall { 12.0 } else { 14.0 };
        let (mut seg, thumb) = space_switch_parts(&p, slide, 0.0);
        if mode != ViewToggleMode::Hidden {
            seg = seg.w(px(toggle_w));
        }
        let mut thumb = Some(thumb);
        #[cfg(feature = "devtools")]
        {
            seg = seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_seg.clone(),
            ));
        }
        for (ix, (id, label, icon, value)) in [
            (
                "rvm:clean",
                crate::i18n::t("纯净阅读"),
                IconName::BookOpen,
                ReaderViewMode::Clean,
            ),
            (
                "rvm:snapshot",
                crate::i18n::t("网页快照"),
                IconName::Globe,
                ReaderViewMode::Snapshot,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = current == value;
            // 等宽分段是共享滑块百分比定位的结构前提；两个标签同为四字，视觉宽度不变。
            let tint = if ix == 0 {
                crate::palette::mix(p.text, p.text_secondary, slide)
            } else {
                crate::palette::mix(p.text_secondary, p.text, slide)
            };
            let mut tab = div()
                .id(id)
                .relative()
                .flex_1()
                .when(!icon_mode, |d| d.px(px(if compact_text { 4. } else { 10. })))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                // 外槽带 1px 边框：内段圆角需一并扣掉边框，保持真正同心。
                .rounded(px(crate::palette::concentric_radius(radius, gap + crate::ui::metrics::SEG_TROUGH_BORDER)))
                .cursor_pointer();
            if !icon_mode {
                tab = tab
                    .text_size(px(if compact_text { 11. } else { 12. }))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(tint);
            }
            // 滑块必须先画：它是绝对定位底色层，排在文字之后会把标签盖成水洗色。
            if let Some(tile) = thumb.take() {
                tab = tab.child(tile);
            }
            tab = tab
                .child(if icon_mode {
                    icon_el(icon, icon_size, tint).into_any_element()
                } else {
                    label.into_any_element()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_view_mode(value, cx);
                }));
            seg = seg.child(tab);
        }
        seg
    }

    /// 网页快照：外层统一报头（「网页快照 / 已保存的页面」，查找时右侧原位切换为查找条）
    /// 之下用 `canvas` 探针把精确 bounds 交给内嵌 WebView，WebView 自己作为原生子窗口
    /// 覆盖在上面（GPUI 不画它），报头与查找条永不被原生子窗口盖住。
    pub(super) fn render_snapshot_body(
        &mut self,
        _item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let supported = crate::snapshot_webview::supported();
        let state = self.snapshot_webview.state();
        let sink = self.snapshot_webview.viewport_sink();
        let scale = window.scale_factor();

        // 统一报头：与阅读正文列同宽对齐，下方细线与正文分隔；打开查找条时右侧原位
        // 替换为胶囊，不改变报头高度，WebView 原生子窗口 bounds 保持稳定。
        let (pane_w, max_w, side_pad, _, _) = self.reader_pane_geometry();
        let (pad_l, pad_r) = super::reader_column_pads(pane_w, max_w, side_pad);
        let find_open = self.clip_reader.as_ref().is_some_and(|c| c.find.open);
        let find_bar = if find_open {
            self.render_reader_find_bar(true, cx)
        } else {
            None
        };
        let mut mast_row = h_flex()
            .w_full()
            .h(px(44.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("网页快照")),
            );
        if let Some(bar) = find_bar {
            mast_row = mast_row.child(bar);
        } else {
            mast_row = mast_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("已保存的页面")),
            );
        }
        let masthead = div()
            .w_full()
            .flex_shrink_0()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .pt(px(20.))
            .pb(px(10.))
            .child(mast_row);

        let mut outer = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden()
            .child(masthead);

        // 底色与纯净阅读一致，WebView 尚未铺满时不会闪白。
        let mut host = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .relative()
            .bg(p.canvas)
            .overflow_hidden();

        // 网页演示 / Linux 没有内嵌 WebView：直接展示温和降级，把已经本地化的
        // snapshot.html 交给浏览器新标签页，避免停在无意义的「准备中」。
        if !supported {
            return outer.child(
                host.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Globe, 30., p.text_tertiary))
                        .child(
                            div()
                                .mt(px(8.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("当前平台未启用内嵌快照")),
                        )
                        .child(
                            div()
                                .mt(px(4.))
                                .max_w(px(420.))
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t(
                                    "本地化快照已随演示包分发，可在浏览器新标签页原样阅读",
                                )),
                        )
                        .child(self.snapshot_open_external_button(cx)),
                ),
            );
        }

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
                    // 任一次布局变化都补一帧：快捷键收起批注栏、最大化/还原、拖拽松手
                    // 都不会触发 GPUI 连续重绘，不补帧的话原生子窗口会停在旧尺寸盖住内容。
                    // 下一帧值相同就不再请求，天然只多一帧。
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .size_full();
        host = host.child(probe);

        let host = match &state {
            crate::snapshot_webview::SnapshotState::Ready => {
                match self.snapshot_webview.frozen_backdrop() {
                    crate::snapshot_webview::FrozenBackdrop::None => host,
                    crate::snapshot_webview::FrozenBackdrop::Image {
                        image,
                        size: (w, h),
                    } => host.child(img(image).absolute().top_0().left_0().w(px(w)).h(px(h))),
                    crate::snapshot_webview::FrozenBackdrop::Fallback => host.child(
                        v_flex()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .child(icon_el(IconName::Globe, 24., p.text_tertiary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("浮层展开中，关闭后恢复网页快照")),
                            ),
                    ),
                }
            }
            crate::snapshot_webview::SnapshotState::Creating => host.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("正在加载离线网页快照…")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("首次打开需要几秒钟准备时间")),
                    ),
            ),
            crate::snapshot_webview::SnapshotState::Failed(message) => {
                let reason = if supported {
                    message.clone()
                } else {
                    crate::i18n::t("当前平台未启用内嵌快照，可用系统浏览器查看").to_string()
                };
                host.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Globe, 30., p.text_tertiary))
                        .child(
                            div()
                                .mt(px(8.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("无法内嵌显示这篇网页快照")),
                        )
                        .child(
                            div()
                                .mt(px(4.))
                                .max_w(px(420.))
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(reason),
                        )
                        .child(self.snapshot_open_external_button(cx)),
                )
            }
            crate::snapshot_webview::SnapshotState::Idle => host.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("准备离线快照…")),
            ),
        };

        outer.child(host)
    }

    /// 「在浏览器打开离线快照」按钮（初始化失败/平台不支持时的温和降级）。
    pub(super) fn snapshot_open_external_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .id("snapshot:open-external")
            .mt(px(12.))
            .px(px(14.))
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(8.))
            .bg(p.raised)
            .border_1()
            .border_color(p.divider)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .cursor_pointer()
            .child(icon_el(IconName::ExternalLink, 14., p.text_secondary))
            .child(crate::i18n::t("在浏览器打开离线快照"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(path) = this.clip_reader.as_ref().and_then(|c| c.snapshot.clone()) {
                    #[cfg(target_family = "wasm")]
                    {
                        // 演示包的快照伪路径映射成同源 URL，在浏览器新标签页原样打开。
                        match crate::web_demo::asset_url(&path) {
                            Some(url) => {
                                this.bg.send(Job::OpenUrl(url));
                                this.show_notice(crate::i18n::t("已在新标签页打开离线快照").into());
                            }
                            None => this.show_notice(crate::i18n::t("无法打开离线快照").into()),
                        }
                    }
                    #[cfg(not(target_family = "wasm"))]
                    {
                        this.bg.send(Job::OpenPath(path));
                        this.show_notice(crate::i18n::t("已在浏览器打开离线快照").into());
                    }
                }
                cx.notify();
            }))
    }

    /// 切换阅读区呈现方式；切回纯净阅读时宿主会隐藏并卸载，空闲 30s 后释放子进程。
    pub(crate) fn set_reader_view_mode(&mut self, mode: ReaderViewMode, cx: &mut Context<Self>) {
        let from_clean = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.view_mode == ReaderViewMode::Clean);
        // 纯净阅读 → 网页快照：按滚动百分比接力；快照 → 纯净阅读用最近一次
        // 快照页回报的百分比恢复（首次进入快照仍从顶部开始）。
        if from_clean && mode == ReaderViewMode::Snapshot {
            if let Some(frac) = self.clean_scroll_fraction(cx) {
                self.presentation.snapshot_scroll_frac = frac;
                self.snapshot_webview.scroll_to_fraction(frac);
            }
        }
        let restore_clean_frac = (!from_clean && mode == ReaderViewMode::Clean)
            .then_some(self.presentation.snapshot_scroll_frac);
        {
            let Some(clip) = &self.clip_reader else {
                return;
            };
            if clip.view_mode == mode {
                return;
            }
            if mode == ReaderViewMode::Snapshot && clip.snapshot.is_none() {
                return;
            }
        }
        // 切换前先把正在编辑的批注暂存为未提交草稿，再彻底清空临时交互态。
        self.stash_active_annotation_draft(cx);
        // 快照页内一次性配图菜单随呈现切换作废。
        self.image_adopt_flow.snapshot_menu = None;
        // 网页快照没有原位视频播放语义：切过去时立即收口并卸载原位视频。
        // 页内查找跨呈现保留：纯净阅读搜正文，快照搜页面 DOM；无内嵌能力时才关闭。
        if mode == ReaderViewMode::Snapshot {
            self.video.deactivate_video();
            if crate::snapshot_webview::supported() {
                if let Some(find) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
                    find.run.reset_for_view_switch();
                }
                self.snapshot_webview.invalidate_find_sync();
            } else {
                self.close_reader_find_silent(cx);
            }
        } else if mode == ReaderViewMode::Clean {
            self.snapshot_webview.clear_find();
            if let Some(find) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
                find.run.reset_for_view_switch();
            }
        }
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        clip.view_mode = mode;
        clip.clear_annotation_transients();
        clip.toc_reset();
        // 切换渲染层时旧浮层一律作废：排版弹层/底部分组都不是快照页的元素，
        // 留着会被原生子窗口盖住或错位。
        clip.typography_open = false;
        clip.archive_confirm_open = false;
        clip.bottom_folder_open = false;
        // 分段共享滑块与模式同源：从当前动画位置接力（快速连点可中途反向）；
        // 系统要求减少动态效果时直接落位。
        let slide_target = if mode == ReaderViewMode::Snapshot {
            1.0
        } else {
            0.0
        };
        self.presentation.reader_seg_slide.switch_to(
            slide_target,
            cx.reduce_motion() || !crate::motion::ui_motion_enabled(),
            Instant::now(),
        );
        if let Some(frac) = restore_clean_frac {
            self.apply_clean_scroll_fraction(frac, cx);
        }
        if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.find.open && clip.find.run.has_query())
        {
            self.sync_clip_highlights(cx);
            if mode == ReaderViewMode::Clean {
                self.reveal_find_if_open(cx);
            }
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 纯净阅读当前滚动百分比（按滚动条像素偏移计算）。
    fn clean_scroll_fraction(&self, cx: &Context<Self>) -> Option<f32> {
        let tv = self.clip_reader.as_ref()?.tv_state.clone()?;
        let state = tv.read(cx);
        let list = state.list_state();
        let max = list.max_offset_for_scrollbar().y;
        if max <= px(0.) {
            return Some(0.0);
        }
        let cur = list.scroll_px_offset_for_scrollbar().y;
        Some((cur / max).clamp(0.0, 1.0))
    }

    /// 按百分比恢复纯净阅读滚动位置；虚拟列表尚未测量时静默跳过。
    fn apply_clean_scroll_fraction(&self, fraction: f32, cx: &Context<Self>) {
        let Some(tv) = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone()) else {
            return;
        };
        let state = tv.read(cx);
        let list = state.list_state();
        let max = list.max_offset_for_scrollbar().y;
        if max > px(0.) {
            list.set_offset_from_scrollbar(point(px(0.), max * fraction.clamp(0.0, 1.0)));
        }
    }
}
