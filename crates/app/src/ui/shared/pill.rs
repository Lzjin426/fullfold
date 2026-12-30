//! 同级工具栏胶囊组共享外壳与内按钮（外 32px，内 30×28px，桌面端 / Web 共用）。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_PILL, alpha_mul, mix, transparent};
use crate::ui::metrics;
use crate::ui::widgets::icon_el;

/// 相邻的工具组使用短投影，避免两组之间形成一条连续的灰带。
fn toolbar_shadow(dark: bool) -> Vec<BoxShadow> {
    let (near, far) = if dark { (0.22, 0.18) } else { (0.055, 0.045) };
    [(near, 1., 2.), (far, 2., 7.)]
        .into_iter()
        .map(|(alpha, y, blur)| BoxShadow {
            color: hsla(0., 0., 0., alpha),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        })
        .collect()
}

/// 同级工具栏胶囊外壳，允许侧栏保留专属 `sidebar_pill` 磨砂材质而共享完全一致的几何与边框。
pub(crate) fn pill_group_with_bg(p: &Palette, bg: Hsla) -> Div {
    h_flex()
        .h(px(metrics::TOOLBAR_PILL_H))
        .px(px(metrics::TOOLBAR_PILL_PAD))
        .py(px(metrics::TOOLBAR_PILL_PAD_Y))
        .gap(px(metrics::TOOLBAR_PILL_GAP))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .border_1()
        .border_color(p.border)
        .items_center()
        .shadow(toolbar_shadow(p.is_dark))
        .occlude()
}

/// 单按钮胶囊（侧栏收起/展开）：与同级工具栏胶囊同高同材质，外框 32×32、
/// 内边距 1px，内部 28×28 图标按钮居中贴合。
pub(crate) fn pill_single_group_with_bg(p: &Palette, bg: Hsla) -> Div {
    h_flex()
        .w(px(metrics::TOOLBAR_PILL_SINGLE_W))
        .h(px(metrics::TOOLBAR_PILL_H))
        .p(px(metrics::TOOLBAR_PILL_SINGLE_PAD))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .border_1()
        .border_color(p.border)
        .items_center()
        .justify_center()
        .shadow(toolbar_shadow(p.is_dark))
        .occlude()
}

/// 同级胶囊按钮图标/文字的前景色：悬停升到主墨色（主稿 `.toolGroup .icon:hover { color: var(--ink) }`）。
pub(crate) fn pill_icon_fg(active: bool, enabled: bool, hover: f32, p: &Palette) -> Hsla {
    if !enabled {
        alpha_mul(p.text_tertiary, 0.45)
    } else if active {
        p.accent
    } else if hover >= 1.0 {
        p.text
    } else {
        mix(p.text_secondary, p.text, hover)
    }
}

/// 搜索和图标按钮共用同一条悬停曲线；已打开的面板保留蓝色选中底。
pub(crate) fn pill_button_bg(active: bool, enabled: bool, hover: f32, p: &Palette) -> Hsla {
    if !enabled {
        transparent()
    } else if active {
        mix(p.accent_soft, p.accent, hover * 0.055)
    } else {
        alpha_mul(p.hover, hover)
    }
}

/// 同级工具栏胶囊内图标按钮外壳（30×28 热区、16px 图标、统一悬停/激活/禁用语义）。
pub(crate) fn pill_icon_btn_shell(
    key: &str,
    icon: IconName,
    active: bool,
    enabled: bool,
    hover: f32,
    p: &Palette,
) -> Stateful<Div> {
    let bg = pill_button_bg(active, enabled, hover, p);
    let fg = pill_icon_fg(active, enabled, hover, p);
    let mut btn = div()
        .id(key.to_string())
        .relative()
        .w(px(metrics::TOOLBAR_PILL_BTN_W))
        .h(px(metrics::TOOLBAR_PILL_BTN_H))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.cursor_pointer())
        .child(icon_el(icon, metrics::ICON_TOOLBAR, fg));
    #[cfg(feature = "devtools")]
    { btn = btn.child(crate::devtools::named_rect_probe(key)); }
    btn
}

/// 单按钮胶囊内的 28×28 图标按钮，配色与悬停语义同 `pill_icon_btn_shell`。
pub(crate) fn pill_single_icon_btn_shell(
    key: &str,
    icon: IconName,
    active: bool,
    enabled: bool,
    hover: f32,
    p: &Palette,
) -> Stateful<Div> {
    let bg = pill_button_bg(active, enabled, hover, p);
    let fg = pill_icon_fg(active, enabled, hover, p);
    div()
        .id(key.to_string())
        .relative()
        .w(px(metrics::TOOLBAR_PILL_SINGLE_BTN_W))
        .h(px(metrics::TOOLBAR_PILL_SINGLE_BTN_H))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.cursor_pointer())
        .child(icon_el(icon, metrics::ICON_TOOLBAR, fg))
}

/// 同级工具栏胶囊内文字按钮外壳：与图标按钮共享 28px 高度、全圆角、激活底色与悬停曲线，
/// 紧贴胶囊边缘时上下留白一致，避免手写私有高度/小圆角导致内外圆角不同心。
pub(crate) fn pill_label_btn_shell(
    key: &str,
    label: impl Into<String>,
    active: bool,
    enabled: bool,
    hover: f32,
    p: &Palette,
) -> Stateful<Div> {
    let bg = pill_button_bg(active, enabled, hover, p);
    let fg = pill_icon_fg(active, enabled, hover, p);
    let mut btn = div()
        .id(key.to_string())
        .relative()
        .h(px(metrics::TOOLBAR_PILL_BTN_H))
        .min_w(px(metrics::TOOLBAR_PILL_BTN_W))
        .px(px(metrics::TOOLBAR_PILL_TEXT_PAD))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.cursor_pointer())
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label.into());
    #[cfg(feature = "devtools")]
    { btn = btn.child(crate::devtools::named_rect_probe(key)); }
    btn
}

#[cfg(test)]
mod tests {
    use crate::ui::metrics;

    #[::core::prelude::v1::test]
    fn toolbar_and_sidebar_pill_dimensions_match_main_spec() {
        assert_eq!(metrics::TOOLBAR_PILL_H, 32.0);
        assert_eq!(metrics::TOOLBAR_PILL_PAD, 2.0);
        assert_eq!(metrics::TOOLBAR_PILL_GAP, 2.0);
        assert_eq!(metrics::TOOLBAR_PILL_BTN_W, 30.0);
        assert_eq!(metrics::TOOLBAR_PILL_BTN_H, 28.0);
        assert_eq!(
            metrics::TOOLBAR_PILL_BTN_H + 2. * (metrics::TOOLBAR_PILL_PAD_Y + 1.),
            metrics::TOOLBAR_PILL_H
        );
        // 胶囊内文字按钮与图标按钮同高同圆角，四角与外胶囊同心。
        assert_eq!(
            crate::palette::concentric_radius(crate::palette::RADIUS_PILL, metrics::TOOLBAR_PILL_PAD),
            crate::palette::RADIUS_PILL
        );
        assert_eq!(metrics::TOOLBAR_PILL_TEXT_PAD, metrics::SPACE_8);
        // 最小侧栏宽度 180px 下，macOS 交通灯拖拽区(72) + 左右内边距(24) + 间距(8) + 双按钮胶囊(68) <= 180。
        let two_btn_w = metrics::TOOLBAR_PILL_PAD * 2.0
            + metrics::TOOLBAR_PILL_BTN_W * 2.0
            + metrics::TOOLBAR_PILL_GAP
            + 2.0;
        assert!(72.0 + 24.0 + 8.0 + two_btn_w <= 180.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_OUT_MS, 97.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_MS, 113.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_SHIFT_PX, 6.0);
    }

    #[::core::prelude::v1::test]
    fn single_button_pill_is_square_and_fits_content() {
        assert_eq!(metrics::TOOLBAR_PILL_SINGLE_W, metrics::TOOLBAR_PILL_H);
        assert_eq!(
            metrics::TOOLBAR_PILL_SINGLE_BTN_W
                + 2. * (metrics::TOOLBAR_PILL_SINGLE_PAD + 1.),
            metrics::TOOLBAR_PILL_SINGLE_W
        );
        assert_eq!(
            metrics::TOOLBAR_PILL_SINGLE_BTN_H
                + 2. * (metrics::TOOLBAR_PILL_SINGLE_PAD + 1.),
            metrics::TOOLBAR_PILL_H
        );
    }

    #[test]
    fn pill_hover_is_continuous_and_respects_activation() {
        for p in [super::Palette::light(), super::Palette::dark()] {
            let midpoint = super::pill_icon_fg(false, true, 0.5, &p);
            assert_eq!(midpoint, crate::palette::mix(p.text_secondary, p.text, 0.5));
            assert_eq!(
                super::pill_button_bg(false, true, 0.5, &p).a,
                p.hover.a * 0.5
            );
            assert_eq!(super::pill_button_bg(true, true, 0., &p), p.accent_soft);
            assert!(super::pill_button_bg(true, true, 1., &p).a > p.accent_soft.a);
            assert_eq!(super::pill_button_bg(true, false, 1., &p).a, 0.);
        }
    }

    #[::core::prelude::v1::test]
    fn pill_icon_hover_lifts_to_ink_and_disabled_stays_dim() {
        let p = crate::palette::Palette::light();
        assert_eq!(super::pill_icon_fg(false, true, 0.0, &p), p.text_secondary);
        assert_eq!(super::pill_icon_fg(false, true, 1.0, &p), p.text);
        assert_eq!(super::pill_icon_fg(true, true, 1.0, &p), p.accent);
        assert_eq!(
            super::pill_icon_fg(false, false, 1.0, &p),
            crate::palette::alpha_mul(p.text_tertiary, 0.45)
        );
    }
}

/// 图片快看/详情工具栏的深色胶囊：不透底，避免下层图片、文字与按钮透出重影。
pub(crate) fn media_capsule_opaque() -> Stateful<Div> {
    media_capsule_with_bg(crate::palette::with_alpha(0x1E2023, 1.0))
}

/// 看图浮层的深色胶囊。实际宽度由内容和布局探针决定。
pub(crate) fn media_capsule() -> Stateful<Div> {
    media_capsule_with_bg(crate::palette::with_alpha(0x1E2023, 0.867))
}

fn media_capsule_with_bg(bg: Hsla) -> Stateful<Div> {
    h_flex().id("ql:ctrl").relative()
        .h(px(crate::ui::overlay::QUICKLOOK_IMAGE_CTRL_H))
        .px(px(metrics::SPACE_4)).gap(px(5.))
        .rounded(px(crate::ui::overlay::QUICKLOOK_IMAGE_CTRL_RADIUS))
        .bg(bg)
        .border_1().border_color(alpha_mul(white(), 0.094))
        .shadow(crate::ui::widgets::pill_shadow(true))
        .items_center().occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// 看图深色胶囊内模式按钮底：选中常显（高于悬停），未选中仅悬停轻提亮。
pub(crate) fn media_capsule_toggle_bg(active: bool, hover: f32) -> Hsla {
    hsla(
        0.,
        0.,
        1.,
        if active {
            0.18
        } else {
            0.12 * hover.clamp(0., 1.)
        },
    )
}

pub(crate) fn media_live_button(key: &'static str, p: &Palette, playing: bool, preparing: bool) -> Stateful<Div> {
    let fg = white();
    h_flex().id(key).occlude().flex_shrink_0()
        .h(px(30.)).rounded(px(7.)).px(px(metrics::SPACE_8)).gap(px(5.))
        .items_center().justify_center().cursor_pointer()
        .bg(if playing { p.accent } else { transparent() })
        .when(!playing, |b| b.hover(|s| s.bg(alpha_mul(white(), 34. / 255.))))
        .text_size(px(metrics::TEXT_CAPTION)).font_weight(FontWeight::MEDIUM)
        .text_color(fg).opacity(if preparing { 0.78 } else { 1. })
        .child(crate::ui::widgets::live_motion_icon(16., fg))
        .child(crate::i18n::t("实况"))
}

/// 侧栏右缘 1px 分隔线：玻璃态直接使用半透明 `divider` 叠加在玻璃/画布上，
/// 不预先混入纯白画布；仅实色回退态用不透明收边，避免高光或底缝穿透。
pub(crate) fn sidebar_edge(p: &Palette, glass: bool) -> Hsla {
    if glass {
        p.divider
    } else {
        Hsla { a: 1.0, ..mix(p.canvas, p.divider, p.divider.a) }
    }
}

pub(crate) fn search_button(key: &'static str, p: &Palette, active: bool, hover: f32, compact: bool, focus: &FocusHandle) -> Stateful<Div> {
        let p = *p;
        let bg = crate::ui::shared::pill::pill_button_bg(active, true, hover, &p);
        let fg = crate::ui::shared::pill::pill_icon_fg(active, true, hover, &p);
         h_flex()
            .id(key)
            .track_focus(focus)
            .border_1()
            .border_color(transparent())
            .focus_visible(move |style| style.border_color(p.accent))
            .relative()
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .gap(px(metrics::SPACE_6))
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(bg)
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(compact, |d| d.w(px(metrics::TOOLBAR_PILL_BTN_W)).px(px(0.)))
            .when(!compact, |d| d.px(px(metrics::SPACE_8)))
            .child(icon_el(IconName::Search, metrics::ICON_TOOLBAR, fg))
}

pub(crate) fn image_badge() -> Div {
    h_flex().absolute().px(px(5.)).items_center().rounded(px(crate::palette::RADIUS_CHIP))
        .bg(alpha_mul(black(), 0.58)).text_color(white()).text_size(px(metrics::TEXT_BADGE))
}

pub(crate) fn picker_thumb(x: f32, y: f32, filled: bool) -> Div {
    let radius = 7.;
    div().absolute().left(relative(x)).top(relative(y)).ml(px(-radius)).mt(px(-radius))
        .size(px(2. * radius)).rounded(px(radius))
        .when(filled, |d| d.bg(white())).border_2().border_color(white())
        .shadow(crate::ui::widgets::seg_thumb_shadow(true))
}

pub(crate) fn tile_hover_shadow(dark: bool, progress: f32) -> Vec<BoxShadow> {
    let mut layers = crate::ui::widgets::card_shadow(dark);
    for layer in &mut layers { layer.color = alpha_mul(layer.color, progress.clamp(0., 1.)); }
    layers
}

pub(crate) fn focus_ring(accent: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: alpha_mul(accent, 0.35),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(metrics::SPACE_2),
        inset: false,
    }]
}

/// 正文之外的媒体舞台与宿主播放条共用不透明底色。
pub(crate) fn video_stage_color() -> Hsla {
    rgb(0x181920).into()
}
