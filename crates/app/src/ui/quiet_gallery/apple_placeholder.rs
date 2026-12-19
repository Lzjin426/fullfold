//! Apple 照片卡片 / 列表行 / 信息栏的云端占位、加载中与失败重试胶囊控件。
//!
//! 统一按主稿白色胶囊（云朵 / refresh-cw / cloud-off + 文案）呈现：网格卡片、32px 列表行与
//! 信息栏预览共用同一裁决；只有可加载的胶囊拦截左键并触发真实单张按需预览。
//! 未缓存云端图在本地没有任何像素时可铺的只有已有缓存缩略图，绝不伪造底图。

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

/// 胶囊所在表面：网格卡片 / 32px 列表行 / 信息栏预览。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplePillSurface {
    Card,
    Row,
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplePillIcon {
    Cloud,
    CloudOff,
    Refresh,
}

/// 主稿胶囊视觉裁决（文案与图标随表面）：
/// - 网格：云端仅云朵图标；加载中 refresh-cw + 加载中；失败 cloud-off + 重试。
/// - 列表行：收紧为纯图标。
/// - 信息栏：云端 加载这一张；加载中 加载中；失败 未能加载 · 重试。
pub(crate) fn apple_pill_spec(
    action: AppleLocalAction,
    surface: ApplePillSurface,
) -> Option<(ApplePillIcon, Option<&'static str>)> {
    use AppleLocalAction as A;
    use ApplePillSurface as S;
    match action {
        A::None => None,
        A::Cloud => Some((
            ApplePillIcon::Cloud,
            (surface == S::Info).then_some("加载这一张"),
        )),
        A::Loading => Some((
            if surface == S::Info {
                ApplePillIcon::Cloud
            } else {
                ApplePillIcon::Refresh
            },
            (surface != S::Row).then_some("加载中"),
        )),
        A::Retry | A::RetryCanceled => Some((
            ApplePillIcon::CloudOff,
            match surface {
                S::Info => Some("未能加载 · 重试"),
                S::Card => Some("重试"),
                S::Row => None,
            },
        )),
    }
}

/// 胶囊是否可点：仅云端、失败重试与取消重试触发真实单张按需预览；加载中纯展示。
pub(crate) fn apple_pill_interactive(action: AppleLocalAction) -> bool {
    matches!(
        action,
        AppleLocalAction::Cloud | AppleLocalAction::Retry | AppleLocalAction::RetryCanceled
    )
}

/// 云端/加载/失败占位底图的圆角策略：必须与其他缩略图在同一表面使用的半径一致，
/// 避免 GPUI `overflow_hidden()` 不裁圆角导致四角露出直角底图。
pub(crate) fn apple_backdrop_radius(surface: ApplePillSurface, card_selected: bool) -> f32 {
    match surface {
        ApplePillSurface::Card if card_selected => 8.0,
        ApplePillSurface::Card | ApplePillSurface::Info => {
            crate::palette::inner_border_radius(crate::palette::RADIUS_CARD, 1.0)
        }
        ApplePillSurface::Row => 5.0,
    }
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

    /// 生成主稿样式的白色胶囊（可加载态拦截左键；加载中纯展示）。
    fn apple_pill(
        &mut self,
        action: AppleLocalAction,
        surface: ApplePillSurface,
        local_id: String,
        id: String,
        p: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((icon, label)) = apple_pill_spec(action, surface) else {
            return div().into_any_element();
        };
        let compact = surface == ApplePillSurface::Row;
        let icon_size = if compact { 15. } else { 17. };
        let icon: AnyElement = match icon {
            ApplePillIcon::Cloud => icloud_icon(icon_size, p.text).into_any_element(),
            ApplePillIcon::CloudOff => icloud_off_icon(icon_size, p.text).into_any_element(),
            ApplePillIcon::Refresh => {
                icon_el(IconName::RefreshCw, icon_size, p.text).into_any_element()
            }
        };
        let (pad_x, pad_y, radius) = if compact { (4., 4., 12.) } else { (10., 7., 16.) };
        let mut pill = h_flex()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .px(px(pad_x))
            .py(px(pad_y))
            .rounded(px(radius))
            .bg(p.raised)
            .shadow(pill_shadow(p.is_dark))
            .text_size(px(12.))
            .line_height(relative(1.0))
            .text_color(p.text)
            .whitespace_nowrap()
            .child(icon);
        if let Some(label) = label {
            pill = pill.child(crate::i18n::t(label));
        }
        if !apple_pill_interactive(action) {
            return pill.into_any_element();
        }
        pill.id(id)
            .cursor_pointer()
            .hover(|s| s.bg(crate::palette::mix(p.raised, p.hover, 0.5)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.load_apple_card_preview(&local_id, cx);
            }))
            .into_any_element()
    }

    fn apple_placeholder_surface(
        &mut self,
        action: AppleLocalAction,
        surface: ApplePillSurface,
        local_id: String,
        id: String,
        backdrop_radius: f32,
        thumb_key: &std::path::Path,
        p: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if action == AppleLocalAction::None {
            return div().into_any_element();
        }
        let backdrop = self.quiet.thumbs.cached_thumb_for_source(thumb_key);
        let mut outer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center();
        if let Some(path) = backdrop {
            outer = outer.child(
                img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(backdrop_radius))
                    .object_fit(ObjectFit::Cover)
                    .opacity(0.14)
                    .image_cache(&self.library.image_cache),
            );
        }
        outer
            .child(self.apple_pill(action, surface, local_id, id, p, cx))
            .into_any_element()
    }

    /// 生成 Apple 局部占位：外层绝对定位仅用于居中，compact=true 用于 32px 列表行。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apple_placeholder(
        &mut self,
        action: AppleLocalAction,
        local_id: String,
        id: String,
        compact: bool,
        card_selected: bool,
        thumb_key: &std::path::Path,
        p: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let surface = if compact {
            ApplePillSurface::Row
        } else {
            ApplePillSurface::Card
        };
        let backdrop_radius = apple_backdrop_radius(surface, card_selected && !compact);
        self.apple_placeholder_surface(
            action,
            surface,
            local_id,
            id,
            backdrop_radius,
            thumb_key,
            p,
            cx,
        )
    }

    /// 信息栏单张预览的云端 / 加载中 / 失败占位；无需占位时返回 None 走真实缩略图。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apple_info_placeholder(
        &mut self,
        image: &QuietImage,
        thumb_key: &std::path::PathBuf,
        px: u32,
        has_thumb: bool,
        cloud: bool,
        failed: bool,
        p: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let action =
            self.apple_card_local_action(image, thumb_key, px, has_thumb, cloud, failed);
        if action == AppleLocalAction::None {
            return None;
        }
        let id = format!("qi:apple-pill:{}", image.source_id);
        Some(self.apple_placeholder_surface(
            action,
            ApplePillSurface::Info,
            image.source_id.clone(),
            id,
            apple_backdrop_radius(ApplePillSurface::Info, false),
            thumb_key,
            p,
            cx,
        ))
    }
}
