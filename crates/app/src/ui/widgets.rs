//! 通用小部件与苹果/Resurf 级微阴影、胶囊原语。

use crate::palette::{Palette, RADIUS_CONTROL, alpha_mul, inner_border_radius, mix};
use crate::ui::metrics;
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 图片元素：桌面端按本地路径加载；网页演示把 `demo-assets/…` 伪路径
/// 映射成同源静态 URL 再交给 GPUI 的 HTTP 资源加载器。
#[allow(unused_variables)]
pub(crate) fn asset_img(path: impl AsRef<std::path::Path>) -> gpui_kit::Img {
    #[cfg(not(target_family = "wasm"))]
    {
        gpui_kit::img(path.as_ref())
    }
    #[cfg(target_family = "wasm")]
    {
        let path = path.as_ref();
        let raw = path.to_string_lossy();
        if raw.contains("://") {
            return gpui_kit::img(raw.into_owned());
        }
        match crate::web_demo::asset_url(path) {
            Some(url) => gpui_kit::img(url),
            None => gpui_kit::img(path),
        }
    }
}

/// 媒体内容的内圆角。外壳的边框半径和媒体内容必须使用同一套几何规则，
/// 这样图片、缩略图和异步占位层在 GPUI 不替子元素裁切时仍不会露出直角。
pub(crate) fn media_inner_radius(outer_radius: f32, border_width: f32) -> f32 {
    inner_border_radius(outer_radius, border_width)
}

/// 带统一内圆角的本地媒体元素。调用方仍负责尺寸、适配方式和缓存。
pub(crate) fn rounded_asset_img(
    path: impl AsRef<std::path::Path>,
    outer_radius: f32,
    border_width: f32,
) -> gpui_kit::Img {
    asset_img(path).rounded(px(media_inner_radius(outer_radius, border_width)))
}

pub(crate) use crate::ui::checkerboard::checkerboard_backdrop;

/// 透明图棋盘格外沿 1px 极淡边框：浅/深按当前生效的棋盘格方案取色，覆盖在图像层之上。
pub(crate) fn checkerboard_edge_overlay(scheme_is_dark: bool, radius: f32) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .border_1()
        .border_color(crate::palette::checkerboard_scheme(scheme_is_dark).border)
}

/// 透明图「切反色底」小图标：半白半黑圆点（左浅右深），配 1px 对比外环保证深浅主题清晰。
pub(crate) fn checkerboard_toggle_icon(size: f32, ring: Hsla) -> Div {
    let light = crate::palette::checkerboard_scheme(false).base;
    let dark = crate::palette::checkerboard_scheme(true).base;
    div()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .rounded(px(crate::palette::RADIUS_PILL))
        .border_1()
        .border_color(ring)
        .overflow_hidden()
        .flex()
        .flex_row()
        .child(div().flex_1().h_full().bg(light))
        .child(div().flex_1().h_full().bg(dark))
}

/// 共享 1px 极淡描边配方：给卡片/缩略图外壳加边而不在业务页手写 border 链。
pub(crate) fn with_hairline_border(d: Div, color: Hsla) -> Div {
    d.border_1().border_color(color)
}

/// 保留状态元素（id / 点击 / 焦点）的 1px 描边配方，语义同 `with_hairline_border`。
pub(crate) fn with_hairline_border_stateful<S: Styled>(d: S, color: Hsla) -> S {
    d.border_1().border_color(color)
}

/// 透明图卡片锁定底 + 1px 极淡边框（外部图库列表缩略图等共用）。
pub(crate) fn transparent_card_surface(d: Div, is_dark: bool) -> Div {
    with_hairline_border(
        d.bg(crate::palette::thumb_grid_surface(is_dark)),
        crate::palette::thumb_grid_border(is_dark),
    )
}

pub(crate) fn icon_el(name: IconName, size: f32, color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size))
        .text_color(color)
        .child(name)
}

/// Quiet 仓库图标：极简河马线稿（与侧栏其他 Lucide 图标同笔触）。
///
/// 静置微微歪头（约 -11°），鼠标悬停或仓库处于选中态时平滑转正到 0°；
/// `upright` 为 0..=1 的转正进度（0 = 歪头，1 = 正面）。
pub(crate) const QUIET_HIPPO_SVG: &[u8] =
    include_bytes!("../../../../assets/icons/quiet-hippo.svg");

/// iCloud 照片定稿云朵图标（24×24 线稿，`stroke-width=1.8`）。
pub(crate) const ICLOUD_SVG: &[u8] = include_bytes!("../../../../assets/icons/icloud.svg");
/// 省流量开启时的定稿云朵关闭图标。
pub(crate) const ICLOUD_OFF_SVG: &[u8] = include_bytes!("../../../../assets/icons/icloud-off.svg");

fn icloud_glyph(data: &'static [u8], size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(data)
            .text_color(color)
            .size(px(size)),
    )
}

pub(crate) fn icloud_icon(size: f32, color: Hsla) -> impl IntoElement {
    icloud_glyph(ICLOUD_SVG, size, color)
}

pub(crate) fn icloud_off_icon(size: f32, color: Hsla) -> impl IntoElement {
    icloud_glyph(ICLOUD_OFF_SVG, size, color)
}

/// Obsidian 仓库图标：Simple Icons 官方正版 Obsidian 标志（24×24，`fill="currentColor"`）。
pub(crate) const OBSIDIAN_SVG: &[u8] = include_bytes!("../../../../assets/icons/obsidian.svg");

pub(crate) fn obsidian_icon(size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(OBSIDIAN_SVG)
            .text_color(color)
            .size(px(size)),
    )
}

/// Eagle 图库图标：透明鹰头线稿（24×24，`stroke="currentColor"`）。
pub(crate) const EAGLE_SVG: &[u8] = include_bytes!("../../../../assets/icons/eagle.svg");

/// 动图 / 实况照片（Live）纯图形角标：Apple 相册风格同心虚线圆环，无文字。
pub(crate) const LIVE_MOTION_SVG: &[u8] = include_bytes!("../../../../assets/icons/live-motion.svg");

pub(crate) fn live_motion_icon(size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(LIVE_MOTION_SVG)
            .text_color(color)
            .size(px(size)),
    )
}

/// 动图 / 实况照片左上角纯图标标识（方案 A：SF livephoto 比例，透明轻影无厚重底圆）。
pub(crate) fn animated_corner_badge(left_px: f32, top_px: f32) -> Div {
    div()
        .absolute()
        .top(px(top_px))
        .left(px(left_px))
        .w(px(18.))
        .h(px(18.))
        .rounded(px(999.))
        .bg(hsla(0., 0., 0., 0.14))
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.22),
            offset: point(px(0.), px(1.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
            inset: false,
        }])
        .flex()
        .items_center()
        .justify_center()
        .child(live_motion_icon(18., hsla(0., 0., 1., 0.96)))
}

pub(crate) fn eagle_icon(size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(EAGLE_SVG)
            .text_color(color)
            .size(px(size)),
    )
}

pub(crate) fn quiet_hippo_icon(size: f32, color: Hsla, upright: f32) -> impl IntoElement {
    let angle = crate::motion::quiet_hippo_angle(upright);
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(QUIET_HIPPO_SVG)
            .text_color(color)
            .size(px(size))
            .rotate(Radians(angle)),
    )
}

/// 静态场景（菜单/选择器/工具栏）的 Quiet 图标：静置歪头姿态。
pub(crate) fn quiet_icon_el(size: f32, color: Hsla) -> impl IntoElement {
    quiet_hippo_icon(size, color, 0.0)
}

/// Quiet 仓库行图标：随悬停/选中进度平滑转正。
pub(crate) fn quiet_row_icon_el(size: f32, color: Hsla, progress: f32) -> impl IntoElement {
    quiet_hippo_icon(size, color, progress)
}

/// 页面/弹窗标题：17 / 600 / 1.3。调用点只补 `.text_color()` 与内容。
pub(crate) fn t_title_l() -> Div {
    div()
        .text_size(px(metrics::TEXT_TITLE_L))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(metrics::LH_TITLE))
}

/// 对象/分区标题：15 / 600 / 1.35。
pub(crate) fn t_title_m() -> Div {
    div()
        .text_size(px(metrics::TEXT_TITLE_M))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(metrics::LH_OBJECT))
}

/// 正文与控件：13 / 400 / 1.45。
pub(crate) fn t_body() -> Div {
    div()
        .text_size(px(metrics::TEXT_BODY))
        .font_weight(FontWeight::NORMAL)
        .line_height(relative(metrics::LH_BODY))
}

/// 辅助信息：12 / 400 / 1.35。
pub(crate) fn t_caption() -> Div {
    div()
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(FontWeight::NORMAL)
        .line_height(relative(metrics::LH_CAPTION))
}

pub(crate) fn sep(p: &Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.divider).flex_shrink_0()
}

pub(crate) fn section_label(text: &str, p: &Palette) -> Div {
    t_caption()
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(text.to_string())
}

pub(crate) fn pill(label: impl Into<String>, p: &Palette) -> Div {
    div()
        .h(px(metrics::CONTROL_CHIP))
        .px(px(9.))
        .rounded(px(crate::palette::RADIUS_PILL))
        .bg(p.subtle)
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(metrics::TEXT_CAPTION))
        .text_color(p.text_secondary)
        .child(label.into())
}

/// 轻量悬浮胶囊阴影（工具栏、底部浮岛用）。
pub(crate) fn pill_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.28, 0.36) } else { (0.04, 0.08) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 独立对照窗右上角微浮胶囊阴影：浅色轻柔、深色更沉，贴图之上仍清晰立体。
pub(crate) fn compare_capsule_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (near_a, far_a, far_y, far_blur) = if is_dark {
        (0.24, 0.42, 8.0, 24.0)
    } else {
        (0.06, 0.12, 6.0, 20.0)
    };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., near_a),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., far_a),
            offset: point(px(0.), px(far_y)),
            blur_radius: px(far_blur),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 独立对照窗已置顶提示蓝点的主题底色描边环 + 淡蓝柔影。
pub(crate) fn compare_pin_dot_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: alpha_mul(p.canvas, 0.85),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        },
        BoxShadow {
            color: alpha_mul(p.accent, if p.is_dark { 0.55 } else { 0.45 }),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 列表卡片贴地微阴影：1–2px 极小模糊、极低不透明度，绝不溢出填满卡片夹缝。
pub(crate) fn card_shadow(is_dark: bool) -> Vec<BoxShadow> {
    if is_dark {
        vec![BoxShadow {
            color: hsla(0., 0., 0., 0.30),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., 0.030),
                offset: point(px(0.), px(1.)),
                blur_radius: px(1.5),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., 0.018),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}

/// 空间切换槽选中滑块的细腻投影（冻结方案 1）。
pub(crate) fn seg_thumb_shadow(is_dark: bool) -> Vec<BoxShadow> {
    if is_dark {
        vec![BoxShadow {
            color: hsla(0., 0., 0., 0.38),
            offset: point(px(0.), px(1.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., 0.12),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., 0.08),
                offset: point(px(0.), px(0.5)),
                blur_radius: px(1.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}

/// 空间切换槽凹槽的内阴影（冻结方案 1）。
pub(crate) fn seg_trough_shadow(is_dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: if is_dark {
            hsla(0., 0., 0., 0.35)
        } else {
            hsla(0., 0., 0., 0.06)
        },
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: true,
    }]
}

/// 共享滑块在等宽分段槽里的定位参数：`(left 相对单段宽度的百分比, 左外边距 px)`。
///
/// 滑块宽 = 单段宽，因此 left 以「单段宽度」为 100%；第 k 段（0 起）的理论位置是
/// `k*(段宽+gap)`，拆成百分比 + gap 补偿两段，窗口缩放与等宽 flex 分段自动对齐，
/// 全程不依赖测量。`segments` 为 1 时恒为 (0, 0)，不会除零或跑出槽底。
pub(crate) fn seg_thumb_offset(slide: f32, segments: usize, gap_px: f32) -> (f32, f32) {
    let k = slide.clamp(0., 1.) * segments.saturating_sub(1) as f32;
    (k, gap_px * k)
}

/// 透明边框预留与瓷片槽相同的空间，保持分段尺寸和命中区域。
fn seg_shell_base() -> Div {
    h_flex()
        .relative()
        .p(px(metrics::SPACE_2))
        .gap(px(metrics::SPACE_2))
        .rounded(px(crate::palette::RADIUS_TROUGH))
        .border_1()
        .border_color(transparent_black())
}

pub(crate) fn seg_trough_shell(p: &Palette) -> Div {
    seg_shell_base()
        .bg(crate::palette::seg_trough(p))
        .border_color(crate::palette::seg_trough_border(p))
        .shadow(seg_trough_shadow(p.is_dark))
}

fn seg_thumb_base(slide: f32, segments: usize, gap_px: f32, outer_radius: f32) -> Div {
    let (left, ml) = seg_thumb_offset(slide, segments, gap_px);
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(left))
        .ml(px(ml))
        .w_full()
        .rounded(px(crate::palette::concentric_radius(
            outer_radius,
            metrics::SPACE_2 + metrics::SEG_TROUGH_BORDER,
        )))
}

/// 分段槽共享滑块（瓷片材质 + 百分比定位）。调用方把它作为**第一个分段**的子层：
/// 其父分段必须是等宽 `flex_1` 且 `relative`，滑块才按百分比精确覆盖当前选中段。
pub(crate) fn seg_slide_thumb(
    p: &Palette,
    slide: f32,
    segments: usize,
    gap_px: f32,
    outer_radius: f32,
) -> Div {
    seg_thumb_base(slide, segments, gap_px, outer_radius)
        .bg(crate::palette::seg_thumb(p))
        .border_1()
        .border_color(crate::palette::seg_thumb_border(p))
        .shadow(seg_thumb_shadow(p.is_dark))
}

/// 共用分段槽几何及投影。按压由整组接收，滑块不改变标签的位置和命中区域。
pub(crate) fn space_switch_parts(p: &Palette, slide: f32, press: f32) -> (Div, Div) {
    let press = press.clamp(0., 1.);
    let (track, tile, color) = crate::palette::space_switch_surfaces(p, press);
    let shell = seg_shell_base().h(px(metrics::CONTROL_TALL)).bg(track);
    let thumb = seg_thumb_base(slide, 2, metrics::SPACE_2, crate::palette::RADIUS_TROUGH)
        .bg(tile)
        .shadow(vec![BoxShadow {
            color,
            offset: point(px(0.), px(1. - 0.5 * press)),
            blur_radius: px(3. - 2. * press),
            spread_radius: px(0.),
            inset: false,
        }]);
    (shell, thumb)
}

/// 分段标签随滑块位置的颜色插值：t=0 完全激活色，t≥1 完全未激活色。
/// 第 `ix` 段与滑块相位（段单位 `slide*(segments-1)`）的距离即插值权重，
/// 相邻段距离恰为 1，越过滑块一侧的标签直接是未激活色。
pub(crate) fn seg_label_tint(
    active: Hsla,
    inactive: Hsla,
    ix: usize,
    slide: f32,
    segments: usize,
) -> Hsla {
    let k = slide.clamp(0., 1.) * segments.saturating_sub(1) as f32;
    mix(active, inactive, (ix as f32 - k).abs().clamp(0., 1.))
}

/// 极轻无槽文字轻选的容器：无灰槽、无描边、无投影，只横向排列选项。
///
/// 立体凹槽瓷片滑块（`seg_trough_shell` + `seg_slide_thumb`）只留给主导航
/// 与主模式切换；设置页、排版浮层等信息密集区一律用本原语，避免连着铺满厚重灰槽。
pub(crate) fn ghost_seg() -> Div {
    h_flex().relative().gap(px(2.)).items_center()
}

/// 无槽轻选的选项配色：选中项极轻 `accent_soft` 底 + `accent` 字；
/// 未选中项平时全透明，悬停按 `hover` 淡入 `p.hover` 并把弱文字提到正文色。
pub(crate) fn ghost_seg_option_colors(p: &Palette, active: bool, hover: f32) -> (Hsla, Hsla) {
    let h = hover.clamp(0., 1.);
    if active {
        (p.accent_soft, p.accent)
    } else {
        (alpha_mul(p.hover, h), mix(p.text_tertiary, p.text, h))
    }
}

/// 无槽轻选的一个选项：高 24 / 圆角 `RADIUS_CHIP` / 12px 字，轻盈通透。
///
/// `key` 同时作为元素 ID 与调用方悬停键；点击与悬停监听由调用方挂载。
pub(crate) fn ghost_seg_option(
    p: &Palette,
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let (bg, fg) = ghost_seg_option_colors(p, active, hover);
    div()
        .id(key.into())
        .h(px(24.))
        .px(px(9.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(fg)
        .child(label.into())
}

/// 带图标的无槽轻选项，复用 `ghost_seg_option` 的颜色、字号与圆角语义。
pub(crate) fn ghost_seg_icon_option(
    p: &Palette,
    key: impl Into<String>,
    icon: IconName,
    label: impl Into<String>,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let (bg, fg) = ghost_seg_option_colors(p, active, hover);
    div()
        .id(key.into())
        .h(px(24.))
        .flex_1()
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(fg)
        .child(crate::ui::widgets::icon_el(icon, metrics::ICON_ROW, fg))
        .child(label.into())
}

/// 极轻步进器按钮（`A-` / `A+`、`−` / `+`）：无描边方框，悬停才浮出一层淡底。
pub(crate) fn ghost_step_button(
    p: &Palette,
    key: impl Into<String>,
    label: impl Into<String>,
) -> Stateful<Div> {
    div()
        .id(key.into())
        .w(px(26.))
        .h(px(24.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_secondary)
        .hover(|s| s.bg(p.hover).text_color(p.text))
        .child(label.into())
}

/// 浮层 / 搜索框 / 对话框的大弥散阴影。
pub(crate) fn popup_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.35, 0.45) } else { (0.06, 0.14) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(12.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 轻量浮层外壳：共用菜单底色、1px 描边与弹窗弥散阴影，调用方补尺寸/圆角/内容。
pub(crate) fn floating_surface(p: &Palette, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .bg(crate::palette::menu_surface(p))
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
}

/// 已选条件条上的统一芯片外壳：22px 高轻胶囊，调用方补图标/文字/删除 ×。
pub(crate) fn condition_chip(p: &Palette, key: impl Into<String>) -> Stateful<Div> {
    div()
        .id(key.into())
        .h(px(22.))
        .px(px(9.))
        .gap(px(4.))
        .rounded(px(11.))
        .bg(p.raised)
        .border_1()
        .border_color(alpha_mul(p.border, 0.8))
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(px(11.5))
        .text_color(p.text_secondary)
}

pub(crate) use super::shared::pill::{
    pill_group_with_bg, pill_icon_btn_shell, pill_label_btn_shell, pill_single_group_with_bg,
    pill_single_icon_btn_shell,
};

/// 统一的悬浮液态玻璃胶囊容器（外层 32px 高、圆角 16px、内边距 2px；内部按钮绝对无外边框）。
pub(crate) fn pill_group(p: &Palette) -> Div {
    pill_group_with_bg(p, crate::palette::glass_pill(p))
}

/// 单按钮胶囊外壳（32×32，内部按钮 28×28 居中），用于侧栏收起/展开。
pub(crate) fn pill_single_group(p: &Palette) -> Div {
    pill_single_group_with_bg(p, crate::palette::glass_pill(p))
}

pub(crate) use super::tooltip::*;

/// 文字按钮的语义变体；主/次/危险与主界面对话框一致，全库不再出现第二种「主要动作」颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextButtonKind {
    /// 主操作：浅色墨黑底、深色浅墨底（与对话框确认按钮同源）。
    Primary,
    /// 次操作：`raised` 底 + 1px `border` 边，悬停升到 `hover`。
    Secondary,
    /// 危险实底（不可逆动作的确认按钮）。
    Danger,
    /// 危险浅底 + 危险字（回收站横幅、检查器里的轻量危险动作）。
    DangerSoft,
    /// 强调浅底 + `accent` 字（Toast 撤销、通知卡动作）。
    AccentSoft,
    /// 无底无边的轻量文字按钮，悬停才浮出一层淡底（设置页「重新生成 / 本地导入」等）。
    Ghost,
}

/// 返回文字按钮的（底色、前景色、描边色）；悬停由调用方的 HoverIntent 淡入值驱动。
pub(crate) fn text_button_style(
    p: &Palette,
    kind: TextButtonKind,
    hover: f32,
) -> (Hsla, Hsla, Option<Hsla>) {
    let h = hover.clamp(0.0, 1.0);
    match kind {
        TextButtonKind::Primary => {
            let style = crate::ui::dialog::primary_style(p, false, h);
            (style.bg, style.fg, Some(style.bg))
        }
        TextButtonKind::Danger => {
            let style = crate::ui::dialog::primary_style(p, true, h);
            (style.bg, style.fg, Some(style.bg))
        }
        TextButtonKind::Secondary => (
            mix(p.raised, p.hover, h),
            mix(p.text_secondary, p.text, h),
            Some(p.border),
        ),
        TextButtonKind::DangerSoft => (
            mix(alpha_mul(p.danger, 0.10), alpha_mul(p.danger, 0.16), h),
            p.danger,
            None,
        ),
        TextButtonKind::AccentSoft => (mix(p.accent_soft, p.hover, h * 0.3), p.accent, None),
        TextButtonKind::Ghost => (
            alpha_mul(p.hover, h),
            mix(p.text_secondary, p.text, h),
            None,
        ),
    }
}

mod controls;
pub(crate) use controls::*;

/// Finder 风格自然排序比较（`Chapter 2` 排在 `Chapter 10` 前面）。
pub(crate) fn nat_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&ac), Some(&bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut an = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        an.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut bn = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        bn.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let at = an.trim_start_matches('0');
                let bt = bn.trim_start_matches('0');
                let cmp = at
                    .len()
                    .cmp(&bt.len())
                    .then_with(|| at.cmp(bt))
                    .then_with(|| an.len().cmp(&bn.len()));
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(_), Some(_)) => {
                let ac = ai.next().unwrap();
                let bc = bi.next().unwrap();
                let cmp = ac.to_lowercase().cmp(bc.to_lowercase());
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_widgets_tests.rs"]
mod tests;
