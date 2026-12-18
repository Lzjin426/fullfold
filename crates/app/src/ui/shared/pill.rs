//! 同级工具栏胶囊组共享外壳与内按钮（外 32px，内 30×28px，桌面端 / Web 共用）。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{alpha_mul, transparent, Palette, RADIUS_PILL};
use crate::ui::metrics;
use crate::ui::widgets::{icon_el, pill_shadow};

/// 同级工具栏胶囊外壳，允许侧栏保留专属 `sidebar_pill` 磨砂材质而共享完全一致的几何与边框。
pub(crate) fn pill_group_with_bg(p: &Palette, bg: Hsla) -> Div {
    h_flex()
        .h(px(metrics::TOOLBAR_PILL_H))
        .p(px(metrics::TOOLBAR_PILL_PAD))
        .gap(px(metrics::TOOLBAR_PILL_GAP))
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .border_1()
        .border_color(p.border)
        .items_center()
        .shadow(pill_shadow(p.is_dark))
        .occlude()
}

/// 同级胶囊按钮图标/文字的前景色：悬停升到主墨色（主稿 `.toolGroup .icon:hover { color: var(--ink) }`）。
pub(crate) fn pill_icon_fg(active: bool, enabled: bool, hover: f32, p: &Palette) -> Hsla {
    if !enabled {
        alpha_mul(p.text_tertiary, 0.45)
    } else if active {
        p.accent
    } else if hover > 0.001 {
        p.text
    } else {
        p.text_secondary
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
    let bg = if active {
        p.accent_soft
    } else if hover > 0.001 {
        alpha_mul(p.hover, hover)
    } else {
        transparent()
    };
    let fg = pill_icon_fg(active, enabled, hover, p);
    div()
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
        .child(icon_el(icon, metrics::ICON_TOOLBAR, fg))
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
        // 最小侧栏宽度 180px 下，macOS 交通灯拖拽区(72) + 左右内边距(24) + 间距(8) + 双按钮胶囊(68) <= 180。
        let two_btn_w = metrics::TOOLBAR_PILL_PAD * 2.0 + metrics::TOOLBAR_PILL_BTN_W * 2.0 + metrics::TOOLBAR_PILL_GAP + 2.0;
        assert!(72.0 + 24.0 + 8.0 + two_btn_w <= 180.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_OUT_MS, 97.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_MS, 113.0);
        assert_eq!(crate::motion::PREVIEW_SWITCH_SHIFT_PX, 6.0);
    }

    #[::core::prelude::v1::test]
    fn pill_icon_hover_lifts_to_ink_and_disabled_stays_dim() {
        let p = crate::palette::Palette::light();
        assert_eq!(
            super::pill_icon_fg(false, true, 0.0, &p),
            p.text_secondary
        );
        assert_eq!(super::pill_icon_fg(false, true, 1.0, &p), p.text);
        assert_eq!(super::pill_icon_fg(true, true, 1.0, &p), p.accent);
        assert_eq!(
            super::pill_icon_fg(false, false, 1.0, &p),
            crate::palette::alpha_mul(p.text_tertiary, 0.45)
        );
    }
}
