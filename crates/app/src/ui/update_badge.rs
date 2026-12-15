//! 20px 更新圆徽（侧栏底部工具栏 / 侧栏收起时顶栏右侧共用）。
//!
//! 视觉：28x28 点击热区 + 20px 柔和绿圆（或下载细进度环 / 安装旋转弧 / 失败红圆），
//! 内嵌 12px 白色箭头或感叹号。填充、进度环与旋转弧统一由 canvas 绘制。

use super::widgets::{icon_el, with_icon_tip, TipPlacement};
use crate::palette::{alpha_mul, Palette};
use crate::update;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const BADGE_HIT: f32 = 28.0;
const BADGE_DISC: f32 = 20.0;
const BADGE_RADIUS: f32 = 7.0;

/// 绘制一段圆弧（或完整圆环）。以 20px 画布坐标中心的半径 `radius` 绘制。
fn paint_arc(
    window: &mut Window,
    cx: f32,
    cy: f32,
    radius: f32,
    start: f32,
    sweep: f32,
    color: Hsla,
    width: f32,
) {
    if sweep.abs() < 0.001 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }));
    let steps = (((sweep.abs() / std::f32::consts::TAU) * 40.0).ceil() as usize).max(2);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = start + sweep * t;
        let pt = point(px(cx + radius * angle.cos()), px(cy + radius * angle.sin()));
        if i == 0 {
            builder.move_to(pt);
        } else {
            builder.line_to(pt);
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// 根据徽章形态绘制 20px 圆盘（或可复用的同款小圆盘）。
pub(crate) fn update_disc(
    p: &Palette,
    visual: &update::BadgeVisual,
    spin_deg: f32,
) -> AnyElement {
    let white = gpui_kit::white();
    match visual {
        update::BadgeVisual::Available | update::BadgeVisual::Staged => div()
            .w(px(BADGE_DISC))
            .h(px(BADGE_DISC))
            .rounded(px(BADGE_DISC / 2.0))
            .bg(p.success)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::ArrowDown, 12., white))
            .into_any_element(),
        update::BadgeVisual::Downloading { fraction, .. } => {
            let fraction = fraction.clamp(0.0, 1.0);
            let track = alpha_mul(p.success, 0.22);
            let arc = p.success;
            let ring = canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let w = bounds.size.width.as_f32();
                    let h = bounds.size.height.as_f32();
                    let cx = bounds.origin.x.as_f32() + w / 2.0;
                    let cy = bounds.origin.y.as_f32() + h / 2.0;
                    let radius = (w.min(h) / 2.0 - 1.6).max(1.0);
                    paint_arc(
                        window,
                        cx,
                        cy,
                        radius,
                        0.0,
                        std::f32::consts::TAU,
                        track,
                        2.0,
                    );
                    if fraction > 0.001 {
                        paint_arc(
                            window,
                            cx,
                            cy,
                            radius,
                            -std::f32::consts::FRAC_PI_2,
                            std::f32::consts::TAU * fraction,
                            arc,
                            2.0,
                        );
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            div()
                .relative()
                .w(px(BADGE_DISC))
                .h(px(BADGE_DISC))
                .flex()
                .items_center()
                .justify_center()
                .child(ring)
                .child(icon_el(IconName::ArrowDown, 9., arc))
                .into_any_element()
        }
        update::BadgeVisual::Installing => {
            let bg = alpha_mul(p.success, 0.68);
            let arc = white;
            let start = spin_deg.to_radians();
            let spinner = canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let w = bounds.size.width.as_f32();
                    let h = bounds.size.height.as_f32();
                    let cx = bounds.origin.x.as_f32() + w / 2.0;
                    let cy = bounds.origin.y.as_f32() + h / 2.0;
                    // 14px 直径的白色旋转弧（半径 7px），约 270° 的平滑弧段。
                    paint_arc(
                        window,
                        cx,
                        cy,
                        7.0,
                        start,
                        std::f32::consts::TAU * 0.75,
                        arc,
                        2.0,
                    );
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            div()
                .relative()
                .w(px(BADGE_DISC))
                .h(px(BADGE_DISC))
                .rounded(px(BADGE_DISC / 2.0))
                .bg(bg)
                .child(spinner)
                .into_any_element()
        }
        update::BadgeVisual::Failed => v_flex()
            .w(px(BADGE_DISC))
            .h(px(BADGE_DISC))
            .rounded(px(BADGE_DISC / 2.0))
            .bg(p.danger)
            .items_center()
            .justify_center()
            .gap(px(1.0))
            .child(
                div()
                    .w(px(2.0))
                    .h(px(5.5))
                    .rounded(px(1.0))
                    .bg(white),
            )
            .child(
                div()
                    .w(px(2.0))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(white),
            )
            .into_any_element(),
    }
}

impl AppView {
    /// 渲染 28x28 可点圆徽；静默状态返回 `None`（零存在感）。
    pub(crate) fn render_update_badge(
        &mut self,
        key: &'static str,
        placement: TipPlacement,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let model = update::badge_model(&self.updates.status)?;
        let p = self.palette;
        let hover = self.hover_value(key);
        let actionable = !matches!(model.action, update::BadgeAction::None);
        let spin_deg = (self.updates.spin_epoch.elapsed().as_secs_f32() * 400.0) % 360.0;
        let disc = update_disc(&p, &model.visual, spin_deg);
        let tooltip = model.tooltip;
        let action = model.action;
        let mut btn = div()
            .id(key.to_string())
            .relative()
            .w(px(BADGE_HIT))
            .h(px(BADGE_HIT))
            .rounded(px(BADGE_RADIUS))
            .bg(alpha_mul(p.hover, hover))
            .flex()
            .items_center()
            .justify_center()
            .when(actionable, |d| d.cursor_pointer())
            .child(disc);
        if actionable {
            btn = btn.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                match action {
                    update::BadgeAction::Download => this.download_update(cx),
                    update::BadgeAction::CancelDownload => this.cancel_update_download(cx),
                    update::BadgeAction::ShowInstallPrompt => {
                        this.updates.open_install_prompt();
                    }
                    update::BadgeAction::ShowFailure => {
                        this.updates.open_failure_card();
                    }
                    update::BadgeAction::None => {}
                }
                cx.notify();
            }));
        }
        btn = btn.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1.0 } else { 0.0 });
            if *h {
                this.tip_enter("update", key);
            } else {
                this.tip_leave("update", key);
            }
            cx.notify();
        }));
        Some(with_icon_tip(
            btn,
            &p,
            self.active_tip(),
            key,
            placement,
            &tooltip,
            None,
        )
        .into_any_element())
    }
}
