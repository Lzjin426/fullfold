//! 通用小部件与苹果/Resurf 级微阴影、胶囊原语。

use crate::palette::{alpha_mul, mix, Palette, RADIUS_CONTROL};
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
pub(crate) const QUIET_HIPPO_SVG: &[u8] = include_bytes!("../../../../assets/icons/quiet-hippo.svg");

/// iCloud 照片定稿云朵图标（24×24 线稿，`stroke-width=1.8`）。
pub(crate) const ICLOUD_SVG: &[u8] = include_bytes!("../../../../assets/icons/icloud.svg");
/// 省流量开启时的定稿云朵关闭图标。
pub(crate) const ICLOUD_OFF_SVG: &[u8] = include_bytes!("../../../../assets/icons/icloud-off.svg");

fn icloud_glyph(data: &'static [u8], size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default().data(data).text_color(color).size(px(size)),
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
    div()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .child(
            gpui_kit::component::Icon::default()
                .data(OBSIDIAN_SVG)
                .text_color(color)
                .size(px(size)),
        )
}

/// Eagle 图库图标：透明鹰头线稿（24×24，`stroke="currentColor"`）。
pub(crate) const EAGLE_SVG: &[u8] = include_bytes!("../../../../assets/icons/eagle.svg");

pub(crate) fn eagle_icon(size: f32, color: Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .child(
            gpui_kit::component::Icon::default()
                .data(EAGLE_SVG)
                .text_color(color)
                .size(px(size)),
        )
}

pub(crate) fn quiet_hippo_icon(size: f32, color: Hsla, upright: f32) -> impl IntoElement {
    let angle = crate::motion::quiet_hippo_angle(upright);
    div()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .child(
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

/// 统一分段控件凹槽外壳：浅灰凹槽 + 细描边 + 内阴影 + `RADIUS_TROUGH(10)` + 2px 内边距与段间距。
///
/// 配合 `seg_slide_thumb`（`SegThumbStyle::Tile`）构成全软件唯一瓷片分段滑块语言。
pub(crate) fn seg_trough_shell(p: &Palette) -> Div {
    h_flex()
        .relative()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(crate::palette::RADIUS_TROUGH))
        .bg(crate::palette::seg_trough(p))
        .border_1()
        .border_color(crate::palette::seg_trough_border(p))
        .shadow(seg_trough_shadow(p.is_dark))
}

/// 共享滑块的材质形态（全软件统一为瓷片材质）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegThumbStyle {
    /// 瓷片（侧栏空间切换、阅读器模式与排版、设置页全部分段）：seg_thumb 底 + 细描边 + 投影。
    Tile,
}

/// 分段槽共享滑块（材质 + 百分比定位）。调用方把它作为**第一个分段**的子层：
/// 其父分段必须是等宽 `flex_1`（或显式同宽）且 `relative`，滑块才按百分比精确覆盖当前选中段；
/// 也必须先于标签挂载（绘制顺序=树序，排在文字后会把标签盖成水洗色）。
pub(crate) fn seg_slide_thumb_styled(
    p: &Palette,
    style: SegThumbStyle,
    slide: f32,
    segments: usize,
    gap_px: f32,
    outer_radius: f32,
) -> Div {
    let (left, ml) = seg_thumb_offset(slide, segments, gap_px);
    let base = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(left))
        .ml(px(ml))
        .w_full()
        .rounded(px(crate::palette::concentric_radius(outer_radius, 2.0)));
    match style {
        SegThumbStyle::Tile => base
            .bg(crate::palette::seg_thumb(p))
            .border_1()
            .border_color(crate::palette::seg_thumb_border(p))
            .shadow(seg_thumb_shadow(p.is_dark)),
    }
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
    seg_slide_thumb_styled(
        p,
        SegThumbStyle::Tile,
        slide,
        segments,
        gap_px,
        outer_radius,
    )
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
    let (a1, a2) = if is_dark { (0.35, 0.45) } else { (0.06, 0.14) };    vec![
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

pub(crate) use super::shared::pill::{pill_group_with_bg, pill_icon_btn_shell};

/// 统一的悬浮液态玻璃胶囊容器（外层 32px 高、圆角 16px、内边距 2px；内部按钮绝对无外边框）。
pub(crate) fn pill_group(p: &Palette) -> Div {
    pill_group_with_bg(p, crate::palette::glass_pill(p))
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

/// 统一文字按钮外壳：高 30 / 左右 13 / `RADIUS_CONTROL(8)` / 字号 12.5。
///
/// 只负责尺寸、圆角与语义色；`key` 用于悬停淡入，`cursor_pointer` 与点击由调用方
/// 按可用态挂载。需要图标、紧凑高度或特殊内边距时在返回的壳上继续覆盖。
pub(crate) fn text_button(
    p: &Palette,
    key: &str,
    kind: TextButtonKind,
    hover: f32,
) -> Stateful<Div> {
    let (bg, fg, border) = text_button_style(p, kind, hover);
    let mut btn = h_flex()
        .id(key.to_string())
        .h(px(metrics::CONTROL_STD))
        .px(px(13.))
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(metrics::TEXT_BODY))
        .font_weight(match kind {
            TextButtonKind::Primary | TextButtonKind::Danger | TextButtonKind::AccentSoft => {
                FontWeight::MEDIUM
            }
            TextButtonKind::Secondary
            | TextButtonKind::DangerSoft
            | TextButtonKind::Ghost => FontWeight::NORMAL,
        })
        .text_color(fg);
    if let Some(border) = border {
        btn = btn.border_1().border_color(border);
    }
    btn
}

/// 统一 iOS 开关：轨道 36×20 胶囊（开 `accent` / 关 `border`），滑块 16×16 白圆。
///
/// 两态只靠 `justify_end` 切换，不手写偏移；整行可点由调用方决定。
pub(crate) fn toggle_switch(p: &Palette, on: bool) -> Div {
    div()
        .w(px(36.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded(px(crate::palette::RADIUS_PILL))
        .p(px(2.))
        .bg(if on { p.accent } else { p.border })
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded(px(RADIUS_CONTROL))
                .bg(white()),
        )
}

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
mod tests {
    use super::{
        ghost_seg_option_colors, mix, nat_cmp, seg_label_tint, seg_thumb_offset, text_button_style,
        Hsla, TextButtonKind,
    };
    use crate::palette::Palette;

    #[test]
    fn natural_sort_orders_numbers_like_finder() {
        let mut names = vec!["Chapter 10", "Chapter 2", "Chapter 1", "chapter 3"];
        names.sort_by(|a, b| nat_cmp(a, b));
        assert_eq!(names, vec!["Chapter 1", "Chapter 2", "chapter 3", "Chapter 10"]);
    }

    #[test]
    fn text_button_kinds_share_the_dialog_primary_style() {
        for palette in [Palette::light(), Palette::dark()] {
            let primary = crate::ui::dialog::primary_style(&palette, false, 0.);
            let (bg, fg, border) = text_button_style(&palette, TextButtonKind::Primary, 0.);
            assert_eq!((bg, fg), (primary.bg, primary.fg));
            assert_eq!(border, Some(primary.bg));

            // 次按钮必须带 1px 描边；危险浅底与强调浅底靠浅色块表达，不描边。
            assert!(text_button_style(&palette, TextButtonKind::Secondary, 0.).2.is_some());
            assert!(text_button_style(&palette, TextButtonKind::DangerSoft, 0.).2.is_none());
            assert!(text_button_style(&palette, TextButtonKind::AccentSoft, 0.).2.is_none());
        }
    }

    #[test]
    fn ghost_seg_option_keeps_idle_transparent_and_active_accented() {
        for p in [Palette::light(), Palette::dark()] {
            // 选中项：极轻 accent 底 + accent 字，不依赖悬停。
            let (bg, fg) = ghost_seg_option_colors(&p, true, 0.0);
            assert_eq!((bg, fg), (p.accent_soft, p.accent));

            // 未选中且未悬停：完全透明、弱文字。
            let (bg, fg) = ghost_seg_option_colors(&p, false, 0.0);
            assert_eq!(bg.a, 0.0);
            assert_eq!(fg, p.text_tertiary);

            // 悬停：淡入 hover 底并提亮到正文色，不出现白块或强阴影。
            let (bg, fg) = ghost_seg_option_colors(&p, false, 1.0);
            assert!((bg.a - p.hover.a).abs() < 1e-6);
            assert!(
                (fg.h - p.text.h).abs() < 1e-3
                    && (fg.s - p.text.s).abs() < 1e-3
                    && (fg.l - p.text.l).abs() < 1e-3
                    && (fg.a - p.text.a).abs() < 1e-3
            );
        }
    }

    #[test]
    fn seg_thumb_offset_tracks_equal_segments() {
        // 两段（剪藏 | 图像、纯净 | 快照）：终点恰好越过段间 gap。
        assert_eq!(seg_thumb_offset(0.0, 2, 2.0), (0.0, 0.0));
        assert_eq!(seg_thumb_offset(1.0, 2, 2.0), (1.0, 2.0));
        let (left, ml) = seg_thumb_offset(0.5, 2, 2.0);
        assert!((left - 0.5).abs() < 1e-6 && (ml - 1.0).abs() < 1e-6);
        // 三段：全局位置 = k*(段宽+gap)，换算为单段百分比 + gap 补偿。
        assert_eq!(seg_thumb_offset(1.0, 3, 3.0), (2.0, 6.0));
        // 单段与越界输入都安全收敛，不会除零或跑出槽底。
        assert_eq!(seg_thumb_offset(0.7, 1, 2.0), (0.0, 0.0));
        assert_eq!(seg_thumb_offset(5.0, 2, 2.0), (1.0, 2.0));
        assert_eq!(seg_thumb_offset(-4.0, 2, 2.0), (0.0, 0.0));
    }

    fn assert_tint_eq(got: Hsla, want: Hsla, ctx: &str) {
        // 容差比较：不锁调色板逐位相等，调色板微调不会误红。
        assert!(
            (got.h - want.h).abs() < 1e-3
                && (got.s - want.s).abs() < 1e-3
                && (got.l - want.l).abs() < 1e-3
                && (got.a - want.a).abs() < 1e-3,
            "{ctx}: got {got:?} want {want:?}"
        );
    }

    #[test]
    fn seg_label_tint_tracks_thumb_in_segment_units() {
        let p = Palette::light();
        let (active, inactive) = (p.text, p.text_secondary);
        // 三段：静止在首段时只有首段是激活色，其余两段都是未激活色。
        assert_tint_eq(seg_label_tint(active, inactive, 0, 0.0, 3), active, "t0/ix0");
        assert_tint_eq(seg_label_tint(active, inactive, 1, 0.0, 3), inactive, "t0/ix1");
        assert_tint_eq(seg_label_tint(active, inactive, 2, 0.0, 3), inactive, "t0/ix2");
        // 静止在末段：末段激活，前两段未激活。
        assert_tint_eq(seg_label_tint(active, inactive, 2, 1.0, 3), active, "t1/ix2");
        assert_tint_eq(seg_label_tint(active, inactive, 0, 1.0, 3), inactive, "t1/ix0");
        // 滑块在中段：中段激活，左右未激活。
        assert_tint_eq(seg_label_tint(active, inactive, 1, 0.5, 3), active, "t.5/ix1");
        assert_tint_eq(seg_label_tint(active, inactive, 0, 0.5, 3), inactive, "t.5/ix0");
        // 两段中点：两标签各取一半（与侧栏/阅读器既有 mix 行为一致）。
        let mid = seg_label_tint(active, inactive, 0, 0.5, 2);
        assert_tint_eq(mid, mix(active, inactive, 0.5), "mid2");
        // 越界 slide 钳制。
        assert_tint_eq(seg_label_tint(active, inactive, 0, 9.0, 3), inactive, "oob-hi");
        assert_tint_eq(seg_label_tint(active, inactive, 2, -3.0, 3), inactive, "oob-lo");
    }
}
