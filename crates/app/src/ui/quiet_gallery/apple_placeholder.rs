//! Apple 照片卡片 / 列表行的云朵加载、加载中与失败重试局部占位控件。
//!
//! 外层只负责定位不拦截事件；加载指示纯展示；只有云朵/重试按钮是有限尺寸
//! 交互控件且只拦截左键，右键与卡片其余区域继续走父卡片原有逻辑。

use super::*;
use crate::state::quiet::ApplePreviewPhase;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleLocalAction {
    None,
    Loading,
    Cloud,
    Retry,
    RetryCanceled,
}

/// 纯状态判定：缩略图失败 / 云端占位只在 Apple 静态照片上显示局部动作。
pub(crate) fn apple_placeholder_state(
    image: &QuietImage,
    has_thumb: bool,
    cloud: bool,
    failed: bool,
    canceled: bool,
    preview_phase: Option<&ApplePreviewPhase>,
    deriving_small_thumb: bool,
) -> AppleLocalAction {
    if has_thumb || !image.is_apple_photo() || image.is_video {
        return AppleLocalAction::None;
    }
    if deriving_small_thumb || matches!(preview_phase, Some(ApplePreviewPhase::Loading)) {
        return AppleLocalAction::Loading;
    }
    match preview_phase {
        Some(ApplePreviewPhase::Canceled) => return AppleLocalAction::RetryCanceled,
        Some(ApplePreviewPhase::Failed(_)) => return AppleLocalAction::Retry,
        Some(ApplePreviewPhase::CloudOnly) => return AppleLocalAction::Cloud,
        _ => {}
    }
    if cloud {
        return AppleLocalAction::Cloud;
    }
    if canceled {
        return AppleLocalAction::RetryCanceled;
    }
    if failed {
        return AppleLocalAction::Retry;
    }
    AppleLocalAction::None
}

impl AppView {
    /// 生成 Apple 局部占位：外层绝对定位仅用于居中，compact=true 用于 32px 列表行。
    pub(crate) fn apple_placeholder(
        &mut self,
        action: AppleLocalAction,
        local_id: String,
        id: String,
        compact: bool,
        p: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let outer = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center();
        match action {
            AppleLocalAction::None => return div().into_any_element(),
            AppleLocalAction::Loading => {
                let icon_size = if compact { 15. } else { 22. };
                let mut indicator = outer.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .child(icon_el(IconName::LoaderCircle, icon_size, p.text_secondary)),
                );
                if !compact {
                    indicator = indicator.child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.text_tertiary)
                            .text_center()
                            .child(crate::i18n::t("正在加载…")),
                    );
                }
                indicator.into_any_element()
            }
            AppleLocalAction::Cloud
            | AppleLocalAction::Retry
            | AppleLocalAction::RetryCanceled => {
                let (icon, tone) = if action == AppleLocalAction::Cloud {
                    (IconName::Cloud, p.text_secondary)
                } else {
                    (IconName::ImageOff, p.text_tertiary)
                };
                let icon_size = if compact { 15. } else { 22. };
                let pad = if compact { 4. } else { 8. };
                let mut button = div()
                    .id(id)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .px(px(pad))
                    .py(px(pad))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.load_apple_card_preview(&local_id, cx);
                    }))
                    .child(icon_el(icon, icon_size, tone));
                if !compact {
                    let label = match action {
                        AppleLocalAction::Cloud => crate::i18n::t("iCloud 云端"),
                        AppleLocalAction::RetryCanceled => crate::i18n::t("已取消，点击重试"),
                        _ => crate::i18n::t("加载失败，点击重试"),
                    };
                    button = button.child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.text_tertiary)
                            .text_center()
                            .child(label),
                    );
                    if action == AppleLocalAction::Cloud {
                        button = button.child(
                            div()
                                .text_size(px(9.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("点击加载")),
                        );
                    }
                }
                outer.child(button).into_any_element()
            }
        }
    }
}
