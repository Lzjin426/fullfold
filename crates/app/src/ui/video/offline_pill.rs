//! 阅读器未下载视频的按需下载胶囊（「离线下载」），与已下载圆形播放键区分。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::ui::widgets::icon_el;

/// 按需下载胶囊：点击视频承载面才触发下载，明确标示「离线下载」。
pub(crate) fn render_offline_download_pill(stage_group: SharedString) -> AnyElement {
    h_flex()
        .h(px(36.))
        .px(px(14.))
        .rounded(px(18.))
        .bg(hsla(0., 0., 0., 0.58))
        .group_hover(stage_group, |s| s.bg(hsla(0., 0., 0., 0.76)))
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(icon_el(IconName::Download, 16., hsla(0., 0., 1., 0.96)))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(0., 0., 1., 0.96))
                .child(crate::i18n::t("离线下载")),
        )
        .into_any_element()
}
