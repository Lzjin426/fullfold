//! 右下角 38px 磨砂安静进度小球、悬停 274px 明细浮卡与跨页完成轻提示渲染层。
//!
//! 严格对齐 Fullfold 安静克制视觉铁律：
//! - 零飞粒子、零脉冲光圈、零弹跳过冲；
//! - 38px 磨砂圆球 + 2px 细腻单色进度圆环 + 清晰百分比 / `✓` / `!`；
//! - 悬停或点击展开 274px 极简浮卡（支持直达该文章、取消、失败重试）；
//! - 跨页完成后右上角轻弹素雅提示条，支持一键「直达播放」。

use std::f32::consts::TAU;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use web_time::Instant;

use crate::AppView;
use crate::palette::{RADIUS_CARD, RADIUS_CONTROL, RADIUS_NOTIFICATION, alpha_mul, mix};
use crate::ui::video::orb_state::{DownloadOrbTaskStatus, OrbVisualPhase};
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
    /// 窗口根层叠加：右下角 38px 磨砂安静进度小球 + 悬停明细浮卡 + 跨页完成轻提示。
    pub fn render_video_download_orb(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let p = self.palette;
        let now = Instant::now();
        let ok_color = orb_ok_color(p.is_dark);

        // 1) 跨页下载完成右上角素雅轻提示（仅当用户不在该视频原文章页时出现）。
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
                    .right(px(16.))
                    .w(px(268.))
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

        // 2) 右下角 38px 磨砂安静进度小球 + 悬停展开 274px 明细浮卡。
        let phase = self.video.orb.visual_phase(now);
        if phase == OrbVisualPhase::Hidden {
            return out;
        }
        let popover_open = self.video.orb.popover_open();
        let (orb_alpha, ring_pct, ring_color, inner_text, head_title, head_sub) = match phase {
            OrbVisualPhase::Hidden => return out,
            OrbVisualPhase::Active {
                avg_percent,
                done_count,
                total_count,
            } => (
                1.0,
                avg_percent,
                p.text,
                format!("{avg_percent}%"),
                crate::i18n::t("视频下载").to_string(),
                format!("{done_count}/{total_count}"),
            ),
            OrbVisualPhase::Error {
                failed_count,
                total_count,
            } => (
                1.0,
                100,
                p.danger,
                "!".to_string(),
                crate::i18n::t("下载未完成").to_string(),
                crate::i18n::tf("{failed}/{total} 可重试", &[("failed", failed_count.to_string()), ("total", total_count.to_string())]),
            ),
            OrbVisualPhase::AllDone { total_count, alpha } => (
                alpha,
                100,
                ok_color,
                "✓".to_string(),
                crate::i18n::t("已存好").to_string(),
                crate::i18n::tf("{n} 条", &[("n", total_count.to_string())]),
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

        let mut wrap = v_flex()
            .id("video-orb:wrap")
            .absolute()
            .right(px(18.))
            .bottom(px(48.))
            .items_end()
            .gap(px(8.))
            .opacity(orb_alpha)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.video.orb.set_hovered(*hovered, Instant::now());
                cx.notify();
            }));

        if popover_open {
            let tasks = self.video.orb.tasks.clone();
            let mut list = v_flex().w_full().gap(px(6.));
            for (idx, task) in tasks.into_iter().enumerate() {
                let is_err = matches!(task.status, DownloadOrbTaskStatus::Failed(_));
                let is_done = matches!(task.status, DownloadOrbTaskStatus::Done);
                let fill_color = if is_err {
                    p.danger
                } else if is_done {
                    ok_color
                } else {
                    p.text
                };
                let meta_left = match &task.status {
                    DownloadOrbTaskStatus::Resolving => crate::i18n::t("解析视频流…").to_string(),
                    DownloadOrbTaskStatus::Finalizing => crate::i18n::t("整理视频…").to_string(),
                    DownloadOrbTaskStatus::Downloading => {
                        let mut parts = Vec::new();
                        if let Some(speed) = task.speed_bps.filter(|s| *s > 0) {
                            parts.push(format!("{}/s", crate::video_intake::bytes_label(speed)));
                        }
                        if task.downloaded > 0 {
                            if let Some(total) = task.total.filter(|t| *t > 0) {
                                parts.push(format!(
                                    "{}/{}",
                                    crate::video_intake::bytes_label(task.downloaded),
                                    crate::video_intake::bytes_label(total)
                                ));
                            } else {
                                parts.push(crate::video_intake::bytes_label(task.downloaded));
                            }
                        }
                        if parts.is_empty() {
                            crate::i18n::t("下载中…").to_string()
                        } else {
                            parts.join(" · ")
                        }
                    }
                    DownloadOrbTaskStatus::Done => crate::i18n::t("已存本地").to_string(),
                    DownloadOrbTaskStatus::Failed(reason) => reason.clone(),
                };
                let fill_w = (232.0 * (task.percent as f32 / 100.0)).clamp(3.0, 232.0);
                let item_id = task.item_id.clone();
                let video_id = task.video_id.clone();
                let is_first = task.is_first_video;

                let confirming = self.video.orb.is_confirming_cancel(&item_id, &video_id);
                let action_btn = if is_err {
                    let (rid, rvid) = (item_id.clone(), video_id.clone());
                    let (gid, gvid) = (item_id.clone(), video_id.clone());
                    h_flex()
                        .gap(px(2.))
                        .items_center()
                        .child(
                            div()
                                .id(("video-orb:err-go", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .hover(|s| s.bg(p.hover).text_color(p.text))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("查看"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.video.orb.close_popover();
                                    this.jump_to_video_article(gid.clone(), gvid.clone(), false, window, cx);
                                })),
                        )
                        .child(
                            div()
                                .id(("video-orb:retry", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .hover(|s| s.bg(p.hover))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.danger)
                                .child(crate::i18n::t("重试"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let vid = (!rvid.is_empty()).then_some(rvid.clone());
                                    this.start_video_download_at(rid.clone(), vid, false, false, cx);
                                })),
                        )
                        .into_any_element()
                } else if is_done {
                    let (gid, gvid) = (item_id.clone(), video_id.clone());
                    div()
                        .id(("video-orb:go", idx))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .hover(|s| s.bg(p.hover).text_color(p.text))
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("查看"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.video.orb.close_popover();
                            this.jump_to_video_article(
                                gid.clone(),
                                gvid.clone(),
                                true,
                                window,
                                cx,
                            );
                        }))
                        .into_any_element()
                } else if confirming {
                    let (cid, cvid) = (item_id.clone(), video_id.clone());
                    h_flex()
                        .gap(px(2.))
                        .items_center()
                        .child(
                            div()
                                .id(("video-orb:keep", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .hover(|s| s.bg(p.hover).text_color(p.text))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("继续"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.video.orb.confirming_cancel = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id(("video-orb:confirm-cancel", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .hover(|s| s.bg(p.hover))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.danger)
                                .child(crate::i18n::t("中断"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.video.orb.confirming_cancel = None;
                                    this.cancel_video_download_at(&cid, &cvid, is_first, cx);
                                    this.video.orb.remove_slot(&cid, &cvid, Instant::now());
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    let (cid, cvid) = (item_id.clone(), video_id.clone());
                    div()
                        .id(("video-orb:cancel", idx))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .hover(|s| s.bg(p.hover).text_color(p.text))
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("取消"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.video.orb.confirming_cancel = Some((cid.clone(), cvid.clone()));
                            cx.notify();
                        }))
                        .into_any_element()
                };

                let title_go_id = item_id.clone();
                let title_go_vid = video_id.clone();
                let row = v_flex()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .gap(px(5.))
                    .rounded(px(9.))
                    .bg(p.subtle)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id(("video-orb:title", idx))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(task.title.clone())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.video.orb.close_popover();
                                        this.jump_to_video_article(
                                            title_go_id.clone(),
                                            title_go_vid.clone(),
                                            false,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(action_btn),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(3.))
                            .rounded(px(2.))
                            .bg(p.divider)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(px(fill_w))
                                    .rounded(px(2.))
                                    .bg(fill_color),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(10.5))
                            .text_color(if is_err { p.danger } else { p.text_tertiary })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(meta_left),
                            )
                            .child(format!("{}%", task.percent)),
                    );
                list = list.child(row);
            }

            let popover = v_flex()
                .id("video-orb:popover")
                .w(px(274.))
                .p(px(11.))
                .gap(px(7.))
                .rounded(px(RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .w_full()
                        .px(px(2.))
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(head_title),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_tertiary)
                                        .child(head_sub),
                                )
                                .child(
                                    // 收起浮卡只关闭展示，绝不取消正在进行的后台下载任务。
                                    div()
                                        .id("video-orb:collapse")
                                        .w(px(20.))
                                        .h(px(20.))
                                        .rounded(px(5.))
                                        .hover(|s| s.bg(p.hover))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child(icon_el(IconName::X, 11.5, p.text_tertiary))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.video.orb.close_popover();
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(list);

            wrap = wrap.child(popover);
        }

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
            .hover(|s| s.bg(mix(orb_bg, p.hover, 0.4)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.video.orb.toggle_pinned();
                cx.notify();
            }))
            .child(orb_progress_ring(ring_pct, p.divider, ring_color))
            .child(if matches!(phase, OrbVisualPhase::AllDone { .. }) {
                icon_el(IconName::Check, 14., ring_color).into_any_element()
            } else {
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ring_color)
                    .child(inner_text)
                    .into_any_element()
            });

        let _ = alpha_mul;
        out.push(wrap.child(orb_btn).into_any_element());
        out
    }
}
