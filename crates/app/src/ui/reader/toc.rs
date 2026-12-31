//! 纯净阅读正文目录：左缘常显刻度条、悬停平滑展开目录卡与点击跳转。

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use crate::ui::metrics::{SPACE_12, SPACE_24, SPACE_6};

/// 左缘刻度条占位宽度与少标题时的最小悬停热区高度（避免 2 条标题只剩 28×20 透明区）。
pub(crate) const TOC_RAIL_W: f32 = 28.0;
pub(crate) const TOC_RAIL_MIN_HIT_H: f32 = 64.0;
/// 目录卡单行高度、内边距与刻度最大间距（共享目录尺度，不是针对某张示意图的像素值）。
pub(crate) const TOC_ITEM_H: f32 = 30.0;
pub(crate) const TOC_CARD_PAD: f32 = 6.0;
pub(crate) const TOC_TICK_MAX_SLOT: f32 = 10.0;
/// 收紧刻度间距时的合理下限：每格仍留出可点击行高，2px 短线不会重叠成一片。
pub(crate) const TOC_TICK_MIN_SLOT: f32 = SPACE_6;
/// 可见阅读区上下留白与「头部底 → 刻度组顶」最小间距。
pub(crate) const TOC_VIEW_MARGIN: f32 = SPACE_12;
pub(crate) const TOC_HEAD_GAP: f32 = SPACE_12;

/// 各级标题刻度的视觉长度：加上左缘 10px 偏移不超过常规 28px 侧距，绝不压正文。
pub(crate) fn toc_tick_width(level: u8) -> f32 {
    match level {
        1 => 18.0,
        2 => 12.0,
        _ => 8.0,
    }
}

/// 刻度间距：随标题数收缩（上限 10px），整列高度绝不超过给定预算。
pub(crate) fn toc_tick_layout(count: usize, max_rail_h: f32) -> (f32, f32) {
    let count = count.max(1);
    let max_rail_h = max_rail_h.max(0.0);
    let slot = (max_rail_h / count as f32).min(TOC_TICK_MAX_SLOT);
    (slot, slot * count as f32)
}

/// 刻度条实际可悬停高度：标题少时补足到舒适热区，标题多时不突破正文可用高度。
pub(crate) fn toc_rail_hit_height(count: usize, max_rail_h: f32) -> f32 {
    toc_tick_layout(count, max_rail_h)
        .1
        .max(TOC_RAIL_MIN_HIT_H)
}

/// 收起态刻度条几何：刻度间距/整组高度沿用可见区预算，纵向锚点采用最终 F 规则。
/// 锚点全部使用阅读视口（body）坐标系：body 顶边即阅读顶栏底（窗口 y≈52），
/// `C_top = margin` 对应窗口顶栏下约 64px。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TocRailLayout {
    pub slot: f32,
    pub visual_h: f32,
    pub hit_h: f32,
    /// 刻度条顶缘在阅读视口（body）坐标系里的绝对位置。
    pub top: f32,
}

/// 最终纵向锚点（F）：
/// 1. 上方锚点 `B_top = margin + usable_h * 0.25`，顶栏留白锚点 `C_top = margin`；
/// 2. `D_top = B_top - (B_top - C_top) * 0.25`；若 B 位于首屏头部下方（短标题），
///    D 至少保留 `head_bottom + SPACE_24` 的头部呼吸间距；
/// 3. 步长 `step = floor((B_top - C_top) / 8)`，最终 `top = D_top - 2*step`。
pub(crate) fn toc_rail_anchor_top(body_h: f32, head_h: f32) -> f32 {
    let body_h = body_h.max(0.0);
    let margin = TOC_VIEW_MARGIN.min(body_h * 0.5);
    let usable_h = (body_h - margin * 2.0).max(0.0);
    let head_bottom = head_h.max(0.0).min(body_h);
    let b_top = margin + usable_h * 0.25;
    let c_top = margin;
    let d_raw = b_top - (b_top - c_top) * 0.25;
    let d_top = if head_bottom > 0.0 && b_top >= head_bottom {
        d_raw.max(head_bottom + SPACE_24)
    } else {
        d_raw
    };
    let step = ((b_top - c_top) / 8.0).floor().max(0.0);
    d_top - step * 2.0
}

/// 刻度间距与整组高度：沿用可见区居中预算；头部冲突时先收紧间距，
/// 收到合理下限仍冲突时再按头部以下空间收紧，保证整组绝不溢出阅读区。
fn toc_rail_spacing(count: usize, body_h: f32, head_h: f32) -> (f32, f32) {
    let margin = TOC_VIEW_MARGIN.min(body_h * 0.5);
    let usable_h = (body_h - margin * 2.0).max(0.0);
    let count = count.max(1) as f32;
    let head_bottom = head_h.max(0.0).min(body_h);
    let clear_top = if head_bottom > 0.0 {
        (head_bottom + TOC_HEAD_GAP).min((body_h - margin).max(margin))
    } else {
        margin
    };
    let below_head_h = (body_h - margin - clear_top).max(0.0);
    let standard_slot = (usable_h / count).min(TOC_TICK_MAX_SLOT);
    let standard_h = standard_slot * count;
    let centered_top = margin + (usable_h - standard_h).max(0.0) * 0.5;
    if head_bottom > 0.0 && centered_top < clear_top {
        let centered_fit_h = (body_h - 2.0 * clear_top).max(0.0);
        let fit_slot = (centered_fit_h / count).min(standard_slot);
        let min_slot = TOC_TICK_MIN_SLOT.min(standard_slot);
        if fit_slot >= min_slot {
            return (fit_slot, fit_slot * count);
        }
        let min_h = min_slot * count;
        if min_h > below_head_h && below_head_h > 0.0 {
            let slot = below_head_h / count;
            return (slot, slot * count);
        }
        return (min_slot, min_h);
    }
    (standard_slot, standard_h)
}

pub(crate) fn toc_rail_layout(count: usize, body_h: f32, head_h: f32) -> TocRailLayout {
    let body_h = body_h.max(0.0);
    let margin = TOC_VIEW_MARGIN.min(body_h * 0.5);
    let (slot, visual_h) = toc_rail_spacing(count, body_h, head_h);
    let max_top = (body_h - margin - visual_h).max(margin);
    let top = toc_rail_anchor_top(body_h, head_h).clamp(margin, max_top);
    let bottom_room = (body_h - margin - top).max(visual_h);
    let hit_h = visual_h
        .max(TOC_RAIL_MIN_HIT_H)
        .min(bottom_room);
    TocRailLayout {
        slot,
        visual_h,
        hit_h,
        top,
    }
}

/// 收起态与展开态共用的目录区域几何：展开卡保持在阅读视口内，留出上下留白；
/// 区域（zone）扩成刻度条与目录卡的并集并保持刻度条绝对位置不变，保证指针
/// 从刻度移入卡片时不会判成离开而闪退，也绝不占正文布局宽度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TocLayout {
    pub rail: TocRailLayout,
    pub card_h: f32,
    /// 目录卡顶缘在阅读视口（body）坐标系里的绝对位置。
    pub card_top: f32,
    /// 外层定位容器（zone）顶缘：展开时是刻度与卡片的并集顶缘。
    pub root_top: f32,
    pub zone_w: f32,
    pub zone_h: f32,
    /// 刻度条相对 zone 顶缘的偏移。
    pub rail_rel_top: f32,
    /// 目录卡相对 zone 顶缘的偏移。
    pub card_rel_top: f32,
}

pub(crate) fn toc_layout(
    count: usize,
    body_h: f32,
    head_h: f32,
    card_w: f32,
    active: bool,
) -> TocLayout {
    let body_h = body_h.max(0.0);
    let margin = TOC_VIEW_MARGIN.min(body_h * 0.5);
    let rail = toc_rail_layout(count, body_h, head_h);
    let max_card_h = (body_h - margin * 2.0).max(0.0);
    let content_h = count.max(1) as f32 * TOC_ITEM_H + TOC_CARD_PAD * 2.0;
    let card_h = content_h.min(max_card_h);
    if !active {
        return TocLayout {
            rail,
            card_h,
            card_top: rail.top,
            root_top: rail.top,
            zone_w: TOC_RAIL_W,
            zone_h: rail.hit_h,
            rail_rel_top: 0.0,
            card_rel_top: 0.0,
        };
    }
    // 默认卡片顶对齐刻度组顶；贴近底部时整体上移，始终留在可见阅读区留白之内。
    let card_top = rail
        .top
        .min((body_h - margin - card_h).max(margin))
        .max(margin);
    let union_top = rail.top.min(card_top);
    let union_bottom = (rail.top + rail.hit_h).max(card_top + card_h);
    let zone_h = (union_bottom - union_top).max(rail.hit_h).max(card_h);
    TocLayout {
        rail,
        card_h,
        card_top,
        root_top: union_top,
        zone_w: card_w.max(TOC_RAIL_W),
        zone_h,
        rail_rel_top: rail.top - union_top,
        card_rel_top: card_top - union_top,
    }
}

/// 阅读视口 / 头部真实排版高度探针：尺寸变化时写回共享槽并安排一次下一帧重排，
/// 让目录按实际排版与可用区域测量，而不是把示意图像素值写死。
pub(crate) fn toc_height_probe(
    slot: Rc<Cell<f32>>,
    weak: WeakEntity<AppView>,
) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            let height = bounds.size.height.as_f32();
            if height.is_finite() && (slot.get() - height).abs() > 0.5 {
                slot.set(height);
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
        // 每次重新进入都重新把当前章节滚入目录卡可见区。
        self.toc_scroll_anchor = None;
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
        self.toc_scroll_anchor = None;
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
        let scroll_handle = clip.toc_scroll.clone();
        let mut scroll_anchor = clip.toc_scroll_anchor;
        // 阅读视口与首屏头部高度都由真实排版探针回填；未测到时用窗口扣顶栏/底栏兜底。
        let measured_body_h = clip.toc_body_h.get();
        let body_h = if measured_body_h > 0.5 {
            measured_body_h
        } else {
            (self.viewport_h - header_layout::READER_HEADER_H - READER_BOTTOM_BAR_H).max(0.0)
        };
        let head_h = clip.toc_head_h.get().max(0.0);

        let card_w = if compact { 168.0 } else { 240.0 };
        let active_shell = open_target || progress > 0.001;
        let layout = toc_layout(toc.len(), body_h, head_h, card_w, active_shell);
        let show_card = active_shell;

        // 展开时把当前章节滚入目录卡内部可见区；只在刚展开或当前章节变化时自动定位，
        // 之后用户可自由滚动长目录，不被逐帧拉回。
        if open_target {
            let want_ix = current.unwrap_or(0).min(toc.len() - 1);
            if scroll_anchor != Some(want_ix) {
                scroll_handle.scroll_to_item(want_ix);
                scroll_anchor = Some(want_ix);
            }
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.toc_scroll_anchor = scroll_anchor;
        }

        let content_h = toc.len() as f32 * TOC_ITEM_H + TOC_CARD_PAD * 2.0;
        let can_scroll = content_h > layout.card_h + 0.5;
        let mut list = v_flex()
            .id("toc:list")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&scroll_handle)
            // 长目录只滚自身，滚轮绝不带动背后正文。
            .on_scroll(|_, _, cx| cx.stop_propagation());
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
                .min_h(px(TOC_ITEM_H))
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

        let mut card = crate::ui::widgets::with_hairline_border(
            v_flex()
                .relative()
                .w_full()
                .h(px(layout.card_h))
                .rounded(px(12.0))
                .bg(p.raised)
                .p(px(TOC_CARD_PAD)),
            p.border,
        )
        .id("toc:card")
        .child(list);
        if can_scroll {
            card = card.child(
                gpui_kit::component::scroll::Scrollbar::vertical(&scroll_handle)
                    .viewport_from_layout(),
            );
        }
        #[cfg(feature = "devtools")]
        let card = card.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.toc_panel.clone(),
        ));

        let idle_tick = alpha_mul(p.text_secondary, 0.42);
        let mut rail = v_flex()
            .id("toc:rail")
            .absolute()
            .left_0()
            .top(px(layout.rail_rel_top))
            .w(px(TOC_RAIL_W))
            .h(px(layout.rail.visual_h))
            .flex_col()
            .opacity((1.0 - progress).clamp(0.0, 1.0));
        for (ix, entry) in toc.iter().enumerate() {
            let len = toc_tick_width(entry.level);
            let is_current = current == Some(ix);
            let tick = div()
                .id(format!("toc:tick:{ix}"))
                .h(px(layout.rail.slot))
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
            .w(px(layout.zone_w))
            .h(px(layout.zone_h))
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
                    .top(px(layout.card_rel_top))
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
                .top(px(layout.root_top))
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
        clip.toc_scroll_anchor = None;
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
