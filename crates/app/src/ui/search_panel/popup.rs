//! 搜索面板浮层（组合筛选 / 批量输入）共用的定位与浮层外壳。

use super::*;
use gpui_kit::prelude::FluentBuilder;
#[cfg(feature = "devtools")]
use gpui_kit::prelude::StatefulInteractiveElement as _;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SearchPopupGeometry {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub max_h: f32,
}

/// 精修稿 `.pop`：宽 min(390px, 95%)、右 2.5%、顶 52px、最大高 calc(86dvh - 130px)。
pub(crate) fn search_popup_geometry(
    panel_left: f32,
    panel_width: f32,
    panel_top: f32,
    viewport_h: f32,
) -> SearchPopupGeometry {
    let width = (panel_width * 0.95).min(390.0).max(240.0);
    let right = panel_width * 0.025;
    let left = (panel_left + panel_width - right - width).max(8.0);
    let top = panel_top + 52.0;
    let max_h = (viewport_h * 0.86 - 130.0)
        .max(180.0)
        .min((viewport_h - top - 16.0).max(180.0));
    SearchPopupGeometry { left, top, width, max_h }
}

impl AppView {
    pub(super) fn render_search_popup_shell(
        &self,
        geom: SearchPopupGeometry,
        child: impl IntoElement,
    ) -> AnyElement {
        let p = self.palette;
        let body_max_h = (geom.max_h - 30.0).max(120.0);
        #[cfg(feature = "devtools")]
        let popup_scroll = self.devtools_hub.popup_scroll.clone();
        let body = div().w_full().px(px(16.)).py(px(14.)).child(child);
        #[cfg(feature = "devtools")]
        let scroller = div()
            .id("sp:popup:scroll")
            .w_full()
            .max_h(px(body_max_h))
            .track_scroll(&popup_scroll)
            .overflow_y_scroll()
            .child(body)
            .into_any_element();
        #[cfg(not(feature = "devtools"))]
        let scroller = div()
            .w_full()
            .max_h(px(body_max_h))
            .overflow_y_scrollbar()
            .child(body)
            .into_any_element();
        let mut panel = div()
            .absolute()
            .left(px(geom.left))
            .top(px(geom.top))
            .w(px(geom.width))
            .max_h(px(geom.max_h))
            .occlude()
            .rounded(px(15.))
            .bg(crate::palette::menu_surface(&p))
            .border_1()
            .border_color(p.divider)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(scroller);
        #[cfg(feature = "devtools")]
        {
            panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.search_popup.clone(),
            ));
        }
        panel.into_any_element()
    }
}
