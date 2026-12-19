//! 视频下载任务链窗口级浮层：
//! - 右下 318px 显性浮出任务卡（下载中 / 中断 / 登录受限 / 链接失效 / 下载完成，对应主稿 36/37/77/78/79）；
//! - 收起后的右下角 38px 静默进度小球（点击/悬停重新展开任务卡，下载不中断）；
//! - 跨页完成后的右上角克制轻提示（复用既有直达播放入口）。

use std::f32::consts::TAU;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use web_time::Instant;

use crate::AppView;
use crate::palette::{RADIUS_CONTROL, RADIUS_NOTIFICATION, mix};
use crate::ui::video::orb_state::OrbVisualPhase;
use crate::ui::widgets::{icon_el, popup_shadow};

/// 绘制 38px 球内 2px 细腻圆形轨道与单色进度弧（`pct` 为 0..=100）。
fn orb_progress_ring(pct: u8, track_color: Hsla, arc_color: Hsla) -> AnyElement {
    let frac = (pct as f32 / 100.0).clamp(0.0, 1.0);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
            let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
            let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.5 - 3.0)
                .max(6.0);
            let steps = 48usize;
            let mut track = PathBuilder::stroke(px(2.0));
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * TAU - std::f32::consts::FRAC_PI_2;
                let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                if i == 0 {
                    track.move_to(pt);
                } else {
                    track.line_to(pt);
                }
            }
            if let Ok(path) = track.build() {
                window.paint_path(path, track_color);
            }
            if frac > 0.005 {
                let arc_steps = ((steps as f32 * frac).ceil() as usize).max(2);
                let mut arc = PathBuilder::stroke(px(2.0));
                for i in 0..=arc_steps {
                    let t = (i as f32 / arc_steps as f32) * frac;
                    let a = t * TAU - std::f32::consts::FRAC_PI_2;
                    let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                    if i == 0 {
                        arc.move_to(pt);
                    } else {
                        arc.line_to(pt);
                    }
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, arc_color);
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

fn orb_ok_color(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x4ADE80).into()
    } else {
        rgb(0x16A34A).into()
    }
}

impl AppView {
    /// 窗口根层叠加：右下任务卡 / 跨页完成轻提示 / 右下冷却进度小球。
    pub fn render_video_download_orb(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let p = self.palette;
        let now = Instant::now();
        let ok_color = orb_ok_color(p.is_dark);

        // 1) 跨页下载完成右上角轻提示（仅当用户不在该视频原文章页时出现）。
        if let Some(toast) = self.video.orb.complete_toast.clone() {
            let alpha = toast.alpha(now);
            if alpha > 0.005 {
                let go_item = toast.item_id.clone();
                let go_vid = toast.video_id.clone();
                let toast_card = h_flex()
                    .id("video-orb:complete-toast")
                    .absolute()
                    .top(px(crate::ui::notifications::notice_stack_top(
                        self.viewport_h,
                        self.window_controls.settings_tab.is_some(),
                    )))
                    .right(px(17.))
                    .w(px(318.))
                    .px(px(12.))
                    .py(px(9.))
                    .gap(px(10.))
                    .items_center()
                    .justify_between()
                    .rounded(px(RADIUS_NOTIFICATION))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(popup_shadow(p.is_dark))
                    .opacity(alpha)
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if let Some(t) = &mut this.video.orb.complete_toast {
                            t.set_hovered(*hovered, Instant::now());
                        }
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .items_center()
                            .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(ok_color).flex_shrink_0())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(crate::i18n::t("视频已存好")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_tertiary)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(toast.title.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("video-orb:toast-go")
                            .flex_shrink_0()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(RADIUS_CONTROL))
                            .border_1()
                            .border_color(p.border)
                            .hover(|s| s.bg(p.hover).text_color(p.text))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("直达播放"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.video.orb.complete_toast = None;
                                this.jump_to_video_article(
                                    go_item.clone(),
                                    go_vid.clone(),
                                    true,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        div()
                            .id("video-orb:toast-close")
                            .flex_shrink_0()
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(6.))
                            .hover(|s| s.bg(p.hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 11.5, p.text_tertiary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.video.orb.complete_toast = None;
                                cx.notify();
                            })),
                    );
                out.push(toast_card.into_any_element());
            }
        }

        // 2) 右下 318px 显性浮出任务卡（每条任务一张，按现有顺序纵向排列；不挡核心阅读）。
        if self.video.orb.card_open && !self.video.orb.tasks.is_empty() {
            let tasks = self.video.orb.tasks.clone();
            let mut stack = v_flex()
                .id("video-task-stack")
                .absolute()
                .bottom(px(96.))
                .right(px(18.))
                .gap(px(8.))
                .items_end()
                .occlude();
            for (idx, task) in tasks.iter().enumerate() {
                stack = stack.child(self.render_video_task_card(task, idx, cx));
            }
            out.push(stack.into_any_element());
            // 展开态不再重复显示右下小球；点「收起」后小球回归原位，下载不中断。
            return out;
        }

        // 3) 收起后的右下角 38px 静默进度小球（点击/悬停可重新展开任务卡）。
        let phase = self.video.orb.visual_phase(now);
        if phase == OrbVisualPhase::Hidden {
            return out;
        }
        let (orb_alpha, ring_pct, ring_color, inner): (f32, u8, Hsla, AnyElement) = match phase {
            OrbVisualPhase::Hidden => return out,
            OrbVisualPhase::Active {
                avg_percent: Some(pct),
                ..
            } => (
                1.0,
                pct,
                p.text,
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(format!("{pct}%"))
                    .into_any_element(),
            ),
            // 总量未知：只画轨道与下载状态图标，绝不显示合成数字百分比。
            OrbVisualPhase::Active {
                avg_percent: None,
                ..
            } => (
                1.0,
                0,
                p.text,
                icon_el(IconName::Download, 14., p.text).into_any_element(),
            ),
            OrbVisualPhase::Error { .. } => (
                1.0,
                100,
                p.danger,
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.danger)
                    .child("!")
                    .into_any_element(),
            ),
            OrbVisualPhase::AllDone { alpha, .. } => (
                alpha,
                100,
                ok_color,
                icon_el(IconName::Check, 14., ok_color).into_any_element(),
            ),
        };

        let orb_bg = if p.is_dark {
            crate::palette::with_alpha(0x202022, 0.94)
        } else {
            hsla(0., 0., 1., 0.94)
        };
        let orb_border = if p.is_dark {
            hsla(0., 0., 1., 0.14)
        } else {
            hsla(0., 0., 0., 0.10)
        };

        let orb_btn = div()
            .id("video-orb:button")
            .relative()
            .w(px(38.))
            .h(px(38.))
            .rounded(px(19.))
            .bg(orb_bg)
            .border_1()
            .border_color(orb_border)
            .shadow(popup_shadow(p.is_dark))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .when_some(super::dev_probe("video-orb:button"), |d, probe| {
                d.child(probe)
            })
            .hover(|s| s.bg(mix(orb_bg, p.hover, 0.4)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered && !this.video.orb.card_open {
                    this.video.orb.show_card();
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.video.orb.show_card();
                cx.notify();
            }))
            .child(orb_progress_ring(ring_pct, p.divider, ring_color))
            .child(inner);

        out.push(
            div()
                .id("video-orb:wrap")
                .absolute()
                .right(px(18.))
                .bottom(px(48.))
                .opacity(orb_alpha)
                .child(orb_btn)
                .into_any_element(),
        );
        out
    }
}
