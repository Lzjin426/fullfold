//! 独立对照窗内 Apple / iCloud 照片的加载中、离线、失败与重试状态渲染。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_PILL};
use crate::ui::compare_window::apple::{
    CompareAppleNotice, CompareAppleNoticeIcon, CompareApplePhase, compare_apple_notice,
};
use crate::ui::compare_window::logic::COMPARE_OVERLAY_INSET;
use crate::ui::widgets::icon_el;

use super::CompareWindowView;

fn apple_notice_icon(icon: CompareAppleNoticeIcon, size: f32, color: Hsla) -> AnyElement {
    let name = match icon {
        CompareAppleNoticeIcon::Cloud => IconName::Cloud,
        CompareAppleNoticeIcon::Refresh => IconName::RefreshCw,
        CompareAppleNoticeIcon::Alert => IconName::CircleAlert,
    };
    icon_el(name, size, color).into_any_element()
}

impl CompareWindowView {
    pub(super) fn cancel_apple_load(&self) {
        if let Some(apple) = &self.apple {
            apple.cancel.cancel();
        }
    }

    pub(crate) fn set_apple_state(
        &mut self,
        asset: crate::PreviewAssetState,
        phase: CompareApplePhase,
    ) {
        self.set_asset(asset);
        if let Some(apple) = &mut self.apple {
            apple.phase = phase;
        }
    }

    fn retry_apple_load(&mut self, cx: &mut Context<Self>) {
        let Some(apple) = &self.apple else {
            return;
        };
        if matches!(apple.phase, CompareApplePhase::Loading) {
            return;
        }
        let key = apple.key.clone();
        let app = apple.app.clone();
        let _ = app.update(cx, |app, cx| app.retry_compare_apple(&key, cx));
    }

    fn apple_retry_button(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
        compact: bool,
    ) -> Stateful<Div> {
        div()
            .id("compare:apple-retry")
            .occlude()
            .cursor_pointer()
            .rounded(px(RADIUS_PILL))
            .when(compact, |d| {
                d.px(px(8.)).py(px(2.)).text_size(px(11.))
            })
            .when(!compact, |d| {
                d.px(px(12.)).py(px(5.)).text_size(px(12.))
            })
            .bg(p.accent)
            .text_color(white())
            .font_weight(FontWeight::MEDIUM)
            .child(crate::i18n::t("重试"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.retry_apple_load(cx);
            }))
    }

    fn apple_status_pill(
        &self,
        notice: &CompareAppleNotice,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut content = v_flex().gap(px(3.)).items_center().child(
            h_flex()
                .gap(px(6.))
                .items_center()
                .child(apple_notice_icon(notice.icon, 14., p.text_secondary))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(crate::i18n::t(notice.title_key)),
                ),
        );
        if let Some(detail) = &notice.detail {
            content = content.child(
                div()
                    .max_w(px(300.))
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .text_center()
                    .child(detail.clone()),
            );
        }
        let loading = matches!(
            self.apple.as_ref().map(|apple| &apple.phase),
            Some(CompareApplePhase::Loading)
        );
        if notice.retry && !loading {
            content = content.child(self.apple_retry_button(p, cx, true));
        }
        div()
            .occlude()
            .max_w(px(330.))
            .px(px(11.))
            .py(px(7.))
            .rounded(px(RADIUS_PILL))
            .bg(crate::palette::compare_capsule_bg(p.is_dark))
            .shadow(crate::ui::widgets::compare_capsule_shadow(p.is_dark))
            .child(content)
    }

    pub(super) fn render_apple_image_state(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(apple) = &self.apple else {
            return div();
        };
        let Some(notice) = compare_apple_notice(&apple.phase) else {
            return self.render_plain_image_state(p);
        };
        let has_image = matches!(
            &self.asset,
            crate::PreviewAssetState::Ready { .. } | crate::PreviewAssetState::Underlay(_)
        );
        if has_image {
            return div()
                .relative()
                .size_full()
                .child(self.render_plain_image_state(p))
                .child(
                    div()
                        .absolute()
                        .bottom(px(COMPARE_OVERLAY_INSET))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .px(px(COMPARE_OVERLAY_INSET))
                        .child(self.apple_status_pill(&notice, p, cx)),
                );
        }
        let mut panel = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(18.))
            .child(apple_notice_icon(notice.icon, 24., p.text_tertiary))
            .child(
                div()
                    .max_w(px(340.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .text_center()
                    .child(crate::i18n::t(notice.title_key)),
            );
        if let Some(detail) = &notice.detail {
            panel = panel.child(
                div()
                    .max_w(px(320.))
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .text_center()
                    .child(detail.clone()),
            );
        }
        if notice.retry && !matches!(apple.phase, CompareApplePhase::Loading) {
            panel = panel.child(self.apple_retry_button(p, cx, false));
        }
        panel
    }
}

impl Drop for CompareWindowView {
    fn drop(&mut self) {
        self.cancel_apple_load();
    }
}
