//! 纯净阅读正文目录：左缘常显刻度条、悬停平滑展开目录卡与点击跳转。

use super::*;

/// 左缘刻度条占位宽度与少标题时的最小悬停热区高度（避免 2 条标题只剩 28×20 透明区）。
pub(crate) const TOC_RAIL_W: f32 = 28.0;
pub(crate) const TOC_RAIL_MIN_HIT_H: f32 = 64.0;

/// 各级标题刻度的视觉长度：加上左缘 10px 偏移不超过常规 28px 侧距，绝不压正文。
pub(crate) fn toc_tick_width(level: u8) -> f32 {
    match level {
        1 => 18.0,
        2 => 12.0,
        _ => 8.0,
    }
}

/// 刻度条实际可悬停高度：标题少时补足到舒适热区，标题多时不突破正文可用高度。
pub(crate) fn toc_rail_hit_height(count: usize, max_rail_h: f32) -> f32 {
    toc_tick_layout(count, max_rail_h)
        .1
        .max(TOC_RAIL_MIN_HIT_H)
}

/// 目录交互区尺寸：展开态与收起态共用左上角，展开始终是收起态的超集，
/// 指针停在刻度上时区域变大不会把指针落到区外。
pub(crate) fn toc_zone_bounds(
    card_w: f32,
    card_h: f32,
    rail_hit_h: f32,
    active_shell: bool,
) -> (f32, f32) {
    if active_shell {
        (card_w, card_h.max(rail_hit_h))
    } else {
        (TOC_RAIL_W, rail_hit_h)
    }
}

impl ClipReaderState {
    fn toc_set_target(&mut self, open: bool, reduce_motion: bool, now: Instant) {
        let target = if open { 1.0 } else { 0.0 };
        if reduce_motion {
            self.toc_anim.jump(target);
            return;
        }
        if self.toc_anim.done(now) && (self.toc_anim.value(now) - target).abs() < 0.001 {
            return;
        }
        self.toc_anim.retarget(
            target,
            crate::motion::TOC_OPEN_MS,
            crate::motion::Curve::EaseOut,
            now,
        );
    }

    /// 指针进入刻度条/目录卡：取消待收起计时并展开（可中途反向接力）。
    pub(crate) fn toc_enter(&mut self, reduce_motion: bool, now: Instant) {
        self.toc_close_gen = self.toc_close_gen.wrapping_add(1);
        self.toc_close_pending = false;
        self.toc_hovered = true;
        self.toc_dismissed = false;
        self.toc_set_target(true, reduce_motion, now);
    }

    /// 指针离开：不立即收起，登记一代延迟计时；期间卡片保持展开，重新进入会取消它。
    pub(crate) fn toc_begin_leave(&mut self, reduce_motion: bool, now: Instant) -> Option<u64> {
        self.toc_hovered = false;
        if self.toc_pinned {
            self.toc_set_target(true, reduce_motion, now);
            return None;
        }
        if self.toc_dismissed {
            self.toc_close_pending = false;
            self.toc_set_target(false, reduce_motion, now);
            return None;
        }
        self.toc_close_gen = self.toc_close_gen.wrapping_add(1);
        self.toc_close_pending = true;
        Some(self.toc_close_gen)
    }

    /// 延迟计时到点：仅当这一代仍有效且指针没回来时才真正收起。
    pub(crate) fn toc_finish_leave(
        &mut self,
        generation: u64,
        reduce_motion: bool,
        now: Instant,
    ) -> bool {
        if generation != self.toc_close_gen || self.toc_hovered || self.toc_pinned {
            return false;
        }
        if self.toc_dismissed {
            self.toc_close_pending = false;
            return false;
        }
        self.toc_close_pending = false;
        self.toc_set_target(false, reduce_motion, now);
        true
    }

    /// Esc / 外点立即收起并记下本次指针离开期间的抑制；重新进入刻度条会复位。
    pub(crate) fn toc_dismiss(&mut self, reduce_motion: bool, now: Instant) {
        self.toc_close_gen = self.toc_close_gen.wrapping_add(1);
        self.toc_close_pending = false;
        self.toc_pinned = false;
        self.toc_hovered = false;
        self.toc_dismissed = true;
        self.toc_set_target(false, reduce_motion, now);
    }

    /// 切文章 / 切换纯净↔快照时复位，避免旧延迟计时把新页面目录留在半开态。
    pub(crate) fn toc_reset(&mut self) {
        self.toc_close_gen = self.toc_close_gen.wrapping_add(1);
        self.toc_close_pending = false;
        self.toc_pinned = false;
        self.toc_hovered = false;
        self.toc_dismissed = false;
        self.toc_anim.jump(0.0);
    }

    /// 当前可绘制进度：减弱动态直接取目标态，否则读取可中途反向的补间。
    pub(crate) fn toc_progress(&self, reduce_motion: bool, now: Instant) -> f32 {
        if reduce_motion {
            if self.toc_open() { 1.0 } else { 0.0 }
        } else {
            self.toc_anim.value(now).clamp(0.0, 1.0)
        }
    }
}

impl AppView {
    /// 阅读区左缘刻度条：常显可辨刻度、当前章节跟随高亮；悬停平滑展开目录卡，移入卡片不断开。
    pub(super) fn render_toc(&mut self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ITEM_H: f32 = 30.0;
        const CARD_PAD: f32 = 6.0;

        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.toc.is_empty() {
            return None;
        }
        let toc = clip.toc.clone();
        let current = clip.toc_current;
        let open_target = clip.toc_open();
        let now = Instant::now();
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let progress = clip.toc_progress(reduce_motion, now);

        let card_w = if compact { 168.0 } else { 240.0 };
        let max_card_h = (self.viewport_h - 260.0).clamp(200.0, 460.0);
        let card_h = ((toc.len() as f32) * ITEM_H + CARD_PAD * 2.0).min(max_card_h);
        // 标题很多时间距同步收缩：整列高度绝不超过阅读区可用高度（不设硬下限，避免溢出）。
        let max_rail_h = (self.viewport_h - 300.0).clamp(140.0, 460.0);
        let (slot, rail_visual_h) = toc_tick_layout(toc.len(), max_rail_h);
        let rail_hit_h = toc_rail_hit_height(toc.len(), max_rail_h);
        let active_shell = open_target || progress > 0.001;
        let show_card = active_shell;
        let (zone_w, zone_h) = toc_zone_bounds(card_w, card_h, rail_hit_h, active_shell);

        let mut list = v_flex()
            .id("toc:list")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();
        for (ix, entry) in toc.iter().enumerate() {
            let is_current = current == Some(ix);
            let indent = match entry.level {
                2 => 14.0,
                3 => 28.0,
                _ => 0.0,
            };
            let mut row = div()
                .id(format!("toc:item:{ix}"))
                .relative()
                // 行高随标题折行自适应：固定行高会把第二行文字压到下一条目上。
                .min_h(px(ITEM_H))
                .py(px(3.0))
                .w_full()
                .flex_shrink_0()
                .pl(px(8.0 + indent))
                .pr(px(8.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(if is_current { p.accent } else { p.text_secondary })
                .when(is_current, |d| d.font_weight(FontWeight::MEDIUM))
                .when(!is_current, |d| d.hover(|s| s.bg(alpha_mul(p.hover, 0.8))))
                .child(
                    div()
                        .min_w(px(0.))
                        // 最多两行，超出在第二行末省略；不能只靠单行截断——
                        // 截断后的文本在换行布局里仍可能再折行，撑破固定行高。
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(entry.title.clone()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toc_goto(ix, cx);
                }));
            #[cfg(feature = "devtools")]
            if ix == 0 {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.toc_first_item.clone(),
                ));
            }
            list = list.child(row);
        }

        let card = v_flex()
            .id("toc:card")
            .relative()
            .w_full()
            .h(px(card_h))
            .rounded(px(12.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .p(px(CARD_PAD))
            .child(list);
        #[cfg(feature = "devtools")]
        let card = card.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.toc_panel.clone(),
        ));

        let idle_tick = alpha_mul(p.text_secondary, 0.42);
        let mut rail = v_flex()
            .id("toc:rail")
            .absolute()
            .left_0()
            .top_0()
            .w(px(TOC_RAIL_W))
            .h(px(rail_visual_h))
            .flex_col()
            .opacity((1.0 - progress).clamp(0.0, 1.0));
        for (ix, entry) in toc.iter().enumerate() {
            let len = toc_tick_width(entry.level);
            let is_current = current == Some(ix);
            let tick = div()
                .id(format!("toc:tick:{ix}"))
                .h(px(slot))
                .w_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    div()
                        .w(px(len))
                        .h(px(if is_current { 2.5 } else { 2.0 }))
                        .rounded(px(1.25))
                        .bg(if is_current { p.accent } else { idle_tick }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toc_goto(ix, cx);
                }));
            rail = rail.child(tick);
        }

        let mut zone = div()
            .id("toc:zone")
            .relative()
            .w(px(zone_w))
            .h(px(zone_h))
            .flex_shrink_0()
            // occlude 必须挂在拥有 on_hover 的稳定 zone 上：GPUI 的 BlockMouse 会截断其后的
            // 祖先 hitbox，若放在会位移的子卡上，指针停在刻度/卡片上会把 zone 判成 leave，
            // 触发 180ms 收起→重新进入的淡入淡出循环。收起时不 occlude，避免挡住左缘正文。
            .when(show_card, |d| d.occlude())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let now = Instant::now();
                let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                let mut spawn_timer = None;
                if let Some(clip) = &mut this.clip_reader {
                    if *hovered {
                        clip.toc_enter(reduce_motion, now);
                    } else {
                        spawn_timer = clip.toc_begin_leave(reduce_motion, now);
                    }
                }
                if let Some(generation) = spawn_timer {
                    let bg = cx.background_executor().clone();
                    cx.spawn(async move |this, cx| {
                        bg.timer(std::time::Duration::from_millis(
                            crate::motion::TOC_COLLAPSE_DELAY_MS,
                        ))
                        .await;
                        let _ = this.update(cx, |this, cx| {
                            let now = Instant::now();
                            let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                            let collapsed = this.clip_reader.as_mut().is_some_and(|clip| {
                                clip.toc_finish_leave(generation, reduce_motion, now)
                            });
                            if collapsed {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                #[cfg(feature = "devtools")]
                {
                    this.dev_dirty = true;
                }
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                let now = Instant::now();
                let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                let dismissed = this.clip_reader.as_mut().is_some_and(|clip| {
                    let open = clip.toc_open()
                        || !clip.toc_anim.done(now)
                        || clip.toc_anim.value(now) > 0.001;
                    if open {
                        clip.toc_dismiss(reduce_motion, now);
                    }
                    open
                });
                if dismissed {
                    #[cfg(feature = "devtools")]
                    {
                        this.dev_dirty = true;
                    }
                    cx.notify();
                }
            }));

        if show_card {
            let card_left = -6.0 * (1.0 - progress.clamp(0.0, 1.0));
            zone = zone.child(
                card.absolute()
                    .left(px(card_left))
                    .top_0()
                    .w(px(card_w))
                    .opacity(progress.clamp(0.0, 1.0)),
            );
        }
        // 刻度条画在目录卡之上淡出：展开初段直接点某个刻度仍命中对应标题，
        // 动画落定后才让位给卡片条目；静置时常显可辨的章节刻度。
        if progress < 0.999 {
            zone = zone.child(rail);
        }
        #[cfg(feature = "devtools")]
        if !active_shell {
            zone = zone.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.toc_rail.clone(),
            ));
        }

        Some(
            div()
                .absolute()
                .left(px(10.))
                .top(px(12.))
                .w(px(card_w))
                .flex()
                .flex_col()
                .items_start()
                .child(zone)
                .into_any_element(),
        )
    }

    /// 点击目录：把对应标题滚到视口顶部并乐观高亮，滚动回调随后校准。
    pub(super) fn toc_goto(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let Some(entry) = clip.toc.get(ix).cloned() else {
            return;
        };
        clip.toc_current = Some(ix);
        let tv = clip.tv_state.clone();
        if let Some(tv) = tv {
            // 直接按块下标把标题对齐到视口顶部：reveal_range 只保证「可见」，
            // 从下方点的标题会停在屏幕底部，不符合目录跳转的预期。
            let list = tv.read(cx).list_state().clone();
            list.scroll_to(gpui_kit::ListOffset {
                item_ix: entry.block_ix,
                offset_in_item: px(0.),
            });
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }
}
