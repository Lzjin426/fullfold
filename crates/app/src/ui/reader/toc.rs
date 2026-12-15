//! 纯净阅读正文目录：左缘刻度条悬停展开目录卡与点击跳转。

use super::*;

impl AppView {
    /// 阅读区左缘刻度条：悬停时原位展开为目录卡；刻度、卡片与高亮共用同一份正文解析结果。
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
        let open = clip.toc_open();

        let card_w = if compact { 168.0 } else { 240.0 };
        let max_card_h = (self.viewport_h - 260.0).clamp(200.0, 460.0);
        let card_h = ((toc.len() as f32) * ITEM_H + CARD_PAD * 2.0).min(max_card_h);
        // 标题很多时间距同步收缩：整列高度绝不超过阅读区可用高度（不设硬下限，避免溢出）。
        let max_rail_h = (self.viewport_h - 300.0).clamp(140.0, 460.0);
        let (_, rail_h) = toc_tick_layout(toc.len(), max_rail_h);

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

        let (zone_w, zone_h) = if open {
            (card_w, card_h)
        } else {
            (28.0, rail_h)
        };
        let mut zone = div()
            .id("toc:zone")
            .w(px(zone_w))
            .h(px(zone_h))
            .flex_shrink_0()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    clip.toc_hovered = *hovered;
                    clip.toc_dismissed = false;
                }
                #[cfg(feature = "devtools")]
                {
                    this.dev_dirty = true;
                }
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    if clip.toc_pinned || clip.toc_hovered {
                        clip.toc_pinned = false;
                        clip.toc_hovered = false;
                        clip.toc_dismissed = true;
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }
                }
            }));
        zone = if open {
            zone.child(card)
        } else {
            // 静置时只保留贴左缘的不可见悬停热区，不画孤立短横刻度：
            // 指针移入即展开目录卡，避免空白处出现莫名灰线。
            #[cfg(feature = "devtools")]
            let zone = zone.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.toc_rail.clone(),
            ));
            zone
        };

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
