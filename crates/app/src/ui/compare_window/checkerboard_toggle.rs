//! 独立对照窗的透明图「切反色底」按钮：仅透明图显示，键盘可聚焦/激活，带无障碍标签与提示。

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::Palette;
use crate::ui::tooltip::{TipPlacement, with_icon_tip_visible};
use crate::ui::widgets::checkerboard_toggle_icon;

use super::CompareWindowView;

impl CompareWindowView {
    /// 透明图才返回「切反色底」胶囊按钮；非透明图返回 `None`。
    pub(super) fn render_checkerboard_toggle(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let image_transparent =
            crate::transparency::preview_asset_has_transparency(&self.asset);
        if !crate::ui::checkerboard::checkerboard_toggle_visible(image_transparent) {
            return None;
        }
        let toggle_key = "compare:checkerboard";
        let toggle_hovered = self.hovered == Some(toggle_key);
        let inverted = self.viewer.checkerboard.is_inverted();
        let btn = Self::capsule_icon_button(toggle_key, toggle_hovered && !inverted, p)
            .relative()
            .when(inverted, |d| d.bg(p.active))
            .focusable()
            .tab_index(0)
            .focus_visible(move |s| s.bg(p.accent_soft))
            .aria_label(crate::i18n::t("切反色底"))
            .child(checkerboard_toggle_icon(
                13.5,
                crate::palette::checkerboard_toggle_ring(p.is_dark),
            ))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.hovered = if *h { Some(toggle_key) } else { None };
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.is_held {
                    return;
                }
                if matches!(ev.keystroke.key.as_str(), "enter" | "return" | "space") {
                    cx.stop_propagation();
                    this.viewer.toggle_checkerboard();
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.viewer.toggle_checkerboard();
                cx.notify();
            }));
        Some(with_icon_tip_visible(
            btn,
            p,
            toggle_hovered,
            crate::i18n::t("切反色底"),
            TipPlacement::BelowRight,
        ))
    }
}
