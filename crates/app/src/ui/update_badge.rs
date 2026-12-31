//! 20px 更新圆徽 v3（侧栏底部工具栏 / 侧栏收起时顶栏右侧共用）。
//!
//! 4 态严格统一 20×20 坐标系、1.8px 光学线宽与柔和绿/红细线稿，彻底去除实心大色块：
//! 发现新版（绿细环 + 下箭头）、下载/校验（浅绿底轨 + 进度弧 + 下箭头）、
//! 下完待重启（r=6.8 光学等大开口圆弧 + 弧端箭头）、失败（红细环 + 叹号）。
//! 所有形态统一由 canvas 精确绘制。

use super::widgets::{with_icon_tip, TipPlacement};
use crate::palette::{alpha_mul, Palette};
use crate::update;
use crate::AppView;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(crate) const BADGE_HIT: f32 = 28.0;
const BADGE_DISC: f32 = 20.0;
const BADGE_RADIUS: f32 = 7.0;
/// 统一光学线宽（与月亮 / 齿轮等线稿图标同一重量）。
const STROKE_W: f32 = 1.8;
/// 圆环外径半径（发现新版 / 下载 / 失败三枚统一 r=7.2）。
const RING_R: f32 = 7.2;
/// 开口重启弧半径（光学补偿 r=6.8，含箭头顶点外接盒与 r=7.2 三枚等大）。
const RESTART_R: f32 = 6.8;
const TAU: f32 = std::f32::consts::TAU;

#[derive(Clone, Copy)]
struct BadgeColors {
    green: Hsla,
    green_track: Hsla,
    green_tint: Hsla,
    red: Hsla,
    red_tint: Hsla,
}

fn hex(v: u32) -> Hsla {
    gpui_kit::rgb(v).into()
}

fn badge_colors(p: &Palette) -> BadgeColors {
    if p.is_dark {
        let green = hex(0x34C771);
        let red = hex(0xF87171);
        BadgeColors {
            green,
            green_track: alpha_mul(green, 0.25),
            green_tint: alpha_mul(green, 0.12),
            red,
            red_tint: alpha_mul(red, 0.12),
        }
    } else {
        let green = hex(0x22A055);
        let red = hex(0xDC2626);
        BadgeColors {
            green,
            green_track: alpha_mul(green, 0.22),
            green_tint: alpha_mul(green, 0.08),
            red,
            red_tint: alpha_mul(red, 0.08),
        }
    }
}

/// 20×20 画布坐标 → 窗口像素几何（自动居中并按实际像素尺寸等比缩放）。
#[derive(Clone, Copy)]
struct Geo {
    ox: f32,
    oy: f32,
    scale: f32,
}

impl Geo {
    fn from_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = bounds.size.width.as_f32().max(1.0);
        let h = bounds.size.height.as_f32().max(1.0);
        let scale = (w.min(h) / 20.0).max(0.01);
        Self {
            ox: bounds.origin.x.as_f32() + w * 0.5 - 10.0 * scale,
            oy: bounds.origin.y.as_f32() + h * 0.5 - 10.0 * scale,
            scale,
        }
    }

    fn pt(&self, x: f32, y: f32) -> Point<Pixels> {
        point(
            px(self.ox + x * self.scale),
            px(self.oy + y * self.scale),
        )
    }

    fn sw(&self, width: f32) -> f32 {
        width * self.scale
    }
}

fn stroke_builder(geo: Geo, width: f32) -> PathBuilder {
    let sw = geo.sw(width);
    PathBuilder::stroke(px(sw)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: sw,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn paint_fill_circle(
    window: &mut Window,
    geo: Geo,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Hsla,
) {
    let mut builder = PathBuilder::fill();
    let steps = 64usize;
    let points: Vec<Point<Pixels>> = (0..steps)
        .map(|i| {
            let angle = i as f32 / steps as f32 * TAU;
            geo.pt(cx + radius * angle.cos(), cy + radius * angle.sin())
        })
        .collect();
    builder.add_polygon(&points, true);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_stroke_circle(
    window: &mut Window,
    geo: Geo,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Hsla,
    width: f32,
) {
    paint_stroke_arc(window, geo, cx, cy, radius, 0.0, TAU, color, width);
}

#[allow(clippy::too_many_arguments)]
fn paint_stroke_arc(
    window: &mut Window,
    geo: Geo,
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
    let mut builder = stroke_builder(geo, width);
    let steps = (((sweep.abs() / TAU) * 64.0).ceil() as usize).max(2);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = start + sweep * t;
        let pt = geo.pt(cx + radius * angle.cos(), cy + radius * angle.sin());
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

fn paint_stroke_polyline(
    window: &mut Window,
    geo: Geo,
    points: &[(f32, f32)],
    color: Hsla,
    width: f32,
) {
    let Some((&(x0, y0), rest)) = points.split_first() else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    let mut builder = stroke_builder(geo, width);
    builder.move_to(geo.pt(x0, y0));
    for &(x, y) in rest {
        builder.line_to(geo.pt(x, y));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// 绘制 v3 中心向下箭头（统一 1.8px 线宽，20×20 坐标）。
fn paint_down_arrow(window: &mut Window, geo: Geo, color: Hsla) {
    paint_stroke_polyline(window, geo, &[(10.0, 6.7), (10.0, 12.9)], color, STROKE_W);
    paint_stroke_polyline(
        window,
        geo,
        &[(7.6, 10.5), (10.0, 12.9), (12.4, 10.5)],
        color,
        STROKE_W,
    );
}

/// 绘制 v3 柔和绿开口重启弧（r=6.8，右上明显留缺）+ 弧端 1.8px 精致箭头。
fn paint_restart_arc(window: &mut Window, geo: Geo, color: Hsla) {
    // 与定稿 HTML 完全一致的 SVG 弧：M 16.1 13.0 A 6.8 6.8 0 1 1 15.05 5.45
    let mut builder = stroke_builder(geo, STROKE_W);
    builder.move_to(geo.pt(16.1, 13.0));
    builder.arc_to(
        point(px(geo.sw(RESTART_R)), px(geo.sw(RESTART_R))),
        px(0.),
        true,
        true,
        geo.pt(15.05, 5.45),
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
    // 弧端箭头：M 15.2 2.85 L 15.2 5.65 L 12.4 5.65
    paint_stroke_polyline(
        window,
        geo,
        &[(15.2, 2.85), (15.2, 5.65), (12.4, 5.65)],
        color,
        STROKE_W,
    );
}

/// 根据徽章形态绘制 20px 线稿圆徽。
fn update_disc(p: &Palette, visual: &update::BadgeVisual, spin_deg: f32) -> AnyElement {
    let colors = badge_colors(p);
    let visual = visual.clone();
    let spin_rad = spin_deg.to_radians();
    let canvas_el = canvas(
        move |_, _, _| {},
        move |bounds, _, window, _| {
            let geo = Geo::from_bounds(bounds);
            match &visual {
                update::BadgeVisual::Available => {
                    paint_fill_circle(window, geo, 10.0, 10.0, RING_R, colors.green_tint);
                    paint_stroke_circle(
                        window, geo, 10.0, 10.0, RING_R, colors.green, STROKE_W,
                    );
                    paint_down_arrow(window, geo, colors.green);
                }
                update::BadgeVisual::Downloading { fraction, .. } => {
                    let fraction = fraction.clamp(0.0, 1.0);
                    paint_stroke_circle(
                        window,
                        geo,
                        10.0,
                        10.0,
                        RING_R,
                        colors.green_track,
                        STROKE_W,
                    );
                    if fraction > 0.001 {
                        paint_stroke_arc(
                            window,
                            geo,
                            10.0,
                            10.0,
                            RING_R,
                            -std::f32::consts::FRAC_PI_2,
                            TAU * fraction,
                            colors.green,
                            STROKE_W,
                        );
                    }
                    paint_down_arrow(window, geo, colors.green);
                }
                update::BadgeVisual::Staged => {
                    paint_restart_arc(window, geo, colors.green);
                }
                update::BadgeVisual::Installing => {
                    paint_stroke_circle(
                        window,
                        geo,
                        10.0,
                        10.0,
                        RING_R,
                        colors.green_track,
                        STROKE_W,
                    );
                    paint_stroke_arc(
                        window,
                        geo,
                        10.0,
                        10.0,
                        RING_R,
                        spin_rad,
                        TAU * 0.75,
                        colors.green,
                        STROKE_W,
                    );
                }
                update::BadgeVisual::Failed => {
                    paint_fill_circle(window, geo, 10.0, 10.0, RING_R, colors.red_tint);
                    paint_stroke_circle(window, geo, 10.0, 10.0, RING_R, colors.red, STROKE_W);
                    paint_stroke_polyline(
                        window,
                        geo,
                        &[(10.0, 6.6), (10.0, 10.7)],
                        colors.red,
                        STROKE_W,
                    );
                    paint_fill_circle(window, geo, 10.0, 13.4, 1.0, colors.red);
                }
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
        .child(canvas_el)
        .into_any_element()
}

/// 更新结果弹窗标题区的更新线稿圆徽（复用同一 20px 坐标系/线宽/配色语义，不用成功对勾）。
pub(crate) fn update_dialog_disc(p: &Palette, visual: update::UpdateDialogVisual) -> AnyElement {
    let colors = badge_colors(p);
    let canvas_el = canvas(
        move |_, _, _| {},
        move |bounds, _, window, _| {
            let geo = Geo::from_bounds(bounds);
            match visual {
                update::UpdateDialogVisual::Available => {
                    paint_fill_circle(window, geo, 10.0, 10.0, RING_R, colors.green_tint);
                    paint_stroke_circle(window, geo, 10.0, 10.0, RING_R, colors.green, STROKE_W);
                    paint_down_arrow(window, geo, colors.green);
                }
                update::UpdateDialogVisual::Staged => {
                    paint_restart_arc(window, geo, colors.green);
                }
                update::UpdateDialogVisual::Failed => {
                    paint_fill_circle(window, geo, 10.0, 10.0, RING_R, colors.red_tint);
                    paint_stroke_circle(window, geo, 10.0, 10.0, RING_R, colors.red, STROKE_W);
                    paint_stroke_polyline(
                        window,
                        geo,
                        &[(10.0, 6.6), (10.0, 10.7)],
                        colors.red,
                        STROKE_W,
                    );
                    paint_fill_circle(window, geo, 10.0, 13.4, 1.0, colors.red);
                }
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
        .child(canvas_el)
        .into_any_element()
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
            btn = btn.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                match action {
                    update::BadgeAction::Download => this.download_update(cx),
                    update::BadgeAction::CancelDownload => this.cancel_update_download(cx),
                    update::BadgeAction::RestartNow => this.restart_update_now(window, cx),
                    update::BadgeAction::OpenInstaller => this.open_ready_installer(cx),
                    update::BadgeAction::ShowFailure => {
                        this.open_update_failure_in_settings(cx);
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
