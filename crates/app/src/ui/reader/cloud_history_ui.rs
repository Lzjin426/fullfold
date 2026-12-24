//! 阅读器页头的 30 天版本历史入口、工具槽位扩展与底部撤销条挂载（M3c）。

use super::*;
use super::logic::visible_reader_tools;

pub(crate) fn reader_header_tools(
    is_article: bool,
    find_visible: bool,
    annotations_visible: bool,
    history_available: bool,
) -> (Vec<&'static str>, String) {
    let mut tools = visible_reader_tools(is_article, find_visible, annotations_visible);
    let label = crate::i18n::t("30 天版本历史").to_string();
    if history_available {
        tools.push("rp:history");
    }
    (tools, if history_available { label } else { String::new() })
}

impl AppView {
    pub(crate) fn cloud_history_header_available(&self, is_article: bool) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            is_article && self.cloud_sync_available()
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (self, is_article);
            false
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn render_reader_cloud_history_btn(
        &mut self,
        show: bool,
        width: f32,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !show {
            return None;
        }
        let p = self.palette;
        let key = "rp:history";
        let hover = self.hover_value(key);
        let history_btn = h_flex()
            .id(key)
            .h(px(crate::ui::metrics::TOOLBAR_PILL_BTN_H))
            .w(px(width))
            .flex_shrink_0()
            .px(px(7.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(crate::palette::alpha_mul(p.hover, hover))
            .items_center()
            .justify_center()
            .cursor_pointer()
            .track_focus(&self.cloud_history_reader_focus)
            .child(icon_el(
                IconName::Clock3,
                13.,
                crate::palette::mix(p.text_secondary, p.text, hover),
            ))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(crate::palette::mix(p.text_secondary, p.text, hover))
                    .child(label.to_string()),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:history", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:history");
                } else {
                    this.tip_leave("reader-top", "rp:history");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:history");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_cloud_version_history(cx);
            }));
        Some(history_btn)
    }

    pub(crate) fn attach_reader_cloud_undo_receipt(
        &mut self,
        main_row: Div,
        item_id: &ItemId,
        pane_w: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        #[cfg(not(target_family = "wasm"))]
        {
            match self.render_reader_cloud_undo_receipt(item_id, pane_w, cx) {
                Some(receipt) => main_row.child(receipt),
                None => main_row,
            }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (self, item_id, pane_w, cx);
            main_row
        }
    }
}
