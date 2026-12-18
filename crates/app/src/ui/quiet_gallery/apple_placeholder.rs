//! Apple 照片卡片 / 列表行的云朵加载、加载中与失败重试局部占位控件。
//!
//! 外层只负责定位不拦截事件；加载指示纯展示；只有云朵/重试按钮是有限尺寸
//! 交互控件且只拦截左键，右键与卡片其余区域继续走父卡片原有逻辑。

use std::collections::HashMap;

use super::*;
use crate::state::apple_auto::AppleAutoState;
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
///
/// `local_pending` 表示本地缩略图正在排队或生成（显示本地等待）；`auto_loading`
/// 表示当前屏自动补图正在拉取目标尺寸（显示加载中而不是把在途误当云端）。
pub(crate) fn apple_placeholder_state(
    image: &QuietImage,
    has_thumb: bool,
    cloud: bool,
    failed: bool,
    canceled: bool,
    preview_phase: Option<&ApplePreviewPhase>,
    deriving_small_thumb: bool,
    local_pending: bool,
    auto_loading: bool,
) -> AppleLocalAction {
    if has_thumb || !image.is_apple_photo() || image.is_video {
        return AppleLocalAction::None;
    }
    if matches!(preview_phase, Some(ApplePreviewPhase::Loading))
        || deriving_small_thumb && matches!(preview_phase, Some(ApplePreviewPhase::Ready(_)))
    {
        return AppleLocalAction::Loading;
    }
    match preview_phase {
        Some(ApplePreviewPhase::Canceled) => return AppleLocalAction::RetryCanceled,
        Some(ApplePreviewPhase::Failed(_)) => return AppleLocalAction::Retry,
        Some(ApplePreviewPhase::CloudOnly) => return AppleLocalAction::Cloud,
        _ => {}
    }
    if local_pending || auto_loading {
        return AppleLocalAction::Loading;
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

/// 真实卡片/行共用的局部状态裁决：输入真实缓存、自动补图与手动预览状态。
pub(crate) fn apple_card_action_for_state(
    image: &QuietImage,
    thumb_key: &std::path::PathBuf,
    px: u32,
    has_thumb: bool,
    cloud: bool,
    failed: bool,
    thumbs: &QuietThumbCache,
    auto: &AppleAutoState,
    previews: &HashMap<String, ApplePreviewPhase>,
) -> AppleLocalAction {
    if !image.is_apple_photo() || image.is_video {
        return AppleLocalAction::None;
    }
    let key = (thumb_key.clone(), px);
    let preview_phase = previews.get(&image.source_id).cloned();
    let local_pending = !has_thumb && thumbs.pending_or_queued(&key);
    let auto_loading = !has_thumb && auto.pending_for(&image.source_id, px);
    let deriving_small_thumb = !has_thumb
        && matches!(preview_phase, Some(ApplePreviewPhase::Ready(_)))
        && local_pending;
    let failure = thumbs.failure_kind(&key);
    let canceled = matches!(
        failure,
        Some(crate::platform::apple_photos::ThumbErrorKind::Canceled)
    ) || thumbs.canceled(&key);
    let retryable_failed = matches!(
        failure,
        Some(
            crate::platform::apple_photos::ThumbErrorKind::Timeout
                | crate::platform::apple_photos::ThumbErrorKind::Busy
                | crate::platform::apple_photos::ThumbErrorKind::InvalidData
        )
    );
    apple_placeholder_state(
        image,
        has_thumb,
        cloud,
        failed || retryable_failed,
        !has_thumb && canceled,
        preview_phase.as_ref(),
        deriving_small_thumb,
        local_pending,
        auto_loading,
    )
}

impl AppView {
    /// 由卡片/行收集本地排队、自动在途与预览阶段，统一裁决 Apple 局部占位状态。
    pub(crate) fn apple_card_local_action(
        &self,
        image: &QuietImage,
        thumb_key: &std::path::PathBuf,
        px: u32,
        has_thumb: bool,
        cloud: bool,
        failed: bool,
    ) -> AppleLocalAction {
        apple_card_action_for_state(
            image,
            thumb_key,
            px,
            has_thumb,
            cloud,
            failed,
            &self.quiet.thumbs,
            &self.quiet.apple.auto,
            &self.quiet.apple.previews,
        )
    }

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
                let tone = p.text_secondary;
                let icon_size = if compact { 15. } else { 22. };
                let icon: AnyElement = if action == AppleLocalAction::Cloud {
                    icloud_icon(icon_size, tone).into_any_element()
                } else {
                    icon_el(IconName::RotateCcw, icon_size, tone).into_any_element()
                };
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
                    .hover(|s| s.bg(p.hover))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.load_apple_card_preview(&local_id, cx);
                    }))
                    .child(icon);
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
